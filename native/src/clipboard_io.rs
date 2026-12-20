//! クリップボードの読み書きとコピー元取得（Win32 直書き）。
//!
//! 現行 Tauri 版ではプラグインがテキスト/画像を読み書きし、Rust 側は
//! 監視イベントとコピー元（`clipboard_listener`）だけを持っていた。
//! ネイティブ版では全部ここで行う:
//!   - 読み: CF_UNICODETEXT 優先、無ければ CF_DIBV5 / CF_DIB
//!   - 書き: CF_UNICODETEXT / CF_DIB(V5)。所有権はシステムへ移る
//!   - コピー元: GetClipboardOwner → 実行ファイル名・ウィンドウタイトル
//!     （アプリ単位除外の材料。判定そのものは呼び出し側／core）
//!
//! secret 形式の判定は `clipboard_secret` が先に行い、ここは内容だけ読む。

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_UNICODETEXT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};

/// コピー元。取得できない項目は None（除外判定では素通しする）。
#[derive(Clone, Debug, Default)]
pub struct ClipboardSource {
    pub process_name: Option<String>,
    pub window_title: Option<String>,
}

pub enum ClipboardContent {
    Text(String),
    Image {
        dib: Vec<u8>,
        format: u32,
        width: i32,
        height: i32,
    },
    Empty,
}

struct OpenGuard;
impl Drop for OpenGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// コピー直後は所有元が掴んでいることがあるため短く再試行する。
/// owner は OpenClipboard に渡すウィンドウ（無ければ None でよい）。
fn open_clipboard(owner: Option<HWND>) -> Option<OpenGuard> {
    for attempt in 0..5 {
        if unsafe { OpenClipboard(owner) }.is_ok() {
            return Some(OpenGuard);
        }
        if attempt < 4 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    None
}

pub fn sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// 現在のクリップボード内容を読む。secret 判定は呼び出し側で済ませること。
pub fn read_content() -> ClipboardContent {
    // 形式の有無は開かずに分かる。どちらも無ければ開かない。
    let has_text = unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32) }.is_ok();
    let has_dibv5 = unsafe { IsClipboardFormatAvailable(CF_DIBV5.0 as u32) }.is_ok();
    let has_dib = unsafe { IsClipboardFormatAvailable(CF_DIB.0 as u32) }.is_ok();
    if !has_text && !has_dibv5 && !has_dib {
        return ClipboardContent::Empty;
    }
    let Some(_guard) = open_clipboard(None) else {
        return ClipboardContent::Empty;
    };
    if has_text {
        if let Some(text) = read_text_locked() {
            if !text.trim().is_empty() {
                return ClipboardContent::Text(text);
            }
            // 空白だけのテキストは画像側も試す（現行フロントと同じ順序）
        }
    }
    if has_dibv5 {
        if let Some(img) = read_dib_locked(CF_DIBV5.0 as u32) {
            return img;
        }
    }
    if has_dib {
        if let Some(img) = read_dib_locked(CF_DIB.0 as u32) {
            return img;
        }
    }
    ClipboardContent::Empty
}

fn read_text_locked() -> Option<String> {
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) }.ok()?;
    let hglobal = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(hglobal) };
    if size < 2 {
        return None;
    }
    let ptr = unsafe { GlobalLock(hglobal) } as *const u16;
    if ptr.is_null() {
        return None;
    }
    let units = size / 2;
    let slice = unsafe { std::slice::from_raw_parts(ptr, units) };
    let len = slice.iter().position(|c| *c == 0).unwrap_or(units);
    let text = String::from_utf16_lossy(&slice[..len]);
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    Some(text)
}

fn read_dib_locked(format: u32) -> Option<ClipboardContent> {
    let handle = unsafe { GetClipboardData(format) }.ok()?;
    let hglobal = HGLOBAL(handle.0);
    let size = unsafe { GlobalSize(hglobal) };
    // BITMAPINFOHEADER は最低40バイト
    if size < 40 {
        return None;
    }
    let ptr = unsafe { GlobalLock(hglobal) } as *const u8;
    if ptr.is_null() {
        return None;
    }
    let dib = unsafe { std::slice::from_raw_parts(ptr, size) }.to_vec();
    unsafe {
        let _ = GlobalUnlock(hglobal);
    }
    let (width, height) = dib_dimensions(&dib)?;
    if width <= 0 || height == 0 {
        return None;
    }
    Some(ClipboardContent::Image {
        dib,
        format,
        width,
        height: height.abs(),
    })
}

/// DIB 先頭の BITMAPINFOHEADER から幅・高さを読む（高さは符号付き）。
pub fn dib_dimensions(dib: &[u8]) -> Option<(i32, i32)> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?);
    if header_size < 40 {
        return None;
    }
    let width = i32::from_le_bytes(dib[4..8].try_into().ok()?);
    let height = i32::from_le_bytes(dib[8..12].try_into().ok()?);
    Some((width, height))
}

/// DIB のビット開始オフセット（ヘッダ＋カラーテーブル／ビットフィールド）。
/// サムネイル描画（StretchDIBits）で使う。
pub fn dib_bits_offset(dib: &[u8]) -> Option<usize> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    let planes = u16::from_le_bytes(dib[12..14].try_into().ok()?);
    let bit_count = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let colors_used = u32::from_le_bytes(dib[32..36].try_into().ok()?);
    let _ = planes;
    // BI_BITFIELDS(=3) のときはヘッダ直後に RGB マスク3つ（V4/V5 ヘッダでは
    // マスクがヘッダ内にあるため追加分は無い）
    let mut offset = header_size;
    if compression == 3 && header_size == 40 {
        offset += 12;
    }
    let palette_entries = if colors_used != 0 {
        colors_used as usize
    } else if bit_count <= 8 {
        1usize << bit_count
    } else {
        0
    };
    offset += palette_entries * 4;
    if offset >= dib.len() {
        return None;
    }
    Some(offset)
}

/// GMEM_MOVEABLE なグローバルメモリへバイト列を写す。失敗時は解放して None。
fn alloc_global(bytes: &[u8]) -> Option<HGLOBAL> {
    let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) }.ok()?;
    let ptr = unsafe { GlobalLock(handle) } as *mut u8;
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(handle));
        }
        return None;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(handle);
    }
    Some(handle)
}

/// テキストをクリップボードへ書く。成功したら新しいシーケンス番号を返す
/// （自分の書き込みの反響を監視側で捨てるため）。
pub fn write_text(owner: HWND, text: &str) -> Option<u32> {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    let handle = alloc_global(&bytes)?;
    write_handle(owner, CF_UNICODETEXT.0 as u32, handle)
}

/// 画像（DIB）をクリップボードへ書く。元の形式（CF_DIB / CF_DIBV5）で戻す。
pub fn write_dib(owner: HWND, dib: &[u8], format: u32) -> Option<u32> {
    let format = if format == CF_DIBV5.0 as u32 {
        CF_DIBV5.0 as u32
    } else {
        CF_DIB.0 as u32
    };
    let handle = alloc_global(dib)?;
    write_handle(owner, format, handle)
}

fn write_handle(owner: HWND, format: u32, handle: HGLOBAL) -> Option<u32> {
    let Some(_guard) = open_clipboard(Some(owner)) else {
        unsafe {
            let _ = GlobalFree(Some(handle));
        }
        return None;
    };
    unsafe {
        if EmptyClipboard().is_err() {
            let _ = GlobalFree(Some(handle));
            return None;
        }
        // 成功すると所有権はシステムへ移る（解放してはいけない）
        if SetClipboardData(format, Some(HANDLE(handle.0))).is_err() {
            let _ = GlobalFree(Some(handle));
            return None;
        }
    }
    drop(_guard);
    Some(sequence_number())
}

fn window_title(hwnd: HWND) -> Option<String> {
    let mut buf = vec![0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return None;
    }
    let title = String::from_utf16_lossy(&buf[..len as usize])
        .trim()
        .to_string();
    if title.is_empty() {
        None
    } else {
        Some(title)
    }
}

fn process_id(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

/// ウィンドウ所有プロセスの実行ファイル名（パス除く）。
/// 権限不足（管理者権限アプリ等）では None。
fn process_name(hwnd: HWND) -> Option<String> {
    let pid = process_id(hwnd);
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = vec![0u16; 1024];
    let mut size = buf.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size)
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    result.ok()?;
    let path = String::from_utf16_lossy(&buf[..size as usize]);
    let name = path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(&path)
        .trim()
        .to_string();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// コピー元の取得。実際に書いたウィンドウ（GetClipboardOwner）を第一候補とし、
/// 所有者がいなければフォアグラウンドで代替する。所有者ヘルパーのタイトルが
/// 空なら同一プロセスのフォアグラウンドのタイトルで補う（現行 Tauri 版と同じ）。
pub fn clipboard_source() -> ClipboardSource {
    let foreground = unsafe { GetForegroundWindow() };
    let owner = unsafe { GetClipboardOwner() }
        .ok()
        .filter(|hwnd| !hwnd.0.is_null());
    let hwnd = owner.unwrap_or(foreground);
    if hwnd.0.is_null() {
        return ClipboardSource::default();
    }
    let mut title = window_title(hwnd);
    if title.is_none() && !foreground.0.is_null() && foreground != hwnd {
        let pid = process_id(hwnd);
        if pid != 0 && pid == process_id(foreground) {
            title = window_title(foreground);
        }
    }
    ClipboardSource {
        process_name: process_name(hwnd),
        window_title: title,
    }
}

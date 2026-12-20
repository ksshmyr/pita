//! pita 専用アイコン（コード生成、.ico バイナリを持たない）。
//!
//! バイナリファイルは snapshot push できないため、32x32 / 16x16 の
//! ピクセルを文字列定数で持ち、実行時に `CreateIconIndirect` で
//! `HICON` を作る。デザインは既存 `app-icon.svg`（クリップボード＋
//! クリップ＋3 本線）の構図を、Win32 版 UI v3 の墨色と生成りに
//! 置き換えたもの:
//!
//! - 生成り地（`#f3eee3`）のタイルに墨色（`#26221c`）の縁。角は
//!   丸めず面取りだけの無骨な形で、明暗どちらのトレイでも縁が立つ
//! - 墨色のボードに生成り（`#faf6ec`）の紙、墨 1 本＋鈍色
//!   （`#575046`）2 本の線。グラデーションなし、色はこの 4 色だけ
//! - 16x16 は単純縮小ではなく線を 2 本に減らした専用絵柄
//!   （実寸でクリップボードと読めることを優先）
//!
//! 配色は `src/main.rs` の BG / SURFACE / SUMI / MUTED と同値。
//! 変える場合は両方を揃えること。
//!
//! 注意: これは実行時のウィンドウ／トレイアイコン用。Explorer 上の
//! exe ファイルアイコンは別途リソース埋め込み（.ico / .rc）が必要で、
//! このモジュールの範囲外。
//!
//! 配線（統合担当）:
//! 1. `src/lib.rs` に `pub mod icon;` を足す（純粋部分を Linux の
//!    `cargo test --lib` で検証するため lib 側に置く。main 側の
//!    `mod icon;` でも動くが、その場合 Linux テストから外れる）
//! 2. ウィンドウクラス（`src/main.rs` の `WNDCLASSW`）:
//!    `hIcon: icon::shared_icon(IconSize::Large32)`,
//!    `hIconSm: icon::shared_icon(IconSize::Small16)`
//! 3. トレイ（`src/tray.rs` の `make_data`）: `IDI_APPLICATION` の
//!    代わりに `hIcon: icon::shared_icon(IconSize::Small16)`。
//!    `make_data` は表示更新のたびに呼ばれるので、毎回
//!    `create_icon` せずキャッシュ済みの `shared_icon` を使うこと
//!    （高 DPI でぼやける場合は `SM_CXSMICON` を見て Large32 に
//!    切り替える判断が統合側に残る）
//!
//! 必要な windows クレートの feature は `Win32_Foundation` /
//! `Win32_Graphics_Gdi` / `Win32_UI_WindowsAndMessaging` で、
//! 現行 `Cargo.toml` にすべて含まれている（追加不要）。

/// アイコンの寸法。ウィンドウ用 32 とトレイ／小アイコン用 16。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSize {
    Small16,
    Large32,
}

impl IconSize {
    pub fn px(self) -> u32 {
        match self {
            IconSize::Small16 => 16,
            IconSize::Large32 => 32,
        }
    }

    /// ピクセル絵柄（1 行 = 1 文字列、左上原点）。
    /// `.` 透明 / `S` 墨 / `K` 生成り（紙）/ `G` 生成り（地）/ `M` 鈍色。
    pub fn rows(self) -> &'static [&'static str] {
        match self {
            IconSize::Small16 => &ICON_16,
            IconSize::Large32 => &ICON_32,
        }
    }
}

// 墨 #26221c / 生成り・紙 #faf6ec / 生成り・地 #f3eee3 / 鈍色 #575046
const SUMI: [u8; 3] = [0x26, 0x22, 0x1c];
const KINARI_PAPER: [u8; 3] = [0xfa, 0xf6, 0xec];
const KINARI_BG: [u8; 3] = [0xf3, 0xee, 0xe3];
const MUTED: [u8; 3] = [0x57, 0x50, 0x46];

const ICON_32: [&str; 32] = [
    "...SSSSSSSSSSSSSSSSSSSSSSSSSS...",
    "..SSSSSSSSSSSSSSSSSSSSSSSSSSSS..",
    ".SSGGGGGGGGGGGGGGGGGGGGGGGGGGSS.",
    "SSGGGGGGGGGGGGGGGGGGGGGGGGGGGGSS",
    "SSGGGGGGGGGGGGGGGGGGGGGGGGGGGGSS",
    "SSGGGGGGGGGGGSSSSSSGGGGGGGGGGGSS",
    "SSGGGGGGGGGGGSSKKSSGGGGGGGGGGGSS",
    "SSGGGGGGGGGGGSSKKSSGGGGGGGGGGGSS",
    "SSGGGGGSSSSSSSSSSSSSSSSSSGGGGGSS",
    "SSGGGGGSSSSSSSSSSSSSSSSSSGGGGGSS",
    "SSGGGGGSSSSSSSSSSSSSSSSSSGGGGGSS",
    "SSGGGGGSSSSSSSSSSSSSSSSSSGGGGGSS",
    "SSGGGGGSSKKKKKKKKKKKKKKSSGGGGGSS",
    "SSGGGGGSSKKKKKKKKKKKKKKSSGGGGGSS",
    "SSGGGGGSSKKKKKKKKKKKKKKSSGGGGGSS",
    "SSGGGGGSSKKSSSSSSSSSSKKSSGGGGGSS",
    "SSGGGGGSSKKSSSSSSSSSSKKSSGGGGGSS",
    "SSGGGGGSSKKKKKKKKKKKKKKSSGGGGGSS",
    "SSGGGGGSSKKMMMMMMMMMMKKSSGGGGGSS",
    "SSGGGGGSSKKMMMMMMMMMMKKSSGGGGGSS",
    "SSGGGGGSSKKKKKKKKKKKKKKSSGGGGGSS",
    "SSGGGGGSSKKMMMMMMKKKKKKSSGGGGGSS",
    "SSGGGGGSSKKMMMMMMKKKKKKSSGGGGGSS",
    "SSGGGGGSSKKKKKKKKKKKKKKSSGGGGGSS",
    "SSGGGGGSSKKKKKKKKKKKKKKSSGGGGGSS",
    "SSGGGGGSSSSSSSSSSSSSSSSSSGGGGGSS",
    "SSGGGGGSSSSSSSSSSSSSSSSSSGGGGGSS",
    "SSGGGGGGGGGGGGGGGGGGGGGGGGGGGGSS",
    "SSGGGGGGGGGGGGGGGGGGGGGGGGGGGGSS",
    ".SSGGGGGGGGGGGGGGGGGGGGGGGGGGSS.",
    "..SSSSSSSSSSSSSSSSSSSSSSSSSSSS..",
    "...SSSSSSSSSSSSSSSSSSSSSSSSSS...",
];

const ICON_16: [&str; 16] = [
    "..SSSSSSSSSSSS..",
    ".SGGGGGGGGGGGGS.",
    "SGGGGGSSSSGGGGGS",
    "SGGGGGSKKSGGGGGS",
    "SGGSSSSSSSSSSGGS",
    "SGGSSSSSSSSSSGGS",
    "SGGSSSSSSSSSSGGS",
    "SGGSSKKKKKKSSGGS",
    "SGGSSKSSSSKSSGGS",
    "SGGSSKKKKKKSSGGS",
    "SGGSSKMMMKKSSGGS",
    "SGGSSKKKKKKSSGGS",
    "SGGSSSSSSSSSSGGS",
    "SGGSSSSSSSSSSGGS",
    ".SGGGGGGGGGGGGS.",
    "..SSSSSSSSSSSS..",
];

fn rgb_of(c: u8) -> Option<[u8; 3]> {
    match c {
        b'S' => Some(SUMI),
        b'K' => Some(KINARI_PAPER),
        b'G' => Some(KINARI_BG),
        b'M' => Some(MUTED),
        _ => None, // '.' と未知の文字は透明（未知はテストで検出する）
    }
}

/// 32bpp DIB 用のピクセル列（左上原点、1 ピクセル = B,G,R,A）。
/// 透明ピクセルは `[0, 0, 0, 0]`、不透明は alpha 255。
pub fn bgra_top_down(size: IconSize) -> Vec<u8> {
    let px = size.px() as usize;
    let mut out = Vec::with_capacity(px * px * 4);
    for row in size.rows() {
        for &c in row.as_bytes() {
            match rgb_of(c) {
                Some([r, g, b]) => out.extend_from_slice(&[b, g, r, 0xff]),
                None => out.extend_from_slice(&[0, 0, 0, 0]),
            }
        }
    }
    out
}

/// アイコンマスク（1bpp、左上原点、MSB 先行、行は WORD 境界へ詰める）。
/// ビット 1 = 透明、0 = 不透明。
pub fn mask_bits(size: IconSize) -> Vec<u8> {
    let px = size.px() as usize;
    let stride = (px + 15) / 16 * 2;
    let mut out = vec![0u8; stride * px];
    for (y, row) in size.rows().iter().enumerate() {
        for (x, &c) in row.as_bytes().iter().enumerate() {
            if rgb_of(c).is_none() {
                out[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    out
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows::core::Result;
    use windows::Win32::Foundation::TRUE;
    use windows::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO};

    use super::{bgra_top_down, mask_bits, IconSize};

    /// 新しい `HICON` を作る。所有権は呼び出し側にあり、不要になったら
    /// `DestroyIcon` すること。繰り返し使う場所では [`shared_icon`] を使う。
    pub fn create_icon(size: IconSize) -> Result<HICON> {
        let px = size.px() as i32;
        let bgra = bgra_top_down(size);
        let mask = mask_bits(size);
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: px,
                    biHeight: -px, // 負 = トップダウン DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let color = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());

            let mask_bmp = CreateBitmap(px, px, 1, 1, Some(mask.as_ptr() as *const c_void));
            let info = ICONINFO {
                fIcon: TRUE,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask_bmp,
                hbmColor: color,
            };
            let icon = if mask_bmp.is_invalid() {
                Err(windows::core::Error::from_thread())
            } else {
                CreateIconIndirect(&info)
            };
            // アイコンはビットマップをコピーするので、成否によらず解放する
            let _ = DeleteObject(HGDIOBJ(color.0));
            if !mask_bmp.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(mask_bmp.0));
            }
            icon
        }
    }

    static SHARED_16: AtomicIsize = AtomicIsize::new(0);
    static SHARED_32: AtomicIsize = AtomicIsize::new(0);

    /// プロセス寿命で使い回すキャッシュ済み `HICON`。
    /// ウィンドウクラスとトレイのように、登録後ずっと有効でなければ
    /// ならない場所用。解放しない（プロセス終了時に OS が回収する）。
    /// 生成に失敗した場合は無効ハンドルを返し、次回呼び出しで再試行する。
    pub fn shared_icon(size: IconSize) -> HICON {
        let slot = match size {
            IconSize::Small16 => &SHARED_16,
            IconSize::Large32 => &SHARED_32,
        };
        let cached = slot.load(Ordering::Acquire);
        if cached != 0 {
            return HICON(cached as *mut c_void);
        }
        let Ok(icon) = create_icon(size) else {
            return HICON::default();
        };
        match slot.compare_exchange(0, icon.0 as isize, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => icon,
            Err(winner) => {
                // 競合に負けた分は捨てて、勝者のハンドルに統一する
                unsafe {
                    let _ = DestroyIcon(icon);
                }
                HICON(winner as *mut c_void)
            }
        }
    }
}

#[cfg(windows)]
pub use win::{create_icon, shared_icon};

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [IconSize; 2] = [IconSize::Small16, IconSize::Large32];

    #[test]
    fn rows_are_square_and_use_known_chars() {
        for size in SIZES {
            let px = size.px() as usize;
            assert_eq!(size.rows().len(), px);
            for row in size.rows() {
                assert_eq!(row.len(), px, "{row:?}");
                assert!(
                    row.bytes().all(|c| matches!(c, b'.' | b'S' | b'K' | b'G' | b'M')),
                    "unknown char in {row:?}"
                );
                // 外形（透明/不透明）は左右対称（打ち間違いの検出。
                // 最後の短い線だけ意図的に非対称なので色は見ない）
                let shape: Vec<bool> = row.bytes().map(|c| c == b'.').collect();
                let mut rev = shape.clone();
                rev.reverse();
                assert_eq!(shape, rev, "{row:?}");
            }
        }
    }

    #[test]
    fn all_four_colors_are_used_and_corners_transparent() {
        for size in SIZES {
            let all: String = size.rows().concat();
            for c in ['S', 'K', 'G', 'M'] {
                assert!(all.contains(c), "{size:?} missing {c}");
            }
            assert!(all.starts_with('.') && all.ends_with('.'));
            let transparent = all.bytes().filter(|&c| c == b'.').count();
            assert!(transparent > 0 && transparent < all.len() / 4);
        }
    }

    fn pixel(size: IconSize, x: usize, y: usize) -> [u8; 4] {
        let bgra = bgra_top_down(size);
        let i = (y * size.px() as usize + x) * 4;
        bgra[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn bgra_layout_and_palette() {
        for size in SIZES {
            assert_eq!(bgra_top_down(size).len(), (size.px() * size.px() * 4) as usize);
            assert_eq!(pixel(size, 0, 0), [0, 0, 0, 0]); // 角は透明
        }
        // 32: 上辺の墨、地、クリップの穴（紙）、墨線、鈍色線
        assert_eq!(pixel(IconSize::Large32, 16, 0), [0x1c, 0x22, 0x26, 0xff]);
        assert_eq!(pixel(IconSize::Large32, 4, 4), [0xe3, 0xee, 0xf3, 0xff]);
        assert_eq!(pixel(IconSize::Large32, 15, 6), [0xec, 0xf6, 0xfa, 0xff]);
        assert_eq!(pixel(IconSize::Large32, 11, 15), [0x1c, 0x22, 0x26, 0xff]);
        assert_eq!(pixel(IconSize::Large32, 11, 18), [0x46, 0x50, 0x57, 0xff]);
        // 16: クリップの穴、墨線、鈍色線
        assert_eq!(pixel(IconSize::Small16, 7, 3), [0xec, 0xf6, 0xfa, 0xff]);
        assert_eq!(pixel(IconSize::Small16, 6, 8), [0x1c, 0x22, 0x26, 0xff]);
        assert_eq!(pixel(IconSize::Small16, 6, 10), [0x46, 0x50, 0x57, 0xff]);
    }

    #[test]
    fn alpha_matches_transparency() {
        for size in SIZES {
            let bgra = bgra_top_down(size);
            for (i, &c) in size.rows().concat().as_bytes().iter().enumerate() {
                let alpha = bgra[i * 4 + 3];
                assert_eq!(alpha, if c == b'.' { 0 } else { 0xff });
            }
        }
    }

    #[test]
    fn mask_bits_match_transparency() {
        for size in SIZES {
            let px = size.px() as usize;
            let stride = (px + 15) / 16 * 2;
            let mask = mask_bits(size);
            assert_eq!(mask.len(), stride * px);
            for (y, row) in size.rows().iter().enumerate() {
                for (x, &c) in row.as_bytes().iter().enumerate() {
                    let bit = mask[y * stride + x / 8] >> (7 - x % 8) & 1;
                    assert_eq!(bit, u8::from(c == b'.'), "{size:?} ({x},{y})");
                }
            }
        }
    }
}

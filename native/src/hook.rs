//! 低レベルキーボードフック（WH_KEYBOARD_LL）と合成入力。
//!
//! 現行 Tauri 版 `double_ctrl` モジュールの移植。やることは3つ:
//!   - Ctrl 2回押しで呼び出し（間隔・有効/無効は設定、他のキーが挟まると取消）
//!   - FIFO/LIFO モード中だけ Ctrl+V / Ctrl+Shift+Z / Esc を横取り
//!     （モード外では一切干渉しない。pita 全表示中と合成入力は素通し）
//!   - 自動貼り付けの SendInput Ctrl+V
//!
//! フック内では重い処理をせず、メインウィンドウへ PostMessage するだけ。
//! フックは設置スレッド（UI スレッド）のメッセージループで呼ばれる。

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LSHIFT, VK_MENU, VK_RCONTROL, VK_RSHIFT, VK_SHIFT,
    VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetWindowThreadProcessId, PostMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED,
    WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// メインウィンドウ（PostMessage 先）。0 は未設置。
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
/// FIFO/LIFO モード中か。モード中だけ横取りする。
static QUEUE_ACTIVE: AtomicBool = AtomicBool::new(false);
/// pita が全表示でフォーカスを持ちうる状態か（キュー編集中は素通し）。
/// インジケータ表示中は false。
static FULL_VISIBLE: AtomicBool = AtomicBool::new(false);
static DOUBLE_CTRL_ENABLED: AtomicBool = AtomicBool::new(true);
static DOUBLE_CTRL_INTERVAL_MS: AtomicU64 = AtomicU64::new(400);

static CTRL_DOWN: AtomicBool = AtomicBool::new(false);
static SHIFT_DOWN: AtomicBool = AtomicBool::new(false);
static V_DOWN: AtomicBool = AtomicBool::new(false);
static Z_DOWN: AtomicBool = AtomicBool::new(false);
static ESC_DOWN: AtomicBool = AtomicBool::new(false);
static LAST_CTRL_PRESS: AtomicU64 = AtomicU64::new(0);
static PENDING: AtomicBool = AtomicBool::new(false);

const VK_Z: u32 = 0x5A;

/// フックからメインへ送るメッセージ（WM_APP 帯）。
pub const WM_APP_TOGGLE: u32 = 0x8000 + 1; // Ctrl2回押し / 代替キー / トレイ左クリック
pub const WM_APP_SHOW: u32 = 0x8000 + 2; // 単一起動の2回目・トレイ「表示する」
pub const WM_APP_FIFO_PASTE: u32 = 0x8000 + 3;
pub const WM_APP_FIFO_UNDO: u32 = 0x8000 + 4;
pub const WM_APP_FIFO_STOP: u32 = 0x8000 + 5;
pub const WM_APP_TRAY: u32 = 0x8000 + 6;

pub fn set_main_hwnd(hwnd: HWND) {
    MAIN_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
}

pub fn set_queue_active(active: bool) {
    QUEUE_ACTIVE.store(active, Ordering::SeqCst);
    if !active {
        V_DOWN.store(false, Ordering::SeqCst);
        Z_DOWN.store(false, Ordering::SeqCst);
        ESC_DOWN.store(false, Ordering::SeqCst);
    }
}

pub fn set_full_visible(visible: bool) {
    FULL_VISIBLE.store(visible, Ordering::SeqCst);
}

pub fn set_double_ctrl(enabled: bool, interval_ms: u64) {
    DOUBLE_CTRL_ENABLED.store(enabled, Ordering::SeqCst);
    DOUBLE_CTRL_INTERVAL_MS.store(interval_ms.clamp(150, 1000), Ordering::SeqCst);
    if !enabled {
        PENDING.store(false, Ordering::SeqCst);
    }
}

fn post(msg: u32) {
    let hwnd = MAIN_HWND.load(Ordering::SeqCst);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut core::ffi::c_void)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

/// pita 自身がフォアグラウンドか（全表示で編集中の入力を横取りしない）。
fn pita_focused() -> bool {
    if !FULL_VISIBLE.load(Ordering::SeqCst) {
        return false;
    }
    let main = MAIN_HWND.load(Ordering::SeqCst);
    if main == 0 {
        return false;
    }
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.0 as isize == main {
        return true;
    }
    // 子コントロールがフォーカスを持つ場合もフォアグラウンドはメイン。
    // 念のため同一プロセス判定も入れる。
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(foreground, Some(&mut pid));
    }
    pid != 0 && pid == std::process::id()
}

unsafe extern "system" fn hook_proc(n_code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT {
    if n_code >= 0 {
        let info = unsafe { &*(l_param.0 as *const KBDLLHOOKSTRUCT) };
        let vk = info.vkCode;
        let msg = w_param.0 as u32;
        let is_ctrl = vk == VK_CONTROL.0 as u32
            || vk == VK_LCONTROL.0 as u32
            || vk == VK_RCONTROL.0 as u32;
        let is_shift = vk == VK_SHIFT.0 as u32
            || vk == VK_LSHIFT.0 as u32
            || vk == VK_RSHIFT.0 as u32;
        if is_shift {
            SHIFT_DOWN.store(msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN, Ordering::SeqCst);
        }
        if msg == WM_KEYUP || msg == WM_SYSKEYUP {
            if vk == VK_V.0 as u32 {
                V_DOWN.store(false, Ordering::SeqCst);
            } else if vk == VK_Z {
                Z_DOWN.store(false, Ordering::SeqCst);
            } else if vk == VK_ESCAPE.0 as u32 {
                ESC_DOWN.store(false, Ordering::SeqCst);
            }
        }

        // FIFO/LIFO モード中の横取り（クリボー式）。
        // 合成入力（自分が送る Ctrl+V）と pita 編集中の入力は素通し。
        let injected = info.flags.0 & LLKHF_INJECTED.0 != 0;
        if QUEUE_ACTIVE.load(Ordering::SeqCst)
            && !injected
            && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN)
            && !pita_focused()
        {
            let ctrl = CTRL_DOWN.load(Ordering::SeqCst);
            let shift = SHIFT_DOWN.load(Ordering::SeqCst);
            if ctrl && !shift && vk == VK_V.0 as u32 {
                // 押しっぱなしのリピートでは進めない（1回の押下で1件）
                if !V_DOWN.swap(true, Ordering::SeqCst) {
                    PENDING.store(false, Ordering::SeqCst);
                    post(WM_APP_FIFO_PASTE);
                }
                return LRESULT(1);
            }
            if ctrl && shift && vk == VK_Z {
                if !Z_DOWN.swap(true, Ordering::SeqCst) {
                    post(WM_APP_FIFO_UNDO);
                }
                return LRESULT(1);
            }
            if !ctrl && vk == VK_ESCAPE.0 as u32 {
                if !ESC_DOWN.swap(true, Ordering::SeqCst) {
                    post(WM_APP_FIFO_STOP);
                }
                return LRESULT(1);
            }
        }

        if is_ctrl && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) {
            // キーリピート（押しっぱなし）は無視する
            if !CTRL_DOWN.swap(true, Ordering::SeqCst) {
                if !DOUBLE_CTRL_ENABLED.load(Ordering::SeqCst) {
                    PENDING.store(false, Ordering::SeqCst);
                } else {
                    let now = unsafe { GetTickCount64() };
                    let last = LAST_CTRL_PRESS.load(Ordering::SeqCst);
                    let interval = DOUBLE_CTRL_INTERVAL_MS.load(Ordering::SeqCst);
                    if PENDING.load(Ordering::SeqCst) && now.saturating_sub(last) <= interval {
                        PENDING.store(false, Ordering::SeqCst);
                        LAST_CTRL_PRESS.store(0, Ordering::SeqCst);
                        post(WM_APP_TOGGLE);
                    } else {
                        PENDING.store(true, Ordering::SeqCst);
                        LAST_CTRL_PRESS.store(now, Ordering::SeqCst);
                    }
                }
            }
        } else if is_ctrl && (msg == WM_KEYUP || msg == WM_SYSKEYUP) {
            CTRL_DOWN.store(false, Ordering::SeqCst);
        } else if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            // Ctrl の間に他のキーが押されたら2回押しではない
            PENDING.store(false, Ordering::SeqCst);
        }
    }
    unsafe { CallNextHookEx(None, n_code, w_param, l_param) }
}

/// フックを設置する。UI スレッドから呼ぶこと（メッセージループで呼ばれる）。
pub fn install() -> Option<HHOOK> {
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(hook_proc),
            Some(HINSTANCE(module.0)),
            0,
        )
        .ok()
    }
}

pub fn uninstall(hook: HHOOK) {
    unsafe {
        let _ = UnhookWindowsHookEx(hook);
    }
}

fn key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if key_up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// 貼り付け先へ Ctrl+V を送る。合成入力なのでフックは素通しする。
pub fn send_ctrl_v() {
    let inputs = [
        // Alt 併用選択の直後は Alt が押されたままのことがある。先に離して
        // Ctrl+Alt+V にならないようにする（離れていれば無害）
        key_input(VK_MENU, true),
        key_input(VK_CONTROL, false),
        key_input(VK_V, false),
        key_input(VK_V, true),
        key_input(VK_CONTROL, true),
    ];
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

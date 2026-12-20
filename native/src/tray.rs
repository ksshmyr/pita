//! トレイ常駐（Shell_NotifyIconW）と右クリックメニュー。
//!
//! 現行 Tauri 版のトレイ仕様: 左クリックで表示/非表示、右クリックで
//! 表示・一時停止/再開・終了。一時停止中はツールチップとメニュー文言で分かる。
//! ネイティブ版では設定・自動起動・FIFO/LIFO 開始もメニューに置く
//! （ウィンドウを開かなくても届く入口。使わない項目は状態で出し分ける）。

use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, PostMessageW,
    SetForegroundWindow, TrackPopupMenu, HICON, IDI_APPLICATION, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL,
};

use crate::hook::WM_APP_TRAY;

pub const TRAY_UID: u32 = 1;

pub const MENU_SHOW: usize = 2001;
pub const MENU_TOGGLE_PAUSE: usize = 2002;
pub const MENU_FIFO: usize = 2003;
pub const MENU_LIFO: usize = 2004;
pub const MENU_SETTINGS: usize = 2005;
pub const MENU_AUTOSTART: usize = 2006;
pub const MENU_QUIT: usize = 2007;

fn tip_text(paused: bool) -> &'static str {
    if paused {
        "pita（一時停止中：コピーは記録されません）"
    } else {
        "pita（監視中）"
    }
}

fn make_data(hwnd: HWND, paused: bool) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY,
        // TODO: 専用アイコン（.ico リソース）を用意したら差し替える。
        // 現状はシステム標準アイコンで常駐だけ成立させる。
        hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or(HICON::default()),
        ..Default::default()
    };
    let tip: Vec<u16> = tip_text(paused).encode_utf16().collect();
    let n = tip.len().min(data.szTip.len() - 1);
    data.szTip[..n].copy_from_slice(&tip[..n]);
    data
}

pub fn add(hwnd: HWND, paused: bool) -> bool {
    let data = make_data(hwnd, paused);
    unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() }
}

pub fn update_tip(hwnd: HWND, paused: bool) {
    let data = make_data(hwnd, paused);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

pub fn remove(hwnd: HWND) {
    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

/// 右クリックメニューを出して選択された項目 ID を返す（0 = 取消）。
pub fn show_menu(hwnd: HWND, paused: bool, queue_active: bool, autostart: bool) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, w!("表示する"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_TOGGLE_PAUSE,
            if paused {
                w!("監視を再開する")
            } else {
                w!("監視を一時停止する")
            },
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        if !queue_active {
            let _ = AppendMenuW(menu, MF_STRING, MENU_FIFO, w!("FIFO開始（コピーで集める）"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_LIFO, w!("LIFO開始（コピーで集める）"));
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        }
        let _ = AppendMenuW(menu, MF_STRING, MENU_SETTINGS, w!("設定"));
        let _ = AppendMenuW(
            menu,
            if autostart {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            },
            MENU_AUTOSTART,
            w!("Windows起動時に自動で起動する"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, w!("終了する"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // メニューがフォーカスを失ったら閉じるための作法
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        // メニュー終了後の定型（次回クリックを拾えるように）
        let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
        cmd.0 as usize
    }
}

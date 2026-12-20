//! pita Win32 ネイティブ版シェル（UI・フック・トレイ・監視）。
//!
//! 現行 Tauri 版の仕様を Win32 標準コントロールで再現する:
//!   - 420x560、墨色と生成り、高密度。使われないボタンは隠す（任天堂方式）
//!   - 検索 EDIT + owner-draw ListBox（画像サムネイル・クイックキー・メタ情報）
//!   - クリップボード監視（AddClipboardFormatListener + secret 形式除外 +
//!     コピー元取得によるアプリ単位除外）
//!   - 低レベルフック: Ctrl 2回押し呼び出し、FIFO/LIFO 中のみ Ctrl+V 横取り、
//!     Ctrl+Shift+Z で1件戻す、Esc でモード終了
//!   - 自動貼り付け（SendInput Ctrl+V、Alt 併用で逆転）、Alt+キー 1キー選択、
//!     Ctrl/Shift+クリック・Ctrl+Space のまとめ選択
//!   - トレイ常駐・右クリックメニュー・自動起動・単一起動・呼び出しキー変更
//!
//! core/ との接続（2026-12-20 時点）:
//!   - 接続済み: 除外判定（core::exclude / core::app_exclude）、
//!     定型文マクロ展開（core::macro_expand）、履歴の保存・読込
//!     （storage: DPAPI history.dpapi。テキスト項目のみ、画像は保持して書き戻す）
//!   - 未接続: 履歴・検索・キューは `model` のシェル側表現
//!     （core::history / core::fifo と仕様は同一。画像が core=PNG data URL、
//!     シェル=DIB のため、変換境界を決めるのは統合担当）

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard_io;
mod clipboard_secret;
mod hook;
mod model;
mod settings;
mod tray;

use std::ffi::c_void;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::{
    core::*,
    Win32::Foundation::*,
    Win32::Graphics::Gdi::*,
    Win32::System::DataExchange::{
        AddClipboardFormatListener, RemoveClipboardFormatListener,
    },
    Win32::System::LibraryLoader::GetModuleHandleW,
    Win32::System::SystemInformation::GetLocalTime,
    Win32::System::SystemServices::{
        SS_CENTER, SS_CENTERIMAGE, SS_ENDELLIPSIS, SS_LEFT, SS_NOPREFIX,
    },
    Win32::System::Threading::CreateMutexW,
    Win32::UI::Controls::*,
    Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow},
    Win32::UI::Input::KeyboardAndMouse::*,
    Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass},
    Win32::UI::WindowsAndMessaging::*,
};

use clipboard_io::{ClipboardContent, ClipboardSource};
use pita_native_win32::core::{app_exclude as core_app, exclude as core_exclude, macro_expand};
use pita_native_win32::storage;
use model::{History, Item, ItemKind, Queue, QueueMode, SortMode};
use settings::{DisplayPosition, Settings, SummonHotkey, AUTOSTART_ARG};

// ---- 配色: 既存 pita UI v3（墨色と生成り・ライト） ----
const BG: (u8, u8, u8) = (0xf3, 0xee, 0xe3);
const SURFACE: (u8, u8, u8) = (0xfa, 0xf6, 0xec);
const SUMI: (u8, u8, u8) = (0x26, 0x22, 0x1c);
const MUTED: (u8, u8, u8) = (0x57, 0x50, 0x46);
const BORDER: (u8, u8, u8) = (0xd6, 0xcd, 0xb8);
const ON_SUMI: (u8, u8, u8) = SURFACE;
const SELECTED_BG: (u8, u8, u8) = (0xe8, 0xdf, 0xc8);

// ---- コントロール ID ----
const ID_EDIT: i32 = 1001;
const ID_LIST: i32 = 1002;
const ID_STATUS: i32 = 1003;
const ID_CLEAR_SEARCH: i32 = 1004;
const ID_SORT: i32 = 1005;
const ID_SETTINGS_BTN: i32 = 1006;
const ID_JOIN: i32 = 1010;
const ID_FIFO_SEL: i32 = 1011;
const ID_LIFO_SEL: i32 = 1012;
const ID_LINES: i32 = 1013;
const ID_CLEAR_SEL: i32 = 1014;
const ID_QUEUE_LABEL: i32 = 1020;
const ID_QUEUE_PASTE: i32 = 1021;
const ID_QUEUE_UNDO: i32 = 1022;
const ID_QUEUE_JOIN: i32 = 1023;
const ID_QUEUE_TOGGLE_LIST: i32 = 1024;
const ID_QUEUE_STOP: i32 = 1025;
const ID_PAUSED_LABEL: i32 = 1030;
const ID_RESUME: i32 = 1031;
const ID_EMPTY: i32 = 1032;
// 設定画面（文字のみ）
const ID_SET_PAUSED: i32 = 1101;
const ID_SET_AUTOPASTE: i32 = 1102;
const ID_SET_AUTOSTART: i32 = 1103;
const ID_SET_DOUBLE_CTRL: i32 = 1104;
const ID_SET_PLAIN: i32 = 1105;
const ID_SET_POSITION: i32 = 1106;
const ID_SET_HOTKEY: i32 = 1107;
const ID_SET_HOTKEY_RESET: i32 = 1108;
const ID_SET_INTERVAL_MINUS: i32 = 1109;
const ID_SET_INTERVAL_PLUS: i32 = 1110;
const ID_SET_INTERVAL_LABEL: i32 = 1111;
const ID_SET_PATTERNS: i32 = 1112;
const ID_SET_APP_RULES: i32 = 1113;
const ID_SET_NOTE: i32 = 1114;
const ID_SET_CLOSE: i32 = 1115;
const ID_SET_PATTERNS_LABEL: i32 = 1116;
const ID_SET_APP_LABEL: i32 = 1117;
// 行の右クリックメニュー
const MENU_ROW_PIN: usize = 3001;
const MENU_ROW_SELECT: usize = 3002;
const MENU_ROW_DELETE: usize = 3003;

const HOTKEY_ID: i32 = 1;
const TIMER_NOTICE: usize = 1;
const TIMER_SAVE: usize = 2;
const CLASS_NAME: PCWSTR = w!("pita-native-win32");

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListMode {
    History,
    Queue,
}

struct App {
    instance: HINSTANCE,
    hwnd: HWND,
    edit: HWND,
    list: HWND,
    status: HWND,
    clear_search: HWND,
    sort_btn: HWND,
    settings_btn: HWND,
    join_btn: HWND,
    fifo_btn: HWND,
    lifo_btn: HWND,
    lines_btn: HWND,
    clear_sel_btn: HWND,
    queue_label: HWND,
    queue_paste_btn: HWND,
    queue_undo_btn: HWND,
    queue_join_btn: HWND,
    queue_toggle_btn: HWND,
    queue_stop_btn: HWND,
    paused_label: HWND,
    resume_btn: HWND,
    empty_label: HWND,
    // 設定画面のコントロール
    set_controls: Vec<HWND>,
    set_paused: HWND,
    set_autopaste: HWND,
    set_autostart: HWND,
    set_double_ctrl: HWND,
    set_plain: HWND,
    set_position: HWND,
    set_hotkey: HWND,
    set_interval_label: HWND,
    set_patterns: HWND,
    set_app_rules: HWND,

    font: HFONT,
    font_small: HFONT,
    brush_bg: HBRUSH,
    brush_surface: HBRUSH,
    brush_sumi: HBRUSH,
    brush_border: HBRUSH,
    brush_selected: HBRUSH,
    dpi: u32,

    settings: Settings,
    sort_mode: SortMode,
    history: History,
    visible: Vec<u64>,
    selected: Vec<u64>,
    anchor: Option<usize>,
    queue: Option<Queue>,
    list_mode: ListMode,
    indicator: bool,
    show_settings: bool,
    capturing_hotkey: bool,
    hotkey_registered: bool,
    composing: bool,
    last_written_seq: u32,
    last_seen_text: Option<String>,
    undo_removed: Option<(Item, usize)>,
    prev_position: Option<(i32, i32)>,
    notice: String,
    mouse_down_index: Option<usize>,
    taskbar_created_msg: u32,
    hook_handle: Option<HHOOK>,
    quitting: bool,
    history_dirty: bool,
    /// 読み込んだ画像項目（PNG data URL 形式）。シェルは DIB で扱うため
    /// 表示はせず、保存時に元の位置へ戻して消さないようにする。
    /// TODO(core接続): DIB⇔PNG 変換が入ったら表示・保存とも統合する。
    preserved_image_items: Vec<(usize, storage::HistoryItem)>,
}

impl App {
    fn new(instance: HINSTANCE) -> Self {
        let settings = Settings::load();
        let sort_mode = match settings.sort_mode_dword {
            1 => SortMode::Frequent,
            2 => SortMode::Snippets,
            _ => SortMode::Recent,
        };
        Self {
            instance,
            hwnd: HWND::default(),
            edit: HWND::default(),
            list: HWND::default(),
            status: HWND::default(),
            clear_search: HWND::default(),
            sort_btn: HWND::default(),
            settings_btn: HWND::default(),
            join_btn: HWND::default(),
            fifo_btn: HWND::default(),
            lifo_btn: HWND::default(),
            lines_btn: HWND::default(),
            clear_sel_btn: HWND::default(),
            queue_label: HWND::default(),
            queue_paste_btn: HWND::default(),
            queue_undo_btn: HWND::default(),
            queue_join_btn: HWND::default(),
            queue_toggle_btn: HWND::default(),
            queue_stop_btn: HWND::default(),
            paused_label: HWND::default(),
            resume_btn: HWND::default(),
            empty_label: HWND::default(),
            set_controls: Vec::new(),
            set_paused: HWND::default(),
            set_autopaste: HWND::default(),
            set_autostart: HWND::default(),
            set_double_ctrl: HWND::default(),
            set_plain: HWND::default(),
            set_position: HWND::default(),
            set_hotkey: HWND::default(),
            set_interval_label: HWND::default(),
            set_patterns: HWND::default(),
            set_app_rules: HWND::default(),
            font: HFONT::default(),
            font_small: HFONT::default(),
            brush_bg: HBRUSH::default(),
            brush_surface: HBRUSH::default(),
            brush_sumi: HBRUSH::default(),
            brush_border: HBRUSH::default(),
            brush_selected: HBRUSH::default(),
            dpi: 96,
            settings,
            sort_mode,
            history: History::default(),
            visible: Vec::new(),
            selected: Vec::new(),
            anchor: None,
            queue: None,
            list_mode: ListMode::History,
            indicator: false,
            show_settings: false,
            capturing_hotkey: false,
            hotkey_registered: false,
            composing: false,
            last_written_seq: 0,
            last_seen_text: None,
            undo_removed: None,
            prev_position: None,
            notice: String::new(),
            mouse_down_index: None,
            taskbar_created_msg: 0,
            hook_handle: None,
            quitting: false,
            history_dirty: false,
            preserved_image_items: Vec::new(),
        }
    }
}

fn rgb(c: (u8, u8, u8)) -> COLORREF {
    COLORREF(c.0 as u32 | (c.1 as u32) << 8 | (c.2 as u32) << 16)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn scale(v: i32, dpi: u32) -> i32 {
    v * dpi as i32 / 96
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

unsafe fn app_ptr(hwnd: HWND) -> *mut App {
    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App
}

unsafe fn make_font(dpi: u32, size: i32) -> HFONT {
    CreateFontW(
        -scale(size, dpi),
        0,
        0,
        0,
        FW_NORMAL.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
        w!("Yu Gothic UI"),
    )
}

unsafe fn set_text(hwnd: HWND, text: &str) {
    let _ = SetWindowTextW(hwnd, PCWSTR(wide(text).as_ptr()));
}

unsafe fn get_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd).max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    let got = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
    String::from_utf16_lossy(&buf[..got])
}

unsafe fn show(hwnd: HWND, visible: bool) {
    let _ = ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
}

unsafe fn is_checked(hwnd: HWND) -> bool {
    SendMessageW(hwnd, BM_GETCHECK, None, None).0 == BST_CHECKED.0 as isize
}

unsafe fn set_checked(hwnd: HWND, checked: bool) {
    SendMessageW(
        hwnd,
        BM_SETCHECK,
        Some(WPARAM(if checked {
            BST_CHECKED.0 as usize
        } else {
            BST_UNCHECKED.0 as usize
        })),
        None,
    );
}

fn key_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

/// 一時通知をフッタに出す（3秒で通常表示へ戻る）。
unsafe fn flash(parent: HWND, message: &str) {
    let app = &mut *app_ptr(parent);
    app.notice = message.to_string();
    let status = app.status;
    set_text(status, message);
    let _ = SetTimer(Some(parent), TIMER_NOTICE, 3000, None);
}

unsafe fn refresh_status(parent: HWND) {
    let app = &*app_ptr(parent);
    if !app.notice.is_empty() {
        return;
    }
    let query = get_text(app.edit);
    let total = app.history.filtered_count(app.sort_mode, &query);
    let shown = app.visible.len();
    let count = if total > shown {
        format!("{shown}/{total}件")
    } else {
        format!("{total}件")
    };
    let mut text = count;
    if app.settings.paused {
        text.push_str(" · 監視停止中");
    }
    if let Some(queue) = &app.queue {
        text.push_str(&format!(
            " · {} 残り{}件",
            queue.mode.label(),
            queue.remaining()
        ));
    }
    text.push_str(if app.settings.auto_paste {
        " · Enter 貼る · Alt+キー 即選択"
    } else {
        " · Enter コピー · Alt+キー 即選択"
    });
    set_text(app.status, &text);
    set_text(app.sort_btn, app.sort_mode.label());
}

/// 検索欄の文字列で絞り込み、ListBox を作り直す。
/// キューリスト表示中はキューの中身を並べる。
unsafe fn refilter(parent: HWND) {
    let (edit, list, list_mode) = {
        let app = &*app_ptr(parent);
        (app.edit, app.list, app.list_mode)
    };
    let query = get_text(edit);
    let cursor_before = SendMessageW(list, LB_GETCURSEL, None, None).0;

    let (strings, visible): (Vec<String>, Vec<u64>) = {
        let app = &mut *app_ptr(parent);
        match list_mode {
            ListMode::History => {
                let visible = app.history.visible_ids(app.sort_mode, &query);
                let strings = visible
                    .iter()
                    .map(|id| {
                        app.history
                            .get(*id)
                            .map(|i| i.first_line())
                            .unwrap_or_default()
                    })
                    .collect();
                (strings, visible)
            }
            ListMode::Queue => {
                let strings = app
                    .queue
                    .as_ref()
                    .map(|q| q.items.iter().map(model::preview).collect())
                    .unwrap_or_default();
                (strings, Vec::new())
            }
        }
    };
    {
        let app = &mut *app_ptr(parent);
        if list_mode == ListMode::History {
            app.visible = visible;
        }
    }

    SendMessageW(list, WM_SETREDRAW, Some(WPARAM(0)), None);
    SendMessageW(list, LB_RESETCONTENT, None, None);
    for s in &strings {
        SendMessageW(
            list,
            LB_ADDSTRING,
            None,
            Some(LPARAM(wide(s).as_ptr() as isize)),
        );
    }
    if !strings.is_empty() {
        let sel = if cursor_before < 0 {
            // キュー表示では「次」の行にカーソルを置く
            let app = &*app_ptr(parent);
            match (list_mode, &app.queue) {
                (ListMode::Queue, Some(q)) => q.index.min(strings.len() - 1) as isize,
                _ => 0,
            }
        } else {
            cursor_before.min(strings.len() as isize - 1)
        };
        SendMessageW(list, LB_SETCURSEL, Some(WPARAM(sel as usize)), None);
    }
    SendMessageW(list, WM_SETREDRAW, Some(WPARAM(1)), None);
    let _ = InvalidateRect(Some(list), None, true);

    update_bars(parent);
    refresh_status(parent);
}

/// 任天堂方式: 状態に応じて使えるボタンだけ出す。
unsafe fn update_bars(parent: HWND) {
    let app = &*app_ptr(parent);
    let query = get_text(app.edit);
    show(app.clear_search, !query.is_empty() && !app.indicator);

    let sel_count = app.selected.len();
    let show_actions =
        sel_count > 0 && !app.indicator && !app.show_settings && app.list_mode == ListMode::History;
    for btn in [app.join_btn, app.fifo_btn, app.lifo_btn, app.clear_sel_btn] {
        show(btn, show_actions);
    }
    // 「1行ずつ」は単独選択の複数行テキストのときだけ
    let show_lines = show_actions
        && sel_count == 1
        && app
            .history
            .get(app.selected[0])
            .map(|i| i.kind == ItemKind::Text && i.line_count() > 1)
            .unwrap_or(false);
    show(app.lines_btn, show_lines);
    if show_actions {
        set_text(
            app.join_btn,
            &format!(
                "{}件をまとめて{}",
                sel_count,
                if app.settings.auto_paste {
                    "貼る"
                } else {
                    "コピー"
                }
            ),
        );
    }

    let queue = &app.queue;
    let show_queue = queue.is_some() && !app.show_settings;
    show(app.queue_label, show_queue);
    show(app.queue_stop_btn, show_queue && !app.indicator);
    show(app.queue_toggle_btn, show_queue && !app.indicator);
    if let Some(q) = queue {
        let next = q
            .current()
            .map(model::preview)
            .unwrap_or_else(|| "コピーすると集まります".to_string());
        set_text(
            app.queue_label,
            &format!("{} 残り{}件 · 次 {}", q.mode.label(), q.remaining(), next),
        );
        show(app.queue_paste_btn, !app.indicator && q.current().is_some());
        show(app.queue_undo_btn, !app.indicator && q.index > 0);
        show(app.queue_join_btn, !app.indicator && q.remaining() >= 2);
        set_text(
            app.queue_toggle_btn,
            if app.list_mode == ListMode::Queue {
                "履歴を見る"
            } else {
                "キューを見る"
            },
        );
    } else {
        for btn in [
            app.queue_paste_btn,
            app.queue_undo_btn,
            app.queue_join_btn,
        ] {
            show(btn, false);
        }
    }

    let show_paused = app.settings.paused && !app.indicator && !app.show_settings;
    show(app.paused_label, show_paused);
    show(app.resume_btn, show_paused);

    // 空状態の説明（リストの上に重ねる）
    let list_empty = SendMessageW(app.list, LB_GETCOUNT, None, None).0 <= 0;
    let show_empty = list_empty && !app.show_settings;
    show(app.empty_label, show_empty);
    if show_empty {
        let text = if app.list_mode == ListMode::Queue {
            "キューは空です。コピーすると集まります。".to_string()
        } else if !query.is_empty() {
            format!("「{query}」に当たるものはありません。\nEscで検索をクリア")
        } else if app.sort_mode == SortMode::Snippets
            && !app.history.items.iter().any(|i| i.pinned)
        {
            "定型文はまだありません。\n履歴の行で Ctrl+P を押すと作れます。".to_string()
        } else if app.history.items.is_empty() {
            format!(
                "コピーすると、ここに溜まります。\n{}で呼び出し · タイプで検索 · ↑↓で選んで Enter で貼り付け",
                if app.settings.double_ctrl_enabled {
                    format!("Ctrl 2回押し（代替: {}）", app.settings.summon.label())
                } else {
                    app.settings.summon.label()
                }
            )
        } else {
            String::new()
        };
        set_text(app.empty_label, &text);
    }
    layout(parent);
}

/// クライアント領域に 検索 / バー類 / リスト（または設定）/ フッタ を積む。
unsafe fn layout(parent: HWND) {
    let app = &*app_ptr(parent);
    if app.edit.0.is_null() {
        return;
    }
    let mut rc = RECT::default();
    if GetClientRect(parent, &mut rc).is_err() {
        return;
    }
    let dpi = app.dpi;
    let margin = scale(10, dpi);
    let gap = scale(6, dpi);
    let w = (rc.right - rc.left - margin * 2).max(0);
    let mut y = margin;

    if app.indicator {
        // モード表示: キューの見出しと中身だけ（クリック透過・フォーカスなし）
        let label_h = scale(24, dpi);
        let _ = MoveWindow(app.queue_label, margin, y, w, label_h, true);
        y += label_h + gap;
        let list_h = (rc.bottom - rc.top - y - margin).max(0);
        let _ = MoveWindow(app.list, margin, y, w, list_h, true);
        let _ = MoveWindow(app.empty_label, margin, y, w, list_h, true);
        return;
    }

    // 検索行（クリアボタンはクエリがあるときだけ場所を取る）
    let edit_h = scale(34, dpi);
    let clear_w = if IsWindowVisible(app.clear_search).as_bool() {
        scale(30, dpi)
    } else {
        0
    };
    let _ = MoveWindow(app.edit, margin, y, w - clear_w, edit_h, true);
    if clear_w > 0 {
        let _ = MoveWindow(app.clear_search, margin + w - clear_w, y, clear_w, edit_h, true);
    }
    y += edit_h + gap;

    let bar_h = scale(28, dpi);
    if IsWindowVisible(app.paused_label).as_bool() {
        let resume_w = scale(76, dpi);
        let _ = MoveWindow(app.paused_label, margin, y, w - resume_w - gap, bar_h, true);
        let _ = MoveWindow(app.resume_btn, margin + w - resume_w, y, resume_w, bar_h, true);
        y += bar_h + gap;
    }
    if IsWindowVisible(app.queue_label).as_bool() {
        let _ = MoveWindow(app.queue_label, margin, y, w, scale(22, dpi), true);
        y += scale(22, dpi) + gap;
        // キュー操作ボタン列（見えているものだけ詰める）
        let buttons = [
            (app.queue_paste_btn, 92),
            (app.queue_undo_btn, 76),
            (app.queue_join_btn, 92),
            (app.queue_toggle_btn, 92),
            (app.queue_stop_btn, 92),
        ];
        let mut x = margin;
        let mut any = false;
        for (btn, bw) in buttons {
            if IsWindowVisible(btn).as_bool() {
                let bw = scale(bw, dpi);
                let _ = MoveWindow(btn, x, y, bw, bar_h, true);
                x += bw + gap;
                any = true;
            }
        }
        if any {
            y += bar_h + gap;
        }
    }
    if IsWindowVisible(app.join_btn).as_bool() {
        let buttons = [
            (app.join_btn, 132),
            (app.fifo_btn, 76),
            (app.lifo_btn, 64),
            (app.lines_btn, 72),
            (app.clear_sel_btn, 76),
        ];
        let mut x = margin;
        for (btn, bw) in buttons {
            if IsWindowVisible(btn).as_bool() {
                let bw = scale(bw, dpi);
                let _ = MoveWindow(btn, x, y, bw, bar_h, true);
                x += bw + gap;
            }
        }
        y += bar_h + gap;
    }

    let footer_h = scale(26, dpi);
    let body_h = (rc.bottom - rc.top - y - gap - footer_h - margin).max(0);
    if app.show_settings {
        layout_settings(parent, margin, y, w, body_h);
    } else {
        let _ = MoveWindow(app.list, margin, y, w, body_h, true);
        let _ = MoveWindow(app.empty_label, margin, y, w, body_h, true);
    }
    let footer_y = y + body_h + gap;
    let sort_w = scale(84, dpi);
    let settings_w = scale(56, dpi);
    let _ = MoveWindow(app.sort_btn, margin, footer_y, sort_w, footer_h, true);
    let _ = MoveWindow(
        app.status,
        margin + sort_w + gap,
        footer_y,
        (w - sort_w - settings_w - gap * 2).max(0),
        footer_h,
        true,
    );
    let _ = MoveWindow(
        app.settings_btn,
        margin + w - settings_w,
        footer_y,
        settings_w,
        footer_h,
        true,
    );
}

/// 設定画面（文字のみ）。チェック・ボタン・複数行EDITを縦に積む。
unsafe fn layout_settings(parent: HWND, x: i32, mut y: i32, w: i32, body_h: i32) {
    let app = &*app_ptr(parent);
    let dpi = app.dpi;
    let row_h = scale(24, dpi);
    let gap = scale(4, dpi);
    let bottom = y + body_h;
    macro_rules! place {
        ($hwnd:expr, $h:expr, $width:expr) => {{
            let _ = MoveWindow($hwnd, x, y, $width, $h, true);
            y += $h + gap;
        }};
    }
    // チェックボックス列は set_controls の先頭5つ
    for hwnd in [
        app.set_paused,
        app.set_autopaste,
        app.set_autostart,
        app.set_double_ctrl,
        app.set_plain,
    ] {
        place!(hwnd, row_h, w);
    }
    // 表示位置・呼び出しキー・間隔はボタン行
    let half = (w - gap) / 2;
    let _ = MoveWindow(app.set_position, x, y, half, scale(28, dpi), true);
    let _ = MoveWindow(
        app.set_hotkey,
        x + half + gap,
        y,
        w - half - gap,
        scale(28, dpi),
        true,
    );
    y += scale(28, dpi) + gap;
    // 間隔: ラベル + − / ＋ 、右に既定に戻す
    let label_w = scale(150, dpi);
    let btn_w = scale(36, dpi);
    let reset_w = scale(110, dpi);
    let _ = MoveWindow(app.set_interval_label, x, y, label_w, row_h, true);
    // set_controls: [.., position, hotkey, reset, minus, plus, interval_label, ...]
    let minus = app.set_controls[8];
    let plus = app.set_controls[9];
    let reset = app.set_controls[7];
    let _ = MoveWindow(minus, x + label_w + gap, y, btn_w, row_h, true);
    let _ = MoveWindow(plus, x + label_w + gap * 2 + btn_w, y, btn_w, row_h, true);
    let _ = MoveWindow(reset, x + w - reset_w, y, reset_w, row_h, true);
    y += row_h + gap;

    let patterns_label = app.set_controls[13];
    let app_label = app.set_controls[14];
    let note = app.set_controls[11];
    let close = app.set_controls[12];
    place!(patterns_label, scale(20, dpi), w);
    let patterns_h = scale(56, dpi);
    place!(app.set_patterns, patterns_h, w);
    place!(app_label, scale(20, dpi), w);
    let rules_h = scale(44, dpi);
    place!(app.set_app_rules, rules_h, w);
    // 残りは注記と閉じるボタン
    let close_h = scale(28, dpi);
    let note_h = (bottom - y - close_h - gap).max(scale(36, dpi));
    let _ = MoveWindow(note, x, y, w, note_h, true);
    y += note_h + gap;
    let _ = MoveWindow(close, x, y.min(bottom - close_h), scale(120, dpi), close_h, true);
}

unsafe fn cursor_index(parent: HWND) -> Option<usize> {
    let app = &*app_ptr(parent);
    let sel = SendMessageW(app.list, LB_GETCURSEL, None, None).0;
    if sel < 0 {
        None
    } else {
        Some(sel as usize)
    }
}

unsafe fn set_cursor(parent: HWND, index: usize) {
    let app = &*app_ptr(parent);
    let count = SendMessageW(app.list, LB_GETCOUNT, None, None).0;
    if count <= 0 {
        return;
    }
    let index = index.min(count as usize - 1);
    SendMessageW(app.list, LB_SETCURSEL, Some(WPARAM(index)), None);
    // 見える位置までスクロール
    let item_h = SendMessageW(app.list, LB_GETITEMHEIGHT, Some(WPARAM(0)), None)
        .0
        .max(1) as i32;
    let mut rc = RECT::default();
    let _ = GetClientRect(app.list, &mut rc);
    let page = ((rc.bottom - rc.top) / item_h).max(1) as usize;
    let top = SendMessageW(app.list, LB_GETTOPINDEX, None, None).0.max(0) as usize;
    let new_top = if index < top {
        index
    } else if index >= top + page {
        index - page + 1
    } else {
        top
    };
    if new_top != top {
        SendMessageW(app.list, LB_SETTOPINDEX, Some(WPARAM(new_top)), None);
    }
    let _ = InvalidateRect(Some(app.list), None, false);
}

unsafe fn move_cursor(parent: HWND, delta: i32) {
    let app = &*app_ptr(parent);
    let count = SendMessageW(app.list, LB_GETCOUNT, None, None).0;
    if count <= 0 {
        return;
    }
    let cur = cursor_index(parent).unwrap_or(0) as i32;
    let next = (cur + delta).clamp(0, count as i32 - 1);
    set_cursor(parent, next as usize);
}

/// まとめ選択の実行順（コピーした順＝履歴の逆順）の番号。未選択は None。
fn selected_order(app: &App, id: u64) -> Option<usize> {
    let ordered: Vec<u64> = app
        .history
        .items
        .iter()
        .filter(|i| app.selected.contains(&i.id))
        .map(|i| i.id)
        .collect();
    // ordered は新しい順。実行順はその逆
    ordered
        .iter()
        .rev()
        .position(|x| *x == id)
        .map(|p| p + 1)
}

/// 画像サムネイルを DIB から直接描く（StretchDIBits）。
unsafe fn draw_thumbnail(hdc: HDC, item: &Item, rc: RECT) {
    let Some(offset) = clipboard_io::dib_bits_offset(&item.dib) else {
        return;
    };
    let bmi = item.dib.as_ptr() as *const BITMAPINFO;
    let bits = item.dib.as_ptr().add(offset) as *const c_void;
    let src_h = item.image_height;
    // DIB の高さ符号: 正=ボトムアップ。StretchDIBits はそのまま扱えるが、
    // 負の高さ（トップダウン）は絶対値で渡す
    SetStretchBltMode(hdc, HALFTONE);
    let _ = SetBrushOrgEx(hdc, 0, 0, None);
    StretchDIBits(
        hdc,
        rc.left,
        rc.top,
        rc.right - rc.left,
        rc.bottom - rc.top,
        0,
        0,
        item.image_width,
        src_h,
        Some(bits),
        bmi,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
}

/// owner-draw 本体。選択行は墨地、まとめ選択は地色＋番号、画像はサムネイル。
unsafe fn draw_item(parent: HWND, dis: &DRAWITEMSTRUCT) {
    let app = &*app_ptr(parent);
    let rc = dis.rcItem;
    let selected_row = dis.itemState.0 & ODS_SELECTED.0 != 0;
    if dis.itemID == u32::MAX {
        FillRect(dis.hDC, &rc, app.brush_surface);
        return;
    }
    let index = dis.itemID as usize;

    // 行の項目を解決する（履歴 or キュー）
    enum Row<'a> {
        History(&'a Item),
        Queue(&'a Item, usize, usize), // item, position, queue index
    }
    let row = match app.list_mode {
        ListMode::History => match app.visible.get(index).and_then(|id| app.history.get(*id)) {
            Some(item) => Row::History(item),
            None => return,
        },
        ListMode::Queue => match &app.queue {
            Some(q) => match q.items.get(index) {
                Some(item) => Row::Queue(item, index, q.index),
                None => return,
            },
            None => return,
        },
    };
    let (item, queue_state) = match &row {
        Row::History(item) => (*item, None),
        Row::Queue(item, pos, qindex) => (*item, Some((*pos, *qindex))),
    };
    let multi_selected =
        matches!(row, Row::History(_)) && app.selected.contains(&item.id);
    let queue_done = queue_state.map(|(pos, qi)| pos < qi).unwrap_or(false);
    let queue_next = queue_state.map(|(pos, qi)| pos == qi).unwrap_or(false);

    let bg_brush = if selected_row {
        app.brush_sumi
    } else if multi_selected {
        app.brush_selected
    } else {
        app.brush_surface
    };
    FillRect(dis.hDC, &rc, bg_brush);
    // まとめ選択の左バー
    if multi_selected && !selected_row {
        let bar = RECT {
            right: rc.left + scale(3, app.dpi),
            ..rc
        };
        FillRect(dis.hDC, &bar, app.brush_sumi);
    }

    let old_font = SelectObject(dis.hDC, HGDIOBJ(app.font.0));
    SetBkMode(dis.hDC, TRANSPARENT);
    let pad = scale(8, app.dpi);
    let key_w = scale(20, app.dpi);
    let flags = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
    let main_color = if selected_row {
        ON_SUMI
    } else if queue_done {
        MUTED
    } else {
        SUMI
    };
    let sub_color = if selected_row { BORDER } else { MUTED };

    // 左端: クイックキー（履歴）/ 順番（キュー）
    SetTextColor(dis.hDC, rgb(sub_color));
    let left_label = match queue_state {
        Some((pos, qi)) => {
            if pos < qi {
                "済".to_string()
            } else {
                format!("{}", pos - qi + 1)
            }
        }
        None => model::quick_key_for_index(index)
            .map(|c| c.to_string())
            .unwrap_or_default(),
    };
    let mut key_rc = RECT {
        left: rc.left + pad,
        right: rc.left + pad + key_w,
        ..rc
    };
    let mut key_text = wide(&left_label);
    DrawTextW(dis.hDC, &mut key_text, &mut key_rc, flags);

    let mut text_left = rc.left + pad + key_w;
    // 画像サムネイル
    if item.kind == ItemKind::Image {
        let thumb_w = scale(40, app.dpi);
        let thumb_h = (rc.bottom - rc.top - scale(6, app.dpi)).max(1);
        let thumb_rc = RECT {
            left: text_left,
            top: rc.top + scale(3, app.dpi),
            right: text_left + thumb_w,
            bottom: rc.top + scale(3, app.dpi) + thumb_h,
        };
        draw_thumbnail(dis.hDC, item, thumb_rc);
        text_left += thumb_w + pad;
    }

    // 右端メタ情報（ピン・行数・相対時刻・使用回数・選択番号）
    let mut meta_parts: Vec<String> = Vec::new();
    if let Some(order) = if multi_selected {
        selected_order(app, item.id)
    } else {
        None
    } {
        meta_parts.push(format!("[{order}]"));
    }
    if item.pinned {
        meta_parts.push("★".to_string());
    }
    if item.line_count() > 1 {
        meta_parts.push(format!("{}行", item.line_count()));
    }
    meta_parts.push(model::format_relative_time(item.copied_at_ms, now_ms()));
    if item.use_count > 1 {
        meta_parts.push(format!("×{}", item.use_count));
    }
    let meta = meta_parts.join(" ");
    let meta_w = scale(110, app.dpi);
    let old_small = SelectObject(dis.hDC, HGDIOBJ(app.font_small.0));
    SetTextColor(dis.hDC, rgb(sub_color));
    let mut meta_rc = RECT {
        left: rc.right - pad - meta_w,
        right: rc.right - pad,
        ..rc
    };
    let mut meta_text = wide(&meta);
    DrawTextW(
        dis.hDC,
        &mut meta_text,
        &mut meta_rc,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(dis.hDC, HGDIOBJ(app.font.0));

    // 本文（1行目）。キューの次は太字の代わりに「▶」を付ける
    SetTextColor(dis.hDC, rgb(main_color));
    let body = if queue_next {
        format!("▶ {}", item.first_line())
    } else if item.kind == ItemKind::Image {
        format!("画像 {}×{}", item.image_width, item.image_height)
    } else {
        item.first_line()
    };
    // グループ・メモがあれば本文の後ろに添える
    let body = if !item.group.is_empty() || !item.note.is_empty() {
        let extra = [item.group.as_str(), item.note.as_str()]
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
        format!("{body}  （{extra}）")
    } else {
        body
    };
    let mut text_rc = RECT {
        left: text_left,
        right: (rc.right - pad - meta_w - gap_small(app.dpi)).max(text_left),
        ..rc
    };
    let mut text = wide(&body);
    DrawTextW(dis.hDC, &mut text, &mut text_rc, flags);

    if !selected_row {
        let line = RECT {
            top: rc.bottom - 1,
            ..rc
        };
        FillRect(dis.hDC, &line, app.brush_border);
    }
    if dis.itemState.0 & ODS_FOCUS.0 != 0 {
        let focus = RECT {
            left: rc.left + 1,
            top: rc.top + 1,
            right: rc.right - 1,
            bottom: rc.bottom - 1,
        };
        let _ = DrawFocusRect(dis.hDC, &focus);
    }
    SelectObject(dis.hDC, old_font);
    let _ = old_small;
}

fn gap_small(dpi: u32) -> i32 {
    scale(6, dpi)
}

/// 作業領域（タスクバーを除く）からはみ出さないよう寄せる。
fn clamp_to_work_area(pos: (i32, i32), size: (i32, i32), area: RECT) -> (i32, i32) {
    let max_x = area.right - size.0;
    let max_y = area.bottom - size.1;
    (
        pos.0.clamp(area.left, max_x.max(area.left)),
        pos.1.clamp(area.top, max_y.max(area.top)),
    )
}

unsafe fn work_area_at(point: POINT) -> RECT {
    let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        info.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(SM_CYSCREEN),
        }
    }
}

unsafe fn remember_position(parent: HWND) {
    let app = &mut *app_ptr(parent);
    if app.indicator {
        return;
    }
    let mut rc = RECT::default();
    if GetWindowRect(parent, &mut rc).is_ok() {
        app.prev_position = Some((rc.left, rc.top));
    }
}

/// 表示位置モードに従って通常表示の位置を決める。
unsafe fn position_for_show(parent: HWND) {
    let (mode, prev, dpi) = {
        let app = &*app_ptr(parent);
        (app.settings.display_position, app.prev_position, app.dpi)
    };
    let size = (scale(420, dpi), scale(560, dpi));
    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let area = work_area_at(cursor);
    let pos = match mode {
        DisplayPosition::Center => (
            area.left + (area.right - area.left - size.0) / 2,
            area.top + (area.bottom - area.top - size.1) / 2,
        ),
        DisplayPosition::Previous => prev.unwrap_or((
            area.left + (area.right - area.left - size.0) / 2,
            area.top + (area.bottom - area.top - size.1) / 2,
        )),
        DisplayPosition::Cursor => (cursor.x + 12, cursor.y + 12),
    };
    let (x, y) = clamp_to_work_area(pos, size, area);
    let _ = SetWindowPos(
        parent,
        None,
        x,
        y,
        size.0,
        size.1,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

unsafe fn set_exstyle(parent: HWND, indicator: bool) {
    let current = GetWindowLongPtrW(parent, GWL_EXSTYLE);
    let bits = (WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0) as isize;
    let next = if indicator {
        current | bits
    } else {
        current & !bits
    };
    SetWindowLongPtrW(parent, GWL_EXSTYLE, next);
}

/// 通常表示にする（キュー編集中もここ）。検索・選択は前回分を残さない。
unsafe fn show_full(parent: HWND) {
    let (edit, was_indicator, show_settings) = {
        let app = &mut *app_ptr(parent);
        let was = app.indicator;
        app.indicator = false;
        if app.queue.is_none() {
            app.list_mode = ListMode::History;
        }
        (app.edit, was, app.show_settings)
    };
    set_exstyle(parent, false);
    hook::set_full_visible(true);
    // 子コントロールの出し分けを戻す
    {
        let app = &*app_ptr(parent);
        for hwnd in [
            app.edit,
            app.sort_btn,
            app.status,
            app.settings_btn,
        ] {
            show(hwnd, true);
        }
        show(app.list, !show_settings);
        for hwnd in &app.set_controls {
            show(*hwnd, show_settings);
        }
    }
    position_for_show(parent);
    if !show_settings {
        // 呼び出し直しでは前回の検索・選択を残さない
        set_text(edit, "");
        let app = &mut *app_ptr(parent);
        app.selected.clear();
        app.anchor = None;
    }
    let _ = ShowWindow(parent, SW_SHOW);
    let _ = SetForegroundWindow(parent);
    refilter(parent);
    set_cursor(parent, 0);
    let _ = SetFocus(Some(edit));
    let _ = was_indicator;
}

/// FIFO/LIFO モード表示: 右下に小さく、フォーカスもクリックも奪わない。
unsafe fn show_indicator(parent: HWND) {
    remember_position(parent);
    {
        let app = &mut *app_ptr(parent);
        app.indicator = true;
        app.list_mode = ListMode::Queue;
        app.show_settings = false;
    }
    hook::set_full_visible(false);
    {
        let app = &*app_ptr(parent);
        for hwnd in [
            app.edit,
            app.clear_search,
            app.sort_btn,
            app.status,
            app.settings_btn,
            app.join_btn,
            app.fifo_btn,
            app.lifo_btn,
            app.lines_btn,
            app.clear_sel_btn,
            app.paused_label,
            app.resume_btn,
            app.queue_paste_btn,
            app.queue_undo_btn,
            app.queue_join_btn,
            app.queue_toggle_btn,
            app.queue_stop_btn,
        ] {
            show(hwnd, false);
        }
        for hwnd in &app.set_controls {
            show(*hwnd, false);
        }
        show(app.list, true);
        show(app.queue_label, true);
    }
    set_exstyle(parent, true);
    let dpi = (*app_ptr(parent)).dpi;
    let size = (scale(420, dpi), scale(190, dpi));
    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let area = work_area_at(cursor);
    let x = (area.right - size.0 - 12).max(area.left);
    let y = (area.bottom - size.1 - 12).max(area.top);
    let _ = SetWindowPos(parent, None, x, y, size.0, size.1, SWP_NOZORDER | SWP_NOACTIVATE);
    let _ = ShowWindow(parent, SW_SHOWNA);
    refilter(parent);
}

/// 隠れる。キュー中はモード表示へ戻るだけ（貼り付けは続けられる）。
unsafe fn hide_window(parent: HWND) {
    let queue_active = (*app_ptr(parent)).queue.is_some();
    if queue_active {
        show_indicator(parent);
    } else {
        remember_position(parent);
        hook::set_full_visible(false);
        let _ = ShowWindow(parent, SW_HIDE);
        save_settings(parent);
    }
}

unsafe fn toggle_window(parent: HWND) {
    let app = &*app_ptr(parent);
    if app.indicator {
        show_full(parent);
    } else if IsWindowVisible(parent).as_bool() {
        hide_window(parent);
    } else {
        show_full(parent);
    }
}

unsafe fn save_settings(parent: HWND) {
    let app = &mut *app_ptr(parent);
    app.settings.sort_mode_dword = match app.sort_mode {
        SortMode::Recent => 0,
        SortMode::Frequent => 1,
        SortMode::Snippets => 2,
    };
    app.settings.save();
}

/// 項目をクリップボードへ書く。成功したら反響除外用にシーケンスを覚える。

/// 定型文マクロを展開する（core::macro_expand）。
/// fifo_texts はキューの残り（貼る順、画像は None）。
/// 戻り値: (展開後テキスト, fifo消費件数, 警告件数)。マクロが無ければ原文。
unsafe fn expand_pinned(
    text: &str,
    fifo_texts: &[Option<String>],
) -> (String, usize, usize) {
    let info = macro_expand::inspect_macros(text);
    if !info.has_macro {
        return (text.to_string(), 0, 0);
    }
    let clipboard_text = if info.needs_clipboard {
        match clipboard_io::read_content() {
            ClipboardContent::Text(t) => Some(t),
            _ => None,
        }
    } else {
        None
    };
    let fifo_refs: Vec<Option<&str>> = fifo_texts.iter().map(|o| o.as_deref()).collect();
    let local = GetLocalTime();
    let context = macro_expand::MacroContext {
        now: macro_expand::LocalDateTime::new(
            local.wYear as i64,
            local.wMonth as u32,
            local.wDay as u32,
            local.wHour as u32,
            local.wMinute as u32,
            local.wSecond as u32,
        ),
        clipboard: clipboard_text.as_deref(),
        fifo: &fifo_refs,
    };
    let result = macro_expand::expand_macros(text, &context);
    (result.text, result.fifo_consumed, result.warnings.len())
}

/// キューの残りテキスト（貼る順、画像は None）。
unsafe fn queue_remaining_texts(parent: HWND) -> Vec<Option<String>> {
    let app = &*app_ptr(parent);
    match &app.queue {
        Some(queue) => queue.items[queue.index.min(queue.items.len())..]
            .iter()
            .map(|i| {
                if i.kind == ItemKind::Image {
                    None
                } else {
                    Some(i.text.clone())
                }
            })
            .collect(),
        None => Vec::new(),
    }
}

unsafe fn write_item(parent: HWND, item: &Item) -> bool {
    // 定型文マクロ（{{date}} {{clipboard}} {{fifo}} 等）は貼る時に展開する
    // （判定・展開は core::macro_expand）。{{fifo}} の消費は成功後に進める。
    let mut fifo_consumed = 0usize;
    let mut macro_warnings = 0usize;
    let expanded_text: Option<String> = if item.kind == ItemKind::Text && item.pinned {
        let fifo_texts = queue_remaining_texts(parent);
        let (text, consumed, warnings) = expand_pinned(&item.text, &fifo_texts);
        fifo_consumed = consumed;
        macro_warnings = warnings;
        Some(text)
    } else {
        None
    };
    let seq = match item.kind {
        ItemKind::Text => {
            let text = expanded_text.as_deref().unwrap_or(&item.text);
            clipboard_io::write_text(parent, text)
        }
        ItemKind::Image => clipboard_io::write_dib(parent, &item.dib, item.dib_format),
    };
    match seq {
        Some(seq) => {
            let app = &mut *app_ptr(parent);
            app.last_written_seq = seq;
            if item.kind == ItemKind::Text {
                app.last_seen_text = Some(
                    expanded_text.clone().unwrap_or_else(|| item.text.clone()),
                );
            }
            if fifo_consumed > 0 {
                if let Some(queue) = &mut app.queue {
                    for _ in 0..fifo_consumed {
                        queue.advance();
                    }
                }
            }
            if macro_warnings > 0 {
                flash(parent, "マクロの一部を展開できませんでした");
            }
            true
        }
        None => false,
    }
}

/// 隠れてから貼り付け先へ Ctrl+V（フォーカスが戻るのを待つ）。
fn paste_after_hide() {
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(90));
        hook::send_ctrl_v();
    });
}

/// 選択確定: コピーして隠れる。自動貼り付けは設定既定、Alt 併用で逆転。
unsafe fn confirm_item(parent: HWND, id: u64, invert: bool) {
    let Some(item) = (*app_ptr(parent)).history.get(id).cloned() else {
        return;
    };
    if !write_item(parent, &item) {
        flash(parent, "コピーできませんでした");
        return;
    }
    // 使った項目は先頭へ（使用回数も増える）
    {
        let app = &mut *app_ptr(parent);
        match item.kind {
            ItemKind::Text => {
                app.history.add_text(&item.text, now_ms());
                mark_history_dirty(parent);
            }
            ItemKind::Image => {
                app.history.add_image(
                    item.dib.clone(),
                    item.dib_format,
                    item.image_width,
                    item.image_height,
                    now_ms(),
                );
            }
        }
    }
    let auto_paste = {
        let app = &*app_ptr(parent);
        if invert {
            !app.settings.auto_paste
        } else {
            app.settings.auto_paste
        }
    };
    hide_window(parent);
    if auto_paste {
        paste_after_hide();
    }
}

unsafe fn confirm_cursor(parent: HWND, invert: bool) {
    let app = &*app_ptr(parent);
    if app.list_mode == ListMode::Queue {
        paste_next_in_queue(parent, false);
        return;
    }
    if app.queue.is_some() {
        // FIFO中は検索文字があっても Enter はキューを進める
        paste_next_in_queue(parent, false);
        return;
    }
    let Some(index) = cursor_index(parent) else {
        return;
    };
    let Some(id) = app.visible.get(index).copied() else {
        return;
    };
    confirm_item(parent, id, invert);
}

/// まとめ貼り: 選択をコピーした順（古い順）で改行連結する。画像は除く。
unsafe fn join_selected(parent: HWND, invert: bool) {
    let ordered: Vec<Item> = {
        let app = &*app_ptr(parent);
        let mut ordered: Vec<Item> = app
            .history
            .items
            .iter()
            .filter(|i| app.selected.contains(&i.id))
            .cloned()
            .collect();
        ordered.reverse(); // 古い順
        ordered
    };
    let skipped = ordered.iter().filter(|i| i.kind == ItemKind::Image).count();
    let mut fifo_texts = queue_remaining_texts(parent);
    let mut fifo_consumed_total = 0usize;
    let mut parts: Vec<String> = Vec::new();
    for item in ordered.iter().filter(|i| i.kind != ItemKind::Image) {
        if item.pinned {
            let (text, consumed, _warnings) = expand_pinned(&item.text, &fifo_texts);
            fifo_consumed_total += consumed;
            fifo_texts = fifo_texts.into_iter().skip(consumed).collect();
            parts.push(text);
        } else {
            parts.push(item.text.clone());
        }
    }
    let count = parts.len();
    let text = parts.join("\n");
    if count == 0 {
        flash(parent, "まとめられるテキストがありません（画像は除きます）");
        return;
    }
    let item = Item::text_item(0, text, now_ms());
    if !write_item(parent, &item) {
        flash(parent, "コピーできませんでした");
        return;
    }
    {
        let app = &mut *app_ptr(parent);
        app.selected.clear();
        app.anchor = None;
        if fifo_consumed_total > 0 {
            if let Some(queue) = &mut app.queue {
                for _ in 0..fifo_consumed_total {
                    queue.advance();
                }
            }
        }
    }
    let auto_paste = {
        let app = &*app_ptr(parent);
        if invert {
            !app.settings.auto_paste
        } else {
            app.settings.auto_paste
        }
    };
    let _ = skipped;
    hide_window(parent);
    if auto_paste {
        paste_after_hide();
    }
}

// ---- FIFO/LIFO ----

unsafe fn begin_queue(parent: HWND, queue: Queue, message: &str) {
    {
        let app = &mut *app_ptr(parent);
        app.queue = Some(queue);
        app.selected.clear();
        app.anchor = None;
    }
    hook::set_queue_active(true);
    show_indicator(parent);
    flash(parent, message);
}

unsafe fn end_queue(parent: HWND, message: Option<&str>) {
    {
        let app = &mut *app_ptr(parent);
        app.queue = None;
        app.list_mode = ListMode::History;
    }
    hook::set_queue_active(false);
    if (*app_ptr(parent)).indicator {
        // モード表示から終了したら通常サイズに戻して隠れる
        let app = &mut *app_ptr(parent);
        app.indicator = false;
        set_exstyle(parent, false);
        hook::set_full_visible(false);
        let _ = ShowWindow(parent, SW_HIDE);
        // 次回表示に備えて子コントロールの表示を戻す
        restore_child_visibility(parent);
    } else {
        refilter(parent);
    }
    if let Some(message) = message {
        flash(parent, message);
    }
}

unsafe fn restore_child_visibility(parent: HWND) {
    let app = &*app_ptr(parent);
    for hwnd in [app.edit, app.list, app.sort_btn, app.status, app.settings_btn] {
        show(hwnd, true);
    }
    for hwnd in &app.set_controls {
        show(*hwnd, false);
    }
}

unsafe fn start_selected_queue(parent: HWND, mode: QueueMode) {
    let queue = {
        let app = &*app_ptr(parent);
        Queue::from_selection(&app.history, &app.selected, mode)
    };
    if queue.items.is_empty() {
        return;
    }
    let n = queue.items.len();
    begin_queue(
        parent,
        queue,
        &format!(
            "{}開始: {n}件を順に貼ります（Ctrl+Vで1件ずつ、Escで終了）",
            mode.label()
        ),
    );
}

unsafe fn start_collect_queue(parent: HWND, mode: QueueMode) {
    begin_queue(
        parent,
        Queue::empty(mode),
        &format!("{}開始: コピーするとキューに集まります", mode.label()),
    );
}

unsafe fn start_lines_queue(parent: HWND) {
    let queue = {
        let app = &mut *app_ptr(parent);
        let Some(source) = app
            .selected
            .first()
            .and_then(|id| app.history.get(*id))
            .filter(|i| i.kind == ItemKind::Text)
            .cloned()
        else {
            return;
        };
        let first_id = app.history.next_id();
        Queue::from_lines(&source, QueueMode::Fifo, first_id)
    };
    if queue.items.is_empty() {
        return;
    }
    let n = queue.items.len();
    begin_queue(parent, queue, &format!("1行ずつ貼ります: {n}行"));
}

/// 次の1件を貼る。from_hook=true は横取りした Ctrl+V の代わり（即送信）、
/// false は Enter/ボタン経由（隠れてから送信）。
unsafe fn paste_next_in_queue(parent: HWND, from_hook: bool) {
    let (item, done) = {
        let app = &mut *app_ptr(parent);
        let Some(queue) = &mut app.queue else {
            return;
        };
        let Some(current) = queue.current().cloned() else {
            if !from_hook {
                flash(parent, "キューは空です。コピーすると集まります");
            }
            return;
        };
        // 連打でも同じ1件を二度貼らないよう先に進め、失敗時だけ戻す
        queue.advance();
        (current, queue.done())
    };
    if !write_item(parent, &item) {
        let app = &mut *app_ptr(parent);
        if let Some(queue) = &mut app.queue {
            queue.undo();
        }
        flash(parent, "コピーできませんでした");
        return;
    }
    let done = done
        || (*app_ptr(parent))
            .queue
            .as_ref()
            .map(|q| q.done())
            .unwrap_or(true);
    if from_hook {
        hook::send_ctrl_v();
        if done {
            end_queue(parent, None);
        } else if (*app_ptr(parent)).indicator {
            refilter(parent);
        } else {
            update_bars(parent);
        }
    } else {
        if done {
            // 終了してから隠れる（モード表示へ戻らない）
            {
                let app = &mut *app_ptr(parent);
                app.queue = None;
                app.list_mode = ListMode::History;
            }
            hook::set_queue_active(false);
            remember_position(parent);
            hook::set_full_visible(false);
            let _ = ShowWindow(parent, SW_HIDE);
        } else {
            hide_window(parent); // モード表示へ
        }
        paste_after_hide();
    }
}

unsafe fn undo_queue(parent: HWND) {
    let app = &mut *app_ptr(parent);
    if let Some(queue) = &mut app.queue {
        if queue.index == 0 {
            return;
        }
        queue.undo();
    } else {
        return;
    }
    if (*app_ptr(parent)).indicator || (*app_ptr(parent)).list_mode == ListMode::Queue {
        refilter(parent);
    } else {
        update_bars(parent);
    }
    flash(parent, "1件戻しました");
}

/// 残りを連結して一度に貼る。
unsafe fn join_queue(parent: HWND) {
    let (text, count, skipped) = {
        let app = &*app_ptr(parent);
        let Some(queue) = &app.queue else {
            return;
        };
        queue.join_remaining()
    };
    if count == 0 {
        flash(parent, "連結できるテキストが残っていません");
        return;
    }
    let item = Item::text_item(0, text, now_ms());
    if !write_item(parent, &item) {
        flash(parent, "コピーできませんでした");
        return;
    }
    let _ = skipped;
    {
        let app = &mut *app_ptr(parent);
        app.queue = None;
        app.list_mode = ListMode::History;
    }
    hook::set_queue_active(false);
    remember_position(parent);
    hook::set_full_visible(false);
    let _ = ShowWindow(parent, SW_HIDE);
    paste_after_hide();
}

// ---- クリップボード監視 ----

/// アプリ/ウィンドウ単位の除外に当たるか（判定は core::app_exclude）。
/// ルールは設定の複数行テキスト `app:KeePass.exe` / `title:銀行`。
fn app_excluded(settings: &Settings, source: &ClipboardSource) -> bool {
    let rules: Vec<core_app::AppExcludeRule> = settings
        .app_exclude_rules
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .enumerate()
        .map(|(i, line)| {
            let (kind, pattern) = match line.split_once(':') {
                Some(("title", p)) => (core_app::AppExcludeKind::Title, p.trim()),
                Some(("app", p)) => (core_app::AppExcludeKind::App, p.trim()),
                _ => (core_app::AppExcludeKind::App, line),
            };
            core_app::AppExcludeRule {
                id: format!("shell-{i}"),
                kind,
                pattern: pattern.to_string(),
            }
        })
        .collect();
    let source = core_app::ClipboardSource {
        process_name: source.process_name.clone(),
        window_title: source.window_title.clone(),
    };
    let mode = if settings.pattern_plain {
        core_exclude::PatternMode::Plain
    } else {
        core_exclude::PatternMode::Regex
    };
    core_app::check_app_excluded(Some(&source), Some(&rules), mode).excluded
}

/// 文字列除外に当たるか（判定は core::exclude。パスワードらしい文字列・
/// 既知トークン等の既定除外と、ユーザーパターンの平文/正規表現）。
fn text_excluded(settings: &Settings, text: &str) -> bool {
    let patterns: Vec<String> = settings
        .exclude_patterns
        .lines()
        .map(|l| l.to_string())
        .collect();
    let mode = if settings.pattern_plain {
        core_exclude::PatternMode::Plain
    } else {
        core_exclude::PatternMode::Regex
    };
    core_exclude::check_excluded(text, &patterns, mode).excluded
}

/// WM_CLIPBOARDUPDATE の処理。secret 形式は内容を読む前に捨てる。
unsafe fn on_clipboard_update(parent: HWND, initial: bool) {
    let seq = clipboard_io::sequence_number();
    {
        let app = &*app_ptr(parent);
        if seq != 0 && seq == app.last_written_seq {
            return; // 自分の書き込みの反響
        }
    }
    // secret 形式（パスワードマネージャー等の意思表示）は形式だけで捨てる
    if clipboard_secret::current_clipboard_is_secret() {
        return;
    }
    let source = if initial {
        ClipboardSource::default()
    } else {
        clipboard_io::clipboard_source()
    };
    let (paused, excluded_by_app) = {
        let app = &*app_ptr(parent);
        (
            app.settings.paused,
            app_excluded(&app.settings, &source),
        )
    };
    if paused || excluded_by_app {
        return;
    }
    match clipboard_io::read_content() {
        ClipboardContent::Text(text) => {
            let app = &mut *app_ptr(parent);
            if app.last_seen_text.as_deref() == Some(text.as_str()) {
                return;
            }
            if text_excluded(&app.settings, &text) {
                app.last_seen_text = Some(text);
                return;
            }
            app.last_seen_text = Some(text.clone());
            if app.queue.is_some() {
                // モード中のコピーは履歴に残さずキューだけに集める
                let id = app.history.next_id();
                let item = Item::text_item(id, text, now_ms());
                if let Some(queue) = &mut app.queue {
                    queue.append(item);
                }
            } else {
                app.history.add_text(&text, now_ms());
                mark_history_dirty(parent);
            }
        }
        ClipboardContent::Image {
            dib,
            format,
            width,
            height,
        } => {
            let app = &mut *app_ptr(parent);
            app.last_seen_text = None;
            if app.queue.is_some() {
                let id = app.history.next_id();
                let item = Item::image_item(id, dib, format, width, height, now_ms());
                if let Some(queue) = &mut app.queue {
                    queue.append(item);
                }
            } else {
                app.history.add_image(dib, format, width, height, now_ms());
            }
        }
        ClipboardContent::Empty => return,
    }
    if IsWindowVisible(parent).as_bool() {
        refilter(parent);
    }
}


// ---- 履歴の保存・読込（storage: DPAPI history.dpapi） ----

/// 起動時に保存済み履歴を読む。テキスト項目は表示用に変換し、画像項目
/// （PNG data URL）は DIB 変換が無いため表示せず保持だけする
/// （保存時に書き戻し、Tauri 版の画像を消さない）。
unsafe fn load_history(parent: HWND) {
    let outcome = match storage::load_history() {
        Ok(outcome) => outcome,
        Err(_) => return, // 読めない場合は空で始める（上書きは保存時までしない）
    };
    let app = &mut *app_ptr(parent);
    for (pos, item) in outcome.items.into_iter().enumerate() {
        if item.is_image() {
            app.preserved_image_items.push((pos, item));
            continue;
        }
        let id = app.history.next_id();
        let mut converted = Item::text_item(id, item.text, item.copied_at.max(0) as u64);
        converted.use_count = item.use_count.max(1);
        converted.pinned = item.pinned;
        converted.group = item.group.unwrap_or_default();
        converted.note = item.note.unwrap_or_default();
        app.history.items.push(converted);
    }
}

/// 履歴変更を保存予約する（コピーのたびに書かず1秒まとめる）。
unsafe fn mark_history_dirty(parent: HWND) {
    (*app_ptr(parent)).history_dirty = true;
    let _ = SetTimer(Some(parent), TIMER_SAVE, 1000, None);
}

static SAVE_GENERATION: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

unsafe fn save_history_now(parent: HWND, synchronous: bool) {
    let items: Vec<storage::HistoryItem> = {
        let app = &mut *app_ptr(parent);
        if !app.history_dirty {
            return;
        }
        app.history_dirty = false;
        let mut items: Vec<storage::HistoryItem> = app
            .history
            .items
            .iter()
            .filter(|i| i.kind == ItemKind::Text)
            .map(|i| storage::HistoryItem {
                id: format!("{}-{}", i.copied_at_ms, i.id),
                text: i.text.clone(),
                kind: storage::ItemKind::Text,
                image_data_url: None,
                image_width: None,
                image_height: None,
                copied_at: i.copied_at_ms as i64,
                use_count: i.use_count,
                pinned: i.pinned,
                group: if i.group.is_empty() {
                    None
                } else {
                    Some(i.group.clone())
                },
                note: if i.note.is_empty() {
                    None
                } else {
                    Some(i.note.clone())
                },
            })
            .collect();
        // 保持していた画像項目を元の位置へ戻す
        for (pos, image) in &app.preserved_image_items {
            let at = (*pos).min(items.len());
            items.insert(at, image.clone());
        }
        items
    };
    let generation =
        SAVE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    if synchronous {
        let _ = storage::save_history(&items);
    } else {
        // 数十MB級になり得るため UI スレッド外で書く。
        // より新しい保存が始まっていたら古い分は捨てる。
        std::thread::spawn(move || {
            if SAVE_GENERATION.load(std::sync::atomic::Ordering::SeqCst) == generation {
                let _ = storage::save_history(&items);
            }
        });
    }
}

// ---- 設定画面 ----

unsafe fn sync_settings_controls(parent: HWND) {
    let app = &*app_ptr(parent);
    set_checked(app.set_paused, app.settings.paused);
    set_checked(app.set_autopaste, app.settings.auto_paste);
    set_checked(app.set_autostart, settings::autostart_enabled());
    set_checked(app.set_double_ctrl, app.settings.double_ctrl_enabled);
    set_checked(app.set_plain, app.settings.pattern_plain);
    set_text(
        app.set_position,
        &format!("表示位置: {}", app.settings.display_position.label()),
    );
    set_text(
        app.set_hotkey,
        &if app.capturing_hotkey {
            "キーを押してください…（Escで取消）".to_string()
        } else {
            format!("呼び出しキー: {}（変更）", app.settings.summon.label())
        },
    );
    set_text(
        app.set_interval_label,
        &format!(
            "Ctrl 2回押しの間隔: {}ms",
            app.settings.double_ctrl_interval_ms
        ),
    );
    if get_text(app.set_patterns) != app.settings.exclude_patterns {
        set_text(app.set_patterns, &app.settings.exclude_patterns);
    }
    if get_text(app.set_app_rules) != app.settings.app_exclude_rules {
        set_text(app.set_app_rules, &app.settings.app_exclude_rules);
    }
}

unsafe fn set_show_settings(parent: HWND, show_settings: bool) {
    if !show_settings && (*app_ptr(parent)).capturing_hotkey {
        cancel_hotkey_capture(parent);
    }
    {
        let app = &mut *app_ptr(parent);
        app.show_settings = show_settings;
        if show_settings {
            app.indicator = false;
        }
    }
    let app = &*app_ptr(parent);
    show(app.list, !show_settings);
    show(app.empty_label, false);
    for hwnd in &app.set_controls {
        show(*hwnd, show_settings);
    }
    if show_settings {
        sync_settings_controls(parent);
        update_bars(parent);
        let _ = SetFocus(Some(app.set_paused));
    } else {
        // 設定の複数行テキストを取り込んで保存する
        let patterns = get_text(app.set_patterns);
        let rules = get_text(app.set_app_rules);
        let app = &mut *app_ptr(parent);
        app.settings.exclude_patterns = patterns;
        app.settings.app_exclude_rules = rules;
        save_settings(parent);
        refilter(parent);
        let edit = (*app_ptr(parent)).edit;
        let _ = SetFocus(Some(edit));
    }
    layout(parent);
}

unsafe fn set_paused(parent: HWND, paused: bool, notify: bool) {
    {
        let app = &mut *app_ptr(parent);
        app.settings.paused = paused;
    }
    tray::update_tip(parent, paused);
    save_settings(parent);
    if notify {
        flash(
            parent,
            if paused {
                "監視を一時停止しました"
            } else {
                "監視を再開しました"
            },
        );
    }
    update_bars(parent);
    refresh_status(parent);
}

// ---- 呼び出しキー ----

unsafe fn register_summon(parent: HWND, hotkey: SummonHotkey) -> bool {
    // MOD_NOREPEAT(0x4000): 押しっぱなしで表示/非表示が連打されないように
    let mods = HOT_KEY_MODIFIERS(hotkey.mods | 0x4000);
    RegisterHotKey(Some(parent), HOTKEY_ID, mods, hotkey.vk).is_ok()
}

unsafe fn unregister_summon(parent: HWND) {
    let _ = UnregisterHotKey(Some(parent), HOTKEY_ID);
}

unsafe fn start_hotkey_capture(parent: HWND) {
    // 今の組み合わせを押した瞬間にウィンドウが閉じないよう一時的に外す
    unregister_summon(parent);
    (*app_ptr(parent)).capturing_hotkey = true;
    sync_settings_controls(parent);
    let btn = (*app_ptr(parent)).set_hotkey;
    let _ = SetFocus(Some(btn));
}

unsafe fn cancel_hotkey_capture(parent: HWND) {
    let app = &mut *app_ptr(parent);
    if !app.capturing_hotkey {
        return;
    }
    app.capturing_hotkey = false;
    let current = app.settings.summon;
    app.hotkey_registered = register_summon(parent, current);
    sync_settings_controls(parent);
}

/// キャプチャ中のキー入力。true を返したら消費済み。
unsafe fn handle_hotkey_capture(parent: HWND, vk: u32) -> bool {
    if vk == VK_ESCAPE.0 as u32 {
        cancel_hotkey_capture(parent);
        return true;
    }
    // 修飾キー単体は確定しない
    if matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5
    ) {
        return true;
    }
    let mut mods = 0u32;
    if key_down(VK_CONTROL) {
        mods |= 0x0002;
    }
    if key_down(VK_MENU) {
        mods |= 0x0001;
    }
    if key_down(VK_SHIFT) {
        mods |= 0x0004;
    }
    if key_down(VK_LWIN) || key_down(VK_RWIN) {
        mods |= 0x0008;
    }
    let candidate = SummonHotkey { mods, vk };
    if let Err(reason) = candidate.validate() {
        // キャプチャは続けて、別の組み合わせを押せるようにする
        flash(parent, reason);
        return true;
    }
    // 新キーを登録し、競合したら旧キーに戻す
    if register_summon(parent, candidate) {
        let app = &mut *app_ptr(parent);
        app.settings.summon = candidate;
        app.capturing_hotkey = false;
        app.hotkey_registered = true;
        save_settings(parent);
        sync_settings_controls(parent);
        flash(
            parent,
            &format!("呼び出しキーを {} にしました", candidate.label()),
        );
    } else {
        let app = &mut *app_ptr(parent);
        app.capturing_hotkey = false;
        let previous = app.settings.summon;
        app.hotkey_registered = register_summon(parent, previous);
        sync_settings_controls(parent);
        flash(
            parent,
            "他のアプリと競合して登録できませんでした。元のキーのままです",
        );
    }
    true
}

// ---- キー・マウス処理（サブクラス） ----


unsafe fn toggle_selected(parent: HWND, index: usize) {
    let app = &mut *app_ptr(parent);
    let Some(id) = app.visible.get(index).copied() else {
        return;
    };
    app.anchor = Some(index);
    if let Some(pos) = app.selected.iter().position(|x| *x == id) {
        app.selected.remove(pos);
    } else {
        app.selected.push(id);
    }
    let list = app.list;
    let _ = InvalidateRect(Some(list), None, false);
    update_bars(parent);
}

unsafe fn delete_cursor_item(parent: HWND) {
    let app = &mut *app_ptr(parent);
    if app.list_mode == ListMode::Queue {
        let Some(index) = cursor_index(parent) else {
            return;
        };
        if let Some(queue) = &mut app.queue {
            if queue.remove_at(index) {
                if queue.done() && !queue.items.is_empty() {
                    // 残りを全部消したらモード終了
                    end_queue(parent, Some("キューを空にしたので終了しました"));
                    return;
                }
            } else {
                flash(parent, "貼り済みの項目は消せません");
                return;
            }
        }
        refilter(parent);
        return;
    }
    let Some(index) = cursor_index(parent) else {
        return;
    };
    let Some(id) = app.visible.get(index).copied() else {
        return;
    };
    if let Some((item, pos)) = app.history.remove(id) {
        app.selected.retain(|x| *x != id);
        app.anchor = None;
        app.undo_removed = Some((item, pos));
        mark_history_dirty(parent);
    }
    refilter(parent);
    set_cursor(parent, index);
    flash(parent, "1件削除しました（Ctrl+Zで元に戻す）");
}

unsafe fn escape_pressed(parent: HWND) {
    let app = &*app_ptr(parent);
    if app.show_settings {
        set_show_settings(parent, false);
        return;
    }
    let query = get_text(app.edit);
    if !query.is_empty() {
        set_text(app.edit, "");
        refilter(parent);
        set_cursor(parent, 0);
    } else if !app.selected.is_empty() {
        let app = &mut *app_ptr(parent);
        app.selected.clear();
        app.anchor = None;
        let list = app.list;
        let _ = InvalidateRect(Some(list), None, false);
        update_bars(parent);
    } else if app.queue.is_some() {
        end_queue(parent, Some("FIFO/LIFOを終了しました"));
        // 全表示中だったら隠れる（現行: Esc はクリア→閉じる）
        if IsWindowVisible(parent).as_bool() && !(*app_ptr(parent)).indicator {
            hide_window(parent);
        }
    } else {
        hide_window(parent);
    }
}

/// 履歴操作キー。true を返したら消費済み。
unsafe fn handle_history_key(parent: HWND, vk: u32) -> bool {
    let app = &*app_ptr(parent);
    let ctrl = key_down(VK_CONTROL);
    let shift = key_down(VK_SHIFT);
    let query_empty = get_text(app.edit).is_empty();

    // 設定開閉・一時停止はどこでも効く
    if ctrl && vk == 0xBC {
        // Ctrl+,
        let next = !app.show_settings;
        set_show_settings(parent, next);
        return true;
    }
    if ctrl && shift && vk == 0x58 {
        // Ctrl+Shift+X
        let paused = !app.settings.paused;
        set_paused(parent, paused, true);
        if app.show_settings {
            sync_settings_controls(parent);
        }
        return true;
    }
    if app.show_settings {
        return false;
    }

    match vk {
        x if x == VK_UP.0 as u32 => {
            if ctrl && app.list_mode == ListMode::Queue {
                // キューの並び替え
                if let Some(index) = cursor_index(parent) {
                    let app = &mut *app_ptr(parent);
                    if let Some(queue) = &mut app.queue {
                        if queue.move_item(index, index.saturating_sub(1)) {
                            refilter(parent);
                            set_cursor(parent, index - 1);
                        }
                    }
                }
            } else {
                move_cursor(parent, -1);
            }
            true
        }
        x if x == VK_DOWN.0 as u32 => {
            if ctrl && app.list_mode == ListMode::Queue {
                if let Some(index) = cursor_index(parent) {
                    let app = &mut *app_ptr(parent);
                    if let Some(queue) = &mut app.queue {
                        if queue.move_item(index, index + 1) {
                            refilter(parent);
                            set_cursor(parent, index + 1);
                        }
                    }
                }
            } else {
                move_cursor(parent, 1);
            }
            true
        }
        x if x == VK_PRIOR.0 as u32 => {
            move_cursor(parent, -10);
            true
        }
        x if x == VK_NEXT.0 as u32 => {
            move_cursor(parent, 10);
            true
        }
        x if x == VK_HOME.0 as u32 && query_empty => {
            set_cursor(parent, 0);
            true
        }
        x if x == VK_END.0 as u32 && query_empty => {
            let count = SendMessageW(app.list, LB_GETCOUNT, None, None).0;
            if count > 0 {
                set_cursor(parent, count as usize - 1);
            }
            true
        }
        x if x == VK_RETURN.0 as u32 => {
            confirm_cursor(parent, false);
            true
        }
        x if x == VK_ESCAPE.0 as u32 => {
            escape_pressed(parent);
            true
        }
        x if x == VK_TAB.0 as u32 => {
            // Tab で 新しい順/よく使う順/定型文 を切替（Shift で逆）
            let app = &mut *app_ptr(parent);
            app.sort_mode = app.sort_mode.cycle(if shift { -1 } else { 1 });
            app.anchor = None;
            let label = app.sort_mode.label();
            save_settings(parent);
            refilter(parent);
            set_cursor(parent, 0);
            flash(parent, &format!("並び替え: {label}"));
            true
        }
        0x20 if ctrl => {
            // Ctrl+Space まとめ選択
            if app.list_mode == ListMode::History {
                if let Some(index) = cursor_index(parent) {
                    toggle_selected(parent, index);
                }
            }
            true
        }
        0x50 if ctrl => {
            // Ctrl+P ピン留め
            if let Some(index) = cursor_index(parent) {
                if let Some(id) = app.visible.get(index).copied() {
                    let app = &mut *app_ptr(parent);
                    if let Some(pinned) = app.history.toggle_pin(id) {
                        mark_history_dirty(parent);
                        refilter(parent);
                        flash(
                            parent,
                            if pinned {
                                "定型文にピン留めしました"
                            } else {
                                "ピン留めを外しました"
                            },
                        );
                    }
                }
            }
            true
        }
        0x46 if ctrl && shift => {
            // Ctrl+Shift+F FIFO開始（コピーで集める）
            start_collect_queue(parent, QueueMode::Fifo);
            true
        }
        0x4C if ctrl && shift => {
            // Ctrl+Shift+L LIFO開始
            start_collect_queue(parent, QueueMode::Lifo);
            true
        }
        0x5A if ctrl && shift => {
            // Ctrl+Shift+Z キューを1件戻す
            if app.queue.is_some() {
                undo_queue(parent);
            }
            true
        }
        0x5A if ctrl && query_empty => {
            // Ctrl+Z 削除の取り消し（無ければキューを戻す）
            let app = &mut *app_ptr(parent);
            if let Some((item, pos)) = app.undo_removed.take() {
                app.history.restore(item, pos);
                mark_history_dirty(parent);
                refilter(parent);
                flash(parent, "元に戻しました");
            } else if app.queue.is_some() {
                undo_queue(parent);
            }
            true
        }
        x if x == VK_DELETE.0 as u32 && query_empty => {
            delete_cursor_item(parent);
            true
        }
        x if x == VK_F2.0 as u32 => {
            // TODO: 定型文エディタ（グループ・メモ・本文、CSV入出力）は未実装。
            // core::templates が持つロジックへ接続する。
            flash(parent, "定型文の編集は未実装です（Ctrl+Pでピン留め）");
            true
        }
        _ => false,
    }
}

/// Alt+キー 1キー選択 / Alt+Enter 逆転。true を返したら消費済み。
unsafe fn handle_alt_key(parent: HWND, vk: u32) -> bool {
    let app = &*app_ptr(parent);
    if app.show_settings || app.indicator {
        return false;
    }
    if vk == VK_RETURN.0 as u32 {
        confirm_cursor(parent, true);
        return true;
    }
    if app.list_mode != ListMode::History || app.queue.is_some() {
        return false;
    }
    let Some(index) = model::index_for_quick_vk(vk) else {
        return false;
    };
    let Some(id) = app.visible.get(index).copied() else {
        return false;
    };
    // Alt+キーは通常の自動貼り付け設定どおり（逆転は Alt+Enter/Alt+クリック）
    confirm_item(parent, id, false);
    true
}

unsafe fn row_context_menu(parent: HWND, index: usize, point: POINT) {
    let app = &*app_ptr(parent);
    if app.list_mode != ListMode::History {
        return;
    }
    let Some(id) = app.visible.get(index).copied() else {
        return;
    };
    let Some(item) = app.history.get(id) else {
        return;
    };
    let pinned = item.pinned;
    let selected = app.selected.contains(&id);
    set_cursor(parent, index);
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_ROW_PIN,
        if pinned {
            w!("ピン留めを外す (Ctrl+P)")
        } else {
            w!("定型文にピン留め (Ctrl+P)")
        },
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_ROW_SELECT,
        if selected {
            w!("まとめ選択を外す")
        } else {
            w!("まとめ選択に入れる")
        },
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, MENU_ROW_DELETE, w!("この行を削除 (Delete)"));
    let _ = SetForegroundWindow(parent);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
        point.x,
        point.y,
        None,
        parent,
        None,
    );
    let _ = DestroyMenu(menu);
    match cmd.0 as usize {
        MENU_ROW_PIN => {
            let app = &mut *app_ptr(parent);
            app.history.toggle_pin(id);
            mark_history_dirty(parent);
            refilter(parent);
        }
        MENU_ROW_SELECT => toggle_selected(parent, index),
        MENU_ROW_DELETE => delete_cursor_item(parent),
        _ => {}
    }
    let edit = (*app_ptr(parent)).edit;
    let _ = SetFocus(Some(edit));
}

/// SetWindowSubclass のコールバック。元のプロシージャは DefSubclassProc が
/// クラスごとに正しく呼ぶ（EDIT/BUTTON/STATIC で元が違うため古典方式は使わない）。
unsafe extern "system" fn control_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _ref_data: usize,
) -> LRESULT {
    let parent = GetParent(hwnd).unwrap_or_default();
    if parent.0.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = app_ptr(parent);
    if app.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let is_edit = hwnd == (*app).edit;
    let is_list = hwnd == (*app).list;
    let is_settings = !is_edit && !is_list;

    match msg {
        WM_IME_STARTCOMPOSITION => (*app).composing = true,
        WM_IME_ENDCOMPOSITION => (*app).composing = false,
        WM_KEYDOWN | WM_SYSKEYDOWN if !(*app).composing => {
            let vk = wparam.0 as u32;
            if (*app).capturing_hotkey {
                handle_hotkey_capture(parent, vk);
                return LRESULT(0);
            }
            if msg == WM_SYSKEYDOWN && (is_edit || is_list) && handle_alt_key(parent, vk) {
                return LRESULT(0);
            }
            if is_edit || is_list {
                if handle_history_key(parent, vk) {
                    return LRESULT(0);
                }
            } else if is_settings {
                // 設定画面: Esc で閉じる、Ctrl+, / Ctrl+Shift+X は共通処理
                if vk == VK_ESCAPE.0 as u32 {
                    set_show_settings(parent, false);
                    return LRESULT(0);
                }
                if handle_history_key(parent, vk) {
                    return LRESULT(0);
                }
                if vk == VK_TAB.0 as u32 {
                    // 設定コントロール間を Tab で巡回する
                    // STATIC（ラベル・注記）はフォーカスできないので除く
                    let statics = [
                        (*app).set_interval_label,
                        (&(*app).set_controls)[11],
                        (&(*app).set_controls)[13],
                        (&(*app).set_controls)[14],
                    ];
                    let controls: Vec<HWND> = (*app)
                        .set_controls
                        .iter()
                        .copied()
                        .filter(|h| {
                            IsWindowVisible(*h).as_bool() && !statics.contains(h)
                        })
                        .collect();
                    if let Some(pos) = controls.iter().position(|h| *h == hwnd) {
                        let dir = if key_down(VK_SHIFT) { -1isize } else { 1 };
                        let next = (pos as isize + dir).rem_euclid(controls.len() as isize);
                        let _ = SetFocus(Some(controls[next as usize]));
                    }
                    return LRESULT(0);
                }
            }
        }
        WM_CHAR if !(*app).composing && matches!(wparam.0, 0x0d | 0x1b | 0x09) => {
            if is_edit || is_list {
                return LRESULT(0); // 警告音を出さない
            }
        }
        WM_SYSCHAR if is_edit || is_list => {
            // Alt+キーの警告音を止める（処理は WM_SYSKEYDOWN 側）
            return LRESULT(0);
        }
        WM_LBUTTONDOWN if is_list => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let point = (y << 16) | (x & 0xffff);
            let result = SendMessageW(
                hwnd,
                LB_ITEMFROMPOINT,
                None,
                Some(LPARAM(point as isize)),
            )
            .0;
            let index = (result & 0xffff) as usize;
            let outside = (result >> 16) & 1 != 0;
            if outside {
                return DefSubclassProc(hwnd, msg, wparam, lparam);
            }
            let ctrl = key_down(VK_CONTROL);
            let shift = key_down(VK_SHIFT);
            if (*app).list_mode == ListMode::History && (ctrl || shift) {
                if shift {
                    if let Some(anchor) = (*app).anchor {
                        let (from, to) = if anchor <= index {
                            (anchor, index)
                        } else {
                            (index, anchor)
                        };
                        let app = &mut *app;
                        for i in from..=to {
                            if let Some(id) = app.visible.get(i).copied() {
                                if !app.selected.contains(&id) {
                                    app.selected.push(id);
                                }
                            }
                        }
                        set_cursor(parent, index);
                        let list = app.list;
                        let _ = InvalidateRect(Some(list), None, false);
                        update_bars(parent);
                        return LRESULT(0);
                    }
                }
                toggle_selected(parent, index);
                set_cursor(parent, index);
                return LRESULT(0);
            }
            (*app).mouse_down_index = Some(index);
            set_cursor(parent, index);
            let edit = (*app).edit;
            let _ = SetFocus(Some(edit));
            return LRESULT(0);
        }
        WM_LBUTTONUP if is_list => {
            if let Some(index) = (*app).mouse_down_index.take() {
                if (*app).list_mode == ListMode::Queue {
                    // キューリストのクリックは選択だけ（貼るのはボタン/Enter/Ctrl+V）
                    return LRESULT(0);
                }
                let invert = key_down(VK_MENU);
                if let Some(id) = (&(*app).visible).get(index).copied() {
                    confirm_item(parent, id, invert);
                }
            }
            return LRESULT(0);
        }
        WM_RBUTTONDOWN if is_list => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let point = (y << 16) | (x & 0xffff);
            let result = SendMessageW(
                hwnd,
                LB_ITEMFROMPOINT,
                None,
                Some(LPARAM(point as isize)),
            )
            .0;
            let index = (result & 0xffff) as usize;
            if (result >> 16) & 1 == 0 {
                let mut screen = POINT { x, y };
                let _ = ClientToScreen(hwnd, &mut screen);
                row_context_menu(parent, index, screen);
            }
            return LRESULT(0);
        }
        _ => {}
    }

    DefSubclassProc(hwnd, msg, wparam, lparam)
}

unsafe fn subclass(hwnd: HWND) {
    let _ = SetWindowSubclass(hwnd, Some(control_proc), 1, 0);
}

// ---- ウィンドウ生成とメッセージ処理 ----

unsafe fn create_control(
    parent: HWND,
    instance: HINSTANCE,
    class: PCWSTR,
    text: PCWSTR,
    style: u32,
    id: i32,
) -> HWND {
    CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        class,
        text,
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
        0,
        0,
        0,
        0,
        Some(parent),
        Some(HMENU(id as isize as *mut c_void)),
        Some(instance),
        None,
    )
    .unwrap_or_default()
}

unsafe fn apply_fonts(app: &App) {
    let mut all: Vec<HWND> = vec![
        app.edit,
        app.list,
        app.clear_search,
        app.sort_btn,
        app.settings_btn,
        app.join_btn,
        app.fifo_btn,
        app.lifo_btn,
        app.lines_btn,
        app.clear_sel_btn,
        app.queue_paste_btn,
        app.queue_undo_btn,
        app.queue_join_btn,
        app.queue_toggle_btn,
        app.queue_stop_btn,
        app.resume_btn,
    ];
    all.extend(app.set_controls.iter().copied());
    for hwnd in all {
        if !hwnd.0.is_null() {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(app.font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
    for hwnd in [app.status, app.queue_label, app.paused_label, app.empty_label] {
        if !hwnd.0.is_null() {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(app.font_small.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
}

unsafe fn create_controls(parent: HWND) -> bool {
    let app = &mut *app_ptr(parent);
    let inst = app.instance;
    app.edit = create_control(
        parent,
        inst,
        w!("EDIT"),
        PCWSTR::null(),
        WS_TABSTOP.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32,
        ID_EDIT,
    );
    app.list = create_control(
        parent,
        inst,
        w!("LISTBOX"),
        PCWSTR::null(),
        WS_TABSTOP.0
            | WS_BORDER.0
            | WS_VSCROLL.0
            | LBS_OWNERDRAWFIXED as u32
            | LBS_HASSTRINGS as u32
            | LBS_NOTIFY as u32
            | LBS_NOINTEGRALHEIGHT as u32,
        ID_LIST,
    );
    app.empty_label = create_control(
        parent,
        inst,
        w!("STATIC"),
        PCWSTR::null(),
        SS_CENTER.0 | SS_NOPREFIX.0,
        ID_EMPTY,
    );
    app.clear_search = create_control(parent, inst, w!("BUTTON"), w!("×"), WS_TABSTOP.0, ID_CLEAR_SEARCH);
    app.sort_btn = create_control(parent, inst, w!("BUTTON"), w!("新しい順"), WS_TABSTOP.0, ID_SORT);
    app.status = create_control(
        parent,
        inst,
        w!("STATIC"),
        PCWSTR::null(),
        SS_LEFT.0 | SS_CENTERIMAGE.0 | SS_ENDELLIPSIS.0,
        ID_STATUS,
    );
    app.settings_btn = create_control(parent, inst, w!("BUTTON"), w!("設定"), WS_TABSTOP.0, ID_SETTINGS_BTN);
    app.join_btn = create_control(parent, inst, w!("BUTTON"), w!("まとめて貼る"), WS_TABSTOP.0, ID_JOIN);
    app.fifo_btn = create_control(parent, inst, w!("BUTTON"), w!("FIFO"), WS_TABSTOP.0, ID_FIFO_SEL);
    app.lifo_btn = create_control(parent, inst, w!("BUTTON"), w!("LIFO"), WS_TABSTOP.0, ID_LIFO_SEL);
    app.lines_btn = create_control(parent, inst, w!("BUTTON"), w!("1行ずつ"), WS_TABSTOP.0, ID_LINES);
    app.clear_sel_btn = create_control(parent, inst, w!("BUTTON"), w!("選択解除"), WS_TABSTOP.0, ID_CLEAR_SEL);
    app.queue_label = create_control(
        parent,
        inst,
        w!("STATIC"),
        PCWSTR::null(),
        SS_LEFT.0 | SS_CENTERIMAGE.0 | SS_ENDELLIPSIS.0,
        ID_QUEUE_LABEL,
    );
    app.queue_paste_btn = create_control(parent, inst, w!("BUTTON"), w!("貼る (Ctrl+V)"), WS_TABSTOP.0, ID_QUEUE_PASTE);
    app.queue_undo_btn = create_control(parent, inst, w!("BUTTON"), w!("1件戻す"), WS_TABSTOP.0, ID_QUEUE_UNDO);
    app.queue_join_btn = create_control(parent, inst, w!("BUTTON"), w!("残りを連結"), WS_TABSTOP.0, ID_QUEUE_JOIN);
    app.queue_toggle_btn = create_control(parent, inst, w!("BUTTON"), w!("キューを見る"), WS_TABSTOP.0, ID_QUEUE_TOGGLE_LIST);
    app.queue_stop_btn = create_control(parent, inst, w!("BUTTON"), w!("終了 (Esc)"), WS_TABSTOP.0, ID_QUEUE_STOP);
    app.paused_label = create_control(
        parent,
        inst,
        w!("STATIC"),
        w!("監視を一時停止中です（コピーは記録されません）"),
        SS_LEFT.0 | SS_CENTERIMAGE.0 | SS_ENDELLIPSIS.0,
        ID_PAUSED_LABEL,
    );
    app.resume_btn = create_control(parent, inst, w!("BUTTON"), w!("再開する"), WS_TABSTOP.0, ID_RESUME);

    // 設定画面（文字のみ）。set_controls の並びは layout_settings と対応させる:
    // [paused, autopaste, autostart, double_ctrl, plain, position, hotkey,
    //  reset, minus, plus, interval_label, note, close, patterns_label, app_label,
    //  patterns, app_rules]
    let check = |parent: HWND, text: PCWSTR, id: i32| {
        create_control(
            parent,
            inst,
            w!("BUTTON"),
            text,
            WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32,
            id,
        )
    };
    app.set_paused = check(parent, w!("監視を一時停止する（Ctrl+Shift+X）"), ID_SET_PAUSED);
    app.set_autopaste = check(parent, w!("選んだら自動で貼り付ける（Alt併用で逆転）"), ID_SET_AUTOPASTE);
    app.set_autostart = check(parent, w!("Windows起動時に自動で起動する"), ID_SET_AUTOSTART);
    app.set_double_ctrl = check(parent, w!("Ctrl 2回押しで呼び出す"), ID_SET_DOUBLE_CTRL);
    app.set_plain = check(parent, w!("そのままの文字で除外する（オフで正規表現）"), ID_SET_PLAIN);
    app.set_position = create_control(parent, inst, w!("BUTTON"), w!("表示位置"), WS_TABSTOP.0, ID_SET_POSITION);
    app.set_hotkey = create_control(parent, inst, w!("BUTTON"), w!("呼び出しキー"), WS_TABSTOP.0, ID_SET_HOTKEY);
    let set_reset = create_control(parent, inst, w!("BUTTON"), w!("既定に戻す"), WS_TABSTOP.0, ID_SET_HOTKEY_RESET);
    let set_minus = create_control(parent, inst, w!("BUTTON"), w!("−"), WS_TABSTOP.0, ID_SET_INTERVAL_MINUS);
    let set_plus = create_control(parent, inst, w!("BUTTON"), w!("＋"), WS_TABSTOP.0, ID_SET_INTERVAL_PLUS);
    app.set_interval_label = create_control(
        parent,
        inst,
        w!("STATIC"),
        PCWSTR::null(),
        SS_LEFT.0 | SS_CENTERIMAGE.0,
        ID_SET_INTERVAL_LABEL,
    );
    let set_note = create_control(
        parent,
        inst,
        w!("STATIC"),
        w!("ウィンドウを閉じてもトレイに常駐します。終了はトレイの右クリックメニューから。\nパスワードマネージャー等が付ける secret 形式は内容を読まずに捨てます。"),
        SS_LEFT.0 | SS_NOPREFIX.0,
        ID_SET_NOTE,
    );
    let set_close = create_control(parent, inst, w!("BUTTON"), w!("設定を閉じる"), WS_TABSTOP.0, ID_SET_CLOSE);
    let patterns_label = create_control(
        parent,
        inst,
        w!("STATIC"),
        w!("除外する文字列（1行に1つ）"),
        SS_LEFT.0 | SS_CENTERIMAGE.0,
        ID_SET_PATTERNS_LABEL,
    );
    let app_label = create_control(
        parent,
        inst,
        w!("STATIC"),
        w!("除外するアプリ / ウィンドウ（例: app:KeePass.exe、title:銀行）"),
        SS_LEFT.0 | SS_CENTERIMAGE.0 | SS_ENDELLIPSIS.0,
        ID_SET_APP_LABEL,
    );
    app.set_patterns = create_control(
        parent,
        inst,
        w!("EDIT"),
        PCWSTR::null(),
        WS_TABSTOP.0
            | WS_BORDER.0
            | WS_VSCROLL.0
            | ES_MULTILINE as u32
            | ES_AUTOVSCROLL as u32
            | ES_WANTRETURN as u32,
        ID_SET_PATTERNS,
    );
    app.set_app_rules = create_control(
        parent,
        inst,
        w!("EDIT"),
        PCWSTR::null(),
        WS_TABSTOP.0
            | WS_BORDER.0
            | WS_VSCROLL.0
            | ES_MULTILINE as u32
            | ES_AUTOVSCROLL as u32
            | ES_WANTRETURN as u32,
        ID_SET_APP_RULES,
    );
    app.set_controls = vec![
        app.set_paused,
        app.set_autopaste,
        app.set_autostart,
        app.set_double_ctrl,
        app.set_plain,
        app.set_position,
        app.set_hotkey,
        set_reset,
        set_minus,
        set_plus,
        app.set_interval_label,
        set_note,
        set_close,
        patterns_label,
        app_label,
        app.set_patterns,
        app.set_app_rules,
    ];

    if app.edit.0.is_null() || app.list.0.is_null() {
        return false;
    }
    subclass(app.edit);
    subclass(app.list);
    for hwnd in app.set_controls.clone() {
        subclass(hwnd);
    }
    SendMessageW(
        app.edit,
        EM_SETCUEBANNER,
        Some(WPARAM(1)),
        Some(LPARAM(w!("検索（タイプで絞り込み）").as_ptr() as isize)),
    );
    let dpi = app.dpi;
    SendMessageW(
        app.list,
        LB_SETITEMHEIGHT,
        Some(WPARAM(0)),
        Some(LPARAM(scale(30, dpi) as isize)),
    );
    apply_fonts(app);
    true
}

unsafe fn on_command(parent: HWND, id: i32, code: u32) {
    match (id, code) {
        (ID_EDIT, EN_CHANGE) => {
            let app = &mut *app_ptr(parent);
            app.anchor = None;
            refilter(parent);
            set_cursor(parent, 0);
        }
        (ID_CLEAR_SEARCH, BN_CLICKED) => {
            let edit = (*app_ptr(parent)).edit;
            set_text(edit, "");
            refilter(parent);
            set_cursor(parent, 0);
            let _ = SetFocus(Some(edit));
        }
        (ID_SORT, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.sort_mode = app.sort_mode.cycle(1);
            app.anchor = None;
            save_settings(parent);
            refilter(parent);
            set_cursor(parent, 0);
            let edit = (*app_ptr(parent)).edit;
            let _ = SetFocus(Some(edit));
        }
        (ID_SETTINGS_BTN, BN_CLICKED) => {
            let next = !(*app_ptr(parent)).show_settings;
            set_show_settings(parent, next);
        }
        (ID_JOIN, BN_CLICKED) => join_selected(parent, key_down(VK_MENU)),
        (ID_FIFO_SEL, BN_CLICKED) => start_selected_queue(parent, QueueMode::Fifo),
        (ID_LIFO_SEL, BN_CLICKED) => start_selected_queue(parent, QueueMode::Lifo),
        (ID_LINES, BN_CLICKED) => start_lines_queue(parent),
        (ID_CLEAR_SEL, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.selected.clear();
            app.anchor = None;
            let list = app.list;
            let _ = InvalidateRect(Some(list), None, false);
            update_bars(parent);
        }
        (ID_QUEUE_PASTE, BN_CLICKED) => paste_next_in_queue(parent, false),
        (ID_QUEUE_UNDO, BN_CLICKED) => undo_queue(parent),
        (ID_QUEUE_JOIN, BN_CLICKED) => join_queue(parent),
        (ID_QUEUE_TOGGLE_LIST, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.list_mode = if app.list_mode == ListMode::Queue {
                ListMode::History
            } else {
                ListMode::Queue
            };
            refilter(parent);
        }
        (ID_QUEUE_STOP, BN_CLICKED) => end_queue(parent, Some("FIFO/LIFOを終了しました")),
        (ID_RESUME, BN_CLICKED) => {
            set_paused(parent, false, true);
            let edit = (*app_ptr(parent)).edit;
            let _ = SetFocus(Some(edit));
        }
        // 設定画面
        (ID_SET_PAUSED, BN_CLICKED) => {
            let paused = is_checked((*app_ptr(parent)).set_paused);
            set_paused(parent, paused, true);
        }
        (ID_SET_AUTOPASTE, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.settings.auto_paste = is_checked(app.set_autopaste);
            save_settings(parent);
            refresh_status(parent);
        }
        (ID_SET_AUTOSTART, BN_CLICKED) => {
            let want = is_checked((*app_ptr(parent)).set_autostart);
            if settings::set_autostart(want) {
                flash(
                    parent,
                    if want {
                        "自動起動をオンにしました"
                    } else {
                        "自動起動をオフにしました"
                    },
                );
            } else {
                flash(parent, "自動起動の設定を変更できませんでした");
                sync_settings_controls(parent);
            }
        }
        (ID_SET_DOUBLE_CTRL, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.settings.double_ctrl_enabled = is_checked(app.set_double_ctrl);
            hook::set_double_ctrl(
                app.settings.double_ctrl_enabled,
                app.settings.double_ctrl_interval_ms,
            );
            save_settings(parent);
        }
        (ID_SET_PLAIN, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.settings.pattern_plain = is_checked(app.set_plain);
            save_settings(parent);
        }
        (ID_SET_POSITION, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.settings.display_position = app.settings.display_position.cycle();
            save_settings(parent);
            sync_settings_controls(parent);
        }
        (ID_SET_HOTKEY, BN_CLICKED) => {
            if (*app_ptr(parent)).capturing_hotkey {
                cancel_hotkey_capture(parent);
            } else {
                start_hotkey_capture(parent);
            }
        }
        (ID_SET_HOTKEY_RESET, BN_CLICKED) => {
            if (*app_ptr(parent)).capturing_hotkey {
                cancel_hotkey_capture(parent);
            }
            let default = SummonHotkey::default();
            unregister_summon(parent);
            if register_summon(parent, default) {
                let app = &mut *app_ptr(parent);
                app.settings.summon = default;
                app.settings.double_ctrl_enabled = true;
                app.settings.double_ctrl_interval_ms = 400;
                app.hotkey_registered = true;
                hook::set_double_ctrl(true, 400);
                save_settings(parent);
                sync_settings_controls(parent);
                flash(parent, "呼び出しキーを既定に戻しました");
            } else {
                let previous = (*app_ptr(parent)).settings.summon;
                let registered = register_summon(parent, previous);
                (*app_ptr(parent)).hotkey_registered = registered;
                flash(parent, "既定キーを登録できませんでした（競合）");
            }
        }
        (ID_SET_INTERVAL_MINUS, BN_CLICKED) | (ID_SET_INTERVAL_PLUS, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            let delta: i64 = if id == ID_SET_INTERVAL_MINUS { -50 } else { 50 };
            app.settings.double_ctrl_interval_ms =
                (app.settings.double_ctrl_interval_ms as i64 + delta).clamp(150, 1000) as u64;
            hook::set_double_ctrl(
                app.settings.double_ctrl_enabled,
                app.settings.double_ctrl_interval_ms,
            );
            save_settings(parent);
            sync_settings_controls(parent);
        }
        (ID_SET_CLOSE, BN_CLICKED) => set_show_settings(parent, false),
        (ID_SET_PATTERNS, EN_CHANGE) | (ID_SET_APP_RULES, EN_CHANGE) => {
            // 入力中も即効かせる（保存は設定を閉じるとき）
            let app = &*app_ptr(parent);
            let patterns = get_text(app.set_patterns);
            let rules = get_text(app.set_app_rules);
            let app = &mut *app_ptr(parent);
            app.settings.exclude_patterns = patterns;
            app.settings.app_exclude_rules = rules;
        }
        _ => {}
    }
}

unsafe fn on_tray(parent: HWND, lparam: LPARAM) {
    let event = (lparam.0 & 0xffff) as u32;
    match event {
        WM_LBUTTONUP => toggle_window(parent),
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            let (paused, queue_active) = {
                let app = &*app_ptr(parent);
                (app.settings.paused, app.queue.is_some())
            };
            let cmd = tray::show_menu(
                parent,
                paused,
                queue_active,
                settings::autostart_enabled(),
            );
            match cmd {
                tray::MENU_SHOW => show_full(parent),
                tray::MENU_TOGGLE_PAUSE => {
                    let paused = !(*app_ptr(parent)).settings.paused;
                    set_paused(parent, paused, true);
                }
                tray::MENU_FIFO => start_collect_queue(parent, QueueMode::Fifo),
                tray::MENU_LIFO => start_collect_queue(parent, QueueMode::Lifo),
                tray::MENU_SETTINGS => {
                    show_full(parent);
                    set_show_settings(parent, true);
                }
                tray::MENU_AUTOSTART => {
                    let want = !settings::autostart_enabled();
                    if settings::set_autostart(want) && (*app_ptr(parent)).show_settings {
                        sync_settings_controls(parent);
                    }
                }
                tray::MENU_QUIT => {
                    (*app_ptr(parent)).quitting = true;
                    save_settings(parent);
                    save_history_now(parent, true);
                    let _ = DestroyWindow(parent);
                }
                _ => {}
            }
        }
        _ => {}
    }
}

unsafe fn colorize(wparam: WPARAM, text: (u8, u8, u8), bg: (u8, u8, u8), brush: HBRUSH) -> LRESULT {
    let hdc = HDC(wparam.0 as *mut c_void);
    SetTextColor(hdc, rgb(text));
    SetBkColor(hdc, rgb(bg));
    LRESULT(brush.0 as isize)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // TaskbarCreated（エクスプローラ再起動でトレイが消えたら付け直す）
    let app = app_ptr(hwnd);
    if !app.is_null() && (*app).taskbar_created_msg != 0 && msg == (*app).taskbar_created_msg {
        tray::add(hwnd, (*app).settings.paused);
        return LRESULT(0);
    }
    match msg {
        WM_CREATE => {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            let app = &mut *(cs.lpCreateParams as *mut App);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as *mut App as isize);
            app.hwnd = hwnd;
            app.dpi = GetDpiForWindow(hwnd).max(96);
            app.brush_bg = CreateSolidBrush(rgb(BG));
            app.brush_surface = CreateSolidBrush(rgb(SURFACE));
            app.brush_sumi = CreateSolidBrush(rgb(SUMI));
            app.brush_border = CreateSolidBrush(rgb(BORDER));
            app.brush_selected = CreateSolidBrush(rgb(SELECTED_BG));
            app.font = make_font(app.dpi, 14);
            app.font_small = make_font(app.dpi, 12);
            app.taskbar_created_msg =
                RegisterWindowMessageW(w!("TaskbarCreated"));
            if !create_controls(hwnd) {
                return LRESULT(-1);
            }
            hook::set_main_hwnd(hwnd);
            hook::set_double_ctrl(
                app.settings.double_ctrl_enabled,
                app.settings.double_ctrl_interval_ms,
            );
            let app = &mut *app_ptr(hwnd);
            app.hook_handle = hook::install();
            let summon = app.settings.summon;
            app.hotkey_registered = register_summon(hwnd, summon);
            let _ = AddClipboardFormatListener(hwnd);
            tray::add(hwnd, app.settings.paused);
            // 設定画面は最初隠す
            for control in app.set_controls.clone() {
                show(control, false);
            }
            load_history(hwnd);
            refilter(hwnd);
            layout(hwnd);
            // 起動時点で入っている分も1回拾う（コピー元不明として素通し）
            on_clipboard_update(hwnd, true);
            LRESULT(0)
        }
        WM_SIZE => {
            layout(hwnd);
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let app = &*app_ptr(hwnd);
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = scale(340, app.dpi);
            mmi.ptMinTrackSize.y = scale(440, app.dpi);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let list = {
                let app = &mut *app_ptr(hwnd);
                app.dpi = (wparam.0 & 0xffff) as u32;
                let old_font = app.font;
                let old_small = app.font_small;
                app.font = make_font(app.dpi, 14);
                app.font_small = make_font(app.dpi, 12);
                apply_fonts(app);
                let _ = DeleteObject(HGDIOBJ(old_font.0));
                let _ = DeleteObject(HGDIOBJ(old_small.0));
                app.list
            };
            let dpi = (*app_ptr(hwnd)).dpi;
            SendMessageW(
                list,
                LB_SETITEMHEIGHT,
                Some(WPARAM(0)),
                Some(LPARAM(scale(30, dpi) as isize)),
            );
            let suggested = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            layout(hwnd);
            let _ = InvalidateRect(Some(hwnd), None, true);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xffff) as i32;
            let code = ((wparam.0 >> 16) & 0xffff) as u32;
            on_command(hwnd, id, code);
            LRESULT(0)
        }
        WM_HOTKEY => {
            if wparam.0 as i32 == HOTKEY_ID {
                toggle_window(hwnd);
            }
            LRESULT(0)
        }
        WM_CLIPBOARDUPDATE => {
            on_clipboard_update(hwnd, false);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_SAVE {
                let _ = KillTimer(Some(hwnd), TIMER_SAVE);
                save_history_now(hwnd, false);
            } else if wparam.0 == TIMER_NOTICE {
                let _ = KillTimer(Some(hwnd), TIMER_NOTICE);
                (*app_ptr(hwnd)).notice.clear();
                refresh_status(hwnd);
            }
            LRESULT(0)
        }
        hook::WM_APP_TOGGLE => {
            toggle_window(hwnd);
            LRESULT(0)
        }
        hook::WM_APP_SHOW => {
            show_full(hwnd);
            LRESULT(0)
        }
        hook::WM_APP_FIFO_PASTE => {
            paste_next_in_queue(hwnd, true);
            LRESULT(0)
        }
        hook::WM_APP_FIFO_UNDO => {
            undo_queue(hwnd);
            LRESULT(0)
        }
        hook::WM_APP_FIFO_STOP => {
            end_queue(hwnd, Some("FIFO/LIFOを終了しました"));
            LRESULT(0)
        }
        hook::WM_APP_TRAY => {
            on_tray(hwnd, lparam);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let app = &*app_ptr(hwnd);
            colorize(wparam, SUMI, SURFACE, app.brush_surface)
        }
        WM_CTLCOLORSTATIC => {
            let app = &*app_ptr(hwnd);
            // 空状態ラベルはリスト地、それ以外は生成り地
            if HWND(lparam.0 as *mut c_void) == app.empty_label {
                colorize(wparam, MUTED, SURFACE, app.brush_surface)
            } else {
                colorize(wparam, MUTED, BG, app.brush_bg)
            }
        }
        WM_CTLCOLORBTN => {
            let app = &*app_ptr(hwnd);
            colorize(wparam, SUMI, BG, app.brush_bg)
        }
        WM_ERASEBKGND => {
            let app = &*app_ptr(hwnd);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            FillRect(HDC(wparam.0 as *mut c_void), &rc, app.brush_bg);
            LRESULT(1)
        }
        WM_MEASUREITEM => {
            let app = &*app_ptr(hwnd);
            let mis = &mut *(lparam.0 as *mut MEASUREITEMSTRUCT);
            mis.itemHeight = scale(30, app.dpi) as u32;
            LRESULT(1)
        }
        WM_DRAWITEM => {
            draw_item(hwnd, &*(lparam.0 as *const DRAWITEMSTRUCT));
            LRESULT(1)
        }
        WM_CLOSE => {
            // 常駐アプリなので × では終了せず隠れる。終了はトレイから。
            if (*app_ptr(hwnd)).quitting {
                let _ = DestroyWindow(hwnd);
            } else {
                hide_window(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let app = &mut *app_ptr(hwnd);
            if app.capturing_hotkey {
                app.capturing_hotkey = false;
            }
            unregister_summon(hwnd);
            let _ = RemoveClipboardFormatListener(hwnd);
            tray::remove(hwnd);
            if let Some(hook_handle) = app.hook_handle.take() {
                hook::uninstall(hook_handle);
            }
            for brush in [
                app.brush_bg,
                app.brush_surface,
                app.brush_sumi,
                app.brush_border,
                app.brush_selected,
            ] {
                let _ = DeleteObject(HGDIOBJ(brush.0));
            }
            let _ = DeleteObject(HGDIOBJ(app.font.0));
            let _ = DeleteObject(HGDIOBJ(app.font_small.0));
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let ptr = app_ptr(hwnd);
            let result = DefWindowProcW(hwnd, msg, wparam, lparam);
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            result
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() -> Result<()> {
    // CLI接続: 引数がCLIコマンドならGUIを起動せずCLIとして実行する。
    // releaseはwindowsサブシステムでコンソールが無いため、親コンソールへ
    // AttachConsoleして標準出力をターミナルへ出す（単一exe方式）。
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    if pita_native_win32::cli::is_cli_invocation(&cli_args) {
        unsafe {
            let _ = windows::Win32::System::Console::AttachConsole(
                windows::Win32::System::Console::ATTACH_PARENT_PROCESS,
            );
        }
        std::process::exit(pita_native_win32::cli::run_cli(&cli_args));
    }
    let args: Vec<String> = std::env::args().collect();
    let autostart = args.iter().any(|a| a == AUTOSTART_ARG);
    unsafe {
        // 単一起動: 2回目は既存ウィンドウを表示して終わる。
        // --autostart 付きの2回目は常駐中の画面を勝手に出さない。
        let mutex = CreateMutexW(None, false, w!("Local\\pita-native-win32-single-instance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !autostart {
                if let Ok(existing) = FindWindowW(CLASS_NAME, None) {
                    let _ = PostMessageW(
                        Some(existing),
                        hook::WM_APP_SHOW,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
            let _ = CloseHandle(mutex);
            return Ok(());
        }

        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);

        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(Error::from_thread());
        }

        let dpi = GetDpiForSystem().max(96);
        let app = Box::into_raw(Box::new(App::new(instance)));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS_NAME,
            w!("pita"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            scale(420, dpi),
            scale(560, dpi),
            None,
            None,
            Some(instance),
            Some(app as *const c_void),
        )?;
        if autostart {
            // 自動起動時はウィンドウを出さず常駐だけする
            hook::set_full_visible(false);
        } else {
            show_full(hwnd);
        }
        let _ = UpdateWindow(hwnd);

        let mut msg = MSG::default();
        loop {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                0 | -1 => break,
                _ => {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        let _ = CloseHandle(mutex);
        Ok(())
    }
}

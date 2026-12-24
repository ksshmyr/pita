//! pita Win32 ネイティブ版シェル（UI・フック・トレイ・監視）。
//!
//! 現行 Tauri 版の仕様を Win32 標準コントロールで再現する:
//!   - 420x560、墨色と生成り、高密度。使われないボタンは隠す（任天堂方式）
//!   - 配色は OS 追従（既定）／ライト／ダーク固定。ハイコントラスト時は
//!     システム色＋Highlight 枠線（theme モジュール）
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
//!   - 接続済み: 除外判定、定型文マクロ展開、履歴の保存・読込
//!     （storage: DPAPI history.dpapi。画像は DIB⇔PNG data URL 変換で保持）、
//!     定型文エディタ、バックアップ／更新確認／定型文CSV入出力のUI入口、ヒント表示、
//!     専用アイコン、GUI-CLI同期（sync: 世代番号＋三方マージ）、
//!     設定統合（settings.json。CLI pause もここへ反映される）
//!   - 履歴・検索・キューは `model` のシェル側表現（core と仕様同一。
//!     検索は core の NFKC 正規化を使う）

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard_io;
mod clipboard_secret;
mod hook;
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
    Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE},
    Win32::UI::Accessibility::{
        NotifyWinEvent, CLSID_AccPropServices, HCF_HIGHCONTRASTON, HIGHCONTRASTW,
        IAccPropServices, PROPID_ACC_NAME,
    },
    Win32::UI::Controls::*,
    Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow},
    Win32::UI::Input::KeyboardAndMouse::*,
    Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass},
    Win32::UI::WindowsAndMessaging::*,
};

use clipboard_io::{ClipboardContent, ClipboardSource};
use pita_native_win32::core::templates as core_templates;
use pita_native_win32::core::{app_exclude as core_app, exclude as core_exclude, macro_expand};
use pita_native_win32::core::hint as core_hint;
use pita_native_win32::{backup, storage, sync, update};
use pita_native_win32::model::{self, History, Item, ItemKind, Queue, QueueMode, SortMode};
use pita_native_win32::settings::{
    self, DisplayPosition, HotkeyPurpose, Settings, SummonHotkey, AUTOSTART_ARG,
};
use pita_native_win32::theme::{self, ForcedColors, Palette};

// ---- 配色: theme モジュール（墨色と生成り。ライト/ダーク/ハイコントラスト） ----
// 現在の配色は App.palette。設定 theme と OS の状態から resolve する。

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
const ID_ADD_SNIPPET: i32 = 1033;
const ID_HINT_LABEL: i32 = 1034;
const ID_HINT_CLOSE: i32 = 1035;
const ID_SET_BACKUP_EXPORT: i32 = 1118;
const ID_SET_BACKUP_IMPORT: i32 = 1119;
const ID_SET_UPDATE_CHECK: i32 = 1120;
const ID_SET_CSV_IMPORT: i32 = 1121;
const ID_SET_CSV_EXPORT: i32 = 1122;
const ID_SET_AUTO_UPDATE: i32 = 1123;
const ID_SET_FIFO_HOTKEY: i32 = 1124;
const ID_SET_LIFO_HOTKEY: i32 = 1125;
const ID_SET_THEME: i32 = 1126;
const ID_ED_GROUP_LABEL: i32 = 1201;
const ID_ED_GROUP: i32 = 1202;
const ID_ED_NOTE_LABEL: i32 = 1203;
const ID_ED_NOTE: i32 = 1204;
const ID_ED_BODY_LABEL: i32 = 1205;
const ID_ED_BODY: i32 = 1206;
const ID_ED_SAVE: i32 = 1207;
const ID_ED_CANCEL: i32 = 1208;
const ID_ED_DELETE: i32 = 1209;
const ID_PROMPT_LABEL: i32 = 1210;
const ID_PROMPT_EDIT: i32 = 1211;
const ID_PROMPT_OK: i32 = 1212;
const ID_PROMPT_CANCEL: i32 = 1213;
const MENU_ROW_EDIT: usize = 3004;
/// 更新確認スレッドからの結果通知（LPARAM = Box<Option<UpdateInfo>>）
const WM_APP_UPDATE_RESULT: u32 = WM_APP + 40;
const WM_APP_SYNC_STAMP: u32 = WM_APP + 41;
/// 自動更新のダウンロード・検証完了通知
/// (LPARAM = Box<(Result<PendingUpdate, String>, bool)>。bool は即適用するか)
const WM_APP_UPDATE_STAGED: u32 = WM_APP + 42;
/// GUI-CLI同期: 履歴ファイル変化を定期確認するタイマー
const TIMER_SYNC: usize = 3;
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

/// パスフレーズ入力パネルの用途。
enum PromptAction {
    None,
    ExportBackup(std::path::PathBuf),
    ImportBackup(String),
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
    add_snippet_btn: HWND,
    hint_label: HWND,
    hint_close: HWND,
    // 定型文エディタ
    ed_controls: Vec<HWND>,
    ed_group: HWND,
    /// グループ候補コンボボックス内の EDIT 子ウィンドウ（キー処理用）
    ed_group_edit: HWND,
    ed_note: HWND,
    ed_body: HWND,
    ed_delete: HWND,
    // パスフレーズ入力
    prompt_controls: Vec<HWND>,
    prompt_label: HWND,
    prompt_edit: HWND,
    // 設定画面のコントロール
    set_controls: Vec<HWND>,
    set_paused: HWND,
    set_autopaste: HWND,
    set_autostart: HWND,
    set_double_ctrl: HWND,
    set_plain: HWND,
    set_position: HWND,
    set_hotkey: HWND,
    set_fifo_hotkey: HWND,
    set_lifo_hotkey: HWND,
    set_interval_label: HWND,
    set_patterns: HWND,
    set_app_rules: HWND,
    set_auto_update: HWND,
    set_update_check: HWND,
    set_theme: HWND,

    font: HFONT,
    font_small: HFONT,
    brush_bg: HBRUSH,
    brush_surface: HBRUSH,
    brush_accent: HBRUSH,
    brush_border: HBRUSH,
    brush_selected: HBRUSH,
    dpi: u32,
    /// 現在の配色（theme::resolve の結果）。OS・設定の変化で作り直す
    palette: Palette,
    /// OS のアニメーション設定がオフか（reduced-motion 相当）。
    /// native 版に遷移アニメーションは無く、押下時の文字ずらしだけ止める
    reduced_motion: bool,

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
    show_editor: bool,
    editing_id: Option<u64>,
    editor_snapshot: String,
    editor_warned: bool,
    prompt_action: PromptAction,
    seen_hints: std::collections::HashSet<core_hint::HintContext>,
    hint_use_count: u32,
    active_hint: Option<core_hint::HintContext>,
    update_info: Option<update::UpdateInfo>,
    /// 検証済みで適用待ちの更新。設定の「更新を適用」で置き換えて再起動する。
    pending_update: Option<update::PendingUpdate>,
    /// 自動更新のダウンロード・検証が進行中か (二重起動防止)。
    update_downloading: bool,
    sync_stamp: Option<(u64, u64)>,
    /// 前回同期時点の保存形式項目列とスタンプ（GUI-CLI三方マージの base）。
    sync_base: Vec<storage::HistoryItem>,
    sync_base_stamp: Option<sync::FileStamp>,
    /// settings.json の変化検知用（CLI pause 等の取り込み）。
    settings_stamp: Option<(u64, i128)>,
    /// ホットキーキャプチャ中の用途（None = キャプチャしていない）。
    capturing_hotkey: Option<HotkeyPurpose>,
    hotkey_registered: bool,
    composing: bool,
    last_written_seq: u32,
    last_seen_text: Option<String>,
    undo_removed: Option<(Item, usize)>,
    prev_position: Option<(i32, i32)>,
    notice: String,
    mouse_down_index: Option<usize>,
    hover_btn: HWND,
    hover_row: Option<usize>,
    taskbar_created_msg: u32,
    hook_handle: Option<HHOOK>,
    quitting: bool,
    history_dirty: bool,
    /// PNG→DIB 変換できなかった画像項目。表示はできないが、
    /// 保存時に元の位置へ戻して消さない。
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
        // SAFETY: OS の配色状態を読むだけ。ウィンドウ生成前でも呼べる
        let palette = unsafe {
            theme::resolve(
                settings.theme,
                settings::os_prefers_dark(),
                forced_colors(),
            )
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
            add_snippet_btn: HWND::default(),
            hint_label: HWND::default(),
            hint_close: HWND::default(),
            ed_controls: Vec::new(),
            ed_group: HWND::default(),
            ed_group_edit: HWND::default(),
            ed_note: HWND::default(),
            ed_body: HWND::default(),
            ed_delete: HWND::default(),
            prompt_controls: Vec::new(),
            prompt_label: HWND::default(),
            prompt_edit: HWND::default(),
            set_controls: Vec::new(),
            set_paused: HWND::default(),
            set_autopaste: HWND::default(),
            set_autostart: HWND::default(),
            set_double_ctrl: HWND::default(),
            set_plain: HWND::default(),
            set_position: HWND::default(),
            set_hotkey: HWND::default(),
            set_fifo_hotkey: HWND::default(),
            set_lifo_hotkey: HWND::default(),
            set_interval_label: HWND::default(),
            set_patterns: HWND::default(),
            set_app_rules: HWND::default(),
            set_auto_update: HWND::default(),
            set_update_check: HWND::default(),
            set_theme: HWND::default(),
            font: HFONT::default(),
            font_small: HFONT::default(),
            brush_bg: HBRUSH::default(),
            brush_surface: HBRUSH::default(),
            brush_accent: HBRUSH::default(),
            brush_border: HBRUSH::default(),
            brush_selected: HBRUSH::default(),
            dpi: 96,
            palette,
            reduced_motion: unsafe { prefers_reduced_motion() },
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
            show_editor: false,
            editing_id: None,
            editor_snapshot: String::new(),
            editor_warned: false,
            prompt_action: PromptAction::None,
            seen_hints: std::collections::HashSet::new(),
            hint_use_count: 0,
            active_hint: None,
            update_info: None,
            pending_update: None,
            update_downloading: false,
            sync_stamp: None,
            sync_base: Vec::new(),
            sync_base_stamp: None,
            settings_stamp: None,
            capturing_hotkey: None,
            hotkey_registered: false,
            composing: false,
            last_written_seq: 0,
            last_seen_text: None,
            undo_removed: None,
            prev_position: None,
            notice: String::new(),
            mouse_down_index: None,
            hover_btn: HWND::default(),
            hover_row: None,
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

/// ハイコントラスト（forced-colors 相当）ならシステム色を返す。
unsafe fn forced_colors() -> Option<ForcedColors> {
    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    SystemParametersInfoW(
        SPI_GETHIGHCONTRAST,
        hc.cbSize,
        Some(&mut hc as *mut HIGHCONTRASTW as *mut c_void),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    )
    .ok()?;
    if !hc.dwFlags.contains(HCF_HIGHCONTRASTON) {
        return None;
    }
    unsafe fn sys(index: SYS_COLOR_INDEX) -> (u8, u8, u8) {
        let c = GetSysColor(index);
        ((c & 0xff) as u8, ((c >> 8) & 0xff) as u8, ((c >> 16) & 0xff) as u8)
    }
    Some(ForcedColors {
        window: unsafe { sys(COLOR_WINDOW) },
        window_text: unsafe { sys(COLOR_WINDOWTEXT) },
        highlight: unsafe { sys(COLOR_HIGHLIGHT) },
        highlight_text: unsafe { sys(COLOR_HIGHLIGHTTEXT) },
        gray_text: unsafe { sys(COLOR_GRAYTEXT) },
    })
}

/// OS の「アニメーションを表示する」がオフか（prefers-reduced-motion 相当）。
/// 読めない場合はアニメーションあり扱い（従来動作）。
unsafe fn prefers_reduced_motion() -> bool {
    let mut enabled: i32 = 1;
    let ok = SystemParametersInfoW(
        SPI_GETCLIENTAREAANIMATION,
        0,
        Some(&mut enabled as *mut i32 as *mut c_void),
        SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
    )
    .is_ok();
    ok && enabled == 0
}

/// palette から地色ブラシを作り直す（旧ブラシは破棄）。
unsafe fn rebuild_brushes(app: &mut App) {
    let old = [
        app.brush_bg,
        app.brush_surface,
        app.brush_accent,
        app.brush_border,
        app.brush_selected,
    ];
    app.brush_bg = CreateSolidBrush(rgb(app.palette.bg));
    app.brush_surface = CreateSolidBrush(rgb(app.palette.surface));
    app.brush_accent = CreateSolidBrush(rgb(app.palette.accent));
    app.brush_border = CreateSolidBrush(rgb(app.palette.border));
    app.brush_selected = CreateSolidBrush(rgb(app.palette.selected));
    for brush in old {
        if !brush.0.is_null() {
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
    }
}

/// タイトルバーとスクロールバーを配色に追随させる。
/// ダーク時のスクロールバーは未公開の DarkMode_Explorer テーマを使う
/// （効かない環境では標準のまま。描画自体は自前なので致命的ではない）。
unsafe fn apply_theme_to_window(parent: HWND) {
    let app = &*app_ptr(parent);
    let dark: i32 = if app.palette.dark { 1 } else { 0 };
    let _ = DwmSetWindowAttribute(
        parent,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark as *const i32 as *const c_void,
        std::mem::size_of::<i32>() as u32,
    );
    let theme_name: PCWSTR = if app.palette.dark {
        w!("DarkMode_Explorer")
    } else {
        PCWSTR::null()
    };
    for hwnd in [
        app.list,
        app.edit,
        app.ed_group,
        app.ed_note,
        app.ed_body,
        app.set_patterns,
        app.set_app_rules,
        app.prompt_edit,
    ] {
        if !hwnd.0.is_null() {
            let _ = SetWindowTheme(hwnd, theme_name, PCWSTR::null());
        }
    }
}

/// 設定・OS の状態から配色を決め直し、変わっていれば全面再描画する。
/// OS のダーク切替（WM_SETTINGCHANGE）・ハイコントラスト切替・
/// 設定画面での切替・settings.json 外部変更の共通入口。
unsafe fn refresh_theme(parent: HWND) {
    let next = {
        let app = &*app_ptr(parent);
        theme::resolve(
            app.settings.theme,
            settings::os_prefers_dark(),
            forced_colors(),
        )
    };
    let app = &mut *app_ptr(parent);
    app.reduced_motion = prefers_reduced_motion();
    if app.palette == next {
        return;
    }
    app.palette = next;
    rebuild_brushes(app);
    apply_theme_to_window(parent);
    let _ = RedrawWindow(
        Some(parent),
        None,
        None,
        RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
    );
}

/// スクリーンリーダー向けの名前を付ける（Tauri 版 aria-label 相当）。
/// 見た目の文字と読み上げ名が違うコントロール（× ボタン、入力欄）用。
/// 失敗しても起動・操作は止めない。
unsafe fn set_acc_names(app: &App) {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    // 既に初期化済みなら S_FALSE / RPC_E_CHANGED_MODE が返るだけ
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let Ok(service) =
        CoCreateInstance::<_, IAccPropServices>(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER)
    else {
        return;
    };
    let names: [(HWND, &str); 11] = [
        (app.edit, "履歴を検索"),
        (app.list, "履歴"),
        (app.clear_search, "検索をクリア"),
        (app.hint_close, "ヒントを閉じる"),
        (app.sort_btn, "並び替え（押すと切り替わります）"),
        (app.settings_btn, "除外と監視の設定"),
        (app.ed_group, "定型文のグループ"),
        (app.ed_note, "定型文のメモ"),
        (app.ed_body, "定型文の本文"),
        (app.set_patterns, "除外する文字列"),
        (app.set_app_rules, "除外するアプリとウィンドウ"),
    ];
    for (hwnd, name) in names {
        if hwnd.0.is_null() {
            continue;
        }
        let wide_name = wide(name);
        let _ = service.SetHwndPropStr(
            hwnd,
            OBJID_CLIENT.0 as u32,
            0,
            PROPID_ACC_NAME,
            PCWSTR(wide_name.as_ptr()),
        );
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// DrawTextW 用。末尾 NUL を含めると豆腐として描かれるため付けない。
fn wide_draw(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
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
    // aria-live 相当: ステータスの変化を支援技術へ知らせる
    NotifyWinEvent(EVENT_OBJECT_NAMECHANGE, status, OBJID_CLIENT.0, 0);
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
                // 項目文字列は読み上げ名（owner-draw なので見た目には出ない）
                let strings = visible
                    .iter()
                    .map(|id| {
                        app.history
                            .get(*id)
                            .map(|i| {
                                model::accessible_label(i, app.selected.contains(&i.id))
                            })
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
    // 定型文ビューでは追加ボタンを出す（任天堂方式: 文脈がある時だけ）
    let show_add = app.sort_mode == SortMode::Snippets
        && !app.indicator
        && !app.show_settings
        && !app.show_editor
        && app.list_mode == ListMode::History;
    show(app.add_snippet_btn, show_add);

    // ヒント: 文脈が変わった時だけ一度出す（core::hint）
    let hint_ctx = if app.indicator || app.show_settings || app.show_editor {
        None
    } else {
        core_hint::active_hint_context(&core_hint::ActiveHintInput {
            queue_active: app.queue.is_some(),
            snippets_view: app.sort_mode == SortMode::Snippets,
            seen: &app.seen_hints,
            use_count: app.hint_use_count,
        })
    };
    if hint_ctx != app.active_hint {
        let app = &mut *app_ptr(parent);
        app.active_hint = hint_ctx;
    }
    show(app.hint_label, hint_ctx.is_some());
    show(app.hint_close, hint_ctx.is_some());
    if let Some(ctx) = hint_ctx {
        set_text(app.hint_label, ctx.text());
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
    let margin = scale(12, dpi);
    let gap = scale(8, dpi);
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
    let edit_h = scale(38, dpi);
    // クリアボタンの場所は常時確保し、検索欄の幅が跳ねないようにする
    let clear_w = scale(34, dpi);
    let _ = MoveWindow(app.edit, margin, y, w - clear_w, edit_h, true);
    if clear_w > 0 {
        let _ = MoveWindow(app.clear_search, margin + w - clear_w + scale(4, dpi), y + scale(4, dpi), clear_w - scale(4, dpi), edit_h - scale(8, dpi), true);
    }
    y += edit_h + gap;

    let bar_h = scale(32, dpi);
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

    if IsWindowVisible(app.add_snippet_btn).as_bool() {
        let _ = MoveWindow(app.add_snippet_btn, margin, y, scale(140, dpi), bar_h, true);
        y += bar_h + gap;
    }
    let footer_h = scale(32, dpi);
    let hint_h = if IsWindowVisible(app.hint_label).as_bool() {
        scale(24, dpi) + gap
    } else {
        0
    };
    let body_h = (rc.bottom - rc.top - y - gap - footer_h - hint_h - margin).max(0);
    if app.show_settings {
        layout_settings(parent, margin, y, w, body_h);
    } else if app.show_editor {
        layout_editor(parent, margin, y, w, body_h);
    } else if !matches!(app.prompt_action, PromptAction::None) {
        layout_prompt(parent, margin, y, w, body_h);
    } else {
        let _ = MoveWindow(app.list, margin, y, w, body_h, true);
        let _ = MoveWindow(app.empty_label, margin, y, w, body_h, true);
    }
    if hint_h > 0 {
        let hint_y = y + body_h + gap;
        let close_w = scale(28, dpi);
        let _ = MoveWindow(app.hint_label, margin, hint_y, w - close_w - gap, scale(24, dpi), true);
        let _ = MoveWindow(app.hint_close, margin + w - close_w, hint_y, close_w, scale(24, dpi), true);
    }
    let footer_y = y + body_h + gap + hint_h;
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
    // FIFO/LIFO開始キーの行が増えた分、行高を詰めて全体の高さを保つ
    let row_h = scale(20, dpi);
    let btn_h = scale(24, dpi);
    let gap = scale(4, dpi);
    let bottom = y + body_h;
    macro_rules! place {
        ($hwnd:expr, $h:expr, $width:expr) => {{
            let _ = MoveWindow($hwnd, x, y, $width, $h, true);
            y += $h + gap;
        }};
    }
    // チェックボックス列 (自動更新は set_controls の末尾)
    for hwnd in [
        app.set_paused,
        app.set_autopaste,
        app.set_autostart,
        app.set_double_ctrl,
        app.set_plain,
        app.set_auto_update,
    ] {
        place!(hwnd, row_h, w);
    }
    // 表示位置・呼び出しキー・間隔はボタン行
    let half = (w - gap) / 2;
    let _ = MoveWindow(app.set_position, x, y, half, btn_h, true);
    let _ = MoveWindow(
        app.set_hotkey,
        x + half + gap,
        y,
        w - half - gap,
        btn_h,
        true,
    );
    y += btn_h + gap;
    // 配色（OS追従/ライト/ダーク）。全幅ボタン1行
    let _ = MoveWindow(app.set_theme, x, y, w, btn_h, true);
    y += btn_h + gap;
    // FIFO開始・LIFO開始キー（半分ずつ）
    let _ = MoveWindow(app.set_fifo_hotkey, x, y, half, btn_h, true);
    let _ = MoveWindow(
        app.set_lifo_hotkey,
        x + half + gap,
        y,
        w - half - gap,
        btn_h,
        true,
    );
    y += btn_h + gap;
    // 間隔: ラベル + − / ＋ 、右に既定に戻す
    let label_w = scale(150, dpi);
    let btn_w = scale(36, dpi);
    let reset_w = scale(110, dpi);
    let _ = MoveWindow(app.set_interval_label, x, y, label_w, row_h, true);
    // set_controls: [.., position, hotkey, fifo_hotkey, lifo_hotkey, reset, minus, plus, ...]
    let minus = app.set_controls[10];
    let plus = app.set_controls[11];
    let reset = app.set_controls[9];
    let _ = MoveWindow(minus, x + label_w + gap, y, btn_w, row_h, true);
    let _ = MoveWindow(plus, x + label_w + gap * 2 + btn_w, y, btn_w, row_h, true);
    let _ = MoveWindow(reset, x + w - reset_w, y, reset_w, row_h, true);
    y += row_h + gap;

    // バックアップ／更新確認（set_controls[19..22]）
    {
        let third = (w - gap * 2) / 3;
        for (i, btn) in app.set_controls[19..22].iter().enumerate() {
            let _ = MoveWindow(*btn, x + (third + gap) * i as i32, y, third, btn_h, true);
        }
        y += btn_h + gap;
    }
    // 定型文CSV入出力（set_controls[22..24]）
    {
        let half = (w - gap) / 2;
        for (i, btn) in app.set_controls[22..24].iter().enumerate() {
            let _ = MoveWindow(*btn, x + (half + gap) * i as i32, y, half, btn_h, true);
        }
        y += btn_h + gap;
    }
    let patterns_label = app.set_controls[15];
    let app_label = app.set_controls[16];
    let note = app.set_controls[13];
    let close = app.set_controls[14];
    place!(patterns_label, scale(18, dpi), w);
    let patterns_h = scale(24, dpi);
    place!(app.set_patterns, patterns_h, w);
    place!(app_label, scale(18, dpi), w);
    let rules_h = scale(24, dpi);
    place!(app.set_app_rules, rules_h, w);
    // 残りは注記と閉じるボタン（同じ行に並べて重なりを避ける）
    let close_h = scale(24, dpi);
    let close_w = scale(120, dpi);
    let note_h = (bottom - y).max(scale(18, dpi));
    let _ = MoveWindow(note, x, y, w - close_w - gap, note_h, true);
    let _ = MoveWindow(close, x + w - close_w, y, close_w, close_h, true);
}

/// 定型文エディタ。グループ・メモ・本文を縦に積み、下に保存/やめる/削除。
unsafe fn layout_editor(parent: HWND, x: i32, mut y: i32, w: i32, body_h: i32) {
    let app = &*app_ptr(parent);
    let dpi = app.dpi;
    let gap = scale(4, dpi);
    let label_h = scale(20, dpi);
    let edit_h = scale(32, dpi);
    let bottom = y + body_h;
    let c = &app.ed_controls;
    // [group_label, group, note_label, note, body_label, body, save, cancel, delete]
    for (i, h) in [(0usize, label_h), (1, edit_h), (2, label_h), (3, edit_h), (4, label_h)] {
        // コンボボックスの高さはドロップダウン一覧の高さ。閉じた見た目は
        // フォントで決まるので、候補が数件見える高さを渡して行送りは edit_h
        let height = if i == 1 { scale(220, dpi) } else { h };
        let _ = MoveWindow(c[i], x, y, w, height, true);
        y += h + gap;
    }
    let btn_h = scale(32, dpi);
    let body_edit_h = (bottom - y - btn_h - gap).max(scale(60, dpi));
    let _ = MoveWindow(c[5], x, y, w, body_edit_h, true);
    y += body_edit_h + gap;
    let third = (w - gap * 2) / 3;
    for (i, btn) in [c[6], c[7], c[8]].iter().enumerate() {
        if IsWindowVisible(*btn).as_bool() {
            let _ = MoveWindow(*btn, x + (third + gap) * i as i32, y, third, btn_h, true);
        }
    }
}

/// パスフレーズ入力。説明・入力・決定/やめるだけ。
unsafe fn layout_prompt(parent: HWND, x: i32, mut y: i32, w: i32, _body_h: i32) {
    let app = &*app_ptr(parent);
    let dpi = app.dpi;
    let gap = scale(6, dpi);
    let _ = MoveWindow(app.prompt_label, x, y, w, scale(44, dpi), true);
    y += scale(44, dpi) + gap;
    let _ = MoveWindow(app.prompt_edit, x, y, w, scale(32, dpi), true);
    y += scale(32, dpi) + gap;
    let half = (w - gap) / 2;
    let c = &app.prompt_controls;
    let _ = MoveWindow(c[2], x, y, half, scale(32, dpi), true);
    let _ = MoveWindow(c[3], x + half + gap, y, w - half - gap, scale(32, dpi), true);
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

/// 角丸矩形を塗って枠を描く（ボタン・キー枠用）。
unsafe fn round_fill(hdc: HDC, rc: RECT, radius: i32, fill: (u8, u8, u8), border: (u8, u8, u8)) {
    let brush = CreateSolidBrush(rgb(fill));
    let pen = CreatePen(PS_SOLID, 1, rgb(border));
    let old_b = SelectObject(hdc, HGDIOBJ(brush.0));
    let old_p = SelectObject(hdc, HGDIOBJ(pen.0));
    let _ = RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    let _ = DeleteObject(HGDIOBJ(brush.0));
    let _ = DeleteObject(HGDIOBJ(pen.0));
}

/// プッシュボタンの自前描画。地は生成り、枠1px、角丸6px。
/// 主操作（保存・まとめて貼る・貼る）だけ墨地にして階層を付ける。
unsafe fn draw_button(parent: HWND, dis: &DRAWITEMSTRUCT) {
    let app = &*app_ptr(parent);
    let rc = dis.rcItem;
    // 親地で角を消す
    FillRect(dis.hDC, &rc, app.brush_bg);
    let id = dis.CtlID as i32;
    let primary = matches!(id, ID_ED_SAVE | ID_JOIN | ID_QUEUE_PASTE | ID_PROMPT_OK);
    let pressed = dis.itemState.0 & ODS_SELECTED.0 != 0;
    let focused = dis.itemState.0 & ODS_FOCUS.0 != 0;
    let disabled = dis.itemState.0 & ODS_DISABLED.0 != 0;
    let hovered = app.hover_btn == dis.hwndItem;
    let palette = app.palette;
    let (fill, text_color, border) = if primary {
        (palette.accent, palette.on_accent, palette.accent)
    } else if pressed {
        (palette.selected, palette.text, palette.muted)
    } else if hovered {
        (palette.hover, palette.text, palette.muted)
    } else {
        (palette.surface, palette.text, palette.border)
    };
    let inset = RECT { left: rc.left, top: rc.top, right: rc.right - 1, bottom: rc.bottom - 1 };
    round_fill(dis.hDC, inset, scale(6, app.dpi), fill, border);
    if focused {
        // 主操作でもフォーカスが見えるよう、内側に枠を出す。
        // ハイコントラストでは太くして確実に分かるようにする
        let f = RECT { left: rc.left + 2, top: rc.top + 2, right: rc.right - 3, bottom: rc.bottom - 3 };
        let ring = if primary { palette.on_accent } else { palette.accent };
        let pen = CreatePen(PS_SOLID, if palette.forced_colors { 2 } else { 1 }, rgb(ring));
        let old_p = SelectObject(dis.hDC, HGDIOBJ(pen.0));
        let old_b = SelectObject(dis.hDC, GetStockObject(NULL_BRUSH));
        let _ = RoundRect(dis.hDC, f.left, f.top, f.right, f.bottom, scale(4, app.dpi), scale(4, app.dpi));
        SelectObject(dis.hDC, old_p);
        SelectObject(dis.hDC, old_b);
        let _ = DeleteObject(HGDIOBJ(pen.0));
    }
    let label = get_text(dis.hwndItem);
    let old_font = SelectObject(dis.hDC, HGDIOBJ(app.font.0));
    SetBkMode(dis.hDC, TRANSPARENT);
    SetTextColor(dis.hDC, rgb(if disabled { palette.muted } else { text_color }));
    let mut text = wide_draw(&label);
    let mut trc = rc;
    if pressed && !app.reduced_motion {
        trc.top += 1;
        trc.bottom += 1;
    }
    DrawTextW(dis.hDC, &mut text, &mut trc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
    SelectObject(dis.hDC, old_font);
}

/// owner-draw 本体。選択行は淡い生成りの洗い＋左の墨バー（墨地反転はしない）。
/// クイックキーは枠囲み、メタは実測幅、ホバー行だけ右端に操作を出す。
unsafe fn draw_item(parent: HWND, dis: &DRAWITEMSTRUCT) {
    if dis.CtlType == ODT_BUTTON {
        draw_button(parent, dis);
        return;
    }
    let app = &*app_ptr(parent);
    let rc = dis.rcItem;
    let selected_row = dis.itemState.0 & ODS_SELECTED.0 != 0;
    if dis.itemID == u32::MAX {
        FillRect(dis.hDC, &rc, app.brush_surface);
        return;
    }
    let index = dis.itemID as usize;
    enum Row<'a> {
        History(&'a Item),
        Queue(&'a Item, usize, usize),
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
    let multi_selected = matches!(row, Row::History(_)) && app.selected.contains(&item.id);
    let queue_done = queue_state.map(|(pos, qi)| pos < qi).unwrap_or(false);
    let queue_next = queue_state.map(|(pos, qi)| pos == qi).unwrap_or(false);
    let hovered = app.hover_row == Some(index) && queue_state.is_none();

    let palette = app.palette;
    let bg = if selected_row || multi_selected {
        palette.selected
    } else if hovered {
        palette.hover
    } else {
        palette.surface
    };
    let brush = CreateSolidBrush(rgb(bg));
    FillRect(dis.hDC, &rc, brush);
    let _ = DeleteObject(HGDIOBJ(brush.0));
    if selected_row || multi_selected {
        let bar = RECT { right: rc.left + scale(3, app.dpi), ..rc };
        FillRect(dis.hDC, &bar, app.brush_accent);
    }
    if palette.forced_colors && (selected_row || multi_selected) {
        // ハイコントラスト: 地の色では示せないので Highlight の枠線で示す
        // （カーソル行は太く、まとめ選択は細く。Tauri 版 forced-colors と同じ）
        let width = if selected_row { 2 } else { 1 };
        let pen = CreatePen(PS_SOLID, width, rgb(palette.accent));
        let old_p = SelectObject(dis.hDC, HGDIOBJ(pen.0));
        let old_b = SelectObject(dis.hDC, GetStockObject(NULL_BRUSH));
        let inset = width / 2;
        let _ = Rectangle(
            dis.hDC,
            rc.left + inset,
            rc.top + inset,
            rc.right - inset,
            rc.bottom - inset,
        );
        SelectObject(dis.hDC, old_p);
        SelectObject(dis.hDC, old_b);
        let _ = DeleteObject(HGDIOBJ(pen.0));
    }

    let old_font = SelectObject(dis.hDC, HGDIOBJ(app.font.0));
    SetBkMode(dis.hDC, TRANSPARENT);
    let pad = scale(10, app.dpi);
    let main_color = if queue_done { palette.muted } else { palette.text };
    let sub_color = palette.muted;

    // 左端: クイックキー枠（履歴）/ 順番（キュー）
    let left_label = match queue_state {
        Some((pos, qi)) => if pos < qi { "済".to_string() } else { format!("{}", pos - qi + 1) },
        None => model::quick_key_for_index(index).map(|c| c.to_string()).unwrap_or_default(),
    };
    let chip_w = scale(20, app.dpi);
    let chip_h = scale(20, app.dpi);
    let chip = RECT {
        left: rc.left + pad,
        top: rc.top + (rc.bottom - rc.top - chip_h) / 2,
        right: rc.left + pad + chip_w,
        bottom: rc.top + (rc.bottom - rc.top + chip_h) / 2,
    };
    if !left_label.is_empty() {
        let (fill, border, tc) = if selected_row {
            (palette.accent, palette.accent, palette.on_accent)
        } else {
            (palette.surface, palette.border, palette.muted)
        };
        round_fill(dis.hDC, chip, scale(5, app.dpi), fill, border);
        SelectObject(dis.hDC, HGDIOBJ(app.font_small.0));
        SetTextColor(dis.hDC, rgb(tc));
        let mut t = wide_draw(&left_label);
        let mut trc = chip;
        DrawTextW(dis.hDC, &mut t, &mut trc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dis.hDC, HGDIOBJ(app.font.0));
    }
    let mut text_left = rc.left + pad + chip_w + scale(8, app.dpi);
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
        text_left += thumb_w + scale(8, app.dpi);
    }

    // 右端: ホバー/カーソル行の操作（ピン・編集・削除）。場所はその行だけ使う。
    let show_actions = queue_state.is_none() && (hovered || selected_row);
    let actions_w = if show_actions { scale(78, app.dpi) } else { 0 };
    if show_actions {
        SelectObject(dis.hDC, HGDIOBJ(app.font_small.0));
        let glyphs = [if item.pinned { "★" } else { "☆" }, "編集", "×"];
        for (i, g) in glyphs.iter().enumerate() {
            let cell = RECT {
                left: rc.right - pad - actions_w + scale(26, app.dpi) * i as i32,
                right: rc.right - pad - actions_w + scale(26, app.dpi) * (i as i32 + 1),
                ..rc
            };
            SetTextColor(dis.hDC, rgb(if i == 0 && item.pinned { palette.text } else { palette.muted }));
            let mut t = wide_draw(g);
            let mut trc = cell;
            DrawTextW(dis.hDC, &mut t, &mut trc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        }
        SelectObject(dis.hDC, HGDIOBJ(app.font.0));
    }

    // メタ情報は実測幅（固定110pxで本文を圧迫しない）
    let mut meta_parts: Vec<String> = Vec::new();
    if multi_selected {
        if let Some(order) = selected_order(app, item.id) {
            meta_parts.push(format!("[{order}]"));
        }
    }
    if item.pinned && !show_actions {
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
    SelectObject(dis.hDC, HGDIOBJ(app.font_small.0));
    let mut size = SIZE::default();
    let meta_wide = wide_draw(&meta);
    let _ = GetTextExtentPoint32W(dis.hDC, &meta_wide, &mut size);
    let meta_w = size.cx.min(scale(130, app.dpi));
    SetTextColor(dis.hDC, rgb(sub_color));
    let mut meta_rc = RECT {
        left: rc.right - pad - actions_w - meta_w,
        right: rc.right - pad - actions_w,
        ..rc
    };
    let mut meta_text = wide_draw(&meta);
    DrawTextW(dis.hDC, &mut meta_text, &mut meta_rc,
        DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
    SelectObject(dis.hDC, HGDIOBJ(app.font.0));

    // 本文。グループ・メモは淡色の添えとして後ろに置く
    let body = if queue_next {
        format!("▶ {}", item.first_line())
    } else if item.kind == ItemKind::Image {
        format!("画像 {}×{}", item.image_width, item.image_height)
    } else {
        item.first_line()
    };
    let extra = [item.group.as_str(), item.note.as_str()]
        .iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
    let body_right = (rc.right - pad - actions_w - meta_w - scale(8, app.dpi)).max(text_left);
    SetTextColor(dis.hDC, rgb(main_color));
    let mut text_rc = RECT { left: text_left, right: body_right, ..rc };
    if extra.is_empty() {
        let mut text = wide_draw(&body);
        DrawTextW(dis.hDC, &mut text, &mut text_rc,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
    } else {
        // 本文を先に実測し、余った幅にだけ添えを出す（本文の識別を優先）
        let mut bsize = SIZE::default();
        let _ = GetTextExtentPoint32W(dis.hDC, &wide_draw(&body), &mut bsize);
        let avail = body_right - text_left;
        if bsize.cx >= avail {
            let mut text = wide_draw(&body);
            DrawTextW(dis.hDC, &mut text, &mut text_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
        } else {
            let mut text = wide_draw(&body);
            DrawTextW(dis.hDC, &mut text, &mut text_rc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(dis.hDC, HGDIOBJ(app.font_small.0));
            SetTextColor(dis.hDC, rgb(sub_color));
            let mut erc = RECT { left: text_left + bsize.cx + scale(8, app.dpi), right: body_right, ..rc };
            let mut etext = wide_draw(&extra);
            DrawTextW(dis.hDC, &mut etext, &mut erc,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
            SelectObject(dis.hDC, HGDIOBJ(app.font.0));
        }
    }

    let line = RECT { top: rc.bottom - 1, ..rc };
    FillRect(dis.hDC, &line, app.brush_border);
    SelectObject(dis.hDC, old_font);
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
    app.settings.seen_hints = app.seen_hints.clone();
    app.settings.hint_use_count = app.hint_use_count;
    app.settings.sort_mode_dword = match app.sort_mode {
        SortMode::Recent => 0,
        SortMode::Frequent => 1,
        SortMode::Snippets => 2,
    };
    app.settings.save();
    app.settings_stamp = settings_file_stamp();
}

/// settings.json の (長さ, 更新時刻ナノ秒)。外部変更検知用。
fn settings_file_stamp() -> Option<(u64, i128)> {
    let path = settings::settings_file_path().ok()?;
    let stamp = sync::stamp_file(&path).ok().flatten()?;
    Some((stamp.len, stamp.modified_nanos.unwrap_or(0)))
}

/// CLI 等が settings.json を書き換えたら取り込む（pause・除外パターン等）。
/// 設定画面表示中・ホットキー捕捉中は次回へ回す（編集中の値を潰さない）。
/// 呼び出しキー／二重Ctrlが変わっていたら登録も追随する。
/// FIFO/LIFO開始キーは設定の丸ごと差し替えで自然に取り込まれる
/// （ウィンドウ内ショートカットなので OS 登録の追随は不要）。
unsafe fn check_external_settings_change(parent: HWND) {
    let stamp = settings_file_stamp();
    let app = &*app_ptr(parent);
    if stamp == app.settings_stamp || app.show_settings || app.capturing_hotkey.is_some() {
        return;
    }
    let Ok(path) = settings::settings_file_path() else { return };
    let Ok(Some(loaded)) = settings::try_load_from(&path) else {
        (*app_ptr(parent)).settings_stamp = stamp;
        return;
    };
    let old_summon = app.settings.summon;
    let old_double = (
        app.settings.double_ctrl_enabled,
        app.settings.double_ctrl_interval_ms,
    );
    let app = &mut *app_ptr(parent);
    app.settings = loaded;
    app.settings_stamp = stamp;
    app.seen_hints = app.settings.seen_hints.clone();
    app.hint_use_count = app.settings.hint_use_count;
    if (app.settings.double_ctrl_enabled, app.settings.double_ctrl_interval_ms) != old_double {
        hook::set_double_ctrl(
            app.settings.double_ctrl_enabled,
            app.settings.double_ctrl_interval_ms,
        );
    }
    if app.settings.summon != old_summon {
        let summon = app.settings.summon;
        app.hotkey_registered = register_summon(parent, summon);
    }
    tray::add(parent, app.settings.paused);
    refresh_theme(parent);
    update_bars(parent);
    refresh_status(parent);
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
        app.hint_use_count = app.hint_use_count.saturating_add(1);
        if app.hint_use_count <= core_hint::FIRST_HINT_USE_LIMIT {
            save_settings(parent);
        }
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

/// 起動時に保存済み履歴を読む。画像項目（PNG data URL）は DIB へ変換して
/// 表示・貼り付けできる形にする。読んだ内容を GUI-CLI 同期の base とする。
unsafe fn load_history(parent: HWND) {
    let Ok(path) = storage::history_file_path() else { return };
    let outcome = match sync::load_history_synced(
        &path,
        storage::dpapi_protect,
        storage::dpapi_unprotect,
    ) {
        Ok(outcome) => outcome,
        Err(_) => return, // 読めない場合は空で始める（上書きは保存時までしない）
    };
    let app = &mut *app_ptr(parent);
    app.sync_base = outcome.items.clone();
    app.sync_base_stamp = outcome.stamp.clone();
    apply_storage_items(parent, outcome.items);
}

/// ヒント既読・使用回数を設定から復元する。
unsafe fn load_hints(parent: HWND) {
    let app = &mut *app_ptr(parent);
    app.seen_hints = app.settings.seen_hints.clone();
    app.hint_use_count = app.settings.hint_use_count;
}

/// GUI-CLI同期: CLI等が履歴ファイルを書き換えたら三方マージで取り込む。
/// 自分の保存直後は stamp を更新してあるので誤検知しない。
/// 未保存変更がある間は取り込まず、保存時のマージ（save_history_merged）に任せる。
unsafe fn check_external_history_change(parent: HWND) {
    check_external_settings_change(parent);
    let stamp = sync::history_stamp();
    let app = &*app_ptr(parent);
    if stamp == app.sync_stamp || app.history_dirty {
        return;
    }
    // 編集中・プロンプト中は取り込みを次回へ回す
    if app.show_editor || !matches!(app.prompt_action, PromptAction::None) {
        return;
    }
    let Ok(path) = storage::history_file_path() else { return };
    let Ok(remote) = sync::load_history_synced(
        &path,
        storage::dpapi_protect,
        storage::dpapi_unprotect,
    ) else {
        return;
    };
    let current = current_storage_items(parent);
    let base = (*app_ptr(parent)).sync_base.clone();
    let merged = sync::merge_histories(&base, &current, &remote.items);
    let needs_save = merged.items != remote.items;
    let app = &mut *app_ptr(parent);
    app.sync_base = remote.items;
    app.sync_base_stamp = remote.stamp;
    app.sync_stamp = sync::history_stamp();
    apply_storage_items(parent, merged.items);
    refilter(parent);
    if needs_save {
        mark_history_dirty(parent);
    }
}

/// 現在の履歴を保存形式で（変換できない画像の保持分も元の位置へ戻す）。
unsafe fn current_storage_items(parent: HWND) -> Vec<storage::HistoryItem> {
    let mut items = history_storage_items(parent);
    let preserved = (*app_ptr(parent)).preserved_image_items.clone();
    for (pos, image) in &preserved {
        if !items.iter().any(|i| i.id == image.id) {
            let at = (*pos).min(items.len());
            items.insert(at, image.clone());
        }
    }
    items
}

/// 保存完了の反映: base を実際に書かれた内容へ進め、外部変更を
/// マージした場合は画面へも取り込む（未保存変更が無いときだけ）。
unsafe fn on_history_saved(parent: HWND, outcome: Option<sync::MergedSaveOutcome>) {
    match outcome {
        Some(outcome) => {
            let app = &mut *app_ptr(parent);
            app.sync_base = outcome.items.clone();
            app.sync_base_stamp = outcome.stamp.clone();
            app.sync_stamp = sync::history_stamp();
            if outcome.external_merged
                && !app.history_dirty
                && !app.show_editor
                && matches!(app.prompt_action, PromptAction::None)
            {
                apply_storage_items(parent, outcome.items);
                refilter(parent);
            }
        }
        None => {
            // 保存失敗: 未保存状態に戻して次の機会に再試行する
            (*app_ptr(parent)).history_dirty = true;
        }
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
    let (items, base, base_stamp) = {
        let app = &mut *app_ptr(parent);
        if !app.history_dirty {
            return;
        }
        app.history_dirty = false;
        (
            current_storage_items(parent),
            app.sync_base.clone(),
            app.sync_base_stamp.clone(),
        )
    };
    let Ok(path) = storage::history_file_path() else {
        (*app_ptr(parent)).history_dirty = true;
        return;
    };
    let generation =
        SAVE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    if synchronous {
        let outcome = sync::save_history_merged(
            &path,
            &base,
            base_stamp.as_ref(),
            &items,
            sync::WRITER_GUI,
            storage::dpapi_protect,
            storage::dpapi_unprotect,
        )
        .ok();
        on_history_saved(parent, outcome);
    } else {
        // 数十MB級になり得るため UI スレッド外で書く。
        // より新しい保存が始まっていたら古い分は捨てる（新しい保存が
        // 同じ変更を含むため）。書き込み自体は sync のロックで直列化される。
        let hwnd_raw = parent.0 as isize;
        std::thread::spawn(move || {
            if SAVE_GENERATION.load(std::sync::atomic::Ordering::SeqCst) != generation {
                return;
            }
            let outcome = sync::save_history_merged(
                &path,
                &base,
                base_stamp.as_ref(),
                &items,
                sync::WRITER_GUI,
                storage::dpapi_protect,
                storage::dpapi_unprotect,
            )
            .ok();
            let boxed = Box::new(outcome);
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_APP_SYNC_STAMP,
                    WPARAM(0),
                    LPARAM(Box::into_raw(boxed) as isize),
                )
            };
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
    set_checked(app.set_auto_update, app.settings.auto_update);
    // 更新ボタンは状態で文言が変わる: 適用待ち > 取得中 > 確認
    set_text(
        app.set_update_check,
        if app.pending_update.is_some() {
            "更新を適用"
        } else if app.update_downloading {
            "取得中…"
        } else {
            "更新確認"
        },
    );
    set_text(
        app.set_theme,
        &format!("配色: {}（押すと切替）", app.settings.theme.label()),
    );
    set_text(
        app.set_position,
        &format!("表示位置: {}", app.settings.display_position.label()),
    );
    set_text(
        app.set_hotkey,
        &if app.capturing_hotkey == Some(HotkeyPurpose::Summon) {
            "キーを押す…（Esc取消）".to_string()
        } else {
            format!("キー: {}（変更）", app.settings.summon.label())
        },
    );
    set_text(
        app.set_fifo_hotkey,
        &if app.capturing_hotkey == Some(HotkeyPurpose::Fifo) {
            "キーを押す…（Esc取消）".to_string()
        } else {
            format!("FIFO: {}（変更）", app.settings.fifo.label())
        },
    );
    set_text(
        app.set_lifo_hotkey,
        &if app.capturing_hotkey == Some(HotkeyPurpose::Lifo) {
            "キーを押す…（Esc取消）".to_string()
        } else {
            format!("LIFO: {}（変更）", app.settings.lifo.label())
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

// ---- 定型文エディタ ----

unsafe fn editor_contents(parent: HWND) -> (String, String, String) {
    let app = &*app_ptr(parent);
    (
        get_text(app.ed_group).trim().to_string(),
        get_text(app.ed_note).trim().to_string(),
        get_text(app.ed_body),
    )
}

unsafe fn set_show_editor(parent: HWND, show_editor: bool) {
    {
        let app = &mut *app_ptr(parent);
        app.show_editor = show_editor;
        if show_editor {
            app.indicator = false;
            app.show_settings = false;
        }
    }
    let app = &*app_ptr(parent);
    show(app.list, !show_editor);
    show(app.empty_label, false);
    for hwnd in &app.ed_controls {
        show(*hwnd, show_editor);
    }
    if show_editor {
        for hwnd in &app.set_controls {
            show(*hwnd, false);
        }
        show(app.ed_delete, app.editing_id.is_some());
        let body = app.ed_body;
        let _ = SetFocus(Some(body));
        // 本文末尾へカーソル
        SendMessageW(body, EM_SETSEL, Some(WPARAM(usize::MAX)), Some(LPARAM(-1)));
    }
    update_bars(parent);
    layout(parent);
}

/// カーソル行（または新規）でエディタを開く。画像は編集できない。
unsafe fn open_editor(parent: HWND, target: Option<u64>) {
    let (group, note, body) = match target {
        Some(id) => {
            let app = &*app_ptr(parent);
            match app.history.get(id) {
                Some(item) if item.kind == ItemKind::Text => {
                    (item.group.clone(), item.note.clone(), item.text.clone())
                }
                _ => {
                    flash(parent, "画像は編集できません");
                    return;
                }
            }
        }
        None => (String::new(), String::new(), String::new()),
    };
    {
        let app = &mut *app_ptr(parent);
        app.editing_id = target;
        app.editor_snapshot = format!("{group}\u{1}{note}\u{1}{body}");
        app.editor_warned = false;
        // グループ候補を現在の定型文から作り直す（Tauri 版 datalist 相当）
        let candidates = model::snippet_group_candidates(&app.history.items);
        SendMessageW(app.ed_group, CB_RESETCONTENT, None, None);
        for candidate in &candidates {
            SendMessageW(
                app.ed_group,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide(candidate).as_ptr() as isize)),
            );
        }
        set_text(app.ed_group, &group);
        set_text(app.ed_note, &note);
        set_text(app.ed_body, &body);
    }
    set_show_editor(parent, true);
}

unsafe fn close_editor(parent: HWND, force: bool) {
    if !force {
        let (group, note, body) = editor_contents(parent);
        let app = &*app_ptr(parent);
        let current = format!("{group}\u{1}{note}\u{1}{body}");
        if current != app.editor_snapshot && !app.editor_warned {
            (*app_ptr(parent)).editor_warned = true;
            flash(parent, "未保存の変更があります。もう一度 Esc で破棄します");
            return;
        }
    }
    (*app_ptr(parent)).editing_id = None;
    set_show_editor(parent, false);
    refilter(parent);
    let edit = (*app_ptr(parent)).edit;
    let _ = SetFocus(Some(edit));
}

unsafe fn save_editor(parent: HWND) {
    let (group, note, body) = editor_contents(parent);
    if body.trim().is_empty() {
        flash(parent, "本文が空です");
        return;
    }
    let now = now_ms();
    let app = &mut *app_ptr(parent);
    match app.editing_id {
        Some(id) => {
            // 同じ本文の別項目があればそちらへ寄せて重複させない
            let dup = app
                .history
                .items
                .iter()
                .find(|i| i.id != id && i.kind == ItemKind::Text && i.text == body)
                .map(|i| i.id);
            if let Some(dup_id) = dup {
                app.history.remove(id);
                if let Some(item) = app.history.items.iter_mut().find(|i| i.id == dup_id) {
                    item.pinned = true;
                    item.group = group;
                    item.note = note;
                }
            } else if let Some(item) = app.history.items.iter_mut().find(|i| i.id == id) {
                item.text = body;
                item.pinned = true;
                item.group = group;
                item.note = note;
            }
        }
        None => {
            if let Some(id) = app.history.add_text(&body, now) {
                if let Some(item) = app.history.items.iter_mut().find(|i| i.id == id) {
                    item.pinned = true;
                    item.group = group;
                    item.note = note;
                }
            }
        }
    }
    app.editing_id = None;
    mark_history_dirty(parent);
    set_show_editor(parent, false);
    // 定型文ビューで見せる
    (*app_ptr(parent)).sort_mode = SortMode::Snippets;
    save_settings(parent);
    refilter(parent);
    set_cursor(parent, 0);
    flash(parent, "定型文を保存しました");
    let edit = (*app_ptr(parent)).edit;
    let _ = SetFocus(Some(edit));
}

unsafe fn delete_editor_item(parent: HWND) {
    let app = &mut *app_ptr(parent);
    if let Some(id) = app.editing_id.take() {
        if let Some((item, pos)) = app.history.remove(id) {
            app.selected.retain(|x| *x != id);
            app.undo_removed = Some((item, pos));
            mark_history_dirty(parent);
        }
    }
    set_show_editor(parent, false);
    refilter(parent);
    flash(parent, "定型文を削除しました（Ctrl+Zで元に戻す）");
    let edit = (*app_ptr(parent)).edit;
    let _ = SetFocus(Some(edit));
}

// ---- パスフレーズ入力とバックアップ／更新 ----

unsafe fn show_prompt(parent: HWND, action: PromptAction, label: &str) {
    {
        let app = &mut *app_ptr(parent);
        app.prompt_action = action;
        app.indicator = false;
        set_text(app.prompt_label, label);
        set_text(app.prompt_edit, "");
    }
    let app = &*app_ptr(parent);
    show(app.list, false);
    show(app.empty_label, false);
    for hwnd in &app.set_controls {
        show(*hwnd, false);
    }
    for hwnd in &app.prompt_controls {
        show(*hwnd, true);
    }
    let edit = app.prompt_edit;
    let _ = SetFocus(Some(edit));
    layout(parent);
}

unsafe fn hide_prompt(parent: HWND) {
    (*app_ptr(parent)).prompt_action = PromptAction::None;
    let app = &*app_ptr(parent);
    for hwnd in &app.prompt_controls {
        show(*hwnd, false);
    }
    show(app.list, true);
    update_bars(parent);
    layout(parent);
    let edit = app.edit;
    let _ = SetFocus(Some(edit));
}

/// 現在の履歴を保存形式へ（画像は DIB→PNG data URL 変換、失敗分は保持分で補う）。
unsafe fn history_storage_items(parent: HWND) -> Vec<storage::HistoryItem> {
    let app = &*app_ptr(parent);
    let mut items: Vec<storage::HistoryItem> = Vec::new();
    for i in &app.history.items {
        let id = if i.storage_id.is_empty() {
            format!("{}-{}", i.copied_at_ms, i.id)
        } else {
            i.storage_id.clone()
        };
        let base = storage::HistoryItem {
            id,
            text: i.text.clone(),
            kind: storage::ItemKind::Text,
            image_data_url: None,
            image_width: None,
            image_height: None,
            copied_at: i.copied_at_ms as i64,
            use_count: i.use_count,
            pinned: i.pinned,
            group: if i.group.is_empty() { None } else { Some(i.group.clone()) },
            note: if i.note.is_empty() { None } else { Some(i.note.clone()) },
        };
        if i.kind == ItemKind::Image {
            match pita_native_win32::png::dib_to_png_data_url(&i.dib) {
                Ok(url) => items.push(storage::HistoryItem {
                    text: String::new(),
                    kind: storage::ItemKind::Image,
                    image_data_url: Some(url),
                    image_width: Some(i.image_width.max(0) as u32),
                    image_height: Some(i.image_height.max(0) as u32),
                    ..base
                }),
                Err(_) => {} // 変換できない画像は保存対象から外す（容量ガードと同方針）
            }
        } else {
            items.push(base);
        }
    }
    items
}

/// 保存形式の項目列をシェル履歴へ取り込む（画像は PNG→DIB 変換）。
/// 変換できない画像は preserved へ退避して消さない。
unsafe fn apply_storage_items(parent: HWND, items: Vec<storage::HistoryItem>) {
    let app = &mut *app_ptr(parent);
    app.history.items.clear();
    app.preserved_image_items.clear();
    app.selected.clear();
    app.anchor = None;
    for (pos, item) in items.into_iter().enumerate() {
        if item.is_image() {
            let decoded = item.image_data_url.as_deref().and_then(|url| {
                let rgba = pita_native_win32::png::png_data_url_to_rgba(url).ok()?;
                let dib = pita_native_win32::png::rgba_to_dib(&rgba).ok()?;
                Some((dib, rgba.width, rgba.height))
            });
            match decoded {
                Some((dib, w, h)) => {
                    let id = app.history.next_id();
                    let mut converted = Item::image_item(
                        id,
                        dib,
                        8, // CF_DIB
                        w as i32,
                        h as i32,
                        item.copied_at.max(0) as u64,
                    );
                    converted.storage_id = item.id.clone();
                    converted.use_count = item.use_count.max(1);
                    converted.pinned = item.pinned;
                    converted.group = item.group.clone().unwrap_or_default();
                    converted.note = item.note.clone().unwrap_or_default();
                    app.history.items.push(converted);
                }
                None => app.preserved_image_items.push((pos, item)),
            }
            continue;
        }
        let id = app.history.next_id();
        let mut converted = Item::text_item(id, item.text.clone(), item.copied_at.max(0) as u64);
        converted.storage_id = item.id.clone();
        converted.use_count = item.use_count.max(1);
        converted.pinned = item.pinned;
        converted.group = item.group.clone().unwrap_or_default();
        converted.note = item.note.clone().unwrap_or_default();
        app.history.items.push(converted);
    }
}

unsafe fn pick_file(
    parent: HWND,
    save: bool,
    title: &str,
    default_name: &str,
    filter_text: &str,
) -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
        OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let mut buf = vec![0u16; 1024];
    if save {
        let name: Vec<u16> = format!("{default_name}\0").encode_utf16().collect();
        buf[..name.len()].copy_from_slice(&name);
    }
    let filter: Vec<u16> = filter_text.encode_utf16().collect();
    let title_w: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: parent,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buf.as_mut_ptr()),
        nMaxFile: buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        Flags: if save {
            OFN_OVERWRITEPROMPT | OFN_HIDEREADONLY | OFN_PATHMUSTEXIST
        } else {
            OFN_FILEMUSTEXIST | OFN_HIDEREADONLY
        },
        ..Default::default()
    };
    let ok = if save {
        GetSaveFileNameW(&mut ofn)
    } else {
        GetOpenFileNameW(&mut ofn)
    };
    if !ok.as_bool() {
        return None;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
    if len == 0 {
        return None;
    }
    Some(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

const JSON_FILTER: &str = "JSON (*.json)\0*.json\0すべてのファイル\0*.*\0\0";
const CSV_FILTER: &str = "CSV (*.csv)\0*.csv\0すべてのファイル\0*.*\0\0";

/// 定型文CSV取り込み（グループ,メモ,本文。UTF-8 / Shift_JIS 両対応）。
/// CLI の templates import と同じ core 処理を使う。
unsafe fn start_csv_import(parent: HWND) {
    let Some(path) = pick_file(parent, false, "定型文CSVを取り込む", "", CSV_FILTER) else {
        return;
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(_) => {
            flash(parent, "CSVを読み込めませんでした");
            return;
        }
    };
    let parsed = core_templates::parse_templates_csv(&core_templates::decode_csv_bytes(&bytes));
    if parsed.rows.is_empty() {
        flash(parent, "取り込める定型文がありませんでした（グループ,メモ,本文 のCSV）");
        return;
    }
    let result = core_templates::import_templates(
        &current_storage_items(parent),
        &parsed.rows,
        now_ms() as i64,
    );
    let (added, updated, skipped) = (result.added, result.updated, parsed.skipped);
    apply_storage_items(parent, result.items);
    mark_history_dirty(parent);
    refilter(parent);
    set_cursor(parent, 0);
    let skipped_note = if skipped > 0 {
        format!("・{skipped}行スキップ")
    } else {
        String::new()
    };
    flash(parent, &format!("CSV取り込み: 追加{added}件・更新{updated}件{skipped_note}"));
}

/// 定型文CSV書き出し。Excelで文字化けしないよう BOM 付き UTF-8（Tauri版と同じ）。
unsafe fn start_csv_export(parent: HWND) {
    let items = current_storage_items(parent);
    let count = items.iter().filter(|i| i.pinned && !i.is_image()).count();
    if count == 0 {
        flash(parent, "書き出せる定型文がありません");
        return;
    }
    let Some(path) = pick_file(
        parent,
        true,
        "定型文CSVを書き出す",
        "pita-templates.csv",
        CSV_FILTER,
    ) else {
        return;
    };
    let csv = format!("\u{FEFF}{}", core_templates::templates_to_csv(&items));
    match std::fs::write(&path, csv) {
        Ok(()) => flash(parent, &format!("定型文{count}件をCSVに書き出しました")),
        Err(_) => flash(parent, "CSVに書き出せませんでした"),
    }
}

unsafe fn start_backup_export(parent: HWND) {
    if let Some(path) = pick_file(parent, true, "バックアップを書き出す", "pita-backup.json", JSON_FILTER) {
        show_prompt(
            parent,
            PromptAction::ExportBackup(path),
            "暗号化する場合はパスフレーズを入力してください。\n空のまま決定すると平文JSONで書き出します。",
        );
    }
}

unsafe fn start_backup_import(parent: HWND) {
    let Some(path) = pick_file(parent, false, "バックアップを読み込む", "", JSON_FILTER) else {
        return;
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            if backup::is_encrypted_backup_text(&text) {
                show_prompt(
                    parent,
                    PromptAction::ImportBackup(text),
                    "このバックアップは暗号化されています。\nパスフレーズを入力してください。",
                );
            } else {
                finish_backup_import(parent, backup::parse_backup(&text));
            }
        }
        Err(_) => flash(parent, "ファイルを読み込めませんでした"),
    }
}

unsafe fn finish_backup_import(
    parent: HWND,
    parsed: std::result::Result<backup::PlainBackup, String>,
) {
    match parsed {
        Ok(backup_data) => {
            let current = history_storage_items(parent);
            let merged = backup::merge_histories(current, backup_data.items);
            let count = merged.len();
            apply_storage_items(parent, merged);
            mark_history_dirty(parent);
            refilter(parent);
            set_cursor(parent, 0);
            flash(parent, &format!("バックアップを読み込みました（{count}件）"));
        }
        Err(reason) => flash(parent, &format!("読み込めませんでした: {reason}")),
    }
}

unsafe fn confirm_prompt(parent: HWND) {
    let passphrase = get_text((*app_ptr(parent)).prompt_edit);
    let action = std::mem::replace(
        &mut (*app_ptr(parent)).prompt_action,
        PromptAction::None,
    );
    hide_prompt(parent);
    match action {
        PromptAction::None => {}
        PromptAction::ExportBackup(path) => {
            let items = history_storage_items(parent);
            let now = now_ms() as i64;
            let result = if passphrase.is_empty() {
                Ok(backup::export_backup_json(items, now))
            } else {
                backup::encrypt_backup(items, &passphrase, now)
            };
            match result.and_then(|text| {
                std::fs::write(&path, text).map_err(|e| e.to_string())
            }) {
                Ok(()) => flash(
                    parent,
                    if passphrase.is_empty() {
                        "バックアップを書き出しました（平文）"
                    } else {
                        "バックアップを書き出しました（暗号化）"
                    },
                ),
                Err(reason) => flash(parent, &format!("書き出せませんでした: {reason}")),
            }
        }
        PromptAction::ImportBackup(text) => {
            finish_backup_import(parent, backup::decrypt_backup(&text, &passphrase));
        }
    }
}

/// 更新確認を別スレッドで実行し、結果を WM_APP_UPDATE_RESULT で受ける。
unsafe fn start_update_check(parent: HWND, manual: bool) {
    let hwnd_raw = parent.0 as isize;
    std::thread::spawn(move || {
        let info = update::check_for_update();
        let boxed = Box::into_raw(Box::new((info, manual)));
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut c_void)),
                WM_APP_UPDATE_RESULT,
                WPARAM(0),
                LPARAM(boxed as isize),
            );
        }
    });
    if manual {
        flash(parent, "更新を確認しています…");
    }
}

unsafe fn on_update_result(parent: HWND, lparam: LPARAM) {
    let (info, manual) = *Box::from_raw(lparam.0 as *mut (Option<update::UpdateInfo>, bool));
    // 確認時刻を記録（日次制御）
    if let Ok(dir) = storage::app_data_dir() {
        let path = dir.join("update-state.json");
        let mut state = update::UpdateState::load(&path);
        state.mark_checked(now_ms() as i64);
        if let Some(info) = &info {
            if state.should_notify(info) {
                // 通知したら既読にしない（次回も知らせる）。手動確認では即表示。
            }
        }
        let _ = state.save(&path);
    }
    match info {
        Some(info) => {
            let text = info.banner_text();
            let auto_update = (*app_ptr(parent)).settings.auto_update;
            let already_pending = (*app_ptr(parent))
                .pending_update
                .as_ref()
                .is_some_and(|p| p.version == info.version);
            (*app_ptr(parent)).update_info = Some(info.clone());
            if already_pending {
                flash(
                    parent,
                    &format!("{text}。設定の「更新を適用」で再起動します"),
                );
            } else if auto_update || manual {
                // 自動更新オン、または手動確認 (適用の意思表示) なら
                // 裏で取得・検証する。手動のときだけ取得後にそのまま適用する。
                flash(parent, &format!("{text}。取得しています…"));
                start_update_stage(parent, info, manual);
            } else {
                flash(
                    parent,
                    &format!("{text}（設定の「更新確認」で取得できます）"),
                );
            }
        }
        None => {
            if manual {
                flash(parent, "最新版です");
            }
        }
    }
}

/// 新版の配布物を別スレッドでダウンロード・検証し、適用待ちにする。
/// `apply_when_ready` は手動操作のときだけ true (そのクリックが確認になる)。
unsafe fn start_update_stage(parent: HWND, info: update::UpdateInfo, apply_when_ready: bool) {
    if (*app_ptr(parent)).update_downloading {
        return;
    }
    (*app_ptr(parent)).update_downloading = true;
    sync_settings_controls(parent);
    let hwnd_raw = parent.0 as isize;
    std::thread::spawn(move || {
        let result = storage::app_data_dir().and_then(|dir| {
            update::stage_update(&info, update::current_install_kind(), &dir)
        });
        let boxed = Box::into_raw(Box::new((result, apply_when_ready)));
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd_raw as *mut c_void)),
                WM_APP_UPDATE_STAGED,
                WPARAM(0),
                LPARAM(boxed as isize),
            );
        }
    });
}

unsafe fn on_update_staged(parent: HWND, lparam: LPARAM) {
    let (result, apply_when_ready) =
        *Box::from_raw(
            lparam.0 as *mut (std::result::Result<update::PendingUpdate, String>, bool),
        );
    (*app_ptr(parent)).update_downloading = false;
    match result {
        Ok(pending) => {
            let version = pending.version.clone();
            (*app_ptr(parent)).pending_update = Some(pending);
            sync_settings_controls(parent);
            if apply_when_ready {
                apply_pending_update(parent);
            } else {
                flash(
                    parent,
                    &format!(
                        "v{version} の更新準備ができました。設定の「更新を適用」で再起動します"
                    ),
                );
            }
        }
        Err(reason) => {
            sync_settings_controls(parent);
            flash(
                parent,
                &format!("更新を取得できませんでした: {reason}"),
            );
            // 手動操作だった場合は手動ダウンロードへ誘導する
            if apply_when_ready {
                if let Some(info) = (*app_ptr(parent)).update_info.clone() {
                    let _ = update::open_releases_page(&info);
                }
            }
        }
    }
}

/// 適用待ちの更新を適用して再起動する (ユーザーの確認クリック後だけ呼ぶ)。
/// FIFO/LIFO 作業中はキューを失うため適用しない。
unsafe fn apply_pending_update(parent: HWND) {
    let Some(pending) = (*app_ptr(parent)).pending_update.clone() else {
        return;
    };
    if (*app_ptr(parent)).queue.is_some() {
        flash(
            parent,
            "FIFO/LIFO の途中です。終了してから「更新を適用」を押してください",
        );
        return;
    }
    save_settings(parent);
    save_history_now(parent, true);
    let result = match pending.kind {
        update::InstallKind::Portable => {
            let current = match std::env::current_exe() {
                Ok(path) => path,
                Err(e) => {
                    flash(parent, &format!("更新を適用できません: {e}"));
                    return;
                }
            };
            match update::apply_portable(&current, &pending.staged_path) {
                Ok(_old) => {
                    // 新版を起動する。単一起動ミューテックスは旧プロセスの
                    // 終了待ちのため --after-update でリトライさせる。
                    match std::process::Command::new(&current)
                        .arg("--after-update")
                        .spawn()
                    {
                        Ok(_) => Ok(()),
                        Err(e) => {
                            let _ = update::rollback_portable(&current);
                            Err(format!("新版を起動できず旧版に戻しました: {e}"))
                        }
                    }
                }
                Err(reason) => Err(reason),
            }
        }
        update::InstallKind::Installer => {
            // サイレント更新。インストーラーが完了後に新版を常駐起動する
            // (/UPDATE)。こちらは先に終了してファイルのロックを解く。
            std::process::Command::new(&pending.staged_path)
                .args(["/S", "/UPDATE"])
                .spawn()
                .map(|_| ())
                .map_err(|e| format!("インストーラーを起動できません: {e}"))
        }
    };
    match result {
        Ok(()) => {
            (*app_ptr(parent)).quitting = true;
            let _ = DestroyWindow(parent);
        }
        Err(reason) => flash(parent, &reason),
    }
}

unsafe fn set_show_settings(parent: HWND, show_settings: bool) {
    if !show_settings && (*app_ptr(parent)).capturing_hotkey.is_some() {
        cancel_hotkey_capture(parent);
    }
    {
        let app = &mut *app_ptr(parent);
        app.show_settings = show_settings;
        if show_settings {
            app.indicator = false;
        }
    }
    if show_settings {
        let app = &mut *app_ptr(parent);
        app.show_editor = false;
        for hwnd in &app.ed_controls.clone() {
            show(*hwnd, false);
        }
    }
    let app = &*app_ptr(parent);
    show(app.list, !show_settings && !app.show_editor);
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

/// 現在押されている修飾キーを SummonHotkey の mods ビットで返す。
fn current_modifier_mods() -> u32 {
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
    mods
}

unsafe fn start_hotkey_capture(parent: HWND, purpose: HotkeyPurpose) {
    // 今の呼び出しキーを押した瞬間にウィンドウが閉じないよう一時的に外す。
    // FIFO/LIFO開始は OS 登録していないが、呼び出しキーの一時解除は
    // どの用途のキャプチャでも同じく行い、確定/取消で戻す。
    unregister_summon(parent);
    (*app_ptr(parent)).capturing_hotkey = Some(purpose);
    sync_settings_controls(parent);
    let app = &*app_ptr(parent);
    let btn = match purpose {
        HotkeyPurpose::Summon => app.set_hotkey,
        HotkeyPurpose::Fifo => app.set_fifo_hotkey,
        HotkeyPurpose::Lifo => app.set_lifo_hotkey,
    };
    let _ = SetFocus(Some(btn));
}

unsafe fn cancel_hotkey_capture(parent: HWND) {
    let app = &mut *app_ptr(parent);
    if app.capturing_hotkey.is_none() {
        return;
    }
    app.capturing_hotkey = None;
    let current = app.settings.summon;
    app.hotkey_registered = register_summon(parent, current);
    sync_settings_controls(parent);
}

/// キャプチャ中のキー入力。true を返したら消費済み。
unsafe fn handle_hotkey_capture(parent: HWND, vk: u32) -> bool {
    let Some(purpose) = (*app_ptr(parent)).capturing_hotkey else {
        return false;
    };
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
    let candidate = SummonHotkey {
        mods: current_modifier_mods(),
        vk,
    };
    // 自分の用途は予約から外れる（現在と同じ組み合わせの再入力可）。
    // 他用途の現在の組み合わせ・内部予約との重複は理由を出して継続する。
    let others = (*app_ptr(parent)).settings.other_hotkeys(purpose);
    if let Err(reason) = candidate.validate_for(purpose, &others) {
        // キャプチャは続けて、別の組み合わせを押せるようにする
        flash(parent, &reason);
        return true;
    }
    match purpose {
        HotkeyPurpose::Summon => {
            // 新キーを登録し、競合したら旧キーに戻す
            if register_summon(parent, candidate) {
                let app = &mut *app_ptr(parent);
                app.settings.summon = candidate;
                app.capturing_hotkey = None;
                app.hotkey_registered = true;
                save_settings(parent);
                sync_settings_controls(parent);
                flash(
                    parent,
                    &format!("呼び出しキーを {} にしました", candidate.label()),
                );
            } else {
                let app = &mut *app_ptr(parent);
                app.capturing_hotkey = None;
                let previous = app.settings.summon;
                app.hotkey_registered = register_summon(parent, previous);
                sync_settings_controls(parent);
                flash(
                    parent,
                    "他のアプリと競合して登録できませんでした。元のキーのままです",
                );
            }
        }
        HotkeyPurpose::Fifo | HotkeyPurpose::Lifo => {
            // ウィンドウ内ショートカットなので OS 登録はしない。
            // キャプチャ中に外していた呼び出しキーを戻す。
            let app = &mut *app_ptr(parent);
            app.settings.set_hotkey_for(purpose, candidate);
            app.capturing_hotkey = None;
            let summon = app.settings.summon;
            app.hotkey_registered = register_summon(parent, summon);
            save_settings(parent);
            sync_settings_controls(parent);
            flash(
                parent,
                &format!(
                    "{}キーを {} にしました",
                    purpose.label(),
                    candidate.label()
                ),
            );
        }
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
    if !matches!(app.prompt_action, PromptAction::None) {
        hide_prompt(parent);
        flash(parent, "取り消しました");
        return;
    }
    if app.show_editor {
        close_editor(parent, false);
        return;
    }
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

/// FIFO/LIFO開始キー（設定した組み合わせ、修飾完全一致＋VK）。
/// F2編集・Altクイックキー等より先に判定するため、履歴操作キーの冒頭と
/// Alt処理の前（WM_SYSKEYDOWN）の両方から呼ぶ。
/// 設定画面・エディタ・パスフレーズ入力の表示中は発火しない。
/// true を返したら消費済み。
unsafe fn handle_queue_hotkey(parent: HWND, vk: u32) -> bool {
    let app = &*app_ptr(parent);
    if app.show_settings
        || app.show_editor
        || !matches!(app.prompt_action, PromptAction::None)
    {
        return false;
    }
    let mods = current_modifier_mods();
    if mods == app.settings.fifo.mods && vk == app.settings.fifo.vk {
        start_collect_queue(parent, QueueMode::Fifo);
        true
    } else if mods == app.settings.lifo.mods && vk == app.settings.lifo.vk {
        start_collect_queue(parent, QueueMode::Lifo);
        true
    } else {
        false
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
    // FIFO/LIFO開始キーは F2編集などの履歴操作より先に判定する
    if handle_queue_hotkey(parent, vk) {
        return true;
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
            if app.list_mode == ListMode::History {
                if let Some(index) = cursor_index(parent) {
                    if let Some(id) = app.visible.get(index).copied() {
                        open_editor(parent, Some(id));
                    }
                }
            }
            true
        }
        0x4E if ctrl => {
            // Ctrl+N 新規 定型文
            open_editor(parent, None);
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
    let _ = AppendMenuW(menu, MF_STRING, MENU_ROW_EDIT, w!("編集する (F2)"));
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
        MENU_ROW_EDIT => {
            open_editor(parent, Some(id));
            return;
        }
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
    let mut parent = GetParent(hwnd).unwrap_or_default();
    if parent.0.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    // グループ候補コンボの EDIT 子は親がコンボ自身。メインウィンドウまで辿る
    if app_ptr(parent).is_null() {
        parent = GetParent(parent).unwrap_or_default();
        if parent.0.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
    }
    let app = app_ptr(parent);
    if app.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let is_edit = hwnd == (*app).edit;
    let is_list = hwnd == (*app).list;
    let in_editor = (*app).ed_controls.contains(&hwnd) || hwnd == (*app).ed_group_edit;
    let in_prompt = (*app).prompt_controls.contains(&hwnd);
    let is_settings = !is_edit && !is_list && !in_editor && !in_prompt;

    match msg {
        WM_PAINT if is_edit => {
            let r = DefSubclassProc(hwnd, msg, wparam, lparam);
            if get_text(hwnd).is_empty() && !(*app).composing {
                let hdc = GetDC(Some(hwnd));
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                rc.left += scale(10, (*app).dpi);
                let old = SelectObject(hdc, HGDIOBJ((*app).font.0));
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, rgb((*app).palette.muted));
                let mut t = wide_draw("検索…（タイプで絞り込み）");
                DrawTextW(hdc, &mut t, &mut rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(hdc, old);
                let _ = ReleaseDC(Some(hwnd), hdc);
            }
            return r;
        }
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            if is_list {
                let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
                let item_h = SendMessageW(hwnd, LB_GETITEMHEIGHT, Some(WPARAM(0)), None).0.max(1) as i32;
                let top = SendMessageW(hwnd, LB_GETTOPINDEX, None, None).0.max(0) as usize;
                let count = SendMessageW(hwnd, LB_GETCOUNT, None, None).0.max(0) as usize;
                let idx = top + (y.max(0) / item_h) as usize;
                let next = if idx < count { Some(idx) } else { None };
                if (*app).hover_row != next {
                    (*app).hover_row = next;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            } else if (*app).hover_btn != hwnd {
                let old = (*app).hover_btn;
                (*app).hover_btn = hwnd;
                if !old.0.is_null() {
                    let _ = InvalidateRect(Some(old), None, false);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
        WM_MOUSELEAVE => {
            if is_list {
                if (*app).hover_row.is_some() {
                    (*app).hover_row = None;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            } else if (*app).hover_btn == hwnd {
                (*app).hover_btn = HWND::default();
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            let _ = InvalidateRect(Some(parent), None, false);
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
        WM_IME_STARTCOMPOSITION => (*app).composing = true,
        WM_IME_ENDCOMPOSITION => (*app).composing = false,
        WM_KEYDOWN | WM_SYSKEYDOWN if !(*app).composing => {
            let vk = wparam.0 as u32;
            if (*app).capturing_hotkey.is_some() {
                handle_hotkey_capture(parent, vk);
                return LRESULT(0);
            }
            // Alt併用のFIFO/LIFO開始キーは WM_SYSKEYDOWN で来るため、
            // Altクイックキーより先に判定する
            if (is_edit || is_list) && handle_queue_hotkey(parent, vk) {
                return LRESULT(0);
            }
            if msg == WM_SYSKEYDOWN && (is_edit || is_list) && handle_alt_key(parent, vk) {
                return LRESULT(0);
            }
            if in_editor {
                if vk == VK_ESCAPE.0 as u32 {
                    // 候補一覧が開いているときは一覧を閉じるだけ
                    if hwnd == (*app).ed_group_edit
                        && SendMessageW((*app).ed_group, CB_GETDROPPEDSTATE, None, None).0 != 0
                    {
                        return DefSubclassProc(hwnd, msg, wparam, lparam);
                    }
                    close_editor(parent, false);
                    return LRESULT(0);
                }
                if vk == VK_RETURN.0 as u32 && key_down(VK_CONTROL) {
                    save_editor(parent);
                    return LRESULT(0);
                }
                if vk == VK_TAB.0 as u32 {
                    let controls: Vec<HWND> = (*app)
                        .ed_controls
                        .iter()
                        .copied()
                        .filter(|h| IsWindowVisible(*h).as_bool())
                        .collect();
                    // STATIC はフォーカス不可: EDIT/BUTTON だけ巡回
                    let focusable: Vec<HWND> = controls
                        .into_iter()
                        .filter(|h| {
                            *h == (*app).ed_group
                                || *h == (*app).ed_note
                                || *h == (*app).ed_body
                                || GetDlgCtrlID(*h) >= ID_ED_SAVE
                        })
                        .collect();
                    let current = if hwnd == (*app).ed_group_edit {
                        (*app).ed_group
                    } else {
                        hwnd
                    };
                    if let Some(pos) = focusable.iter().position(|h| *h == current) {
                        let dir = if key_down(VK_SHIFT) { -1isize } else { 1 };
                        let next = (pos as isize + dir).rem_euclid(focusable.len() as isize);
                        let _ = SetFocus(Some(focusable[next as usize]));
                    }
                    return LRESULT(0);
                }
            } else if in_prompt {
                if vk == VK_ESCAPE.0 as u32 {
                    hide_prompt(parent);
                    flash(parent, "取り消しました");
                    return LRESULT(0);
                }
                if vk == VK_RETURN.0 as u32 {
                    confirm_prompt(parent);
                    return LRESULT(0);
                }
            } else if is_edit || is_list {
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
                        (&(*app).set_controls)[13],
                        (&(*app).set_controls)[15],
                        (&(*app).set_controls)[16],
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
            // 右端の操作（☆ ✎ ×）: ホバー行にだけ出る帯
            if (*app).list_mode == ListMode::History && !key_down(VK_CONTROL) && !key_down(VK_SHIFT) {
                let mut lrc = RECT::default();
                let _ = GetClientRect(hwnd, &mut lrc);
                let dpi = (*app).dpi;
                let zone_left = lrc.right - scale(10, dpi) - scale(78, dpi);
                if x >= zone_left && x < lrc.right - scale(10, dpi) {
                    if let Some(id) = (&(*app).visible).get(index).copied() {
                        let cell = ((x - zone_left) / scale(26, dpi)).clamp(0, 2);
                        match cell {
                            0 => {
                                (*app).history.toggle_pin(id);
                                mark_history_dirty(parent);
                                refilter(parent);
                            }
                            1 => open_editor(parent, Some(id)),
                            _ => {
                                set_cursor(parent, index);
                                delete_cursor_item(parent);
                            }
                        }
                        return LRESULT(0);
                    }
                }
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
    // プッシュボタンは自前描画（標準ボタンの古い見た目を避ける）。
    // チェックボックスは OS 標準のまま（状態の読み取りやすさ優先）。
    let style = if class == w!("BUTTON") && style & BS_AUTOCHECKBOX as u32 == 0 {
        style | BS_OWNERDRAW as u32
    } else {
        style
    };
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
    all.extend(app.ed_controls.iter().copied());
    all.push(app.ed_group_edit);
    all.extend(app.prompt_controls.iter().copied());
    all.push(app.add_snippet_btn);
    all.push(app.hint_close);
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
    for hwnd in [app.status, app.queue_label, app.paused_label, app.empty_label, app.hint_label] {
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

/// EDIT / LISTBOX の周りに平たい1px枠を描く（WS_BORDER の窪み枠の代替）。
/// フォーカス中の検索欄だけ墨色にして現在地を示す。
unsafe fn paint_control_borders(parent: HWND, hdc: HDC) {
    let app = &*app_ptr(parent);
    let mut targets: Vec<HWND> = vec![app.edit, app.list];
    targets.extend(app.ed_controls.iter().copied());
    targets.extend(app.prompt_controls.iter().copied());
    targets.extend(app.set_controls.iter().copied());
    let focus = GetFocus();
    for ctl in targets {
        if ctl.0.is_null() || !IsWindowVisible(ctl).as_bool() {
            continue;
        }
        // EDIT と LISTBOX だけ（ボタン・ラベルは自前/枠なし）
        let mut class = [0u16; 32];
        let n = GetClassNameW(ctl, &mut class);
        let name = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        if name != "Edit" && name != "ListBox" && name != "ComboBox" {
            continue;
        }
        let mut rc = RECT::default();
        if GetWindowRect(ctl, &mut rc).is_err() {
            continue;
        }
        let mut tl = POINT { x: rc.left, y: rc.top };
        let mut br = POINT { x: rc.right, y: rc.bottom };
        let _ = ScreenToClient(parent, &mut tl);
        let _ = ScreenToClient(parent, &mut br);
        let focused = ctl == focus || ctl == app.ed_group && app.ed_group_edit == focus;
        let border = if focused { app.palette.accent } else { app.palette.border };
        let width = if focused && app.palette.forced_colors { 2 } else { 1 };
        let pen = CreatePen(PS_SOLID, width, rgb(border));
        let old_p = SelectObject(hdc, HGDIOBJ(pen.0));
        let old_b = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let _ = RoundRect(hdc, tl.x - 1, tl.y - 1, br.x + 1, br.y + 1,
            scale(8, app.dpi), scale(8, app.dpi));
        SelectObject(hdc, old_p);
        SelectObject(hdc, old_b);
        let _ = DeleteObject(HGDIOBJ(pen.0));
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
        WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
        ID_EDIT,
    );
    app.list = create_control(
        parent,
        inst,
        w!("LISTBOX"),
        PCWSTR::null(),
        WS_TABSTOP.0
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
    app.add_snippet_btn = create_control(parent, inst, w!("BUTTON"), w!("＋ 定型文"), WS_TABSTOP.0, ID_ADD_SNIPPET);
    app.hint_label = create_control(
        parent,
        inst,
        w!("STATIC"),
        PCWSTR::null(),
        SS_LEFT.0 | SS_CENTERIMAGE.0 | SS_ENDELLIPSIS.0,
        ID_HINT_LABEL,
    );
    app.hint_close = create_control(parent, inst, w!("BUTTON"), w!("×"), WS_TABSTOP.0, ID_HINT_CLOSE);

    // 定型文エディタ（グループ・メモ・本文）。設定画面と同じく全面切替。
    let ed_group_label = create_control(parent, inst, w!("STATIC"), w!("グループ（候補から選ぶか、そのまま入力）"), SS_LEFT.0 | SS_CENTERIMAGE.0 | SS_ENDELLIPSIS.0, ID_ED_GROUP_LABEL);
    // Tauri 版 datalist 相当: 既存グループを候補に出しつつ自由入力もできる
    app.ed_group = create_control(
        parent,
        inst,
        w!("COMBOBOX"),
        PCWSTR::null(),
        WS_TABSTOP.0 | WS_VSCROLL.0 | CBS_DROPDOWN as u32 | CBS_AUTOHSCROLL as u32,
        ID_ED_GROUP,
    );
    {
        let mut info = COMBOBOXINFO {
            cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32,
            ..Default::default()
        };
        if SendMessageW(
            app.ed_group,
            CB_GETCOMBOBOXINFO,
            None,
            Some(LPARAM(&mut info as *mut COMBOBOXINFO as isize)),
        )
        .0 != 0
        {
            app.ed_group_edit = info.hwndItem;
        }
    }
    let ed_note_label = create_control(parent, inst, w!("STATIC"), w!("メモ（検索対象）"), SS_LEFT.0 | SS_CENTERIMAGE.0, ID_ED_NOTE_LABEL);
    app.ed_note = create_control(parent, inst, w!("EDIT"), PCWSTR::null(), WS_TABSTOP.0 | ES_AUTOHSCROLL as u32, ID_ED_NOTE);
    let ed_body_label = create_control(parent, inst, w!("STATIC"), w!("本文（{{date}} {{clipboard}} 等のマクロ可）"), SS_LEFT.0 | SS_CENTERIMAGE.0 | SS_ENDELLIPSIS.0, ID_ED_BODY_LABEL);
    app.ed_body = create_control(
        parent,
        inst,
        w!("EDIT"),
        PCWSTR::null(),
        WS_TABSTOP.0 | WS_VSCROLL.0 | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32,
        ID_ED_BODY,
    );
    let ed_save = create_control(parent, inst, w!("BUTTON"), w!("保存 (Ctrl+Enter)"), WS_TABSTOP.0, ID_ED_SAVE);
    let ed_cancel = create_control(parent, inst, w!("BUTTON"), w!("やめる (Esc)"), WS_TABSTOP.0, ID_ED_CANCEL);
    app.ed_delete = create_control(parent, inst, w!("BUTTON"), w!("削除する"), WS_TABSTOP.0, ID_ED_DELETE);
    app.ed_controls = vec![
        ed_group_label, app.ed_group, ed_note_label, app.ed_note, ed_body_label,
        app.ed_body, ed_save, ed_cancel, app.ed_delete,
    ];

    // パスフレーズ入力（バックアップ用）。空なら平文で書き出す。
    app.prompt_label = create_control(parent, inst, w!("STATIC"), PCWSTR::null(), SS_LEFT.0 | SS_NOPREFIX.0, ID_PROMPT_LABEL);
    app.prompt_edit = create_control(
        parent,
        inst,
        w!("EDIT"),
        PCWSTR::null(),
        WS_TABSTOP.0 | ES_AUTOHSCROLL as u32 | ES_PASSWORD as u32,
        ID_PROMPT_EDIT,
    );
    let prompt_ok = create_control(parent, inst, w!("BUTTON"), w!("決定 (Enter)"), WS_TABSTOP.0, ID_PROMPT_OK);
    let prompt_cancel = create_control(parent, inst, w!("BUTTON"), w!("やめる (Esc)"), WS_TABSTOP.0, ID_PROMPT_CANCEL);
    app.prompt_controls = vec![app.prompt_label, app.prompt_edit, prompt_ok, prompt_cancel];

    // 設定画面（文字のみ）。set_controls の並びは layout_settings と対応させる:
    // [paused, autopaste, autostart, double_ctrl, plain, position, hotkey,
    //  fifo_hotkey, lifo_hotkey, reset, minus, plus, interval_label, note, close,
    //  patterns_label, app_label, patterns, app_rules, backup_export,
    //  backup_import, update_check, csv_import, csv_export, auto_update, theme]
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
    app.set_auto_update = check(parent, w!("自動更新（取得まで自動、適用は確認してから）"), ID_SET_AUTO_UPDATE);
    app.set_position = create_control(parent, inst, w!("BUTTON"), w!("表示位置"), WS_TABSTOP.0, ID_SET_POSITION);
    app.set_theme = create_control(parent, inst, w!("BUTTON"), w!("配色"), WS_TABSTOP.0, ID_SET_THEME);
    app.set_hotkey = create_control(parent, inst, w!("BUTTON"), w!("呼び出しキー"), WS_TABSTOP.0, ID_SET_HOTKEY);
    app.set_fifo_hotkey = create_control(parent, inst, w!("BUTTON"), w!("FIFO開始キー"), WS_TABSTOP.0, ID_SET_FIFO_HOTKEY);
    app.set_lifo_hotkey = create_control(parent, inst, w!("BUTTON"), w!("LIFO開始キー"), WS_TABSTOP.0, ID_SET_LIFO_HOTKEY);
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
        w!("閉じてもトレイに常駐します。"),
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
            | WS_VSCROLL.0
            | ES_MULTILINE as u32
            | ES_AUTOVSCROLL as u32
            | ES_WANTRETURN as u32,
        ID_SET_APP_RULES,
    );
    let set_backup_export = create_control(parent, inst, w!("BUTTON"), w!("書き出す"), WS_TABSTOP.0, ID_SET_BACKUP_EXPORT);
    let set_backup_import = create_control(parent, inst, w!("BUTTON"), w!("読み込む"), WS_TABSTOP.0, ID_SET_BACKUP_IMPORT);
    let set_update_check = create_control(parent, inst, w!("BUTTON"), w!("更新確認"), WS_TABSTOP.0, ID_SET_UPDATE_CHECK);
    app.set_update_check = set_update_check;
    let set_csv_import = create_control(parent, inst, w!("BUTTON"), w!("CSV取り込み"), WS_TABSTOP.0, ID_SET_CSV_IMPORT);
    let set_csv_export = create_control(parent, inst, w!("BUTTON"), w!("CSV書き出し"), WS_TABSTOP.0, ID_SET_CSV_EXPORT);
    app.set_controls = vec![
        app.set_paused,
        app.set_autopaste,
        app.set_autostart,
        app.set_double_ctrl,
        app.set_plain,
        app.set_position,
        app.set_hotkey,
        app.set_fifo_hotkey,
        app.set_lifo_hotkey,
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
        set_backup_export,
        set_backup_import,
        set_update_check,
        set_csv_import,
        set_csv_export,
        app.set_auto_update,
        app.set_theme,
    ];

    if app.edit.0.is_null() || app.list.0.is_null() {
        return false;
    }
    subclass(app.edit);
    subclass(app.list);
    for hwnd in [
        app.clear_search, app.sort_btn, app.settings_btn, app.join_btn,
        app.fifo_btn, app.lifo_btn, app.lines_btn, app.clear_sel_btn,
        app.queue_paste_btn, app.queue_undo_btn, app.queue_join_btn,
        app.queue_toggle_btn, app.queue_stop_btn, app.resume_btn,
        app.add_snippet_btn, app.hint_close,
    ] {
        subclass(hwnd);
    }
    for hwnd in app.set_controls.clone() {
        subclass(hwnd);
    }
    for hwnd in app.ed_controls.clone() {
        subclass(hwnd);
    }
    if !app.ed_group_edit.0.is_null() {
        subclass(app.ed_group_edit);
    }
    for hwnd in app.prompt_controls.clone() {
        subclass(hwnd);
    }
    let dpi = app.dpi;
    SendMessageW(
        app.list,
        LB_SETITEMHEIGHT,
        Some(WPARAM(0)),
        Some(LPARAM(scale(32, dpi) as isize)),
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
        (ID_SET_AUTO_UPDATE, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.settings.auto_update = is_checked(app.set_auto_update);
            save_settings(parent);
            flash(
                parent,
                if app.settings.auto_update {
                    "自動更新をオンにしました"
                } else {
                    "自動更新をオフにしました"
                },
            );
        }
        (ID_SET_THEME, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.settings.theme = app.settings.theme.cycle();
            save_settings(parent);
            refresh_theme(parent);
            sync_settings_controls(parent);
        }
        (ID_SET_POSITION, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            app.settings.display_position = app.settings.display_position.cycle();
            save_settings(parent);
            sync_settings_controls(parent);
        }
        (ID_SET_HOTKEY, BN_CLICKED)
        | (ID_SET_FIFO_HOTKEY, BN_CLICKED)
        | (ID_SET_LIFO_HOTKEY, BN_CLICKED) => {
            let purpose = match id {
                ID_SET_FIFO_HOTKEY => HotkeyPurpose::Fifo,
                ID_SET_LIFO_HOTKEY => HotkeyPurpose::Lifo,
                _ => HotkeyPurpose::Summon,
            };
            if (*app_ptr(parent)).capturing_hotkey == Some(purpose) {
                cancel_hotkey_capture(parent);
            } else {
                start_hotkey_capture(parent, purpose);
            }
        }
        (ID_SET_HOTKEY_RESET, BN_CLICKED) => {
            if (*app_ptr(parent)).capturing_hotkey.is_some() {
                cancel_hotkey_capture(parent);
            }
            // 呼び出し・FIFO開始・LIFO開始・Ctrl2回押しを全部既定へ。
            // 既定の呼び出しキーが競合で登録できない場合は、旧設定を
            // 全部保持してエラーだけ出す（中途半端にリセットしない）。
            let default = SummonHotkey::default();
            unregister_summon(parent);
            if register_summon(parent, default) {
                let app = &mut *app_ptr(parent);
                app.settings.summon = default;
                app.settings.fifo = SummonHotkey::default_for(HotkeyPurpose::Fifo);
                app.settings.lifo = SummonHotkey::default_for(HotkeyPurpose::Lifo);
                app.settings.double_ctrl_enabled = true;
                app.settings.double_ctrl_interval_ms = 400;
                app.hotkey_registered = true;
                hook::set_double_ctrl(true, 400);
                save_settings(parent);
                sync_settings_controls(parent);
                flash(parent, "ホットキーを既定に戻しました");
            } else {
                let previous = (*app_ptr(parent)).settings.summon;
                let registered = register_summon(parent, previous);
                (*app_ptr(parent)).hotkey_registered = registered;
                sync_settings_controls(parent);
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
        (ID_SET_BACKUP_EXPORT, BN_CLICKED) => start_backup_export(parent),
        (ID_SET_BACKUP_IMPORT, BN_CLICKED) => start_backup_import(parent),
        (ID_SET_CSV_IMPORT, BN_CLICKED) => start_csv_import(parent),
        (ID_SET_CSV_EXPORT, BN_CLICKED) => start_csv_export(parent),
        (ID_SET_UPDATE_CHECK, BN_CLICKED) => {
            // 適用待ちがあればこのクリックが適用の確認になる。
            // 検知済みで未取得なら取得してそのまま適用、未検知なら確認から。
            // 取得に失敗した場合は Releases ページへの手動誘導に倒す。
            if (*app_ptr(parent)).pending_update.is_some() {
                apply_pending_update(parent);
            } else if (*app_ptr(parent)).update_downloading {
                flash(parent, "更新を取得しています…");
            } else if let Some(info) = (*app_ptr(parent)).update_info.clone() {
                start_update_stage(parent, info, true);
            } else {
                start_update_check(parent, true);
            }
        }
        (ID_ADD_SNIPPET, BN_CLICKED) => open_editor(parent, None),
        (ID_HINT_CLOSE, BN_CLICKED) => {
            let app = &mut *app_ptr(parent);
            if let Some(ctx) = app.active_hint.take() {
                app.seen_hints.insert(ctx);
                save_settings(parent);
            }
            update_bars(parent);
        }
        (ID_ED_SAVE, BN_CLICKED) => save_editor(parent),
        (ID_ED_CANCEL, BN_CLICKED) => close_editor(parent, false),
        (ID_ED_DELETE, BN_CLICKED) => delete_editor_item(parent),
        (ID_PROMPT_OK, BN_CLICKED) => confirm_prompt(parent),
        (ID_PROMPT_CANCEL, BN_CLICKED) => {
            hide_prompt(parent);
            flash(parent, "取り消しました");
        }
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
            rebuild_brushes(app);
            app.font = make_font(app.dpi, 14);
            app.font_small = make_font(app.dpi, 12);
            app.taskbar_created_msg =
                RegisterWindowMessageW(w!("TaskbarCreated"));
            if !create_controls(hwnd) {
                return LRESULT(-1);
            }
            apply_theme_to_window(hwnd);
            set_acc_names(&*app_ptr(hwnd));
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
            for control in app.ed_controls.clone() {
                show(control, false);
            }
            for control in app.prompt_controls.clone() {
                show(control, false);
            }
            show(app.add_snippet_btn, false);
            show(app.hint_label, false);
            show(app.hint_close, false);
            load_hints(hwnd);
            load_history(hwnd);
            // GUI-CLI同期: 履歴・設定ファイルの変化を1秒ごとに確認
            app.sync_stamp = sync::history_stamp();
            app.settings_stamp = settings_file_stamp();
            let _ = SetTimer(Some(hwnd), TIMER_SYNC, 1000, None);
            // 自動更新の後片付けと適用待ちの復元。新版の初回起動なら
            // 旧 exe を消し、適用待ちが残っていれば設定から適用できるようにする。
            if let Ok(dir) = storage::app_data_dir() {
                if let Ok(exe) = std::env::current_exe() {
                    update::cleanup_after_update(&dir, &exe);
                }
                if let Some(pending) =
                    update::PendingUpdate::load(&update::pending_path(&dir))
                {
                    if update::is_newer_version(update::APP_VERSION, &pending.version) {
                        app.update_info = Some(update::UpdateInfo {
                            version: pending.version.clone(),
                            notes: None,
                            url: pending.url.clone(),
                            assets: Vec::new(),
                        });
                        app.pending_update = Some(pending);
                    }
                }
            }
            // 更新確認は1日1回まで（別スレッド）
            if let Ok(dir) = storage::app_data_dir() {
                let state = update::UpdateState::load(&dir.join("update-state.json"));
                if state.should_check(now_ms() as i64) {
                    start_update_check(hwnd, false);
                }
            }
            refilter(hwnd);
            layout(hwnd);
            // 起動時点で入っている分も1回拾う（コピー元不明として素通し）
            on_clipboard_update(hwnd, true);
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
            // OS のダーク切替・ハイコントラスト切替・アニメーション設定に追随
            refresh_theme(hwnd);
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
                Some(LPARAM(scale(32, dpi) as isize)),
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
            } else if wparam.0 == TIMER_SYNC {
                check_external_history_change(hwnd);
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
        WM_APP_SYNC_STAMP => {
            // LPARAM = Box<Option<MergedSaveOutcome>>（非同期保存の完了通知）
            let outcome = if lparam.0 != 0 {
                *Box::from_raw(lparam.0 as *mut Option<sync::MergedSaveOutcome>)
            } else {
                None
            };
            on_history_saved(hwnd, outcome);
            LRESULT(0)
        }
        WM_APP_UPDATE_RESULT => {
            on_update_result(hwnd, lparam);
            LRESULT(0)
        }
        WM_APP_UPDATE_STAGED => {
            on_update_staged(hwnd, lparam);
            LRESULT(0)
        }
        hook::WM_APP_TRAY => {
            on_tray(hwnd, lparam);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let app = &*app_ptr(hwnd);
            colorize(wparam, app.palette.text, app.palette.surface, app.brush_surface)
        }
        WM_CTLCOLORSTATIC => {
            let app = &*app_ptr(hwnd);
            // 空状態ラベルはリスト地、それ以外はウィンドウ地
            if HWND(lparam.0 as *mut c_void) == app.empty_label {
                colorize(wparam, app.palette.muted, app.palette.surface, app.brush_surface)
            } else {
                colorize(wparam, app.palette.muted, app.palette.bg, app.brush_bg)
            }
        }
        WM_CTLCOLORBTN => {
            let app = &*app_ptr(hwnd);
            colorize(wparam, app.palette.text, app.palette.bg, app.brush_bg)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_control_borders(hwnd, hdc);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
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
            if app.capturing_hotkey.is_some() {
                app.capturing_hotkey = None;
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
                app.brush_accent,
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
    // 自動更新で置き換えた直後の再起動。旧プロセスの終了を待ってから
    // 単一起動ミューテックスを取る (下のリトライ)。画面は出さず常駐する。
    let after_update = args.iter().any(|a| a == "--after-update");
    // 自動起動は既定で有効。インストーラーが無いnative版は初回起動で登録する。
    // 設定でオフにした選択（マーカーあり）は守られる。開発ビルドでは登録しない。
    if !cfg!(debug_assertions) {
        let _ = settings::ensure_autostart_default();
    }
    unsafe {
        // 単一起動: 2回目は既存ウィンドウを表示して終わる。
        // --autostart 付きの2回目は常駐中の画面を勝手に出さない。
        // --after-update は旧プロセスの終了を最大約10秒待つ。
        let mut mutex = CreateMutexW(None, false, w!("Local\\pita-native-win32-single-instance"))?;
        if after_update {
            for _ in 0..50 {
                if GetLastError() != ERROR_ALREADY_EXISTS {
                    break;
                }
                let _ = CloseHandle(mutex);
                std::thread::sleep(std::time::Duration::from_millis(200));
                mutex = CreateMutexW(None, false, w!("Local\\pita-native-win32-single-instance"))?;
            }
        }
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
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS_NAME,
            hIcon: pita_native_win32::icon::shared_icon(
                pita_native_win32::icon::IconSize::Large32,
            ),
            hIconSm: pita_native_win32::icon::shared_icon(
                pita_native_win32::icon::IconSize::Small16,
            ),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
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
        if autostart || after_update {
            // 自動起動・更新直後はウィンドウを出さず常駐だけする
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

use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, LogicalSize, Manager, PhysicalPosition, WindowEvent};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

/// Windows secret形式（ExcludeClipboardContentFromMonitorProcessing等）の判定。
/// 内容を読む前に形式だけで捨てるための土台。
mod clipboard_secret;

/// 表示位置モード（Dittoの3択）。フロントの設定から set_display_position で届く。
/// 0 = カーソル近く（既定）, 1 = 画面中央, 2 = 前回位置
static DISPLAY_MODE: AtomicU8 = AtomicU8::new(0);
static LAST_POSITION: Mutex<Option<(i32, i32)>> = Mutex::new(None);

/// FIFO/LIFOモード中か。モード中だけ低レベルフックが Ctrl+V 等を
/// 横取りする（クリボー式）。モード外では一切干渉しない。
static FIFO_ACTIVE: AtomicBool = AtomicBool::new(false);
/// モード表示（小さく・フォーカスを奪わない・クリック透過）で出ているか。
static FIFO_INDICATOR: AtomicBool = AtomicBool::new(false);

/// Ctrl 2回押しの設定。フロントの設定から set_double_ctrl で届く。
/// フック（double_ctrl）は押下のたびに読むので、再起動なしで効く。
static DOUBLE_CTRL_ENABLED: AtomicBool = AtomicBool::new(true);
static DOUBLE_CTRL_INTERVAL_MS: AtomicU64 = AtomicU64::new(400);
const DOUBLE_CTRL_INTERVAL_MIN_MS: u64 = 150;
const DOUBLE_CTRL_INTERVAL_MAX_MS: u64 = 1000;

/// 呼び出しキー（global-shortcut、既定 Ctrl+Shift+V）の登録状態。
/// - shortcut: 現在の設定（登録できていなくても保持する）
/// - registered: OSに登録済みか（競合で失敗したら false のまま）
/// - suspended: キー入力キャプチャのため一時的に外しているか
struct SummonHotkeyState {
  shortcut: Option<Shortcut>,
  registered: bool,
  suspended: bool,
}

static SUMMON_HOTKEY: Mutex<SummonHotkeyState> = Mutex::new(SummonHotkeyState {
  shortcut: None,
  registered: false,
  suspended: false,
});

/// 監視の一時停止中か。真実の源はフロントの paused 状態
/// （localStorage に保存され、起動時と変更時に set_paused で届く）。
/// ここではトレイのツールチップとメニュー文言の表示にだけ使う。
/// トレイから切り替えたときは "pause-changed" イベントでフロントへ
/// 知らせ、フロントが set_paused で戻すことで両者が一致する
/// （set_paused 自体はイベントを出さないので往復ループにはならない）。
static PAUSED: AtomicBool = AtomicBool::new(false);

/// 自動起動で登録される引数。setup の初期非表示と、単一起動の
/// 2回目起動時の扱い（下記 handle_second_launch）の両方で使う。
const AUTOSTART_ARG: &str = "--autostart";

/// 自動起動の「既定を適用済み」マーカー。
/// インストーラー（NSIS hooks / MSI fragment）と native版も同じ
/// HKCU\Software\ksshmyr\pita の AutostartConfigured を使う。
/// マーカーが無い初回だけ既定で有効化し、設定でオフにした選択
/// （マーカーあり・Runなし）はアップグレードでも守る。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AutostartDefaultAction {
  /// 初回で未登録: 既定として有効化する。
  Enable,
  /// 初回だが既に登録済み（手動登録・他版など）: 上書きせずマーカーだけ書く。
  MarkOnly,
  /// 適用済み: ユーザーの選択をそのまま守る。
  Preserve,
}

fn autostart_default_action(configured: bool, enabled: bool) -> AutostartDefaultAction {
  if configured {
    AutostartDefaultAction::Preserve
  } else if enabled {
    AutostartDefaultAction::MarkOnly
  } else {
    AutostartDefaultAction::Enable
  }
}

#[cfg(target_os = "windows")]
mod autostart_marker {
  use windows::core::{w, PCWSTR};
  use windows::Win32::Foundation::ERROR_SUCCESS;
  use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
    REG_DWORD, REG_OPTION_NON_VOLATILE, RRF_RT_REG_DWORD,
  };

  const MARKER_KEY: PCWSTR = w!("Software\\ksshmyr\\pita");
  const MARKER_VALUE: PCWSTR = w!("AutostartConfigured");

  pub fn is_configured() -> bool {
    let mut value: u32 = 0;
    let mut size = 4u32;
    let err = unsafe {
      RegGetValueW(
        HKEY_CURRENT_USER,
        MARKER_KEY,
        MARKER_VALUE,
        RRF_RT_REG_DWORD,
        None,
        Some(&mut value as *mut u32 as *mut core::ffi::c_void),
        Some(&mut size),
      )
    };
    err == ERROR_SUCCESS && value == 1
  }

  pub fn mark_configured() -> Result<(), String> {
    let mut key = HKEY::default();
    let err = unsafe {
      RegCreateKeyExW(
        HKEY_CURRENT_USER,
        MARKER_KEY,
        None,
        PCWSTR::null(),
        REG_OPTION_NON_VOLATILE,
        KEY_WRITE,
        None,
        &mut key,
        None,
      )
    };
    if err != ERROR_SUCCESS {
      return Err(format!("自動起動の設定を記録できませんでした ({err:?})"));
    }
    let value: u32 = 1;
    let bytes = value.to_le_bytes();
    let err = unsafe { RegSetValueExW(key, MARKER_VALUE, None, REG_DWORD, Some(&bytes)) };
    unsafe {
      let _ = windows::Win32::System::Registry::RegCloseKey(key);
    }
    if err == ERROR_SUCCESS {
      Ok(())
    } else {
      Err(format!("自動起動の設定を記録できませんでした ({err:?})"))
    }
  }
}

#[cfg(not(target_os = "windows"))]
mod autostart_marker {
  pub fn is_configured() -> bool {
    true
  }

  pub fn mark_configured() -> Result<(), String> {
    Ok(())
  }
}

/// 設定画面で自動起動をトグルしたときに呼ぶ。マーカーを書くことで、
/// ポータブル版でオフにした選択も後のインストール／アップグレードで守られる。
#[tauri::command]
fn mark_autostart_configured() -> Result<(), String> {
  autostart_marker::mark_configured()
}

/// 初回起動時に自動起動を既定で有効化する（インストーラーで登録済みの
/// 場合はマーカーがあるため何もしない。ポータブル版と、別ユーザーで
/// インストールされた場合の受け皿）。開発ビルドでは登録しない。
fn ensure_autostart_default(app: &tauri::AppHandle) {
  if cfg!(debug_assertions) {
    return;
  }
  use tauri_plugin_autostart::ManagerExt;
  let manager = app.autolaunch();
  let enabled = manager.is_enabled().unwrap_or(false);
  match autostart_default_action(autostart_marker::is_configured(), enabled) {
    AutostartDefaultAction::Preserve => {}
    AutostartDefaultAction::MarkOnly => {
      let _ = autostart_marker::mark_configured();
    }
    AutostartDefaultAction::Enable => {
      if manager.enable().is_ok() {
        let _ = autostart_marker::mark_configured();
      }
    }
  }
}

const TRAY_ID: &str = "main-tray";
const TRAY_SHOW_ID: &str = "tray-show";
const TRAY_TOGGLE_PAUSE_ID: &str = "tray-toggle-pause";
const TRAY_QUIT_ID: &str = "tray-quit";

/// 一時停止メニュー項目。文言を状態に合わせて書き換えるため保持する。
static PAUSE_MENU_ITEM: OnceLock<MenuItem<tauri::Wry>> = OnceLock::new();

fn tray_tooltip(paused: bool) -> &'static str {
  if paused {
    "pita（一時停止中：コピーは記録されません）"
  } else {
    "pita（監視中）"
  }
}

fn pause_menu_text(paused: bool) -> &'static str {
  if paused {
    "監視を再開する"
  } else {
    "監視を一時停止する"
  }
}

/// PAUSED の現在値をトレイのツールチップとメニュー文言へ反映する。
fn refresh_tray_state(app: &tauri::AppHandle) {
  let paused = PAUSED.load(Ordering::SeqCst);
  if let Some(tray) = app.tray_by_id(TRAY_ID) {
    let _ = tray.set_tooltip(Some(tray_tooltip(paused)));
  }
  if let Some(item) = PAUSE_MENU_ITEM.get() {
    let _ = item.set_text(pause_menu_text(paused));
  }
}

fn remember_position(window: &tauri::WebviewWindow) {
  if let Ok(pos) = window.outer_position() {
    if let Ok(mut last) = LAST_POSITION.lock() {
      *last = Some((pos.x, pos.y));
    }
  }
}

/// 作業領域（タスクバーを除く）からはみ出さないよう寄せる。
/// フロント側 src/lib/position.ts の clampToWorkArea と同じ計算。
fn clamp_to_work_area(
  pos: (i32, i32),
  size: (u32, u32),
  area_pos: (i32, i32),
  area_size: (u32, u32),
) -> (i32, i32) {
  let max_x = area_pos.0 + (area_size.0.saturating_sub(size.0)) as i32;
  let max_y = area_pos.1 + (area_size.1.saturating_sub(size.1)) as i32;
  (
    pos.0.clamp(area_pos.0, max_x.max(area_pos.0)),
    pos.1.clamp(area_pos.1, max_y.max(area_pos.1)),
  )
}

fn position_for_show(window: &tauri::WebviewWindow) {
  match DISPLAY_MODE.load(Ordering::SeqCst) {
    // 画面中央
    1 => {
      let _ = window.center();
    }
    // 前回位置（なければ中央）
    2 => {
      let last = LAST_POSITION.lock().ok().and_then(|guard| *guard);
      match last {
        Some((x, y)) => {
          let _ = window.set_position(PhysicalPosition::new(x, y));
        }
        None => {
          let _ = window.center();
        }
      }
    }
    // カーソル近く（既定）。キャレット位置の取得は未検証のためカーソルで代替。
    _ => {
      if let Ok(cursor) = window.cursor_position() {
        let monitor = window
          .monitor_from_point(cursor.x, cursor.y)
          .ok()
          .flatten()
          .or_else(|| window.primary_monitor().ok().flatten());
        if let (Some(monitor), Ok(size)) = (monitor, window.outer_size()) {
          let area = monitor.work_area();
          let (x, y) = clamp_to_work_area(
            (cursor.x as i32 + 12, cursor.y as i32 + 12),
            (size.width, size.height),
            (area.position.x, area.position.y),
            (area.size.width, area.size.height),
          );
          let _ = window.set_position(PhysicalPosition::new(x, y));
        }
      }
    }
  }
}

fn toggle_main_window(app: &tauri::AppHandle) {
  if let Some(window) = app.get_webview_window("main") {
    if FIFO_ACTIVE.load(Ordering::SeqCst) && FIFO_INDICATOR.load(Ordering::SeqCst) {
      // モード表示中にもう一度呼ばれたら、キュー編集用の通常表示へ
      show_full_window(&window);
    } else if window.is_visible().unwrap_or(false) {
      if FIFO_ACTIVE.load(Ordering::SeqCst) {
        // モード中の「閉じる」はモード表示へ戻るだけ（貼り付けは続けられる）
        show_fifo_indicator(&window);
      } else {
        remember_position(&window);
        let _ = window.hide();
      }
    } else {
      show_full_window(&window);
    }
  }
}

fn show_full_window(window: &tauri::WebviewWindow) {
  FIFO_INDICATOR.store(false, Ordering::SeqCst);
  let _ = window.set_ignore_cursor_events(false);
  let _ = window.set_focusable(true);
  let _ = window.set_size(LogicalSize::new(420.0, 560.0));
  position_for_show(window);
  let _ = window.show();
  let _ = window.set_focus();
}

/// 2回目の起動で既存ウィンドウを表示すべきか。
/// 手動起動（ショートカット等のダブルクリック）は「開きたい」意思表示
/// なので表示する。--autostart 付きの2回目は、自動起動が重なった
/// だけなので、常駐中の画面を勝手に出さない。
fn second_launch_should_show(args: &[String]) -> bool {
  !args.iter().any(|arg| arg == AUTOSTART_ARG)
}

/// 単一起動プラグインのコールバック本体。2回目のプロセスはプラグインが
/// 終了させ、引数だけが既存プロセスのここへ届く。
/// FIFO/LIFOモード表示中なら、トレイの「表示する」と同じく通常表示へ
/// 戻す（キュー編集ができる状態になる。モード自体は続く）。
fn handle_second_launch(app: &tauri::AppHandle, args: Vec<String>) {
  if !second_launch_should_show(&args) {
    return;
  }
  if let Some(window) = app.get_webview_window("main") {
    // 最小化されていたら戻してから表示する（show だけでは戻らない）
    let _ = window.unminimize();
    show_full_window(&window);
  }
}

/// FIFO/LIFOモード表示: 作業領域の右下に小さく出し、フォーカスも
/// クリックも奪わない。モード中であることと残り件数が常時見える。
fn show_fifo_indicator(window: &tauri::WebviewWindow) {
  FIFO_INDICATOR.store(true, Ordering::SeqCst);
  remember_position(window);
  let _ = window.set_size(LogicalSize::new(420.0, 190.0));
  if let Ok(Some(monitor)) = window.current_monitor() {
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let width = (420.0 * scale) as i32;
    let height = (190.0 * scale) as i32;
    let x = area.position.x + area.size.width as i32 - width - 12;
    let y = area.position.y + area.size.height as i32 - height - 12;
    let _ = window.set_position(PhysicalPosition::new(x.max(area.position.x), y.max(area.position.y)));
  }
  let _ = window.set_focusable(false);
  let _ = window.set_ignore_cursor_events(true);
  let _ = window.show();
}

/// モード終了時に通常の大きさへ戻して隠す（次回呼び出しに備える）。
fn restore_after_fifo(window: &tauri::WebviewWindow) {
  FIFO_INDICATOR.store(false, Ordering::SeqCst);
  let _ = window.set_ignore_cursor_events(false);
  let _ = window.set_focusable(true);
  let _ = window.set_size(LogicalSize::new(420.0, 560.0));
  let _ = window.hide();
}

#[tauri::command]
fn set_display_position(mode: String) {
  let value = match mode.as_str() {
    "center" => 1,
    "previous" => 2,
    _ => 0,
  };
  DISPLAY_MODE.store(value, Ordering::SeqCst);
}

/// Ctrl 2回押しの有効/無効と間隔。間隔は150〜1000msに丸める
/// （フロント側 src/lib/hotkey.ts と同じ範囲）。
#[tauri::command]
fn set_double_ctrl(enabled: bool, interval_ms: u64) {
  DOUBLE_CTRL_ENABLED.store(enabled, Ordering::SeqCst);
  DOUBLE_CTRL_INTERVAL_MS.store(
    interval_ms.clamp(DOUBLE_CTRL_INTERVAL_MIN_MS, DOUBLE_CTRL_INTERVAL_MAX_MS),
    Ordering::SeqCst,
  );
}

/// 呼び出しキーの検証。フロント側 src/lib/hotkey.ts の normalizeHotkey と
/// 同じ規則（保存値が壊れていても内部キーを奪わないための二重チェック）。
/// FIFO/LIFO開始キーは設定変更可能なので固定では弾かず、フロントから
/// 受け取った現在の組み合わせと重なる場合だけ弾く。
/// 規則を変えるときは両方を揃えること。
fn parse_summon_hotkey(
  accelerator: &str,
  fifo: &str,
  lifo: &str,
) -> Result<Shortcut, String> {
  let shortcut =
    Shortcut::from_str(accelerator).map_err(|e| format!("キーを読めません: {e}"))?;
  let key_allowed = matches!(
    shortcut.key,
    Code::KeyA
      | Code::KeyB
      | Code::KeyC
      | Code::KeyD
      | Code::KeyE
      | Code::KeyF
      | Code::KeyG
      | Code::KeyH
      | Code::KeyI
      | Code::KeyJ
      | Code::KeyK
      | Code::KeyL
      | Code::KeyM
      | Code::KeyN
      | Code::KeyO
      | Code::KeyP
      | Code::KeyQ
      | Code::KeyR
      | Code::KeyS
      | Code::KeyT
      | Code::KeyU
      | Code::KeyV
      | Code::KeyW
      | Code::KeyX
      | Code::KeyY
      | Code::KeyZ
      | Code::Digit0
      | Code::Digit1
      | Code::Digit2
      | Code::Digit3
      | Code::Digit4
      | Code::Digit5
      | Code::Digit6
      | Code::Digit7
      | Code::Digit8
      | Code::Digit9
      | Code::F1
      | Code::F2
      | Code::F3
      | Code::F4
      | Code::F5
      | Code::F6
      | Code::F7
      | Code::F8
      | Code::F9
      | Code::F10
      | Code::F11
      | Code::F12
      | Code::Space
      | Code::Comma
      | Code::Period
      | Code::Slash
      | Code::Semicolon
      | Code::Quote
      | Code::BracketLeft
      | Code::BracketRight
      | Code::Minus
      | Code::Equal
      | Code::Backslash
      | Code::Backquote
      | Code::ArrowUp
      | Code::ArrowDown
      | Code::ArrowLeft
      | Code::ArrowRight
      | Code::Home
      | Code::End
      | Code::PageUp
      | Code::PageDown
      | Code::Insert
      | Code::Delete
  );
  if !key_allowed {
    return Err("このキーは呼び出しキーに使えません".to_string());
  }
  // pita内部で使う組み合わせ（INTERNAL_RESERVED_HOTKEYS と同じ）。
  // FIFO/LIFO開始（既定 Ctrl+Shift+F / L）は設定変更可能なのでここでは
  // 弾かず、下で現在の設定値との重複だけを見る。
  let ctrl_shift = Modifiers::CONTROL | Modifiers::SHIFT;
  let reserved = (shortcut.mods == ctrl_shift
    && matches!(shortcut.key, Code::KeyX | Code::KeyZ))
    || (shortcut.mods == Modifiers::CONTROL
      && matches!(
        shortcut.key,
        Code::KeyV | Code::Comma | Code::KeyP | Code::Space | Code::KeyZ
      ));
  if reserved {
    return Err("pita内部で使っているキーのため、呼び出しキーにできません".to_string());
  }
  // 現在のFIFO/LIFO開始キーと重なる場合は弾く。
  // 読めない値を渡されたら、重複を見逃さないよう失敗にする
  // （フロントは正規化済みの値だけを送る）。
  for (usage, value) in [("FIFO開始", fifo), ("LIFO開始", lifo)] {
    let other = Shortcut::from_str(value)
      .map_err(|e| format!("{usage}キーを読めません: {e}"))?;
    if shortcut == other {
      return Err(format!(
        "{usage}で使っているキーのため、呼び出しキーにできません"
      ));
    }
  }
  let modifier_count = [
    Modifiers::CONTROL,
    Modifiers::ALT,
    Modifiers::SHIFT,
    Modifiers::SUPER,
  ]
  .iter()
  .filter(|m| shortcut.mods.contains(**m))
  .count();
  let is_function_key = matches!(
    shortcut.key,
    Code::F1
      | Code::F2
      | Code::F3
      | Code::F4
      | Code::F5
      | Code::F6
      | Code::F7
      | Code::F8
      | Code::F9
      | Code::F10
      | Code::F11
      | Code::F12
  );
  let single_non_shift =
    modifier_count == 1 && !shortcut.mods.contains(Modifiers::SHIFT);
  if modifier_count < 2 && !(single_non_shift && is_function_key) {
    return Err(
      "修飾キーを2つ以上組み合わせてください（F1〜F12 のときだけ1つでも可）"
        .to_string(),
    );
  }
  Ok(shortcut)
}

fn register_summon(app: &tauri::AppHandle, shortcut: Shortcut) -> Result<(), String> {
  let handle = app.clone();
  app
    .global_shortcut()
    .on_shortcut(shortcut, move |_app, _shortcut, event| {
      if event.state() == ShortcutState::Pressed {
        toggle_main_window(&handle);
      }
    })
    .map_err(|e| e.to_string())
}

fn unregister_summon(app: &tauri::AppHandle, shortcut: Shortcut) -> Result<(), String> {
  app
    .global_shortcut()
    .unregister(shortcut)
    .map_err(|e| e.to_string())
}

/// 呼び出しキーを変更する。登録に失敗したら旧キーを残したままエラーを返す
/// （フロントは旧設定のままエラー表示する）。
/// global-shortcut の登録はメインスレッドへ dispatch して待つため、
/// コマンドは async にしてメインスレッドを塞がない。
#[tauri::command]
async fn set_summon_hotkey(
  app: tauri::AppHandle,
  accelerator: String,
  fifo: String,
  lifo: String,
) -> Result<(), String> {
  let next = parse_summon_hotkey(&accelerator, &fifo, &lifo)?;
  let mut state = SUMMON_HOTKEY
    .lock()
    .map_err(|_| "呼び出しキーの状態を読めません".to_string())?;
  if state.shortcut == Some(next) && state.registered && !state.suspended {
    return Ok(());
  }
  if state.suspended {
    // キャプチャ中: 旧キーは外れている。先に新キーを試し、
    // 失敗したら旧キーを登録し直して元に戻す。
    match register_summon(&app, next) {
      Ok(()) => {
        state.shortcut = Some(next);
        state.registered = true;
        state.suspended = false;
        Ok(())
      }
      Err(error) => {
        let mut restored = false;
        if let Some(previous) = state.shortcut {
          restored = register_summon(&app, previous).is_ok();
        }
        state.registered = restored;
        state.suspended = false;
        if restored {
          Err(error)
        } else {
          Err(format!(
            "{error}（元のキーも登録し直せませんでした。Ctrl 2回押しで呼び出せます）"
          ))
        }
      }
    }
  } else {
    // 通常時: 新キーを先に登録し、成功してから旧キーを外す。
    // 競合で失敗しても旧キーはそのまま使える。
    register_summon(&app, next)?;
    if state.registered {
      if let Some(previous) = state.shortcut {
        if previous != next {
          if let Err(error) = unregister_summon(&app, previous) {
            // 両方効いてしまう状態を避けるため、新キーを外して失敗にする
            let _ = unregister_summon(&app, next);
            return Err(format!("元のキーを外せませんでした: {error}"));
          }
        }
      }
    }
    state.shortcut = Some(next);
    state.registered = true;
    Ok(())
  }
}

/// キー入力キャプチャの開始/終了。開始で現在の呼び出しキーを一時的に外し
/// （押した瞬間にウィンドウが閉じるのを防ぐ）、終了（取消）で登録し直す。
/// 新キーの確定は set_summon_hotkey が一時停止状態を引き継ぐ。
#[tauri::command]
async fn set_summon_hotkey_capture(
  app: tauri::AppHandle,
  capturing: bool,
) -> Result<(), String> {
  let mut state = SUMMON_HOTKEY
    .lock()
    .map_err(|_| "呼び出しキーの状態を読めません".to_string())?;
  if capturing {
    if state.suspended {
      return Ok(());
    }
    if state.registered {
      if let Some(current) = state.shortcut {
        unregister_summon(&app, current)?;
      }
      state.registered = false;
    }
    state.suspended = true;
    Ok(())
  } else {
    if !state.suspended {
      return Ok(());
    }
    state.suspended = false;
    if !state.registered {
      if let Some(current) = state.shortcut {
        register_summon(&app, current)?;
        state.registered = true;
      }
    }
    Ok(())
  }
}

/// 前回位置を記録してから隠す。FIFO/LIFOモード中は隠さず
/// モード表示へ戻る。フロントの hideWindow と、ウィンドウの
/// ×ボタン（CloseRequested）の両方から使う。常駐アプリなので
/// ×では終了せず、終了はトレイメニューの「終了」からのみ。
fn hide_main_window(window: &tauri::WebviewWindow) {
  if FIFO_ACTIVE.load(Ordering::SeqCst) {
    show_fifo_indicator(window);
  } else {
    remember_position(window);
    let _ = window.hide();
  }
}

#[tauri::command]
fn hide_window(window: tauri::WebviewWindow) {
  hide_main_window(&window);
}

/// フロントの paused 状態をトレイ表示へ同期する（起動時＋変更時）。
/// ここではイベントを返さない（トレイ発の変更は pause-changed で
/// フロントへ行き、フロントがこのコマンドで戻す）。
#[tauri::command]
fn set_paused(app: tauri::AppHandle, paused: bool) {
  PAUSED.store(paused, Ordering::SeqCst);
  refresh_tray_state(&app);
}

/// FIFO/LIFOモードの開始・終了。開始でモード表示になり、
/// 終了で通常表示に戻って隠れる。横取りはフック側がこのフラグを見る。
#[tauri::command]
fn set_fifo_mode(window: tauri::WebviewWindow, active: bool) {
  FIFO_ACTIVE.store(active, Ordering::SeqCst);
  if active {
    show_fifo_indicator(&window);
  } else {
    restore_after_fifo(&window);
  }
}

/// 次の1件をクリップボードへ入れた後、貼り付け先へ Ctrl+V を送る。
/// 横取りした元の Ctrl+V の代わり。合成入力はフックが素通しする。
#[tauri::command]
fn fifo_paste_now() {
  #[cfg(target_os = "windows")]
  windows_input::send_ctrl_v();
}

/// 履歴の保存時暗号化（Windows DPAPI、現在のユーザーに紐づく）。
/// パスワード入力は不要で、持ち出しても他ユーザー・他PCでは読めない。
#[cfg(target_os = "windows")]
mod dpapi {
  use windows::core::PCWSTR;
  use windows::Win32::Foundation::{LocalFree, HLOCAL};
  use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
  };

  /// この用途に紐づける追加エントロピー（秘密ではない）
  const ENTROPY: &[u8] = b"pita-history-v1";

  fn blob_of(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
      cbData: bytes.len() as u32,
      pbData: bytes.as_ptr() as *mut u8,
    }
  }

  fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let bytes = unsafe {
      std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec()
    };
    unsafe {
      // windows 0.62（Tauri側と同系統）では Option<T> を受ける
      let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
    }
    bytes
  }

  pub fn protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let input = blob_of(plaintext);
    let entropy = blob_of(ENTROPY);
    let mut out = CRYPT_INTEGER_BLOB {
      cbData: 0,
      pbData: std::ptr::null_mut(),
    };
    unsafe {
      CryptProtectData(
        &input,
        PCWSTR::null(),
        Some(&entropy),
        None,
        None,
        CRYPTPROTECT_UI_FORBIDDEN,
        &mut out,
      )
      .map_err(|e| e.to_string())?;
    }
    Ok(take(out))
  }

  pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    let input = blob_of(data);
    let entropy = blob_of(ENTROPY);
    let mut out = CRYPT_INTEGER_BLOB {
      cbData: 0,
      pbData: std::ptr::null_mut(),
    };
    unsafe {
      CryptUnprotectData(
        &input,
        None,
        Some(&entropy),
        None,
        None,
        CRYPTPROTECT_UI_FORBIDDEN,
        &mut out,
      )
      .map_err(|e| e.to_string())?;
    }
    Ok(take(out))
  }
}

/// 現在のクリップボードが secret 形式か（内容は読まない）。
/// リスナーがイベント自体を止めるのが主だが、起動直後の1回や
/// ポーリングフォールバックでも、フロントが内容を読む前に判定できるよう
/// コマンドでも公開する。Windows以外は形式が無いので常に false。
#[tauri::command]
fn clipboard_is_secret() -> bool {
  clipboard_secret::current_clipboard_is_secret()
}

#[tauri::command]
fn encrypt_history(plaintext: String) -> Result<Vec<u8>, String> {
  #[cfg(target_os = "windows")]
  {
    dpapi::protect(plaintext.as_bytes())
  }
  #[cfg(not(target_os = "windows"))]
  {
    let _ = plaintext;
    Err("DPAPI is only available on Windows".to_string())
  }
}

#[tauri::command]
fn decrypt_history(data: Vec<u8>) -> Result<String, String> {
  #[cfg(target_os = "windows")]
  {
    let bytes = dpapi::unprotect(&data)?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
  }
  #[cfg(not(target_os = "windows"))]
  {
    let _ = data;
    Err("DPAPI is only available on Windows".to_string())
  }
}

/// 履歴ファイル（保存先移行の第1段階: DPAPI暗号文のバイナリファイル）。
/// localStorage の5MiB上限では仕様（10,000件＋画像20件）に収まらない
/// （docs/storage-measurement.md）ため、現行と同一の平文JSONを
/// 現行と同一のDPAPIで暗号化したバイナリを app_data_dir 配下へ置く。
/// Windowsでは %APPDATA%\com.ksshmyr.pita\history.dpapi。
/// 旧経路（encrypt_history / decrypt_history ＋ localStorage）は
/// 移行とフォールバックのため残す。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const HISTORY_FILE_NAME: &str = "history.dpapi";

/// 履歴ファイルの読み書きを直列化する。単一起動でも、フロントの保存が
/// 重なったときに一時ファイルを取り合ったり、書きかけを読んだりしない。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
static HISTORY_FILE_LOCK: Mutex<()> = Mutex::new(());

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn history_file_path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
  let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
  Ok(dir.join(HISTORY_FILE_NAME))
}

/// 一時ファイルへ書いて rename で原子的に置換する。書き込み途中で
/// 落ちても、旧ファイルが壊れた中身に置き換わることはない。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
  use std::io::Write;
  if let Some(parent) = path.parent() {
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
  }
  // history.dpapi -> history.dpapi.tmp（同じフォルダ内なので rename が原子的に効く）
  let tmp = path.with_extension("dpapi.tmp");
  let write_tmp = || -> Result<(), String> {
    let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    // rename の前にディスクへ寄せる（電源断で空ファイルにならないため）
    file.sync_all().map_err(|e| e.to_string())?;
    Ok(())
  };
  if let Err(error) = write_tmp() {
    let _ = std::fs::remove_file(&tmp);
    return Err(error);
  }
  std::fs::rename(&tmp, path).map_err(|error| {
    let _ = std::fs::remove_file(&tmp);
    error.to_string()
  })
}

/// ファイルが無い場合だけ None。それ以外の失敗（権限・破損等）は
/// Err にして、フロントが「未保存」と誤認して上書きしないようにする。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn read_file_if_exists(path: &std::path::Path) -> Result<Option<Vec<u8>>, String> {
  match std::fs::read(path) {
    Ok(bytes) => Ok(Some(bytes)),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
    Err(error) => Err(error.to_string()),
  }
}

/// 履歴をDPAPI暗号化して history.dpapi へ保存する（主経路）。
/// 数十MB級になり得るため、暗号化と書き込みはブロッキングスレッドで行う。
#[tauri::command]
async fn save_history(app: tauri::AppHandle, plaintext: String) -> Result<(), String> {
  #[cfg(target_os = "windows")]
  {
    let path = history_file_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
      let _guard = HISTORY_FILE_LOCK
        .lock()
        .map_err(|_| "履歴ファイルの状態を読めません".to_string())?;
      let encrypted = dpapi::protect(plaintext.as_bytes())?;
      atomic_write(&path, &encrypted)
    })
    .await
    .map_err(|e| e.to_string())?
  }
  #[cfg(not(target_os = "windows"))]
  {
    let _ = (app, plaintext);
    Err("DPAPI is only available on Windows".to_string())
  }
}

/// history.dpapi を読んで復号する。ファイルが無ければ None
/// （フロントが旧localStorageからの移行を試みる）。
/// 復号失敗は Err（フロントが旧経路へフォールバックする）。
#[tauri::command]
async fn load_history(app: tauri::AppHandle) -> Result<Option<String>, String> {
  #[cfg(target_os = "windows")]
  {
    let path = history_file_path(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
      let _guard = HISTORY_FILE_LOCK
        .lock()
        .map_err(|_| "履歴ファイルの状態を読めません".to_string())?;
      match read_file_if_exists(&path)? {
        None => Ok(None),
        Some(encrypted) => {
          let bytes = dpapi::unprotect(&encrypted)?;
          String::from_utf8(bytes).map(Some).map_err(|e| e.to_string())
        }
      }
    })
    .await
    .map_err(|e| e.to_string())?
  }
  #[cfg(not(target_os = "windows"))]
  {
    let _ = app;
    Err("DPAPI is only available on Windows".to_string())
  }
}

/// ウィンドウを隠して、貼り付け先へ Ctrl+V を送る（自動貼り付け、既定ON）。
/// フロント側がコピーを終えてから呼ぶ。Alt併用の選択では呼ばれない。
#[tauri::command]
fn hide_and_paste(window: tauri::WebviewWindow) {
  remember_position(&window);
  let _ = window.hide();
  #[cfg(target_os = "windows")]
  std::thread::spawn(|| {
    // フォーカスが貼り付け先へ戻るのを待ってから送る
    std::thread::sleep(std::time::Duration::from_millis(90));
    windows_input::send_ctrl_v();
  });
}

#[cfg(target_os = "windows")]
mod windows_input {
  use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
    VK_CONTROL, VK_V,
  };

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

  pub fn send_ctrl_v() {
    let inputs = [
      key_input(VK_CONTROL, false),
      key_input(VK_V, false),
      key_input(VK_V, true),
      key_input(VK_CONTROL, true),
    ];
    unsafe {
      SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
  }
}

/// Ctrl 2回押し（クリボー式）の検出と、FIFO/LIFOモード中の
/// Ctrl+V 横取り。Windows専用の低レベルキーボードフック。
/// 他のキーが間に押されたら2回押し判定をリセットし、誤爆を防ぐ。
/// 代替の呼び出しキー（既定 Ctrl+Shift+V、設定で変更可）も残す。
/// 横取りはモード中だけ。pita自身がフォーカス中（キュー編集中）は
/// 素通しし、合成入力（自分が送ったCtrl+V）も素通しする。
#[cfg(target_os = "windows")]
mod double_ctrl {
  use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
  use std::sync::OnceLock;
  use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
  use windows::Win32::System::LibraryLoader::GetModuleHandleW;
  use windows::Win32::System::SystemInformation::GetTickCount64;
  use tauri::{Emitter, Manager};
  use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LSHIFT, VK_RCONTROL, VK_RSHIFT, VK_SHIFT,
  };
  use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
  };

  const VK_V: u32 = 0x56;
  const VK_Z: u32 = 0x5A;

  // 2回押しの有効/無効と間隔は設定（set_double_ctrl）で変わる。
  // super::DOUBLE_CTRL_ENABLED / DOUBLE_CTRL_INTERVAL_MS を押下ごとに読む。

  static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
  static CTRL_DOWN: AtomicBool = AtomicBool::new(false);
  static SHIFT_DOWN: AtomicBool = AtomicBool::new(false);
  static V_DOWN: AtomicBool = AtomicBool::new(false);
  static Z_DOWN: AtomicBool = AtomicBool::new(false);
  static ESC_DOWN: AtomicBool = AtomicBool::new(false);
  static LAST_CTRL_PRESS: AtomicU64 = AtomicU64::new(0);
  static PENDING: AtomicBool = AtomicBool::new(false);

  fn pita_focused() -> bool {
    APP
      .get()
      .and_then(|app| app.get_webview_window("main"))
      .map(|window| window.is_focused().unwrap_or(false))
      .unwrap_or(false)
  }

  fn emit(event: &str) {
    if let Some(app) = APP.get() {
      let _ = app.emit(event, ());
    }
  }

  unsafe extern "system" fn hook_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
  ) -> LRESULT {
    if n_code >= 0 {
      let info = unsafe { &*(l_param.0 as *const KBDLLHOOKSTRUCT) };
      let vk = info.vkCode;
      let is_ctrl = vk == VK_CONTROL.0 as u32
        || vk == VK_LCONTROL.0 as u32
        || vk == VK_RCONTROL.0 as u32;
      let msg = w_param.0 as u32;
      let is_shift = vk == VK_SHIFT.0 as u32
        || vk == VK_LSHIFT.0 as u32
        || vk == VK_RSHIFT.0 as u32;
      if is_shift {
        SHIFT_DOWN.store(
          msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN,
          Ordering::SeqCst,
        );
      }
      if msg == WM_KEYUP || msg == WM_SYSKEYUP {
        if vk == VK_V {
          V_DOWN.store(false, Ordering::SeqCst);
        } else if vk == VK_Z {
          Z_DOWN.store(false, Ordering::SeqCst);
        } else if vk == VK_ESCAPE.0 as u32 {
          ESC_DOWN.store(false, Ordering::SeqCst);
        }
      }
      // FIFO/LIFOモード中の横取り（クリボー式）。
      // 合成入力（fifo_paste_now が送るCtrl+V）と、pita編集中の入力は素通し。
      let injected = info.flags.0 & LLKHF_INJECTED.0 != 0;
      if super::FIFO_ACTIVE.load(Ordering::SeqCst)
        && !injected
        && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN)
        && !pita_focused()
      {
        let ctrl = CTRL_DOWN.load(Ordering::SeqCst);
        let shift = SHIFT_DOWN.load(Ordering::SeqCst);
        if ctrl && !shift && vk == VK_V {
          // 押しっぱなしのリピートでは進めない（1回の押下で1件）
          if !V_DOWN.swap(true, Ordering::SeqCst) {
            PENDING.store(false, Ordering::SeqCst);
            emit("fifo-paste-request");
          }
          return LRESULT(1);
        }
        if ctrl && shift && vk == VK_Z {
          if !Z_DOWN.swap(true, Ordering::SeqCst) {
            emit("fifo-undo-request");
          }
          return LRESULT(1);
        }
        if !ctrl && vk == VK_ESCAPE.0 as u32 {
          if !ESC_DOWN.swap(true, Ordering::SeqCst) {
            emit("fifo-stop-request");
          }
          return LRESULT(1);
        }
      }
      if is_ctrl && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) {
        // キーリピート（押しっぱなし）は無視する
        if !CTRL_DOWN.swap(true, Ordering::SeqCst) {
          if !super::DOUBLE_CTRL_ENABLED.load(Ordering::SeqCst) {
            // 無効化中は判定しない（FIFO横取りはこのフックで続ける）
            PENDING.store(false, Ordering::SeqCst);
          } else {
          let now = unsafe { GetTickCount64() };
          let last = LAST_CTRL_PRESS.load(Ordering::SeqCst);
          let interval_ms = super::DOUBLE_CTRL_INTERVAL_MS.load(Ordering::SeqCst);
          if PENDING.load(Ordering::SeqCst) && now.saturating_sub(last) <= interval_ms {
            PENDING.store(false, Ordering::SeqCst);
            LAST_CTRL_PRESS.store(0, Ordering::SeqCst);
            if let Some(app) = APP.get() {
              super::toggle_main_window(app);
            }
          } else {
            PENDING.store(true, Ordering::SeqCst);
            LAST_CTRL_PRESS.store(now, Ordering::SeqCst);
          }
          }
        }
      } else if is_ctrl && (msg == WM_KEYUP || msg == WM_SYSKEYUP) {
        CTRL_DOWN.store(false, Ordering::SeqCst);
      } else if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
        // Ctrlの間に他のキーが押されたら2回押しではない
        PENDING.store(false, Ordering::SeqCst);
      }
    }
    unsafe { CallNextHookEx(None, n_code, w_param, l_param) }
  }

  pub fn start(app: tauri::AppHandle) {
    let _ = APP.set(app);
    std::thread::spawn(|| unsafe {
      let module = match GetModuleHandleW(None) {
        Ok(handle) => HINSTANCE(handle.0),
        Err(_) => return,
      };
      // windows 0.62（Tauri側と同系統）では Option<T> を受ける
      if SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Some(module), 0).is_err() {
        return;
      }
      // 低レベルフックは設置スレッドのメッセージループで呼ばれる
      let mut msg = MSG::default();
      while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
      }
    });
  }
}

/// クリップボード変化のイベント通知（WM_CLIPBOARDUPDATE）。
/// メッセージ専用ウィンドウを AddClipboardFormatListener に登録し、
/// 変化した瞬間だけフロントへ "clipboard-changed" を送る。
/// payload にはコピー元（実行ファイル名・ウィンドウタイトル）を付け、
/// アプリ / ウィンドウ単位の除外判定はフロント側が行う。
/// 旧来の500msポーリングと違い、変化がない間は何もしない。
/// secret形式（clipboard_secret）のときはイベント自体を送らず、
/// フロントに内容を読ませない。それ以外の読み取り・除外ルール・
/// 反響除外はフロント側の既存処理が担当する。
#[cfg(target_os = "windows")]
mod clipboard_listener {
  use std::sync::OnceLock;
  use tauri::Emitter;
  use windows::core::{w, PWSTR};
  use windows::Win32::Foundation::{CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
  use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, GetClipboardOwner, RemoveClipboardFormatListener,
  };
  use windows::Win32::System::LibraryLoader::GetModuleHandleW;
  use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
  };
  use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetMessageW, GetWindowTextW, GetWindowThreadProcessId, PostQuitMessage, RegisterClassExW,
    TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLIPBOARDUPDATE,
    WM_DESTROY, WNDCLASSEXW,
  };

  static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

  /// "clipboard-changed" の payload。フロントの ClipboardSource と対応する。
  /// 取得できない項目は null（フロント側で source 不明として素通しする）。
  #[derive(Clone, serde::Serialize)]
  struct ClipboardSource {
    #[serde(rename = "processName")]
    process_name: Option<String>,
    #[serde(rename = "windowTitle")]
    window_title: Option<String>,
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

  /// ウィンドウの所有プロセスの実行ファイル名（パスは除く）。
  /// 権限不足（管理者権限のアプリ等）では None になり、その項目だけ素通しする。
  fn process_name(hwnd: HWND) -> Option<String> {
    let pid = process_id(hwnd);
    if pid == 0 {
      return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = vec![0u16; 1024];
    let mut size = buf.len() as u32;
    let result = unsafe {
      QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut size,
      )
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

  /// コピー元の取得。実際にクリップボードへ書いたウィンドウ
  /// （GetClipboardOwner）を第一候補とし、所有者がいない場合
  /// （遅延レンダリング・所有者終了後等）はフォアグラウンドで代替する。
  /// 所有者ウィンドウは非表示ヘルパーでタイトルが空のことがあるため、
  /// 空なら同一プロセスのフォアグラウンドのタイトルで補う。
  fn clipboard_source() -> ClipboardSource {
    let foreground = unsafe { GetForegroundWindow() };
    let owner = unsafe { GetClipboardOwner() }
      .ok()
      .filter(|hwnd| !hwnd.0.is_null());
    let hwnd = owner.unwrap_or(foreground);
    if hwnd.0.is_null() {
      return ClipboardSource {
        process_name: None,
        window_title: None,
      };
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

  unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
  ) -> LRESULT {
    match msg {
      WM_CLIPBOARDUPDATE => {
        // secret形式は内容を読む前に形式で捨てる。イベントを送らなければ
        // フロントは読みに行かず、履歴にもFIFOキューにも入らない。
        if !super::clipboard_secret::current_clipboard_is_secret() {
          if let Some(app) = APP.get() {
            // コピー元は変化の瞬間にしか分からないため、ここで取得して付ける
            let _ = app.emit("clipboard-changed", clipboard_source());
          }
        }
        LRESULT(0)
      }
      WM_DESTROY => {
        unsafe { PostQuitMessage(0) };
        LRESULT(0)
      }
      _ => unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) },
    }
  }

  pub fn start(app: tauri::AppHandle) {
    let _ = APP.set(app);
    std::thread::spawn(|| unsafe {
      let module = match GetModuleHandleW(None) {
        Ok(handle) => handle,
        Err(_) => return,
      };
      let hinstance = HINSTANCE(module.0);
      let class_name = w!("PitaClipboardListener");
      let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance,
        lpszClassName: class_name,
        ..Default::default()
      };
      if RegisterClassExW(&wc) == 0 {
        return;
      }
      // HWND_MESSAGE を親にすると、画面に出ないメッセージ専用ウィンドウになる
      let hwnd = match CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class_name,
        w!("pita clipboard listener"),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        Some(HWND_MESSAGE),
        None,
        Some(hinstance),
        None,
      ) {
        Ok(hwnd) => hwnd,
        Err(_) => return,
      };
      if AddClipboardFormatListener(hwnd).is_err() {
        let _ = DestroyWindow(hwnd);
        return;
      }
      let mut msg = MSG::default();
      while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
      }
      let _ = RemoveClipboardFormatListener(hwnd);
      let _ = DestroyWindow(hwnd);
    });
  }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    // 単一起動。プラグインは登録順に初期化されるため、必ず最初に置く
    // （2回目のプロセスが、トレイやホットキー等を初期化する前に
    // ここで終了し、引数だけ既存プロセスへ渡る）。
    .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
      handle_second_launch(app, args);
    }))
    // アップデート検知・自動更新（docs/updater.md）。
    // 公開鍵未設定の間はフロント側が GitHub Releases API の検知に
    // フォールバックする。
    .plugin(tauri_plugin_updater::Builder::new().build())
    .plugin(tauri_plugin_process::init())
    // 自動起動。ONのときは --autostart 付きで登録され、setup で
    // ウィンドウを出さずトレイ常駐のまま始まる（下記 setup 参照）。
    .plugin(tauri_plugin_autostart::init(
      tauri_plugin_autostart::MacosLauncher::LaunchAgent,
      Some(vec![AUTOSTART_ARG]),
    ))
    .plugin(tauri_plugin_global_shortcut::Builder::new().build())
    .plugin(tauri_plugin_clipboard_manager::init())
    .invoke_handler(tauri::generate_handler![
      hide_and_paste,
      hide_window,
      set_display_position,
      set_fifo_mode,
      fifo_paste_now,
      clipboard_is_secret,
      encrypt_history,
      decrypt_history,
      save_history,
      load_history,
      set_double_ctrl,
      set_summon_hotkey,
      set_summon_hotkey_capture,
      set_paused,
      mark_autostart_configured
    ])
    // ×ボタンでは終了せず隠れて常駐する。終了はトレイメニューのみ。
    // app.exit() はこのイベントを通らないので、終了は妨げられない。
    .on_window_event(|window, event| {
      if window.label() == "main" {
        if let WindowEvent::CloseRequested { api, .. } = event {
          api.prevent_close();
          if let Some(main) = window.app_handle().get_webview_window("main") {
            hide_main_window(&main);
          } else {
            let _ = window.hide();
          }
        }
      }
    })
    .setup(|app| {
      // 自動起動は既定で有効。インストーラーが登録済みなら何もしない。
      ensure_autostart_default(app.handle());

      if cfg!(debug_assertions) {
        app.handle().plugin(
          tauri_plugin_log::Builder::default()
            .level(log::LevelFilter::Info)
            .build(),
        )?;
      }

      // 呼び出し: Ctrl 2回押し（Windows低レベルフック）が主、
      // 代替の global-shortcut（既定 Ctrl+Shift+V）は設定で変更できる。
      // 保存済み設定はフロント起動時に set_summon_hotkey / set_double_ctrl
      // で届く。それまでは既定値で受ける。
      #[cfg(target_os = "windows")]
      double_ctrl::start(app.handle().clone());

      // クリップボード変化のイベント通知（WM_CLIPBOARDUPDATE）
      #[cfg(target_os = "windows")]
      clipboard_listener::start(app.handle().clone());

      // システムトレイ常駐。右クリックでメニュー
      // （表示 / 一時停止・再開 / 終了）、左クリックで表示・非表示。
      // 一時停止中かどうかはツールチップとメニュー文言で分かる。
      // 初期値は監視中表示で、フロント起動直後の set_paused で
      // 保存済みの paused 状態に合わせ直される。
      let show_item = MenuItem::with_id(app, TRAY_SHOW_ID, "表示する", true, None::<&str>)?;
      let pause_item = MenuItem::with_id(
        app,
        TRAY_TOGGLE_PAUSE_ID,
        pause_menu_text(false),
        true,
        None::<&str>,
      )?;
      let _ = PAUSE_MENU_ITEM.set(pause_item.clone());
      let separator = PredefinedMenuItem::separator(app)?;
      let quit_item = MenuItem::with_id(app, TRAY_QUIT_ID, "終了する", true, None::<&str>)?;
      let tray_menu = Menu::with_items(app, &[&show_item, &pause_item, &separator, &quit_item])?;
      let mut tray_builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(tray_tooltip(false))
        .menu(&tray_menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
          TRAY_SHOW_ID => {
            if let Some(window) = app.get_webview_window("main") {
              show_full_window(&window);
            }
          }
          TRAY_TOGGLE_PAUSE_ID => {
            let paused = !PAUSED.load(Ordering::SeqCst);
            PAUSED.store(paused, Ordering::SeqCst);
            refresh_tray_state(app);
            // 真実の源であるフロントの paused 状態へ反映させる。
            // フロントは set_paused で戻してくる（イベントは出ない）。
            let _ = app.emit("pause-changed", paused);
          }
          TRAY_QUIT_ID => app.exit(0),
          _ => {}
        })
        .on_tray_icon_event(|tray, event| {
          if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
          } = event
          {
            toggle_main_window(tray.app_handle());
          }
        });
      if let Some(icon) = app.default_window_icon() {
        tray_builder = tray_builder.icon(icon.clone());
      }
      tray_builder.build(app)?;

      // 自動起動で始まったときはウィンドウを出さず常駐だけする。
      // 手動起動では従来どおりウィンドウが出る。
      if std::env::args().any(|arg| arg == AUTOSTART_ARG) {
        if let Some(window) = app.get_webview_window("main") {
          let _ = window.hide();
        }
      }

      let shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyV);
      // 既定キーが他アプリと競合していても起動は止めない。
      // フロントが保存済み設定を適用し直し、失敗すればエラー表示する。
      let registered = register_summon(app.handle(), shortcut).is_ok();
      if let Ok(mut state) = SUMMON_HOTKEY.lock() {
        state.shortcut = Some(shortcut);
        state.registered = registered;
      }

      Ok(())
    })
    .run(tauri::generate_context!())
    .expect("error while building tauri application");
}

#[cfg(test)]
mod tests {
  use super::{
    atomic_write, autostart_default_action, parse_summon_hotkey, read_file_if_exists,
    second_launch_should_show, AutostartDefaultAction,
  };

  fn temp_history_path(test_name: &str) -> std::path::PathBuf {
    std::env::temp_dir()
      .join(format!("pita-history-test-{}-{test_name}", std::process::id()))
      .join("nested")
      .join("history.dpapi")
  }

  #[test]
  fn atomic_write_creates_parent_and_replaces_existing() {
    let path = temp_history_path("atomic-write");
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());

    // 親フォルダが無くても作って書ける
    atomic_write(&path, b"first").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    // 一時ファイルは残らない
    assert!(!path.with_extension("dpapi.tmp").exists());

    // 既存ファイルを原子的に置き換える（短い内容でも旧バイトが残らない）
    atomic_write(&path, b"second-longer").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"second-longer");
    atomic_write(&path, b"x").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"x");
    assert!(!path.with_extension("dpapi.tmp").exists());

    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
  }

  #[test]
  fn read_file_if_exists_distinguishes_missing_from_present() {
    let path = temp_history_path("read-if-exists");
    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());

    assert_eq!(read_file_if_exists(&path).unwrap(), None);
    atomic_write(&path, b"cipher").unwrap();
    assert_eq!(
      read_file_if_exists(&path).unwrap(),
      Some(b"cipher".to_vec())
    );

    let _ = std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
  }

  fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
  }

  #[test]
  fn manual_second_launch_shows_window() {
    // argv[0] は実行ファイルのパス
    assert!(second_launch_should_show(&args(&["C:\\pita\\pita.exe"])));
    assert!(second_launch_should_show(&args(&[])));
  }

  #[test]
  fn autostart_second_launch_stays_hidden() {
    assert!(!second_launch_should_show(&args(&[
      "C:\\pita\\pita.exe",
      "--autostart"
    ])));
  }

  #[test]
  fn autostart_default_enables_only_on_first_run() {
    // 初回・未登録だけ既定で有効化する。
    assert_eq!(
      autostart_default_action(false, false),
      AutostartDefaultAction::Enable
    );
    // 初回でも既に登録済みなら上書きしない。
    assert_eq!(
      autostart_default_action(false, true),
      AutostartDefaultAction::MarkOnly
    );
    // 適用済みはオンでもオフでもユーザーの選択を守る。
    assert_eq!(
      autostart_default_action(true, true),
      AutostartDefaultAction::Preserve
    );
    assert_eq!(
      autostart_default_action(true, false),
      AutostartDefaultAction::Preserve
    );
  }

  #[test]
  fn summon_hotkey_rejects_only_current_fifo_lifo() {
    // FIFO/LIFO開始を変更済みなら、既定の Ctrl+Shift+F / L を
    // 呼び出しキーにできる（固定では弾かない）。
    assert!(
      parse_summon_hotkey("ctrl+shift+KeyF", "ctrl+alt+KeyG", "ctrl+alt+KeyH").is_ok()
    );
    assert!(
      parse_summon_hotkey("ctrl+shift+KeyL", "ctrl+alt+KeyG", "ctrl+alt+KeyH").is_ok()
    );
    // 現在のFIFO/LIFO開始キーと重なる場合は弾く。
    assert!(
      parse_summon_hotkey("ctrl+shift+KeyF", "ctrl+shift+KeyF", "ctrl+shift+KeyL")
        .is_err()
    );
    assert!(
      parse_summon_hotkey("ctrl+alt+KeyH", "ctrl+shift+KeyF", "ctrl+alt+KeyH").is_err()
    );
    // 内部予約はFIFO/LIFOの設定によらず弾く。
    for reserved in [
      "ctrl+shift+KeyX",
      "ctrl+shift+KeyZ",
      "ctrl+KeyV",
      "ctrl+Comma",
      "ctrl+KeyP",
      "ctrl+Space",
      "ctrl+KeyZ",
    ] {
      assert!(
        parse_summon_hotkey(reserved, "ctrl+alt+KeyG", "ctrl+alt+KeyH").is_err(),
        "{reserved}"
      );
    }
  }

  #[test]
  fn unrelated_args_still_show_window() {
    assert!(second_launch_should_show(&args(&[
      "C:\\pita\\pita.exe",
      "--autostart=false"
    ])));
  }
}

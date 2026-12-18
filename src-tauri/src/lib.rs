use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;
use tauri::{Manager, PhysicalPosition};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

/// 表示位置モード（Dittoの3択）。フロントの設定から set_display_position で届く。
/// 0 = カーソル近く（既定）, 1 = 画面中央, 2 = 前回位置
static DISPLAY_MODE: AtomicU8 = AtomicU8::new(0);
static LAST_POSITION: Mutex<Option<(i32, i32)>> = Mutex::new(None);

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
    if window.is_visible().unwrap_or(false) {
      remember_position(&window);
      let _ = window.hide();
    } else {
      position_for_show(&window);
      let _ = window.show();
      let _ = window.set_focus();
    }
  }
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

/// 前回位置を記録してから隠す（フロントの hideWindow から呼ばれる）。
#[tauri::command]
fn hide_window(window: tauri::WebviewWindow) {
  remember_position(&window);
  let _ = window.hide();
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

/// Ctrl 2回押し（クリボー式）の検出。Windows専用の低レベルキーボードフック。
/// 他のキーが間に押されたらリセットし、誤爆を防ぐ。
/// Ctrl+Shift+V も代替として残す。
#[cfg(target_os = "windows")]
mod double_ctrl {
  use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
  use std::sync::OnceLock;
  use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
  use windows::Win32::System::LibraryLoader::GetModuleHandleW;
  use windows::Win32::System::SystemInformation::GetTickCount64;
  use windows::Win32::UI::Input::KeyboardAndMouse::{VK_CONTROL, VK_LCONTROL, VK_RCONTROL};
  use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage,
    KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
  };

  /// 2回押しとみなす間隔（ミリ秒）
  const DOUBLE_PRESS_MS: u64 = 400;

  static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
  static CTRL_DOWN: AtomicBool = AtomicBool::new(false);
  static LAST_CTRL_PRESS: AtomicU64 = AtomicU64::new(0);
  static PENDING: AtomicBool = AtomicBool::new(false);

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
      if is_ctrl && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) {
        // キーリピート（押しっぱなし）は無視する
        if !CTRL_DOWN.swap(true, Ordering::SeqCst) {
          let now = unsafe { GetTickCount64() };
          let last = LAST_CTRL_PRESS.load(Ordering::SeqCst);
          if PENDING.load(Ordering::SeqCst) && now.saturating_sub(last) <= DOUBLE_PRESS_MS {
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
/// 旧来の500msポーリングと違い、変化がない間は何もしない。
/// 読み取り・除外ルール・反響除外はフロント側の既存処理が担当する。
#[cfg(target_os = "windows")]
mod clipboard_listener {
  use std::sync::OnceLock;
  use tauri::Emitter;
  use windows::core::w;
  use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
  use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
  };
  use windows::Win32::System::LibraryLoader::GetModuleHandleW;
  use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    PostQuitMessage, RegisterClassExW, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLIPBOARDUPDATE, WM_DESTROY, WNDCLASSEXW,
  };

  static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

  unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
  ) -> LRESULT {
    match msg {
      WM_CLIPBOARDUPDATE => {
        if let Some(app) = APP.get() {
          let _ = app.emit("clipboard-changed", ());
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
    // アップデート検知・自動更新（docs/updater.md）。
    // 公開鍵未設定の間はフロント側が GitHub Releases API の検知に
    // フォールバックする。
    .plugin(tauri_plugin_updater::Builder::new().build())
    .plugin(tauri_plugin_process::init())
    .plugin(tauri_plugin_global_shortcut::Builder::new().build())
    .plugin(tauri_plugin_clipboard_manager::init())
    .invoke_handler(tauri::generate_handler![
      hide_and_paste,
      hide_window,
      set_display_position,
      encrypt_history,
      decrypt_history
    ])
    .setup(|app| {
      if cfg!(debug_assertions) {
        app.handle().plugin(
          tauri_plugin_log::Builder::default()
            .level(log::LevelFilter::Info)
            .build(),
        )?;
      }

      // 呼び出し: Ctrl 2回押し（Windows低レベルフック）が主、
      // Ctrl+Shift+V を代替として残す。
      #[cfg(target_os = "windows")]
      double_ctrl::start(app.handle().clone());

      // クリップボード変化のイベント通知（WM_CLIPBOARDUPDATE）
      #[cfg(target_os = "windows")]
      clipboard_listener::start(app.handle().clone());

      let shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyV);
      let handle = app.handle().clone();
      app.global_shortcut().on_shortcut(shortcut, move |_app, _shortcut, event| {
        if event.state() == ShortcutState::Pressed {
          toggle_main_window(&handle);
        }
      })?;

      Ok(())
    })
    .run(tauri::generate_context!())
    .expect("error while building tauri application");
}

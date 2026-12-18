use tauri::Manager;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

fn toggle_main_window(app: &tauri::AppHandle) {
  if let Some(window) = app.get_webview_window("main") {
    if window.is_visible().unwrap_or(false) {
      let _ = window.hide();
    } else {
      let _ = window.show();
      let _ = window.set_focus();
    }
  }
}

/// ウィンドウを隠して、貼り付け先へ Ctrl+V を送る（自動貼り付け、既定ON）。
/// フロント側がコピーを終えてから呼ぶ。Alt併用の選択では呼ばれない。
#[tauri::command]
fn hide_and_paste(window: tauri::WebviewWindow) {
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
      let info = &*(l_param.0 as *const KBDLLHOOKSTRUCT);
      let vk = info.vkCode;
      let is_ctrl = vk == VK_CONTROL.0 as u32
        || vk == VK_LCONTROL.0 as u32
        || vk == VK_RCONTROL.0 as u32;
      let msg = w_param.0 as u32;
      if is_ctrl && (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) {
        // キーリピート（押しっぱなし）は無視する
        if !CTRL_DOWN.swap(true, Ordering::SeqCst) {
          let now = GetTickCount64();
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
    CallNextHookEx(None, n_code, w_param, l_param)
  }

  pub fn start(app: tauri::AppHandle) {
    let _ = APP.set(app);
    std::thread::spawn(|| unsafe {
      let module = match GetModuleHandleW(None) {
        Ok(handle) => HINSTANCE(handle.0),
        Err(_) => return,
      };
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    .plugin(tauri_plugin_global_shortcut::Builder::new().build())
    .plugin(tauri_plugin_clipboard_manager::init())
    .invoke_handler(tauri::generate_handler![hide_and_paste])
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

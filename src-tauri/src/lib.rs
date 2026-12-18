use tauri::Manager;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
  tauri::Builder::default()
    .plugin(tauri_plugin_global_shortcut::Builder::new().build())
    .plugin(tauri_plugin_clipboard_manager::init())
    .setup(|app| {
      if cfg!(debug_assertions) {
        app.handle().plugin(
          tauri_plugin_log::Builder::default()
            .level(log::LevelFilter::Info)
            .build(),
        )?;
      }

      // クイック呼び出し: Ctrl+Shift+V で履歴ウィンドウの表示/非表示を切り替える。
      // Clibor の Ctrl 2回押しは、修飾キー単体の連続押しを拾う低レベルフックが
      // 必要で、グローバルショートカットAPIでは登録できない。誤爆防止の検証が
      // できるまで Ctrl+Shift+V を代替とする（docs/windows-build.md 参照）。
      // 選択後はフロント側がウィンドウを隠し、貼り付け先へフォーカスが戻る。
      let shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyV);
      let handle = app.handle().clone();
      app.global_shortcut().on_shortcut(shortcut, move |_app, _shortcut, event| {
        if event.state() == ShortcutState::Pressed {
          if let Some(window) = handle.get_webview_window("main") {
            if window.is_visible().unwrap_or(false) {
              let _ = window.hide();
            } else {
              let _ = window.show();
              let _ = window.set_focus();
            }
          }
        }
      })?;

      Ok(())
    })
    .run(tauri::generate_context!())
    .expect("error while building tauri application");
}

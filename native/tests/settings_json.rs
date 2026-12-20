//! settings（lib モジュール）の公開API経由の統合テスト。
//! 単体テスト本体は `native/src/settings.rs` 内の `#[cfg(test)]` にある。

use pita_native_win32::settings::{self, DisplayPosition, Settings, SummonHotkey, AUTOSTART_ARG};

#[test]
fn settings_round_trip_through_public_api() {
    assert_eq!(AUTOSTART_ARG, "--autostart");
    let mut settings = Settings::default();
    settings.paused = true;
    settings.auto_paste = false;
    settings.display_position = settings.display_position.cycle();
    assert_eq!(settings.display_position, DisplayPosition::Center);
    assert_eq!(settings.display_position.label(), "画面中央");
    settings.double_ctrl_enabled = false;
    settings.double_ctrl_interval_ms = 400;
    settings.summon = SummonHotkey::default();
    assert_eq!(settings.summon.label(), "Ctrl+Shift+V");
    assert!(settings.summon.validate().is_ok());
    settings.pattern_plain = true;
    settings.exclude_patterns = "secret".to_string();
    settings.app_exclude_rules = "app:KeePass.exe".to_string();
    settings.sort_mode_dword = 1;

    let path = std::env::temp_dir()
        .join(format!("pita-settings-api-test-{}", std::process::id()))
        .join(settings::SETTINGS_FILE_NAME);
    settings.save_to(&path).unwrap();
    assert_eq!(Settings::load_from(&path), settings);
    let _ = std::fs::remove_file(&path);
}

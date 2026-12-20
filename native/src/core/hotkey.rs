//! 呼び出しホットキーの設定（純粋ロジック） (`hotkey.ts` の移植)。
//!
//! - 呼び出しキー: global-shortcut（既定 Ctrl+Shift+V）を変更可能にする。
//!   正規形は "ctrl+shift+KeyV" のような文字列で、主キーは物理キー位置
//!   （KeyboardEvent.code / global-hotkey の Code 名）で持つ。
//!   日本語配列でも同じ位置のキーが同じ組み合わせになる。
//! - Ctrl 2回押し: 有効/無効と間隔（既定400ms）を調整可能にする。
//!   実際の検出は Win32 側の低レベルフックが担う。
//!
//! 登録（OSへの global-shortcut 登録）の成否はここでは扱わない。
//! 競合で登録に失敗したときの「旧設定に戻す」は呼び出し側の責務。
//!
//! TS 版との差分: `normalize_hotkey` は `unknown` ではなく `&str` を受ける
//! (文字列でない保存値は `parse_hotkey_settings` 側で弾く)。
//! キー入力キャプチャは KeyboardEvent 形の構造体を受けるので、
//! Win32 側は VK コードから code 名へ変換して渡す。

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySettings {
    /// 呼び出しキーの正規形（例: 'ctrl+shift+KeyV'）
    pub summon: String,
    /// Ctrl 2回押しで呼び出すか
    pub double_ctrl_enabled: bool,
    /// Ctrl 2回押しとみなす間隔（ミリ秒）
    pub double_ctrl_interval_ms: u32,
}

pub const HOTKEY_STORAGE_KEY: &str = "pita-hotkey";

pub const DOUBLE_CTRL_INTERVAL_DEFAULT: u32 = 400;
pub const DOUBLE_CTRL_INTERVAL_MIN: u32 = 150;
pub const DOUBLE_CTRL_INTERVAL_MAX: u32 = 1000;
pub const DOUBLE_CTRL_INTERVAL_STEP: u32 = 50;

impl Default for HotkeySettings {
    fn default() -> Self {
        HotkeySettings {
            summon: "ctrl+shift+KeyV".to_string(),
            double_ctrl_enabled: true,
            double_ctrl_interval_ms: DOUBLE_CTRL_INTERVAL_DEFAULT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Super,
}

/// 正規形での修飾キーの並び（表示もこの順）
const MODIFIER_ORDER: [Modifier; 4] =
    [Modifier::Ctrl, Modifier::Alt, Modifier::Shift, Modifier::Super];

impl Modifier {
    fn as_str(&self) -> &'static str {
        match self {
            Modifier::Ctrl => "ctrl",
            Modifier::Alt => "alt",
            Modifier::Shift => "shift",
            Modifier::Super => "super",
        }
    }

    fn from_alias(lower: &str) -> Option<Modifier> {
        match lower {
            "ctrl" | "control" => Some(Modifier::Ctrl),
            "alt" | "option" => Some(Modifier::Alt),
            "shift" => Some(Modifier::Shift),
            "super" | "meta" | "cmd" | "command" | "win" | "windows" => Some(Modifier::Super),
            _ => None,
        }
    }
}

/// 主キーに使える物理キー（KeyboardEvent.code）。
/// Enter / Tab / Esc / Backspace 等の編集・システムキー、IMEキー
/// （変換/無変換/かな）、テンキー（機種差が大きい）は含めない。
fn allowed_keys() -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for c in 'A'..='Z' {
        keys.push(format!("Key{c}"));
    }
    for c in '0'..='9' {
        keys.push(format!("Digit{c}"));
    }
    for i in 1..=12 {
        keys.push(format!("F{i}"));
    }
    for key in [
        "Space",
        "Comma",
        "Period",
        "Slash",
        "Semicolon",
        "Quote",
        "BracketLeft",
        "BracketRight",
        "Minus",
        "Equal",
        "Backslash",
        "Backquote",
        "ArrowUp",
        "ArrowDown",
        "ArrowLeft",
        "ArrowRight",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "Insert",
        "Delete",
    ] {
        keys.push(key.to_string());
    }
    keys
}

fn key_alias(lower: &str) -> Option<&'static str> {
    match lower {
        " " | "space" => Some("Space"),
        "," => Some("Comma"),
        "." => Some("Period"),
        "/" => Some("Slash"),
        ";" => Some("Semicolon"),
        "'" => Some("Quote"),
        "[" => Some("BracketLeft"),
        "]" => Some("BracketRight"),
        "-" => Some("Minus"),
        "=" => Some("Equal"),
        "\\" => Some("Backslash"),
        "`" => Some("Backquote"),
        "up" => Some("ArrowUp"),
        "down" => Some("ArrowDown"),
        "left" => Some("ArrowLeft"),
        "right" => Some("ArrowRight"),
        "del" => Some("Delete"),
        "pgup" => Some("PageUp"),
        "pgdn" => Some("PageDown"),
        _ => None,
    }
}

/// pita内部で既に使っている組み合わせ（正規形 → 用途）。
/// 呼び出しキーにすると全アプリで横取りして内部操作を壊すため禁止する。
/// 修飾キー不足の規則でも弾けるものも、理由を具体的に出すため載せる。
pub const RESERVED_HOTKEYS: [(&str, &str); 9] = [
    ("ctrl+shift+KeyX", "監視の一時停止"),
    ("ctrl+shift+KeyF", "FIFO開始"),
    ("ctrl+shift+KeyL", "LIFO開始"),
    ("ctrl+shift+KeyZ", "キューを1件戻す"),
    ("ctrl+KeyV", "貼り付け（FIFOモード中はキューの次を貼る）"),
    ("ctrl+Comma", "設定の開閉"),
    ("ctrl+KeyP", "定型文にピン留め"),
    ("ctrl+Space", "まとめ選択"),
    ("ctrl+KeyZ", "削除の取り消し／キューを1件戻す"),
];

pub type HotkeyValidation = Result<String, String>;

fn normalize_key_token(token: &str) -> Option<String> {
    let lower = token.to_lowercase();
    if let Some(alias) = key_alias(&lower) {
        return Some(alias.to_string());
    }
    let mut chars = lower.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_ascii_lowercase() {
            return Some(format!("Key{}", c.to_ascii_uppercase()));
        }
        if c.is_ascii_digit() {
            return Some(format!("Digit{c}"));
        }
    }
    // Code名そのもの（KeyV / Digit1 / F9 / Space / ArrowUp …）は大文字小文字を吸収
    allowed_keys()
        .into_iter()
        .find(|key| key.to_lowercase() == lower)
}

/// 呼び出しキーの入力を検証して正規形にする。
/// 規則:
/// - 修飾キーは2つ以上。ただし Shift以外1つ＋F1〜F12 は可
///   （Ctrl+C のような単独修飾を全アプリから奪わないため）
/// - 主キーは許可リストのみ
/// - RESERVED_HOTKEYS と衝突しない
pub fn normalize_hotkey(input: &str) -> HotkeyValidation {
    if input.trim().is_empty() {
        return Err("キーの組み合わせが空です".to_string());
    }
    let mut modifiers: HashSet<Modifier> = HashSet::new();
    let mut main_key: Option<String> = None;
    for raw_token in input.split('+') {
        let token = raw_token.trim();
        if token.is_empty() {
            return Err(format!("キーの組み合わせを読めません: {input}"));
        }
        if let Some(modifier) = Modifier::from_alias(&token.to_lowercase()) {
            if main_key.is_some() {
                return Err("修飾キーは主キーより前に書いてください".to_string());
            }
            if modifiers.contains(&modifier) {
                return Err(format!("修飾キーが重複しています: {token}"));
            }
            modifiers.insert(modifier);
            continue;
        }
        if main_key.is_some() {
            return Err("主キーは1つだけにしてください".to_string());
        }
        match normalize_key_token(token) {
            Some(key) => main_key = Some(key),
            None => {
                return Err(format!(
                    "「{token}」は呼び出しキーに使えません（文字・数字・F1〜F12・記号キーなどを使ってください）"
                ))
            }
        }
    }
    let Some(main_key) = main_key else {
        return Err("修飾キーだけでは呼び出しキーにできません".to_string());
    };
    let mut parts: Vec<&str> = MODIFIER_ORDER
        .iter()
        .filter(|m| modifiers.contains(m))
        .map(|m| m.as_str())
        .collect();
    parts.push(&main_key);
    let value = parts.join("+");
    if let Some((_, usage)) = RESERVED_HOTKEYS.iter().find(|(key, _)| *key == value) {
        return Err(format!(
            "{} は「{usage}」で使っているため、呼び出しキーにできません",
            hotkey_label(&value)
        ));
    }
    let is_function_key = main_key
        .strip_prefix('F')
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|n| (1..=12).contains(&n));
    let single_non_shift = modifiers.len() == 1 && !modifiers.contains(&Modifier::Shift);
    if modifiers.len() < 2 && !(single_non_shift && is_function_key) {
        return Err(
            "修飾キーを2つ以上組み合わせてください（F1〜F12 のときだけ1つでも可）。\
             単独の組み合わせは他のアプリの操作を奪ってしまいます"
                .to_string(),
        );
    }
    Ok(value)
}

fn key_label(token: &str) -> &str {
    match token {
        "Space" => "Space",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Semicolon" => ";",
        "Quote" => "'",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Minus" => "-",
        "Equal" => "=",
        "Backslash" => "\\",
        "Backquote" => "`",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        "PageUp" => "PageUp",
        "PageDown" => "PageDown",
        other => other,
    }
}

/// 正規形を表示用ラベルにする（例: 'ctrl+shift+KeyV' → 'Ctrl+Shift+V'）。
pub fn hotkey_label(value: &str) -> String {
    value
        .split('+')
        .map(|token| match token {
            "ctrl" => "Ctrl".to_string(),
            "alt" => "Alt".to_string(),
            "shift" => "Shift".to_string(),
            "super" => "Win".to_string(),
            _ => {
                if let Some(rest) = token.strip_prefix("Key") {
                    if rest.len() == 1 && rest.chars().all(|c| c.is_ascii_uppercase()) {
                        return rest.to_string();
                    }
                }
                if let Some(rest) = token.strip_prefix("Digit") {
                    if rest.len() == 1 && rest.chars().all(|c| c.is_ascii_digit()) {
                        return rest.to_string();
                    }
                }
                key_label(token).to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyKeyEventLike {
    pub code: String,
    pub key: String,
    pub ctrl_key: bool,
    pub alt_key: bool,
    pub shift_key: bool,
    pub meta_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyCaptureResult {
    Captured(String),
    Pending,
    Cancel,
    Invalid(String),
}

const MODIFIER_CODES: [&str; 9] = [
    "ControlLeft",
    "ControlRight",
    "ShiftLeft",
    "ShiftRight",
    "AltLeft",
    "AltRight",
    "MetaLeft",
    "MetaRight",
    "CapsLock",
];

/// キー入力キャプチャ: 押された組み合わせを判定する。
/// 修飾キーだけの間は pending、Esc は cancel。
/// 主キーは物理キー位置（code）で記録する。
pub fn hotkey_from_key_event(event: &HotkeyKeyEventLike) -> HotkeyCaptureResult {
    if event.code == "Escape" {
        return HotkeyCaptureResult::Cancel;
    }
    if MODIFIER_CODES.contains(&event.code.as_str()) {
        return HotkeyCaptureResult::Pending;
    }
    let mut parts: Vec<&str> = Vec::new();
    if event.ctrl_key {
        parts.push("ctrl");
    }
    if event.alt_key {
        parts.push("alt");
    }
    if event.shift_key {
        parts.push("shift");
    }
    if event.meta_key {
        parts.push("super");
    }
    parts.push(&event.code);
    match normalize_hotkey(&parts.join("+")) {
        Ok(value) => HotkeyCaptureResult::Captured(value),
        Err(reason) => HotkeyCaptureResult::Invalid(reason),
    }
}

/// Ctrl 2回押しの間隔を 150〜1000ms・50ms刻みに丸める。不正値は既定400。
pub fn clamp_double_ctrl_interval(value: f64) -> u32 {
    if !value.is_finite() {
        return DOUBLE_CTRL_INTERVAL_DEFAULT;
    }
    let step = DOUBLE_CTRL_INTERVAL_STEP as f64;
    let stepped = (value / step).round() * step;
    stepped.clamp(
        DOUBLE_CTRL_INTERVAL_MIN as f64,
        DOUBLE_CTRL_INTERVAL_MAX as f64,
    ) as u32
}

/// 保存値を読む。壊れた項目だけ既定値へ倒し、
/// 読める項目は活かす（設定全体を失わない）。
pub fn parse_hotkey_settings(raw: Option<&str>) -> HotkeySettings {
    let defaults = HotkeySettings::default();
    let Some(raw) = raw.filter(|s| !s.is_empty()) else {
        return defaults;
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw) else {
        return defaults;
    };
    let Some(record) = parsed.as_object() else {
        return defaults;
    };
    let summon = record
        .get("summon")
        .and_then(|v| v.as_str())
        .and_then(|s| normalize_hotkey(s).ok())
        .unwrap_or_else(|| defaults.summon.clone());
    let double_ctrl_enabled = record
        .get("doubleCtrlEnabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(defaults.double_ctrl_enabled);
    let double_ctrl_interval_ms = match record.get("doubleCtrlIntervalMs") {
        Some(v) => match v.as_f64() {
            Some(n) => clamp_double_ctrl_interval(n),
            None => DOUBLE_CTRL_INTERVAL_DEFAULT,
        },
        None => DOUBLE_CTRL_INTERVAL_DEFAULT,
    };
    HotkeySettings {
        summon,
        double_ctrl_enabled,
        double_ctrl_interval_ms,
    }
}

/// 保存用に正規化して文字列化する。不正な呼び出しキーは既定値へ倒す。
/// キーの並びは TS 版の JSON.stringify と同じにする。
pub fn serialize_hotkey_settings(settings: &HotkeySettings) -> String {
    let defaults = HotkeySettings::default();
    let summon = normalize_hotkey(&settings.summon).unwrap_or(defaults.summon);
    format!(
        "{{\"summon\":{},\"doubleCtrlEnabled\":{},\"doubleCtrlIntervalMs\":{}}}",
        serde_json::to_string(&summon).unwrap(),
        settings.double_ctrl_enabled,
        clamp_double_ctrl_interval(settings.double_ctrl_interval_ms as f64),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_default() {
        assert_eq!(normalize_hotkey("ctrl+shift+KeyV").unwrap(), "ctrl+shift+KeyV");
    }

    #[test]
    fn normalize_absorbs_notation_variants() {
        assert_eq!(normalize_hotkey(" Shift + Control + v ").unwrap(), "ctrl+shift+KeyV");
        assert_eq!(normalize_hotkey("option+command+Digit1").unwrap(), "alt+super+Digit1");
        assert_eq!(normalize_hotkey("ctrl+alt+space").unwrap(), "ctrl+alt+Space");
        assert_eq!(normalize_hotkey("ctrl+shift+,").unwrap(), "ctrl+shift+Comma");
    }

    #[test]
    fn normalize_single_modifier_function_key_allowed() {
        assert_eq!(normalize_hotkey("ctrl+F9").unwrap(), "ctrl+F9");
        assert_eq!(normalize_hotkey("alt+F12").unwrap(), "alt+F12");
    }

    #[test]
    fn normalize_rejects_weak_combinations() {
        for input in ["KeyV", "shift+KeyV", "ctrl+KeyC", "alt+KeyA", "super+KeyV"] {
            assert!(normalize_hotkey(input).is_err(), "{input}");
        }
    }

    #[test]
    fn normalize_rejects_reserved_with_usage() {
        let cases = [
            ("ctrl+shift+KeyX", "監視の一時停止"),
            ("ctrl+shift+KeyF", "FIFO"),
            ("ctrl+shift+KeyL", "LIFO"),
            ("ctrl+shift+KeyZ", "キューを1件戻す"),
            ("ctrl+KeyV", "貼り付け"),
            ("ctrl+Comma", "設定"),
        ];
        for (input, usage) in cases {
            let reason = normalize_hotkey(input).unwrap_err();
            assert!(reason.contains(usage), "{input}: {reason}");
        }
    }

    #[test]
    fn normalize_rejects_edit_ime_system_keys() {
        for input in [
            "ctrl+shift+Enter",
            "ctrl+shift+Tab",
            "ctrl+shift+Escape",
            "ctrl+shift+Backspace",
            "ctrl+shift+Convert",
            "ctrl+shift+Numpad1",
            "ctrl+shift+F13",
        ] {
            assert!(normalize_hotkey(input).is_err(), "{input}");
        }
    }

    #[test]
    fn normalize_rejects_broken_input() {
        // TS 版の null / undefined / 42 / {} は parse_hotkey_settings 側で弾く
        for input in [
            "",
            "ctrl+",
            "ctrl+ctrl+KeyV",
            "ctrl+shift+KeyV+KeyA",
            "ctrl+shift+UnknownKey",
            "ctrl+shift",
        ] {
            assert!(normalize_hotkey(input).is_err(), "{input}");
        }
    }

    #[test]
    fn label_formats_for_display() {
        assert_eq!(hotkey_label("ctrl+shift+KeyV"), "Ctrl+Shift+V");
        assert_eq!(hotkey_label("ctrl+alt+Space"), "Ctrl+Alt+Space");
        assert_eq!(hotkey_label("alt+super+Digit1"), "Alt+Win+1");
        assert_eq!(hotkey_label("ctrl+F9"), "Ctrl+F9");
        assert_eq!(hotkey_label("ctrl+shift+Comma"), "Ctrl+Shift+,");
        assert_eq!(hotkey_label("ctrl+shift+ArrowUp"), "Ctrl+Shift+↑");
    }

    fn event(code: &str, key: &str) -> HotkeyKeyEventLike {
        HotkeyKeyEventLike {
            code: code.to_string(),
            key: key.to_string(),
            ctrl_key: false,
            alt_key: false,
            shift_key: false,
            meta_key: false,
        }
    }

    #[test]
    fn capture_records_combination_by_code() {
        let mut e = event("KeyB", "B");
        e.ctrl_key = true;
        e.alt_key = true;
        assert_eq!(
            hotkey_from_key_event(&e),
            HotkeyCaptureResult::Captured("ctrl+alt+KeyB".into())
        );
        // 日本語配列でも code が同じなら同じ組み合わせになる
        let mut e = event("Semicolon", ";");
        e.ctrl_key = true;
        e.shift_key = true;
        assert_eq!(
            hotkey_from_key_event(&e),
            HotkeyCaptureResult::Captured("ctrl+shift+Semicolon".into())
        );
    }

    #[test]
    fn capture_modifier_only_is_pending() {
        for code in ["ControlLeft", "ShiftRight", "AltLeft", "MetaLeft"] {
            let mut e = event(code, "Control");
            e.ctrl_key = true;
            assert_eq!(hotkey_from_key_event(&e), HotkeyCaptureResult::Pending);
        }
    }

    #[test]
    fn capture_escape_cancels() {
        assert_eq!(
            hotkey_from_key_event(&event("Escape", "Escape")),
            HotkeyCaptureResult::Cancel
        );
    }

    #[test]
    fn capture_conflict_and_weak_are_invalid_with_reason() {
        let mut e = event("KeyX", "X");
        e.ctrl_key = true;
        e.shift_key = true;
        match hotkey_from_key_event(&e) {
            HotkeyCaptureResult::Invalid(reason) => {
                assert!(reason.contains("監視の一時停止"), "{reason}")
            }
            other => panic!("invalid のはず: {other:?}"),
        }
        let mut e = event("KeyC", "c");
        e.ctrl_key = true;
        assert!(matches!(hotkey_from_key_event(&e), HotkeyCaptureResult::Invalid(_)));
    }

    #[test]
    fn clamp_interval_steps_and_bounds() {
        assert_eq!(clamp_double_ctrl_interval(400.0), 400);
        assert_eq!(clamp_double_ctrl_interval(430.0), 450);
        assert_eq!(clamp_double_ctrl_interval(10.0), 150);
        assert_eq!(clamp_double_ctrl_interval(5000.0), 1000);
        assert_eq!(clamp_double_ctrl_interval(f64::NAN), 400);
        // TS 版の '300' (文字列) は parse_hotkey_settings 側で既定値に倒す
        let parsed = parse_hotkey_settings(Some(r#"{"doubleCtrlIntervalMs":"300"}"#));
        assert_eq!(parsed.double_ctrl_interval_ms, 400);
    }

    #[test]
    fn parse_settings_broken_is_default() {
        assert_eq!(parse_hotkey_settings(None), HotkeySettings::default());
        assert_eq!(parse_hotkey_settings(Some("{broken")), HotkeySettings::default());
        assert_eq!(parse_hotkey_settings(Some("\"text\"")), HotkeySettings::default());
    }

    #[test]
    fn settings_round_trip() {
        let settings = HotkeySettings {
            summon: "ctrl+alt+KeyB".into(),
            double_ctrl_enabled: false,
            double_ctrl_interval_ms: 600,
        };
        assert_eq!(
            parse_hotkey_settings(Some(&serialize_hotkey_settings(&settings))),
            settings
        );
    }

    #[test]
    fn parse_settings_keeps_readable_fields() {
        let raw = serde_json::json!({
            "summon": "ctrl+shift+KeyX", // 内部キーと衝突 → 既定へ
            "doubleCtrlEnabled": false,
            "doubleCtrlIntervalMs": 99999, // 範囲外 → 丸める
        })
        .to_string();
        assert_eq!(
            parse_hotkey_settings(Some(&raw)),
            HotkeySettings {
                summon: HotkeySettings::default().summon,
                double_ctrl_enabled: false,
                double_ctrl_interval_ms: 1000,
            }
        );
    }

    #[test]
    fn serialize_normalizes_first() {
        let serialized = serialize_hotkey_settings(&HotkeySettings {
            summon: "Shift+Control+v".into(),
            double_ctrl_enabled: true,
            double_ctrl_interval_ms: 430,
        });
        let parsed: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(
            parsed,
            serde_json::json!({
                "summon": "ctrl+shift+KeyV",
                "doubleCtrlEnabled": true,
                "doubleCtrlIntervalMs": 450,
            })
        );
    }
}

//! ホットキーの設定（純粋ロジック） (`hotkey.ts` の移植)。
//!
//! - 呼び出しキー: global-shortcut（既定 Ctrl+Shift+V）を変更可能にする。
//!   正規形は "ctrl+shift+KeyV" のような文字列で、主キーは物理キー位置
//!   （KeyboardEvent.code / global-hotkey の Code 名）で持つ。
//!   日本語配列でも同じ位置のキーが同じ組み合わせになる。
//! - FIFO開始キー（既定 Ctrl+Shift+F）/ LIFO開始キー（既定 Ctrl+Shift+L）:
//!   ウィンドウ内ショートカット（OS登録はしない）だが、検証規則・保存形式は
//!   呼び出しキーと同一。3用途は互いに重複できず、内部予約キーとも衝突しない。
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

/// ホットキーの用途。検証・重複判定は用途単位で行い、
/// キャプチャ時は自分の用途を予約から外す（同じ組み合わせの再入力を許す）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyPurpose {
    /// 呼び出し（OSへ global-shortcut 登録する）
    Summon,
    /// FIFO開始（ウィンドウ内ショートカット）
    Fifo,
    /// LIFO開始（ウィンドウ内ショートカット）
    Lifo,
}

impl HotkeyPurpose {
    pub const ALL: [HotkeyPurpose; 3] = [
        HotkeyPurpose::Summon,
        HotkeyPurpose::Fifo,
        HotkeyPurpose::Lifo,
    ];

    /// エラー文・ボタン表示で使う用途名。
    pub fn label(self) -> &'static str {
        match self {
            HotkeyPurpose::Summon => "呼び出し",
            HotkeyPurpose::Fifo => "FIFO開始",
            HotkeyPurpose::Lifo => "LIFO開始",
        }
    }

    /// 既定の組み合わせ（正規形）。
    pub fn default_hotkey(self) -> &'static str {
        match self {
            HotkeyPurpose::Summon => DEFAULT_SUMMON_HOTKEY,
            HotkeyPurpose::Fifo => DEFAULT_FIFO_HOTKEY,
            HotkeyPurpose::Lifo => DEFAULT_LIFO_HOTKEY,
        }
    }

    /// 壊れた・重複した保存値を倒す先の候補（優先順）。
    /// 既定が他の用途と重なる場合は ctrl+alt+… を次点にし、
    /// それも重なる場合（他の2用途が両方を塞ぐ場合）に備えて
    /// alt+shift+… まで用意する。候補3つ・他の用途2つなので必ず1つ空く。
    fn fallback_candidates(self) -> [&'static str; 3] {
        match self {
            HotkeyPurpose::Summon => [
                DEFAULT_SUMMON_HOTKEY,
                "ctrl+alt+KeyV",
                "alt+shift+KeyV",
            ],
            HotkeyPurpose::Fifo => [DEFAULT_FIFO_HOTKEY, "ctrl+alt+KeyF", "alt+shift+KeyF"],
            HotkeyPurpose::Lifo => [DEFAULT_LIFO_HOTKEY, "ctrl+alt+KeyL", "alt+shift+KeyL"],
        }
    }
}

pub const DEFAULT_SUMMON_HOTKEY: &str = "ctrl+shift+KeyV";
pub const DEFAULT_FIFO_HOTKEY: &str = "ctrl+shift+KeyF";
pub const DEFAULT_LIFO_HOTKEY: &str = "ctrl+shift+KeyL";

fn default_fifo_hotkey() -> String {
    DEFAULT_FIFO_HOTKEY.to_string()
}

fn default_lifo_hotkey() -> String {
    DEFAULT_LIFO_HOTKEY.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySettings {
    /// 呼び出しキーの正規形（例: 'ctrl+shift+KeyV'）
    pub summon: String,
    /// FIFO開始キーの正規形（例: 'ctrl+shift+KeyF'）。
    /// 旧保存値（fifo 無し）は既定で読む。
    #[serde(default = "default_fifo_hotkey")]
    pub fifo: String,
    /// LIFO開始キーの正規形（例: 'ctrl+shift+KeyL'）。
    /// 旧保存値（lifo 無し）は既定で読む。
    #[serde(default = "default_lifo_hotkey")]
    pub lifo: String,
    /// Ctrl 2回押しで呼び出すか
    pub double_ctrl_enabled: bool,
    /// Ctrl 2回押しとみなす間隔（ミリ秒）
    pub double_ctrl_interval_ms: u32,
}

impl HotkeySettings {
    /// 用途に対応する組み合わせ（正規形）。
    pub fn hotkey_for(&self, purpose: HotkeyPurpose) -> &str {
        match purpose {
            HotkeyPurpose::Summon => &self.summon,
            HotkeyPurpose::Fifo => &self.fifo,
            HotkeyPurpose::Lifo => &self.lifo,
        }
    }
}

pub const HOTKEY_STORAGE_KEY: &str = "pita-hotkey";

pub const DOUBLE_CTRL_INTERVAL_DEFAULT: u32 = 400;
pub const DOUBLE_CTRL_INTERVAL_MIN: u32 = 150;
pub const DOUBLE_CTRL_INTERVAL_MAX: u32 = 1000;
pub const DOUBLE_CTRL_INTERVAL_STEP: u32 = 50;

impl Default for HotkeySettings {
    fn default() -> Self {
        HotkeySettings {
            summon: DEFAULT_SUMMON_HOTKEY.to_string(),
            fifo: DEFAULT_FIFO_HOTKEY.to_string(),
            lifo: DEFAULT_LIFO_HOTKEY.to_string(),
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
/// どの用途のホットキーにもできない（呼び出しキーにすると全アプリで
/// 横取りして内部操作を壊し、FIFO/LIFO開始キーにすると内部操作と競合する）。
/// 修飾キー不足の規則でも弾けるものも、理由を具体的に出すため載せる。
/// FIFO/LIFO開始の既定（ctrl+shift+KeyF/L）はここには含めない。
/// あれは用途の組み合わせそのもので、現在の設定値との重複として判定する
/// （設定を変えれば空いた組み合わせを他用途に使える）。
pub const INTERNAL_RESERVED_HOTKEYS: [(&str, &str); 7] = [
    ("ctrl+shift+KeyX", "監視の一時停止"),
    ("ctrl+shift+KeyZ", "キューを1件戻す"),
    ("ctrl+KeyV", "貼り付け（FIFOモード中はキューの次を貼る）"),
    ("ctrl+Comma", "設定の開閉"),
    ("ctrl+KeyP", "定型文にピン留め"),
    ("ctrl+Space", "まとめ選択"),
    ("ctrl+KeyZ", "削除の取り消し／キューを1件戻す"),
];

/// 従来の予約一覧（内部予約 + FIFO/LIFO開始の既定）。
/// 用途を指定しない [`normalize_hotkey`] の既定動作として残す。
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

/// 用途 `purpose` に対して予約する組み合わせ（正規形 → 用途名）の一覧。
/// 内部予約に加え、他の用途の現在の組み合わせ `others`（用途, 正規形）を
/// 重複禁止として載せる。自分の用途の項目は外すので、キャプチャで
/// 現在と同じ組み合わせを再入力しても弾かれない。
/// `others` の表記ゆれは正規化して比べ、読めない項目は無視する。
pub fn reserved_hotkeys_for(
    purpose: HotkeyPurpose,
    others: &[(HotkeyPurpose, &str)],
) -> Vec<(String, String)> {
    let mut reserved: Vec<(String, String)> = INTERNAL_RESERVED_HOTKEYS
        .iter()
        .map(|(key, usage)| (key.to_string(), usage.to_string()))
        .collect();
    for (other_purpose, combo) in others {
        if *other_purpose == purpose {
            continue;
        }
        if let Some(normalized) = normalize_hotkey_syntax(combo) {
            reserved.push((normalized, other_purpose.label().to_string()));
        }
    }
    reserved
}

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

/// 入力の構文だけを検証して（正規形, 修飾キー集合, 主キー）にする。
/// 修飾キーの数・予約との衝突は見ない（重複比較用の正規化にも使う）。
fn parse_hotkey_syntax(
    input: &str,
    purpose_label: &str,
) -> Result<(String, HashSet<Modifier>, String), String> {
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
                    "「{token}」は{purpose_label}キーに使えません（文字・数字・F1〜F12・記号キーなどを使ってください）"
                ))
            }
        }
    }
    let Some(main_key) = main_key else {
        return Err(format!(
            "修飾キーだけでは{purpose_label}キーにできません"
        ));
    };
    let mut parts: Vec<&str> = MODIFIER_ORDER
        .iter()
        .filter(|m| modifiers.contains(m))
        .map(|m| m.as_str())
        .collect();
    parts.push(&main_key);
    Ok((parts.join("+"), modifiers, main_key))
}

/// 構文だけ正規化する（修飾不足・予約衝突でも正規形を返す）。
/// 他用途の現在の組み合わせとの重複比較用。
fn normalize_hotkey_syntax(input: &str) -> Option<String> {
    parse_hotkey_syntax(input, HotkeyPurpose::Summon.label())
        .ok()
        .map(|(value, _, _)| value)
}

fn normalize_with_reserved_list(
    input: &str,
    purpose_label: &str,
    reserved: &[(String, String)],
) -> HotkeyValidation {
    let (value, modifiers, main_key) = parse_hotkey_syntax(input, purpose_label)?;
    // 予約・重複は修飾不足より先に判定し、理由を具体的に出す
    // （ctrl+KeyV 等は単独修飾でも「貼り付けで使っている」と伝える）。
    for (key, usage) in reserved {
        let reserved_value = normalize_hotkey_syntax(key).unwrap_or_else(|| key.clone());
        if reserved_value == value {
            return Err(format!(
                "{} は「{usage}」で使っているため、{purpose_label}キーにできません",
                hotkey_label(&value)
            ));
        }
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

/// ホットキーの入力を検証して正規形にする。
/// 規則（全用途共通）:
/// - 修飾キーは2つ以上。ただし Shift以外1つ＋F1〜F12 は可
///   （Ctrl+C のような単独修飾を全アプリから奪わないため）
/// - 主キーは許可リストのみ
/// - 予約一覧 `reserved`（正規形 → 用途名）と衝突しない
///
/// エラー文の用途名は「呼び出し」になる。用途が決まっている場合は
/// [`normalize_hotkey_for`] を使うこと。
pub fn normalize_hotkey_with_reserved(
    input: &str,
    reserved: &[(&str, &str)],
) -> HotkeyValidation {
    let reserved: Vec<(String, String)> = reserved
        .iter()
        .map(|(key, usage)| (key.to_string(), usage.to_string()))
        .collect();
    normalize_with_reserved_list(input, HotkeyPurpose::Summon.label(), &reserved)
}

/// 用途 `purpose` のホットキーとして検証して正規形にする。
/// 予約は内部予約 + 他の用途の現在の組み合わせ `others`
/// （用途, 正規形。自分の用途の項目は無視する）で、
/// エラー文には用途名（呼び出し/FIFO開始/LIFO開始）が入る。
pub fn normalize_hotkey_for(
    purpose: HotkeyPurpose,
    input: &str,
    others: &[(HotkeyPurpose, &str)],
) -> HotkeyValidation {
    normalize_with_reserved_list(input, purpose.label(), &reserved_hotkeys_for(purpose, others))
}

/// 呼び出しキーの入力を検証して正規形にする（従来動作）。
/// FIFO/LIFO開始の既定（ctrl+shift+KeyF/L）も予約として弾く。
/// 現在の FIFO/LIFO 設定を踏まえて判定する場合は
/// [`normalize_hotkey_for`] を使うこと。
pub fn normalize_hotkey(input: &str) -> HotkeyValidation {
    normalize_hotkey_with_reserved(input, &RESERVED_HOTKEYS)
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

/// キー入力キャプチャ: 押された組み合わせを判定する（従来動作。
/// FIFO/LIFO開始の既定も予約として弾く）。
/// 修飾キーだけの間は pending、Esc は cancel。
/// 主キーは物理キー位置（code）で記録する。
pub fn hotkey_from_key_event(event: &HotkeyKeyEventLike) -> HotkeyCaptureResult {
    capture_hotkey(event, |combo| normalize_hotkey(combo))
}

/// 用途 `purpose` のキー入力キャプチャ。他の用途の現在の組み合わせ
/// `others` と重複する入力は invalid（理由付き）になり、
/// 自分の用途の現在の組み合わせは予約から外れる。
pub fn hotkey_from_key_event_for(
    purpose: HotkeyPurpose,
    event: &HotkeyKeyEventLike,
    others: &[(HotkeyPurpose, &str)],
) -> HotkeyCaptureResult {
    capture_hotkey(event, |combo| normalize_hotkey_for(purpose, combo, others))
}

fn capture_hotkey(
    event: &HotkeyKeyEventLike,
    normalize: impl Fn(&str) -> HotkeyValidation,
) -> HotkeyCaptureResult {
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
    match normalize(&parts.join("+")) {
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

/// 3用途の組み合わせを優先順位 summon > fifo > lifo でサニタイズする。
/// 各用途は「内部予約 + 既に確定した上位用途」と重ならない場合だけ
/// 保存値を活かし、壊れている・重複する場合は既定へ倒す。
/// 既定が上位用途と重なる場合は ctrl+alt+… を次点にする
/// （それも重なる場合の最終候補は [`HotkeyPurpose::fallback_candidates`] 参照）。
/// 例: summon='ctrl+shift+KeyF' かつ fifo='ctrl+alt+KeyG' はそのまま残るが、
/// fifo が壊れていれば既定 ctrl+shift+KeyF が summon と重なるため
/// ctrl+alt+KeyF になる。
fn sanitize_hotkey_combo(
    purpose: HotkeyPurpose,
    raw: Option<&str>,
    chosen: &[(HotkeyPurpose, &str)],
) -> String {
    if let Some(raw) = raw {
        if let Ok(value) = normalize_hotkey_for(purpose, raw, chosen) {
            return value;
        }
    }
    for candidate in purpose.fallback_candidates() {
        if normalize_hotkey_for(purpose, candidate, chosen).is_ok() {
            return candidate.to_string();
        }
    }
    // 候補3つに対して他の用途は最大2つなので、ここには来ない
    purpose.default_hotkey().to_string()
}

/// 設定全体をサニタイズする（組み合わせの優先順位・既定への倒し方は
/// [`sanitize_hotkey_combo`]、間隔は [`clamp_double_ctrl_interval`]）。
/// parse / serialize / settings 側の変換で共通に使う。
pub fn sanitize_hotkey_settings(settings: &HotkeySettings) -> HotkeySettings {
    let summon = sanitize_hotkey_combo(HotkeyPurpose::Summon, Some(&settings.summon), &[]);
    let fifo = sanitize_hotkey_combo(
        HotkeyPurpose::Fifo,
        Some(&settings.fifo),
        &[(HotkeyPurpose::Summon, summon.as_str())],
    );
    let lifo = sanitize_hotkey_combo(
        HotkeyPurpose::Lifo,
        Some(&settings.lifo),
        &[
            (HotkeyPurpose::Summon, summon.as_str()),
            (HotkeyPurpose::Fifo, fifo.as_str()),
        ],
    );
    HotkeySettings {
        summon,
        fifo,
        lifo,
        double_ctrl_enabled: settings.double_ctrl_enabled,
        double_ctrl_interval_ms: clamp_double_ctrl_interval(
            settings.double_ctrl_interval_ms as f64,
        ),
    }
}

/// 保存値を読む。壊れた項目だけ既定値へ倒し、
/// 読める項目は活かす（設定全体を失わない）。
/// fifo / lifo が無い旧保存値は既定で読む（summon が既定の
/// FIFO/LIFO開始キーを使っている場合は次点へ倒れる）。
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
    let text_field = |key: &str| {
        record
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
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
    // 文字列でない・欠けている組み合わせは空文字としてサニタイズに倒させる
    sanitize_hotkey_settings(&HotkeySettings {
        summon: text_field("summon"),
        fifo: text_field("fifo"),
        lifo: text_field("lifo"),
        double_ctrl_enabled,
        double_ctrl_interval_ms,
    })
}

/// 保存用にサニタイズして文字列化する。
/// キーの並びは summon, fifo, lifo, doubleCtrlEnabled, doubleCtrlIntervalMs
/// （TS 版の JSON.stringify と同じ）。
pub fn serialize_hotkey_settings(settings: &HotkeySettings) -> String {
    let sanitized = sanitize_hotkey_settings(settings);
    format!(
        "{{\"summon\":{},\"fifo\":{},\"lifo\":{},\"doubleCtrlEnabled\":{},\"doubleCtrlIntervalMs\":{}}}",
        serde_json::to_string(&sanitized.summon).unwrap(),
        serde_json::to_string(&sanitized.fifo).unwrap(),
        serde_json::to_string(&sanitized.lifo).unwrap(),
        sanitized.double_ctrl_enabled,
        sanitized.double_ctrl_interval_ms,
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
            fifo: "ctrl+alt+KeyG".into(),
            lifo: "alt+shift+KeyH".into(),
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
                fifo: HotkeySettings::default().fifo,
                lifo: HotkeySettings::default().lifo,
                double_ctrl_enabled: false,
                double_ctrl_interval_ms: 1000,
            }
        );
    }

    #[test]
    fn serialize_normalizes_first() {
        let serialized = serialize_hotkey_settings(&HotkeySettings {
            summon: "Shift+Control+v".into(),
            fifo: "ctrl+shift+KeyF".into(),
            lifo: "ctrl+shift+KeyL".into(),
            double_ctrl_enabled: true,
            double_ctrl_interval_ms: 430,
        });
        // キーの並びは summon, fifo, lifo, doubleCtrlEnabled, doubleCtrlIntervalMs
        assert_eq!(
            serialized,
            r#"{"summon":"ctrl+shift+KeyV","fifo":"ctrl+shift+KeyF","lifo":"ctrl+shift+KeyL","doubleCtrlEnabled":true,"doubleCtrlIntervalMs":450}"#
        );
    }

    #[test]
    fn normalize_for_purpose_allows_own_default_and_freed_combos() {
        use HotkeyPurpose::{Fifo, Lifo, Summon};
        // 自分の用途の既定は予約から外れる（キャプチャで再入力できる）
        assert_eq!(
            normalize_hotkey_for(Fifo, "ctrl+shift+KeyF", &[(Fifo, "ctrl+shift+KeyF")]).unwrap(),
            "ctrl+shift+KeyF"
        );
        assert_eq!(
            normalize_hotkey_for(Lifo, "ctrl+shift+KeyL", &[]).unwrap(),
            "ctrl+shift+KeyL"
        );
        // FIFOを他へ移せば、空いた ctrl+shift+KeyF を呼び出しに使える
        assert_eq!(
            normalize_hotkey_for(
                Summon,
                "ctrl+shift+KeyF",
                &[(Fifo, "ctrl+alt+KeyG"), (Lifo, "ctrl+shift+KeyL")]
            )
            .unwrap(),
            "ctrl+shift+KeyF"
        );
        // 従来の normalize_hotkey は既定のFIFO/LIFO開始として弾く
        assert!(normalize_hotkey("ctrl+shift+KeyF").is_err());
        assert!(normalize_hotkey("ctrl+shift+KeyL").is_err());
    }

    #[test]
    fn normalize_for_purpose_rejects_internal_and_duplicates_with_usage() {
        use HotkeyPurpose::{Fifo, Lifo, Summon};
        // 内部予約はどの用途でも不可
        for purpose in HotkeyPurpose::ALL {
            for input in [
                "ctrl+shift+KeyX",
                "ctrl+shift+KeyZ",
                "ctrl+KeyV",
                "ctrl+Comma",
                "ctrl+KeyP",
                "ctrl+Space",
                "ctrl+KeyZ",
            ] {
                assert!(
                    normalize_hotkey_for(purpose, input, &[]).is_err(),
                    "{purpose:?} {input}"
                );
            }
        }
        // 他用途の現在の組み合わせと重複不可。理由に用途名が入る
        let reason = normalize_hotkey_for(
            Summon,
            "ctrl+alt+KeyG",
            &[(Fifo, "ctrl+alt+KeyG"), (Lifo, "ctrl+shift+KeyL")],
        )
        .unwrap_err();
        assert!(reason.contains("FIFO開始"), "{reason}");
        assert!(reason.contains("呼び出しキーにできません"), "{reason}");
        let reason = normalize_hotkey_for(
            Fifo,
            "ctrl+shift+KeyV",
            &[(Summon, "ctrl+shift+KeyV"), (Lifo, "ctrl+shift+KeyL")],
        )
        .unwrap_err();
        assert!(reason.contains("呼び出し"), "{reason}");
        assert!(reason.contains("FIFO開始キーにできません"), "{reason}");
        let reason = normalize_hotkey_for(
            Lifo,
            "ctrl+alt+KeyG",
            &[(Summon, "ctrl+shift+KeyV"), (Fifo, "ctrl+alt+KeyG")],
        )
        .unwrap_err();
        assert!(reason.contains("FIFO開始"), "{reason}");
        assert!(reason.contains("LIFO開始キーにできません"), "{reason}");
        // 他用途の表記ゆれも正規化して比べる
        assert!(normalize_hotkey_for(
            Summon,
            "ctrl+alt+KeyG",
            &[(Fifo, "Alt+Control+g")]
        )
        .is_err());
    }

    #[test]
    fn normalize_for_purpose_same_rules_as_summon() {
        use HotkeyPurpose::{Fifo, Lifo};
        // 修飾2つ以上（Shift以外1つ+F1〜F12は可）、主キーは許可リストのみ
        assert_eq!(normalize_hotkey_for(Fifo, "ctrl+F9", &[]).unwrap(), "ctrl+F9");
        assert_eq!(
            normalize_hotkey_for(Lifo, "alt+shift+KeyH", &[]).unwrap(),
            "alt+shift+KeyH"
        );
        for input in ["KeyF", "shift+KeyF", "ctrl+KeyF", "ctrl+shift+Enter"] {
            assert!(normalize_hotkey_for(Fifo, input, &[]).is_err(), "{input}");
            assert!(normalize_hotkey_for(Lifo, input, &[]).is_err(), "{input}");
        }
    }

    #[test]
    fn normalize_with_custom_reserved() {
        // 予約を差し替えられる: 空なら ctrl+shift+KeyF も通る
        assert_eq!(
            normalize_hotkey_with_reserved("ctrl+shift+KeyF", &[]).unwrap(),
            "ctrl+shift+KeyF"
        );
        let reason =
            normalize_hotkey_with_reserved("ctrl+alt+KeyG", &[("ctrl+alt+KeyG", "FIFO開始")])
                .unwrap_err();
        assert!(reason.contains("FIFO開始"), "{reason}");
    }

    #[test]
    fn capture_for_purpose_excludes_own_and_rejects_others() {
        use HotkeyPurpose::{Fifo, Summon};
        let mut e = event("KeyF", "F");
        e.ctrl_key = true;
        e.shift_key = true;
        // FIFOキャプチャでは自分の既定を再入力できる
        assert_eq!(
            hotkey_from_key_event_for(
                Fifo,
                &e,
                &[(Summon, "ctrl+shift+KeyV"), (Fifo, "ctrl+shift+KeyF")]
            ),
            HotkeyCaptureResult::Captured("ctrl+shift+KeyF".into())
        );
        // 呼び出しキャプチャでは現在のFIFOと重複して invalid
        match hotkey_from_key_event_for(
            Summon,
            &e,
            &[(Fifo, "ctrl+shift+KeyF"), (HotkeyPurpose::Lifo, "ctrl+shift+KeyL")],
        ) {
            HotkeyCaptureResult::Invalid(reason) => {
                assert!(reason.contains("FIFO開始"), "{reason}")
            }
            other => panic!("invalid のはず: {other:?}"),
        }
    }

    #[test]
    fn parse_old_format_without_fifo_lifo_uses_defaults() {
        let parsed = parse_hotkey_settings(Some(
            r#"{"summon":"ctrl+alt+KeyB","doubleCtrlEnabled":false,"doubleCtrlIntervalMs":600}"#,
        ));
        assert_eq!(parsed.summon, "ctrl+alt+KeyB");
        assert_eq!(parsed.fifo, "ctrl+shift+KeyF");
        assert_eq!(parsed.lifo, "ctrl+shift+KeyL");
        assert!(!parsed.double_ctrl_enabled);
        assert_eq!(parsed.double_ctrl_interval_ms, 600);
        // serde 直接読みでも旧形式は既定で読める
        let parsed: HotkeySettings =
            serde_json::from_str(r#"{"summon":"ctrl+alt+KeyB","doubleCtrlEnabled":true,"doubleCtrlIntervalMs":400}"#)
                .unwrap();
        assert_eq!(parsed.fifo, "ctrl+shift+KeyF");
        assert_eq!(parsed.lifo, "ctrl+shift+KeyL");
    }

    #[test]
    fn parse_keeps_summon_on_fifo_default_when_fifo_moved() {
        // summon が FIFO既定を使い、fifo は他へ移っている保存値はそのまま読める
        let parsed = parse_hotkey_settings(Some(
            r#"{"summon":"ctrl+shift+KeyF","fifo":"ctrl+alt+KeyG","lifo":"ctrl+shift+KeyL"}"#,
        ));
        assert_eq!(parsed.summon, "ctrl+shift+KeyF");
        assert_eq!(parsed.fifo, "ctrl+alt+KeyG");
        assert_eq!(parsed.lifo, "ctrl+shift+KeyL");
    }

    #[test]
    fn parse_sanitize_priority_summon_fifo_lifo() {
        // 全部同じ組み合わせ: summon が勝ち、fifo/lifo は既定へ
        let parsed = parse_hotkey_settings(Some(
            r#"{"summon":"ctrl+alt+KeyG","fifo":"ctrl+alt+KeyG","lifo":"ctrl+alt+KeyG"}"#,
        ));
        assert_eq!(parsed.summon, "ctrl+alt+KeyG");
        assert_eq!(parsed.fifo, "ctrl+shift+KeyF");
        assert_eq!(parsed.lifo, "ctrl+shift+KeyL");
        // fifo と lifo が重複: fifo が勝ち、lifo は既定へ
        let parsed = parse_hotkey_settings(Some(
            r#"{"summon":"ctrl+shift+KeyV","fifo":"ctrl+alt+KeyG","lifo":"ctrl+alt+KeyG"}"#,
        ));
        assert_eq!(parsed.fifo, "ctrl+alt+KeyG");
        assert_eq!(parsed.lifo, "ctrl+shift+KeyL");
        // 壊れた項目は既定へ。読める項目は活かす
        let parsed = parse_hotkey_settings(Some(
            r#"{"summon":"ctrl+alt+KeyB","fifo":"ctrl+shift+KeyX","lifo":42}"#,
        ));
        assert_eq!(parsed.summon, "ctrl+alt+KeyB");
        assert_eq!(parsed.fifo, "ctrl+shift+KeyF");
        assert_eq!(parsed.lifo, "ctrl+shift+KeyL");
    }

    #[test]
    fn parse_fallback_when_default_taken_by_higher_priority() {
        // summon が FIFO既定を使い、fifo が壊れている → fifo は ctrl+alt+KeyF
        let parsed = parse_hotkey_settings(Some(
            r#"{"summon":"ctrl+shift+KeyF","fifo":"broken","lifo":"ctrl+shift+KeyL"}"#,
        ));
        assert_eq!(parsed.summon, "ctrl+shift+KeyF");
        assert_eq!(parsed.fifo, "ctrl+alt+KeyF");
        // 旧形式で summon が LIFO既定 → lifo は ctrl+alt+KeyL
        let parsed = parse_hotkey_settings(Some(r#"{"summon":"ctrl+shift+KeyL"}"#));
        assert_eq!(parsed.summon, "ctrl+shift+KeyL");
        assert_eq!(parsed.fifo, "ctrl+shift+KeyF");
        assert_eq!(parsed.lifo, "ctrl+alt+KeyL");
        // fifo が LIFO既定を使い、lifo が壊れている → lifo は ctrl+alt+KeyL
        let parsed = parse_hotkey_settings(Some(
            r#"{"summon":"ctrl+shift+KeyV","fifo":"ctrl+shift+KeyL","lifo":"ctrl+KeyL"}"#,
        ));
        assert_eq!(parsed.fifo, "ctrl+shift+KeyL");
        assert_eq!(parsed.lifo, "ctrl+alt+KeyL");
        // summon が壊れていて fifo が summon既定を使っている:
        // summon は既定へ倒れ（優先）、fifo は既定へ倒れる
        let parsed = parse_hotkey_settings(Some(
            r#"{"summon":"broken","fifo":"ctrl+shift+KeyV","lifo":"ctrl+shift+KeyL"}"#,
        ));
        assert_eq!(parsed.summon, "ctrl+shift+KeyV");
        assert_eq!(parsed.fifo, "ctrl+shift+KeyF");
        // 既定も次点も塞がれている場合は最終候補まで倒れて重複しない
        let parsed = parse_hotkey_settings(Some(
            r#"{"summon":"ctrl+shift+KeyL","fifo":"ctrl+alt+KeyL","lifo":"broken"}"#,
        ));
        assert_eq!(parsed.lifo, "alt+shift+KeyL");
    }

    #[test]
    fn serialize_sanitizes_duplicates_and_broken() {
        let serialized = serialize_hotkey_settings(&HotkeySettings {
            summon: "ctrl+shift+KeyF".into(),
            fifo: "ctrl+shift+KeyF".into(), // summon と重複 → 次点
            lifo: "ctrl+shift+KeyX".into(), // 内部予約 → 既定
            double_ctrl_enabled: true,
            double_ctrl_interval_ms: 400,
        });
        assert_eq!(
            serialized,
            r#"{"summon":"ctrl+shift+KeyF","fifo":"ctrl+alt+KeyF","lifo":"ctrl+shift+KeyL","doubleCtrlEnabled":true,"doubleCtrlIntervalMs":400}"#
        );
        // serialize → parse で安定する
        assert_eq!(
            serialize_hotkey_settings(&parse_hotkey_settings(Some(&serialized))),
            serialized
        );
    }
}

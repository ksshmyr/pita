//! 設定の単一ファイル保存（`%APPDATA%\com.ksshmyr.pita\settings.json`）。
//!
//! 以前はシェル設定がレジストリ（HKCU\Software\pita-native-win32）、
//! core 側（ホットキー・アプリ除外・ヒント）が未接続の JSON 表現、
//! CLI の一時停止がサイドカーファイル（cli-state.json）に分かれていた。
//! ここで単一の `settings.json` に統合する。履歴そのものは保存しない
//! （storage の DPAPI ファイルが担当）。
//!
//! # ファイル形式（version 1）
//!
//! ```json
//! {
//!   "version": 1,
//!   "paused": false,
//!   "autoPaste": true,
//!   "displayPosition": "cursor",
//!   "hotkey": { "summon": "ctrl+shift+KeyV", "fifo": "ctrl+shift+KeyF",
//!               "lifo": "ctrl+shift+KeyL", "doubleCtrlEnabled": true,
//!               "doubleCtrlIntervalMs": 400 },
//!   "exclude": { "patternMode": "plain", "patterns": ["..."],
//!                "appRules": [{ "id": "shell-0", "kind": "app",
//!                               "pattern": "KeePass.exe" }] },
//!   "sortMode": "recent",
//!   "theme": "system",
//!   "hints": { "seen": ["first"], "useCount": 0 }
//! }
//! ```
//!
//! - `hotkey` は core::hotkey::HotkeySettings と同一形（正規形文字列）。
//!   読み書きとも core の検証・丸め（normalize_hotkey /
//!   clamp_double_ctrl_interval）を通す。
//! - `exclude.appRules` は core::app_exclude::AppExcludeRule と同一形。
//!   シェル側の複数行テキスト（`app:KeePass.exe` / `title:銀行`）とは
//!   [`parse_app_exclude_text`] / [`format_app_exclude_text`] で相互変換する。
//! - `hints.seen` は core::hint の既読文脈（"first"/"fifo"/"snippets"）。
//!   `useCount` は初回ヒントの使用回数上限（FIRST_HINT_USE_LIMIT）判定用。
//! - `theme` は "system"（既定、OS追従）/ "light" / "dark"。
//!   Tauri 版は OS 追従のみだったが、native 版は手動固定もできる。
//!   キーが無い旧ファイルは system として読む（後方互換）。
//! - `paused` が GUI と CLI の pause/resume で共有する唯一の真実。
//!   常駐 GUI は設定ファイルを定期再読込して CLI の変更を取り込む。
//!
//! # 読み込みの規則
//!
//! - 壊れた項目だけ既定値へ倒し、読める項目は活かす（core と同じ方針）。
//!   ファイル全体が JSON として壊れている場合は上書きせず、
//!   レジストリ移行値（あれば）か既定値で起動する。
//! - ファイルが無い場合だけ旧レジストリ設定を読み、あれば
//!   settings.json へ書き出して移行する（レジストリは消さない。
//!   旧バイナリへ戻したときの保険。ただし settings.json がある限り
//!   レジストリは読まれないので、移行後に旧版で変えた設定は戻らない）。
//! - 保存は一時ファイル + rename の原子置換。既存ファイルの未知キー
//!   （将来の項目・他ツールが書いた項目）は保存時に保持する。
//!   既存ファイルが壊れている場合は `settings.json.corrupt.bak` へ
//!   退避してから書く（退避に失敗したら書かない）。
//!
//! # 自動起動
//!
//! Windows 標準の Run キー（HKCU\...\CurrentVersion\Run）に
//! `"exe" --autostart` を登録する。これは OS の仕組みなので
//! settings.json には入れない。現行 Tauri 版と同じ引数規約で、
//! 自動起動時はウィンドウを出さず常駐だけする。
//!
//! 自動起動は既定で有効。インストーラーが無い native版は初回起動時に
//! [`ensure_autostart_default`] が登録する。Tauri版インストーラー
//! （NSIS hooks / MSI fragment）と同じ「既定を適用済み」マーカー
//! （HKCU\Software\ksshmyr\pita の AutostartConfigured）を使い、
//! 設定でオフにした選択は再起動・アップグレードでも守る。
//! タスクマネージャーで無効化された状態（StartupApproved）も
//! 有効判定に含める（Tauri版プラグインと同じ判定）。
//!
//! # モジュール配置について
//!
//! lib 側モジュール（`crate::settings`）として GUI・CLI の両方から使う。
//! Windows 依存部分は `cfg(windows)` に閉じ、純粋部分（JSON 変換・
//! ファイル入出力）は Linux でもコンパイル・テストできる。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::core::app_exclude::{AppExcludeKind, AppExcludeRule};
use crate::core::exclude::PatternMode;
use crate::core::hint::{self, HintContext};
use crate::core::hotkey as core_hotkey;
use crate::storage;

/// ホットキーの用途（呼び出し/FIFO開始/LIFO開始）。core と共通。
pub use crate::core::hotkey::HotkeyPurpose;

pub const AUTOSTART_ARG: &str = "--autostart";

/// 設定ファイル名。置き場所は履歴と同じ `%APPDATA%\com.ksshmyr.pita\`。
pub const SETTINGS_FILE_NAME: &str = "settings.json";
pub const SETTINGS_VERSION: u64 = 1;

// RegisterHotKey の HOT_KEY_MODIFIERS ビット（ALT=1, CTRL=2, SHIFT=4, WIN=8）
const MOD_ALT: u32 = 0x0001;
const MOD_CTRL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;
const MOD_ALL: u32 = MOD_ALT | MOD_CTRL | MOD_SHIFT | MOD_WIN;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DisplayPosition {
    Cursor,
    Center,
    Previous,
}

impl DisplayPosition {
    pub fn label(self) -> &'static str {
        match self {
            DisplayPosition::Cursor => "カーソル近く",
            DisplayPosition::Center => "画面中央",
            DisplayPosition::Previous => "前回位置",
        }
    }
    pub fn cycle(self) -> Self {
        match self {
            DisplayPosition::Cursor => DisplayPosition::Center,
            DisplayPosition::Center => DisplayPosition::Previous,
            DisplayPosition::Previous => DisplayPosition::Cursor,
        }
    }
    /// settings.json での表現。
    pub fn as_str(self) -> &'static str {
        match self {
            DisplayPosition::Cursor => "cursor",
            DisplayPosition::Center => "center",
            DisplayPosition::Previous => "previous",
        }
    }
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "cursor" => Some(DisplayPosition::Cursor),
            "center" => Some(DisplayPosition::Center),
            "previous" => Some(DisplayPosition::Previous),
            _ => None,
        }
    }
    fn from_dword(v: u32) -> Self {
        match v {
            1 => DisplayPosition::Center,
            2 => DisplayPosition::Previous,
            _ => DisplayPosition::Cursor,
        }
    }
}

/// 配色の選択。既定は OS 追従（Tauri 版の prefers-color-scheme と同じ）。
/// 手動固定は native 版の追加で、settings.json の `theme` に保存する。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "OSに合わせる",
            ThemeMode::Light => "ライト",
            ThemeMode::Dark => "ダーク",
        }
    }
    pub fn cycle(self) -> Self {
        match self {
            ThemeMode::System => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
            ThemeMode::Dark => ThemeMode::System,
        }
    }
    /// settings.json での表現。
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        }
    }
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "system" => Some(ThemeMode::System),
            "light" => Some(ThemeMode::Light),
            "dark" => Some(ThemeMode::Dark),
            _ => None,
        }
    }
}

/// ホットキーの組み合わせ（修飾ビット + VK）。呼び出し・FIFO開始・
/// LIFO開始の3用途で共用する汎用コンボ。既定は用途ごとに
/// Ctrl+Shift+V / Ctrl+Shift+F / Ctrl+Shift+L。
/// mods は RegisterHotKey の HOT_KEY_MODIFIERS ビット（ALT=1, CTRL=2, SHIFT=4, WIN=8）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SummonHotkey {
    pub mods: u32,
    pub vk: u32,
}

impl Default for SummonHotkey {
    fn default() -> Self {
        Self::default_for(HotkeyPurpose::Summon)
    }
}

impl SummonHotkey {
    /// 用途ごとの既定の組み合わせ。
    pub fn default_for(purpose: HotkeyPurpose) -> Self {
        let vk = match purpose {
            HotkeyPurpose::Summon => 0x56, // V
            HotkeyPurpose::Fifo => 0x46,   // F
            HotkeyPurpose::Lifo => 0x4C,   // L
        };
        Self {
            mods: MOD_CTRL | MOD_SHIFT,
            vk,
        }
    }

    pub fn label(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.mods & MOD_CTRL != 0 {
            parts.push("Ctrl");
        }
        if self.mods & MOD_ALT != 0 {
            parts.push("Alt");
        }
        if self.mods & MOD_SHIFT != 0 {
            parts.push("Shift");
        }
        if self.mods & MOD_WIN != 0 {
            parts.push("Win");
        }
        let key = vk_label(self.vk);
        if parts.is_empty() {
            key
        } else {
            format!("{}+{}", parts.join("+"), key)
        }
    }

    /// 用途 `purpose` のキーとして検証する。規則は全用途共通
    /// （src/lib/hotkey.ts / core::hotkey と同じ）:
    /// 修飾2つ以上（Shift以外1つ＋F1〜F12は可）、主キーは許可リストのみ、
    /// pita 内部キーと衝突しない。他の用途の現在の組み合わせ `others`
    /// （用途, 組み合わせ）とも重複できない。自分の用途の項目は無視するので、
    /// キャプチャで現在と同じ組み合わせを再入力しても弾かれない。
    pub fn validate_for(
        &self,
        purpose: HotkeyPurpose,
        others: &[(HotkeyPurpose, SummonHotkey)],
    ) -> Result<(), String> {
        if self.mods & !MOD_ALL != 0 || !vk_allowed(self.vk) {
            return Err(format!("このキーは{}キーに使えません", purpose.label()));
        }
        // 内部キー: Ctrl+Shift+X/Z, Ctrl+V/,/P/Space/Z
        // （FIFO/LIFO開始の既定 Ctrl+Shift+F/L は用途の組み合わせなので含めない）
        let ctrl_shift = MOD_CTRL | MOD_SHIFT;
        let internal_reserved = (self.mods == ctrl_shift && matches!(self.vk, 0x58 | 0x5A))
            || (self.mods == MOD_CTRL && matches!(self.vk, 0x56 | 0xBC | 0x50 | 0x20 | 0x5A));
        if internal_reserved {
            return Err(format!(
                "pita内部で使っているキーのため、{}キーにできません",
                purpose.label()
            ));
        }
        // 他用途との重複（修飾不足より先に判定し、理由を具体的に出す）
        for (other_purpose, other) in others {
            if *other_purpose != purpose && other == self {
                return Err(format!(
                    "{} は「{}」で使っているため、{}キーにできません",
                    self.label(),
                    other_purpose.label(),
                    purpose.label()
                ));
            }
        }
        let count = [MOD_CTRL, MOD_ALT, MOD_SHIFT, MOD_WIN]
            .iter()
            .filter(|m| self.mods & **m != 0)
            .count();
        let is_fkey = (0x70..=0x7B).contains(&self.vk); // F1..F12
        let single_non_shift = count == 1 && self.mods & MOD_SHIFT == 0;
        if count < 2 && !(single_non_shift && is_fkey) {
            return Err(
                "修飾キーを2つ以上組み合わせてください（F1〜F12 のときだけ1つでも可）"
                    .to_string(),
            );
        }
        Ok(())
    }

    /// 呼び出しキーとして検証する（従来動作。FIFO/LIFO開始は既定の
    /// Ctrl+Shift+F/L にある前提で重複を弾く）。
    /// 現在の FIFO/LIFO 設定を踏まえる場合は [`SummonHotkey::validate_for`]。
    pub fn validate(&self) -> Result<(), &'static str> {
        // 従来の静的メッセージへ戻す（理由の文面は用途別版と同趣旨）
        match self.validate_for(
            HotkeyPurpose::Summon,
            &[
                (HotkeyPurpose::Fifo, Self::default_for(HotkeyPurpose::Fifo)),
                (HotkeyPurpose::Lifo, Self::default_for(HotkeyPurpose::Lifo)),
            ],
        ) {
            Ok(()) => Ok(()),
            Err(reason) if reason.starts_with("このキーは") => {
                Err("このキーは呼び出しキーに使えません")
            }
            Err(reason) if reason.starts_with("修飾キーを") => {
                Err("修飾キーを2つ以上組み合わせてください（F1〜F12 のときだけ1つでも可）")
            }
            Err(_) => Err("pita内部で使っているキーのため、呼び出しキーにできません"),
        }
    }

    /// core の正規形の構文だけを作る（検証はしない）。
    /// 未知の修飾ビット・許可外 VK は None。
    fn core_string_syntax(&self) -> Option<String> {
        if self.mods & !MOD_ALL != 0 {
            return None;
        }
        let code = vk_to_code(self.vk)?;
        let mut parts: Vec<&str> = Vec::new();
        if self.mods & MOD_CTRL != 0 {
            parts.push("ctrl");
        }
        if self.mods & MOD_ALT != 0 {
            parts.push("alt");
        }
        if self.mods & MOD_SHIFT != 0 {
            parts.push("shift");
        }
        if self.mods & MOD_WIN != 0 {
            parts.push("super");
        }
        parts.push(code);
        Some(parts.join("+"))
    }

    /// 用途 `purpose` のキーとして core の正規形（例: "ctrl+shift+KeyV"）へ
    /// 変換する。他の用途の現在の組み合わせ `others` と重複する場合や
    /// 検証に通らない場合は None。
    ///
    /// 注意: 記号キーの VK（VK_OEM_*）と物理キー位置（code 名）の対応は
    /// US 配列基準。シェルの登録は VK のままなので動作は変わらないが、
    /// Tauri 版が保存した code 名を日本語配列で読むと、記号キーだけ
    /// 位置がずれる可能性がある（文字・数字・Fキー等は一致する）。
    pub fn to_core_string_for(
        &self,
        purpose: HotkeyPurpose,
        others: &[(HotkeyPurpose, SummonHotkey)],
    ) -> Option<String> {
        let combo = self.core_string_syntax()?;
        let others: Vec<(HotkeyPurpose, String)> = others
            .iter()
            .filter_map(|(other_purpose, other)| {
                other
                    .core_string_syntax()
                    .map(|syntax| (*other_purpose, syntax))
            })
            .collect();
        let others_ref: Vec<(HotkeyPurpose, &str)> = others
            .iter()
            .map(|(other_purpose, syntax)| (*other_purpose, syntax.as_str()))
            .collect();
        core_hotkey::normalize_hotkey_for(purpose, &combo, &others_ref).ok()
    }

    /// 呼び出しキーとして core の正規形へ変換する（従来動作。
    /// FIFO/LIFO開始の既定と重なる組み合わせは None）。
    pub fn to_core_string(&self) -> Option<String> {
        self.to_core_string_for(
            HotkeyPurpose::Summon,
            &[
                (HotkeyPurpose::Fifo, Self::default_for(HotkeyPurpose::Fifo)),
                (HotkeyPurpose::Lifo, Self::default_for(HotkeyPurpose::Lifo)),
            ],
        )
    }

    /// core の正規形（表記ゆれも可）から用途 `purpose` のキーとして変換する。
    /// 他の用途の現在の組み合わせ `others` と重複する場合や
    /// 検証に通らない場合は None。
    pub fn from_core_str_for(
        value: &str,
        purpose: HotkeyPurpose,
        others: &[(HotkeyPurpose, SummonHotkey)],
    ) -> Option<Self> {
        let others_core: Vec<(HotkeyPurpose, String)> = others
            .iter()
            .filter_map(|(other_purpose, other)| {
                other
                    .core_string_syntax()
                    .map(|syntax| (*other_purpose, syntax))
            })
            .collect();
        let others_ref: Vec<(HotkeyPurpose, &str)> = others_core
            .iter()
            .map(|(other_purpose, syntax)| (*other_purpose, syntax.as_str()))
            .collect();
        let normalized = core_hotkey::normalize_hotkey_for(purpose, value, &others_ref).ok()?;
        let mut mods = 0u32;
        let mut vk = None;
        for token in normalized.split('+') {
            match token {
                "ctrl" => mods |= MOD_CTRL,
                "alt" => mods |= MOD_ALT,
                "shift" => mods |= MOD_SHIFT,
                "super" => mods |= MOD_WIN,
                code => vk = code_to_vk(code),
            }
        }
        let candidate = SummonHotkey { mods, vk: vk? };
        candidate.validate_for(purpose, others).ok()?;
        Some(candidate)
    }

    /// core の正規形（表記ゆれも可）から呼び出しキーとして変換する
    /// （従来動作。FIFO/LIFO開始の既定と重なる組み合わせは None）。
    pub fn from_core_str(value: &str) -> Option<Self> {
        Self::from_core_str_for(
            value,
            HotkeyPurpose::Summon,
            &[
                (HotkeyPurpose::Fifo, Self::default_for(HotkeyPurpose::Fifo)),
                (HotkeyPurpose::Lifo, Self::default_for(HotkeyPurpose::Lifo)),
            ],
        )
    }
}

fn vk_allowed(vk: u32) -> bool {
    vk_to_code(vk).is_some()
}

/// VK コード → 物理キー位置（KeyboardEvent.code）名。許可リストそのもの。
fn vk_to_code(vk: u32) -> Option<&'static str> {
    // A-Z / 0-9 / F1-F12 は名前を静的に引くため表で持つ
    const LETTERS: [&str; 26] = [
        "KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK",
        "KeyL", "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV",
        "KeyW", "KeyX", "KeyY", "KeyZ",
    ];
    const DIGITS: [&str; 10] = [
        "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8",
        "Digit9",
    ];
    const FKEYS: [&str; 12] = [
        "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
    ];
    Some(match vk {
        0x41..=0x5A => LETTERS[(vk - 0x41) as usize],
        0x30..=0x39 => DIGITS[(vk - 0x30) as usize],
        0x70..=0x7B => FKEYS[(vk - 0x70) as usize],
        0x20 => "Space",
        0xBC => "Comma",
        0xBE => "Period",
        0xBF => "Slash",
        0xBA => "Semicolon",
        0xDE => "Quote",
        0xDB => "BracketLeft",
        0xDD => "BracketRight",
        0xBD => "Minus",
        0xBB => "Equal",
        0xDC => "Backslash",
        0xC0 => "Backquote",
        0x25 => "ArrowLeft",
        0x26 => "ArrowUp",
        0x27 => "ArrowRight",
        0x28 => "ArrowDown",
        0x24 => "Home",
        0x23 => "End",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x2D => "Insert",
        0x2E => "Delete",
        _ => return None,
    })
}

fn code_to_vk(code: &str) -> Option<u32> {
    if let Some(rest) = code.strip_prefix("Key") {
        let mut chars = rest.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_uppercase() {
                return Some(c as u32);
            }
        }
        return None;
    }
    if let Some(rest) = code.strip_prefix("Digit") {
        let mut chars = rest.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_digit() {
                return Some(c as u32);
            }
        }
        return None;
    }
    if let Some(n) = code
        .strip_prefix('F')
        .and_then(|rest| rest.parse::<u32>().ok())
    {
        if (1..=12).contains(&n) {
            return Some(0x70 + n - 1);
        }
        return None;
    }
    Some(match code {
        "Space" => 0x20,
        "Comma" => 0xBC,
        "Period" => 0xBE,
        "Slash" => 0xBF,
        "Semicolon" => 0xBA,
        "Quote" => 0xDE,
        "BracketLeft" => 0xDB,
        "BracketRight" => 0xDD,
        "Minus" => 0xBD,
        "Equal" => 0xBB,
        "Backslash" => 0xDC,
        "Backquote" => 0xC0,
        "ArrowLeft" => 0x25,
        "ArrowUp" => 0x26,
        "ArrowRight" => 0x27,
        "ArrowDown" => 0x28,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "Insert" => 0x2D,
        "Delete" => 0x2E,
        _ => return None,
    })
}

pub fn vk_label(vk: u32) -> String {
    match vk {
        0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x70..=0x7B => format!("F{}", vk - 0x70 + 1),
        0x20 => "Space".into(),
        0xBC => ",".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xBA => ";".into(),
        0xDE => "'".into(),
        0xDB => "[".into(),
        0xDD => "]".into(),
        0xBD => "-".into(),
        0xBB => "=".into(),
        0xDC => "\\".into(),
        0xC0 => "`".into(),
        0x25 => "←".into(),
        0x26 => "↑".into(),
        0x27 => "→".into(),
        0x28 => "↓".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        _ => format!("VK{vk:02X}"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub paused: bool,
    pub auto_paste: bool,
    pub display_position: DisplayPosition,
    pub double_ctrl_enabled: bool,
    pub double_ctrl_interval_ms: u64,
    /// 呼び出しキー（既定 Ctrl+Shift+V、OS登録する）。
    pub summon: SummonHotkey,
    /// FIFO開始キー（既定 Ctrl+Shift+F、ウィンドウ内ショートカット）。
    pub fifo: SummonHotkey,
    /// LIFO開始キー（既定 Ctrl+Shift+L、ウィンドウ内ショートカット）。
    pub lifo: SummonHotkey,
    /// 除外パターンの解釈。true=そのままの文字（平文部分一致、既定）、
    /// false=正規表現。アプリ除外と共有する（現行仕様）。
    pub pattern_plain: bool,
    /// 除外する文字列（1行1つ）。
    pub exclude_patterns: String,
    /// 除外するアプリ/ウィンドウ（1行1つ、`app:KeePass.exe` / `title:銀行`）。
    pub app_exclude_rules: String,
    pub sort_mode_dword: u32,
    /// 既読のヒント文脈（core::hint）。settings.json の `hints.seen`。
    pub seen_hints: HashSet<HintContext>,
    /// 呼び出し回数。初回ヒントの使用回数上限判定用（`hints.useCount`）。
    pub hint_use_count: u32,
    /// 自動更新。true なら新版を裏でダウンロード・検証して適用待ちにし、
    /// 適用（置き換え・再起動）はユーザーの確認後だけ行う。既定オン。
    pub auto_update: bool,
    /// 配色。既定は OS 追従。settings.json の `theme`。
    pub theme: ThemeMode,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            paused: false,
            auto_paste: true,
            display_position: DisplayPosition::Cursor,
            double_ctrl_enabled: true,
            double_ctrl_interval_ms: 400,
            summon: SummonHotkey::default(),
            fifo: SummonHotkey::default_for(HotkeyPurpose::Fifo),
            lifo: SummonHotkey::default_for(HotkeyPurpose::Lifo),
            pattern_plain: true,
            exclude_patterns: String::new(),
            app_exclude_rules: String::new(),
            sort_mode_dword: 0,
            seen_hints: HashSet::new(),
            hint_use_count: 0,
            auto_update: true,
            theme: ThemeMode::System,
        }
    }
}

impl Settings {
    // ---- core 表現への変換 ----

    /// 用途に対応するホットキーの組み合わせ。
    pub fn hotkey_for(&self, purpose: HotkeyPurpose) -> SummonHotkey {
        match purpose {
            HotkeyPurpose::Summon => self.summon,
            HotkeyPurpose::Fifo => self.fifo,
            HotkeyPurpose::Lifo => self.lifo,
        }
    }

    pub fn set_hotkey_for(&mut self, purpose: HotkeyPurpose, combo: SummonHotkey) {
        match purpose {
            HotkeyPurpose::Summon => self.summon = combo,
            HotkeyPurpose::Fifo => self.fifo = combo,
            HotkeyPurpose::Lifo => self.lifo = combo,
        }
    }

    /// 用途 `purpose` 以外の2用途の現在の組み合わせ（重複判定用）。
    pub fn other_hotkeys(
        &self,
        purpose: HotkeyPurpose,
    ) -> [(HotkeyPurpose, SummonHotkey); 2] {
        let mut others = [(HotkeyPurpose::Summon, self.summon); 2];
        let mut index = 0;
        for other in HotkeyPurpose::ALL {
            if other != purpose {
                others[index] = (other, self.hotkey_for(other));
                index += 1;
            }
        }
        others
    }

    /// core::hotkey::HotkeySettings 形。検証に通らない・重複する組み合わせと
    /// 範囲外の間隔は core の規則（優先順位 summon > fifo > lifo）で
    /// 既定値・次点・丸めへ倒す。
    pub fn hotkey_settings(&self) -> core_hotkey::HotkeySettings {
        core_hotkey::sanitize_hotkey_settings(&core_hotkey::HotkeySettings {
            summon: self.summon.core_string_syntax().unwrap_or_default(),
            fifo: self.fifo.core_string_syntax().unwrap_or_default(),
            lifo: self.lifo.core_string_syntax().unwrap_or_default(),
            double_ctrl_enabled: self.double_ctrl_enabled,
            double_ctrl_interval_ms: self
                .double_ctrl_interval_ms
                .min(u32::MAX as u64) as u32,
        })
    }

    pub fn pattern_mode(&self) -> PatternMode {
        if self.pattern_plain {
            PatternMode::Plain
        } else {
            PatternMode::Regex
        }
    }

    /// 除外文字列パターンの一覧（複数行テキストの各行。空行もそのまま）。
    pub fn exclude_pattern_list(&self) -> Vec<String> {
        self.exclude_patterns.lines().map(str::to_string).collect()
    }

    /// アプリ除外ルールの一覧（core::app_exclude 形）。
    pub fn app_exclude_rule_list(&self) -> Vec<AppExcludeRule> {
        parse_app_exclude_text(&self.app_exclude_rules)
    }

    pub fn mark_hint_seen(&mut self, context: HintContext) {
        self.seen_hints = hint::mark_hint_seen(&self.seen_hints, context);
    }

    pub fn should_show_hint(&self, context: HintContext) -> bool {
        hint::should_show_hint(context, &self.seen_hints, self.hint_use_count)
    }

    // ---- JSON 変換（純粋部分） ----

    pub fn to_json_value(&self) -> Value {
        let hotkey = self.hotkey_settings();
        let seen: Vec<&str> = hint::HINT_CONTEXTS
            .iter()
            .filter(|context| self.seen_hints.contains(context))
            .map(|context| context.as_str())
            .collect();
        json!({
            "version": SETTINGS_VERSION,
            "paused": self.paused,
            "autoPaste": self.auto_paste,
            "displayPosition": self.display_position.as_str(),
            "hotkey": {
                "summon": hotkey.summon,
                "fifo": hotkey.fifo,
                "lifo": hotkey.lifo,
                "doubleCtrlEnabled": hotkey.double_ctrl_enabled,
                "doubleCtrlIntervalMs": hotkey.double_ctrl_interval_ms,
            },
            "exclude": {
                "patternMode": if self.pattern_plain { "plain" } else { "regex" },
                "patterns": self.exclude_pattern_list(),
                "appRules": self.app_exclude_rule_list(),
            },
            "sortMode": sort_mode_str(self.sort_mode_dword),
            "autoUpdate": self.auto_update,
            "theme": self.theme.as_str(),
            "hints": {
                "seen": seen,
                "useCount": self.hint_use_count,
            },
        })
    }

    pub fn to_json_string(&self) -> String {
        // 人が開いて直せるよう整形する。Value の構築は常に成功する
        serde_json::to_string_pretty(&self.to_json_value()).unwrap_or_else(|_| "{}".to_string())
    }

    /// JSON 文字列から読む。全体が壊れている・オブジェクトでない場合だけ Err。
    /// 項目単位の壊れは既定値へ倒す。
    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let value: Value =
            serde_json::from_str(raw).map_err(|e| format!("設定JSONを読めません: {e}"))?;
        if !value.is_object() {
            return Err("設定JSONがオブジェクトではありません".to_string());
        }
        Ok(Self::from_json_value(&value))
    }

    pub fn from_json_value(value: &Value) -> Self {
        let mut s = Settings::default();
        let Some(record) = value.as_object() else {
            return s;
        };
        if let Some(v) = record.get("paused").and_then(Value::as_bool) {
            s.paused = v;
        }
        if let Some(v) = record.get("autoPaste").and_then(Value::as_bool) {
            s.auto_paste = v;
        }
        if let Some(v) = record.get("autoUpdate").and_then(Value::as_bool) {
            s.auto_update = v;
        }
        // theme: キーが無い旧ファイル・未知の値は既定（OS追従）のまま
        if let Some(theme) = record
            .get("theme")
            .and_then(Value::as_str)
            .and_then(ThemeMode::from_str)
        {
            s.theme = theme;
        }
        match record.get("displayPosition") {
            Some(Value::String(v)) => {
                if let Some(position) = DisplayPosition::from_str(v) {
                    s.display_position = position;
                }
            }
            // 旧レジストリの DWORD 表現も受ける（手移行・手編集の保険）
            Some(Value::Number(n)) => {
                if let Some(v) = n.as_u64() {
                    s.display_position = DisplayPosition::from_dword(v.min(u32::MAX as u64) as u32);
                }
            }
            _ => {}
        }

        // hotkey: core 形オブジェクト / core の保存文字列 / 平置きキーの順で受ける
        let hotkey_raw: Option<String> = match record.get("hotkey") {
            Some(Value::Object(_)) => record.get("hotkey").map(Value::to_string),
            Some(Value::String(text)) => Some(text.clone()),
            _ => {
                if record.contains_key("summon")
                    || record.contains_key("fifo")
                    || record.contains_key("lifo")
                    || record.contains_key("doubleCtrlEnabled")
                    || record.contains_key("doubleCtrlIntervalMs")
                {
                    Some(
                        json!({
                            "summon": record.get("summon").cloned().unwrap_or(Value::Null),
                            "fifo": record.get("fifo").cloned().unwrap_or(Value::Null),
                            "lifo": record.get("lifo").cloned().unwrap_or(Value::Null),
                            "doubleCtrlEnabled": record.get("doubleCtrlEnabled").cloned().unwrap_or(Value::Null),
                            "doubleCtrlIntervalMs": record.get("doubleCtrlIntervalMs").cloned().unwrap_or(Value::Null),
                        })
                        .to_string(),
                    )
                } else {
                    None
                }
            }
        };
        if let Some(raw) = hotkey_raw {
            // core 側で優先順位 summon > fifo > lifo のサニタイズ済み。
            // 旧保存値（fifo/lifo 無し）は既定で読める。
            let parsed = core_hotkey::parse_hotkey_settings(Some(&raw));
            for purpose in HotkeyPurpose::ALL {
                let combo = SummonHotkey::from_core_str_for(
                    parsed.hotkey_for(purpose),
                    purpose,
                    &[],
                )
                .unwrap_or_else(|| SummonHotkey::default_for(purpose));
                s.set_hotkey_for(purpose, combo);
            }
            // 変換に失敗して既定へ倒れた項目が他と重なる場合に備え、
            // もう一度サニタイズして3用途の整合を取る
            let sanitized = s.hotkey_settings();
            for purpose in HotkeyPurpose::ALL {
                if let Some(combo) = SummonHotkey::from_core_str_for(
                    sanitized.hotkey_for(purpose),
                    purpose,
                    &[],
                ) {
                    s.set_hotkey_for(purpose, combo);
                }
            }
            s.double_ctrl_enabled = parsed.double_ctrl_enabled;
            s.double_ctrl_interval_ms = parsed.double_ctrl_interval_ms as u64;
        }

        // exclude: ネスト形を正とし、平置きの旧キー名も受ける
        let exclude = record.get("exclude").and_then(Value::as_object);
        let pick = |key: &str| exclude.and_then(|e| e.get(key)).or_else(|| record.get(key));
        match pick("patternMode").and_then(Value::as_str) {
            Some("plain") => s.pattern_plain = true,
            Some("regex") => s.pattern_plain = false,
            _ => {
                if let Some(v) = pick("patternPlain").and_then(Value::as_bool) {
                    s.pattern_plain = v;
                }
            }
        }
        match pick("patterns").or_else(|| record.get("excludePatterns")) {
            Some(Value::Array(items)) => {
                let lines: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
                s.exclude_patterns = lines.join("\n");
            }
            Some(Value::String(text)) => s.exclude_patterns = text.clone(),
            _ => {}
        }
        match pick("appRules").or_else(|| record.get("appExcludeRules")) {
            Some(Value::Array(_)) => {
                // 検証・上限・id 補完は core に任せる
                let raw = pick("appRules").map(Value::to_string);
                let rules =
                    crate::core::app_exclude::parse_app_exclude_rules(raw.as_deref());
                s.app_exclude_rules = format_app_exclude_text(&rules);
            }
            Some(Value::String(text)) => s.app_exclude_rules = text.clone(),
            _ => {}
        }

        match record.get("sortMode") {
            Some(Value::String(v)) => {
                if let Some(dword) = sort_mode_dword(v) {
                    s.sort_mode_dword = dword;
                }
            }
            Some(Value::Number(n)) => {
                if let Some(v) = n.as_u64() {
                    s.sort_mode_dword = v.min(2) as u32;
                }
            }
            _ => {}
        }

        // hints: {seen, useCount} / 配列そのもの / seenHints 平置きを受ける
        let hints = record.get("hints");
        let seen_raw: Option<String> = match hints {
            Some(Value::Object(obj)) => obj.get("seen").map(Value::to_string),
            Some(Value::Array(_)) => hints.map(Value::to_string),
            _ => record.get("seenHints").map(Value::to_string),
        };
        let legacy_first_done = record
            .get("hintFirstDone")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        s.seen_hints = hint::parse_seen_hints(seen_raw.as_deref(), legacy_first_done);
        if let Some(count) = hints
            .and_then(|h| h.get("useCount"))
            .or_else(|| record.get("hintUseCount"))
            .and_then(Value::as_u64)
        {
            s.hint_use_count = count.min(u32::MAX as u64) as u32;
        }
        s
    }

    // ---- ファイル入出力 ----

    /// 既定の場所から読む。ファイルが無ければ旧レジストリから移行する。
    /// 失敗しても既定値で返す（起動を止めない。従来の load と同じ契約）。
    pub fn load() -> Self {
        let Ok(path) = settings_file_path() else {
            return load_from_registry().unwrap_or_default();
        };
        match try_load_from(&path) {
            Ok(Some(settings)) => settings,
            Ok(None) => match load_from_registry() {
                Some(migrated) => {
                    // 移行を確定させる。書けなくても今回の起動は移行値で進む
                    let _ = migrated.save_to(&path);
                    migrated
                }
                None => Settings::default(),
            },
            // 壊れている・読めない: 上書きせず、移行値か既定値で起動する
            Err(_) => load_from_registry().unwrap_or_default(),
        }
    }

    /// 指定ファイルだけから読む（レジストリ移行なし）。無ければ・壊れていれば既定値。
    pub fn load_from(path: &Path) -> Self {
        try_load_from(path).ok().flatten().unwrap_or_default()
    }

    /// 既定の場所へ保存する。失敗しても黙る（従来の save と同じ契約）。
    /// 成否が要る場合は [`Settings::try_save`] を使う。
    pub fn save(&self) {
        let _ = self.try_save();
    }

    pub fn try_save(&self) -> Result<(), String> {
        self.save_to(&settings_file_path()?)
    }

    /// 指定ファイルへ保存する。既存ファイルの未知キーは保持し、
    /// 壊れた既存ファイルは `.corrupt.bak` へ退避してから書く。
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        let mut merged = match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(existing)) => existing,
                _ => {
                    backup_corrupt(path)?;
                    Map::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
            Err(e) => return Err(format!("既存の設定を読めません: {e}")),
        };
        let Value::Object(known) = self.to_json_value() else {
            unreachable!("to_json_value は常にオブジェクト");
        };
        for (key, value) in known {
            // hotkey / exclude / hints の中の未知キーも残す
            let merged_value = match (merged.get(&key), &value) {
                (Some(Value::Object(existing)), Value::Object(new)) => {
                    let mut object = existing.clone();
                    for (nested_key, nested_value) in new {
                        object.insert(nested_key.clone(), nested_value.clone());
                    }
                    Value::Object(object)
                }
                _ => value,
            };
            merged.insert(key, merged_value);
        }
        let body = serde_json::to_string_pretty(&Value::Object(merged))
            .map_err(|e| format!("設定JSONを作れません: {e}"))?;
        atomic_write(path, format!("{body}\n").as_bytes())
    }
}

fn sort_mode_str(dword: u32) -> &'static str {
    match dword {
        1 => "frequent",
        2 => "snippets",
        _ => "recent",
    }
}

fn sort_mode_dword(value: &str) -> Option<u32> {
    match value {
        "recent" => Some(0),
        "frequent" => Some(1),
        "snippets" => Some(2),
        _ => None,
    }
}

/// シェルの複数行テキスト（`app:KeePass.exe` / `title:銀行`、接頭辞なしは app）
/// を core のルール一覧へ変換する。main.rs のインライン解析と同一規則。
pub fn parse_app_exclude_text(text: &str) -> Vec<AppExcludeRule> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .enumerate()
        .map(|(i, line)| {
            let (kind, pattern) = match line.split_once(':') {
                Some(("title", p)) => (AppExcludeKind::Title, p.trim()),
                Some(("app", p)) => (AppExcludeKind::App, p.trim()),
                _ => (AppExcludeKind::App, line),
            };
            AppExcludeRule {
                id: format!("shell-{i}"),
                kind,
                pattern: pattern.to_string(),
            }
        })
        .collect()
}

/// core のルール一覧をシェルの複数行テキストへ戻す（常に接頭辞付き）。
/// パターンに改行が含まれる場合は行が割れる（テキスト表現の限界）。
pub fn format_app_exclude_text(rules: &[AppExcludeRule]) -> String {
    rules
        .iter()
        .map(|rule| {
            let kind = match rule.kind {
                AppExcludeKind::App => "app",
                AppExcludeKind::Title => "title",
            };
            format!("{kind}:{}", rule.pattern)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `%APPDATA%\com.ksshmyr.pita\settings.json`（履歴ファイルと同じフォルダ）。
pub fn settings_file_path() -> Result<PathBuf, String> {
    Ok(storage::app_data_dir()?.join(SETTINGS_FILE_NAME))
}

/// ファイルから読む。無い場合は Ok(None)、壊れている・読めない場合は Err
/// （「未保存」と誤認して上書きしないため、呼び出し側で区別できるようにする）。
pub fn try_load_from(path: &Path) -> Result<Option<Settings>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Settings::from_json_str(&text).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("設定ファイルを読めません: {e}")),
    }
}

fn backup_corrupt(path: &Path) -> Result<(), String> {
    let mut backup = path.as_os_str().to_os_string();
    backup.push(".corrupt.bak");
    std::fs::copy(path, PathBuf::from(backup))
        .map(|_| ())
        .map_err(|e| format!("壊れた設定ファイルを退避できません: {e}"))
}

/// 一時ファイルへ書いて rename で原子的に置換する（storage::atomic_write と同方針。
/// あちらは一時ファイル名が history 用の `.dpapi.tmp` 固定のため、ここでは
/// `<ファイル名>.tmp` にする）。
fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    let mut tmp_name = path.as_os_str().to_os_string();
    tmp_name.push(".tmp");
    let tmp = PathBuf::from(tmp_name);
    let write_tmp = || -> Result<(), String> {
        let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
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

// ---- 旧レジストリ設定の移行読み取り（Windows のみ） ----

/// 旧レジストリ設定（HKCU\Software\pita-native-win32）があれば読む。
/// 1項目も無ければ None。非 Windows では常に None。
#[cfg(windows)]
pub fn load_from_registry() -> Option<Settings> {
    use windows::core::w;
    let mut s = Settings::default();
    let mut found = false;
    if let Some(v) = registry::read_dword(w!("Paused")) {
        s.paused = v != 0;
        found = true;
    }
    if let Some(v) = registry::read_dword(w!("AutoPaste")) {
        s.auto_paste = v != 0;
        found = true;
    }
    if let Some(v) = registry::read_dword(w!("DisplayPosition")) {
        s.display_position = DisplayPosition::from_dword(v);
        found = true;
    }
    if let Some(v) = registry::read_dword(w!("DoubleCtrlEnabled")) {
        s.double_ctrl_enabled = v != 0;
        found = true;
    }
    if let Some(v) = registry::read_dword(w!("DoubleCtrlIntervalMs")) {
        // core の丸め（150〜1000・50刻み）に寄せる。旧値は最大で25msずれる
        s.double_ctrl_interval_ms = core_hotkey::clamp_double_ctrl_interval(v as f64) as u64;
        found = true;
    }
    if let (Some(mods), Some(vk)) = (
        registry::read_dword(w!("SummonMods")),
        registry::read_dword(w!("SummonVk")),
    ) {
        let candidate = SummonHotkey { mods, vk };
        if candidate.validate().is_ok() {
            s.summon = candidate;
        }
        found = true;
    }
    if let Some(v) = registry::read_dword(w!("PatternPlain")) {
        s.pattern_plain = v != 0;
        found = true;
    }
    if let Some(v) = registry::read_string(w!("ExcludePatterns")) {
        s.exclude_patterns = v;
        found = true;
    }
    if let Some(v) = registry::read_string(w!("AppExcludeRules")) {
        s.app_exclude_rules = v;
        found = true;
    }
    if let Some(v) = registry::read_dword(w!("SortMode")) {
        s.sort_mode_dword = v.min(2);
        found = true;
    }
    found.then_some(s)
}

#[cfg(not(windows))]
pub fn load_from_registry() -> Option<Settings> {
    None
}

// ---- 自動起動（Run キー） ----

/// 初回既定の適用判定（Tauri版 src-tauri/src/lib.rs と同じ規則）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AutostartDefaultAction {
    /// 初回で未登録: 既定として有効化する。
    Enable,
    /// 初回だが既に登録済み（Tauri版・手動登録など）: 上書きせずマーカーだけ書く。
    MarkOnly,
    /// 適用済み: ユーザーの選択をそのまま守る。
    Preserve,
}

pub fn autostart_default_action(configured: bool, registered: bool) -> AutostartDefaultAction {
    if configured {
        AutostartDefaultAction::Preserve
    } else if registered {
        AutostartDefaultAction::MarkOnly
    } else {
        AutostartDefaultAction::Enable
    }
}

/// StartupApproved の値が「有効」か。値が無い・短い場合は有効扱い。
/// 無効化されると末尾8バイトに無効化時刻が入る（Tauri版プラグインと同じ判定）。
pub fn startup_approved_enabled(bytes: Option<&[u8]>) -> bool {
    match bytes {
        None => true,
        Some(bytes) if bytes.len() < 8 => true,
        Some(bytes) => bytes.iter().rev().take(8).all(|byte| *byte == 0),
    }
}

/// Run キーに登録されているか（StartupApproved の無効化は含まない）。
#[cfg(windows)]
pub fn autostart_registered() -> bool {
    registry::autostart_registered()
}

#[cfg(not(windows))]
pub fn autostart_registered() -> bool {
    false
}

/// 自動起動が実際に有効か（登録済み かつ タスクマネージャーで無効化されていない）。
#[cfg(windows)]
pub fn autostart_enabled() -> bool {
    registry::autostart_enabled()
}

#[cfg(not(windows))]
pub fn autostart_enabled() -> bool {
    false
}

/// 「既定を適用済み」マーカーがあるか。
#[cfg(windows)]
pub fn autostart_configured() -> bool {
    registry::autostart_configured()
}

#[cfg(not(windows))]
pub fn autostart_configured() -> bool {
    true
}

/// 自動起動の ON/OFF。どちらでもマーカーを書き、選択を固定する。
#[cfg(windows)]
pub fn set_autostart(enabled: bool) -> bool {
    registry::set_autostart(enabled)
}

#[cfg(not(windows))]
pub fn set_autostart(_enabled: bool) -> bool {
    false
}

/// 初回起動時に自動起動を既定で有効化する。戻り値は適用後の有効状態。
/// 既に登録済みの場合は登録先を上書きしない（Tauri版が入っている環境で
/// native版を試しただけのときに、起動先を奪わないため）。
#[cfg(windows)]
pub fn ensure_autostart_default() -> bool {
    registry::ensure_autostart_default()
}

#[cfg(not(windows))]
pub fn ensure_autostart_default() -> bool {
    false
}

/// OS のアプリ配色がダークか（Personalize の AppsUseLightTheme）。
/// 値が無い・読めない場合はライト扱い（Windows の既定）。
#[cfg(windows)]
pub fn os_prefers_dark() -> bool {
    registry::os_prefers_dark()
}

#[cfg(not(windows))]
pub fn os_prefers_dark() -> bool {
    false
}

#[cfg(windows)]
mod registry {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
    use windows::Win32::System::Registry::{
        RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_WRITE, REG_BINARY, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_ANY,
        RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };

    const SETTINGS_KEY: PCWSTR = w!("Software\\pita-native-win32");
    const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const RUN_VALUE: PCWSTR = w!("pita");
    const APPROVED_KEY: PCWSTR =
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
    /// Tauri版インストーラーと共有する「既定を適用済み」マーカー。
    const MARKER_KEY: PCWSTR = w!("Software\\ksshmyr\\pita");
    const MARKER_VALUE: PCWSTR = w!("AutostartConfigured");
    /// OS のアプリ配色（ダークモード）。0 = ダーク、1 = ライト。
    const PERSONALIZE_KEY: PCWSTR =
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    /// StartupApproved の「有効」値（先頭 0x02 + ゼロ11バイト）。
    const APPROVED_ENABLED: [u8; 12] = [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn read_dword(name: PCWSTR) -> Option<u32> {
        let mut value: u32 = 0;
        let mut size = 4u32;
        let err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                SETTINGS_KEY,
                name,
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut u32 as *mut core::ffi::c_void),
                Some(&mut size),
            )
        };
        if err == ERROR_SUCCESS {
            Some(value)
        } else {
            None
        }
    }

    pub fn os_prefers_dark() -> bool {
        let mut value: u32 = 1;
        let mut size = 4u32;
        let err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PERSONALIZE_KEY,
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut u32 as *mut core::ffi::c_void),
                Some(&mut size),
            )
        };
        err == ERROR_SUCCESS && value == 0
    }

    pub fn read_string(name: PCWSTR) -> Option<String> {
        let mut size = 0u32;
        let err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                SETTINGS_KEY,
                name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            )
        };
        if err != ERROR_SUCCESS || size < 2 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize / 2) + 1];
        let mut size2 = (buf.len() * 2) as u32;
        let err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                SETTINGS_KEY,
                name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                Some(&mut size2),
            )
        };
        if err != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    struct KeyGuard(HKEY);
    impl Drop for KeyGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = windows::Win32::System::Registry::RegCloseKey(self.0);
            }
        }
    }

    fn open_key(subkey: PCWSTR) -> Option<KeyGuard> {
        let mut key = HKEY::default();
        let err = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey,
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut key,
                None,
            )
        };
        if err == ERROR_SUCCESS {
            Some(KeyGuard(key))
        } else {
            None
        }
    }

    fn write_string(key: HKEY, name: PCWSTR, value: &str) -> bool {
        let units = wide(value);
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        unsafe { RegSetValueExW(key, name, None, REG_SZ, Some(&bytes)) == ERROR_SUCCESS }
    }

    fn write_bytes(key: HKEY, name: PCWSTR, value: &[u8]) -> bool {
        unsafe { RegSetValueExW(key, name, None, REG_BINARY, Some(value)) == ERROR_SUCCESS }
    }

    fn write_dword(key: HKEY, name: PCWSTR, value: u32) -> bool {
        let bytes = value.to_le_bytes();
        unsafe { RegSetValueExW(key, name, None, REG_DWORD, Some(&bytes)) == ERROR_SUCCESS }
    }

    fn read_value_bytes(subkey: PCWSTR, name: PCWSTR) -> Option<Vec<u8>> {
        let mut size = 0u32;
        let err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey,
                name,
                RRF_RT_ANY,
                None,
                None,
                Some(&mut size),
            )
        };
        if err != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        let mut size2 = size;
        let err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey,
                name,
                RRF_RT_ANY,
                None,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                Some(&mut size2),
            )
        };
        if err != ERROR_SUCCESS {
            return None;
        }
        buf.truncate(size2 as usize);
        Some(buf)
    }

    fn exe_path() -> Option<String> {
        let mut buf = vec![0u16; 1024];
        let len = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
        if len == 0 || len >= buf.len() {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    pub fn autostart_registered() -> bool {
        let mut size = 0u32;
        let err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            )
        };
        err == ERROR_SUCCESS && size > 2
    }

    pub fn autostart_enabled() -> bool {
        autostart_registered()
            && super::startup_approved_enabled(
                read_value_bytes(APPROVED_KEY, RUN_VALUE).as_deref(),
            )
    }

    pub fn autostart_configured() -> bool {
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

    fn mark_configured() -> bool {
        let Some(key) = open_key(MARKER_KEY) else {
            return false;
        };
        write_dword(key.0, MARKER_VALUE, 1)
    }

    pub fn set_autostart(enabled: bool) -> bool {
        let Some(key) = open_key(RUN_KEY) else {
            return false;
        };
        if enabled {
            let Some(path) = exe_path() else {
                return false;
            };
            let command = format!("\"{path}\" {}", super::AUTOSTART_ARG);
            if !write_string(key.0, RUN_VALUE, &command) {
                return false;
            }
            // タスクマネージャーで無効化されていた場合も有効へ戻す。
            let Some(approved) = open_key(APPROVED_KEY) else {
                return false;
            };
            if !write_bytes(approved.0, RUN_VALUE, &APPROVED_ENABLED) {
                return false;
            }
            mark_configured() && autostart_enabled()
        } else {
            let err = unsafe { RegDeleteValueW(key.0, RUN_VALUE) };
            (err == ERROR_SUCCESS || !autostart_registered()) && mark_configured()
        }
    }

    pub fn ensure_autostart_default() -> bool {
        match super::autostart_default_action(autostart_configured(), autostart_registered()) {
            super::AutostartDefaultAction::Preserve => autostart_enabled(),
            super::AutostartDefaultAction::MarkOnly => {
                let _ = mark_configured();
                autostart_enabled()
            }
            super::AutostartDefaultAction::Enable => set_autostart(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn full_settings() -> Settings {
        Settings {
            paused: true,
            auto_paste: false,
            display_position: DisplayPosition::Previous,
            double_ctrl_enabled: false,
            double_ctrl_interval_ms: 600,
            summon: SummonHotkey {
                mods: MOD_ALT | MOD_WIN,
                vk: 0x78, // F9
            },
            fifo: SummonHotkey {
                mods: MOD_CTRL | MOD_ALT,
                vk: 0x47, // G
            },
            lifo: SummonHotkey {
                mods: MOD_ALT | MOD_SHIFT,
                vk: 0x48, // H
            },
            pattern_plain: false,
            exclude_patterns: "secret-.*\n\ntoken".to_string(),
            app_exclude_rules: "app:KeePass.exe\ntitle:銀行".to_string(),
            sort_mode_dword: 2,
            seen_hints: HashSet::from([HintContext::First, HintContext::Snippets]),
            hint_use_count: 7,
            auto_update: false,
            theme: ThemeMode::Dark,
        }
    }

    #[test]
    fn json_round_trip_full() {
        let settings = full_settings();
        let parsed = Settings::from_json_str(&settings.to_json_string()).unwrap();
        assert_eq!(parsed, settings);
    }

    #[test]
    fn json_round_trip_default() {
        let settings = Settings::default();
        assert_eq!(
            Settings::from_json_str(&settings.to_json_string()).unwrap(),
            settings
        );
    }

    #[test]
    fn json_uses_core_shapes() {
        let value = full_settings().to_json_value();
        assert_eq!(value["version"], json!(1));
        // hotkey は core::hotkey の保存形そのまま
        let hotkey = core_hotkey::parse_hotkey_settings(Some(&value["hotkey"].to_string()));
        assert_eq!(hotkey.summon, "alt+super+F9");
        assert_eq!(hotkey.fifo, "ctrl+alt+KeyG");
        assert_eq!(hotkey.lifo, "alt+shift+KeyH");
        assert!(!hotkey.double_ctrl_enabled);
        assert_eq!(hotkey.double_ctrl_interval_ms, 600);
        // appRules は core::app_exclude の保存形そのまま
        let rules = crate::core::app_exclude::parse_app_exclude_rules(Some(
            &value["exclude"]["appRules"].to_string(),
        ));
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].kind, AppExcludeKind::App);
        assert_eq!(rules[0].pattern, "KeePass.exe");
        assert_eq!(rules[1].kind, AppExcludeKind::Title);
        // hints.seen は core::hint の保存形そのまま
        let seen = hint::parse_seen_hints(Some(&value["hints"]["seen"].to_string()), false);
        assert_eq!(
            seen,
            HashSet::from([HintContext::First, HintContext::Snippets])
        );
        assert_eq!(value["hints"]["useCount"], json!(7));
        assert_eq!(value["displayPosition"], json!("previous"));
        assert_eq!(value["sortMode"], json!("snippets"));
        assert_eq!(value["exclude"]["patternMode"], json!("regex"));
    }

    #[test]
    fn broken_fields_fall_back_per_field() {
        let parsed = Settings::from_json_str(
            r#"{
                "paused": "yes",
                "autoPaste": false,
                "displayPosition": "nowhere",
                "hotkey": {"summon": "ctrl+shift+KeyX", "doubleCtrlEnabled": false,
                           "doubleCtrlIntervalMs": 99999},
                "exclude": {"patternMode": "bogus", "patterns": ["ok", 42],
                            "appRules": [{"kind": "unknown", "pattern": "x"}]},
                "sortMode": "bogus",
                "hints": {"seen": ["fifo", "unknown"], "useCount": "many"}
            }"#,
        )
        .unwrap();
        // 読める項目は活かす
        assert!(!parsed.auto_paste);
        assert!(!parsed.double_ctrl_enabled);
        assert_eq!(parsed.double_ctrl_interval_ms, 1000);
        assert_eq!(parsed.exclude_patterns, "ok");
        assert_eq!(parsed.seen_hints, HashSet::from([HintContext::Fifo]));
        // 壊れた項目だけ既定値（内部キーと衝突する summon も既定へ）
        assert!(!parsed.paused);
        assert_eq!(parsed.display_position, DisplayPosition::Cursor);
        assert_eq!(parsed.summon, SummonHotkey::default());
        assert_eq!(
            parsed.fifo,
            SummonHotkey::default_for(HotkeyPurpose::Fifo)
        );
        assert_eq!(
            parsed.lifo,
            SummonHotkey::default_for(HotkeyPurpose::Lifo)
        );
        assert!(parsed.pattern_plain);
        assert_eq!(parsed.app_exclude_rules, "");
        assert_eq!(parsed.sort_mode_dword, 0);
        assert_eq!(parsed.hint_use_count, 0);
    }

    #[test]
    fn whole_file_broken_is_error() {
        assert!(Settings::from_json_str("{broken").is_err());
        assert!(Settings::from_json_str("[1,2]").is_err());
        assert!(Settings::from_json_str("\"text\"").is_err());
        assert_eq!(Settings::from_json_str("{}").unwrap(), Settings::default());
    }

    #[test]
    fn legacy_alias_shapes_are_accepted() {
        // 平置きキー・数値表現・文字列パターン（手移行の保険）
        let parsed = Settings::from_json_str(
            r#"{
                "displayPosition": 1,
                "summon": "ctrl+alt+KeyB",
                "fifo": "ctrl+alt+KeyG",
                "lifo": "alt+shift+KeyH",
                "doubleCtrlEnabled": false,
                "doubleCtrlIntervalMs": 430,
                "patternPlain": false,
                "excludePatterns": "a\nb",
                "appExcludeRules": "title:銀行",
                "sortMode": 1,
                "seenHints": ["first"],
                "hintUseCount": 3
            }"#,
        )
        .unwrap();
        assert_eq!(parsed.display_position, DisplayPosition::Center);
        assert_eq!(
            parsed.summon,
            SummonHotkey {
                mods: MOD_CTRL | MOD_ALT,
                vk: 0x42
            }
        );
        assert_eq!(
            parsed.fifo,
            SummonHotkey {
                mods: MOD_CTRL | MOD_ALT,
                vk: 0x47
            }
        );
        assert_eq!(
            parsed.lifo,
            SummonHotkey {
                mods: MOD_ALT | MOD_SHIFT,
                vk: 0x48
            }
        );
        assert!(!parsed.double_ctrl_enabled);
        assert_eq!(parsed.double_ctrl_interval_ms, 450); // core の50刻み丸め
        assert!(!parsed.pattern_plain);
        assert_eq!(parsed.exclude_patterns, "a\nb");
        assert_eq!(parsed.app_exclude_rules, "title:銀行");
        assert_eq!(parsed.sort_mode_dword, 1);
        assert_eq!(parsed.seen_hints, HashSet::from([HintContext::First]));
        assert_eq!(parsed.hint_use_count, 3);
    }

    #[test]
    fn interval_is_clamped_by_core_rule_on_save() {
        let mut settings = Settings::default();
        settings.double_ctrl_interval_ms = 10;
        assert_eq!(
            settings.to_json_value()["hotkey"]["doubleCtrlIntervalMs"],
            json!(150)
        );
        settings.double_ctrl_interval_ms = 5000;
        assert_eq!(
            settings.to_json_value()["hotkey"]["doubleCtrlIntervalMs"],
            json!(1000)
        );
    }

    #[test]
    fn invalid_summon_is_saved_as_default() {
        let mut settings = Settings::default();
        settings.summon = SummonHotkey {
            mods: MOD_CTRL,
            vk: 0x43, // Ctrl+C: 修飾不足
        };
        assert_eq!(
            settings.to_json_value()["hotkey"]["summon"],
            json!("ctrl+shift+KeyV")
        );
    }

    #[test]
    fn summon_vk_code_round_trip_all_allowed() {
        for vk in 0x00..=0xFFu32 {
            if let Some(code) = vk_to_code(vk) {
                assert_eq!(code_to_vk(code), Some(vk), "{code}");
            }
        }
        // core の許可リストと一致する（core が受ける主キーは全部変換できる）
        for code in [
            "KeyA", "KeyZ", "Digit0", "Digit9", "F1", "F12", "Space", "Comma", "Period",
            "Slash", "Semicolon", "Quote", "BracketLeft", "BracketRight", "Minus", "Equal",
            "Backslash", "Backquote", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
            "Home", "End", "PageUp", "PageDown", "Insert", "Delete",
        ] {
            assert!(code_to_vk(code).is_some(), "{code}");
            assert!(core_hotkey::normalize_hotkey(&format!("ctrl+alt+{code}")).is_ok(), "{code}");
        }
    }

    #[test]
    fn summon_core_string_round_trip() {
        for (mods, vk, expected) in [
            (MOD_CTRL | MOD_SHIFT, 0x56, "ctrl+shift+KeyV"),
            (MOD_CTRL | MOD_ALT, 0x20, "ctrl+alt+Space"),
            (MOD_ALT | MOD_WIN, 0x31, "alt+super+Digit1"),
            (MOD_CTRL, 0x78, "ctrl+F9"),
            (MOD_CTRL | MOD_SHIFT, 0xBC, "ctrl+shift+Comma"),
            (MOD_CTRL | MOD_SHIFT, 0x26, "ctrl+shift+ArrowUp"),
        ] {
            let hotkey = SummonHotkey { mods, vk };
            assert_eq!(hotkey.to_core_string().as_deref(), Some(expected));
            assert_eq!(SummonHotkey::from_core_str(expected), Some(hotkey));
            // 表示ラベルは core と一致する
            assert_eq!(hotkey.label(), core_hotkey::hotkey_label(expected));
        }
        // 内部キー・修飾不足・未知ビットは変換できない
        assert_eq!(
            SummonHotkey {
                mods: MOD_CTRL | MOD_SHIFT,
                vk: 0x58
            }
            .to_core_string(),
            None
        );
        assert_eq!(SummonHotkey::from_core_str("ctrl+KeyC"), None);
        assert_eq!(
            SummonHotkey {
                mods: MOD_CTRL | MOD_SHIFT | 0x4000,
                vk: 0x56
            }
            .to_core_string(),
            None
        );
    }

    #[test]
    fn app_exclude_text_parse_and_format() {
        let rules = parse_app_exclude_text("KeePass.exe\ntitle:銀行:ログイン\n app: 1password.exe \n\n");
        assert_eq!(rules.len(), 3);
        assert_eq!(rules[0].kind, AppExcludeKind::App);
        assert_eq!(rules[0].pattern, "KeePass.exe");
        assert_eq!(rules[1].kind, AppExcludeKind::Title);
        assert_eq!(rules[1].pattern, "銀行:ログイン");
        assert_eq!(rules[2].pattern, "1password.exe");
        // 戻すと接頭辞が補われる（裸の行は app: 付きになる）
        assert_eq!(
            format_app_exclude_text(&rules),
            "app:KeePass.exe\ntitle:銀行:ログイン\napp:1password.exe"
        );
        assert_eq!(parse_app_exclude_text(""), Vec::new());
        // 空パターンの編集中ルールも往復する
        let blank = parse_app_exclude_text("app:");
        assert_eq!(blank.len(), 1);
        assert_eq!(format_app_exclude_text(&blank), "app:");
    }

    #[test]
    fn exclude_patterns_trailing_newline_is_normalized() {
        let mut settings = Settings::default();
        settings.exclude_patterns = "a\nb\n".to_string();
        let parsed = Settings::from_json_str(&settings.to_json_string()).unwrap();
        assert_eq!(parsed.exclude_patterns, "a\nb");
    }

    #[test]
    fn hint_state_helpers() {
        let mut settings = Settings::default();
        assert!(settings.should_show_hint(HintContext::First));
        settings.hint_use_count = hint::FIRST_HINT_USE_LIMIT;
        assert!(!settings.should_show_hint(HintContext::First));
        assert!(settings.should_show_hint(HintContext::Fifo));
        settings.mark_hint_seen(HintContext::Fifo);
        assert!(!settings.should_show_hint(HintContext::Fifo));
        // 既読は保存・復元で残る
        let parsed = Settings::from_json_str(&settings.to_json_string()).unwrap();
        assert_eq!(parsed.seen_hints, settings.seen_hints);
        assert_eq!(parsed.hint_use_count, settings.hint_use_count);
    }

    fn temp_settings_path(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!(
                "pita-settings-test-{}-{tag}-{n}",
                std::process::id()
            ))
            .join(SETTINGS_FILE_NAME)
    }

    #[test]
    fn file_save_and_load_round_trip() {
        let path = temp_settings_path("round-trip");
        let settings = full_settings();
        settings.save_to(&path).unwrap();
        assert_eq!(try_load_from(&path).unwrap(), Some(settings.clone()));
        assert_eq!(Settings::load_from(&path), settings);
        // 一時ファイルが残らない
        let mut tmp = path.as_os_str().to_os_string();
        tmp.push(".tmp");
        assert!(!PathBuf::from(tmp).exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn file_missing_is_none_and_default() {
        let path = temp_settings_path("missing");
        assert_eq!(try_load_from(&path).unwrap(), None);
        assert_eq!(Settings::load_from(&path), Settings::default());
    }

    #[test]
    fn save_preserves_unknown_keys() {
        let path = temp_settings_path("unknown");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"futureTop": 1, "hotkey": {"futureNested": true}, "paused": true}"#,
        )
        .unwrap();
        Settings::default().save_to(&path).unwrap();
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["futureTop"], json!(1));
        assert_eq!(value["hotkey"]["futureNested"], json!(true));
        // 既知キーは新しい値で上書きされる
        assert_eq!(value["paused"], json!(false));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn save_backs_up_corrupt_file_before_overwriting() {
        let path = temp_settings_path("corrupt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{broken").unwrap();
        // 読む側はエラーとして区別できる（上書きしない判断材料）
        assert!(try_load_from(&path).is_err());
        Settings::default().save_to(&path).unwrap();
        let mut backup = path.as_os_str().to_os_string();
        backup.push(".corrupt.bak");
        assert_eq!(std::fs::read_to_string(PathBuf::from(backup)).unwrap(), "{broken");
        assert_eq!(Settings::load_from(&path), Settings::default());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn theme_defaults_to_system_and_rejects_unknown() {
        // キーが無い旧ファイルは OS 追従
        let parsed = Settings::from_json_str(r#"{"paused": true}"#).unwrap();
        assert_eq!(parsed.theme, ThemeMode::System);
        for (raw, want) in [
            ("system", ThemeMode::System),
            ("light", ThemeMode::Light),
            ("dark", ThemeMode::Dark),
        ] {
            let parsed =
                Settings::from_json_str(&format!(r#"{{"theme": "{raw}"}}"#)).unwrap();
            assert_eq!(parsed.theme, want);
            assert_eq!(parsed.to_json_value()["theme"], json!(raw));
        }
        // 未知の値・型違いは既定へ倒す（他の項目と同じ方針）
        for raw in [r#"{"theme": "sepia"}"#, r#"{"theme": 1}"#, r#"{"theme": null}"#] {
            assert_eq!(
                Settings::from_json_str(raw).unwrap().theme,
                ThemeMode::System
            );
        }
        assert_eq!(ThemeMode::System.cycle(), ThemeMode::Light);
        assert_eq!(ThemeMode::Light.cycle(), ThemeMode::Dark);
        assert_eq!(ThemeMode::Dark.cycle(), ThemeMode::System);
    }

    #[test]
    fn autostart_default_enables_only_on_first_run() {
        assert_eq!(
            autostart_default_action(false, false),
            AutostartDefaultAction::Enable
        );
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
    fn startup_approved_disabled_value_is_detected() {
        assert!(startup_approved_enabled(None));
        assert!(startup_approved_enabled(Some(&[])));
        // 有効: 0x02 + ゼロ11バイト
        assert!(startup_approved_enabled(Some(&[
            0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ])));
        // 無効: 0x03 + 無効化時刻（末尾8バイトが非ゼロ）
        assert!(!startup_approved_enabled(Some(&[
            0x03, 0, 0, 0, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88
        ])));
    }

    #[test]
    fn validate_for_purpose_rules_and_duplicates() {
        use HotkeyPurpose::{Fifo, Lifo, Summon};
        let fifo_default = SummonHotkey::default_for(Fifo);
        let lifo_default = SummonHotkey::default_for(Lifo);
        // 自分の用途の既定は通る（キャプチャで再入力できる）
        assert!(fifo_default
            .validate_for(Fifo, &[(Summon, SummonHotkey::default()), (Fifo, fifo_default)])
            .is_ok());
        assert!(lifo_default.validate_for(Lifo, &[]).is_ok());
        // FIFOを他へ移せば空いた組み合わせを呼び出しに使える
        let moved_fifo = SummonHotkey {
            mods: MOD_CTRL | MOD_ALT,
            vk: 0x47,
        };
        assert!(fifo_default
            .validate_for(Summon, &[(Fifo, moved_fifo), (Lifo, lifo_default)])
            .is_ok());
        // 他用途の現在の組み合わせと重複不可。理由に用途名が入る
        let reason = moved_fifo
            .validate_for(Summon, &[(Fifo, moved_fifo), (Lifo, lifo_default)])
            .unwrap_err();
        assert!(reason.contains("FIFO開始"), "{reason}");
        assert!(reason.contains("呼び出しキーにできません"), "{reason}");
        let reason = SummonHotkey::default()
            .validate_for(Fifo, &[(Summon, SummonHotkey::default()), (Lifo, lifo_default)])
            .unwrap_err();
        assert!(reason.contains("呼び出し"), "{reason}");
        assert!(reason.contains("FIFO開始キーにできません"), "{reason}");
        // 内部予約はどの用途でも不可
        for purpose in HotkeyPurpose::ALL {
            for combo in [
                SummonHotkey { mods: MOD_CTRL | MOD_SHIFT, vk: 0x58 }, // X
                SummonHotkey { mods: MOD_CTRL | MOD_SHIFT, vk: 0x5A }, // Z
                SummonHotkey { mods: MOD_CTRL, vk: 0x56 },             // V
                SummonHotkey { mods: MOD_CTRL, vk: 0xBC },             // ,
                SummonHotkey { mods: MOD_CTRL, vk: 0x50 },             // P
                SummonHotkey { mods: MOD_CTRL, vk: 0x20 },             // Space
                SummonHotkey { mods: MOD_CTRL, vk: 0x5A },             // Z
            ] {
                assert!(combo.validate_for(purpose, &[]).is_err(), "{purpose:?} {combo:?}");
            }
        }
        // 修飾不足・許可外VK・未知ビット
        assert!(SummonHotkey { mods: MOD_CTRL, vk: 0x46 }
            .validate_for(Fifo, &[])
            .is_err());
        assert!(SummonHotkey { mods: MOD_CTRL, vk: 0x71 } // Ctrl+F2 は可
            .validate_for(Fifo, &[])
            .is_ok());
        assert!(SummonHotkey { mods: MOD_CTRL | MOD_SHIFT, vk: 0x0D } // Enter
            .validate_for(Fifo, &[])
            .is_err());
        assert!(SummonHotkey { mods: MOD_CTRL | MOD_SHIFT | 0x4000, vk: 0x46 }
            .validate_for(Fifo, &[])
            .is_err());
        // 従来の validate は FIFO/LIFO既定を呼び出しキーにできない
        assert!(fifo_default.validate().is_err());
        assert!(lifo_default.validate().is_err());
        assert!(SummonHotkey::default().validate().is_ok());
    }

    #[test]
    fn core_string_for_purpose_round_trip() {
        use HotkeyPurpose::{Fifo, Lifo, Summon};
        let fifo_default = SummonHotkey::default_for(Fifo);
        // 用途別なら既定が往復する
        assert_eq!(
            fifo_default.to_core_string_for(Fifo, &[]).as_deref(),
            Some("ctrl+shift+KeyF")
        );
        assert_eq!(
            SummonHotkey::from_core_str_for("ctrl+shift+KeyF", Fifo, &[]),
            Some(fifo_default)
        );
        assert_eq!(
            SummonHotkey::from_core_str_for("ctrl+shift+KeyL", Lifo, &[]),
            Some(SummonHotkey::default_for(Lifo))
        );
        // summon が FIFO既定を使い fifo が他へ移っていれば往復する
        let moved_fifo = SummonHotkey {
            mods: MOD_CTRL | MOD_ALT,
            vk: 0x47,
        };
        let others = [(Fifo, moved_fifo), (Lifo, SummonHotkey::default_for(Lifo))];
        assert_eq!(
            fifo_default.to_core_string_for(Summon, &others).as_deref(),
            Some("ctrl+shift+KeyF")
        );
        assert_eq!(
            SummonHotkey::from_core_str_for("ctrl+shift+KeyF", Summon, &others),
            Some(fifo_default)
        );
        // 他用途と重複する変換は None。従来APIも既定前提で None
        assert_eq!(
            moved_fifo.to_core_string_for(Summon, &others),
            None
        );
        assert_eq!(fifo_default.to_core_string(), None);
        assert_eq!(SummonHotkey::from_core_str("ctrl+shift+KeyF"), None);
        assert_eq!(SummonHotkey::from_core_str("ctrl+shift+KeyL"), None);
    }

    #[test]
    fn hotkey_settings_sanitize_priority() {
        // summon が FIFO既定を使い、fifo が既定のまま重複 → fifo は次点
        let mut settings = Settings::default();
        settings.summon = SummonHotkey::default_for(HotkeyPurpose::Fifo);
        let hotkey = settings.hotkey_settings();
        assert_eq!(hotkey.summon, "ctrl+shift+KeyF");
        assert_eq!(hotkey.fifo, "ctrl+alt+KeyF");
        assert_eq!(hotkey.lifo, "ctrl+shift+KeyL");
        // JSON へ書いて読み戻しても安定する
        let parsed = Settings::from_json_str(&settings.to_json_string()).unwrap();
        assert_eq!(parsed.summon, settings.summon);
        assert_eq!(
            parsed.fifo,
            SummonHotkey { mods: MOD_CTRL | MOD_ALT, vk: 0x46 }
        );
        // 壊れた fifo は既定へ、読める summon/lifo は活かす
        let mut settings = Settings::default();
        settings.fifo = SummonHotkey { mods: MOD_CTRL, vk: 0x46 };
        let hotkey = settings.hotkey_settings();
        assert_eq!(hotkey.summon, "ctrl+shift+KeyV");
        assert_eq!(hotkey.fifo, "ctrl+shift+KeyF");
        assert_eq!(hotkey.lifo, "ctrl+shift+KeyL");
    }

    #[test]
    fn json_old_hotkey_without_fifo_lifo_uses_defaults() {
        // 旧形式（fifo/lifo 無し）
        let parsed = Settings::from_json_str(
            r#"{"hotkey": {"summon": "ctrl+alt+KeyB", "doubleCtrlEnabled": false,
                           "doubleCtrlIntervalMs": 600}}"#,
        )
        .unwrap();
        assert_eq!(parsed.summon.vk, 0x42);
        assert_eq!(parsed.fifo, SummonHotkey::default_for(HotkeyPurpose::Fifo));
        assert_eq!(parsed.lifo, SummonHotkey::default_for(HotkeyPurpose::Lifo));
        // 旧形式で summon が FIFO既定 → fifo は次点 ctrl+alt+F
        let parsed = Settings::from_json_str(
            r#"{"hotkey": {"summon": "ctrl+shift+KeyF", "doubleCtrlEnabled": true,
                           "doubleCtrlIntervalMs": 400}}"#,
        )
        .unwrap();
        assert_eq!(parsed.summon, SummonHotkey::default_for(HotkeyPurpose::Fifo));
        assert_eq!(
            parsed.fifo,
            SummonHotkey { mods: MOD_CTRL | MOD_ALT, vk: 0x46 }
        );
        // summon が FIFO既定・fifo が他へ移った保存値はそのまま読める
        let parsed = Settings::from_json_str(
            r#"{"hotkey": {"summon": "ctrl+shift+KeyF", "fifo": "ctrl+alt+KeyG",
                           "lifo": "ctrl+shift+KeyL", "doubleCtrlEnabled": true,
                           "doubleCtrlIntervalMs": 400}}"#,
        )
        .unwrap();
        assert_eq!(parsed.summon, SummonHotkey::default_for(HotkeyPurpose::Fifo));
        assert_eq!(
            parsed.fifo,
            SummonHotkey { mods: MOD_CTRL | MOD_ALT, vk: 0x47 }
        );
        assert_eq!(parsed.lifo, SummonHotkey::default_for(HotkeyPurpose::Lifo));
        // 平置き fifo/lifo だけでも受ける
        let parsed = Settings::from_json_str(
            r#"{"fifo": "ctrl+alt+KeyG", "lifo": "alt+shift+KeyH"}"#,
        )
        .unwrap();
        assert_eq!(parsed.fifo.vk, 0x47);
        assert_eq!(parsed.lifo.vk, 0x48);
        assert_eq!(parsed.summon, SummonHotkey::default());
    }

    #[test]
    fn json_hotkey_duplicates_sanitize_by_priority() {
        let parsed = Settings::from_json_str(
            r#"{"hotkey": {"summon": "ctrl+alt+KeyG", "fifo": "ctrl+alt+KeyG",
                           "lifo": "ctrl+alt+KeyG"}}"#,
        )
        .unwrap();
        assert_eq!(parsed.summon.vk, 0x47);
        assert_eq!(parsed.fifo, SummonHotkey::default_for(HotkeyPurpose::Fifo));
        assert_eq!(parsed.lifo, SummonHotkey::default_for(HotkeyPurpose::Lifo));
        // 保存し直しても重複が復活しない
        let reparsed = Settings::from_json_str(&parsed.to_json_string()).unwrap();
        assert_eq!(reparsed, parsed);
    }
}

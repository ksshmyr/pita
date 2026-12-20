//! シェル設定の保持とレジストリ保存（HKCU\Software\pita-native-win32）。
//!
//! TODO(core接続): 設定の永続化を core が持つなら、ここは core の設定型への
//! 変換境界になる。現状はシェル単体で再起動後も効くようレジストリへ置く。
//! 履歴そのものは保存しない（core の DPAPI ファイルが担当）。
//!
//! 自動起動は Windows 標準の Run キー（HKCU\...\CurrentVersion\Run）に
//! `"exe" --autostart` を登録する。現行 Tauri 版の autostart プラグインと
//! 同じ引数規約で、自動起動時はウィンドウを出さず常駐だけする。

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};

pub const AUTOSTART_ARG: &str = "--autostart";

const SETTINGS_KEY: PCWSTR = w!("Software\\pita-native-win32");
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("pita");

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
    fn to_dword(self) -> u32 {
        match self {
            DisplayPosition::Cursor => 0,
            DisplayPosition::Center => 1,
            DisplayPosition::Previous => 2,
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

/// 呼び出しキー（代替キー）。既定 Ctrl+Shift+V。
/// mods は RegisterHotKey の HOT_KEY_MODIFIERS ビット（ALT=1, CTRL=2, SHIFT=4, WIN=8）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SummonHotkey {
    pub mods: u32,
    pub vk: u32,
}

impl Default for SummonHotkey {
    fn default() -> Self {
        Self {
            mods: 0x0002 | 0x0004, // CTRL | SHIFT
            vk: 0x56,              // V
        }
    }
}

impl SummonHotkey {
    pub fn label(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.mods & 0x0002 != 0 {
            parts.push("Ctrl");
        }
        if self.mods & 0x0001 != 0 {
            parts.push("Alt");
        }
        if self.mods & 0x0004 != 0 {
            parts.push("Shift");
        }
        if self.mods & 0x0008 != 0 {
            parts.push("Win");
        }
        let key = vk_label(self.vk);
        if parts.is_empty() {
            key
        } else {
            format!("{}+{}", parts.join("+"), key)
        }
    }

    /// 現行仕様の検証（src/lib/hotkey.ts / parse_summon_hotkey と同じ規則）:
    /// 修飾2つ以上（Shift以外1つ＋F1〜F12は可）、主キーは許可リストのみ、
    /// pita 内部キーと衝突しない。
    pub fn validate(&self) -> Result<(), &'static str> {
        if !vk_allowed(self.vk) {
            return Err("このキーは呼び出しキーに使えません");
        }
        // 内部キー: Ctrl+Shift+X/F/L/Z, Ctrl+V/,/P/Space/Z
        let ctrl_shift = 0x0002 | 0x0004;
        let reserved = (self.mods == ctrl_shift && matches!(self.vk, 0x58 | 0x46 | 0x4C | 0x5A))
            || (self.mods == 0x0002 && matches!(self.vk, 0x56 | 0xBC | 0x50 | 0x20 | 0x5A));
        if reserved {
            return Err("pita内部で使っているキーのため、呼び出しキーにできません");
        }
        let count = [0x0002u32, 0x0001, 0x0004, 0x0008]
            .iter()
            .filter(|m| self.mods & **m != 0)
            .count();
        let is_fkey = (0x70..=0x7B).contains(&self.vk); // F1..F12
        let single_non_shift = count == 1 && self.mods & 0x0004 == 0;
        if count < 2 && !(single_non_shift && is_fkey) {
            return Err("修飾キーを2つ以上組み合わせてください（F1〜F12 のときだけ1つでも可）");
        }
        Ok(())
    }
}

fn vk_allowed(vk: u32) -> bool {
    matches!(vk,
        0x41..=0x5A          // A-Z
        | 0x30..=0x39        // 0-9
        | 0x70..=0x7B        // F1-F12
        | 0x20               // Space
        | 0xBC | 0xBE | 0xBF // , . /
        | 0xBA | 0xDE        // ; '
        | 0xDB | 0xDD        // [ ]
        | 0xBD | 0xBB        // - =
        | 0xDC | 0xC0        // \ `
        | 0x25..=0x28        // 矢印
        | 0x24 | 0x23        // Home End
        | 0x21 | 0x22        // PageUp PageDown
        | 0x2D | 0x2E        // Insert Delete
    )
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

#[derive(Clone, Debug)]
pub struct Settings {
    pub paused: bool,
    pub auto_paste: bool,
    pub display_position: DisplayPosition,
    pub double_ctrl_enabled: bool,
    pub double_ctrl_interval_ms: u64,
    pub summon: SummonHotkey,
    /// 除外パターンの解釈。true=そのままの文字（平文部分一致、既定）、
    /// false=正規表現。アプリ除外と共有する（現行仕様）。
    pub pattern_plain: bool,
    /// 除外する文字列（1行1つ）。
    pub exclude_patterns: String,
    /// 除外するアプリ/ウィンドウ（1行1つ、`app:KeePass.exe` / `title:銀行`）。
    pub app_exclude_rules: String,
    pub sort_mode_dword: u32,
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
            pattern_plain: true,
            exclude_patterns: String::new(),
            app_exclude_rules: String::new(),
            sort_mode_dword: 0,
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_dword(name: PCWSTR) -> Option<u32> {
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

fn read_string(name: PCWSTR) -> Option<String> {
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

fn write_dword(key: HKEY, name: PCWSTR, value: u32) {
    unsafe {
        let _ = RegSetValueExW(key, name, None, REG_DWORD, Some(&value.to_le_bytes()));
    }
}

fn write_string(key: HKEY, name: PCWSTR, value: &str) {
    let units = wide(value);
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    unsafe {
        let _ = RegSetValueExW(key, name, None, REG_SZ, Some(&bytes));
    }
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Settings::default();
        if let Some(v) = read_dword(w!("Paused")) {
            s.paused = v != 0;
        }
        if let Some(v) = read_dword(w!("AutoPaste")) {
            s.auto_paste = v != 0;
        }
        if let Some(v) = read_dword(w!("DisplayPosition")) {
            s.display_position = DisplayPosition::from_dword(v);
        }
        if let Some(v) = read_dword(w!("DoubleCtrlEnabled")) {
            s.double_ctrl_enabled = v != 0;
        }
        if let Some(v) = read_dword(w!("DoubleCtrlIntervalMs")) {
            s.double_ctrl_interval_ms = (v as u64).clamp(150, 1000);
        }
        if let (Some(mods), Some(vk)) = (read_dword(w!("SummonMods")), read_dword(w!("SummonVk")))
        {
            let candidate = SummonHotkey { mods, vk };
            if candidate.validate().is_ok() {
                s.summon = candidate;
            }
        }
        if let Some(v) = read_dword(w!("PatternPlain")) {
            s.pattern_plain = v != 0;
        }
        if let Some(v) = read_string(w!("ExcludePatterns")) {
            s.exclude_patterns = v;
        }
        if let Some(v) = read_string(w!("AppExcludeRules")) {
            s.app_exclude_rules = v;
        }
        if let Some(v) = read_dword(w!("SortMode")) {
            s.sort_mode_dword = v.min(2);
        }
        s
    }

    pub fn save(&self) {
        let Some(key) = open_key(SETTINGS_KEY) else {
            return;
        };
        write_dword(key.0, w!("Paused"), self.paused as u32);
        write_dword(key.0, w!("AutoPaste"), self.auto_paste as u32);
        write_dword(
            key.0,
            w!("DisplayPosition"),
            self.display_position.to_dword(),
        );
        write_dword(
            key.0,
            w!("DoubleCtrlEnabled"),
            self.double_ctrl_enabled as u32,
        );
        write_dword(
            key.0,
            w!("DoubleCtrlIntervalMs"),
            self.double_ctrl_interval_ms.clamp(150, 1000) as u32,
        );
        write_dword(key.0, w!("SummonMods"), self.summon.mods);
        write_dword(key.0, w!("SummonVk"), self.summon.vk);
        write_dword(key.0, w!("PatternPlain"), self.pattern_plain as u32);
        write_string(key.0, w!("ExcludePatterns"), &self.exclude_patterns);
        write_string(key.0, w!("AppExcludeRules"), &self.app_exclude_rules);
        write_dword(key.0, w!("SortMode"), self.sort_mode_dword);
    }
}

fn exe_path() -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len]))
}

pub fn autostart_enabled() -> bool {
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

pub fn set_autostart(enabled: bool) -> bool {
    let Some(key) = open_key(RUN_KEY) else {
        return false;
    };
    if enabled {
        let Some(path) = exe_path() else {
            return false;
        };
        let command = format!("\"{path}\" {AUTOSTART_ARG}");
        write_string(key.0, RUN_VALUE, &command);
        autostart_enabled()
    } else {
        let err = unsafe { RegDeleteValueW(key.0, RUN_VALUE) };
        err == ERROR_SUCCESS || !autostart_enabled()
    }
}

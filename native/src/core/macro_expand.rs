//! 定型文マクロ（クリボーの定型文マクロの狭い範囲） (`macro.ts` の移植)。
//! 編集中・保存時は記法のまま持ち、貼り付け/コピーの実行時にだけ展開する。
//!
//! 記法:
//!   {{date}}                        今日の日付（yyyy/MM/dd）
//!   {{time}}                        現在時刻（HH:mm）
//!   {{datetime}}                    日時（yyyy/MM/dd HH:mm）
//!   {{date:yyyy-MM-dd HH:mm:ss}}    書式指定（: の後ろが書式。時刻のコロンも可）
//!   {{date+1d}} {{time-3h}}         オフセット（単位 y M w d h m s、複合可: +1d+12h）
//!   {{date+1d:yyyy/MM/dd}}          オフセット＋書式
//!   {{clipboard}}                   現在のクリップボード内容を差し込む
//!   {{fifo}}                        FIFO/LIFOキューの次の1件を差し込み、1件消費する
//!   {{fifo:rest}}                   キューの残り全部を改行連結して全部消費する（all も可）
//!   \{{date}}                       エスケープ（記法のまま出す）
//!
//! 書式記号: yyyy yy / MM M（月）/ dd d / HH H（24時）/ hh h（12時）/
//!           mm m（分）/ ss s / EEE（土）/ EEEE（土曜日）/ a（午前・午後）。
//!           '...' で囲むと記号でもそのまま出る。記号でない文字はそのまま。
//! オフセット単位: y=年 M=月 w=週 d=日 h=時 m=分 s=秒（M と m は大文字小文字で区別）。
//!
//! 未知・不正なマクロ、読めないクリップボード、空のキューは、
//! 記法をそのまま残して warnings に理由を返す（貼り付け先で気づけるように）。
//! 差し込んだ内容（クリップボード/FIFOデータ）の中の記法は再展開しない。
//!
//! TS 版との差分:
//! - 基準時刻は `Date` の代わりに [`LocalDateTime`] (ローカル時刻の
//!   年月日時分秒) を引数注入する。Win32 側が `GetLocalTime` 等で作る。
//!   日時演算は暦計算を自前で行い、chrono 等には依存しない。
//! - オフセットが極端で年が 0〜9999 の範囲を外れる場合は invalid 扱い
//!   (TS 版は JS Date の範囲内なら展開できる)。

use super::history::{civil_from_days, days_from_civil};

/// ローカル時刻の年月日時分秒。マクロ展開の基準時刻。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i64,
    pub month: u32,  // 1-12
    pub day: u32,    // 1-31
    pub hour: u32,   // 0-23
    pub minute: u32, // 0-59
    pub second: u32, // 0-59
}

impl LocalDateTime {
    pub fn new(year: i64, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> Self {
        LocalDateTime { year, month, day, hour, minute, second }
    }

    /// 曜日 (0=日 .. 6=土)。1970-01-01 は木曜 (4)。
    fn weekday(&self) -> usize {
        let days = days_from_civil(self.year, self.month, self.day);
        (days + 4).rem_euclid(7) as usize
    }
}

pub struct MacroContext<'a> {
    /// 基準時刻。1回の展開では全マクロ共通
    pub now: LocalDateTime,
    /// 現在のクリップボード内容。None は「読めなかった」
    pub clipboard: Option<&'a str>,
    /// FIFO/LIFOキューの残り（貼る順）。画像などテキストでない項目は None。
    pub fifo: &'a [Option<&'a str>],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroWarningReason {
    Unknown,
    Invalid,
    ClipboardUnavailable,
    FifoEmpty,
    FifoImage,
}

impl MacroWarningReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            MacroWarningReason::Unknown => "unknown",
            MacroWarningReason::Invalid => "invalid",
            MacroWarningReason::ClipboardUnavailable => "clipboard-unavailable",
            MacroWarningReason::FifoEmpty => "fifo-empty",
            MacroWarningReason::FifoImage => "fifo-image",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroWarning {
    /// 展開できなかった記法そのまま（例: {{foo}}）
    pub macro_text: String,
    pub reason: MacroWarningReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroResult {
    pub text: String,
    pub warnings: Vec<MacroWarning>,
    /// キュー先頭から消費した件数（呼び出し側がキューの位置を進める）
    pub fifo_consumed: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MacroInfo {
    /// 未知・不正なものも含め、展開対象の記法があるか
    pub has_macro: bool,
    /// 有効な {{clipboard}} があり、クリップボードを読む必要があるか
    pub needs_clipboard: bool,
    /// 有効な {{fifo}} 系があり、キューを参照する必要があるか
    pub needs_fifo: bool,
}

enum ParsedMacro {
    Date { format: String, offset: Vec<OffsetTerm> },
    Clipboard,
    Fifo { rest: bool },
    Unknown,
    Invalid,
}

struct OffsetTerm {
    amount: i64,
    unit: char,
}

fn default_format(name: &str) -> Option<&'static str> {
    match name {
        "date" => Some("yyyy/MM/dd"),
        "time" => Some("HH:mm"),
        "datetime" => Some("yyyy/MM/dd HH:mm"),
        _ => None,
    }
}

/// `^([+-]\d+[yMwdhms])+$` に一致すれば項に分解する。
fn parse_offset(s: &str) -> Option<Vec<OffsetTerm>> {
    let chars: Vec<char> = s.chars().collect();
    let mut terms = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let sign = match chars[i] {
            '+' => 1i64,
            '-' => -1i64,
            _ => return None,
        };
        i += 1;
        let start = i;
        let mut amount: i64 = 0;
        while i < chars.len() && chars[i].is_ascii_digit() {
            amount = amount.checked_mul(10)?.checked_add(chars[i] as i64 - '0' as i64)?;
            i += 1;
        }
        if i == start || i >= chars.len() {
            return None;
        }
        let unit = chars[i];
        if !"yMwdhms".contains(unit) {
            return None;
        }
        i += 1;
        terms.push(OffsetTerm { amount: sign * amount, unit });
    }
    if terms.is_empty() {
        None
    } else {
        Some(terms)
    }
}

/// {{...}} の中身を解釈する。名前は大文字小文字を区別しない。
fn parse_macro(inner: &str) -> ParsedMacro {
    let trimmed = inner.trim();
    let name_len = trimmed
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_alphabetic())
        .map(|(i, c)| i + c.len_utf8())
        .last()
        .unwrap_or(0);
    if name_len == 0 {
        return ParsedMacro::Invalid;
    }
    let name = trimmed[..name_len].to_lowercase();
    let rest = trimmed[name_len..].trim();

    if let Some(default) = default_format(&name) {
        let (offset_part, format) = match rest.find(':') {
            Some(colon) => (rest[..colon].trim(), rest[colon + 1..].trim().to_string()),
            None => (rest, default.to_string()),
        };
        if format.is_empty() {
            return ParsedMacro::Invalid;
        }
        let offset = if offset_part.is_empty() {
            Vec::new()
        } else {
            match parse_offset(offset_part) {
                Some(terms) => terms,
                None => return ParsedMacro::Invalid,
            }
        };
        return ParsedMacro::Date { format, offset };
    }

    if name == "clipboard" {
        return if rest.is_empty() {
            ParsedMacro::Clipboard
        } else {
            ParsedMacro::Invalid
        };
    }

    if name == "fifo" {
        return match rest {
            "" | ":next" => ParsedMacro::Fifo { rest: false },
            ":rest" | ":all" => ParsedMacro::Fifo { rest: true },
            _ => ParsedMacro::Invalid,
        };
    }

    ParsedMacro::Unknown
}

// \{{ はエスケープ。走査前にプレースホルダへ退避し、最後に戻す。
// プレースホルダは通常の定型文に現れない制御文字を使う。
const ESCAPED_OPEN: &str = "\u{0}pita-macro-open\u{0}";

/// `\{\{([^{}]*)\}\}` に一致する箇所を (開始, 終了, 中身) で列挙する。
fn scan_macros(text: &str) -> Vec<(usize, usize, &str)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            // 中身は { } を含まない
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] != b'{' && bytes[j] != b'}' {
                j += 1;
            }
            if j + 1 < bytes.len() && bytes[j] == b'}' && bytes[j + 1] == b'}' {
                found.push((i, j + 2, &text[i + 2..j]));
                i = j + 2;
                continue;
            }
        }
        i += 1;
    }
    found
}

/// 展開前に、クリップボード読みやキュー参照が要るかを判定する。
pub fn inspect_macros(text: &str) -> MacroInfo {
    let unescaped = text.replace("\\{{", ESCAPED_OPEN);
    let mut info = MacroInfo::default();
    for (_, _, inner) in scan_macros(&unescaped) {
        info.has_macro = true;
        match parse_macro(inner) {
            ParsedMacro::Clipboard => info.needs_clipboard = true,
            ParsedMacro::Fifo { .. } => info.needs_fifo = true,
            _ => {}
        }
    }
    info
}

fn days_in_month(year: i64, month: u32) -> u32 {
    let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    (days_from_civil(next_year, next_month, 1) - days_from_civil(year, month, 1)) as u32
}

/// 月・年の加減。月末日は移動先の月末で丸める（1/31 +1M → 2/28）。
fn add_months(date: &mut LocalDateTime, months: i64) -> Option<()> {
    let total = (date.year.checked_mul(12)?)
        .checked_add(date.month as i64 - 1)?
        .checked_add(months)?;
    let year = total.div_euclid(12);
    let month = (total.rem_euclid(12) + 1) as u32;
    date.day = date.day.min(days_in_month(year, month));
    date.year = year;
    date.month = month;
    Some(())
}

fn apply_offset(now: LocalDateTime, offset: &[OffsetTerm]) -> Option<LocalDateTime> {
    let mut date = now;
    for term in offset {
        match term.unit {
            'y' => add_months(&mut date, term.amount.checked_mul(12)?)?,
            'M' => add_months(&mut date, term.amount)?,
            'w' | 'd' | 'h' | 'm' | 's' => {
                let seconds = match term.unit {
                    'w' => term.amount.checked_mul(7 * 86400)?,
                    'd' => term.amount.checked_mul(86400)?,
                    'h' => term.amount.checked_mul(3600)?,
                    'm' => term.amount.checked_mul(60)?,
                    _ => term.amount,
                };
                let days = days_from_civil(date.year, date.month, date.day);
                let day_seconds =
                    date.hour as i64 * 3600 + date.minute as i64 * 60 + date.second as i64;
                let total = days
                    .checked_mul(86400)?
                    .checked_add(day_seconds)?
                    .checked_add(seconds)?;
                let (year, month, day) = civil_from_days(total.div_euclid(86400));
                let secs = total.rem_euclid(86400);
                date = LocalDateTime {
                    year,
                    month,
                    day,
                    hour: (secs / 3600) as u32,
                    minute: ((secs % 3600) / 60) as u32,
                    second: (secs % 60) as u32,
                };
            }
            _ => unreachable!(),
        }
    }
    if !(0..=9999).contains(&date.year) {
        return None;
    }
    Some(date)
}

const WEEKDAYS: [&str; 7] = ["日", "月", "火", "水", "木", "金", "土"];

fn pad2(n: u32) -> String {
    format!("{n:02}")
}

/// 書式記号を置換する。長い記号から先に見る（EEEE > EEE、yyyy > yy）。
fn format_date(date: &LocalDateTime, format: &str) -> String {
    let hour12 = if date.hour % 12 == 0 { 12 } else { date.hour % 12 };
    let tokens: [(&str, String); 17] = [
        ("yyyy", format!("{:04}", date.year)),
        ("EEEE", format!("{}曜日", WEEKDAYS[date.weekday()])),
        ("EEE", WEEKDAYS[date.weekday()].to_string()),
        ("yy", pad2((date.year.rem_euclid(100)) as u32)),
        ("MM", pad2(date.month)),
        ("dd", pad2(date.day)),
        ("HH", pad2(date.hour)),
        ("hh", pad2(hour12)),
        ("mm", pad2(date.minute)),
        ("ss", pad2(date.second)),
        ("M", date.month.to_string()),
        ("d", date.day.to_string()),
        ("H", date.hour.to_string()),
        ("h", hour12.to_string()),
        ("m", date.minute.to_string()),
        ("s", date.second.to_string()),
        ("a", if date.hour < 12 { "午前".into() } else { "午後".into() }),
    ];
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            match chars[i + 1..].iter().position(|c| *c == '\'') {
                None => {
                    out.extend(&chars[i + 1..]);
                    break;
                }
                Some(rel_end) => {
                    out.extend(&chars[i + 1..i + 1 + rel_end]);
                    i = i + 1 + rel_end + 1;
                    continue;
                }
            }
        }
        let rest: String = chars[i..].iter().collect();
        match tokens.iter().find(|(symbol, _)| rest.starts_with(symbol)) {
            Some((symbol, value)) => {
                out.push_str(value);
                i += symbol.len();
            }
            None => {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    out
}

/// 定型文のマクロを展開する純粋関数。
/// now・clipboard・fifo は引数注入（テストと実行経路の分離のため）。
pub fn expand_macros(text: &str, context: &MacroContext) -> MacroResult {
    let fifo = context.fifo;
    let mut warnings = Vec::new();
    let mut fifo_consumed = 0usize;

    let unescaped = text.replace("\\{{", ESCAPED_OPEN);
    let mut expanded = String::new();
    let mut last = 0usize;
    for (start, end, inner) in scan_macros(&unescaped) {
        expanded.push_str(&unescaped[last..start]);
        let raw = &unescaped[start..end];
        let replacement: String = match parse_macro(inner) {
            ParsedMacro::Date { format, offset } => {
                match apply_offset(context.now, &offset) {
                    Some(date) => format_date(&date, &format),
                    None => {
                        warnings.push(MacroWarning {
                            macro_text: raw.to_string(),
                            reason: MacroWarningReason::Invalid,
                        });
                        raw.to_string()
                    }
                }
            }
            ParsedMacro::Clipboard => match context.clipboard {
                Some(clipboard) => clipboard.to_string(),
                None => {
                    warnings.push(MacroWarning {
                        macro_text: raw.to_string(),
                        reason: MacroWarningReason::ClipboardUnavailable,
                    });
                    raw.to_string()
                }
            },
            ParsedMacro::Fifo { rest } => {
                let remaining = &fifo[fifo_consumed.min(fifo.len())..];
                if remaining.is_empty() {
                    warnings.push(MacroWarning {
                        macro_text: raw.to_string(),
                        reason: MacroWarningReason::FifoEmpty,
                    });
                    raw.to_string()
                } else if !rest {
                    match remaining[0] {
                        Some(next) => {
                            fifo_consumed += 1;
                            next.to_string()
                        }
                        None => {
                            warnings.push(MacroWarning {
                                macro_text: raw.to_string(),
                                reason: MacroWarningReason::FifoImage,
                            });
                            raw.to_string()
                        }
                    }
                } else {
                    let texts: Vec<&str> = remaining.iter().flatten().copied().collect();
                    if texts.is_empty() {
                        warnings.push(MacroWarning {
                            macro_text: raw.to_string(),
                            reason: MacroWarningReason::FifoImage,
                        });
                        raw.to_string()
                    } else {
                        if texts.len() < remaining.len() {
                            warnings.push(MacroWarning {
                                macro_text: raw.to_string(),
                                reason: MacroWarningReason::FifoImage,
                            });
                        }
                        fifo_consumed += remaining.len();
                        texts.join("\n")
                    }
                }
            }
            ParsedMacro::Unknown => {
                warnings.push(MacroWarning {
                    macro_text: raw.to_string(),
                    reason: MacroWarningReason::Unknown,
                });
                raw.to_string()
            }
            ParsedMacro::Invalid => {
                warnings.push(MacroWarning {
                    macro_text: raw.to_string(),
                    reason: MacroWarningReason::Invalid,
                });
                raw.to_string()
            }
        };
        expanded.push_str(&replacement);
        last = end;
    }
    expanded.push_str(&unescaped[last..]);

    MacroResult {
        text: expanded.replace(ESCAPED_OPEN, "{{"),
        warnings,
        fifo_consumed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-12-19 は土曜日
    fn now() -> LocalDateTime {
        LocalDateTime::new(2026, 12, 19, 9, 5, 3)
    }

    fn ctx(now: LocalDateTime) -> MacroContext<'static> {
        MacroContext { now, clipboard: None, fifo: &[] }
    }

    fn expand(text: &str) -> MacroResult {
        expand_macros(text, &ctx(now()))
    }

    // --- 日時マクロ ---

    #[test]
    fn date_time_datetime_defaults() {
        assert_eq!(expand("{{date}}").text, "2026/12/19");
        assert_eq!(expand("{{time}}").text, "09:05");
        assert_eq!(expand("{{datetime}}").text, "2026/12/19 09:05");
    }

    #[test]
    fn custom_format_with_colons() {
        assert_eq!(expand("{{date:yyyy-MM-dd HH:mm:ss}}").text, "2026-12-19 09:05:03");
        assert_eq!(expand("{{date:yyyy年M月d日}}").text, "2026年12月19日");
        assert_eq!(expand("{{date:yy/M/d H:m:s}}").text, "26/12/19 9:5:3");
    }

    #[test]
    fn weekday_ampm_and_12h() {
        assert_eq!(expand("{{date:EEE}}").text, "土");
        assert_eq!(expand("{{date:EEEE}}").text, "土曜日");
        assert_eq!(expand("{{time:a hh:mm}}").text, "午前 09:05");
        let pm = ctx(LocalDateTime::new(2026, 12, 19, 15, 5, 0));
        assert_eq!(expand_macros("{{time:a h:mm}}", &pm).text, "午後 3:05");
        let midnight = ctx(LocalDateTime::new(2026, 12, 19, 0, 5, 0));
        assert_eq!(expand_macros("{{time:h:mm}}", &midnight).text, "12:05");
    }

    #[test]
    fn quoted_format_literals() {
        assert_eq!(expand("{{date:yyyy/MM/dd'T'HH:mm}}").text, "2026/12/19T09:05");
        assert_eq!(expand("{{date:'date:' yyyy}}").text, "date: 2026");
    }

    #[test]
    fn offsets() {
        assert_eq!(expand("{{date+1d}}").text, "2026/12/20");
        assert_eq!(expand("{{date-1d}}").text, "2026/12/18");
        assert_eq!(expand("{{time-3h}}").text, "06:05");
        assert_eq!(expand("{{date+1w}}").text, "2026/12/26");
        assert_eq!(expand("{{time+30m}}").text, "09:35");
        assert_eq!(expand("{{time-90s:HH:mm:ss}}").text, "09:03:33");
    }

    #[test]
    fn offset_with_format_and_compound() {
        assert_eq!(expand("{{date+1d:yyyy/MM/dd HH:mm}}").text, "2026/12/20 09:05");
        assert_eq!(expand("{{datetime+1d+12h}}").text, "2026/12/20 21:05");
        assert_eq!(expand("{{date+1d-2h:MM/dd HH:mm}}").text, "12/20 07:05");
    }

    #[test]
    fn month_year_offsets_clamp_to_month_end() {
        let jan31 = ctx(LocalDateTime::new(2026, 1, 31, 9, 0, 0));
        assert_eq!(expand_macros("{{date+1M}}", &jan31).text, "2026/02/28");
        let leap = ctx(LocalDateTime::new(2028, 2, 29, 9, 0, 0));
        assert_eq!(expand_macros("{{date+1y}}", &leap).text, "2029/02/28");
        assert_eq!(expand("{{date-1M}}").text, "2026/11/19");
    }

    #[test]
    fn offset_crosses_year_boundary() {
        let nye = ctx(LocalDateTime::new(2026, 12, 31, 23, 30, 0));
        assert_eq!(expand_macros("{{datetime+1h}}", &nye).text, "2027/01/01 00:30");
    }

    #[test]
    fn spaces_and_uppercase_name_allowed() {
        assert_eq!(expand("{{ date }}").text, "2026/12/19");
        assert_eq!(expand("{{DATE}}").text, "2026/12/19");
        assert_eq!(expand("{{date +1d : yyyy/MM/dd}}").text, "2026/12/20");
    }

    #[test]
    fn same_now_within_one_expansion() {
        let result = expand("{{date}} {{time}} {{date+1d}}");
        assert_eq!(result.text, "2026/12/19 09:05 2026/12/20");
        assert!(result.warnings.is_empty());
    }

    // --- クリップボード差し込み ---

    fn ctx_clip<'a>(clipboard: Option<&'a str>) -> MacroContext<'a> {
        MacroContext { now: now(), clipboard, fifo: &[] }
    }

    #[test]
    fn clipboard_inserted() {
        let result = expand_macros("件名: {{clipboard}} です", &ctx_clip(Some("請求書")));
        assert_eq!(result.text, "件名: 請求書 です");
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn empty_clipboard_expands_to_empty() {
        let result = expand_macros("[{{clipboard}}]", &ctx_clip(Some("")));
        assert_eq!(result.text, "[]");
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn unavailable_clipboard_keeps_macro_and_warns() {
        let result = expand_macros("[{{clipboard}}]", &ctx_clip(None));
        assert_eq!(result.text, "[{{clipboard}}]");
        assert_eq!(
            result.warnings,
            [MacroWarning {
                macro_text: "{{clipboard}}".into(),
                reason: MacroWarningReason::ClipboardUnavailable
            }]
        );
    }

    #[test]
    fn inserted_clipboard_not_reexpanded() {
        let result = expand_macros("{{clipboard}}", &ctx_clip(Some("{{date}}")));
        assert_eq!(result.text, "{{date}}");
    }

    #[test]
    fn clipboard_used_multiple_times() {
        let result = expand_macros("{{clipboard}}/{{clipboard}}", &ctx_clip(Some("甲")));
        assert_eq!(result.text, "甲/甲");
    }

    // --- FIFO差し込み ---

    fn ctx_fifo<'a>(fifo: &'a [Option<&'a str>]) -> MacroContext<'a> {
        MacroContext { now: now(), clipboard: None, fifo }
    }

    #[test]
    fn fifo_next_consumes_one() {
        let fifo = [Some("田中"), Some("佐藤")];
        let result = expand_macros("宛先: {{fifo}}", &ctx_fifo(&fifo));
        assert_eq!(result.text, "宛先: 田中");
        assert_eq!(result.fifo_consumed, 1);
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn fifo_multiple_consumes_in_order() {
        let fifo = [Some("田中"), Some("佐藤"), Some("鈴木")];
        let result = expand_macros("{{fifo}} と {{fifo}}", &ctx_fifo(&fifo));
        assert_eq!(result.text, "田中 と 佐藤");
        assert_eq!(result.fifo_consumed, 2);
    }

    #[test]
    fn fifo_rest_joins_and_consumes_all() {
        let fifo = [Some("甲"), Some("乙"), Some("丙")];
        let result = expand_macros("一覧:\n{{fifo:rest}}", &ctx_fifo(&fifo));
        assert_eq!(result.text, "一覧:\n甲\n乙\n丙");
        assert_eq!(result.fifo_consumed, 3);
    }

    #[test]
    fn fifo_all_alias_and_next_then_rest() {
        let fifo = [Some("甲"), Some("乙"), Some("丙")];
        let result = expand_macros("{{fifo}} / {{fifo:all}}", &ctx_fifo(&fifo));
        assert_eq!(result.text, "甲 / 乙\n丙");
        assert_eq!(result.fifo_consumed, 3);
    }

    #[test]
    fn fifo_empty_keeps_macro_and_warns() {
        let fifo: [Option<&str>; 0] = [];
        let result = expand_macros("[{{fifo}}]", &ctx_fifo(&fifo));
        assert_eq!(result.text, "[{{fifo}}]");
        assert_eq!(result.fifo_consumed, 0);
        assert_eq!(
            result.warnings,
            [MacroWarning { macro_text: "{{fifo}}".into(), reason: MacroWarningReason::FifoEmpty }]
        );
        let rest = expand_macros("[{{fifo:rest}}]", &ctx_fifo(&fifo));
        assert_eq!(rest.text, "[{{fifo:rest}}]");
        assert_eq!(
            rest.warnings,
            [MacroWarning {
                macro_text: "{{fifo:rest}}".into(),
                reason: MacroWarningReason::FifoEmpty
            }]
        );
    }

    #[test]
    fn fifo_shortage_keeps_rest() {
        let fifo = [Some("甲")];
        let result = expand_macros("{{fifo}} {{fifo}}", &ctx_fifo(&fifo));
        assert_eq!(result.text, "甲 {{fifo}}");
        assert_eq!(result.fifo_consumed, 1);
        assert_eq!(result.warnings.len(), 1);
    }

    #[test]
    fn fifo_image_next_not_consumed() {
        let fifo = [None, Some("甲")];
        let result = expand_macros("[{{fifo}}]", &ctx_fifo(&fifo));
        assert_eq!(result.text, "[{{fifo}}]");
        assert_eq!(result.fifo_consumed, 0);
        assert_eq!(
            result.warnings,
            [MacroWarning { macro_text: "{{fifo}}".into(), reason: MacroWarningReason::FifoImage }]
        );
    }

    #[test]
    fn fifo_rest_skips_images_but_consumes_them() {
        let fifo = [Some("甲"), None, Some("乙")];
        let result = expand_macros("{{fifo:rest}}", &ctx_fifo(&fifo));
        assert_eq!(result.text, "甲\n乙");
        assert_eq!(result.fifo_consumed, 3);
        assert_eq!(
            result.warnings,
            [MacroWarning {
                macro_text: "{{fifo:rest}}".into(),
                reason: MacroWarningReason::FifoImage
            }]
        );
    }

    #[test]
    fn fifo_rest_images_only_keeps_macro() {
        let fifo = [None];
        let result = expand_macros("[{{fifo:rest}}]", &ctx_fifo(&fifo));
        assert_eq!(result.text, "[{{fifo:rest}}]");
        assert_eq!(result.fifo_consumed, 0);
        assert_eq!(
            result.warnings,
            [MacroWarning {
                macro_text: "{{fifo:rest}}".into(),
                reason: MacroWarningReason::FifoImage
            }]
        );
    }

    #[test]
    fn inserted_fifo_not_reexpanded() {
        let fifo = [Some("{{date}}")];
        let result = expand_macros("{{fifo}}", &ctx_fifo(&fifo));
        assert_eq!(result.text, "{{date}}");
    }

    // --- 未知・不正なマクロ ---

    #[test]
    fn unknown_macro_kept_and_warned() {
        let result = expand("{{foo}} {{date}}");
        assert_eq!(result.text, "{{foo}} 2026/12/19");
        assert_eq!(
            result.warnings,
            [MacroWarning { macro_text: "{{foo}}".into(), reason: MacroWarningReason::Unknown }]
        );
    }

    #[test]
    fn invalid_macros_kept_and_warned() {
        let cases = [
            "{{date+1x}}",
            "{{date+1}}",
            "{{date1d}}",
            "{{date:}}",
            "{{clipboard:foo}}",
            "{{clipboard+1d}}",
            "{{fifo:foo}}",
            "{{fifo+1}}",
            "{{}}",
            "{{ }}",
        ];
        let fifo = [Some("乙")];
        let context = MacroContext { now: now(), clipboard: Some("甲"), fifo: &fifo };
        for macro_text in cases {
            let result = expand_macros(macro_text, &context);
            assert_eq!(result.text, macro_text, "{macro_text}");
            assert_eq!(result.warnings.len(), 1, "{macro_text}");
            assert_eq!(result.fifo_consumed, 0, "{macro_text}");
        }
    }

    #[test]
    fn unclosed_braces_kept_without_warning() {
        let result = expand("{{date と {date} と }}");
        assert_eq!(result.text, "{{date と {date} と }}");
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn escaped_macro_stays_literal() {
        let result = expand("\\{{date}} は {{date}}");
        assert_eq!(result.text, "{{date}} は 2026/12/19");
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn plain_text_unchanged() {
        let result = expand("普通の定型文です。");
        assert_eq!(
            result,
            MacroResult { text: "普通の定型文です。".into(), warnings: vec![], fifo_consumed: 0 }
        );
    }

    // --- inspectMacros ---

    #[test]
    fn inspect_detects_needs() {
        assert_eq!(inspect_macros("普通の文"), MacroInfo::default());
        assert_eq!(
            inspect_macros("{{date}}"),
            MacroInfo { has_macro: true, needs_clipboard: false, needs_fifo: false }
        );
        assert_eq!(
            inspect_macros("{{clipboard}} と {{fifo:rest}}"),
            MacroInfo { has_macro: true, needs_clipboard: true, needs_fifo: true }
        );
    }

    #[test]
    fn inspect_unknown_has_macro_but_no_needs() {
        assert_eq!(
            inspect_macros("{{foo}} {{clipboard:x}}"),
            MacroInfo { has_macro: true, needs_clipboard: false, needs_fifo: false }
        );
    }

    #[test]
    fn inspect_escaped_is_not_macro() {
        assert!(!inspect_macros("\\{{clipboard}}").has_macro);
    }
}

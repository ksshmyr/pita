//! アプリ / ウィンドウ単位の除外 (`app-exclude.ts` の移植):
//! パスワードマネージャーや銀行サイト等、コピー元そのものを指定して
//! 履歴に残さないための判定。
//!
//! コピー元（実行ファイル名・ウィンドウタイトル）は Win32 側が
//! クリップボード変化の瞬間に取得して渡す。取得失敗時は source 不明
//! として素通しする（誤って通常のコピーを捨てない、exclude と同じ方針）。
//!
//! 照合形式は既存の文字列除外に合わせ、[`PatternMode`] を共有する:
//! - Plain: 大文字小文字を区別しない部分一致（既定）
//! - Regex: 正規表現。ただし実行ファイル名・タイトルは Windows の
//!   名前なので、文字列除外と違い大文字小文字を区別しない
//!
//! TS 版との差分:
//! - ルール id は `crypto.randomUUID()` の代わりに時刻+連番で作る
//!   (一意性だけが要件で、形式には依存していない)。
//! - `parse_clipboard_source` は `unknown` の代わりに
//!   `serde_json::Value` を受ける。Win32 直結では構造体を直接渡せるため、
//!   これは保存値・移行データの検証用に残す。

use super::exclude::PatternMode;
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardSource {
    /// コピー元の実行ファイル名（例: "KeePass.exe"）。取得できなければ None
    pub process_name: Option<String>,
    /// コピー元ウィンドウのタイトル。取得できなければ None
    pub window_title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppExcludeKind {
    /// 実行ファイル名
    App,
    /// ウィンドウタイトル
    Title,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppExcludeRule {
    pub id: String,
    pub kind: AppExcludeKind,
    pub pattern: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppExcludeDecision {
    pub excluded: bool,
    /// 当たったルール（設定画面の警告や将来の通知用）
    pub rule: Option<AppExcludeRule>,
}

/// 保存・表示が際限なく増えないための上限
const MAX_RULES: usize = 100;

static RULE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn new_rule_id() -> String {
    let n = RULE_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("rule-{nanos}-{n}")
}

pub fn create_app_exclude_rule(kind: AppExcludeKind) -> AppExcludeRule {
    AppExcludeRule {
        id: new_rule_id(),
        kind,
        pattern: String::new(),
    }
}

/// アプリ指定をフルパスで書かれても効くよう、平文モードでは
/// ファイル名部分だけを取り出す（"C:\...\KeePass.exe" → "KeePass.exe"）。
/// 正規表現モードではパターンを書き換えない。
fn plain_needle(rule: &AppExcludeRule) -> String {
    let pattern = rule.pattern.trim();
    if rule.kind != AppExcludeKind::App {
        return pattern.to_lowercase();
    }
    let base = pattern
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .last()
        .unwrap_or(pattern);
    base.to_lowercase()
}

fn rule_matches(rule: &AppExcludeRule, source: &ClipboardSource, pattern_mode: PatternMode) -> bool {
    let target = match rule.kind {
        AppExcludeKind::App => source.process_name.as_deref(),
        AppExcludeKind::Title => source.window_title.as_deref(),
    };
    let Some(target) = target.filter(|t| !t.trim().is_empty()) else {
        return false;
    };
    if rule.pattern.trim().is_empty() {
        return false;
    }
    if pattern_mode == PatternMode::Plain {
        return target.to_lowercase().contains(&plain_needle(rule));
    }
    match RegexBuilder::new(&rule.pattern).case_insensitive(true).build() {
        Ok(re) => re.is_match(target),
        // 壊れたパターンは無視する（設定画面で警告する）
        Err(_) => false,
    }
}

/// コピー元が除外ルールに当たるか判定する。
/// source 不明（None / フィールド欠け）のルールは当たらない。
pub fn check_app_excluded(
    source: Option<&ClipboardSource>,
    rules: Option<&[AppExcludeRule]>,
    pattern_mode: PatternMode,
) -> AppExcludeDecision {
    let (Some(source), Some(rules)) = (source, rules) else {
        return AppExcludeDecision { excluded: false, rule: None };
    };
    if rules.is_empty() {
        return AppExcludeDecision { excluded: false, rule: None };
    }
    for rule in rules {
        if rule_matches(rule, source, pattern_mode) {
            return AppExcludeDecision {
                excluded: true,
                rule: Some(rule.clone()),
            };
        }
    }
    AppExcludeDecision { excluded: false, rule: None }
}

/// 正規表現として読めないルール（設定画面の警告用）。平文モードでは常に空。
pub fn invalid_app_exclude_rules(
    rules: &[AppExcludeRule],
    pattern_mode: PatternMode,
) -> Vec<AppExcludeRule> {
    if pattern_mode != PatternMode::Regex {
        return Vec::new();
    }
    rules
        .iter()
        .filter(|rule| {
            !rule.pattern.trim().is_empty()
                && RegexBuilder::new(&rule.pattern)
                    .case_insensitive(true)
                    .build()
                    .is_err()
        })
        .cloned()
        .collect()
}

fn clean_field(value: Option<&serde_json::Value>) -> Option<String> {
    value
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

/// イベント payload 相当の JSON を検証して取り出す。
/// 旧形式（payload なし）や壊れた値は None = source 不明として素通しする。
pub fn parse_clipboard_source(payload: Option<&serde_json::Value>) -> Option<ClipboardSource> {
    let record = payload?.as_object()?;
    let process_name = clean_field(record.get("processName"));
    let window_title = clean_field(record.get("windowTitle"));
    if process_name.is_none() && window_title.is_none() {
        return None;
    }
    Some(ClipboardSource { process_name, window_title })
}

/// 保存したルール一覧を復元する。
/// 壊れた保存値で設定画面ごと落ちないよう、不正な要素は落とす。
/// 編集中の空パターンは残す（追加直後の行が再読込で消えないように）。
pub fn parse_app_exclude_rules(raw: Option<&str>) -> Vec<AppExcludeRule> {
    let Some(raw) = raw.filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let Some(entries) = parsed.as_array() else {
        return Vec::new();
    };
    let mut rules = Vec::new();
    for entry in entries {
        if rules.len() >= MAX_RULES {
            break;
        }
        let Some(record) = entry.as_object() else {
            continue;
        };
        let kind = match record.get("kind").and_then(|v| v.as_str()) {
            Some("app") => AppExcludeKind::App,
            Some("title") => AppExcludeKind::Title,
            _ => continue,
        };
        let Some(pattern) = record.get("pattern").and_then(|v| v.as_str()) else {
            continue;
        };
        let id = record
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(new_rule_id);
        rules.push(AppExcludeRule {
            id,
            kind,
            pattern: pattern.to_string(),
        });
    }
    rules
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(pattern: &str) -> AppExcludeRule {
        AppExcludeRule {
            id: format!("app-{pattern}"),
            kind: AppExcludeKind::App,
            pattern: pattern.to_string(),
        }
    }

    fn title(pattern: &str) -> AppExcludeRule {
        AppExcludeRule {
            id: format!("title-{pattern}"),
            kind: AppExcludeKind::Title,
            pattern: pattern.to_string(),
        }
    }

    fn source(process: Option<&str>, title_: Option<&str>) -> ClipboardSource {
        ClipboardSource {
            process_name: process.map(str::to_string),
            window_title: title_.map(str::to_string),
        }
    }

    fn check_plain(src: &ClipboardSource, rules: &[AppExcludeRule]) -> AppExcludeDecision {
        check_app_excluded(Some(src), Some(rules), PatternMode::Plain)
    }

    // --- 平文（部分一致）が既定 ---

    #[test]
    fn plain_app_substring_case_insensitive() {
        let src = source(Some("KeePass.exe"), Some("Database.kdbx - KeePass"));
        assert_eq!(
            check_plain(&src, &[app("keepass")]),
            AppExcludeDecision { excluded: true, rule: Some(app("keepass")) }
        );
        assert!(check_plain(&src, &[app("KeePass.exe")]).excluded);
        assert!(!check_plain(&src, &[app("1password")]).excluded);
    }

    #[test]
    fn plain_title_substring() {
        let src = source(Some("chrome.exe"), Some("○○銀行 ログイン - Google Chrome"));
        assert!(check_plain(&src, &[title("銀行")]).excluded);
        assert!(!check_plain(&src, &[title("証券")]).excluded);
    }

    #[test]
    fn app_rule_does_not_match_title_and_vice_versa() {
        let src = source(Some("chrome.exe"), Some("KeePass の使い方"));
        assert!(!check_plain(&src, &[app("keepass")]).excluded);
        assert!(!check_plain(&src, &[title("chrome.exe")]).excluded);
    }

    #[test]
    fn plain_regex_symbols_are_literal() {
        let src = source(Some("axb.exe"), Some("a(b"));
        assert!(!check_plain(&src, &[app("a.b")]).excluded);
        assert!(check_plain(&source(Some("a.b.exe"), None), &[app("a.b")]).excluded);
        assert!(check_plain(&src, &[title("a(b")]).excluded);
    }

    #[test]
    fn plain_full_path_app_rule_matches_basename() {
        let src = source(Some("KeePass.exe"), None);
        assert!(check_plain(&src, &[app(r"C:\Program Files\KeePass\KeePass.exe")]).excluded);
        assert!(check_plain(&src, &[app("C:/Tools/KeePass.exe")]).excluded);
    }

    #[test]
    fn blank_rules_ignored() {
        let src = source(Some("KeePass.exe"), Some("KeePass"));
        assert!(!check_plain(&src, &[app(""), app("   "), title("")]).excluded);
        assert!(!check_plain(&src, &[]).excluded);
        assert!(!check_app_excluded(Some(&src), None, PatternMode::Plain).excluded);
    }

    // --- source不明は素通し ---

    #[test]
    fn unknown_source_not_excluded() {
        let rules = [app("keepass"), title("銀行")];
        assert!(!check_app_excluded(None, Some(&rules), PatternMode::Plain).excluded);
        let empty = source(None, None);
        assert!(!check_plain(&empty, &rules).excluded);
    }

    #[test]
    fn missing_field_rule_does_not_match() {
        let rules = [app("keepass"), title("銀行")];
        assert!(!check_plain(&source(None, Some("通常のメモ")), &rules).excluded);
        assert!(!check_plain(&source(Some("notepad.exe"), None), &rules).excluded);
        assert!(!check_plain(&source(Some(""), Some("")), &rules).excluded);
    }

    // --- 正規表現モード ---

    #[test]
    fn regex_mode_case_insensitive() {
        let src = source(Some("KeePass.exe"), Some("○○銀行 ログイン"));
        let check = |rules: &[AppExcludeRule]| {
            check_app_excluded(Some(&src), Some(rules), PatternMode::Regex).excluded
        };
        assert!(check(&[app(r"^keepass\.exe$")]));
        assert!(!check(&[app("^keepass$")]));
        assert!(check(&[title("銀行.*ログイン")]));
    }

    #[test]
    fn broken_regex_ignored_and_reported() {
        let src = source(Some("KeePass.exe"), None);
        assert!(
            !check_app_excluded(Some(&src), Some(&[app("([")]), PatternMode::Regex).excluded
        );
        assert_eq!(
            invalid_app_exclude_rules(&[app("(["), title("^ok"), app("")], PatternMode::Regex),
            [app("([")]
        );
        // 平文モードでは記号も通常の文字なので警告しない
        assert!(invalid_app_exclude_rules(&[app("([")], PatternMode::Plain).is_empty());
    }

    // --- parseClipboardSource ---

    #[test]
    fn parse_source_extracts_fields() {
        let payload = serde_json::json!({"processName": "KeePass.exe", "windowTitle": "KeePass"});
        assert_eq!(
            parse_clipboard_source(Some(&payload)),
            Some(source(Some("KeePass.exe"), Some("KeePass")))
        );
        let payload = serde_json::json!({"processName": "notepad.exe", "windowTitle": null});
        assert_eq!(
            parse_clipboard_source(Some(&payload)),
            Some(source(Some("notepad.exe"), None))
        );
    }

    #[test]
    fn parse_source_broken_is_none() {
        assert_eq!(parse_clipboard_source(None), None);
        let payload = serde_json::json!("KeePass.exe");
        assert_eq!(parse_clipboard_source(Some(&payload)), None);
        let payload = serde_json::json!({"processName": 42, "windowTitle": {}});
        assert_eq!(parse_clipboard_source(Some(&payload)), None);
        let payload = serde_json::json!({"processName": "", "windowTitle": "  "});
        assert_eq!(parse_clipboard_source(Some(&payload)), None);
    }

    // --- parseAppExcludeRules ---

    #[test]
    fn parse_rules_round_trip() {
        let rules = vec![app("keepass"), title("銀行")];
        let raw = serde_json::to_string(&rules).unwrap();
        assert_eq!(parse_app_exclude_rules(Some(&raw)), rules);
    }

    #[test]
    fn parse_rules_broken_is_empty() {
        assert!(parse_app_exclude_rules(None).is_empty());
        assert!(parse_app_exclude_rules(Some("")).is_empty());
        assert!(parse_app_exclude_rules(Some("{broken")).is_empty());
        assert!(parse_app_exclude_rules(Some(r#"{"kind":"app"}"#)).is_empty());
    }

    #[test]
    fn parse_rules_drops_invalid_and_fills_id() {
        let raw = serde_json::json!([
            {"kind": "app", "pattern": "keepass"},
            {"kind": "unknown", "pattern": "x"},
            {"kind": "title", "pattern": 42},
            "keepass",
            {"id": "blank", "kind": "app", "pattern": ""},
        ])
        .to_string();
        let parsed = parse_app_exclude_rules(Some(&raw));
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].kind, AppExcludeKind::App);
        assert_eq!(parsed[0].pattern, "keepass");
        assert!(!parsed[0].id.is_empty());
        assert_eq!(
            parsed[1],
            AppExcludeRule { id: "blank".into(), kind: AppExcludeKind::App, pattern: String::new() }
        );
    }

    #[test]
    fn create_rule_has_unique_id_and_empty_pattern() {
        let a = create_app_exclude_rule(AppExcludeKind::App);
        let b = create_app_exclude_rule(AppExcludeKind::Title);
        assert_eq!(a.kind, AppExcludeKind::App);
        assert_eq!(a.pattern, "");
        assert_eq!(b.kind, AppExcludeKind::Title);
        assert_ne!(a.id, b.id);
    }
}

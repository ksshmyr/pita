//! 除外ルール: パスワード等を履歴に残さないための既定判定 (`exclude.ts` の移植)。
//!
//! 土台は CopyQ の「secret 形式の既定無視」。形式ベースの無視
//! （ExcludeClipboardContentFromMonitorProcessing /
//! CanIncludeInClipboardHistory=0 等）は Win32 側が内容を読む前に行う。
//! ここは、secret 形式を付けないアプリから平文で入る分への
//! 文字列側のヒューリスティックという第二の防壁。
//!
//! 方針: 誤って通常のテキストを捨てないこと（偽陽性）を、
//! 秘密を1件拾い損ねることより重く見る。判定は保守的にする。
//! ユーザーが追加した除外パターン（正規表現）もここで評価する。
//!
//! TS 版との差分: ユーザーパターンは JS RegExp ではなく Rust `regex`
//! クレートの構文で解釈する。先読み・後方参照など JS で書けて
//! `regex` で書けないパターンは「壊れたパターン」として無視される
//! （設定画面の警告対象になる）。既定パターンは両構文で同じ意味になる
//! ように移植した。

use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternMode {
    Plain,
    Regex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcludeReason {
    PrivateKey,
    KnownToken,
    CredentialAssignment,
    OneTimeCode,
    PasswordLike,
    UserPattern,
}

impl ExcludeReason {
    /// TS 版の reason 文字列 (保存・ログ互換用)
    pub fn as_str(&self) -> &'static str {
        match self {
            ExcludeReason::PrivateKey => "private-key",
            ExcludeReason::KnownToken => "known-token",
            ExcludeReason::CredentialAssignment => "credential-assignment",
            ExcludeReason::OneTimeCode => "one-time-code",
            ExcludeReason::PasswordLike => "password-like",
            ExcludeReason::UserPattern => "user-pattern",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExcludeDecision {
    pub excluded: bool,
    pub reason: Option<ExcludeReason>,
}

impl ExcludeDecision {
    fn yes(reason: ExcludeReason) -> Self {
        ExcludeDecision { excluded: true, reason: Some(reason) }
    }
    fn no() -> Self {
        ExcludeDecision { excluded: false, reason: None }
    }
}

struct Patterns {
    known_tokens: Vec<Regex>,
    credential_assignment: Regex,
    private_key: Regex,
    one_time_code: Regex,
    // looksLikePassword 用
    url: Regex,
    email: Regex,
    windows_path: Regex,
    japanese: Regex,
    mac: Regex,
    ipv6: Regex,
    version: Regex,
    separator_id: Regex,
    strong_symbol: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let known = [
            r"\bAKIA[0-9A-Z]{16}\b", // AWS アクセスキーID
            r"\bgh[pousr]_[A-Za-z0-9_]{20,}\b", // GitHub トークン
            r"\bgithub_pat_[A-Za-z0-9_]{20,}\b",
            r"\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{20,}\b", // OpenAI / Anthropic 系
            r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b",         // Slack
            r"\bAIza[0-9A-Za-z_-]{35}\b",                // Google APIキー
            r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b", // JWT
            r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]{16,}",
            r"\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}\b", // Stripe
            r"\bwhsec_[A-Za-z0-9]{16,}\b",                   // Stripe webhook
            r"\bnpm_[A-Za-z0-9]{30,}\b",                     // npm
            r"\bSG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}\b", // SendGrid
            r"\bglpat-[A-Za-z0-9_-]{20,}\b",                 // GitLab
            r"\bhf_[A-Za-z0-9]{30,}\b",                      // Hugging Face
            r"\bGOCSPX-[A-Za-z0-9_-]{20,}\b", // Google OAuth クライアントシークレット
        ];
        Patterns {
            known_tokens: known.iter().map(|p| Regex::new(p).unwrap()).collect(),
            credential_assignment: Regex::new(
                r#"(?i)(?:password|passwd|pwd|secret[_-]?key|secret|api[_-]?key|access[_-]?token|auth[_-]?token|private[_-]?key)["']?\s*[:=]\s*\S+"#,
            )
            .unwrap(),
            private_key: Regex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----").unwrap(),
            one_time_code: Regex::new(r"^[0-9０-９]{6}$").unwrap(),
            url: Regex::new(r"(?i)^(?:https?://|www\.)").unwrap(),
            email: Regex::new(r"^[^\s@]+@[^\s@]+\.[^\s@]+$").unwrap(),
            windows_path: Regex::new(r"^[A-Za-z]:\\").unwrap(),
            japanese: Regex::new(r"[぀-ヿ一-鿿]").unwrap(),
            mac: Regex::new(r"^(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}$").unwrap(),
            ipv6: Regex::new(r"^[0-9A-Fa-f]{0,4}(?::[0-9A-Fa-f]{0,4}){2,}$").unwrap(),
            version: Regex::new(r"(?i)^v?\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)*$").unwrap(),
            separator_id: Regex::new(r"^[A-Za-z0-9]+(?:[-_.][A-Za-z0-9]+)+$").unwrap(),
            strong_symbol: Regex::new(r"[!@#$%^&*+=]").unwrap(),
        }
    })
}

/// 単独のトークンがパスワードらしく見えるか。
/// 空白なし・12〜64文字・文字種3種以上・URL/メール/パスでないもの。
/// 英単語だけ、数字だけ、日本語文は対象にしない。
fn looks_like_password(token: &str) -> bool {
    // JS の String.length (UTF-16 コードユニット数) に合わせる
    let len = token.encode_utf16().count();
    if !(12..=64).contains(&len) {
        return false;
    }
    if token.chars().any(char::is_whitespace) {
        return false;
    }
    let p = patterns();
    if p.url.is_match(token) {
        return false;
    }
    if p.email.is_match(token) {
        return false; // メールアドレス
    }
    if p.windows_path.is_match(token) || token.starts_with('/') {
        return false; // パス
    }
    if p.japanese.is_match(token) {
        return false; // 日本語を含む
    }
    if p.mac.is_match(token) {
        return false; // MACアドレス
    }
    if p.ipv6.is_match(token) {
        return false; // IPv6
    }
    if p.version.is_match(token) {
        return false; // バージョン表記
    }
    let classes = [
        token.chars().any(|c| c.is_ascii_lowercase()),
        token.chars().any(|c| c.is_ascii_uppercase()),
        token.chars().any(|c| c.is_ascii_digit()),
        token.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .iter()
    .filter(|b| **b)
    .count();
    if classes < 3 {
        return false;
    }
    // 記号が区切りとして規則的に入るもの（ファイル名・識別子）は除く
    if p.separator_id.is_match(token) && !p.strong_symbol.is_match(token) {
        return false;
    }
    true
}

/// ユーザー除外パターン（1行1正規表現）の検証。壊れた行を返す。
pub fn invalid_patterns(patterns: &[String]) -> Vec<String> {
    patterns
        .iter()
        .filter(|pattern| !pattern.trim().is_empty() && Regex::new(pattern).is_err())
        .cloned()
        .collect()
}

/// テキストを履歴から除外すべきか判定する。
/// user_patterns はユーザーが追加した除外条件。既定は従来どおり正規表現、
/// Plain では「含む文字列」として大文字小文字を区別せず部分一致で見る
/// （正規表現を知らなくても書ける平文モード）。
pub fn check_excluded(
    text: &str,
    user_patterns: &[String],
    pattern_mode: PatternMode,
) -> ExcludeDecision {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return ExcludeDecision { excluded: true, reason: None };
    }

    for pattern in user_patterns {
        if pattern.trim().is_empty() {
            continue;
        }
        if pattern_mode == PatternMode::Plain {
            if text.to_lowercase().contains(&pattern.trim().to_lowercase()) {
                return ExcludeDecision::yes(ExcludeReason::UserPattern);
            }
            continue;
        }
        match Regex::new(pattern) {
            Ok(re) => {
                if re.is_match(text) {
                    return ExcludeDecision::yes(ExcludeReason::UserPattern);
                }
            }
            Err(_) => {
                // 壊れたパターンは無視する（設定画面で警告する）
            }
        }
    }

    let p = patterns();
    if p.private_key.is_match(text) {
        return ExcludeDecision::yes(ExcludeReason::PrivateKey);
    }
    if p.known_tokens.iter().any(|pattern| pattern.is_match(text)) {
        return ExcludeDecision::yes(ExcludeReason::KnownToken);
    }
    if p.credential_assignment.is_match(text) {
        return ExcludeDecision::yes(ExcludeReason::CredentialAssignment);
    }
    // ワンタイムコードらしい6桁数字単独
    if p.one_time_code.is_match(trimmed) {
        return ExcludeDecision::yes(ExcludeReason::OneTimeCode);
    }
    if looks_like_password(trimmed) {
        return ExcludeDecision::yes(ExcludeReason::PasswordLike);
    }
    ExcludeDecision::no()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(text: &str) -> ExcludeDecision {
        check_excluded(text, &[], PatternMode::Regex)
    }

    #[test]
    fn private_key_block_excluded() {
        let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----";
        assert_eq!(
            check(pem),
            ExcludeDecision { excluded: true, reason: Some(ExcludeReason::PrivateKey) }
        );
    }

    #[test]
    fn known_token_formats_excluded() {
        assert_eq!(check("AKIAIOSFODNN7EXAMPLE").reason, Some(ExcludeReason::KnownToken));
        assert_eq!(
            check("ghp_1234567890abcdefghij1234567890abcd").reason,
            Some(ExcludeReason::KnownToken)
        );
        assert_eq!(
            check("sk-ant-api03-1234567890abcdefghij").reason,
            Some(ExcludeReason::KnownToken)
        );
        assert_eq!(
            check("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signaturepart1").reason,
            Some(ExcludeReason::KnownToken)
        );
    }

    #[test]
    fn credential_assignment_excluded() {
        assert_eq!(
            check("password=hunter2hunter2").reason,
            Some(ExcludeReason::CredentialAssignment)
        );
        assert_eq!(
            check("API_KEY: abcdef123456").reason,
            Some(ExcludeReason::CredentialAssignment)
        );
    }

    #[test]
    fn six_digit_code_excluded() {
        assert_eq!(check("482910").reason, Some(ExcludeReason::OneTimeCode));
    }

    #[test]
    fn password_like_token_excluded() {
        assert_eq!(check("Xk9#mQ2$vL8pRw").reason, Some(ExcludeReason::PasswordLike));
    }

    #[test]
    fn user_pattern_excluded() {
        let patterns = vec!["^社外秘".to_string()];
        assert_eq!(
            check_excluded("社外秘の資料です", &patterns, PatternMode::Regex),
            ExcludeDecision { excluded: true, reason: Some(ExcludeReason::UserPattern) }
        );
    }

    #[test]
    fn broken_user_pattern_ignored_and_reported() {
        let patterns = vec!["([".to_string()];
        assert_eq!(
            check_excluded("普通のテキスト", &patterns, PatternMode::Regex),
            ExcludeDecision { excluded: false, reason: None }
        );
        let patterns = vec!["([".to_string(), "^ok".to_string(), String::new()];
        assert_eq!(invalid_patterns(&patterns), ["(["]);
    }

    #[test]
    fn plain_mode_user_pattern_is_substring_case_insensitive() {
        // exclude.ts の plain モード仕様 (TS テストは clipboard 経由のためここで担保)
        let patterns = vec!["Secret".to_string()];
        assert!(check_excluded("my secret memo", &patterns, PatternMode::Plain).excluded);
        // 正規表現の記号はそのままの文字として見る
        let patterns = vec!["a.b".to_string()];
        assert!(!check_excluded("axb", &patterns, PatternMode::Plain).excluded);
    }

    #[test]
    fn normal_texts_are_kept() {
        // TS 版では 13 件が個別 it になるループ。ここでは 1 テストで全件回す
        let normal = [
            "明日の会議は10時からです",
            "https://example.com/some/long/path?query=1",
            "user.name+tag@example.co.jp",
            r"C:\Users\jun\Documents\report.xlsx",
            "/home/jun/workspace/pita/src/lib/history.ts",
            "docker compose up -d --build",
            "東京都千代田区丸の内1-1-1",
            "090-1234-5678",
            "2026-12-18",
            "feature/keyboard-and-frequency-sort",
            "ClipboardHistory.tsx",
            "ありがとうございます。確認しました。",
            "1234567",
        ];
        for text in normal {
            assert!(!check(text).excluded, "記録するはず: {text}");
        }
    }
}

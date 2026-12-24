using System.Text.RegularExpressions;

namespace Pita.Core;

/// <summary>ユーザー除外パターンの解釈。Plain=部分一致（既定）、Regex=正規表現。</summary>
public enum PatternMode
{
    Plain,
    Regex,
}

public enum ExcludeReason
{
    PrivateKey,
    KnownToken,
    CredentialAssignment,
    OneTimeCode,
    PasswordLike,
    UserPattern,
}

public readonly record struct ExcludeDecision(bool Excluded, ExcludeReason? Reason)
{
    public static ExcludeDecision Yes(ExcludeReason reason) => new(true, reason);
    public static ExcludeDecision No => new(false, null);
}

/// <summary>
/// 除外ルール: パスワード等を履歴に残さないための既定判定。
/// native版 core/exclude.rs の移植（パターンは同一）。
/// 形式ベースの無視（ExcludeClipboardContentFromMonitorProcessing 等）は
/// App 側が内容を読む前に行う。ここは第二の防壁。
/// 方針: 通常テキストを誤って捨てないこと（偽陽性）を重く見る。
/// </summary>
public static class Exclude
{
    // .NET の正規表現はバックトラッキングするので、必ずタイムアウトを付ける（ReDoS対策）
    private static readonly TimeSpan Timeout = TimeSpan.FromMilliseconds(100);

    private static Regex Rx(string pattern) =>
        new(pattern, RegexOptions.Compiled, Timeout);

    private static readonly Regex[] KnownTokens =
    [
        Rx(@"\bAKIA[0-9A-Z]{16}\b"), // AWS アクセスキーID
        Rx(@"\bgh[pousr]_[A-Za-z0-9_]{20,}\b"), // GitHub トークン
        Rx(@"\bgithub_pat_[A-Za-z0-9_]{20,}\b"),
        Rx(@"\bsk-(?:ant-|proj-)?[A-Za-z0-9_-]{20,}\b"), // OpenAI / Anthropic 系
        Rx(@"\bxox[baprs]-[A-Za-z0-9-]{10,}\b"), // Slack
        Rx(@"\bAIza[0-9A-Za-z_-]{35}\b"), // Google APIキー
        Rx(@"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b"), // JWT
        Rx(@"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]{16,}"),
        Rx(@"\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}\b"), // Stripe
        Rx(@"\bwhsec_[A-Za-z0-9]{16,}\b"), // Stripe webhook
        Rx(@"\bnpm_[A-Za-z0-9]{30,}\b"), // npm
        Rx(@"\bSG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}\b"), // SendGrid
        Rx(@"\bglpat-[A-Za-z0-9_-]{20,}\b"), // GitLab
        Rx(@"\bhf_[A-Za-z0-9]{30,}\b"), // Hugging Face
        Rx(@"\bGOCSPX-[A-Za-z0-9_-]{20,}\b"), // Google OAuth クライアントシークレット
    ];

    private static readonly Regex CredentialAssignment = Rx(
        @"(?i)(?:password|passwd|pwd|secret[_-]?key|secret|api[_-]?key|access[_-]?token|auth[_-]?token|private[_-]?key)[""']?\s*[:=]\s*\S+");
    private static readonly Regex PrivateKey = Rx(@"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----");
    private static readonly Regex OneTimeCode = Rx(@"^[0-9０-９]{6}$");
    private static readonly Regex Url = Rx(@"(?i)^(?:https?://|www\.)");
    private static readonly Regex Email = Rx(@"^[^\s@]+@[^\s@]+\.[^\s@]+$");
    private static readonly Regex WindowsPath = Rx(@"^[A-Za-z]:\\");
    private static readonly Regex Japanese = Rx(@"[぀-ヿ一-鿿]");
    private static readonly Regex Mac = Rx(@"^(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}$");
    private static readonly Regex Ipv6 = Rx(@"^[0-9A-Fa-f]{0,4}(?::[0-9A-Fa-f]{0,4}){2,}$");
    private static readonly Regex VersionRx = Rx(@"(?i)^v?\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)*$");
    private static readonly Regex SeparatorId = Rx(@"^[A-Za-z0-9]+(?:[-_.][A-Za-z0-9]+)+$");
    private static readonly Regex StrongSymbol = Rx(@"[!@#$%^&*+=]");

    private static bool IsMatch(Regex rx, string text)
    {
        try { return rx.IsMatch(text); }
        catch (RegexMatchTimeoutException) { return false; }
    }

    /// <summary>単独トークンがパスワードらしく見えるか。空白なし・12〜64文字・文字種3種以上。</summary>
    public static bool LooksLikePassword(string token)
    {
        if (token.Length is < 12 or > 64) return false;
        if (token.Any(char.IsWhiteSpace)) return false;
        if (IsMatch(Url, token)) return false;
        if (IsMatch(Email, token)) return false;
        if (IsMatch(WindowsPath, token) || token.StartsWith('/')) return false;
        if (IsMatch(Japanese, token)) return false;
        if (IsMatch(Mac, token)) return false;
        if (IsMatch(Ipv6, token)) return false;
        if (IsMatch(VersionRx, token)) return false;

        var classes = 0;
        if (token.Any(char.IsAsciiLetterLower)) classes++;
        if (token.Any(char.IsAsciiLetterUpper)) classes++;
        if (token.Any(char.IsAsciiDigit)) classes++;
        if (token.Any(c => !char.IsAsciiLetterOrDigit(c))) classes++;
        if (classes < 3) return false;

        // 記号が区切りとして規則的に入るもの（ファイル名・識別子）は除く
        if (IsMatch(SeparatorId, token) && !IsMatch(StrongSymbol, token)) return false;
        return true;
    }

    /// <summary>正規表現として読めないユーザー行（設定画面の警告用）。Plainでは常に空。</summary>
    public static IReadOnlyList<string> InvalidPatterns(
        IReadOnlyList<string> patterns, PatternMode mode = PatternMode.Regex)
    {
        if (mode == PatternMode.Plain) return [];
        var invalid = new List<string>();
        foreach (var pattern in patterns)
        {
            if (string.IsNullOrWhiteSpace(pattern)) continue;
            try { _ = new Regex(pattern, RegexOptions.None, Timeout); }
            catch (ArgumentException) { invalid.Add(pattern); }
        }
        return invalid;
    }

    public static ExcludeDecision Check(string text, IReadOnlyList<string>? userPatterns = null) =>
        Check(text, userPatterns, PatternMode.Regex);

    public static ExcludeDecision Check(
        string text, IReadOnlyList<string>? userPatterns, PatternMode mode)
    {
        var trimmed = text.Trim();
        if (trimmed.Length == 0) return new ExcludeDecision(true, null);

        if (userPatterns is not null)
        {
            foreach (var pattern in userPatterns)
            {
                if (string.IsNullOrWhiteSpace(pattern)) continue;
                if (mode == PatternMode.Plain)
                {
                    if (text.Contains(pattern.Trim(), StringComparison.OrdinalIgnoreCase))
                        return ExcludeDecision.Yes(ExcludeReason.UserPattern);
                    continue;
                }
                try
                {
                    if (new Regex(pattern, RegexOptions.None, Timeout).IsMatch(text))
                        return ExcludeDecision.Yes(ExcludeReason.UserPattern);
                }
                catch (ArgumentException) { /* 壊れたパターンは無視（設定で警告） */ }
                catch (RegexMatchTimeoutException) { /* 同上 */ }
            }
        }

        if (IsMatch(PrivateKey, text)) return ExcludeDecision.Yes(ExcludeReason.PrivateKey);
        if (KnownTokens.Any(rx => IsMatch(rx, text)))
            return ExcludeDecision.Yes(ExcludeReason.KnownToken);
        if (IsMatch(CredentialAssignment, text))
            return ExcludeDecision.Yes(ExcludeReason.CredentialAssignment);
        if (IsMatch(OneTimeCode, trimmed)) return ExcludeDecision.Yes(ExcludeReason.OneTimeCode);
        if (LooksLikePassword(trimmed)) return ExcludeDecision.Yes(ExcludeReason.PasswordLike);
        return ExcludeDecision.No;
    }
}

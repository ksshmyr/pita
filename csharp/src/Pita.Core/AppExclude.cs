using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;
using System.Text.RegularExpressions;

namespace Pita.Core;

/// <summary>コピー元。取得できなければ null（不明は素通し、誤って捨てない）。</summary>
public sealed record ClipboardSource(string? ProcessName, string? WindowTitle);

public enum AppExcludeKind
{
    App,
    Title,
}

public sealed record AppExcludeRule
{
    [JsonPropertyName("id")]
    public required string Id { get; init; }

    [JsonPropertyName("kind")]
    [JsonConverter(typeof(AppExcludeKindConverter))]
    public required AppExcludeKind Kind { get; init; }

    [JsonPropertyName("pattern")]
    public required string Pattern { get; init; }
}

internal sealed class AppExcludeKindConverter : JsonConverter<AppExcludeKind>
{
    public override AppExcludeKind Read(
        ref Utf8JsonReader reader, Type type, JsonSerializerOptions options) =>
        string.Equals(reader.GetString(), "title", StringComparison.OrdinalIgnoreCase)
            ? AppExcludeKind.Title
            : AppExcludeKind.App;

    public override void Write(
        Utf8JsonWriter writer, AppExcludeKind value, JsonSerializerOptions options) =>
        writer.WriteStringValue(value == AppExcludeKind.Title ? "title" : "app");
}

/// <summary>アプリ/ウィンドウ単位の除外（native版 core/app_exclude.rs の移植）。</summary>
public static class AppExclude
{
    public const int MaxRules = 100;
    private static readonly TimeSpan Timeout = TimeSpan.FromMilliseconds(100);
    private static long _counter;

    public static AppExcludeRule CreateRule(AppExcludeKind kind, long now = 0) => new()
    {
        Id = $"rule-{now}-{Interlocked.Increment(ref _counter)}",
        Kind = kind,
        Pattern = "",
    };

    private static string PlainNeedle(AppExcludeRule rule)
    {
        var pattern = rule.Pattern.Trim();
        if (rule.Kind != AppExcludeKind.App) return pattern;
        var baseName = pattern.Split(['\\', '/'], StringSplitOptions.RemoveEmptyEntries)
            .LastOrDefault() ?? pattern;
        return baseName;
    }

    private static bool RuleMatches(
        AppExcludeRule rule, ClipboardSource source, PatternMode mode)
    {
        var target = rule.Kind == AppExcludeKind.App
            ? source.ProcessName
            : source.WindowTitle;
        if (string.IsNullOrWhiteSpace(target)) return false;
        if (string.IsNullOrWhiteSpace(rule.Pattern)) return false;
        if (mode == PatternMode.Plain)
            return target.Contains(PlainNeedle(rule), StringComparison.OrdinalIgnoreCase);
        try
        {
            return new Regex(rule.Pattern, RegexOptions.IgnoreCase, Timeout).IsMatch(target);
        }
        catch (ArgumentException) { return false; }
        catch (RegexMatchTimeoutException) { return false; }
    }

    /// <summary>当たったルールを返す。当たらなければ null。</summary>
    public static AppExcludeRule? Check(
        ClipboardSource? source,
        IReadOnlyList<AppExcludeRule>? rules,
        PatternMode mode)
    {
        if (source is null || rules is null || rules.Count == 0) return null;
        return rules.FirstOrDefault(rule => RuleMatches(rule, source, mode));
    }

    public static IReadOnlyList<AppExcludeRule> InvalidRules(
        IReadOnlyList<AppExcludeRule> rules, PatternMode mode)
    {
        if (mode != PatternMode.Regex) return [];
        return rules.Where(rule =>
        {
            if (string.IsNullOrWhiteSpace(rule.Pattern)) return false;
            try
            {
                _ = new Regex(rule.Pattern, RegexOptions.IgnoreCase, Timeout);
                return false;
            }
            catch (ArgumentException) { return true; }
        }).ToList();
    }

    /// <summary>保存JSON（配列）から復元。壊れた要素は落とし、空パターンは残す。</summary>
    public static IReadOnlyList<AppExcludeRule> ParseRulesJson(string? raw, long now = 0)
    {
        if (string.IsNullOrEmpty(raw)) return [];
        JsonNode? node;
        try { node = JsonNode.Parse(raw); }
        catch (JsonException) { return []; }
        if (node is not JsonArray array) return [];
        var rules = new List<AppExcludeRule>();
        foreach (var entry in array)
        {
            if (rules.Count >= MaxRules) break;
            if (entry is not JsonObject obj) continue;
            var kind = obj["kind"]?.GetValue<string>();
            AppExcludeKind parsedKind;
            if (kind == "app") parsedKind = AppExcludeKind.App;
            else if (kind == "title") parsedKind = AppExcludeKind.Title;
            else continue;
            if (obj["pattern"] is not JsonValue patternValue
                || !patternValue.TryGetValue<string>(out var pattern))
                continue;
            var id = obj["id"]?.GetValue<string>();
            rules.Add(new AppExcludeRule
            {
                Id = string.IsNullOrEmpty(id) ? CreateRule(parsedKind, now).Id : id,
                Kind = parsedKind,
                Pattern = pattern,
            });
        }
        return rules;
    }

    /// <summary>設定画面の複数行テキスト形式: `app:KeePass.exe` / `title:銀行`。接頭辞なしは app。</summary>
    public static IReadOnlyList<AppExcludeRule> ParseRulesText(string? text, long now = 0)
    {
        if (string.IsNullOrEmpty(text)) return [];
        var rules = new List<AppExcludeRule>();
        foreach (var rawLine in text.Split('\n'))
        {
            if (rules.Count >= MaxRules) break;
            var line = rawLine.TrimEnd('\r');
            if (string.IsNullOrWhiteSpace(line)) continue;
            var (kind, pattern) = line.StartsWith("title:", StringComparison.OrdinalIgnoreCase)
                ? (AppExcludeKind.Title, line[6..])
                : line.StartsWith("app:", StringComparison.OrdinalIgnoreCase)
                    ? (AppExcludeKind.App, line[4..])
                    : (AppExcludeKind.App, line);
            rules.Add(new AppExcludeRule
            {
                // 保存のたびにIDが変わらないよう内容から決める
                Id = $"rule-{rules.Count}-{HashCode.Combine(kind, pattern):x8}",
                Kind = kind,
                Pattern = pattern,
            });
        }
        return rules;
    }

    public static string FormatRulesText(IReadOnlyList<AppExcludeRule> rules) =>
        string.Join("\n", rules.Select(rule =>
            (rule.Kind == AppExcludeKind.Title ? "title:" : "app:") + rule.Pattern));
}

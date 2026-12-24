using System.Text.Json;
using System.Text.Json.Nodes;

namespace Pita.Core;

/// <summary>
/// 設定（native版 settings.json と同じ形）。項目単位で壊れていても
/// 既定値へ倒し、読める項目は活かす。未知キーは保存時に保持する。
/// autoUpdate は形式互換のため読み書きするが、C#社内版では通信しない
/// （自動更新は実装しない。docs/csharp-port.md の社内プロファイル）。
/// </summary>
public sealed class PitaSettings
{
    public bool Paused { get; set; }
    public bool AutoPaste { get; set; } = true;
    public DisplayPositionMode DisplayPosition { get; set; } = DisplayPositionMode.Cursor;
    public HotkeySettings Hotkeys { get; set; } = HotkeySettings.Default;
    public PatternMode PatternMode { get; set; } = PatternMode.Plain;
    /// <summary>除外する文字列（1行1つ）。</summary>
    public string ExcludePatterns { get; set; } = "";
    /// <summary>除外するアプリ/ウィンドウ（1行1つ、app:/title: 接頭辞）。</summary>
    public string AppExcludeRulesText { get; set; } = "";
    public SortMode SortMode { get; set; } = SortMode.Recent;
    public bool AutoUpdate { get; set; } = true;
    public HashSet<HintContext> SeenHints { get; set; } = [];
    public int HintUseCount { get; set; }

    public IReadOnlyList<string> ExcludePatternList =>
        ExcludePatterns.Split('\n').Select(l => l.TrimEnd('\r')).ToList();

    public IReadOnlyList<AppExcludeRule> AppExcludeRuleList(long now = 0) =>
        AppExclude.ParseRulesText(AppExcludeRulesText, now);

    public static PitaSettings Parse(string? raw)
    {
        var settings = new PitaSettings();
        if (string.IsNullOrEmpty(raw)) return settings;
        JsonNode? node;
        try { node = JsonNode.Parse(raw); }
        catch (JsonException) { return settings; }
        if (node is not JsonObject record) return settings;

        bool? BoolField(JsonObject obj, string key) =>
            obj[key] is JsonValue v && v.TryGetValue<bool>(out var b) ? b : null;
        string? StringField(JsonObject obj, string key) =>
            obj[key] is JsonValue v && v.TryGetValue<string>(out var s) ? s : null;

        if (BoolField(record, "paused") is { } paused) settings.Paused = paused;
        if (BoolField(record, "autoPaste") is { } autoPaste) settings.AutoPaste = autoPaste;
        if (BoolField(record, "autoUpdate") is { } autoUpdate) settings.AutoUpdate = autoUpdate;

        if (global::Pita.Core.DisplayPosition.FromStorageString(StringField(record, "displayPosition"))
            is { } position)
            settings.DisplayPosition = position;
        else if (record["displayPosition"] is JsonValue num
                 && num.TryGetValue<long>(out var dword))
            settings.DisplayPosition = dword switch
            {
                1 => DisplayPositionMode.Center,
                2 => DisplayPositionMode.Previous,
                _ => DisplayPositionMode.Cursor,
            };

        // hotkey: オブジェクト / 文字列 / 平置きキーの順で受ける
        var hotkeyRaw = record["hotkey"] switch
        {
            JsonObject obj => obj.ToJsonString(),
            JsonValue v when v.TryGetValue<string>(out var s) => s,
            _ => null,
        };
        if (hotkeyRaw is null
            && (record.ContainsKey("summon") || record.ContainsKey("fifo")
                || record.ContainsKey("lifo")
                || record.ContainsKey("doubleCtrlEnabled")
                || record.ContainsKey("doubleCtrlIntervalMs")))
        {
            hotkeyRaw = new JsonObject
            {
                ["summon"] = record["summon"]?.DeepClone(),
                ["fifo"] = record["fifo"]?.DeepClone(),
                ["lifo"] = record["lifo"]?.DeepClone(),
                ["doubleCtrlEnabled"] = record["doubleCtrlEnabled"]?.DeepClone(),
                ["doubleCtrlIntervalMs"] = record["doubleCtrlIntervalMs"]?.DeepClone(),
            }.ToJsonString();
        }
        if (hotkeyRaw is not null)
            settings.Hotkeys = Hotkey.ParseSettingsJson(hotkeyRaw);

        var exclude = record["exclude"] as JsonObject;
        JsonNode? Pick(string key) => exclude?[key] ?? record[key];

        var patternMode = Pick("patternMode") is JsonValue pm
            && pm.TryGetValue<string>(out var pmText) ? pmText : null;
        if (patternMode == "plain") settings.PatternMode = PatternMode.Plain;
        else if (patternMode == "regex") settings.PatternMode = PatternMode.Regex;
        else if (Pick("patternPlain") is JsonValue pp && pp.TryGetValue<bool>(out var plain))
            settings.PatternMode = plain ? PatternMode.Plain : PatternMode.Regex;

        var patternsNode = Pick("patterns") ?? record["excludePatterns"];
        settings.ExcludePatterns = patternsNode switch
        {
            JsonArray array => string.Join("\n", array
                .OfType<JsonValue>()
                .Select(v => v.TryGetValue<string>(out var s) ? s : null)
                .OfType<string>()),
            JsonValue v when v.TryGetValue<string>(out var s) => s,
            _ => settings.ExcludePatterns,
        };

        var appRulesNode = Pick("appRules") ?? record["appExcludeRules"];
        settings.AppExcludeRulesText = appRulesNode switch
        {
            JsonArray => AppExclude.FormatRulesText(
                AppExclude.ParseRulesJson(appRulesNode.ToJsonString())),
            JsonValue v when v.TryGetValue<string>(out var s) => s,
            _ => settings.AppExcludeRulesText,
        };

        if (SortModeExtensions.FromStorageString(StringField(record, "sortMode"))
            is { } sortMode)
            settings.SortMode = sortMode;
        else if (record["sortMode"] is JsonValue sortNum
                 && sortNum.TryGetValue<long>(out var sortDword))
            settings.SortMode = sortDword switch
            {
                1 => SortMode.Frequent,
                2 => SortMode.Snippets,
                _ => SortMode.Recent,
            };

        var hints = record["hints"];
        var seenNode = hints switch
        {
            JsonObject obj => obj["seen"],
            JsonArray => hints,
            _ => record["seenHints"],
        };
        if (seenNode is JsonArray seenArray)
        {
            foreach (var entry in seenArray)
            {
                if (entry is JsonValue v && v.TryGetValue<string>(out var s)
                    && Hint.FromStorageString(s) is { } context)
                    settings.SeenHints.Add(context);
            }
        }
        if (BoolField(record, "hintFirstDone") == true)
            settings.SeenHints.Add(HintContext.First);

        var useCountNode = (hints as JsonObject)?["useCount"] ?? record["hintUseCount"];
        if (useCountNode is JsonValue useCount
            && useCount.TryGetValue<long>(out var count))
            settings.HintUseCount = (int)Math.Clamp(count, 0, int.MaxValue);

        return settings;
    }

    public JsonObject ToJsonObject()
    {
        var hotkeys = Hotkey.Sanitize(Hotkeys);
        return new JsonObject
        {
            ["version"] = 1,
            ["paused"] = Paused,
            ["autoPaste"] = AutoPaste,
            ["displayPosition"] = DisplayPosition.ToStorageString(),
            ["hotkey"] = JsonNode.Parse(Hotkey.SerializeSettingsJson(hotkeys)),
            ["exclude"] = new JsonObject
            {
                ["patternMode"] = PatternMode == PatternMode.Plain ? "plain" : "regex",
                ["patterns"] = new JsonArray(
                    ExcludePatternList.Select(p => (JsonNode?)JsonValue.Create(p)).ToArray()),
                ["appRules"] = new JsonArray(AppExcludeRuleList().Select(rule =>
                    (JsonNode?)new JsonObject
                    {
                        ["id"] = rule.Id,
                        ["kind"] = rule.Kind == AppExcludeKind.Title ? "title" : "app",
                        ["pattern"] = rule.Pattern,
                    }).ToArray()),
            },
            ["sortMode"] = SortMode.ToStorageString(),
            ["autoUpdate"] = AutoUpdate,
            ["hints"] = new JsonObject
            {
                ["seen"] = new JsonArray(Hint.All
                    .Where(SeenHints.Contains)
                    .Select(c => (JsonNode?)JsonValue.Create(c.ToStorageString()))
                    .ToArray()),
                ["useCount"] = HintUseCount,
            },
        };
    }

    /// <summary>既存JSONの未知キーを保持して直列化する。</summary>
    public string Serialize(string? existingRaw = null)
    {
        var merged = new JsonObject();
        if (!string.IsNullOrEmpty(existingRaw))
        {
            try
            {
                if (JsonNode.Parse(existingRaw) is JsonObject existing)
                {
                    foreach (var (key, value) in existing)
                        merged[key] = value?.DeepClone();
                }
            }
            catch (JsonException)
            {
                // 壊れた既存は呼び出し側が退避する。ここでは新規として書く
            }
        }
        foreach (var (key, value) in ToJsonObject())
            merged[key] = value?.DeepClone();
        return merged.ToJsonString(new JsonSerializerOptions { WriteIndented = true });
    }
}

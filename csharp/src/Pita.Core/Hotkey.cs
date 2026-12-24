using System.Text.Json;
using System.Text.Json.Nodes;

namespace Pita.Core;

public enum HotkeyPurpose
{
    Summon,
    Fifo,
    Lifo,
}

public sealed record HotkeySettings(
    string Summon,
    string Fifo,
    string Lifo,
    bool DoubleCtrlEnabled,
    int DoubleCtrlIntervalMs)
{
    public static HotkeySettings Default => new(
        Hotkey.DefaultSummon, Hotkey.DefaultFifo, Hotkey.DefaultLifo, true, 400);

    public string For(HotkeyPurpose purpose) => purpose switch
    {
        HotkeyPurpose.Fifo => Fifo,
        HotkeyPurpose.Lifo => Lifo,
        _ => Summon,
    };

    public HotkeySettings With(HotkeyPurpose purpose, string combo) => purpose switch
    {
        HotkeyPurpose.Fifo => this with { Fifo = combo },
        HotkeyPurpose.Lifo => this with { Lifo = combo },
        _ => this with { Summon = combo },
    };
}

public abstract record HotkeyCaptureResult
{
    public sealed record Captured(string Combo) : HotkeyCaptureResult;
    public sealed record Pending : HotkeyCaptureResult;
    public sealed record Cancel : HotkeyCaptureResult;
    public sealed record Invalid(string Reason) : HotkeyCaptureResult;
}

/// <summary>
/// ホットキー設定の純粋ロジック（native版 core/hotkey.rs の移植）。
/// 正規形は "ctrl+shift+KeyV"。主キーは物理キー位置（code名）。
/// </summary>
public static class Hotkey
{
    public const string DefaultSummon = "ctrl+shift+KeyV";
    public const string DefaultFifo = "ctrl+shift+KeyF";
    public const string DefaultLifo = "ctrl+shift+KeyL";
    public const int DoubleCtrlIntervalDefault = 400;
    public const int DoubleCtrlIntervalMin = 150;
    public const int DoubleCtrlIntervalMax = 1000;
    public const int DoubleCtrlIntervalStep = 50;

    public static readonly HotkeyPurpose[] AllPurposes =
        [HotkeyPurpose.Summon, HotkeyPurpose.Fifo, HotkeyPurpose.Lifo];

    public static string Label(this HotkeyPurpose purpose) => purpose switch
    {
        HotkeyPurpose.Fifo => "FIFO開始",
        HotkeyPurpose.Lifo => "LIFO開始",
        _ => "呼び出し",
    };

    public static string DefaultFor(HotkeyPurpose purpose) => purpose switch
    {
        HotkeyPurpose.Fifo => DefaultFifo,
        HotkeyPurpose.Lifo => DefaultLifo,
        _ => DefaultSummon,
    };

    private static string[] FallbackCandidates(HotkeyPurpose purpose) => purpose switch
    {
        HotkeyPurpose.Fifo => [DefaultFifo, "ctrl+alt+KeyF", "alt+shift+KeyF"],
        HotkeyPurpose.Lifo => [DefaultLifo, "ctrl+alt+KeyL", "alt+shift+KeyL"],
        _ => [DefaultSummon, "ctrl+alt+KeyV", "alt+shift+KeyV"],
    };

    // 内部で既に使っている組み合わせ（正規形 → 用途）
    public static readonly (string Combo, string Usage)[] InternalReserved =
    [
        ("ctrl+shift+KeyX", "監視の一時停止"),
        ("ctrl+shift+KeyZ", "キューを1件戻す"),
        ("ctrl+KeyV", "貼り付け（FIFOモード中はキューの次を貼る）"),
        ("ctrl+Comma", "設定の開閉"),
        ("ctrl+KeyP", "定型文にピン留め"),
        ("ctrl+Space", "まとめ選択"),
        ("ctrl+KeyZ", "削除の取り消し／キューを1件戻す"),
    ];

    private enum Modifier { Ctrl, Alt, Shift, Super }

    private static readonly Modifier[] ModifierOrder =
        [Modifier.Ctrl, Modifier.Alt, Modifier.Shift, Modifier.Super];

    private static string ModifierName(Modifier modifier) => modifier switch
    {
        Modifier.Ctrl => "ctrl",
        Modifier.Alt => "alt",
        Modifier.Shift => "shift",
        _ => "super",
    };

    private static Modifier? ModifierFromAlias(string lower) => lower switch
    {
        "ctrl" or "control" => Modifier.Ctrl,
        "alt" or "option" => Modifier.Alt,
        "shift" => Modifier.Shift,
        "super" or "meta" or "cmd" or "command" or "win" or "windows" => Modifier.Super,
        _ => null,
    };

    private static readonly HashSet<string> AllowedKeys = BuildAllowedKeys();

    private static HashSet<string> BuildAllowedKeys()
    {
        var keys = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        for (var c = 'A'; c <= 'Z'; c++) keys.Add($"Key{c}");
        for (var c = '0'; c <= '9'; c++) keys.Add($"Digit{c}");
        for (var i = 1; i <= 12; i++) keys.Add($"F{i}");
        foreach (var key in new[]
                 {
                     "Space", "Comma", "Period", "Slash", "Semicolon", "Quote",
                     "BracketLeft", "BracketRight", "Minus", "Equal", "Backslash",
                     "Backquote", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
                     "Home", "End", "PageUp", "PageDown", "Insert", "Delete",
                 })
            keys.Add(key);
        return keys;
    }

    private static string? KeyAlias(string lower) => lower switch
    {
        " " or "space" => "Space",
        "," => "Comma",
        "." => "Period",
        "/" => "Slash",
        ";" => "Semicolon",
        "'" => "Quote",
        "[" => "BracketLeft",
        "]" => "BracketRight",
        "-" => "Minus",
        "=" => "Equal",
        "\\" => "Backslash",
        "`" => "Backquote",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "del" => "Delete",
        "pgup" => "PageUp",
        "pgdn" => "PageDown",
        _ => null,
    };

    private static string? NormalizeKeyToken(string token)
    {
        var lower = token.ToLowerInvariant();
        if (KeyAlias(lower) is { } alias) return alias;
        if (lower.Length == 1 && char.IsAsciiLetterLower(lower[0]))
            return $"Key{char.ToUpperInvariant(lower[0])}";
        if (lower.Length == 1 && char.IsAsciiDigit(lower[0]))
            return $"Digit{lower[0]}";
        return AllowedKeys.FirstOrDefault(
            k => string.Equals(k, token, StringComparison.OrdinalIgnoreCase));
    }

    private sealed record ParsedSyntax(
        string Value, HashSet<Modifier> Modifiers, string MainKey);

    private static (ParsedSyntax? Parsed, string? Error) ParseSyntax(
        string input, string purposeLabel)
    {
        if (string.IsNullOrWhiteSpace(input))
            return (null, "キーの組み合わせが空です");
        var modifiers = new HashSet<Modifier>();
        string? mainKey = null;
        foreach (var rawToken in input.Split('+'))
        {
            var token = rawToken.Trim();
            if (token.Length == 0)
                return (null, $"キーの組み合わせを読めません: {input}");
            if (ModifierFromAlias(token.ToLowerInvariant()) is { } modifier)
            {
                if (mainKey is not null)
                    return (null, "修飾キーは主キーより前に書いてください");
                if (!modifiers.Add(modifier))
                    return (null, $"修飾キーが重複しています: {token}");
                continue;
            }
            if (mainKey is not null)
                return (null, "主キーは1つだけにしてください");
            mainKey = NormalizeKeyToken(token);
            if (mainKey is null)
                return (null,
                    $"「{token}」は{purposeLabel}キーに使えません（文字・数字・F1〜F12・記号キーなどを使ってください）");
        }
        if (mainKey is null)
            return (null, $"修飾キーだけでは{purposeLabel}キーにできません");
        var parts = ModifierOrder.Where(modifiers.Contains).Select(ModifierName).ToList();
        parts.Add(mainKey);
        return (new ParsedSyntax(string.Join("+", parts), modifiers, mainKey), null);
    }

    public static string? NormalizeSyntax(string input) =>
        ParseSyntax(input, HotkeyPurpose.Summon.Label()).Parsed?.Value;

    /// <summary>用途に対して予約する一覧（内部予約＋他用途の現在値）。</summary>
    public static IReadOnlyList<(string Combo, string Usage)> ReservedFor(
        HotkeyPurpose purpose,
        IReadOnlyList<(HotkeyPurpose Purpose, string Combo)> others)
    {
        var reserved = InternalReserved.ToList();
        foreach (var (otherPurpose, combo) in others)
        {
            if (otherPurpose == purpose) continue;
            if (NormalizeSyntax(combo) is { } normalized)
                reserved.Add((normalized, otherPurpose.Label()));
        }
        return reserved;
    }

    /// <summary>検証して正規形にする。失敗時は Error に理由（用途名入り）。</summary>
    public static (string? Value, string? Error) NormalizeFor(
        HotkeyPurpose purpose,
        string input,
        IReadOnlyList<(HotkeyPurpose Purpose, string Combo)> others)
    {
        var (parsed, error) = ParseSyntax(input, purpose.Label());
        if (parsed is null) return (null, error);
        foreach (var (combo, usage) in ReservedFor(purpose, others))
        {
            if ((NormalizeSyntax(combo) ?? combo) == parsed.Value)
                return (null,
                    $"{DisplayLabel(parsed.Value)} は「{usage}」で使っているため、{purpose.Label()}キーにできません");
        }
        var isFunctionKey = parsed.MainKey.Length >= 2
            && parsed.MainKey[0] == 'F'
            && int.TryParse(parsed.MainKey[1..], out var n) && n is >= 1 and <= 12;
        var singleNonShift = parsed.Modifiers.Count == 1
            && !parsed.Modifiers.Contains(Modifier.Shift);
        if (parsed.Modifiers.Count < 2 && !(singleNonShift && isFunctionKey))
            return (null,
                "修飾キーを2つ以上組み合わせてください（F1〜F12 のときだけ1つでも可）。"
                + "単独の組み合わせは他のアプリの操作を奪ってしまいます");
        return (parsed.Value, null);
    }

    public static string DisplayLabel(string value) =>
        string.Join("+", value.Split('+').Select(token => token switch
        {
            "ctrl" => "Ctrl",
            "alt" => "Alt",
            "shift" => "Shift",
            "super" => "Win",
            _ => KeyLabel(token),
        }));

    private static string KeyLabel(string token)
    {
        if (token.StartsWith("Key") && token.Length == 4) return token[3..];
        if (token.StartsWith("Digit") && token.Length == 6) return token[5..];
        return token switch
        {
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
            _ => token,
        };
    }

    private static readonly HashSet<string> ModifierCodes =
    [
        "ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight",
        "AltLeft", "AltRight", "MetaLeft", "MetaRight", "CapsLock",
    ];

    /// <summary>キー入力キャプチャ判定。修飾だけは Pending、Esc は Cancel。</summary>
    public static HotkeyCaptureResult FromKeyEvent(
        HotkeyPurpose purpose,
        string code,
        bool ctrl, bool alt, bool shift, bool meta,
        IReadOnlyList<(HotkeyPurpose Purpose, string Combo)> others)
    {
        if (code == "Escape") return new HotkeyCaptureResult.Cancel();
        if (ModifierCodes.Contains(code)) return new HotkeyCaptureResult.Pending();
        var parts = new List<string>();
        if (ctrl) parts.Add("ctrl");
        if (alt) parts.Add("alt");
        if (shift) parts.Add("shift");
        if (meta) parts.Add("super");
        parts.Add(code);
        var (value, error) = NormalizeFor(purpose, string.Join("+", parts), others);
        return value is not null
            ? new HotkeyCaptureResult.Captured(value)
            : new HotkeyCaptureResult.Invalid(error ?? "使えない組み合わせです");
    }

    public static int ClampDoubleCtrlInterval(double value)
    {
        if (!double.IsFinite(value)) return DoubleCtrlIntervalDefault;
        var stepped = Math.Round(value / DoubleCtrlIntervalStep) * DoubleCtrlIntervalStep;
        return (int)Math.Clamp(stepped, DoubleCtrlIntervalMin, DoubleCtrlIntervalMax);
    }

    private static string SanitizeCombo(
        HotkeyPurpose purpose,
        string? raw,
        List<(HotkeyPurpose, string)> chosen)
    {
        if (raw is not null
            && NormalizeFor(purpose, raw, chosen).Value is { } value)
            return value;
        foreach (var candidate in FallbackCandidates(purpose))
        {
            if (NormalizeFor(purpose, candidate, chosen).Value is not null)
                return candidate;
        }
        return DefaultFor(purpose);
    }

    /// <summary>優先順位 summon &gt; fifo &gt; lifo で壊れた・重複した保存値を倒す。</summary>
    public static HotkeySettings Sanitize(HotkeySettings settings)
    {
        var summon = SanitizeCombo(HotkeyPurpose.Summon, settings.Summon, []);
        var fifo = SanitizeCombo(
            HotkeyPurpose.Fifo, settings.Fifo, [(HotkeyPurpose.Summon, summon)]);
        var lifo = SanitizeCombo(
            HotkeyPurpose.Lifo, settings.Lifo,
            [(HotkeyPurpose.Summon, summon), (HotkeyPurpose.Fifo, fifo)]);
        return new HotkeySettings(
            summon, fifo, lifo,
            settings.DoubleCtrlEnabled,
            ClampDoubleCtrlInterval(settings.DoubleCtrlIntervalMs));
    }

    /// <summary>保存JSONオブジェクトを読む。壊れた項目だけ既定値へ倒す。</summary>
    public static HotkeySettings ParseSettingsJson(string? raw)
    {
        var defaults = HotkeySettings.Default;
        if (string.IsNullOrEmpty(raw)) return defaults;
        JsonNode? node;
        try { node = JsonNode.Parse(raw); }
        catch (JsonException) { return defaults; }
        if (node is not JsonObject obj) return defaults;

        string TextField(string key) =>
            obj[key] is JsonValue v && v.TryGetValue<string>(out var s) ? s : "";
        var doubleCtrlEnabled =
            obj["doubleCtrlEnabled"] is JsonValue b && b.TryGetValue<bool>(out var bv)
                ? bv
                : defaults.DoubleCtrlEnabled;
        var interval = obj["doubleCtrlIntervalMs"] is JsonValue n
            && n.TryGetValue<double>(out var nv)
                ? ClampDoubleCtrlInterval(nv)
                : DoubleCtrlIntervalDefault;
        return Sanitize(new HotkeySettings(
            TextField("summon"), TextField("fifo"), TextField("lifo"),
            doubleCtrlEnabled, interval));
    }

    public static string SerializeSettingsJson(HotkeySettings settings)
    {
        var s = Sanitize(settings);
        var obj = new JsonObject
        {
            ["summon"] = s.Summon,
            ["fifo"] = s.Fifo,
            ["lifo"] = s.Lifo,
            ["doubleCtrlEnabled"] = s.DoubleCtrlEnabled,
            ["doubleCtrlIntervalMs"] = s.DoubleCtrlIntervalMs,
        };
        return obj.ToJsonString();
    }

    // ---- Windows VK 変換（RegisterHotKey / フック照合用） ----

    /// <summary>正規形を (MOD_* ビット, VK) にする。読めなければ null。</summary>
    public static (uint Modifiers, uint Vk)? ToWindowsHotkey(string combo)
    {
        var (parsed, _) = ParseSyntax(combo, HotkeyPurpose.Summon.Label());
        if (parsed is null) return null;
        uint modifiers = 0;
        if (parsed.Modifiers.Contains(Modifier.Alt)) modifiers |= 0x0001;   // MOD_ALT
        if (parsed.Modifiers.Contains(Modifier.Ctrl)) modifiers |= 0x0002;  // MOD_CONTROL
        if (parsed.Modifiers.Contains(Modifier.Shift)) modifiers |= 0x0004; // MOD_SHIFT
        if (parsed.Modifiers.Contains(Modifier.Super)) modifiers |= 0x0008; // MOD_WIN
        return CodeToVk(parsed.MainKey) is { } vk ? (modifiers, vk) : null;
    }

    public static uint? CodeToVk(string code)
    {
        if (code.StartsWith("Key") && code.Length == 4
            && char.IsAsciiLetterUpper(code[3]))
            return code[3];
        if (code.StartsWith("Digit") && code.Length == 6
            && char.IsAsciiDigit(code[5]))
            return code[5];
        if (code.Length >= 2 && code[0] == 'F'
            && int.TryParse(code[1..], out var fn) && fn is >= 1 and <= 12)
            return (uint)(0x70 + fn - 1); // VK_F1..
        return code switch
        {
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
            _ => null,
        };
    }

    public static string? VkToCode(uint vk)
    {
        if (vk is >= 'A' and <= 'Z') return $"Key{(char)vk}";
        if (vk is >= '0' and <= '9') return $"Digit{(char)vk}";
        if (vk is >= 0x70 and <= 0x7B) return $"F{vk - 0x70 + 1}";
        return vk switch
        {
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
            0x1B => "Escape",
            0xA2 or 0xA3 or 0x11 => "ControlLeft",
            0xA0 or 0xA1 or 0x10 => "ShiftLeft",
            0xA4 or 0xA5 or 0x12 => "AltLeft",
            0x5B or 0x5C => "MetaLeft",
            _ => null,
        };
    }

    /// <summary>正規形が現在の修飾状態＋VKと一致するか（ウィンドウ内ショートカット照合）。</summary>
    public static bool Matches(
        string combo, bool ctrl, bool alt, bool shift, bool meta, uint vk)
    {
        var (parsed, _) = ParseSyntax(combo, HotkeyPurpose.Summon.Label());
        if (parsed is null) return false;
        return parsed.Modifiers.Contains(Modifier.Ctrl) == ctrl
            && parsed.Modifiers.Contains(Modifier.Alt) == alt
            && parsed.Modifiers.Contains(Modifier.Shift) == shift
            && parsed.Modifiers.Contains(Modifier.Super) == meta
            && CodeToVk(parsed.MainKey) == vk;
    }
}

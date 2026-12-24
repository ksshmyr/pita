using System.Text;

namespace Pita.Core;

public enum MacroWarningReason
{
    Unknown,
    Invalid,
    ClipboardUnavailable,
    FifoEmpty,
    FifoImage,
}

public sealed record MacroWarning(string MacroText, MacroWarningReason Reason);

public sealed record MacroResult(
    string Text, IReadOnlyList<MacroWarning> Warnings, int FifoConsumed);

public readonly record struct MacroInfo(
    bool HasMacro, bool NeedsClipboard, bool NeedsFifo);

/// <summary>
/// 定型文マクロ（native版 core/macro_expand.rs の移植）。
/// {{date}} {{time}} {{datetime}}（書式・オフセット可）、{{clipboard}}、
/// {{fifo}} {{fifo:rest}}、\{{date}} エスケープ。
/// 未知・不正は記法を残して警告を返す。差し込んだ内容は再展開しない。
/// </summary>
public static class MacroExpand
{
    private const string EscapedOpen = "\0pita-macro-open\0";

    private abstract record Parsed;
    private sealed record DateMacro(string Format, List<(long Amount, char Unit)> Offset) : Parsed;
    private sealed record ClipboardMacro : Parsed;
    private sealed record FifoMacro(bool Rest) : Parsed;
    private sealed record UnknownMacro : Parsed;
    private sealed record InvalidMacro : Parsed;

    private static string? DefaultFormat(string name) => name switch
    {
        "date" => "yyyy/MM/dd",
        "time" => "HH:mm",
        "datetime" => "yyyy/MM/dd HH:mm",
        _ => null,
    };

    private static List<(long, char)>? ParseOffset(string s)
    {
        var terms = new List<(long, char)>();
        var i = 0;
        while (i < s.Length)
        {
            long sign;
            if (s[i] == '+') sign = 1;
            else if (s[i] == '-') sign = -1;
            else return null;
            i++;
            var start = i;
            long amount = 0;
            while (i < s.Length && char.IsAsciiDigit(s[i]))
            {
                try { amount = checked(amount * 10 + (s[i] - '0')); }
                catch (OverflowException) { return null; }
                i++;
            }
            if (i == start || i >= s.Length) return null;
            var unit = s[i];
            if (!"yMwdhms".Contains(unit)) return null;
            i++;
            terms.Add((sign * amount, unit));
        }
        return terms.Count == 0 ? null : terms;
    }

    private static Parsed ParseMacro(string inner)
    {
        var trimmed = inner.Trim();
        var nameLength = 0;
        while (nameLength < trimmed.Length && char.IsAsciiLetter(trimmed[nameLength]))
            nameLength++;
        if (nameLength == 0) return new InvalidMacro();
        var name = trimmed[..nameLength].ToLowerInvariant();
        var rest = trimmed[nameLength..].Trim();

        if (DefaultFormat(name) is { } defaultFormat)
        {
            string offsetPart;
            string format;
            var colon = rest.IndexOf(':');
            if (colon >= 0)
            {
                offsetPart = rest[..colon].Trim();
                format = rest[(colon + 1)..].Trim();
            }
            else
            {
                offsetPart = rest;
                format = defaultFormat;
            }
            if (format.Length == 0) return new InvalidMacro();
            var offset = offsetPart.Length == 0
                ? new List<(long, char)>()
                : ParseOffset(offsetPart);
            return offset is null
                ? new InvalidMacro()
                : new DateMacro(format, offset);
        }
        if (name == "clipboard")
            return rest.Length == 0 ? new ClipboardMacro() : new InvalidMacro();
        if (name == "fifo")
        {
            return rest switch
            {
                "" or ":next" => new FifoMacro(false),
                ":rest" or ":all" => new FifoMacro(true),
                _ => new InvalidMacro(),
            };
        }
        return new UnknownMacro();
    }

    private static List<(int Start, int End, string Inner)> Scan(string text)
    {
        var found = new List<(int, int, string)>();
        var i = 0;
        while (i + 1 < text.Length)
        {
            if (text[i] == '{' && text[i + 1] == '{')
            {
                var j = i + 2;
                while (j < text.Length && text[j] != '{' && text[j] != '}') j++;
                if (j + 1 < text.Length && text[j] == '}' && text[j + 1] == '}')
                {
                    found.Add((i, j + 2, text[(i + 2)..j]));
                    i = j + 2;
                    continue;
                }
            }
            i++;
        }
        return found;
    }

    public static MacroInfo Inspect(string text)
    {
        var unescaped = text.Replace("\\{{", EscapedOpen);
        var info = new MacroInfo(false, false, false);
        foreach (var (_, _, inner) in Scan(unescaped))
        {
            info = info with { HasMacro = true };
            info = ParseMacro(inner) switch
            {
                ClipboardMacro => info with { NeedsClipboard = true },
                FifoMacro => info with { NeedsFifo = true },
                _ => info,
            };
        }
        return info;
    }

    private static DateTime? ApplyOffset(
        DateTime now, List<(long Amount, char Unit)> offset)
    {
        var date = now;
        try
        {
            foreach (var (amount, unit) in offset)
            {
                date = unit switch
                {
                    // AddMonths/AddYears は月末を移動先の月末で丸める（1/31+1M→2/28）
                    'y' => date.AddYears(checked((int)amount)),
                    'M' => date.AddMonths(checked((int)amount)),
                    'w' => date.AddDays(checked(amount * 7)),
                    'd' => date.AddDays(amount),
                    'h' => date.AddHours(amount),
                    'm' => date.AddMinutes(amount),
                    's' => date.AddSeconds(amount),
                    _ => date,
                };
            }
        }
        catch (Exception ex) when (ex is ArgumentOutOfRangeException or OverflowException)
        {
            return null;
        }
        return date;
    }

    private static readonly string[] Weekdays = ["日", "月", "火", "水", "木", "金", "土"];

    private static string FormatDate(DateTime date, string format)
    {
        var hour12 = date.Hour % 12 == 0 ? 12 : date.Hour % 12;
        (string Symbol, string Value)[] tokens =
        [
            ("yyyy", date.Year.ToString("D4")),
            ("EEEE", Weekdays[(int)date.DayOfWeek] + "曜日"),
            ("EEE", Weekdays[(int)date.DayOfWeek]),
            ("yy", (date.Year % 100).ToString("D2")),
            ("MM", date.Month.ToString("D2")),
            ("dd", date.Day.ToString("D2")),
            ("HH", date.Hour.ToString("D2")),
            ("hh", hour12.ToString("D2")),
            ("mm", date.Minute.ToString("D2")),
            ("ss", date.Second.ToString("D2")),
            ("M", date.Month.ToString()),
            ("d", date.Day.ToString()),
            ("H", date.Hour.ToString()),
            ("h", hour12.ToString()),
            ("m", date.Minute.ToString()),
            ("s", date.Second.ToString()),
            ("a", date.Hour < 12 ? "午前" : "午後"),
        ];
        var output = new StringBuilder();
        var i = 0;
        while (i < format.Length)
        {
            if (format[i] == '\'')
            {
                if (i + 1 < format.Length && format[i + 1] == '\'')
                {
                    output.Append('\'');
                    i += 2;
                    continue;
                }
                var end = format.IndexOf('\'', i + 1);
                if (end < 0)
                {
                    output.Append(format[(i + 1)..]);
                    break;
                }
                output.Append(format[(i + 1)..end]);
                i = end + 1;
                continue;
            }
            var matched = false;
            foreach (var (symbol, value) in tokens)
            {
                if (format.AsSpan(i).StartsWith(symbol))
                {
                    output.Append(value);
                    i += symbol.Length;
                    matched = true;
                    break;
                }
            }
            if (!matched)
            {
                output.Append(format[i]);
                i++;
            }
        }
        return output.ToString();
    }

    /// <summary>
    /// 展開する。now はローカル時刻、clipboard は読めなければ null、
    /// fifo はキューの残り（貼る順、画像などテキストでない項目は null）。
    /// </summary>
    public static MacroResult Expand(
        string text,
        DateTime now,
        string? clipboard,
        IReadOnlyList<string?> fifo)
    {
        var warnings = new List<MacroWarning>();
        var fifoConsumed = 0;
        var unescaped = text.Replace("\\{{", EscapedOpen);
        var expanded = new StringBuilder();
        var last = 0;
        foreach (var (start, end, inner) in Scan(unescaped))
        {
            expanded.Append(unescaped[last..start]);
            var raw = unescaped[start..end];
            string replacement;
            switch (ParseMacro(inner))
            {
                case DateMacro dateMacro:
                    if (ApplyOffset(now, dateMacro.Offset) is { } shifted)
                    {
                        replacement = FormatDate(shifted, dateMacro.Format);
                    }
                    else
                    {
                        warnings.Add(new MacroWarning(raw, MacroWarningReason.Invalid));
                        replacement = raw;
                    }
                    break;
                case ClipboardMacro:
                    if (clipboard is not null) replacement = clipboard;
                    else
                    {
                        warnings.Add(new MacroWarning(
                            raw, MacroWarningReason.ClipboardUnavailable));
                        replacement = raw;
                    }
                    break;
                case FifoMacro fifoMacro:
                {
                    var remaining = fifo.Skip(Math.Min(fifoConsumed, fifo.Count)).ToList();
                    if (remaining.Count == 0)
                    {
                        warnings.Add(new MacroWarning(raw, MacroWarningReason.FifoEmpty));
                        replacement = raw;
                    }
                    else if (!fifoMacro.Rest)
                    {
                        if (remaining[0] is { } next)
                        {
                            fifoConsumed++;
                            replacement = next;
                        }
                        else
                        {
                            warnings.Add(new MacroWarning(raw, MacroWarningReason.FifoImage));
                            replacement = raw;
                        }
                    }
                    else
                    {
                        var texts = remaining.Where(t => t is not null).Cast<string>().ToList();
                        if (texts.Count == 0)
                        {
                            warnings.Add(new MacroWarning(raw, MacroWarningReason.FifoImage));
                            replacement = raw;
                        }
                        else
                        {
                            if (texts.Count < remaining.Count)
                                warnings.Add(new MacroWarning(
                                    raw, MacroWarningReason.FifoImage));
                            fifoConsumed += remaining.Count;
                            replacement = string.Join("\n", texts);
                        }
                    }
                    break;
                }
                case UnknownMacro:
                    warnings.Add(new MacroWarning(raw, MacroWarningReason.Unknown));
                    replacement = raw;
                    break;
                default:
                    warnings.Add(new MacroWarning(raw, MacroWarningReason.Invalid));
                    replacement = raw;
                    break;
            }
            expanded.Append(replacement);
            last = end;
        }
        expanded.Append(unescaped[last..]);
        return new MacroResult(
            expanded.ToString().Replace(EscapedOpen, "{{"), warnings, fifoConsumed);
    }
}

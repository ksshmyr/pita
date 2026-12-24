namespace Pita.Core;

public enum RecordSkipReason
{
    Paused,
    SecretFormat,
    AppExcluded,
    TextExcluded,
    SelfEcho,
    Blank,
}

/// <summary>
/// コピーを記録するかどうかの判定を1か所に集める。
/// secret形式は内容を読む前に App 側で判定し、ここへは真偽だけ渡す。
/// 除外を回避する口（--force 相当）は作らない。
/// </summary>
public static class RecordPolicy
{
    public static RecordSkipReason? CheckText(
        string text,
        bool paused,
        bool secretFormat,
        bool selfEcho,
        ClipboardSource? source,
        PitaSettings settings)
    {
        if (secretFormat) return RecordSkipReason.SecretFormat;
        if (selfEcho) return RecordSkipReason.SelfEcho;
        if (paused) return RecordSkipReason.Paused;
        if (string.IsNullOrWhiteSpace(text)) return RecordSkipReason.Blank;
        if (AppExclude.Check(source, settings.AppExcludeRuleList(), settings.PatternMode)
            is not null)
            return RecordSkipReason.AppExcluded;
        if (Exclude.Check(text, settings.ExcludePatternList, settings.PatternMode).Excluded)
            return RecordSkipReason.TextExcluded;
        return null;
    }

    public static RecordSkipReason? CheckImage(
        bool paused,
        bool secretFormat,
        bool selfEcho,
        ClipboardSource? source,
        PitaSettings settings)
    {
        if (secretFormat) return RecordSkipReason.SecretFormat;
        if (selfEcho) return RecordSkipReason.SelfEcho;
        if (paused) return RecordSkipReason.Paused;
        if (AppExclude.Check(source, settings.AppExcludeRuleList(), settings.PatternMode)
            is not null)
            return RecordSkipReason.AppExcluded;
        return null;
    }
}

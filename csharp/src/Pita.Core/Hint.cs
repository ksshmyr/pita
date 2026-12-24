namespace Pita.Core;

public enum HintContext
{
    First,
    Fifo,
    Snippets,
}

/// <summary>説明の段階的開示（native版 core/hint.rs の移植）。同じ説明を繰り返さない。</summary>
public static class Hint
{
    public const int FirstHintUseLimit = 5;

    public static readonly HintContext[] All =
        [HintContext.First, HintContext.Fifo, HintContext.Snippets];

    public static string ToStorageString(this HintContext context) => context switch
    {
        HintContext.Fifo => "fifo",
        HintContext.Snippets => "snippets",
        _ => "first",
    };

    public static HintContext? FromStorageString(string? value) => value switch
    {
        "first" => HintContext.First,
        "fifo" => HintContext.Fifo,
        "snippets" => HintContext.Snippets,
        _ => null,
    };

    public static string Text(this HintContext context) => context switch
    {
        HintContext.Fifo => "Ctrl+Vで1件ずつ貼る · Escで終了",
        HintContext.Snippets => "定型文: Enterで貼る · F2で編集",
        _ => "タイプで検索 · ↑↓+Enterで貼る · 設定はCtrl+,",
    };

    public static bool ShouldShow(
        HintContext context, IReadOnlySet<HintContext> seen, int useCount)
    {
        if (seen.Contains(context)) return false;
        if (context == HintContext.First && useCount >= FirstHintUseLimit) return false;
        return true;
    }

    /// <summary>文脈が変わった直後（FIFO中・定型文ビュー）を初回説明より優先する。</summary>
    public static HintContext? ActiveContext(
        bool queueActive, bool snippetsView, IReadOnlySet<HintContext> seen, int useCount)
    {
        var candidates = new List<HintContext>();
        if (queueActive) candidates.Add(HintContext.Fifo);
        if (snippetsView) candidates.Add(HintContext.Snippets);
        candidates.Add(HintContext.First);
        foreach (var candidate in candidates)
        {
            if (ShouldShow(candidate, seen, useCount)) return candidate;
        }
        return null;
    }
}

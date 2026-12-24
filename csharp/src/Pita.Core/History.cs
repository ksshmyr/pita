using System.Text;

namespace Pita.Core;

public enum SortMode
{
    Recent,
    Frequent,
    Snippets,
}

public static class SortModeExtensions
{
    public static string Label(this SortMode mode) => mode switch
    {
        SortMode.Frequent => "よく使う順",
        SortMode.Snippets => "定型文",
        _ => "新しい順",
    };

    public static SortMode Cycle(this SortMode mode, int direction = 1)
    {
        var modes = new[] { SortMode.Recent, SortMode.Frequent, SortMode.Snippets };
        var index = Array.IndexOf(modes, mode);
        return modes[((index + direction) % modes.Length + modes.Length) % modes.Length];
    }

    public static string ToStorageString(this SortMode mode) => mode switch
    {
        SortMode.Frequent => "frequent",
        SortMode.Snippets => "snippets",
        _ => "recent",
    };

    public static SortMode? FromStorageString(string? value) => value switch
    {
        "recent" => SortMode.Recent,
        "frequent" => SortMode.Frequent,
        "snippets" => SortMode.Snippets,
        _ => null,
    };
}

/// <summary>履歴のコアロジック。native版 core/history.rs の移植。時刻は引数注入。</summary>
public sealed class History
{
    public const int MaxHistory = 10_000;
    public const int DisplayLimit = 25;
    public const int MaxImages = 20;
    public const int MaxTextItemBytes = 1024 * 1024;
    public const int MaxImageItemChars = 16 * 1024 * 1024;
    public const int MaxPlaintextBytes = 64 * 1024 * 1024;

    private readonly List<HistoryItem> _items = [];
    private long _counter;
    private readonly Dictionary<string, (int Fingerprint, string Haystack)> _searchCache = [];

    public IReadOnlyList<HistoryItem> Items => _items;
    public int Count => _items.Count;

    public void Load(IEnumerable<HistoryItem> items)
    {
        _items.Clear();
        _items.AddRange(items);
        _searchCache.Clear();
        Trim();
    }

    public void ReplaceAll(IEnumerable<HistoryItem> items) => Load(items);
    public HistoryItem? Find(string id) => _items.Find(i => i.Id == id);

    /// <summary>同一本文は先頭へ繰り上げ useCount+1。ピン/グループ/メモ保持。空白だけは null。</summary>
    public HistoryItem? Add(string text, long now)
    {
        if (string.IsNullOrWhiteSpace(text)) return null;
        var existing = _items.FindIndex(i => !i.IsImage && i.Text == text);
        HistoryItem item;
        if (existing >= 0)
        {
            item = _items[existing] with
            {
                CopiedAt = now,
                UseCount = _items[existing].UseCount + 1,
            };
            _items.RemoveAt(existing);
        }
        else
        {
            item = HistoryItem.NewText($"{now}-{++_counter}", text, now);
        }
        _items.Insert(0, item);
        Trim();
        return item;
    }

    public HistoryItem? AddImage(string dataUrl, int width, int height, long now)
    {
        if (string.IsNullOrEmpty(dataUrl)) return null;
        var existing = _items.FindIndex(i => i.IsImage && i.ImageDataUrl == dataUrl);
        HistoryItem item;
        if (existing >= 0)
        {
            item = _items[existing] with
            {
                CopiedAt = now,
                UseCount = _items[existing].UseCount + 1,
                ImageWidth = width,
                ImageHeight = height,
            };
            _items.RemoveAt(existing);
        }
        else
        {
            item = HistoryItem.NewImage($"{now}-{++_counter}", dataUrl, width, height, now);
        }
        _items.Insert(0, item);
        Trim();
        return item;
    }

    public (HistoryItem Item, int Index)? RemoveWithIndex(string id)
    {
        var index = _items.FindIndex(i => i.Id == id);
        if (index < 0) return null;
        var item = _items[index];
        _items.RemoveAt(index);
        return (item, index);
    }

    public bool Remove(string id) => RemoveWithIndex(id) is not null;

    public bool Restore(HistoryItem item, int index)
    {
        if (_items.Any(i => i.Id == item.Id)) return false;
        _items.Insert(Math.Clamp(index, 0, _items.Count), item);
        Trim();
        return true;
    }

    public void Clear()
    {
        _items.Clear();
        _searchCache.Clear();
    }

    public bool? TogglePin(string id)
    {
        var index = _items.FindIndex(i => i.Id == id);
        if (index < 0) return null;
        _items[index] = _items[index] with { Pinned = !_items[index].Pinned };
        return _items[index].Pinned;
    }

    public bool SetSnippetMeta(string id, string? group, string? note)
    {
        var index = _items.FindIndex(i => i.Id == id);
        if (index < 0) return false;
        _items[index] = _items[index] with
        {
            Pinned = true,
            Group = Clean(group),
            Note = Clean(note),
        };
        return true;
    }

    internal static string? Clean(string? value)
    {
        var trimmed = value?.Trim();
        return string.IsNullOrEmpty(trimmed) ? null : trimmed;
    }

    private void Trim()
    {
        var rest = 0;
        var images = 0;
        var kept = new List<HistoryItem>(_items.Count);
        foreach (var item in _items)
        {
            if (item.Pinned) { kept.Add(item); continue; }
            rest++;
            if (rest > MaxHistory) continue;
            if (item.IsImage)
            {
                images++;
                if (images > MaxImages) continue;
            }
            kept.Add(item);
        }
        _items.Clear();
        _items.AddRange(kept);
    }

    public static IReadOnlyList<HistoryItem> Sort(IReadOnlyList<HistoryItem> items, SortMode mode)
    {
        if (mode == SortMode.Snippets)
        {
            return items.Where(i => i.Pinned)
                .OrderBy(i => i.Group ?? "", StringComparer.Ordinal)
                .ThenByDescending(i => i.CopiedAt)
                .ToList();
        }
        var pinned = items.Where(i => i.Pinned);
        var rest = items.Where(i => !i.Pinned);
        if (mode == SortMode.Frequent)
        {
            static IOrderedEnumerable<HistoryItem> ByUse(IEnumerable<HistoryItem> s) =>
                s.OrderByDescending(i => i.UseCount).ThenByDescending(i => i.CopiedAt);
            return ByUse(pinned).Concat(ByUse(rest)).ToList();
        }
        return pinned.Concat(rest).ToList();
    }

    public IReadOnlyList<HistoryItem> Search(string query, SortMode mode = SortMode.Recent) =>
        Filter(query, mode).Take(DisplayLimit).ToList();

    public int SearchCount(string query, SortMode mode = SortMode.Recent) =>
        Filter(query, mode).Count();

    private IEnumerable<HistoryItem> Filter(string query, SortMode mode)
    {
        var terms = Normalize(query)
            .Split([' ', '\t', '　', '\r', '\n'], StringSplitOptions.RemoveEmptyEntries);
        IEnumerable<HistoryItem> result = Sort(_items, mode);
        if (terms.Length > 0)
            result = result.Where(item => terms.All(Haystack(item).Contains));
        return result;
    }

    private string Haystack(HistoryItem item)
    {
        var fingerprint = HashCode.Combine(item.Text, item.Group, item.Note, item.IsImage);
        if (_searchCache.TryGetValue(item.Id, out var cached)
            && cached.Fingerprint == fingerprint)
            return cached.Haystack;
        var haystack = Normalize(
            item.Text + "\n" + (item.IsImage ? "画像 image" : "")
            + "\n" + (item.Note ?? "") + "\n" + (item.Group ?? ""));
        if (_searchCache.Count > MaxHistory + 1024) _searchCache.Clear();
        _searchCache[item.Id] = (fingerprint, haystack);
        return haystack;
    }

    public static string Normalize(string s) =>
        s.Normalize(NormalizationForm.FormKC).ToLowerInvariant();

    /// <summary>まとめ貼り: コピーした順（古い順）に改行連結。画像は除く。</summary>
    public string JoinForPaste(IReadOnlySet<string> selectedIds) =>
        string.Join("\n", _items
            .Where(i => selectedIds.Contains(i.Id) && !i.IsImage)
            .Reverse()
            .Select(i => i.Text));

    public int JoinSkippedImages(IReadOnlySet<string> selectedIds) =>
        _items.Count(i => selectedIds.Contains(i.Id) && i.IsImage);

    private const string QuickKeys = "123456789abcdefghijklmnopqrstuvwxyz";

    public static string QuickKeyForIndex(int index) =>
        index >= 0 && index < QuickKeys.Length ? QuickKeys[index].ToString() : "";

    public static int IndexForQuickKey(char key) =>
        QuickKeys.IndexOf(char.ToLowerInvariant(key));

    public static int MoveSelection(int current, int delta, int length)
    {
        if (length <= 0) return -1;
        if (current < 0) return delta > 0 ? 0 : delta < 0 ? length - 1 : -1;
        return Math.Clamp(current + delta, 0, length - 1);
    }

    public static string FormatRelativeTime(long copiedAt, long now)
    {
        var minutes = Math.Max(0, now - copiedAt) / 60_000;
        if (minutes < 1) return "今";
        if (minutes < 60) return $"{minutes}分前";
        var hours = minutes / 60;
        if (hours < 24) return $"{hours}時間前";
        var days = hours / 24;
        if (days < 30) return $"{days}日前";
        return DateTimeOffset.FromUnixTimeMilliseconds(copiedAt)
            .ToLocalTime().ToString("M/d");
    }

    /// <summary>保存容量ガード（native版 storage.rs）。元の履歴は変えない。</summary>
    public static IReadOnlyList<HistoryItem> FitForStorage(
        IReadOnlyList<HistoryItem> items, int budgetBytes = MaxPlaintextBytes)
    {
        var capped = items.Where(item => item.IsImage
            ? (item.ImageDataUrl?.Length ?? 0) <= MaxImageItemChars
            : Encoding.UTF8.GetByteCount(item.Text) <= MaxTextItemBytes).ToList();

        static int ApproxBytes(HistoryItem item) =>
            Encoding.UTF8.GetByteCount(item.Text)
            + (item.ImageDataUrl?.Length ?? 0)
            + Encoding.UTF8.GetByteCount(item.Group ?? "")
            + Encoding.UTF8.GetByteCount(item.Note ?? "")
            + 128;

        var total = capped.Sum(ApproxBytes);
        if (total <= budgetBytes) return capped;
        var kept = new List<HistoryItem>(capped);
        for (var i = kept.Count - 1; i >= 0 && total > budgetBytes; i--)
        {
            if (kept[i].Pinned) continue;
            total -= ApproxBytes(kept[i]);
            kept.RemoveAt(i);
        }
        for (var i = kept.Count - 1; i >= 0 && total > budgetBytes; i--)
        {
            total -= ApproxBytes(kept[i]);
            kept.RemoveAt(i);
        }
        return kept;
    }
}

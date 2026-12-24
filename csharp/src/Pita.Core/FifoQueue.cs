namespace Pita.Core;

public enum QueueMode
{
    Fifo,
    Lifo,
}

public static class QueueModeExtensions
{
    public static string Label(this QueueMode mode) =>
        mode == QueueMode.Fifo ? "FIFO" : "LIFO";
}

public readonly record struct JoinRemaining(string Text, int Count, int Skipped);

/// <summary>
/// FIFO/LIFO連続貼り付けキュー（native版 core/fifo.rs の移植）。
/// undoはキューの位置を戻すだけ。貼り付け先の文字は消さない。
/// </summary>
public sealed class FifoQueue
{
    private readonly List<HistoryItem> _items;

    public FifoQueue(IEnumerable<HistoryItem> items, QueueMode mode, int index = 0)
    {
        _items = items.ToList();
        Mode = mode;
        Index = Math.Clamp(index, 0, _items.Count);
    }

    public IReadOnlyList<HistoryItem> Items => _items;
    public int Index { get; private set; }
    public QueueMode Mode { get; }
    public HistoryItem? Current => Index < _items.Count ? _items[Index] : null;
    public int Remaining => Math.Max(0, _items.Count - Index);
    public bool Done => Index >= _items.Count;

    /// <summary>選択集合から作る。履歴は新しい順なのでFIFOは逆順、LIFOはそのまま。</summary>
    public static FifoQueue Start(
        IReadOnlyList<HistoryItem> history, IReadOnlySet<string> selectedIds, QueueMode mode)
    {
        var selected = history.Where(i => selectedIds.Contains(i.Id)).ToList();
        if (mode == QueueMode.Fifo) selected.Reverse();
        return new FifoQueue(selected, mode);
    }

    public static FifoQueue Empty(QueueMode mode) => new([], mode);

    /// <summary>モード中にコピーした1件を入れる。FIFOは末尾、LIFOは次に貼る位置。</summary>
    public void Append(HistoryItem item)
    {
        if (Mode == QueueMode.Fifo) _items.Add(item);
        else _items.Insert(Index, item);
    }

    public bool RemoveItem(int position)
    {
        if (position < Index || position >= _items.Count) return false;
        _items.RemoveAt(position);
        return true;
    }

    public bool MoveItem(int from, int to)
    {
        bool InRange(int p) => p >= Index && p < _items.Count;
        if (!InRange(from) || !InRange(to) || from == to) return false;
        var moved = _items[from];
        _items.RemoveAt(from);
        _items.Insert(to, moved);
        return true;
    }

    public JoinRemaining JoinRemaining()
    {
        var rest = _items.Skip(Index).ToList();
        var texts = rest.Where(i => !i.IsImage).Select(i => i.Text).ToList();
        return new JoinRemaining(
            string.Join("\n", texts), texts.Count, rest.Count - texts.Count);
    }

    public void Advance() => Index = Math.Min(Index + 1, _items.Count);
    public void Undo() => Index = Math.Max(Index - 1, 0);

    /// <summary>改行区切りを1行ずつに分ける。CRLF/CR/LF対応、空行は飛ばす。</summary>
    public static IReadOnlyList<string> SplitLines(string text) =>
        text.Split(["\r\n", "\r", "\n"], StringSplitOptions.None)
            .Where(line => line.Length > 0)
            .ToList();

    /// <summary>複数行テキストを1行ずつ貼るキューにする。定型文の行は定型文のまま（マクロ展開用）。</summary>
    public static FifoQueue FromLines(HistoryItem item, QueueMode mode)
    {
        var items = SplitLines(item.Text)
            .Select((line, i) => HistoryItem.NewText($"{item.Id}-line-{i}", line, item.CopiedAt)
                with { Pinned = item.Pinned })
            .ToList();
        if (mode == QueueMode.Lifo) items.Reverse();
        return new FifoQueue(items, mode);
    }

    public static string Preview(HistoryItem item)
    {
        if (item.IsImage)
            return $"画像 {item.ImageWidth?.ToString() ?? "?"}×{item.ImageHeight?.ToString() ?? "?"}";
        var firstLine = item.Text.Split('\n')[0].TrimEnd('\r');
        // サロゲートペアを割らないよう書記素寄りに切る（Rune単位）
        var runes = firstLine.EnumerateRunes().ToList();
        return runes.Count > 40
            ? string.Concat(runes.Take(40).Select(r => r.ToString())) + "…"
            : firstLine;
    }
}

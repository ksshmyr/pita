using System.Text;

namespace Pita.Core;

/// <summary>定型文の下書き。グループ・メモは任意、本文が本体。</summary>
public sealed record SnippetDraft(string? Group, string? Note, string Text);

public sealed record ParsedTemplatesCsv(IReadOnlyList<SnippetDraft> Rows, int Skipped);

public sealed record TemplateImportResult(
    IReadOnlyList<HistoryItem> Items, int Added, int Updated);

/// <summary>定型文の作成・編集・CSV入出力（native版 core/templates.rs の移植）。</summary>
public static class Templates
{
    private static long _counter;

    static Templates()
    {
        // Shift_JIS (code page 932) を .NET でも使えるようにする
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
    }

    private static SnippetDraft Normalize(SnippetDraft draft) => new(
        History.Clean(draft.Group), History.Clean(draft.Note), draft.Text);

    /// <summary>新規作成。同じ本文があれば重複させず定型文化してメタ更新（使用回数保持）。</summary>
    public static IReadOnlyList<HistoryItem> Create(
        IReadOnlyList<HistoryItem> items, SnippetDraft draft, long now)
    {
        if (string.IsNullOrWhiteSpace(draft.Text)) return items;
        var normalized = Normalize(draft);
        var existing = items.FirstOrDefault(i => !i.IsImage && i.Text == normalized.Text);
        if (existing is not null)
        {
            return items.Select(i => i.Id == existing.Id
                ? i with { Pinned = true, Group = normalized.Group, Note = normalized.Note }
                : i).ToList();
        }
        var head = HistoryItem.NewText(
            $"snippet-{now}-{Interlocked.Increment(ref _counter)}", normalized.Text, now)
            with { Pinned = true, Group = normalized.Group, Note = normalized.Note };
        return [head, .. items];
    }

    /// <summary>編集。本文が別項目と重なればその別項目を取り除いて統合する。</summary>
    public static IReadOnlyList<HistoryItem> Update(
        IReadOnlyList<HistoryItem> items, string id, SnippetDraft draft)
    {
        if (string.IsNullOrWhiteSpace(draft.Text)) return items;
        if (!items.Any(i => i.Id == id)) return items;
        var normalized = Normalize(draft);
        return items
            .Where(i => i.Id == id || i.Text != normalized.Text || i.IsImage)
            .Select(i => i.Id == id
                ? i with
                {
                    Text = normalized.Text,
                    Pinned = true,
                    Group = normalized.Group,
                    Note = normalized.Note,
                }
                : i)
            .ToList();
    }

    public static IReadOnlyList<string> Groups(IReadOnlyList<HistoryItem> items) =>
        items.Where(i => i.Pinned && i.Group is not null)
            .Select(i => i.Group!)
            .Distinct(StringComparer.Ordinal)
            .OrderBy(g => g, StringComparer.Ordinal)
            .ToList();

    /// <summary>UTF-8として厳密に読めればUTF-8、読めなければShift_JIS。BOMは落とす。</summary>
    public static string DecodeCsvBytes(byte[] bytes)
    {
        string text;
        try
        {
            text = new UTF8Encoding(encoderShouldEmitUTF8Identifier: false,
                throwOnInvalidBytes: true).GetString(bytes);
        }
        catch (DecoderFallbackException)
        {
            text = Encoding.GetEncoding(932).GetString(bytes);
        }
        return text.TrimStart('﻿');
    }

    private static List<List<string>> ParseCsvRows(string text)
    {
        var rows = new List<List<string>>();
        var row = new List<string>();
        var field = new StringBuilder();
        var inQuotes = false;
        var fieldStarted = false;
        for (var i = 0; i < text.Length; i++)
        {
            var ch = text[i];
            if (inQuotes)
            {
                if (ch == '"')
                {
                    if (i + 1 < text.Length && text[i + 1] == '"')
                    {
                        field.Append('"');
                        i++;
                    }
                    else inQuotes = false;
                }
                else field.Append(ch);
            }
            else if (ch == '"' && !fieldStarted)
            {
                inQuotes = true;
                fieldStarted = true;
            }
            else if (ch == ',')
            {
                row.Add(field.ToString());
                field.Clear();
                fieldStarted = false;
            }
            else if (ch is '\n' or '\r')
            {
                if (ch == '\r' && i + 1 < text.Length && text[i + 1] == '\n') i++;
                row.Add(field.ToString());
                field.Clear();
                fieldStarted = false;
                rows.Add(row);
                row = [];
            }
            else
            {
                field.Append(ch);
                fieldStarted = true;
            }
        }
        if (fieldStarted || field.Length > 0 || row.Count > 0)
        {
            row.Add(field.ToString());
            rows.Add(row);
        }
        return rows;
    }

    private static readonly HashSet<string> HeaderCells =
        ["グループ", "グループ名", "メモ", "本文", "group", "note", "text"];

    /// <summary>
    /// 列は グループ名,メモ,本文。2列はメモ,本文、1列は本文、4列目以降は本文の一部。
    /// ヘッダ行と空行は飛ばし、本文が空の行は Skipped に数える。
    /// </summary>
    public static ParsedTemplatesCsv ParseCsv(string text)
    {
        text = text.TrimStart('﻿');
        var rows = new List<SnippetDraft>();
        var skipped = 0;
        var seenContent = false;
        foreach (var cells in ParseCsvRows(text))
        {
            if (cells.All(c => string.IsNullOrWhiteSpace(c))) continue;
            var isFirstRow = !seenContent;
            seenContent = true;
            if (isFirstRow && cells.Count >= 2
                && cells.All(c => HeaderCells.Contains(c.Trim().ToLowerInvariant())))
                continue;
            string? group, note, body;
            if (cells.Count >= 3)
            {
                group = cells[0];
                note = cells[1];
                body = string.Join(",", cells.Skip(2));
            }
            else if (cells.Count == 2)
            {
                group = null;
                note = cells[0];
                body = cells[1];
            }
            else
            {
                group = null;
                note = null;
                body = cells[0];
            }
            if (string.IsNullOrWhiteSpace(body))
            {
                skipped++;
                continue;
            }
            rows.Add(Normalize(new SnippetDraft(group, note, body)));
        }
        return new ParsedTemplatesCsv(rows, skipped);
    }

    /// <summary>取り込み。ファイルで上にある行ほど新しい扱いにし、並びを画面でも保つ。</summary>
    public static TemplateImportResult Import(
        IReadOnlyList<HistoryItem> items, IReadOnlyList<SnippetDraft> rows, long now)
    {
        IReadOnlyList<HistoryItem> next = items;
        var added = 0;
        var updated = 0;
        for (var index = 0; index < rows.Count; index++)
        {
            var row = rows[index];
            if (string.IsNullOrWhiteSpace(row.Text)) continue;
            var exists = next.Any(i => !i.IsImage && i.Text == row.Text);
            next = Create(next, row, now + (rows.Count - index));
            if (exists) updated++;
            else added++;
        }
        return new TemplateImportResult(next, added, updated);
    }

    private static string EscapeCsvField(string value) =>
        value.Contains(',') || value.Contains('"')
        || value.Contains('\r') || value.Contains('\n')
            ? "\"" + value.Replace("\"", "\"\"") + "\""
            : value;

    /// <summary>定型文だけを グループ,メモ,本文 のCSVにする（定型文ビューの並び順）。</summary>
    public static string ToCsv(IReadOnlyList<HistoryItem> items)
    {
        var lines = new List<string> { "グループ,メモ,本文" };
        foreach (var item in History.Sort(items, SortMode.Snippets))
        {
            if (item.IsImage) continue;
            lines.Add(string.Join(",", new[]
            {
                EscapeCsvField(item.Group ?? ""),
                EscapeCsvField(item.Note ?? ""),
                EscapeCsvField(item.Text),
            }));
        }
        return string.Join("\r\n", lines) + "\r\n";
    }

    /// <summary>Excelで文字化けしないBOM付きUTF-8。</summary>
    public static byte[] ToCsvBytes(IReadOnlyList<HistoryItem> items) =>
        [.. Encoding.UTF8.GetPreamble(), .. Encoding.UTF8.GetBytes(ToCsv(items))];
}

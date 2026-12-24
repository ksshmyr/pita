using System.Text;
using Pita.Core;
using Xunit;

namespace Pita.Core.Tests;

public class HistoryFeatureTests
{
    private static HistoryItem Item(string id, string text, long at = 1000) =>
        HistoryItem.NewText(id, text, at);

    [Fact]
    public void 空白だけは追加しない_ピンとメタは再コピーで保持()
    {
        var h = new History();
        Assert.Null(h.Add("   ", 1000));
        h.Add("挨拶", 1000);
        var id = h.Items[0].Id;
        h.SetSnippetMeta(id, "連絡", "メモ");
        h.Add("別", 2000);
        h.Add("挨拶", 3000);
        Assert.Equal("挨拶", h.Items[0].Text);
        Assert.True(h.Items[0].Pinned);
        Assert.Equal("連絡", h.Items[0].Group);
        Assert.Equal("メモ", h.Items[0].Note);
    }

    [Fact]
    public void 画像は重複集約し上限20件_検索は画像で当たる()
    {
        var h = new History();
        for (var i = 0; i < 25; i++)
            h.AddImage($"data:image/png;base64,{i}", 100, 50, 1000 + i);
        Assert.Equal(20, h.Items.Count(i => i.IsImage));
        h.AddImage("data:image/png;base64,24", 100, 50, 9999);
        Assert.Equal(20, h.Items.Count(i => i.IsImage));
        Assert.Equal(2, h.Items[0].UseCount);
        Assert.NotEmpty(h.Search("画像"));
        Assert.NotEmpty(h.Search("image"));
    }

    [Fact]
    public void 並び替え_よく使う順と定型文グループ順()
    {
        var items = new[]
        {
            Item("a", "a", 300) with { UseCount = 1 },
            Item("b", "b", 200) with { UseCount = 5 },
            Item("c", "c", 100) with { Pinned = true, Group = "連絡", UseCount = 1 },
            Item("d", "d", 400) with { Pinned = true, Group = "住所", UseCount = 9 },
        };
        Assert.Equal(["c", "d", "a", "b"],
            History.Sort(items, SortMode.Recent).Select(i => i.Id));
        Assert.Equal(["d", "c", "b", "a"],
            History.Sort(items, SortMode.Frequent).Select(i => i.Id));
        Assert.Equal(["d", "c"],
            History.Sort(items, SortMode.Snippets).Select(i => i.Id));
    }

    [Fact]
    public void まとめ貼りは古い順_画像は除く()
    {
        var h = new History();
        h.Load([
            Item("c", "3番目", 300),
            HistoryItem.NewImage("img", "data:x", 1, 1, 250),
            Item("b", "2番目", 200),
            Item("a", "1番目", 100),
        ]);
        var selected = new HashSet<string> { "a", "b", "c", "img" };
        Assert.Equal("1番目\n2番目\n3番目", h.JoinForPaste(selected));
        Assert.Equal(1, h.JoinSkippedImages(selected));
    }

    [Fact]
    public void 削除と復元_クイックキー_相対時刻()
    {
        var h = new History();
        h.Load([Item("a", "a"), Item("b", "b")]);
        var removed = h.RemoveWithIndex("a");
        Assert.NotNull(removed);
        Assert.True(h.Restore(removed!.Value.Item, removed.Value.Index));
        Assert.Equal("a", h.Items[0].Id);
        Assert.False(h.Restore(removed.Value.Item, 0));
        Assert.Equal("1", History.QuickKeyForIndex(0));
        Assert.Equal("a", History.QuickKeyForIndex(9));
        Assert.Equal(9, History.IndexForQuickKey('A'));
        Assert.Equal(-1, History.IndexForQuickKey('!'));
        Assert.Equal("今", History.FormatRelativeTime(1000, 1000));
        Assert.Equal("5分前", History.FormatRelativeTime(0, 5 * 60_000));
        Assert.Equal("3日前", History.FormatRelativeTime(0, 3 * 86_400_000L));
    }

    [Fact]
    public void 保存容量ガード_巨大項目と予算超過()
    {
        var huge = Item("huge", new string('a', History.MaxTextItemBytes + 1));
        var small = Item("small", "ok");
        var fitted = History.FitForStorage([huge, small]);
        Assert.Single(fitted);
        Assert.Equal("small", fitted[0].Id);
    }
}

public class FifoTests
{
    private static List<HistoryItem> HistoryItems() =>
    [
        HistoryItem.NewText("c", "3番目", 300),
        HistoryItem.NewText("b", "2番目", 200),
        HistoryItem.NewText("a", "1番目", 100),
    ];

    [Fact]
    public void Fifoは古い順_Lifoは新しい順()
    {
        var selected = new HashSet<string> { "a", "b", "c" };
        var fifo = FifoQueue.Start(HistoryItems(), selected, QueueMode.Fifo);
        Assert.Equal(["a", "b", "c"], fifo.Items.Select(i => i.Id));
        var lifo = FifoQueue.Start(HistoryItems(), selected, QueueMode.Lifo);
        Assert.Equal(["c", "b", "a"], lifo.Items.Select(i => i.Id));
    }

    [Fact]
    public void 収集中コピー_Fifoは末尾_Lifoは次位置_履歴には入らない前提()
    {
        var fifo = FifoQueue.Empty(QueueMode.Fifo);
        fifo.Append(HistoryItem.NewText("1", "one", 1));
        fifo.Append(HistoryItem.NewText("2", "two", 2));
        Assert.Equal("one", fifo.Current!.Text);
        fifo.Advance();
        fifo.Append(HistoryItem.NewText("3", "three", 3));
        Assert.Equal(["one", "two", "three"], fifo.Items.Select(i => i.Text));

        var lifo = FifoQueue.Empty(QueueMode.Lifo);
        lifo.Append(HistoryItem.NewText("1", "one", 1));
        lifo.Append(HistoryItem.NewText("2", "two", 2));
        Assert.Equal("two", lifo.Current!.Text);
    }

    [Fact]
    public void 進行_undo_編集_連結()
    {
        var q = FifoQueue.Start(
            HistoryItems(), new HashSet<string> { "a", "b", "c" }, QueueMode.Fifo);
        q.Advance();
        Assert.Equal(2, q.Remaining);
        Assert.False(q.RemoveItem(0)); // 貼り済みは消せない
        Assert.True(q.MoveItem(2, 1));
        Assert.Equal("3番目", q.Current!.Text);
        var joined = q.JoinRemaining();
        Assert.Equal("3番目\n2番目", joined.Text);
        q.Undo();
        Assert.Equal("1番目", q.Current!.Text);
        q.Advance(); q.Advance(); q.Advance(); q.Advance();
        Assert.True(q.Done);
        Assert.Equal(3, q.Index);
    }

    [Fact]
    public void 改行区切りを1行ずつ_空行飛ばし()
    {
        var item = HistoryItem.NewText("x", "a\r\n\r\nb\nc", 100) with { Pinned = true };
        var q = FifoQueue.FromLines(item, QueueMode.Fifo);
        Assert.Equal(["a", "b", "c"], q.Items.Select(i => i.Text));
        Assert.All(q.Items, i => Assert.True(i.Pinned));
        var lifo = FifoQueue.FromLines(item, QueueMode.Lifo);
        Assert.Equal(["c", "b", "a"], lifo.Items.Select(i => i.Text));
    }
}

public class TemplatesTests
{
    [Fact]
    public void 作成_重複統合_編集統合_グループ一覧()
    {
        IReadOnlyList<HistoryItem> items =
            [HistoryItem.NewText("1", "履歴", 1000)];
        items = Templates.Create(items, new SnippetDraft("連絡", "挨拶", "お世話に"), 2000);
        Assert.True(items[0].Pinned);
        Assert.Equal("連絡", items[0].Group);
        items = Templates.Create(items, new SnippetDraft("住所", null, "お世話に"), 3000);
        Assert.Equal(2, items.Count);
        Assert.Equal("住所", items[0].Group);
        var id = items[0].Id;
        items = Templates.Update(items, id, new SnippetDraft("", "新メモ", "履歴"));
        Assert.Single(items);
        Assert.Equal(id, items[0].Id);
        Assert.Null(items[0].Group);
        Assert.Empty(Templates.Groups(items));
        Assert.Equal(items, Templates.Create(items, new SnippetDraft(null, null, "  "), 1));
    }

    [Fact]
    public void Csv_ヘッダ_引用符_列数_空本文()
    {
        var csv = "グループ,メモ,本文\r\n連絡,挨拶,\"お世話に\nなります\"\r\n"
            + "メモだけ,本文2\r\n本文3\r\n連絡,空,\r\n";
        var parsed = Templates.ParseCsv(csv);
        Assert.Equal(3, parsed.Rows.Count);
        Assert.Equal(1, parsed.Skipped);
        Assert.Equal("お世話に\nなります", parsed.Rows[0].Text);
        Assert.Equal("メモだけ", parsed.Rows[1].Note);
        Assert.Equal("本文3", parsed.Rows[2].Text);
    }

    [Fact]
    public void Csv_書き出し往復と取り込み件数_並び保持()
    {
        IReadOnlyList<HistoryItem> items = [];
        var parsed = Templates.ParseCsv("連絡,,一行目\n住所,,二行目\n連絡,,一行目\n");
        var result = Templates.Import(items, parsed.Rows, 10_000);
        Assert.Equal(2, result.Added);
        Assert.Equal(1, result.Updated);
        var csv = Templates.ToCsv(result.Items);
        var reparsed = Templates.ParseCsv(csv);
        Assert.Equal(2, reparsed.Rows.Count);
        Assert.Contains("一行目", csv);
        var bytes = Templates.ToCsvBytes(result.Items);
        Assert.Equal(0xEF, bytes[0]); // BOM
    }

    [Fact]
    public void Csv_ShiftJis取り込み()
    {
        Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
        var sjis = Encoding.GetEncoding(932).GetBytes("連絡,挨拶,お世話になっております\r\n");
        var text = Templates.DecodeCsvBytes(sjis);
        var parsed = Templates.ParseCsv(text);
        Assert.Single(parsed.Rows);
        Assert.Equal("お世話になっております", parsed.Rows[0].Text);
        Assert.Equal("連絡", parsed.Rows[0].Group);
    }
}

public class MacroTests
{
    private static readonly DateTime Now = new(2026, 12, 19, 9, 5, 3); // 土曜日

    private static MacroResult Expand(string text) =>
        MacroExpand.Expand(text, Now, null, []);

    [Fact]
    public void 日時既定と書式と曜日()
    {
        Assert.Equal("2026/12/19", Expand("{{date}}").Text);
        Assert.Equal("09:05", Expand("{{time}}").Text);
        Assert.Equal("2026/12/19 09:05", Expand("{{datetime}}").Text);
        Assert.Equal("2026-12-19 09:05:03",
            Expand("{{date:yyyy-MM-dd HH:mm:ss}}").Text);
        Assert.Equal("土曜日", Expand("{{date:EEEE}}").Text);
        Assert.Equal("午前 09:05", Expand("{{time:a hh:mm}}").Text);
        Assert.Equal("2026/12/19T09:05",
            Expand("{{date:yyyy/MM/dd'T'HH:mm}}").Text);
    }

    [Fact]
    public void オフセット_月末丸め_複合()
    {
        Assert.Equal("2026/12/20", Expand("{{date+1d}}").Text);
        Assert.Equal("06:05", Expand("{{time-3h}}").Text);
        Assert.Equal("2026/12/20 21:05", Expand("{{datetime+1d+12h}}").Text);
        var jan31 = new DateTime(2026, 1, 31, 9, 0, 0);
        Assert.Equal("2026/02/28",
            MacroExpand.Expand("{{date+1M}}", jan31, null, []).Text);
    }

    [Fact]
    public void クリップボードとFifo消費_画像と空は警告して残す()
    {
        var result = MacroExpand.Expand(
            "{{clipboard}}/{{fifo}}/{{fifo:rest}}",
            Now, "現在", ["次", "残り1", null, "残り2"]);
        Assert.Equal("現在/次/残り1\n残り2", result.Text);
        Assert.Equal(4, result.FifoConsumed);
        Assert.Contains(result.Warnings, w => w.Reason == MacroWarningReason.FifoImage);

        var empty = Expand("{{fifo}}");
        Assert.Equal("{{fifo}}", empty.Text);
        Assert.Equal(MacroWarningReason.FifoEmpty, empty.Warnings[0].Reason);

        var image = MacroExpand.Expand("{{fifo}}", Now, null, [null]);
        Assert.Equal(MacroWarningReason.FifoImage, image.Warnings[0].Reason);
        Assert.Equal(0, image.FifoConsumed);
    }

    [Fact]
    public void 未知_不正_エスケープ_再展開しない()
    {
        Assert.Equal("{{foo}}", Expand("{{foo}}").Text);
        Assert.Equal(MacroWarningReason.Unknown, Expand("{{foo}}").Warnings[0].Reason);
        Assert.Equal("{{date}}", Expand("\\{{date}}").Text);
        Assert.Empty(Expand("\\{{date}}").Warnings);
        var nested = MacroExpand.Expand(
            "{{clipboard}}", Now, "{{date}}", []);
        Assert.Equal("{{date}}", nested.Text);
        var info = MacroExpand.Inspect("{{clipboard}} {{fifo}} \\{{date}}");
        Assert.True(info.HasMacro && info.NeedsClipboard && info.NeedsFifo);
    }
}

public class HotkeyTests
{
    private static readonly (HotkeyPurpose, string)[] NoOthers = [];

    [Fact]
    public void 正規化_表記ゆれ_表示()
    {
        Assert.Equal("ctrl+shift+KeyV",
            Hotkey.NormalizeFor(HotkeyPurpose.Summon, " Shift + Control + v ", NoOthers).Value);
        Assert.Equal("alt+super+Digit1",
            Hotkey.NormalizeFor(HotkeyPurpose.Summon, "option+command+Digit1", NoOthers).Value);
        Assert.Equal("Ctrl+Shift+V", Hotkey.DisplayLabel("ctrl+shift+KeyV"));
        Assert.Equal("Ctrl+,", Hotkey.DisplayLabel("ctrl+Comma"));
    }

    [Fact]
    public void 予約_重複_修飾不足_Fキーは1修飾可()
    {
        var reserved = Hotkey.NormalizeFor(HotkeyPurpose.Summon, "ctrl+KeyV", NoOthers);
        Assert.Null(reserved.Value);
        Assert.Contains("貼り付け", reserved.Error);
        var duplicate = Hotkey.NormalizeFor(
            HotkeyPurpose.Fifo, "ctrl+shift+KeyV",
            [(HotkeyPurpose.Summon, "ctrl+shift+KeyV")]);
        Assert.Contains("呼び出し", duplicate.Error);
        // 自分と同じ組み合わせの再入力は許す
        Assert.NotNull(Hotkey.NormalizeFor(
            HotkeyPurpose.Fifo, "ctrl+shift+KeyF",
            [(HotkeyPurpose.Fifo, "ctrl+shift+KeyF")]).Value);
        Assert.Null(Hotkey.NormalizeFor(
            HotkeyPurpose.Summon, "ctrl+KeyV", NoOthers).Value);
        Assert.Null(Hotkey.NormalizeFor(
            HotkeyPurpose.Summon, "shift+KeyV", NoOthers).Value);
        Assert.NotNull(Hotkey.NormalizeFor(
            HotkeyPurpose.Summon, "ctrl+F9", NoOthers).Value);
        Assert.Null(Hotkey.NormalizeFor(
            HotkeyPurpose.Summon, "ctrl+shift+Enter", NoOthers).Value);
    }

    [Fact]
    public void キャプチャ_間隔丸め_サニタイズ優先順位()
    {
        Assert.IsType<HotkeyCaptureResult.Pending>(
            Hotkey.FromKeyEvent(HotkeyPurpose.Summon, "ControlLeft",
                true, false, false, false, NoOthers));
        Assert.IsType<HotkeyCaptureResult.Cancel>(
            Hotkey.FromKeyEvent(HotkeyPurpose.Summon, "Escape",
                false, false, false, false, NoOthers));
        var captured = Assert.IsType<HotkeyCaptureResult.Captured>(
            Hotkey.FromKeyEvent(HotkeyPurpose.Summon, "KeyV",
                true, false, true, false, NoOthers));
        Assert.Equal("ctrl+shift+KeyV", captured.Combo);

        Assert.Equal(400, Hotkey.ClampDoubleCtrlInterval(double.NaN));
        Assert.Equal(150, Hotkey.ClampDoubleCtrlInterval(10));
        Assert.Equal(1000, Hotkey.ClampDoubleCtrlInterval(5000));
        Assert.Equal(450, Hotkey.ClampDoubleCtrlInterval(430));

        var sanitized = Hotkey.Sanitize(new HotkeySettings(
            "ctrl+shift+KeyF", "壊れた", "ctrl+shift+KeyF", true, 400));
        Assert.Equal("ctrl+shift+KeyF", sanitized.Summon);
        Assert.Equal("ctrl+alt+KeyF", sanitized.Fifo);
        Assert.Equal("ctrl+shift+KeyL", sanitized.Lifo);
    }

    [Fact]
    public void Windows変換と照合()
    {
        var windows = Hotkey.ToWindowsHotkey("ctrl+shift+KeyV");
        Assert.NotNull(windows);
        Assert.Equal(0x0002u | 0x0004u, windows!.Value.Modifiers);
        Assert.Equal((uint)'V', windows.Value.Vk);
        Assert.Equal("KeyV", Hotkey.VkToCode('V'));
        Assert.True(Hotkey.Matches(
            "ctrl+shift+KeyF", ctrl: true, alt: false, shift: true, meta: false, 'F'));
        Assert.False(Hotkey.Matches(
            "ctrl+shift+KeyF", ctrl: true, alt: true, shift: true, meta: false, 'F'));
    }
}

public class ExcludeFeatureTests
{
    [Fact]
    public void 平文モードは部分一致_正規表現モードは壊れた行を警告()
    {
        Assert.True(Exclude.Check(
            "社外秘の資料", ["社外秘"], PatternMode.Plain).Excluded);
        Assert.False(Exclude.Check(
            "社外秘の資料", ["[a-"], PatternMode.Plain).Excluded);
        Assert.True(Exclude.Check(
            "abc123", ["^abc\\d+$"], PatternMode.Regex).Excluded);
        Assert.Equal(["[a-"],
            Exclude.InvalidPatterns(["[a-", "ok"], PatternMode.Regex));
        Assert.Empty(Exclude.InvalidPatterns(["[a-"], PatternMode.Plain));
    }

    [Fact]
    public void アプリ除外_平文フルパス_タイトル_不明は素通し()
    {
        var rules = AppExclude.ParseRulesText(
            "app:C:\\Tools\\KeePass.exe\ntitle:銀行");
        Assert.Equal(2, rules.Count);
        Assert.NotNull(AppExclude.Check(
            new ClipboardSource("KeePass.exe", null), rules, PatternMode.Plain));
        Assert.NotNull(AppExclude.Check(
            new ClipboardSource("chrome.exe", "○○銀行 ログイン"), rules, PatternMode.Plain));
        Assert.Null(AppExclude.Check(null, rules, PatternMode.Plain));
        Assert.Null(AppExclude.Check(
            new ClipboardSource(null, null), rules, PatternMode.Plain));
        Assert.Equal("app:KeePass.exe\ntitle:銀行",
            AppExclude.FormatRulesText(
                AppExclude.ParseRulesText("app:KeePass.exe\ntitle:銀行")));
    }

    [Fact]
    public void 記録判定_secretと一時停止と除外()
    {
        var settings = new PitaSettings { ExcludePatterns = "社外秘" };
        Assert.Equal(RecordSkipReason.SecretFormat, RecordPolicy.CheckText(
            "通常文", paused: false, secretFormat: true, selfEcho: false, null, settings));
        Assert.Equal(RecordSkipReason.Paused, RecordPolicy.CheckText(
            "通常文", paused: true, secretFormat: false, selfEcho: false, null, settings));
        Assert.Equal(RecordSkipReason.TextExcluded, RecordPolicy.CheckText(
            "社外秘です", false, false, false, null, settings));
        Assert.Null(RecordPolicy.CheckText(
            "通常文です", false, false, false, null, settings));
    }
}

public class BackupSettingsTests
{
    private static List<HistoryItem> Items() =>
    [
        HistoryItem.NewText("a", "挨拶", 2000) with
            { Pinned = true, Group = "連絡", Note = "メモ", UseCount = 3 },
        HistoryItem.NewImage("img", "data:image/png;base64,AAA", 10, 20, 1000),
    ];

    [Fact]
    public void 平文バックアップ往復_壊れた項目は捨てる()
    {
        var json = Backup.ExportJson(Items(), 5000);
        var parsed = Backup.Parse(json);
        Assert.Equal(2, parsed.Items.Count);
        Assert.Equal("連絡", parsed.Items[0].Group);
        Assert.True(parsed.Items[1].IsImage);
        Assert.Throws<InvalidDataException>(() => Backup.Parse("{}"));
        Assert.Throws<InvalidDataException>(() => Backup.Parse("not json"));
    }

    [Fact]
    public void 暗号化バックアップ往復_パスフレーズ違いは例外()
    {
        var encrypted = Backup.Encrypt(Items(), "正しいパスフレーズ", 5000);
        Assert.True(Backup.IsEncrypted(encrypted));
        var parsed = Backup.Decrypt(encrypted, "正しいパスフレーズ");
        Assert.Equal(2, parsed.Items.Count);
        Assert.Throws<InvalidDataException>(
            () => Backup.Decrypt(encrypted, "違うパスフレーズ"));
        // 細工された反復回数は鍵導出前に弾く
        var tampered = encrypted.Replace("210000", "99999999");
        Assert.Throws<InvalidDataException>(
            () => Backup.Decrypt(tampered, "正しいパスフレーズ"));
    }

    [Fact]
    public void 統合_重複はまとめ_ID衝突は振り直し()
    {
        var current = new[]
        {
            HistoryItem.NewText("a", "同じ文", 1000) with { UseCount = 2 },
            HistoryItem.NewText("x", "現在の文", 3000),
        };
        var incoming = new[]
        {
            HistoryItem.NewText("b", "同じ文", 2000) with
                { Pinned = true, Group = "連絡", UseCount = 5 },
            HistoryItem.NewText("x", "別の文", 2500),
        };
        var merged = Backup.Merge(current, incoming);
        Assert.Equal(3, merged.Count);
        var same = merged.Single(i => i.Text == "同じ文");
        Assert.True(same.Pinned);
        Assert.Equal(5, same.UseCount);
        Assert.Equal(3, merged.Select(i => i.Id).Distinct().Count());
    }

    [Fact]
    public void 設定_壊れた項目だけ既定_未知キー保持()
    {
        var settings = PitaSettings.Parse("""
            {
              "paused": true,
              "displayPosition": "center",
              "hotkey": {"summon": "ctrl+alt+KeyV", "doubleCtrlIntervalMs": 430},
              "exclude": {"patternMode": "regex", "patterns": ["a", "b"],
                          "appRules": [{"id":"r1","kind":"title","pattern":"銀行"}]},
              "sortMode": "frequent",
              "hints": {"seen": ["first"], "useCount": 3},
              "futureKey": {"keep": true}
            }
            """);
        Assert.True(settings.Paused);
        Assert.Equal(DisplayPositionMode.Center, settings.DisplayPosition);
        Assert.Equal("ctrl+alt+KeyV", settings.Hotkeys.Summon);
        Assert.Equal(450, settings.Hotkeys.DoubleCtrlIntervalMs);
        Assert.Equal(PatternMode.Regex, settings.PatternMode);
        Assert.Equal("a\nb", settings.ExcludePatterns);
        Assert.Equal("title:銀行", settings.AppExcludeRulesText);
        Assert.Equal(SortMode.Frequent, settings.SortMode);
        Assert.Contains(HintContext.First, settings.SeenHints);

        var serialized = settings.Serialize("""{"futureKey":{"keep":true}}""");
        Assert.Contains("futureKey", serialized);
        var reparsed = PitaSettings.Parse(serialized);
        Assert.Equal("ctrl+alt+KeyV", reparsed.Hotkeys.Summon);
        Assert.Equal(Hotkey.DefaultSummon,
            PitaSettings.Parse("壊れた").Hotkeys.Summon);
    }

    [Fact]
    public void 表示位置とヒント()
    {
        var area = new RectI(0, 0, 1920, 1040);
        var size = new SizeI(420, 560);
        Assert.Equal(new PointI(1500, 480),
            DisplayPosition.ClampToWorkArea(new PointI(1800, 900), size, area));
        Assert.Equal(new PointI(112, 112), DisplayPosition.Compute(
            DisplayPositionMode.Cursor, new PointI(100, 100), size, area, null));
        Assert.Equal(new PointI(750, 240), DisplayPosition.Compute(
            DisplayPositionMode.Center, new PointI(0, 0), size, area, null));
        Assert.Equal(new PointI(750, 240), DisplayPosition.Compute(
            DisplayPositionMode.Previous, new PointI(0, 0), size, area, null));

        Assert.Equal(HintContext.Fifo, Hint.ActiveContext(
            queueActive: true, snippetsView: true, new HashSet<HintContext>(), 0));
        Assert.Null(Hint.ActiveContext(
            false, false, new HashSet<HintContext>(), Hint.FirstHintUseLimit));
    }
}

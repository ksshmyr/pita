using System.Text;
using System.Text.Json.Nodes;
using Pita.Core;
using Xunit;

namespace Pita.Core.Tests;

public class CliTests
{
    private sealed class MemoryStore : ICliStore
    {
        public List<HistoryItem> HistoryItems = [];
        public PitaSettings Settings = new();
        public CliQueueState? Queue;
        public bool Autostart;

        public IReadOnlyList<HistoryItem> LoadHistory() => HistoryItems.ToList();
        public void SaveHistory(IReadOnlyList<HistoryItem> items) =>
            HistoryItems = items.ToList();
        public PitaSettings LoadSettings() => Settings;
        public void SaveSettings(PitaSettings settings) => Settings = settings;
        public CliQueueState? LoadQueue() => Queue;
        public void SaveQueue(CliQueueState? queue) => Queue = queue;
        public string HistoryPath => "history.dpapi";
        public string SettingsPath => "settings.json";
        public string StatePath => "cli-state.json";
        public bool AutostartEnabled => Autostart;
        public bool SetAutostart(bool enabled) => Autostart = enabled;
    }

    private static CliResult Run(MemoryStore store, params string[] args) =>
        Cli.Run(args, store, () => "", () => [], 1_000_000);

    private static JsonObject Json(CliResult result) =>
        JsonNode.Parse(result.Stdout)!.AsObject();

    [Fact]
    public void 追加_検索_一覧_取得_重複()
    {
        var store = new MemoryStore();
        var added = Json(Run(store, "--json", "add", "会議メモ", "明日10時"));
        Assert.True(added["added"]!.GetValue<bool>());
        var id = added["id"]!.GetValue<string>();
        var again = Json(Run(store, "--json", "add", "会議メモ 明日10時"));
        Assert.True(again["deduplicated"]!.GetValue<bool>());
        Assert.Single(store.HistoryItems);

        var search = Json(Run(store, "--json", "search", "会議"));
        Assert.Equal(1, search["count"]!.GetValue<int>());
        var get = Run(store, "get", id);
        Assert.Equal("会議メモ 明日10時\n", get.Stdout);
        Assert.Contains(id, Run(store, "list").Stdout);
    }

    [Fact]
    public void Secret除外はforceでも迂回できない_一時停止はforceで記録()
    {
        var store = new MemoryStore();
        var excluded = Json(Run(store, "--json", "add", "--force", "123456"));
        Assert.False(excluded["added"]!.GetValue<bool>());
        Assert.True(excluded["excluded"]!.GetValue<bool>());
        Assert.Equal("one-time-code", excluded["reason"]!.GetValue<string>());
        Assert.Empty(store.HistoryItems);

        Run(store, "pause");
        var paused = Json(Run(store, "--json", "add", "通常文です"));
        Assert.True(paused["paused"]!.GetValue<bool>());
        var forced = Json(Run(store, "--json", "add", "--force", "通常文です"));
        Assert.True(forced["added"]!.GetValue<bool>());
        Run(store, "resume");
        Assert.False(store.Settings.Paused);
    }

    [Fact]
    public void Fifo収集はキューだけ_履歴に残らない_next_undo_stop()
    {
        var store = new MemoryStore();
        Run(store, "fifo", "start");
        var queued = Json(Run(store, "--json", "add", "集める1"));
        Assert.True(queued["queued"]!.GetValue<bool>());
        Run(store, "add", "集める2");
        Assert.Empty(store.HistoryItems);
        Assert.Equal("集める1\n", Run(store, "fifo", "next").Stdout);
        Assert.Equal("集める2\n", Run(store, "fifo", "next").Stdout);
        Run(store, "fifo", "undo");
        Assert.Equal("集める2\n", Run(store, "fifo", "next").Stdout);
        var wrongMode = Run(store, "--json", "lifo", "next");
        Assert.Equal(1, wrongMode.ExitCode);
        Assert.Equal("wrong_mode",
            Json(wrongMode)["error"]!["code"]!.GetValue<string>());
        var stopped = Json(Run(store, "--json", "fifo", "stop"));
        Assert.True(stopped["stopped"]!.GetValue<bool>());
        Assert.Null(store.Queue);
    }

    [Fact]
    public void Lifo開始は指定順の逆_存在しないidは部分開始しない()
    {
        var store = new MemoryStore();
        var a = Json(Run(store, "--json", "add", "1番目"))["id"]!.GetValue<string>();
        var b = Json(Run(store, "--json", "add", "2番目"))["id"]!.GetValue<string>();
        Run(store, "lifo", "start", a, b);
        Assert.Equal("2番目\n", Run(store, "lifo", "next").Stdout);
        var failed = Run(store, "--json", "fifo", "start", a, "存在しない");
        Assert.Equal(1, failed.ExitCode);
        Assert.Equal(QueueMode.Lifo, store.Queue!.Mode); // 置き換わっていない
    }

    [Fact]
    public void 定型文_追加_Csv往復_clearは定型文保持()
    {
        var store = new MemoryStore();
        var added = Json(Run(store, "--json", "templates", "add",
            "--group", "挨拶", "--note", "朝", "おはようございます"));
        Assert.True(added["added"]!.GetValue<bool>());
        Run(store, "add", "通常の履歴");
        var csv = Json(Run(store, "--json", "templates", "export"))["csv"]!
            .GetValue<string>();
        Assert.Contains("挨拶,朝,おはようございます", csv);

        var other = new MemoryStore();
        var imported = Cli.Run(
            ["--json", "templates", "import", "-"], other,
            () => "", () => Encoding.UTF8.GetBytes(csv), 2_000_000);
        Assert.Equal(1, Json(imported)["added"]!.GetValue<int>());

        var cleared = Json(Run(store, "--json", "clear"));
        Assert.Equal(1, cleared["cleared"]!.GetValue<int>());
        Assert.Equal(1, cleared["kept_templates"]!.GetValue<int>());
        Assert.Single(store.HistoryItems);
    }

    [Fact]
    public void 状態_使い方エラー_振り分け()
    {
        var store = new MemoryStore();
        var status = Json(Run(store, "--json", "status"));
        Assert.True(status["ok"]!.GetValue<bool>());
        Assert.Equal(2, Run(store, "unknown-command").ExitCode);
        Assert.True(Cli.IsCliInvocation(["--json", "list"]));
        Assert.True(Cli.IsCliInvocation(["fifo", "status"]));
        Assert.False(Cli.IsCliInvocation(["--autostart"]));
        Assert.False(Cli.IsCliInvocation(["--seed"]));
        Assert.False(Cli.IsCliInvocation([]));
    }
}

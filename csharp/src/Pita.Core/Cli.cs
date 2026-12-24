using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Pita.Core;

/// <summary>CLI用キューの保存形（cli-state.json）。</summary>
public sealed record CliQueueState(
    QueueMode Mode, IReadOnlyList<HistoryItem> Items, int Index);

/// <summary>CLIの保存先。App側がDPAPIファイル等で実装する。テストはメモリ実装。</summary>
public interface ICliStore
{
    /// <summary>壊れていたら例外（上書きせず止める）。</summary>
    IReadOnlyList<HistoryItem> LoadHistory();
    void SaveHistory(IReadOnlyList<HistoryItem> items);
    PitaSettings LoadSettings();
    void SaveSettings(PitaSettings settings);
    CliQueueState? LoadQueue();
    void SaveQueue(CliQueueState? queue);
    string HistoryPath { get; }
    string SettingsPath { get; }
    string StatePath { get; }
    bool AutostartEnabled { get; }
    bool SetAutostart(bool enabled);
}

public sealed record CliResult(int ExitCode, string Stdout, string Stderr);

/// <summary>
/// CLI（docs/cli.md の移植）。履歴・定型文・FIFO/LIFO・pause/resume/status。
/// secret除外は --force でも迂回できない（--force は一時停止だけ）。
/// 自動更新は社内版では通信しないため update check/download は未対応を返す。
/// </summary>
public static class Cli
{
    public const string Version = "0.1.0-csharp";

    private static readonly HashSet<string> Commands =
    [
        "list", "ls", "search", "get", "add", "delete", "rm", "clear",
        "templates", "fifo", "lifo", "pause", "resume", "autostart",
        "update", "status", "version", "help", "history",
    ];

    /// <summary>GUI起動かCLI起動かの振り分け（--seed/--autostart はGUI）。</summary>
    public static bool IsCliInvocation(IReadOnlyList<string> args)
    {
        foreach (var arg in args)
        {
            if (arg is "--seed" or "--autostart") return false;
            if (arg is "--json" or "--help" or "-h" or "--version" or "-V")
                return true;
            if (arg.StartsWith("--data")) return true;
            if (Commands.Contains(arg)) return true;
            if (!arg.StartsWith('-')) return false;
        }
        return false;
    }

    public static string? ParseDataPath(IReadOnlyList<string> args)
    {
        for (var i = 0; i < args.Count; i++)
        {
            if (args[i] == "--") break;
            if (args[i] == "--data" && i + 1 < args.Count) return args[i + 1];
            if (args[i].StartsWith("--data=")) return args[i]["--data=".Length..];
        }
        return Environment.GetEnvironmentVariable("PITA_DATA_FILE");
    }

    private sealed class CliError(string code, string message, int exitCode = 1)
        : Exception(message)
    {
        public string Code { get; } = code;
        public int ExitCode { get; } = exitCode;
    }

    private static CliError Usage(string message) => new("usage", message, 2);

    public static CliResult Run(
        IReadOnlyList<string> args, ICliStore store,
        Func<string> readStdin, Func<byte[]> readStdinBytes, long now)
    {
        var json = false;
        var rest = new List<string>();
        var afterDoubleDash = false;
        for (var i = 0; i < args.Count; i++)
        {
            var arg = args[i];
            if (afterDoubleDash) { rest.Add(arg); continue; }
            switch (arg)
            {
                case "--":
                    afterDoubleDash = true;
                    rest.Add(arg);
                    break;
                case "--json":
                    json = true;
                    break;
                case "--data":
                    i++; // 値は保存先決定で消費済み
                    break;
                case var _ when arg.StartsWith("--data="):
                    break;
                default:
                    rest.Add(arg);
                    break;
            }
        }

        try
        {
            var (command, output, human) = Execute(rest, store, readStdin, readStdinBytes, now);
            if (json)
            {
                var obj = new JsonObject { ["ok"] = true, ["command"] = command };
                foreach (var (key, value) in output) obj[key] = value?.DeepClone();
                return new CliResult(0, obj.ToJsonString() + "\n", "");
            }
            return new CliResult(0, human, "");
        }
        catch (CliError error)
        {
            if (json)
            {
                var obj = new JsonObject
                {
                    ["ok"] = false,
                    ["error"] = new JsonObject
                    {
                        ["code"] = error.Code,
                        ["message"] = error.Message,
                    },
                };
                return new CliResult(error.ExitCode, obj.ToJsonString() + "\n", "");
            }
            return new CliResult(error.ExitCode, "", $"エラー: {error.Message}\n");
        }
    }

    private static JsonObject ItemJson(HistoryItem item) => new()
    {
        ["id"] = item.Id,
        ["text"] = item.IsImage ? "" : item.Text,
        ["kind"] = item.IsImage ? "image" : "text",
        ["image_width"] = item.ImageWidth,
        ["image_height"] = item.ImageHeight,
        ["copied_at"] = item.CopiedAt,
        ["use_count"] = item.UseCount,
        ["pinned"] = item.Pinned,
        ["group"] = item.Group,
        ["note"] = item.Note,
    };

    private static JsonObject QueueJson(CliQueueState queue)
    {
        var fifo = new FifoQueue(queue.Items, queue.Mode, queue.Index);
        return new JsonObject
        {
            ["mode"] = queue.Mode == QueueMode.Fifo ? "fifo" : "lifo",
            ["total"] = queue.Items.Count,
            ["index"] = queue.Index,
            ["remaining"] = fifo.Remaining,
            ["done"] = fifo.Done,
            ["next"] = fifo.Current is { } current ? ItemJson(current) : null,
        };
    }

    private static string Preview(string text)
    {
        var first = text.Split('\n')[0].TrimEnd('\r');
        return first.Length > 80 ? first[..80] + "…" : first;
    }

    private static (string Command, JsonObject Output, string Human) Execute(
        List<string> args, ICliStore store,
        Func<string> readStdin, Func<byte[]> readStdinBytes, long now)
    {
        if (args.Count == 0 || args[0] is "--help" or "-h" or "help")
            return ("help", new JsonObject { ["help"] = HelpText }, HelpText);
        if (args[0] is "--version" or "-V" or "version")
        {
            return ("version",
                new JsonObject { ["name"] = "pita", ["version"] = Version },
                $"pita {Version}\n");
        }

        var commandArgs = args[0] == "history" ? args.Skip(1).ToList() : args;
        if (commandArgs.Count == 0) throw Usage("コマンドを指定してください");
        var command = commandArgs[0];
        var rest = commandArgs.Skip(1).ToList();

        History LoadHistory()
        {
            var history = new History();
            try { history.Load(store.LoadHistory()); }
            catch (Exception ex) when (ex is not CliError)
            {
                throw new CliError("store_error",
                    $"履歴ファイルを読めません（上書きしません）: {ex.Message}");
            }
            return history;
        }

        switch (command)
        {
            case "list":
            case "ls":
            {
                var limit = ParseLimit(rest);
                var history = LoadHistory();
                var items = TakeLimit(history.Items, limit);
                return ("list", ListOutput(items, history.Count),
                    HumanList(items));
            }
            case "search":
            {
                var (words, limit) = ParseSearchArgs(rest);
                if (words.Count == 0) throw Usage("検索語を指定してください");
                var query = string.Join(" ", words);
                var history = LoadHistory();
                var matched = history.Items.Where(item =>
                    History.Normalize(query)
                        .Split(' ', StringSplitOptions.RemoveEmptyEntries)
                        .All(term => History.Normalize(
                            item.Text + "\n" + (item.Note ?? "")
                            + "\n" + (item.Group ?? "")
                            + (item.IsImage ? "\n画像 image" : "")).Contains(term)))
                    .ToList();
                var items = TakeLimit(matched, limit);
                var output = ListOutput(items, matched.Count);
                output["query"] = query;
                return ("search", output, HumanList(items));
            }
            case "get":
            {
                var item = FindOrThrow(LoadHistory(), RequiredId(rest));
                return ("get",
                    new JsonObject { ["item"] = ItemJson(item) },
                    item.Text + "\n");
            }
            case "add":
                return AddCommand(rest, store, LoadHistory, readStdin, now);
            case "delete":
            case "rm":
            {
                var history = LoadHistory();
                var id = RequiredId(rest);
                if (!history.Remove(id))
                    throw new CliError("not_found", $"見つかりません: {id}");
                store.SaveHistory(history.Items);
                return ("delete",
                    new JsonObject { ["deleted"] = true, ["id"] = id },
                    "削除しました\n");
            }
            case "clear":
            {
                var all = rest.Contains("--all");
                var history = LoadHistory();
                var kept = all
                    ? new List<HistoryItem>()
                    : history.Items.Where(i => i.Pinned).ToList();
                var cleared = history.Count - kept.Count;
                store.SaveHistory(kept);
                return ("clear",
                    new JsonObject
                    {
                        ["cleared"] = cleared,
                        ["kept_templates"] = kept.Count,
                    },
                    $"{cleared}件消しました（定型文{kept.Count}件保持）\n");
            }
            case "templates":
                return TemplatesCommand(
                    rest, store, LoadHistory, readStdin, readStdinBytes, now);
            case "fifo":
            case "lifo":
                return QueueCommand(
                    command == "fifo" ? QueueMode.Fifo : QueueMode.Lifo,
                    rest, store, LoadHistory);
            case "pause":
            case "resume":
            {
                var settings = store.LoadSettings();
                settings.Paused = command == "pause";
                store.SaveSettings(settings);
                return (command,
                    new JsonObject { ["paused"] = settings.Paused },
                    settings.Paused ? "一時停止しました\n" : "再開しました\n");
            }
            case "autostart":
            {
                var action = rest.FirstOrDefault() ?? "status";
                if (action is "enable" or "disable")
                    store.SetAutostart(action == "enable");
                else if (action != "status")
                    throw Usage("autostart [status|enable|disable]");
                var enabled = store.AutostartEnabled;
                return ("autostart",
                    new JsonObject
                    {
                        ["autostart_enabled"] = enabled,
                        ["autostart_registered"] = enabled,
                        ["autostart_configured"] = true,
                    },
                    enabled ? "自動起動: 有効\n" : "自動起動: 無効\n");
            }
            case "update":
            {
                var action = rest.FirstOrDefault() ?? "status";
                if (action == "status")
                {
                    return ("update",
                        new JsonObject
                        {
                            ["version"] = Version,
                            ["pending_update"] = null,
                            ["signature_verification_configured"] = false,
                        },
                        $"pita {Version}（社内版は自動更新しません）\n");
                }
                throw new CliError("unsupported",
                    "社内版では自動更新しません（通信ゼロ）。配布責任者の版を使ってください");
            }
            case "status":
            {
                var history = LoadHistory();
                var settings = store.LoadSettings();
                var queue = store.LoadQueue();
                return ("status",
                    new JsonObject
                    {
                        ["version"] = Version,
                        ["paused"] = settings.Paused,
                        ["autostart_enabled"] = store.AutostartEnabled,
                        ["autostart_registered"] = store.AutostartEnabled,
                        ["autostart_configured"] = true,
                        ["history_count"] = history.Count,
                        ["template_count"] = history.Items.Count(i => i.Pinned),
                        ["queue"] = queue is null ? null : QueueJson(queue),
                        ["history_path"] = store.HistoryPath,
                        ["settings_path"] = store.SettingsPath,
                        ["state_path"] = store.StatePath,
                    },
                    $"pita {Version} 履歴{history.Count}件 "
                    + $"定型文{history.Items.Count(i => i.Pinned)}件 "
                    + $"{(settings.Paused ? "一時停止中" : "監視中")}\n");
            }
            default:
                throw Usage($"未知のコマンドです: {command}");
        }
    }

    private static JsonObject ListOutput(
        IReadOnlyList<HistoryItem> items, int total) => new()
    {
        ["count"] = items.Count,
        ["total"] = total,
        ["items"] = new JsonArray(
            items.Select(i => (JsonNode?)ItemJson(i)).ToArray()),
    };

    private static string HumanList(IReadOnlyList<HistoryItem> items)
    {
        var builder = new StringBuilder();
        foreach (var item in items)
        {
            builder.Append(item.Id).Append('\t');
            if (item.Pinned) builder.Append("[定型文] ");
            builder.Append(item.IsImage
                ? $"画像 {item.ImageWidth}×{item.ImageHeight}"
                : Preview(item.Text));
            if (item.UseCount >= 2) builder.Append($" (×{item.UseCount})");
            builder.Append('\n');
        }
        return builder.ToString();
    }

    private static IReadOnlyList<HistoryItem> TakeLimit(
        IReadOnlyList<HistoryItem> items, int limit) =>
        limit == 0 ? items : items.Take(limit).ToList();

    private static int ParseLimit(List<string> args)
    {
        for (var i = 0; i < args.Count; i++)
        {
            if (args[i] == "--limit")
            {
                if (i + 1 >= args.Count
                    || !int.TryParse(args[i + 1], out var limit) || limit < 0)
                    throw Usage("--limit には0以上の数を指定してください");
                return limit;
            }
            if (args[i].StartsWith("--limit="))
            {
                if (!int.TryParse(args[i]["--limit=".Length..], out var limit)
                    || limit < 0)
                    throw Usage("--limit には0以上の数を指定してください");
                return limit;
            }
        }
        return 25;
    }

    private static (List<string> Words, int Limit) ParseSearchArgs(List<string> args)
    {
        var limit = ParseLimit(args);
        var words = new List<string>();
        for (var i = 0; i < args.Count; i++)
        {
            if (args[i] == "--limit") { i++; continue; }
            if (args[i].StartsWith("--limit=")) continue;
            words.Add(args[i]);
        }
        return (words, limit);
    }

    private static string RequiredId(List<string> args) =>
        args.FirstOrDefault(a => !a.StartsWith('-'))
        ?? throw Usage("idを指定してください");

    private static HistoryItem FindOrThrow(History history, string id) =>
        history.Find(id)
        ?? throw new CliError("not_found", $"見つかりません: {id}");

    private static string ReadBody(
        List<string> args, Func<string> readStdin, out bool force)
    {
        force = false;
        var stdin = false;
        var words = new List<string>();
        var afterDoubleDash = false;
        foreach (var arg in args)
        {
            if (afterDoubleDash) { words.Add(arg); continue; }
            switch (arg)
            {
                case "--": afterDoubleDash = true; break;
                case "--force": force = true; break;
                case "--stdin": stdin = true; break;
                case "-" when words.Count == 0: stdin = true; break;
                default: words.Add(arg); break;
            }
        }
        if (stdin)
        {
            var text = readStdin();
            // 末尾の改行1つだけ落とす
            if (text.EndsWith("\r\n")) text = text[..^2];
            else if (text.EndsWith('\n') || text.EndsWith('\r')) text = text[..^1];
            return text;
        }
        if (words.Count == 0) throw Usage("本文を指定してください");
        return string.Join(" ", words);
    }

    private static string ReasonName(ExcludeReason? reason) => reason switch
    {
        ExcludeReason.PrivateKey => "private-key",
        ExcludeReason.KnownToken => "known-token",
        ExcludeReason.CredentialAssignment => "credential-assignment",
        ExcludeReason.OneTimeCode => "one-time-code",
        ExcludeReason.PasswordLike => "password-like",
        ExcludeReason.UserPattern => "user-pattern",
        _ => "blank",
    };

    private static (string, JsonObject, string) AddCommand(
        List<string> args, ICliStore store, Func<History> loadHistory,
        Func<string> readStdin, long now)
    {
        var text = ReadBody(args, readStdin, out var force);
        var settings = store.LoadSettings();

        // secret除外は --force でも迂回できない
        var decision = Exclude.Check(
            text, settings.ExcludePatternList, settings.PatternMode);
        if (decision.Excluded)
        {
            return ("add",
                new JsonObject
                {
                    ["added"] = false,
                    ["excluded"] = true,
                    ["reason"] = ReasonName(decision.Reason),
                },
                "除外ルールに当たるため記録しませんでした\n");
        }
        if (settings.Paused && !force)
        {
            return ("add",
                new JsonObject { ["added"] = false, ["paused"] = true },
                "一時停止中のため記録しませんでした\n");
        }
        if (store.LoadQueue() is { } queueState)
        {
            var queue = new FifoQueue(queueState.Items, queueState.Mode, queueState.Index);
            queue.Append(HistoryItem.NewText($"queue-{now}-{Guid.NewGuid():N}", text, now));
            var next = new CliQueueState(queue.Mode, queue.Items.ToList(), queue.Index);
            store.SaveQueue(next);
            return ("add",
                new JsonObject
                {
                    ["added"] = false,
                    ["queued"] = true,
                    ["queue"] = QueueJson(next),
                },
                "キューに入れました（履歴には残しません）\n");
        }
        var history = loadHistory();
        var deduplicated = history.Items.Any(i => !i.IsImage && i.Text == text);
        var item = history.Add(text, now)
            ?? throw Usage("本文が空です");
        store.SaveHistory(history.Items);
        return ("add",
            new JsonObject
            {
                ["added"] = true,
                ["deduplicated"] = deduplicated,
                ["id"] = item.Id,
            },
            $"追加しました: {item.Id}\n");
    }

    private static (string, JsonObject, string) TemplatesCommand(
        List<string> args, ICliStore store, Func<History> loadHistory,
        Func<string> readStdin, Func<byte[]> readStdinBytes, long now)
    {
        if (args.Count == 0) throw Usage("templates list|get|add|delete|import|export");
        var sub = args[0];
        var rest = args.Skip(1).ToList();
        var history = loadHistory();
        switch (sub)
        {
            case "list":
            {
                var limit = ParseLimit(rest);
                string? group = null;
                for (var i = 0; i < rest.Count; i++)
                {
                    if (rest[i] == "--group" && i + 1 < rest.Count)
                        group = rest[i + 1];
                    if (rest[i].StartsWith("--group="))
                        group = rest[i]["--group=".Length..];
                }
                var snippets = History.Sort(history.Items, SortMode.Snippets)
                    .Where(i => group is null || i.Group == group)
                    .ToList();
                var items = TakeLimit(snippets, limit);
                var human = new StringBuilder();
                foreach (var item in items)
                {
                    human.Append(item.Id).Append('\t');
                    if (item.Group is not null) human.Append($"[{item.Group}] ");
                    if (item.Note is not null) human.Append($"{item.Note}: ");
                    human.Append(Preview(item.Text)).Append('\n');
                }
                return ("templates list", ListOutput(items, snippets.Count),
                    human.ToString());
            }
            case "get":
            {
                var item = FindOrThrow(history, RequiredId(rest));
                return ("templates get",
                    new JsonObject { ["item"] = ItemJson(item) },
                    item.Text + "\n");
            }
            case "add":
            {
                string? group = null;
                string? note = null;
                var bodyArgs = new List<string>();
                for (var i = 0; i < rest.Count; i++)
                {
                    if (rest[i] == "--group" && i + 1 < rest.Count) group = rest[++i];
                    else if (rest[i].StartsWith("--group=")) group = rest[i][8..];
                    else if (rest[i] == "--note" && i + 1 < rest.Count) note = rest[++i];
                    else if (rest[i].StartsWith("--note=")) note = rest[i][7..];
                    else bodyArgs.Add(rest[i]);
                }
                var text = ReadBody(bodyArgs, readStdin, out _);
                var updated = history.Items.Any(i => !i.IsImage && i.Text == text);
                var items = Templates.Create(
                    history.Items, new SnippetDraft(group, note, text), now);
                store.SaveHistory(items);
                var saved = items.First(i => !i.IsImage && i.Text == text);
                return ("templates add",
                    new JsonObject
                    {
                        ["added"] = true,
                        ["updated"] = updated,
                        ["id"] = saved.Id,
                    },
                    $"定型文を{(updated ? "更新" : "追加")}しました: {saved.Id}\n");
            }
            case "delete":
            {
                var id = RequiredId(rest);
                if (!history.Remove(id))
                    throw new CliError("not_found", $"見つかりません: {id}");
                store.SaveHistory(history.Items);
                return ("templates delete",
                    new JsonObject { ["deleted"] = true, ["id"] = id },
                    "削除しました\n");
            }
            case "import":
            {
                var path = rest.FirstOrDefault()
                    ?? throw Usage("CSVパスを指定してください（- で標準入力）");
                byte[] bytes;
                try
                {
                    bytes = path == "-" ? readStdinBytes() : File.ReadAllBytes(path);
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    throw new CliError("io_error", ex.Message);
                }
                var parsed = Templates.ParseCsv(Templates.DecodeCsvBytes(bytes));
                var result = Templates.Import(history.Items, parsed.Rows, now);
                store.SaveHistory(result.Items);
                return ("templates import",
                    new JsonObject
                    {
                        ["added"] = result.Added,
                        ["updated"] = result.Updated,
                        ["skipped"] = parsed.Skipped,
                    },
                    $"追加{result.Added}件・更新{result.Updated}件・飛ばした{parsed.Skipped}件\n");
            }
            case "export":
            {
                var csv = Templates.ToCsv(history.Items);
                var path = rest.FirstOrDefault(a => !a.StartsWith('-'));
                var exported = History.Sort(history.Items, SortMode.Snippets)
                    .Count(i => !i.IsImage);
                if (path is null)
                {
                    return ("templates export",
                        new JsonObject { ["exported"] = exported, ["csv"] = csv },
                        csv);
                }
                try { File.WriteAllBytes(path, Templates.ToCsvBytes(history.Items)); }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    throw new CliError("io_error", ex.Message);
                }
                return ("templates export",
                    new JsonObject { ["exported"] = exported, ["path"] = path },
                    $"{exported}件書き出しました: {path}\n");
            }
            default:
                throw Usage($"未知の templates コマンドです: {sub}");
        }
    }

    private static (string, JsonObject, string) QueueCommand(
        QueueMode mode, List<string> args, ICliStore store,
        Func<History> loadHistory)
    {
        var name = mode == QueueMode.Fifo ? "fifo" : "lifo";
        if (args.Count == 0) throw Usage($"{name} start|status|next|undo|stop");
        var sub = args[0];
        var rest = args.Skip(1).ToList();
        var current = store.LoadQueue();

        switch (sub)
        {
            case "start":
            {
                var history = loadHistory();
                var items = new List<HistoryItem>();
                foreach (var id in rest)
                    items.Add(FindOrThrow(history, id)); // 部分開始しない
                // id指定順＝コピーした順。FIFOはその順、LIFOは逆順
                if (mode == QueueMode.Lifo) items.Reverse();
                var queue = new CliQueueState(mode, items, 0);
                store.SaveQueue(queue);
                return ($"{name} start",
                    new JsonObject
                    {
                        ["started"] = true,
                        ["replaced"] = current is null
                            ? null
                            : current.Mode == QueueMode.Fifo ? "fifo" : "lifo",
                        ["queue"] = QueueJson(queue),
                    },
                    $"{name.ToUpperInvariant()}開始: {items.Count}件\n");
            }
            case "status":
                return ($"{name} status",
                    new JsonObject
                    {
                        ["queue"] = current is null ? null : QueueJson(current),
                    },
                    current is null
                        ? "キューは開始していません\n"
                        : $"{current.Mode.Label()} 残り{current.Items.Count - current.Index}件\n");
            case "next":
            case "undo":
            case "stop":
            {
                if (current is null)
                    throw new CliError("no_queue", "キューが開始していません");
                if (current.Mode != mode)
                    throw new CliError("wrong_mode",
                        $"進行中は{current.Mode.Label()}です");
                var queue = new FifoQueue(current.Items, current.Mode, current.Index);
                if (sub == "stop")
                {
                    var discarded = queue.Remaining;
                    store.SaveQueue(null);
                    return ($"{name} stop",
                        new JsonObject
                        {
                            ["stopped"] = true,
                            ["discarded"] = discarded,
                        },
                        $"終了しました（残り{discarded}件破棄）\n");
                }
                if (sub == "undo")
                {
                    if (queue.Index == 0)
                        throw new CliError("nothing_to_undo", "戻せるものがありません");
                    queue.Undo();
                    var nextState = new CliQueueState(
                        queue.Mode, queue.Items.ToList(), queue.Index);
                    store.SaveQueue(nextState);
                    return ($"{name} undo",
                        new JsonObject
                        {
                            ["item"] = queue.Current is { } cur ? ItemJson(cur) : null,
                            ["queue"] = QueueJson(nextState),
                        },
                        "1件戻しました\n");
                }
                var item = queue.Current
                    ?? throw new CliError("queue_empty", "キューは空です");
                queue.Advance();
                var state = new CliQueueState(
                    queue.Mode, queue.Items.ToList(), queue.Index);
                store.SaveQueue(state);
                return ($"{name} next",
                    new JsonObject
                    {
                        ["item"] = ItemJson(item),
                        ["queue"] = QueueJson(state),
                    },
                    item.Text + "\n");
            }
            default:
                throw Usage($"未知の {name} コマンドです: {sub}");
        }
    }

    private const string HelpText = """
        pita CLI
        使い方: pita [--json] [--data <path>] <コマンド> [引数]

        履歴:
          list [--limit N]            新しい順に一覧（既定25件、0で全件）
          search <語...> [--limit N]  AND検索（NFKC）
          get <id>                    本文を出す
          add <本文...>               追加（--stdin / --force は一時停止のみ迂回）
          delete <id>                 削除
          clear [--all]               履歴を消す（定型文は保持、--allで全部）
        定型文:
          templates list [--group 名] [--limit N]
          templates get <id>
          templates add [--group 名] [--note メモ] <本文...>
          templates delete <id>
          templates import <CSVパス|->
          templates export [CSVパス]
        FIFO/LIFO:
          fifo|lifo start [id...] / status / next / undo / stop
        その他:
          pause / resume / autostart [status|enable|disable] / status
          version / help
        """;
}

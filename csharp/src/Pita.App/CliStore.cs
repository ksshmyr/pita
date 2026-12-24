using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Pita.Core;

namespace Pita.App;

/// <summary>
/// CLIの保存先。既定はGUIと同じ %APPDATA%\pita-csharp\。
/// --data 指定時は履歴パスを差し替え、設定/状態はその隣に置く。
/// 履歴はDPAPI暗号化。壊れていたら例外で止め、上書きしない。
/// </summary>
internal sealed class FileCliStore : ICliStore
{
    private static readonly byte[] Entropy = Encoding.UTF8.GetBytes("pita-history-v1");
    private static readonly JsonSerializerOptions ItemJsonOptions = new()
    {
        PropertyNameCaseInsensitive = true,
    };

    public string HistoryPath { get; }
    public string SettingsPath { get; }
    public string StatePath { get; }

    public FileCliStore(string? dataPath)
    {
        if (dataPath is null)
        {
            HistoryPath = Path.Combine(Storage.Dir, "history.dpapi");
            SettingsPath = Path.Combine(Storage.Dir, "settings.json");
            StatePath = Path.Combine(Storage.Dir, "cli-state.json");
        }
        else
        {
            HistoryPath = dataPath;
            SettingsPath = dataPath + ".settings.json";
            StatePath = dataPath + ".cli-state.json";
        }
    }

    public IReadOnlyList<HistoryItem> LoadHistory()
    {
        if (!File.Exists(HistoryPath)) return [];
        var cipher = File.ReadAllBytes(HistoryPath);
        var plain = ProtectedData.Unprotect(
            cipher, Entropy, DataProtectionScope.CurrentUser);
        return JsonSerializer.Deserialize<List<HistoryItem>>(plain, ItemJsonOptions)
            ?? throw new InvalidDataException("履歴データが空です");
    }

    public void SaveHistory(IReadOnlyList<HistoryItem> items)
    {
        var fitted = History.FitForStorage(items);
        var plain = JsonSerializer.SerializeToUtf8Bytes(fitted, ItemJsonOptions);
        var cipher = ProtectedData.Protect(
            plain, Entropy, DataProtectionScope.CurrentUser);
        AtomicWrite(HistoryPath, cipher);
    }

    public PitaSettings LoadSettings() =>
        File.Exists(SettingsPath)
            ? PitaSettings.Parse(File.ReadAllText(SettingsPath))
            : new PitaSettings();

    public void SaveSettings(PitaSettings settings)
    {
        var existing = File.Exists(SettingsPath)
            ? File.ReadAllText(SettingsPath)
            : null;
        AtomicWrite(SettingsPath,
            Encoding.UTF8.GetBytes(settings.Serialize(existing)));
    }

    private sealed record QueueFile(
        string Mode, List<HistoryItem> Items, int Index);

    public CliQueueState? LoadQueue()
    {
        if (!File.Exists(StatePath)) return null;
        try
        {
            var file = JsonSerializer.Deserialize<QueueFile>(
                File.ReadAllText(StatePath), ItemJsonOptions);
            if (file is null) return null;
            return new CliQueueState(
                file.Mode == "lifo" ? QueueMode.Lifo : QueueMode.Fifo,
                file.Items, file.Index);
        }
        catch (JsonException)
        {
            return null;
        }
    }

    public void SaveQueue(CliQueueState? queue)
    {
        if (queue is null)
        {
            if (File.Exists(StatePath)) File.Delete(StatePath);
            return;
        }
        var file = new QueueFile(
            queue.Mode == QueueMode.Fifo ? "fifo" : "lifo",
            queue.Items.ToList(), queue.Index);
        AtomicWrite(StatePath,
            JsonSerializer.SerializeToUtf8Bytes(file, ItemJsonOptions));
    }

    public bool AutostartEnabled => Autostart.IsEnabled();
    public bool SetAutostart(bool enabled) => Autostart.Set(enabled);

    private static void AtomicWrite(string path, byte[] bytes)
    {
        var dir = Path.GetDirectoryName(Path.GetFullPath(path));
        if (dir is not null) Directory.CreateDirectory(dir);
        var tmp = path + ".tmp";
        File.WriteAllBytes(tmp, bytes);
        File.Move(tmp, path, overwrite: true);
    }
}

/// <summary>CLI起動時の入口。親コンソールへ接続して出力する（AttachConsole方式）。</summary>
internal static class CliRunner
{
    [DllImport("kernel32.dll")]
    private static extern bool AttachConsole(int processId);

    [DllImport("kernel32.dll")]
    private static extern bool AllocConsole();

    public static int Run(string[] args)
    {
        if (!AttachConsole(-1)) AllocConsole();
        Console.OutputEncoding = Encoding.UTF8;
        Console.InputEncoding = Encoding.UTF8;
        var store = new FileCliStore(Cli.ParseDataPath(args));
        var result = Cli.Run(
            args, store,
            () => Console.In.ReadToEnd(),
            () =>
            {
                using var stream = Console.OpenStandardInput();
                using var memory = new MemoryStream();
                stream.CopyTo(memory);
                return memory.ToArray();
            },
            DateTimeOffset.UtcNow.ToUnixTimeMilliseconds());
        if (result.Stdout.Length > 0) Console.Out.Write(result.Stdout);
        if (result.Stderr.Length > 0) Console.Error.Write(result.Stderr);
        return result.ExitCode;
    }
}

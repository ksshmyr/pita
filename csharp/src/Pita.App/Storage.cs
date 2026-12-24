using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Pita.Core;

namespace Pita.App;

/// <summary>
/// 保存。%APPDATA%\pita-csharp\ に history.dpapi（DPAPI暗号化）と
/// settings.json（native版と同じ形、平文で人が直せる）。
/// native版とは保存先を分ける（既存履歴を壊さないため）。
/// </summary>
internal static class Storage
{
    private static readonly byte[] Entropy = Encoding.UTF8.GetBytes("pita-history-v1");

    private static readonly JsonSerializerOptions ItemJsonOptions = new()
    {
        // 旧プロトタイプの PascalCase 保存も読めるようにする
        PropertyNameCaseInsensitive = true,
    };

    public static string Dir => Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "pita-csharp");
    public static string HistoryFilePath => Path.Combine(Dir, "history.dpapi");
    public static string SettingsFilePath => Path.Combine(Dir, "settings.json");
    private static string HistoryPath => HistoryFilePath;
    private static string SettingsPath => SettingsFilePath;

    public static IReadOnlyList<HistoryItem> LoadHistory()
    {
        try
        {
            if (!File.Exists(HistoryPath)) return [];
            var cipher = File.ReadAllBytes(HistoryPath);
            var plain = ProtectedData.Unprotect(
                cipher, Entropy, DataProtectionScope.CurrentUser);
            return JsonSerializer.Deserialize<List<HistoryItem>>(plain, ItemJsonOptions)
                ?? [];
        }
        catch
        {
            // 壊れていたら空から始める。原本は消さない
            return [];
        }
    }

    public static void SaveHistory(IReadOnlyList<HistoryItem> items)
    {
        var fitted = History.FitForStorage(items);
        var plain = JsonSerializer.SerializeToUtf8Bytes(fitted, ItemJsonOptions);
        var cipher = ProtectedData.Protect(
            plain, Entropy, DataProtectionScope.CurrentUser);
        AtomicWrite(HistoryPath, cipher);
    }

    public static PitaSettings LoadSettings()
    {
        try
        {
            return File.Exists(SettingsPath)
                ? PitaSettings.Parse(File.ReadAllText(SettingsPath))
                : new PitaSettings();
        }
        catch
        {
            return new PitaSettings();
        }
    }

    public static void SaveSettings(PitaSettings settings)
    {
        string? existing = null;
        try
        {
            if (File.Exists(SettingsPath))
            {
                existing = File.ReadAllText(SettingsPath);
                // 壊れた既存は退避してから書く（未知キー保持は Serialize 側）
                try { _ = System.Text.Json.Nodes.JsonNode.Parse(existing); }
                catch (JsonException)
                {
                    File.Copy(SettingsPath, SettingsPath + ".corrupt.bak", overwrite: true);
                    existing = null;
                }
            }
        }
        catch
        {
            existing = null;
        }
        AtomicWrite(SettingsPath,
            Encoding.UTF8.GetBytes(settings.Serialize(existing)));
    }

    private static void AtomicWrite(string path, byte[] bytes)
    {
        Directory.CreateDirectory(Dir);
        var tmp = path + ".tmp";
        File.WriteAllBytes(tmp, bytes);
        File.Move(tmp, path, overwrite: true);
    }
}

/// <summary>
/// 自動起動（HKCU Run）。社内プロファイルとして既定オフ・明示オプトイン
/// （native版は既定オン。docs/csharp-port.md の推奨に合わせた差分）。
/// </summary>
internal static class Autostart
{
    private const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string ValueName = "pita-csharp";

    private static string Command =>
        $"\"{Environment.ProcessPath}\" --autostart";

    public static bool IsEnabled()
    {
        try
        {
            using var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(RunKey);
            return key?.GetValue(ValueName) is string value
                && value.Contains("pita", StringComparison.OrdinalIgnoreCase);
        }
        catch
        {
            return false;
        }
    }

    public static bool Set(bool enabled)
    {
        try
        {
            using var key = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(RunKey);
            if (enabled) key.SetValue(ValueName, Command);
            else key.DeleteValue(ValueName, throwOnMissingValue: false);
            return true;
        }
        catch
        {
            return false;
        }
    }
}

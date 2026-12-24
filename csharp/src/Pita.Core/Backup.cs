using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Pita.Core;

public sealed record PlainBackup(
    string App, string Kind, long Version, long ExportedAt,
    IReadOnlyList<HistoryItem> Items);

/// <summary>
/// バックアップ書き出し/読み込み（native版 backup.rs の移植、形式互換）。
/// パスフレーズあり: AES-256-GCM + PBKDF2-HMAC-SHA256 210,000回、
/// salt 16B / IV 12B、暗号文末尾に認証タグ（WebCrypto形式）。
/// 空なら平文JSON。読み込みは上書きせず統合する。
/// </summary>
public static class Backup
{
    public const long BackupVersion = 1;
    public const int Pbkdf2Iterations = 210_000;
    private const int MaxPbkdf2Iterations = 2_000_000;

    private static readonly JsonSerializerOptions ItemJsonOptions = new()
    {
        PropertyNameCaseInsensitive = true,
    };

    public static PlainBackup Create(IReadOnlyList<HistoryItem> items, long nowMs) =>
        new("pita", "backup", BackupVersion, nowMs, items);

    private static JsonObject BackupObject(PlainBackup backup) => new()
    {
        ["app"] = backup.App,
        ["kind"] = backup.Kind,
        ["version"] = backup.Version,
        ["exportedAt"] = backup.ExportedAt,
        ["items"] = JsonSerializer.SerializeToNode(backup.Items, ItemJsonOptions),
    };

    public static string ExportJson(IReadOnlyList<HistoryItem> items, long nowMs) =>
        BackupObject(Create(items, nowMs))
            .ToJsonString(new JsonSerializerOptions { WriteIndented = true });

    private static bool IsHistoryItem(JsonNode? node) =>
        node is JsonObject obj
        && obj["id"] is JsonValue id && id.TryGetValue<string>(out _)
        && obj["text"] is JsonValue text && text.TryGetValue<string>(out _)
        && obj["copiedAt"] is JsonValue copied && copied.TryGetValue<double>(out _)
        && obj["useCount"] is JsonValue use && use.TryGetValue<double>(out _);

    internal static IReadOnlyList<HistoryItem> ParseItems(JsonArray array)
    {
        var items = new List<HistoryItem>();
        foreach (var entry in array)
        {
            if (!IsHistoryItem(entry)) continue;
            try
            {
                var item = entry!.Deserialize<HistoryItem>(ItemJsonOptions);
                if (item is not null) items.Add(item);
            }
            catch (JsonException)
            {
                // 壊れた項目は捨てる
            }
        }
        return items;
    }

    /// <summary>平文バックアップとして読む。形式が違えば例外。</summary>
    public static PlainBackup Parse(string text)
    {
        JsonNode? node;
        try { node = JsonNode.Parse(text); }
        catch (JsonException)
        {
            throw new InvalidDataException("pitaのバックアップファイルではありません");
        }
        if (node is not JsonObject obj
            || obj["app"]?.GetValue<string>() != "pita"
            || obj["kind"]?.GetValue<string>() != "backup"
            || obj["items"] is not JsonArray items)
            throw new InvalidDataException("pitaのバックアップファイルではありません");
        return new PlainBackup(
            "pita", "backup",
            obj["version"] is JsonValue v && v.TryGetValue<long>(out var version)
                ? version : BackupVersion,
            obj["exportedAt"] is JsonValue e && e.TryGetValue<long>(out var exported)
                ? exported : 0,
            ParseItems(items));
    }

    public static bool IsEncrypted(string text)
    {
        try
        {
            return JsonNode.Parse(text) is JsonObject obj
                && obj["app"]?.GetValue<string>() == "pita"
                && obj["kind"]?.GetValue<string>() == "encrypted-backup";
        }
        catch (JsonException) { return false; }
    }

    private static byte[] DeriveKey(string passphrase, byte[] salt, int iterations) =>
        Rfc2898DeriveBytes.Pbkdf2(
            Encoding.UTF8.GetBytes(passphrase), salt, iterations,
            HashAlgorithmName.SHA256, 32);

    public static string Encrypt(
        IReadOnlyList<HistoryItem> items, string passphrase, long nowMs)
    {
        if (string.IsNullOrEmpty(passphrase))
            throw new ArgumentException("パスフレーズが空です", nameof(passphrase));
        var salt = RandomNumberGenerator.GetBytes(16);
        var iv = RandomNumberGenerator.GetBytes(12);
        var key = DeriveKey(passphrase, salt, Pbkdf2Iterations);
        var plaintext = Encoding.UTF8.GetBytes(
            BackupObject(Create(items, nowMs)).ToJsonString());
        var ciphertext = new byte[plaintext.Length];
        var tag = new byte[16];
        using (var aes = new AesGcm(key, tag.Length))
            aes.Encrypt(iv, plaintext, ciphertext, tag);
        var encrypted = new JsonObject
        {
            ["app"] = "pita",
            ["kind"] = "encrypted-backup",
            ["version"] = BackupVersion,
            ["exportedAt"] = nowMs,
            ["kdf"] = new JsonObject
            {
                ["name"] = "PBKDF2",
                ["hash"] = "SHA-256",
                ["iterations"] = Pbkdf2Iterations,
                ["salt"] = Convert.ToBase64String(salt),
            },
            ["cipher"] = new JsonObject
            {
                ["name"] = "AES-GCM",
                ["iv"] = Convert.ToBase64String(iv),
            },
            // WebCrypto形式: 暗号文＋タグ
            ["data"] = Convert.ToBase64String([.. ciphertext, .. tag]),
        };
        CryptographicOperations.ZeroMemory(key);
        return encrypted.ToJsonString(
            new JsonSerializerOptions { WriteIndented = true });
    }

    public static PlainBackup Decrypt(string text, string passphrase)
    {
        if (string.IsNullOrEmpty(passphrase))
            throw new ArgumentException("パスフレーズを入力してください", nameof(passphrase));
        JsonNode? node;
        try { node = JsonNode.Parse(text); }
        catch (JsonException)
        {
            throw new InvalidDataException("暗号化バックアップではありません");
        }
        if (node is not JsonObject obj
            || obj["app"]?.GetValue<string>() != "pita"
            || obj["kind"]?.GetValue<string>() != "encrypted-backup")
            throw new InvalidDataException("暗号化バックアップではありません");

        static InvalidDataException Broken() =>
            new("暗号化バックアップの形式が壊れています");

        var kdf = obj["kdf"] as JsonObject ?? throw Broken();
        var cipherParams = obj["cipher"] as JsonObject ?? throw Broken();
        var saltB64 = kdf["salt"] is JsonValue sv && sv.TryGetValue<string>(out var s)
            ? s : throw Broken();
        var iterations = kdf["iterations"] is JsonValue iv2
            && iv2.TryGetValue<long>(out var iter)
            && iter is >= 1 and <= MaxPbkdf2Iterations
                ? (int)iter : throw Broken();
        var ivB64 = cipherParams["iv"] is JsonValue ivv
            && ivv.TryGetValue<string>(out var ivText) ? ivText : throw Broken();
        var dataB64 = obj["data"] is JsonValue dv
            && dv.TryGetValue<string>(out var data) && data.Length > 0
                ? data : throw Broken();

        byte[] salt, iv, combined;
        try
        {
            salt = Convert.FromBase64String(saltB64);
            iv = Convert.FromBase64String(ivB64);
            combined = Convert.FromBase64String(dataB64);
        }
        catch (FormatException) { throw Broken(); }
        if (iv.Length != 12 || combined.Length < 16) throw Broken();

        var key = DeriveKey(passphrase, salt, iterations);
        var ciphertext = combined[..^16];
        var tag = combined[^16..];
        var plaintext = new byte[ciphertext.Length];
        try
        {
            using var aes = new AesGcm(key, tag.Length);
            aes.Decrypt(iv, ciphertext, tag, plaintext);
        }
        catch (CryptographicException)
        {
            throw new InvalidDataException(
                "パスフレーズが違うか、ファイルが壊れています");
        }
        finally
        {
            CryptographicOperations.ZeroMemory(key);
        }
        return Parse(Encoding.UTF8.GetString(plaintext));
    }

    private static string DedupeKey(HistoryItem item) =>
        !item.IsImage
            ? "text:" + item.Text
            : item.ImageDataUrl is not null
                ? "image:" + item.ImageDataUrl
                : "image-id:" + item.Id;

    /// <summary>
    /// 統合（上書きしない）。同じ内容は1件、使用回数は大きい方、
    /// ピンはどちらかにあれば残し、グループ/メモは新しい方優先。
    /// 内容が違うのにIDが重なる項目はIDを振り直して両方残す。
    /// </summary>
    public static IReadOnlyList<HistoryItem> Merge(
        IReadOnlyList<HistoryItem> current, IReadOnlyList<HistoryItem> incoming)
    {
        var order = new List<string>();
        var byKey = new Dictionary<string, HistoryItem>();
        foreach (var item in current.Concat(incoming))
        {
            var key = DedupeKey(item);
            if (!byKey.TryGetValue(key, out var existing))
            {
                order.Add(key);
                byKey[key] = item;
                continue;
            }
            var (newer, older) = item.CopiedAt >= existing.CopiedAt
                ? (item, existing)
                : (existing, item);
            byKey[key] = newer with
            {
                UseCount = Math.Max(existing.UseCount, item.UseCount),
                Pinned = existing.Pinned || item.Pinned,
                Group = newer.Group ?? older.Group,
                Note = newer.Note ?? older.Note,
            };
        }
        // OrderByDescending は安定ソート（同時刻は現在の履歴が先）
        var merged = order.Select(k => byKey[k])
            .OrderByDescending(i => i.CopiedAt)
            .ToList();

        var usedIds = merged.Select(i => i.Id).ToHashSet();
        var seenIds = new HashSet<string>();
        for (var i = 0; i < merged.Count; i++)
        {
            if (seenIds.Add(merged[i].Id)) continue;
            var suffix = 2;
            while (usedIds.Contains($"{merged[i].Id}-{suffix}")) suffix++;
            merged[i] = merged[i] with { Id = $"{merged[i].Id}-{suffix}" };
            usedIds.Add(merged[i].Id);
            seenIds.Add(merged[i].Id);
        }

        var history = new History();
        history.Load(merged);
        return history.Items.ToList();
    }
}

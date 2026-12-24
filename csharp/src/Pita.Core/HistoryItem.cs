using System.Text.Json.Serialization;

namespace Pita.Core;

public enum ItemKind
{
    Text,
    Image,
}

/// <summary>
/// 履歴1件。JSON形式はnative版 HistoryItem と同じ camelCase
/// (id/text/kind/imageDataUrl/imageWidth/imageHeight/copiedAt/useCount/
/// pinned/group/note)。旧プロトタイプの PascalCase 保存も
/// 読み取り側の PropertyNameCaseInsensitive で読める。
/// </summary>
public sealed record HistoryItem
{
    [JsonPropertyName("id")]
    public required string Id { get; init; }

    /// <summary>テキスト項目の本文。画像項目では空文字。</summary>
    [JsonPropertyName("text")]
    public required string Text { get; init; }

    [JsonPropertyName("kind")]
    [JsonConverter(typeof(LowercaseItemKindConverter))]
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)]
    public ItemKind Kind { get; init; } = ItemKind.Text;

    /// <summary>画像項目の PNG data URL。</summary>
    [JsonPropertyName("imageDataUrl")]
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public string? ImageDataUrl { get; init; }

    [JsonPropertyName("imageWidth")]
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public int? ImageWidth { get; init; }

    [JsonPropertyName("imageHeight")]
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public int? ImageHeight { get; init; }

    /// <summary>コピー時刻 (Unix epoch ミリ秒)</summary>
    [JsonPropertyName("copiedAt")]
    public required long CopiedAt { get; init; }

    [JsonPropertyName("useCount")]
    public int UseCount { get; init; } = 1;

    /// <summary>定型文（ピン留め）: 削除免除＋上位固定。</summary>
    [JsonPropertyName("pinned")]
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)]
    public bool Pinned { get; init; }

    [JsonPropertyName("group")]
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public string? Group { get; init; }

    [JsonPropertyName("note")]
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public string? Note { get; init; }

    [JsonIgnore]
    public bool IsImage => Kind == ItemKind.Image;

    public static HistoryItem NewText(string id, string text, long copiedAt) =>
        new() { Id = id, Text = text, CopiedAt = copiedAt };

    public static HistoryItem NewImage(
        string id, string dataUrl, int width, int height, long copiedAt) =>
        new()
        {
            Id = id,
            Text = "",
            Kind = ItemKind.Image,
            ImageDataUrl = dataUrl,
            ImageWidth = width,
            ImageHeight = height,
            CopiedAt = copiedAt,
        };
}

/// <summary>kind は native版と同じ小文字 ("text"/"image") で読み書きする。</summary>
internal sealed class LowercaseItemKindConverter
    : System.Text.Json.Serialization.JsonConverter<ItemKind>
{
    public override ItemKind Read(
        ref System.Text.Json.Utf8JsonReader reader,
        Type typeToConvert,
        System.Text.Json.JsonSerializerOptions options) =>
        string.Equals(reader.GetString(), "image", StringComparison.OrdinalIgnoreCase)
            ? ItemKind.Image
            : ItemKind.Text;

    public override void Write(
        System.Text.Json.Utf8JsonWriter writer,
        ItemKind value,
        System.Text.Json.JsonSerializerOptions options) =>
        writer.WriteStringValue(value == ItemKind.Image ? "image" : "text");
}

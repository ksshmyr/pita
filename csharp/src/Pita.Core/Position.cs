namespace Pita.Core;

public enum DisplayPositionMode
{
    Cursor,
    Center,
    Previous,
}

public readonly record struct PointI(int X, int Y);
public readonly record struct SizeI(int Width, int Height);
public readonly record struct RectI(int X, int Y, int Width, int Height);

/// <summary>表示位置3択（native版 core/position.rs の移植）。</summary>
public static class DisplayPosition
{
    public const int CursorOffset = 12;

    public static string ToStorageString(this DisplayPositionMode mode) => mode switch
    {
        DisplayPositionMode.Center => "center",
        DisplayPositionMode.Previous => "previous",
        _ => "cursor",
    };

    public static DisplayPositionMode? FromStorageString(string? value) => value switch
    {
        "cursor" => DisplayPositionMode.Cursor,
        "center" => DisplayPositionMode.Center,
        "previous" => DisplayPositionMode.Previous,
        _ => null,
    };

    public static string Label(this DisplayPositionMode mode) => mode switch
    {
        DisplayPositionMode.Center => "画面中央",
        DisplayPositionMode.Previous => "前回位置",
        _ => "カーソル近く",
    };

    public static DisplayPositionMode Cycle(this DisplayPositionMode mode) => mode switch
    {
        DisplayPositionMode.Cursor => DisplayPositionMode.Center,
        DisplayPositionMode.Center => DisplayPositionMode.Previous,
        _ => DisplayPositionMode.Cursor,
    };

    public static PointI ClampToWorkArea(PointI pos, SizeI size, RectI area)
    {
        var maxX = area.X + Math.Max(0, area.Width - size.Width);
        var maxY = area.Y + Math.Max(0, area.Height - size.Height);
        return new PointI(
            Math.Clamp(pos.X, area.X, maxX),
            Math.Clamp(pos.Y, area.Y, maxY));
    }

    public static PointI Compute(
        DisplayPositionMode mode, PointI cursor, SizeI size, RectI workArea, PointI? previous)
    {
        if (mode == DisplayPositionMode.Previous && previous is { } prev)
            return ClampToWorkArea(prev, size, workArea);
        if (mode == DisplayPositionMode.Cursor)
            return ClampToWorkArea(
                new PointI(cursor.X + CursorOffset, cursor.Y + CursorOffset), size, workArea);
        return ClampToWorkArea(
            new PointI(
                workArea.X + FloorDiv2(workArea.Width - size.Width),
                workArea.Y + FloorDiv2(workArea.Height - size.Height)),
            size, workArea);
    }

    private static int FloorDiv2(int value) =>
        value >= 0 ? value / 2 : -((-value + 1) / 2);
}

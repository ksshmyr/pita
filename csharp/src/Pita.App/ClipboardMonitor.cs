using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Interop;
using System.Windows.Media.Imaging;
using Pita.Core;

namespace Pita.App;

internal sealed record CopiedText(string Text, ClipboardSource Source, uint Sequence);
internal sealed record CopiedImage(
    string DataUrl, int Width, int Height, ClipboardSource Source, uint Sequence);

/// <summary>
/// クリップボード監視。AddClipboardFormatListener + WM_CLIPBOARDUPDATE。
/// secret形式は内容を読む前に捨てる:
/// ExcludeClipboardContentFromMonitorProcessing / Clipboard Viewer Ignore /
/// CanIncludeInClipboardHistory=0。CanUploadToCloudClipboard=0 単独では捨てない。
/// コピー元（前面ウィンドウの実行ファイル名・タイトル）も一緒に渡す。
/// </summary>
internal sealed class ClipboardMonitor : IDisposable
{
    private readonly IntPtr _hwnd;
    private readonly HwndSource _source;
    private readonly uint _fmtExclude;
    private readonly uint _fmtViewerIgnore;
    private readonly uint _fmtCanInclude;
    private bool _disposed;

    public event Action<CopiedText>? TextCopied;
    public event Action<CopiedImage>? ImageCopied;

    public ClipboardMonitor(IntPtr hwnd)
    {
        _hwnd = hwnd;
        _source = HwndSource.FromHwnd(hwnd)
            ?? throw new InvalidOperationException("HWND が取得できません");
        _source.AddHook(WndProc);
        _fmtExclude = NativeMethods.RegisterClipboardFormatW(
            "ExcludeClipboardContentFromMonitorProcessing");
        _fmtViewerIgnore = NativeMethods.RegisterClipboardFormatW(
            "Clipboard Viewer Ignore");
        _fmtCanInclude = NativeMethods.RegisterClipboardFormatW(
            "CanIncludeInClipboardHistory");
        NativeMethods.AddClipboardFormatListener(_hwnd);
    }

    private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == NativeMethods.WM_CLIPBOARDUPDATE) OnClipboardUpdate();
        return IntPtr.Zero;
    }

    private bool IsSecretFormat() =>
        NativeMethods.IsClipboardFormatAvailable(_fmtExclude)
        || NativeMethods.IsClipboardFormatAvailable(_fmtViewerIgnore)
        || ReadDwordFormat(_fmtCanInclude) == 0;

    private void OnClipboardUpdate()
    {
        if (IsSecretFormat()) return; // 内容を読まずに捨てる
        var sequence = NativeMethods.GetClipboardSequenceNumber();
        var source = CaptureSource();

        for (var attempt = 0; attempt < 3; attempt++)
        {
            try
            {
                if (System.Windows.Clipboard.ContainsText())
                {
                    var text = System.Windows.Clipboard.GetText();
                    if (!string.IsNullOrEmpty(text))
                        TextCopied?.Invoke(new CopiedText(text, source, sequence));
                    return;
                }
                if (System.Windows.Clipboard.ContainsImage())
                {
                    var image = System.Windows.Clipboard.GetImage();
                    if (image is not null
                        && ToPngDataUrl(image) is { } dataUrl
                        && dataUrl.Length <= History.MaxImageItemChars)
                    {
                        ImageCopied?.Invoke(new CopiedImage(
                            dataUrl, image.PixelWidth, image.PixelHeight,
                            source, sequence));
                    }
                    return;
                }
                return;
            }
            catch (COMException)
            {
                System.Threading.Thread.Sleep(50);
            }
        }
    }

    private static string? ToPngDataUrl(BitmapSource image)
    {
        try
        {
            var encoder = new PngBitmapEncoder();
            encoder.Frames.Add(BitmapFrame.Create(image));
            using var stream = new MemoryStream();
            encoder.Save(stream);
            return "data:image/png;base64,"
                + Convert.ToBase64String(stream.ToArray());
        }
        catch
        {
            return null;
        }
    }

    /// <summary>前面ウィンドウからコピー元を取る。失敗したら null（素通し）。</summary>
    private static ClipboardSource CaptureSource()
    {
        var foreground = NativeMethods.GetForegroundWindow();
        if (foreground == IntPtr.Zero) return new ClipboardSource(null, null);

        string? title = null;
        Span<char> titleBuffer = stackalloc char[512];
        var titleLength = NativeMethods.GetWindowTextW(
            foreground, titleBuffer, titleBuffer.Length);
        if (titleLength > 0) title = new string(titleBuffer[..titleLength]);

        string? processName = null;
        NativeMethods.GetWindowThreadProcessId(foreground, out var processId);
        if (processId != 0)
        {
            var process = NativeMethods.OpenProcess(
                NativeMethods.PROCESS_QUERY_LIMITED_INFORMATION, false, processId);
            if (process != IntPtr.Zero)
            {
                try
                {
                    Span<char> pathBuffer = stackalloc char[1024];
                    var size = (uint)pathBuffer.Length;
                    if (NativeMethods.QueryFullProcessImageNameW(
                            process, 0, pathBuffer, ref size) && size > 0)
                    {
                        processName = Path.GetFileName(
                            new string(pathBuffer[..(int)size]));
                    }
                }
                finally
                {
                    NativeMethods.CloseHandle(process);
                }
            }
        }
        return new ClipboardSource(processName, title);
    }

    private uint? ReadDwordFormat(uint format)
    {
        if (!NativeMethods.IsClipboardFormatAvailable(format)) return null;
        if (!NativeMethods.OpenClipboard(_hwnd)) return null;
        try
        {
            var handle = NativeMethods.GetClipboardData(format);
            if (handle == IntPtr.Zero) return null;
            var ptr = NativeMethods.GlobalLock(handle);
            if (ptr == IntPtr.Zero) return null;
            try
            {
                return NativeMethods.GlobalSize(handle) >= 4
                    ? (uint)Marshal.ReadInt32(ptr)
                    : null;
            }
            finally
            {
                NativeMethods.GlobalUnlock(handle);
            }
        }
        finally
        {
            NativeMethods.CloseClipboard();
        }
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        NativeMethods.RemoveClipboardFormatListener(_hwnd);
        _source.RemoveHook(WndProc);
    }
}

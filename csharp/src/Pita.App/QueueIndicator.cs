using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using Color = System.Windows.Media.Color;
using FontFamily = System.Windows.Media.FontFamily;

namespace Pita.App;

/// <summary>
/// FIFO/LIFOモード表示。作業領域右下の小窓で常時表示し、
/// フォーカス・クリックを奪わない（WS_EX_NOACTIVATE）。
/// </summary>
internal sealed class QueueIndicator : Window
{
    private readonly TextBlock _label;

    public QueueIndicator()
    {
        Width = 320;
        Height = 44;
        WindowStyle = WindowStyle.None;
        ResizeMode = ResizeMode.NoResize;
        ShowInTaskbar = false;
        Topmost = true;
        ShowActivated = false;
        Focusable = false;
        Background = new SolidColorBrush(Color.FromRgb(0x26, 0x22, 0x1C));
        _label = new TextBlock
        {
            Foreground = new SolidColorBrush(Color.FromRgb(0xEF, 0xE9, 0xDB)),
            FontFamily = new FontFamily("Yu Gothic UI, Meiryo UI"),
            FontSize = 12,
            Margin = new Thickness(12, 0, 12, 0),
            VerticalAlignment = VerticalAlignment.Center,
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        Content = _label;
        SourceInitialized += (_, _) =>
        {
            var hwnd = new WindowInteropHelper(this).Handle;
            var exStyle = NativeMethods.GetWindowLongW(hwnd, NativeMethods.GWL_EXSTYLE);
            NativeMethods.SetWindowLongW(hwnd, NativeMethods.GWL_EXSTYLE,
                exStyle | NativeMethods.WS_EX_NOACTIVATE
                | NativeMethods.WS_EX_TOOLWINDOW);
        };
    }

    public void ShowQueue(string text)
    {
        _label.Text = text;
        var workArea = SystemParameters.WorkArea;
        Left = workArea.Right - Width - 16;
        Top = workArea.Bottom - Height - 16;
        if (!IsVisible) Show();
    }

    public void HideQueue()
    {
        if (IsVisible) Hide();
    }
}

using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using Microsoft.Win32;
using Button = System.Windows.Controls.Button;
using MessageBox = System.Windows.MessageBox;
using OpenFileDialog = Microsoft.Win32.OpenFileDialog;
using SaveFileDialog = Microsoft.Win32.SaveFileDialog;
using Pita.Core;

namespace Pita.App;

public partial class MainWindow : Window
{
    private readonly History _history = new();
    private PitaSettings _settings = new();
    private ClipboardMonitor? _monitor;
    private KeyboardHook? _hook;
    private System.Windows.Forms.NotifyIcon? _tray;
    private System.Windows.Forms.ToolStripMenuItem? _trayPauseItem;
    private readonly QueueIndicator _indicator = new();
    private IntPtr _previousWindow;
    private bool _exiting;
    private uint _suppressSequence;
    private bool _hasSuppressSequence;

    private SortMode _sortMode = SortMode.Recent;
    private readonly HashSet<string> _selected = [];
    private int _anchorIndex = -1;
    private FifoQueue? _queue;
    private bool _queueListMode;
    private (HistoryItem Item, int Index)? _undoRemoved;
    private PointI? _previousPosition;
    private HotkeyPurpose? _capturingPurpose;
    private string? _editingId;
    private string _editorOriginal = "";
    private bool _editorWarnedDiscard;
    private readonly DispatcherTimer _saveTimer;
    private readonly DispatcherTimer _syncTimer;
    private DateTime _knownHistoryWrite;
    private DateTime _knownSettingsWrite;
    private bool _historyDirty;
    private readonly DispatcherTimer _flashTimer;
    private readonly Dictionary<string, BitmapImage?> _thumbnailCache = [];

    private const int HotkeyId = 1;

    public MainWindow()
    {
        InitializeComponent();
        _settings = Storage.LoadSettings();
        _sortMode = _settings.SortMode;
        _history.Load(Storage.LoadHistory());
        _saveTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        _saveTimer.Tick += (_, _) =>
        {
            _saveTimer.Stop();
            SaveHistoryNow();
        };
        // GUI-CLI同期: CLI等が書いた変更を1秒間隔で取り込む
        _syncTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        _syncTimer.Tick += (_, _) => CheckExternalChanges();
        _syncTimer.Start();
        _knownHistoryWrite = FileWriteTime(Storage.HistoryFilePath);
        _knownSettingsWrite = FileWriteTime(Storage.SettingsFilePath);
        _flashTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
        _flashTimer.Tick += (_, _) =>
        {
            _flashTimer.Stop();
            FlashLabel.Text = "";
        };
        Closing += OnClosing;
        Loaded += OnLoaded;
        RefreshList();
    }

    private sealed class Row
    {
        public required HistoryItem Item { get; init; }
        public required string QuickKey { get; init; }
        public required string Preview { get; init; }
        public required string Sub { get; init; }
        public Visibility SubVisibility =>
            Sub.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        public required string Meta { get; init; }
        public BitmapImage? Thumbnail { get; init; }
        public Visibility ThumbnailVisibility =>
            Thumbnail is not null ? Visibility.Visible : Visibility.Collapsed;
        public int QueuePosition { get; init; } = -1;
    }

    private static long Now => DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
    private bool SettingsOpen => SettingsPanel.Visibility == Visibility.Visible;
    private bool EditorOpen => EditorPanel.Visibility == Visibility.Visible;
    private bool PanelOpen => SettingsOpen || EditorOpen;

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        var hwnd = new WindowInteropHelper(this).Handle;
        _monitor = new ClipboardMonitor(hwnd);
        _monitor.TextCopied += copied =>
            Dispatcher.BeginInvoke(() => OnTextCopied(copied));
        _monitor.ImageCopied += copied =>
            Dispatcher.BeginInvoke(() => OnImageCopied(copied));

        HwndSource.FromHwnd(hwnd)?.AddHook(WndProc);
        RegisterSummonHotkey(_settings.Hotkeys.Summon);

        _hook = new KeyboardHook
        {
            DoubleCtrlEnabled = _settings.Hotkeys.DoubleCtrlEnabled,
            DoubleCtrlIntervalMs = _settings.Hotkeys.DoubleCtrlIntervalMs,
            IsOwnWindowForeground = () =>
            {
                if (!IsVisible) return false;
                var foreground = NativeMethods.GetForegroundWindow();
                if (foreground == hwnd) return true;
                NativeMethods.GetWindowThreadProcessId(foreground, out var pid);
                return pid != 0 && pid == (uint)Environment.ProcessId;
            },
        };
        _hook.DoubleCtrl += () => Dispatcher.BeginInvoke(Toggle);
        _hook.QueuePaste += () =>
            Dispatcher.BeginInvoke(() => PasteNextInQueue(fromHook: true));
        _hook.QueueUndo += () => Dispatcher.BeginInvoke(UndoQueue);
        _hook.QueueEscape += () =>
            Dispatcher.BeginInvoke(() => EndQueue("キューを終了しました"));

        SetupTray();
        SearchBox.Focus();
    }

    private IntPtr WndProc(
        IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled)
    {
        if (msg == NativeMethods.WM_HOTKEY && wParam.ToInt32() == HotkeyId)
        {
            Toggle();
            handled = true;
        }
        return IntPtr.Zero;
    }

    private bool RegisterSummonHotkey(string combo)
    {
        var hwnd = new WindowInteropHelper(this).Handle;
        if (hwnd == IntPtr.Zero) return false;
        if (Hotkey.ToWindowsHotkey(combo) is not { } windows) return false;
        return NativeMethods.RegisterHotKey(hwnd, HotkeyId,
            windows.Modifiers | NativeMethods.MOD_NOREPEAT, windows.Vk);
    }

    // ---- トレイ ----
    private void SetupTray()
    {
        var menu = new System.Windows.Forms.ContextMenuStrip();
        menu.Items.Add("開く", null, (_, _) => ShowWindow());
        _trayPauseItem = new System.Windows.Forms.ToolStripMenuItem(
            _settings.Paused ? "監視を再開" : "監視を一時停止",
            null, (_, _) => SetPaused(!_settings.Paused));
        menu.Items.Add(_trayPauseItem);
        menu.Items.Add("FIFO開始（コピーで集める）", null,
            (_, _) => StartCollectQueue(QueueMode.Fifo));
        menu.Items.Add("LIFO開始（コピーで集める）", null,
            (_, _) => StartCollectQueue(QueueMode.Lifo));
        menu.Items.Add("設定", null, (_, _) =>
        {
            ShowWindow();
            OpenSettings();
        });
        menu.Items.Add("終了", null, (_, _) => ExitApp());

        _tray = new System.Windows.Forms.NotifyIcon
        {
            Icon = TrayIcon(),
            Text = TrayText(),
            Visible = true,
            ContextMenuStrip = menu,
        };
        _tray.MouseClick += (_, args) =>
        {
            if (args.Button == System.Windows.Forms.MouseButtons.Left) Toggle();
        };
    }

    private static System.Drawing.Icon TrayIcon()
    {
        try
        {
            return Environment.ProcessPath is { } path
                ? System.Drawing.Icon.ExtractAssociatedIcon(path)
                    ?? System.Drawing.SystemIcons.Application
                : System.Drawing.SystemIcons.Application;
        }
        catch
        {
            return System.Drawing.SystemIcons.Application;
        }
    }

    /// <summary>ライト/ダークはOS追従（墨色と生成りの反転）。</summary>
    private void ApplyTheme()
    {
        var dark = false;
        try
        {
            using var key = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(
                @"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
            dark = key?.GetValue("AppsUseLightTheme") is int value && value == 0;
        }
        catch
        {
            dark = false;
        }
        var palette = dark
            ? new Dictionary<string, string>
            {
                ["Bg"] = "#26221C", ["Surface"] = "#332E26",
                ["Sumi"] = "#EFE9DB", ["Muted"] = "#B8AE9C",
                ["Border"] = "#4A4438", ["SelectedBg"] = "#453E30",
                ["HoverBg"] = "#3A352C",
            }
            : new Dictionary<string, string>
            {
                ["Bg"] = "#EFE9DB", ["Surface"] = "#FBF8F1",
                ["Sumi"] = "#26221C", ["Muted"] = "#575046",
                ["Border"] = "#D6CDB8", ["SelectedBg"] = "#E9DFC6",
                ["HoverBg"] = "#F4EEDF",
            };
        foreach (var (name, hex) in palette)
        {
            if (Resources[name] is System.Windows.Media.SolidColorBrush brush)
                brush.Color = (System.Windows.Media.Color)
                    System.Windows.Media.ColorConverter.ConvertFromString(hex);
        }
    }

    private string TrayText() =>
        _queue is not null
            ? $"pita {_queue.Mode.Label()} 残り{_queue.Remaining}件"
            : _settings.Paused ? "pita（一時停止中）" : "pita";

    private void UpdateTray()
    {
        if (_tray is not null) _tray.Text = TrayText();
        if (_trayPauseItem is not null)
            _trayPauseItem.Text = _settings.Paused ? "監視を再開" : "監視を一時停止";
    }

    public void ExitApp()
    {
        _exiting = true;
        _saveTimer.Stop();
        SaveHistoryNow();
        SaveSettings();
        _indicator.Close();
        _tray?.Dispose();
        _hook?.Dispose();
        _monitor?.Dispose();
        var hwnd = new WindowInteropHelper(this).Handle;
        if (hwnd != IntPtr.Zero) NativeMethods.UnregisterHotKey(hwnd, HotkeyId);
        System.Windows.Application.Current.Shutdown();
    }

    private void OnClosing(object? sender, CancelEventArgs e)
    {
        if (!_exiting)
        {
            e.Cancel = true;
            HideWindow();
        }
    }

    // ---- 表示・非表示 ----
    public void Toggle()
    {
        if (IsVisible) HideWindow();
        else ShowWindow();
    }

    public void ShowWindow()
    {
        ApplyTheme();
        _previousWindow = NativeMethods.GetForegroundWindow();
        PositionWindow();
        Show();
        Activate();
        if (!PanelOpen)
        {
            SearchBox.SelectAll();
            SearchBox.Focus();
        }
        RefreshList();
    }

    private void HideWindow()
    {
        _previousPosition = new PointI((int)Left, (int)Top);
        Hide();
        UpdateQueueUi(refreshList: false); // キュー中は小窓表示へ切り替える
    }

    private void PositionWindow()
    {
        var dpi = VisualTreeHelperDpi();
        NativeMethods.GetCursorPos(out var cursorPx);
        var monitor = NativeMethods.MonitorFromPoint(
            cursorPx, NativeMethods.MONITOR_DEFAULTTONEAREST);
        var info = new NativeMethods.MONITORINFO
        {
            cbSize = (uint)Marshal.SizeOf<NativeMethods.MONITORINFO>(),
        };
        RectI workArea;
        if (monitor != IntPtr.Zero
            && NativeMethods.GetMonitorInfoW(monitor, ref info))
        {
            workArea = new RectI(
                (int)(info.rcWork.left / dpi), (int)(info.rcWork.top / dpi),
                (int)((info.rcWork.right - info.rcWork.left) / dpi),
                (int)((info.rcWork.bottom - info.rcWork.top) / dpi));
        }
        else
        {
            var area = SystemParameters.WorkArea;
            workArea = new RectI(
                (int)area.X, (int)area.Y, (int)area.Width, (int)area.Height);
        }
        var cursor = new PointI((int)(cursorPx.x / dpi), (int)(cursorPx.y / dpi));
        var pos = DisplayPosition.Compute(
            _settings.DisplayPosition, cursor,
            new SizeI((int)Width, (int)Height), workArea, _previousPosition);
        Left = pos.X;
        Top = pos.Y;
    }

    private double VisualTreeHelperDpi()
    {
        try
        {
            return System.Windows.Media.VisualTreeHelper.GetDpi(this).DpiScaleX;
        }
        catch
        {
            return 1.0;
        }
    }

    // ---- クリップボード監視 ----
    private bool IsSelfEcho(uint sequence) =>
        _hasSuppressSequence && sequence == _suppressSequence;

    private void OnTextCopied(CopiedText copied)
    {
        var skip = RecordPolicy.CheckText(
            copied.Text, _settings.Paused, secretFormat: false,
            IsSelfEcho(copied.Sequence), copied.Source, _settings);
        if (skip is not null) return;
        if (_queue is not null)
        {
            // モード中のコピーは履歴に残さずキューだけに残す（本人の決定）
            _queue.Append(HistoryItem.NewText(
                $"queue-{Now}-{Guid.NewGuid():N}", copied.Text, Now));
            UpdateQueueUi();
            return;
        }
        _history.Add(copied.Text, Now);
        ScheduleSaveHistory();
        RefreshList(keepSelection: true);
    }

    private void OnImageCopied(CopiedImage copied)
    {
        var skip = RecordPolicy.CheckImage(
            _settings.Paused, secretFormat: false,
            IsSelfEcho(copied.Sequence), copied.Source, _settings);
        if (skip is not null) return;
        if (_queue is not null)
        {
            _queue.Append(HistoryItem.NewImage(
                $"queue-{Now}-{Guid.NewGuid():N}",
                copied.DataUrl, copied.Width, copied.Height, Now));
            UpdateQueueUi();
            return;
        }
        _history.AddImage(copied.DataUrl, copied.Width, copied.Height, Now);
        ScheduleSaveHistory();
        RefreshList(keepSelection: true);
    }

    private void ScheduleSaveHistory()
    {
        _historyDirty = true;
        _saveTimer.Stop();
        _saveTimer.Start();
    }

    private static DateTime FileWriteTime(string path) =>
        File.Exists(path) ? File.GetLastWriteTimeUtc(path) : DateTime.MinValue;

    private void SaveHistoryNow()
    {
        // 外部（CLI）が先に書いていたら上書きせず統合する
        var writeTime = FileWriteTime(Storage.HistoryFilePath);
        if (writeTime != _knownHistoryWrite && writeTime != DateTime.MinValue)
        {
            var external = Storage.LoadHistory();
            _history.ReplaceAll(Backup.Merge(_history.Items, external));
        }
        Storage.SaveHistory(_history.Items);
        _historyDirty = false;
        _knownHistoryWrite = FileWriteTime(Storage.HistoryFilePath);
    }

    private void SaveSettings()
    {
        Storage.SaveSettings(_settings);
        _knownSettingsWrite = FileWriteTime(Storage.SettingsFilePath);
    }

    private void CheckExternalChanges()
    {
        var historyWrite = FileWriteTime(Storage.HistoryFilePath);
        if (historyWrite != _knownHistoryWrite && !_saveTimer.IsEnabled)
        {
            _knownHistoryWrite = historyWrite;
            // 未保存変更が無ければ外部の状態をそのまま取り込む（削除も反映）。
            // あれば統合して両方残す。
            _history.ReplaceAll(_historyDirty
                ? Backup.Merge(_history.Items, Storage.LoadHistory())
                : Storage.LoadHistory());
            RefreshList(keepSelection: true);
        }
        var settingsWrite = FileWriteTime(Storage.SettingsFilePath);
        if (settingsWrite != _knownSettingsWrite && !PanelOpen)
        {
            _knownSettingsWrite = settingsWrite;
            var oldSummon = _settings.Hotkeys.Summon;
            _settings = Storage.LoadSettings();
            _sortMode = _settings.SortMode;
            if (_hook is not null)
            {
                _hook.DoubleCtrlEnabled = _settings.Hotkeys.DoubleCtrlEnabled;
                _hook.DoubleCtrlIntervalMs = _settings.Hotkeys.DoubleCtrlIntervalMs;
            }
            if (_settings.Hotkeys.Summon != oldSummon)
            {
                var hwnd = new WindowInteropHelper(this).Handle;
                if (hwnd != IntPtr.Zero)
                {
                    NativeMethods.UnregisterHotKey(hwnd, HotkeyId);
                    if (!RegisterSummonHotkey(_settings.Hotkeys.Summon))
                        RegisterSummonHotkey(oldSummon);
                }
            }
            UpdateTray();
            RefreshList(keepSelection: true);
        }
    }

    private void Flash(string message)
    {
        FlashLabel.Text = message;
        _flashTimer.Stop();
        _flashTimer.Start();
    }

    // ---- 一覧 ----
    private List<Row> CurrentRows { get; set; } = [];

    private void RefreshList(bool keepSelection = false)
    {
        if (HistoryList is null) return;
        var previousId = (HistoryList.SelectedItem as Row)?.Item.Id;
        var query = SearchBox?.Text ?? "";
        List<Row> rows;
        if (_queueListMode && _queue is not null)
        {
            rows = _queue.Items.Select((item, index) => MakeRow(
                item, index,
                meta: index < _queue.Index ? "貼り済"
                    : index == _queue.Index ? "次" : "",
                queuePosition: index)).ToList();
        }
        else
        {
            rows = _history.Search(query, _sortMode)
                .Select((item, index) => MakeRow(item, index))
                .ToList();
        }
        CurrentRows = rows;
        HistoryList.ItemsSource = rows;
        var selectedIndex = 0;
        if (keepSelection && previousId is not null)
        {
            var found = rows.FindIndex(r => r.Item.Id == previousId);
            if (found >= 0) selectedIndex = found;
        }
        if (_queueListMode && _queue is not null)
            selectedIndex = Math.Min(_queue.Index, Math.Max(0, rows.Count - 1));
        if (rows.Count > 0) HistoryList.SelectedIndex = selectedIndex;

        var total = _queueListMode && _queue is not null
            ? _queue.Items.Count
            : _history.SearchCount(query, _sortMode);
        CountLabel.Text = total == 0 ? "" : $"{rows.Count} / {total}";
        Placeholder.Visibility = query.Length == 0
            ? Visibility.Visible : Visibility.Collapsed;

        EmptyLabel.Text = rows.Count > 0 ? "" : EmptyMessage(query);
        EmptyLabel.Visibility = rows.Count == 0 && !PanelOpen
            ? Visibility.Visible : Visibility.Collapsed;

        SortRecentBtn.Style = (Style)FindResource(
            _sortMode == SortMode.Recent ? "PrimaryBtn" : "Btn");
        SortFrequentBtn.Style = (Style)FindResource(
            _sortMode == SortMode.Frequent ? "PrimaryBtn" : "Btn");
        SortSnippetsBtn.Style = (Style)FindResource(
            _sortMode == SortMode.Snippets ? "PrimaryBtn" : "Btn");
        NewSnippetBtn.Visibility = _sortMode == SortMode.Snippets
            ? Visibility.Visible : Visibility.Collapsed;

        PausedBar.Visibility = _settings.Paused && !PanelOpen
            ? Visibility.Visible : Visibility.Collapsed;
        UpdateActionBar();
        UpdateQueueUi(refreshList: false);
        UpdateHint();
        StatusLabel.Text = _settings.Paused
            ? "一時停止中 ・ Ctrl+Shift+X で再開"
            : $"{_sortMode.Label()} ・ ↑↓ 選択 ・ Enter {(_settings.AutoPaste ? "貼る" : "コピー")} ・ Alt+キー 即選択 ・ Tab 切替 ・ Ctrl+, 設定";
    }

    private string EmptyMessage(string query)
    {
        if (_queueListMode) return "キューは空です\nコピーすると集まります";
        if (query.Length > 0) return $"「{query}」は見つかりません\nEscでクリア";
        if (_sortMode == SortMode.Snippets)
            return "定型文はまだありません\nCtrl+N か「＋ 定型文」で追加、Ctrl+P でピン留め";
        return "コピーするとここに溜まるよ";
    }

    private Row MakeRow(
        HistoryItem item, int index, string? meta = null, int queuePosition = -1)
    {
        var subParts = new[] { item.Group, item.Note }
            .Where(s => !string.IsNullOrEmpty(s));
        var lineCount = item.IsImage ? 0 : item.Text.Count(c => c == '\n') + 1;
        var defaultMeta = string.Join(" ", new[]
        {
            _selected.Contains(item.Id) ? "✓" : "",
            item.Pinned ? "★" : "",
            lineCount > 1 ? $"{lineCount}行" : "",
            item.UseCount > 1 ? $"×{item.UseCount}" : "",
            History.FormatRelativeTime(item.CopiedAt, Now),
        }.Where(s => s.Length > 0));
        return new Row
        {
            Item = item,
            QuickKey = _queueListMode
                ? (index + 1).ToString()
                : History.QuickKeyForIndex(index),
            Preview = item.IsImage
                ? $"画像 {item.ImageWidth?.ToString() ?? "?"}×{item.ImageHeight?.ToString() ?? "?"}"
                : PreviewOf(item.Text),
            Sub = string.Join(" · ", subParts),
            Meta = meta ?? defaultMeta,
            Thumbnail = item.IsImage ? ThumbnailOf(item) : null,
            QueuePosition = queuePosition,
        };
    }

    private BitmapImage? ThumbnailOf(HistoryItem item)
    {
        if (_thumbnailCache.TryGetValue(item.Id, out var cached)) return cached;
        BitmapImage? image = null;
        try
        {
            var base64 = item.ImageDataUrl?.Split(',', 2).ElementAtOrDefault(1);
            if (base64 is not null)
            {
                var bytes = Convert.FromBase64String(base64);
                image = new BitmapImage();
                image.BeginInit();
                image.CacheOption = BitmapCacheOption.OnLoad;
                image.DecodePixelHeight = 56;
                image.StreamSource = new MemoryStream(bytes);
                image.EndInit();
                image.Freeze();
            }
        }
        catch
        {
            image = null;
        }
        if (_thumbnailCache.Count > 64) _thumbnailCache.Clear();
        _thumbnailCache[item.Id] = image;
        return image;
    }

    private static string PreviewOf(string text)
    {
        var oneLine = text.Replace("\r\n", " ⏎ ").Replace('\n', '⏎').Replace('\t', ' ');
        return oneLine.Length > 120 ? oneLine[..120] + "…" : oneLine;
    }

    private void SearchBox_TextChanged(object sender, TextChangedEventArgs e) =>
        RefreshList();

    private void UpdateHint()
    {
        var context = PanelOpen
            ? null
            : Hint.ActiveContext(
                _queue is not null,
                _sortMode == SortMode.Snippets,
                _settings.SeenHints, _settings.HintUseCount);
        if (context is { } hint)
        {
            HintLabel.Text = hint.Text();
            HintLabel.Tag = hint;
            HintBar.Visibility = Visibility.Visible;
        }
        else
        {
            HintBar.Visibility = Visibility.Collapsed;
        }
    }

    private void HintClose_Click(object sender, RoutedEventArgs e)
    {
        if (HintLabel.Tag is HintContext context)
        {
            _settings.SeenHints.Add(context);
            SaveSettings();
        }
        RefreshList(keepSelection: true);
    }

    private void SortBtn_Click(object sender, RoutedEventArgs e)
    {
        if (sender is Button { Tag: string tag }
            && Enum.TryParse<SortMode>(tag, out var mode))
        {
            SetSortMode(mode);
        }
    }

    private void SetSortMode(SortMode mode)
    {
        _sortMode = mode;
        _settings.SortMode = mode;
        _anchorIndex = -1;
        SaveSettings();
        RefreshList();
        SearchBox.Focus();
    }

    private void ResumeBtn_Click(object sender, RoutedEventArgs e) =>
        SetPaused(false);

    private void SetPaused(bool paused)
    {
        _settings.Paused = paused;
        SaveSettings();
        UpdateTray();
        RefreshList(keepSelection: true);
        Flash(paused ? "監視を一時停止しました" : "監視を再開しました");
    }

    // ---- キー操作（IME変換中は横取りしない） ----
    private void Window_PreviewKeyDown(object sender, System.Windows.Input.KeyEventArgs e)
    {
        if (e.Key == Key.ImeProcessed) return; // IME変換中
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        var vk = (uint)KeyInterop.VirtualKeyFromKey(key);
        var ctrl = (Keyboard.Modifiers & ModifierKeys.Control) != 0;
        var shift = (Keyboard.Modifiers & ModifierKeys.Shift) != 0;
        var alt = (Keyboard.Modifiers & ModifierKeys.Alt) != 0;
        var meta = (Keyboard.Modifiers & ModifierKeys.Windows) != 0;

        if (_capturingPurpose is { } purpose)
        {
            CaptureHotkeyKey(purpose, vk, ctrl, alt, shift, meta);
            e.Handled = true;
            return;
        }

        // 設定開閉・一時停止はどこでも効く
        if (ctrl && key == Key.OemComma)
        {
            if (SettingsOpen) CloseSettings(save: false);
            else OpenSettings();
            e.Handled = true;
            return;
        }
        if (ctrl && shift && key == Key.X)
        {
            SetPaused(!_settings.Paused);
            if (SettingsOpen) SyncSettingsControls();
            e.Handled = true;
            return;
        }

        if (EditorOpen)
        {
            if (ctrl && key == Key.Enter)
            {
                SaveEditor();
                e.Handled = true;
            }
            else if (key == Key.Escape)
            {
                CancelEditor();
                e.Handled = true;
            }
            return;
        }
        if (SettingsOpen)
        {
            if (key == Key.Escape)
            {
                CloseSettings(save: false);
                e.Handled = true;
            }
            return;
        }

        // FIFO/LIFO開始キー（Alt+クイックキーより先）
        if (Hotkey.Matches(_settings.Hotkeys.Fifo, ctrl, alt, shift, meta, vk))
        {
            StartCollectQueue(QueueMode.Fifo);
            e.Handled = true;
            return;
        }
        if (Hotkey.Matches(_settings.Hotkeys.Lifo, ctrl, alt, shift, meta, vk))
        {
            StartCollectQueue(QueueMode.Lifo);
            e.Handled = true;
            return;
        }

        // Alt+キー 1キー選択（通常の自動貼り付け設定どおり）
        if (alt && !ctrl && !_queueListMode && _queue is null)
        {
            var quickIndex = QuickIndexForKey(key);
            if (quickIndex >= 0 && quickIndex < CurrentRows.Count)
            {
                HistoryList.SelectedIndex = quickIndex;
                ConfirmSelected(invert: false);
                e.Handled = true;
                return;
            }
            if (key == Key.Enter)
            {
                ConfirmSelected(invert: true);
                e.Handled = true;
                return;
            }
        }

        switch (key)
        {
            case Key.Down:
                if (ctrl && _queueListMode) MoveQueueItem(+1);
                else MoveSelection(+1);
                e.Handled = true;
                break;
            case Key.Up:
                if (ctrl && _queueListMode) MoveQueueItem(-1);
                else MoveSelection(-1);
                e.Handled = true;
                break;
            case Key.PageDown:
                MoveSelection(+10);
                e.Handled = true;
                break;
            case Key.PageUp:
                MoveSelection(-10);
                e.Handled = true;
                break;
            case Key.Home when SearchBox.Text.Length == 0:
                if (CurrentRows.Count > 0) HistoryList.SelectedIndex = 0;
                e.Handled = true;
                break;
            case Key.End when SearchBox.Text.Length == 0:
                if (CurrentRows.Count > 0)
                    HistoryList.SelectedIndex = CurrentRows.Count - 1;
                e.Handled = true;
                break;
            case Key.Enter:
                if (_queueListMode || _queue is not null)
                    PasteNextInQueue(fromHook: false);
                else
                    ConfirmSelected(invert: shift);
                e.Handled = true;
                break;
            case Key.Escape:
                EscapePressed();
                e.Handled = true;
                break;
            case Key.Tab:
                SetSortMode(_sortMode.Cycle(shift ? -1 : 1));
                Flash($"並び替え: {_sortMode.Label()}");
                e.Handled = true;
                break;
            case Key.Space when ctrl:
                if (!_queueListMode) ToggleSelectedAtCursor();
                e.Handled = true;
                break;
            case Key.P when ctrl:
                TogglePinAtCursor();
                e.Handled = true;
                break;
            case Key.N when ctrl:
                OpenEditor(null);
                e.Handled = true;
                break;
            case Key.Z when ctrl && shift:
                if (_queue is not null) UndoQueue();
                e.Handled = true;
                break;
            case Key.Z when ctrl && SearchBox.Text.Length == 0:
                UndoRemoveOrQueue();
                e.Handled = true;
                break;
            case Key.F2:
                if (HistoryList.SelectedItem is Row row && !row.Item.IsImage)
                    OpenEditor(row.Item);
                else
                    Flash("画像は編集できません");
                e.Handled = true;
                break;
            case Key.Delete when SearchBox.Text.Length == 0:
                DeleteAtCursor();
                e.Handled = true;
                break;
        }
    }

    private static int QuickIndexForKey(Key key)
    {
        if (key is >= Key.D1 and <= Key.D9) return key - Key.D1;
        if (key is >= Key.A and <= Key.Z) return 9 + (key - Key.A);
        return -1;
    }

    private void EscapePressed()
    {
        if (_queueListMode)
        {
            _queueListMode = false;
            RefreshList();
            return;
        }
        if (SearchBox.Text.Length > 0)
        {
            SearchBox.Clear();
            return;
        }
        if (_selected.Count > 0)
        {
            _selected.Clear();
            _anchorIndex = -1;
            RefreshList(keepSelection: true);
            return;
        }
        if (_queue is not null)
        {
            EndQueue("キューを終了しました");
            return;
        }
        HideWindow();
    }

    private void MoveSelection(int delta)
    {
        var next = History.MoveSelection(
            HistoryList.SelectedIndex, delta, CurrentRows.Count);
        if (next < 0) return;
        HistoryList.SelectedIndex = next;
        HistoryList.ScrollIntoView(HistoryList.SelectedItem);
    }

    private void HistoryList_PreviewMouseLeftButtonDown(
        object sender, MouseButtonEventArgs e)
    {
        if (_queueListMode) return;
        var item = ItemsControl.ContainerFromElement(
            HistoryList, e.OriginalSource as DependencyObject) as ListBoxItem;
        if (item?.Content is not Row row) return;
        var index = CurrentRows.IndexOf(row);
        var ctrl = (Keyboard.Modifiers & ModifierKeys.Control) != 0;
        var shift = (Keyboard.Modifiers & ModifierKeys.Shift) != 0;
        if (ctrl)
        {
            ToggleSelected(row.Item.Id);
            _anchorIndex = index;
            HistoryList.SelectedIndex = index;
            e.Handled = true;
        }
        else if (shift && _anchorIndex >= 0)
        {
            var from = Math.Min(_anchorIndex, index);
            var to = Math.Max(_anchorIndex, index);
            for (var i = from; i <= to; i++)
                _selected.Add(CurrentRows[i].Item.Id);
            HistoryList.SelectedIndex = index;
            RefreshList(keepSelection: true);
            e.Handled = true;
        }
        else
        {
            _anchorIndex = index;
        }
    }

    private void HistoryList_MouseDoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (_queueListMode || _queue is not null)
        {
            PasteNextInQueue(fromHook: false);
            return;
        }
        var invert = (Keyboard.Modifiers & ModifierKeys.Alt) != 0;
        ConfirmSelected(invert);
    }

    private void ToggleSelected(string id)
    {
        if (!_selected.Remove(id)) _selected.Add(id);
        RefreshList(keepSelection: true);
    }

    private void ToggleSelectedAtCursor()
    {
        if (HistoryList.SelectedItem is Row row)
        {
            _anchorIndex = HistoryList.SelectedIndex;
            ToggleSelected(row.Item.Id);
        }
    }

    private void UpdateActionBar()
    {
        var show = _selected.Count > 0 && !PanelOpen && !_queueListMode;
        ActionBar.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        if (!show) return;
        JoinBtn.Content =
            $"{_selected.Count}件をまとめて{(_settings.AutoPaste ? "貼る" : "コピー")}";
        var single = _selected.Count == 1
            ? _history.Find(_selected.First())
            : null;
        LinesBtn.Visibility = single is { IsImage: false }
            && single.Text.Contains('\n')
                ? Visibility.Visible : Visibility.Collapsed;
    }

    private void ClearSelBtn_Click(object sender, RoutedEventArgs e)
    {
        _selected.Clear();
        _anchorIndex = -1;
        RefreshList(keepSelection: true);
        SearchBox.Focus();
    }

    private void TogglePinAtCursor()
    {
        if (HistoryList.SelectedItem is not Row row) return;
        var pinned = _history.TogglePin(row.Item.Id);
        if (pinned is null) return;
        ScheduleSaveHistory();
        RefreshList(keepSelection: true);
        Flash(pinned.Value ? "定型文にピン留めしました" : "ピン留めを外しました");
    }

    private void DeleteAtCursor()
    {
        if (HistoryList.SelectedItem is not Row row) return;
        if (_queueListMode && _queue is not null)
        {
            if (_queue.RemoveItem(row.QueuePosition))
            {
                RefreshList();
                UpdateQueueUi();
                Flash("キューから外しました");
            }
            else
            {
                Flash("貼り済みは消せません");
            }
            return;
        }
        _undoRemoved = _history.RemoveWithIndex(row.Item.Id);
        _selected.Remove(row.Item.Id);
        ScheduleSaveHistory();
        RefreshList();
        Flash("削除しました（Ctrl+Zで戻せます）");
    }

    private void UndoRemoveOrQueue()
    {
        if (_undoRemoved is { } removed)
        {
            _history.Restore(removed.Item, removed.Index);
            _undoRemoved = null;
            ScheduleSaveHistory();
            RefreshList(keepSelection: true);
            Flash("元に戻しました");
        }
        else if (_queue is not null)
        {
            UndoQueue();
        }
    }

    // ---- 貼り付け ----
    private bool WriteClipboardText(string text)
    {
        try
        {
            System.Windows.Clipboard.SetText(text);
            _suppressSequence = NativeMethods.GetClipboardSequenceNumber();
            _hasSuppressSequence = true;
            return true;
        }
        catch (COMException)
        {
            return false;
        }
    }

    private bool WriteClipboardItem(HistoryItem item)
    {
        if (!item.IsImage) return WriteClipboardText(item.Text);
        var image = ThumbnailOf(item);
        // サムネイルは縮小版なので、貼り付け用に原寸で読み直す
        try
        {
            var base64 = item.ImageDataUrl?.Split(',', 2).ElementAtOrDefault(1);
            if (base64 is null) return false;
            var bitmap = new BitmapImage();
            bitmap.BeginInit();
            bitmap.CacheOption = BitmapCacheOption.OnLoad;
            bitmap.StreamSource = new MemoryStream(Convert.FromBase64String(base64));
            bitmap.EndInit();
            bitmap.Freeze();
            System.Windows.Clipboard.SetImage(bitmap);
            _suppressSequence = NativeMethods.GetClipboardSequenceNumber();
            _hasSuppressSequence = true;
            return true;
        }
        catch (Exception ex) when (ex is COMException or FormatException)
        {
            _ = image;
            return false;
        }
    }

    private string? CurrentClipboardText()
    {
        try
        {
            return System.Windows.Clipboard.ContainsText()
                ? System.Windows.Clipboard.GetText()
                : null;
        }
        catch (COMException)
        {
            return null;
        }
    }

    /// <summary>定型文マクロを展開する。キュー消費分はキューを進める。</summary>
    private string ExpandPinned(string text)
    {
        var info = MacroExpand.Inspect(text);
        if (!info.HasMacro) return text;
        var fifoTexts = _queue is null
            ? new List<string?>()
            : _queue.Items.Skip(_queue.Index)
                .Select(i => i.IsImage ? null : i.Text)
                .ToList();
        var result = MacroExpand.Expand(
            text, DateTime.Now,
            info.NeedsClipboard ? CurrentClipboardText() : null,
            fifoTexts);
        if (_queue is not null)
        {
            for (var i = 0; i < result.FifoConsumed; i++) _queue.Advance();
            if (_queue.Done) EndQueue(null);
            else UpdateQueueUi();
        }
        if (result.Warnings.Count > 0)
            Flash($"展開できないマクロがあります: {result.Warnings[0].MacroText}");
        return result.Text;
    }

    private void ConfirmSelected(bool invert)
    {
        if (HistoryList.SelectedItem is not Row row) return;
        var item = row.Item;
        var written = item.IsImage
            ? WriteClipboardItem(item)
            : WriteClipboardText(item.Pinned ? ExpandPinned(item.Text) : item.Text);
        if (!written)
        {
            Flash("クリップボードに置けなかった。もう一度試して");
            return;
        }
        if (item.IsImage)
            _history.AddImage(item.ImageDataUrl!, item.ImageWidth ?? 0,
                item.ImageHeight ?? 0, Now);
        else
            _history.Add(item.Text, Now);
        ScheduleSaveHistory();
        _settings.HintUseCount++;
        if (_settings.HintUseCount <= Hint.FirstHintUseLimit) SaveSettings();
        HideWindow();
        if (_settings.AutoPaste != invert) PasteAfterHide();
    }

    private void JoinBtn_Click(object sender, RoutedEventArgs e) =>
        JoinSelected(invert: (Keyboard.Modifiers & ModifierKeys.Alt) != 0);

    private void JoinSelected(bool invert)
    {
        var ordered = _history.Items
            .Where(i => _selected.Contains(i.Id))
            .Reverse()
            .ToList();
        var parts = ordered.Where(i => !i.IsImage)
            .Select(i => i.Pinned ? ExpandPinned(i.Text) : i.Text)
            .ToList();
        if (parts.Count == 0)
        {
            Flash("まとめられるテキストがありません（画像は除きます）");
            return;
        }
        if (!WriteClipboardText(string.Join("\n", parts)))
        {
            Flash("クリップボードに置けなかった。もう一度試して");
            return;
        }
        _selected.Clear();
        _anchorIndex = -1;
        HideWindow();
        if (_settings.AutoPaste != invert) PasteAfterHide();
    }

    private void PasteAfterHide()
    {
        var target = _previousWindow;
        Task.Run(async () =>
        {
            await Task.Delay(90);
            await Dispatcher.InvokeAsync(() =>
            {
                if (target != IntPtr.Zero)
                    NativeMethods.SetForegroundWindow(target);
                SendCtrlV();
            });
        });
    }

    private static void SendCtrlV()
    {
        var inputs = new[]
        {
            // Alt併用選択の直後はAltが押されたままのことがある。先に離す
            KeyInput((ushort)NativeMethods.VK_MENU, keyUp: true),
            KeyInput(NativeMethods.VK_CONTROL, keyUp: false),
            KeyInput((ushort)NativeMethods.VK_V, keyUp: false),
            KeyInput((ushort)NativeMethods.VK_V, keyUp: true),
            KeyInput(NativeMethods.VK_CONTROL, keyUp: true),
        };
        NativeMethods.SendInput((uint)inputs.Length, inputs,
            Marshal.SizeOf<NativeMethods.INPUT>());
    }

    private static NativeMethods.INPUT KeyInput(ushort vk, bool keyUp) => new()
    {
        type = NativeMethods.INPUT_KEYBOARD,
        ki = new NativeMethods.KEYBDINPUT
        {
            wVk = vk,
            dwFlags = keyUp ? NativeMethods.KEYEVENTF_KEYUP : 0,
        },
    };

    // ---- FIFO/LIFO ----
    private void FifoSelBtn_Click(object sender, RoutedEventArgs e) =>
        StartSelectedQueue(QueueMode.Fifo);

    private void LifoSelBtn_Click(object sender, RoutedEventArgs e) =>
        StartSelectedQueue(QueueMode.Lifo);

    private void LinesBtn_Click(object sender, RoutedEventArgs e)
    {
        var single = _selected.Count == 1
            ? _history.Find(_selected.First())
            : null;
        if (single is null || single.IsImage) return;
        var queue = FifoQueue.FromLines(single, QueueMode.Fifo);
        if (queue.Items.Count == 0) return;
        BeginQueue(queue, $"1行ずつ貼ります: {queue.Items.Count}行");
    }

    private void StartSelectedQueue(QueueMode mode)
    {
        var queue = FifoQueue.Start(_history.Items, _selected, mode);
        if (queue.Items.Count == 0) return;
        BeginQueue(queue,
            $"{mode.Label()}開始: {queue.Items.Count}件を順に貼ります（Ctrl+Vで1件ずつ、Escで終了）");
    }

    private void StartCollectQueue(QueueMode mode)
    {
        BeginQueue(FifoQueue.Empty(mode),
            $"{mode.Label()}開始: コピーするとキューに集まります");
        HideWindow();
    }

    private void BeginQueue(FifoQueue queue, string message)
    {
        _queue = queue;
        _queueListMode = false;
        _selected.Clear();
        _anchorIndex = -1;
        if (_hook is not null) _hook.QueueActive = true;
        UpdateQueueUi();
        RefreshList();
        Flash(message);
    }

    private void EndQueue(string? message)
    {
        _queue = null;
        _queueListMode = false;
        if (_hook is not null) _hook.QueueActive = false;
        _indicator.HideQueue();
        UpdateTray();
        RefreshList(keepSelection: true);
        if (message is not null) Flash(message);
    }

    private void UpdateQueueUi(bool refreshList = true)
    {
        if (_queue is null)
        {
            QueueBar.Visibility = Visibility.Collapsed;
            _indicator.HideQueue();
            UpdateTray();
            return;
        }
        var next = _queue.Current is { } current
            ? FifoQueue.Preview(current)
            : "コピーすると集まります";
        var text = $"{_queue.Mode.Label()} 残り{_queue.Remaining}件 · 次 {next}";
        QueueLabel.Text = text;
        QueueBar.Visibility = PanelOpen ? Visibility.Collapsed : Visibility.Visible;
        QueuePasteBtn.IsEnabled = _queue.Current is not null;
        QueueUndoBtn.IsEnabled = _queue.Index > 0;
        QueueJoinBtn.IsEnabled = _queue.Remaining >= 2;
        QueueToggleBtn.Content = _queueListMode ? "履歴を見る" : "キューを見る";
        if (!IsVisible)
            _indicator.ShowQueue($"{text} · Ctrl+Vで貼る · Escで終了");
        else
            _indicator.HideQueue();
        UpdateTray();
        if (refreshList && _queueListMode) RefreshList();
    }

    private void PasteNextInQueue(bool fromHook)
    {
        if (_queue?.Current is not { } item)
        {
            if (!fromHook) Flash("キューは空です。コピーすると集まります");
            return;
        }
        // 連打でも同じ1件を二度貼らないよう先に進め、失敗時だけ戻す
        _queue.Advance();
        var written = item.IsImage
            ? WriteClipboardItem(item)
            : WriteClipboardText(item.Pinned ? ExpandPinned(item.Text) : item.Text);
        if (!written)
        {
            _queue.Undo();
            Flash("クリップボードに置けなかった。もう一度試して");
            return;
        }
        var done = _queue.Done;
        if (fromHook)
        {
            SendCtrlV();
            if (done) EndQueue(null);
            else UpdateQueueUi();
        }
        else
        {
            if (done)
            {
                _queue = null;
                _queueListMode = false;
                if (_hook is not null) _hook.QueueActive = false;
                _indicator.HideQueue();
                UpdateTray();
            }
            HideWindow();
            PasteAfterHide();
            if (!done) UpdateQueueUi();
        }
    }

    private void UndoQueue()
    {
        if (_queue is null || _queue.Index == 0) return;
        _queue.Undo();
        UpdateQueueUi();
        RefreshList(keepSelection: true);
        Flash("1件戻しました");
    }

    private void MoveQueueItem(int delta)
    {
        if (_queue is null || HistoryList.SelectedItem is not Row row) return;
        var from = row.QueuePosition;
        var to = from + delta;
        if (_queue.MoveItem(from, to))
        {
            RefreshList();
            HistoryList.SelectedIndex = to;
            UpdateQueueUi(refreshList: false);
        }
    }

    private void QueuePasteBtn_Click(object sender, RoutedEventArgs e) =>
        PasteNextInQueue(fromHook: false);

    private void QueueUndoBtn_Click(object sender, RoutedEventArgs e) => UndoQueue();

    private void QueueJoinBtn_Click(object sender, RoutedEventArgs e)
    {
        if (_queue is null) return;
        var joined = _queue.JoinRemaining();
        if (joined.Count == 0)
        {
            Flash("連結できるテキストが残っていません");
            return;
        }
        if (!WriteClipboardText(joined.Text))
        {
            Flash("クリップボードに置けなかった。もう一度試して");
            return;
        }
        EndQueue(null);
        HideWindow();
        PasteAfterHide();
    }

    private void QueueToggleBtn_Click(object sender, RoutedEventArgs e)
    {
        _queueListMode = !_queueListMode;
        RefreshList();
        SearchBox.Focus();
    }

    private void QueueStopBtn_Click(object sender, RoutedEventArgs e) =>
        EndQueue("キューを終了しました");

    // ---- 定型文エディタ ----
    private void NewSnippetBtn_Click(object sender, RoutedEventArgs e) =>
        OpenEditor(null);

    private void OpenEditor(HistoryItem? item)
    {
        _editingId = item?.Id;
        _editorWarnedDiscard = false;
        EditorTitle.Text = item is null ? "定型文を追加" : "定型文を編集";
        EditorGroupBox.ItemsSource = Templates.Groups(_history.Items);
        EditorGroupBox.Text = item?.Group ?? "";
        EditorNoteBox.Text = item?.Note ?? "";
        EditorBodyBox.Text = item?.Text ?? "";
        EditorDeleteBtn.Visibility = item is null
            ? Visibility.Collapsed : Visibility.Visible;
        EditorStatus.Text = "";
        _editorOriginal = EditorSnapshot();
        SettingsPanel.Visibility = Visibility.Collapsed;
        EditorPanel.Visibility = Visibility.Visible;
        RefreshList(keepSelection: true);
        EditorBodyBox.Focus();
        EditorBodyBox.CaretIndex = EditorBodyBox.Text.Length;
    }

    private string EditorSnapshot() =>
        string.Join("\0", EditorGroupBox.Text, EditorNoteBox.Text, EditorBodyBox.Text);

    private void CloseEditor()
    {
        EditorPanel.Visibility = Visibility.Collapsed;
        _editingId = null;
        RefreshList(keepSelection: true);
        SearchBox.Focus();
    }

    private void SaveEditor()
    {
        var draft = new SnippetDraft(
            EditorGroupBox.Text, EditorNoteBox.Text, EditorBodyBox.Text);
        if (string.IsNullOrWhiteSpace(draft.Text))
        {
            EditorStatus.Text = "本文が空です";
            return;
        }
        var items = _editingId is null
            ? Templates.Create(_history.Items, draft, Now)
            : Templates.Update(_history.Items, _editingId, draft);
        _history.ReplaceAll(items);
        ScheduleSaveHistory();
        CloseEditor();
        Flash("定型文を保存しました");
    }

    private void CancelEditor()
    {
        if (EditorSnapshot() != _editorOriginal && !_editorWarnedDiscard)
        {
            _editorWarnedDiscard = true;
            EditorStatus.Text = "未保存の変更があります。もう一度Escで破棄します";
            return;
        }
        CloseEditor();
    }

    private void EditorSaveBtn_Click(object sender, RoutedEventArgs e) => SaveEditor();

    private void EditorCancelBtn_Click(object sender, RoutedEventArgs e) =>
        CancelEditor();

    private void EditorDeleteBtn_Click(object sender, RoutedEventArgs e)
    {
        if (_editingId is null) return;
        _undoRemoved = _history.RemoveWithIndex(_editingId);
        ScheduleSaveHistory();
        CloseEditor();
        Flash("削除しました（Ctrl+Zで戻せます）");
    }

    // ---- 設定 ----
    private void SettingsBtn_Click(object sender, RoutedEventArgs e)
    {
        if (SettingsOpen) CloseSettings(save: false);
        else OpenSettings();
    }

    private void OpenSettings()
    {
        EditorPanel.Visibility = Visibility.Collapsed;
        SyncSettingsControls();
        SettingsPanel.Visibility = Visibility.Visible;
        RefreshList(keepSelection: true);
    }

    private void SyncSettingsControls()
    {
        PausedCheck.IsChecked = _settings.Paused;
        AutoPasteCheck.IsChecked = _settings.AutoPaste;
        DoubleCtrlCheck.IsChecked = _settings.Hotkeys.DoubleCtrlEnabled;
        DoubleCtrlIntervalBox.Text = _settings.Hotkeys.DoubleCtrlIntervalMs.ToString();
        AutostartCheck.IsChecked = Autostart.IsEnabled();
        foreach (ComboBoxItem item in DisplayPositionCombo.Items)
        {
            if ((string)item.Tag == _settings.DisplayPosition.ToString())
                DisplayPositionCombo.SelectedItem = item;
        }
        SummonHotkeyBtn.Content = Hotkey.DisplayLabel(_settings.Hotkeys.Summon);
        FifoHotkeyBtn.Content = Hotkey.DisplayLabel(_settings.Hotkeys.Fifo);
        LifoHotkeyBtn.Content = Hotkey.DisplayLabel(_settings.Hotkeys.Lifo);
        HotkeyError.Text = "";
        PatternPlainRadio.IsChecked = _settings.PatternMode == PatternMode.Plain;
        PatternRegexRadio.IsChecked = _settings.PatternMode == PatternMode.Regex;
        ExcludePatternsBox.Text = _settings.ExcludePatterns;
        AppExcludeBox.Text = _settings.AppExcludeRulesText;
        ExcludeWarning.Text = "";
        SettingsStatus.Text = "";
    }

    private void CloseSettings(bool save)
    {
        if (save && !ApplySettings()) return; // エラー時は開いたまま
        _capturingPurpose = null;
        SettingsPanel.Visibility = Visibility.Collapsed;
        RefreshList(keepSelection: true);
        SearchBox.Focus();
    }

    private bool ApplySettings()
    {
        var interval = double.TryParse(DoubleCtrlIntervalBox.Text, out var parsed)
            ? Hotkey.ClampDoubleCtrlInterval(parsed)
            : Hotkey.DoubleCtrlIntervalDefault;
        var position = DisplayPositionCombo.SelectedItem is ComboBoxItem { Tag: string tag }
            && Enum.TryParse<DisplayPositionMode>(tag, out var mode)
                ? mode
                : DisplayPositionMode.Cursor;
        var patternMode = PatternRegexRadio.IsChecked == true
            ? PatternMode.Regex
            : PatternMode.Plain;

        // 除外パターンの警告（保存は止めない。壊れた行は無視される）
        var patternLines = ExcludePatternsBox.Text.Split('\n')
            .Select(l => l.TrimEnd('\r')).ToList();
        var invalid = Exclude.InvalidPatterns(patternLines, patternMode)
            .Concat(AppExclude.InvalidRules(
                    AppExclude.ParseRulesText(AppExcludeBox.Text), patternMode)
                .Select(r => r.Pattern))
            .ToList();
        ExcludeWarning.Text = invalid.Count == 0
            ? ""
            : $"正規表現として読めない行があります（無視されます）: {string.Join(", ", invalid)}";

        _settings.Paused = PausedCheck.IsChecked == true;
        _settings.AutoPaste = AutoPasteCheck.IsChecked == true;
        _settings.DisplayPosition = position;
        _settings.PatternMode = patternMode;
        _settings.ExcludePatterns = ExcludePatternsBox.Text;
        _settings.AppExcludeRulesText = AppExcludeBox.Text;
        _settings.Hotkeys = _settings.Hotkeys with
        {
            DoubleCtrlEnabled = DoubleCtrlCheck.IsChecked == true,
            DoubleCtrlIntervalMs = interval,
        };
        if (_hook is not null)
        {
            _hook.DoubleCtrlEnabled = _settings.Hotkeys.DoubleCtrlEnabled;
            _hook.DoubleCtrlIntervalMs = interval;
        }
        if (AutostartCheck.IsChecked == true != Autostart.IsEnabled())
            Autostart.Set(AutostartCheck.IsChecked == true);
        SaveSettings();
        UpdateTray();
        Flash("設定を保存しました");
        return true;
    }

    private void SettingsSaveBtn_Click(object sender, RoutedEventArgs e) =>
        CloseSettings(save: true);

    private void SettingsCloseBtn_Click(object sender, RoutedEventArgs e) =>
        CloseSettings(save: false);

    private void HotkeyBtn_Click(object sender, RoutedEventArgs e)
    {
        if (sender is not Button { Tag: string tag }
            || !Enum.TryParse<HotkeyPurpose>(tag, out var purpose))
            return;
        _capturingPurpose = purpose;
        HotkeyError.Text = $"{purpose.Label()}キー: 組み合わせを押してください（Escで取消）";
        ((Button)sender).Content = "入力待ち…";
        ((Button)sender).Focus();
    }

    private void CaptureHotkeyKey(
        HotkeyPurpose purpose, uint vk, bool ctrl, bool alt, bool shift, bool meta)
    {
        var code = Hotkey.VkToCode(vk);
        if (code is null)
        {
            HotkeyError.Text = "そのキーは使えません";
            return;
        }
        var others = Hotkey.AllPurposes
            .Select(p => (p, _settings.Hotkeys.For(p)))
            .ToList();
        switch (Hotkey.FromKeyEvent(purpose, code, ctrl, alt, shift, meta, others))
        {
            case HotkeyCaptureResult.Pending:
                return;
            case HotkeyCaptureResult.Cancel:
                _capturingPurpose = null;
                SyncSettingsControls();
                return;
            case HotkeyCaptureResult.Invalid invalid:
                HotkeyError.Text = invalid.Reason;
                return;
            case HotkeyCaptureResult.Captured captured:
                _capturingPurpose = null;
                if (purpose == HotkeyPurpose.Summon
                    && captured.Combo != _settings.Hotkeys.Summon)
                {
                    // 競合時は旧キー保持＋エラー表示
                    var hwnd = new WindowInteropHelper(this).Handle;
                    NativeMethods.UnregisterHotKey(hwnd, HotkeyId);
                    if (!RegisterSummonHotkey(captured.Combo))
                    {
                        RegisterSummonHotkey(_settings.Hotkeys.Summon);
                        SyncSettingsControls();
                        HotkeyError.Text =
                            $"{Hotkey.DisplayLabel(captured.Combo)} は他のアプリと競合するため登録できませんでした。旧キーを保持します";
                        return;
                    }
                }
                _settings.Hotkeys = _settings.Hotkeys.With(purpose, captured.Combo);
                SaveSettings();
                SyncSettingsControls();
                Flash($"{purpose.Label()}キーを {Hotkey.DisplayLabel(captured.Combo)} にしました");
                return;
        }
    }

    // ---- データ入出力 ----
    private void CsvImportBtn_Click(object sender, RoutedEventArgs e)
    {
        var dialog = new OpenFileDialog
        {
            Filter = "CSVファイル (*.csv)|*.csv|すべてのファイル (*.*)|*.*",
            Title = "定型文CSVを取り込む",
        };
        if (dialog.ShowDialog(this) != true) return;
        try
        {
            var text = Templates.DecodeCsvBytes(File.ReadAllBytes(dialog.FileName));
            var parsed = Templates.ParseCsv(text);
            var result = Templates.Import(_history.Items, parsed.Rows, Now);
            _history.ReplaceAll(result.Items);
            ScheduleSaveHistory();
            SettingsStatus.Text =
                $"CSV取り込み: 追加{result.Added}件・更新{result.Updated}件・本文なしで飛ばした{parsed.Skipped}件";
            RefreshList(keepSelection: true);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            SettingsStatus.Text = $"読み込めませんでした: {ex.Message}";
        }
    }

    private void CsvExportBtn_Click(object sender, RoutedEventArgs e)
    {
        var dialog = new SaveFileDialog
        {
            Filter = "CSVファイル (*.csv)|*.csv",
            FileName = "pita-templates.csv",
            Title = "定型文CSVを書き出す",
        };
        if (dialog.ShowDialog(this) != true) return;
        try
        {
            File.WriteAllBytes(dialog.FileName, Templates.ToCsvBytes(_history.Items));
            SettingsStatus.Text = "CSVを書き出しました（BOM付きUTF-8）";
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            SettingsStatus.Text = $"書き出せませんでした: {ex.Message}";
        }
    }

    private void BackupExportBtn_Click(object sender, RoutedEventArgs e)
    {
        var passphrase = PassphraseBox.Password;
        var dialog = new SaveFileDialog
        {
            Filter = "JSONファイル (*.json)|*.json",
            FileName = "pita-backup.json",
            Title = passphrase.Length > 0
                ? "暗号化バックアップを書き出す"
                : "平文バックアップを書き出す",
        };
        if (dialog.ShowDialog(this) != true) return;
        try
        {
            var text = passphrase.Length > 0
                ? Backup.Encrypt(_history.Items, passphrase, Now)
                : Backup.ExportJson(_history.Items, Now);
            File.WriteAllText(dialog.FileName, text);
            SettingsStatus.Text = passphrase.Length > 0
                ? "暗号化バックアップを書き出しました"
                : "平文バックアップを書き出しました（中身が見えるので扱いに注意）";
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            SettingsStatus.Text = $"書き出せませんでした: {ex.Message}";
        }
    }

    private void BackupImportBtn_Click(object sender, RoutedEventArgs e)
    {
        var dialog = new OpenFileDialog
        {
            Filter = "JSONファイル (*.json)|*.json|すべてのファイル (*.*)|*.*",
            Title = "バックアップを読み込む（既存へ統合）",
        };
        if (dialog.ShowDialog(this) != true) return;
        try
        {
            var text = File.ReadAllText(dialog.FileName);
            var backup = Backup.IsEncrypted(text)
                ? Backup.Decrypt(text, PassphraseBox.Password)
                : Backup.Parse(text);
            var before = _history.Count;
            _history.ReplaceAll(Backup.Merge(_history.Items, backup.Items));
            ScheduleSaveHistory();
            SettingsStatus.Text =
                $"バックアップを統合しました: {before}件 → {_history.Count}件";
            RefreshList(keepSelection: true);
        }
        catch (Exception ex) when (
            ex is IOException or UnauthorizedAccessException
                or InvalidDataException or ArgumentException)
        {
            SettingsStatus.Text = ex.Message;
        }
    }

    private void ClearHistoryBtn_Click(object sender, RoutedEventArgs e)
    {
        var answer = MessageBox.Show(this,
            "履歴と定型文を全部消します。戻せません。よろしいですか？",
            "pita", MessageBoxButton.OKCancel, MessageBoxImage.Warning);
        if (answer != MessageBoxResult.OK) return;
        _history.Clear();
        _selected.Clear();
        _undoRemoved = null;
        SaveHistoryNow();
        SettingsStatus.Text = "履歴を全部消しました";
        RefreshList();
    }

    /// <summary>--seed 用のサンプル投入（見た目確認用）。</summary>
    public void SeedSamples()
    {
        string[] samples =
        [
            "兵庫県明石市",
            "会議は明日10時から、資料は共有フォルダに入れてあります",
            "https://github.com/ksshmyr/pita",
            "dotnet build -c Release",
            "在庫確認の件、棚卸しは金曜日に実施します",
            "1行目\n2行目\n3行目",
        ];
        var now = Now;
        foreach (var (text, i) in samples.Select((t, i) => (t, i)))
            _history.Add(text, now - (samples.Length - i) * 60_000);
        _history.ReplaceAll(Templates.Create(
            _history.Items,
            new SnippetDraft("連絡", "挨拶", "お疲れさまです。{{date}} の件、確認しました。"),
            now));
        SaveHistoryNow();
        RefreshList();
    }
}

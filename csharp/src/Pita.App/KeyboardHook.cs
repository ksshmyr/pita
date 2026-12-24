using System.Runtime.InteropServices;

namespace Pita.App;

/// <summary>
/// WH_KEYBOARD_LL フック。役割は2つだけ:
/// 1. Ctrl2回押し検知（設定で無効化・間隔変更可）
/// 2. FIFO/LIFOモード中だけ Ctrl+V / Ctrl+Shift+Z / Esc を横取りする
///    （モード外では一切干渉しない。合成入力と pita 自身が前面のときは素通し）
///
/// 注意: これはキーロガーと同じAPI。社内確認ではこの点を隠さず説明する。
/// </summary>
internal sealed class KeyboardHook : IDisposable
{
    private readonly NativeMethods.LowLevelKeyboardProc _proc;
    private IntPtr _hook;
    private bool _ctrlDown;
    private bool _shiftDown;
    private bool _vDown;
    private bool _zDown;
    private bool _escDown;
    private long _lastCtrlDownAt;
    private bool _otherKeySince;

    public bool DoubleCtrlEnabled { get; set; } = true;
    public int DoubleCtrlIntervalMs { get; set; } = 400;

    private bool _queueActive;

    /// <summary>FIFO/LIFOモード中か。true の間だけ横取りする。</summary>
    public bool QueueActive
    {
        get => _queueActive;
        set
        {
            _queueActive = value;
            if (!value) _vDown = _zDown = _escDown = false;
        }
    }

    /// <summary>pita 自身のウィンドウが前面なら横取りしない（編集中の入力を守る）。</summary>
    public Func<bool>? IsOwnWindowForeground { get; set; }

    public event Action? DoubleCtrl;
    /// <summary>横取りした Ctrl+V（キューの次を貼る）。</summary>
    public event Action? QueuePaste;
    /// <summary>横取りした Ctrl+Shift+Z（1件戻す）。</summary>
    public event Action? QueueUndo;
    /// <summary>横取りした Esc（キュー終了）。</summary>
    public event Action? QueueEscape;

    public KeyboardHook()
    {
        _proc = HookProc;
        _hook = NativeMethods.SetWindowsHookExW(
            NativeMethods.WH_KEYBOARD_LL, _proc,
            NativeMethods.GetModuleHandleW(null), 0);
        // 失敗しても落とさない（呼び出しキーで代替できる）
    }

    public bool IsInstalled => _hook != IntPtr.Zero;

    private IntPtr HookProc(int nCode, IntPtr wParam, IntPtr lParam)
    {
        if (nCode >= 0)
        {
            var info = Marshal.PtrToStructure<NativeMethods.KBDLLHOOKSTRUCT>(lParam);
            var injected = (info.flags & NativeMethods.LLKHF_INJECTED) != 0;
            if (!injected)
            {
                var msg = wParam.ToInt32();
                var keyDown = msg is NativeMethods.WM_KEYDOWN
                    or NativeMethods.WM_SYSKEYDOWN;
                var keyUp = msg is NativeMethods.WM_KEYUP
                    or NativeMethods.WM_SYSKEYUP;
                var isCtrl = info.vkCode is NativeMethods.VK_LCONTROL
                    or NativeMethods.VK_RCONTROL;
                var isShift = info.vkCode is 0xA0 or 0xA1; // VK_LSHIFT / VK_RSHIFT

                if (isShift)
                {
                    if (keyDown) _shiftDown = true;
                    if (keyUp) _shiftDown = false;
                }
                if (keyUp)
                {
                    if (info.vkCode == NativeMethods.VK_V) _vDown = false;
                    if (info.vkCode == NativeMethods.VK_Z) _zDown = false;
                    if (info.vkCode == NativeMethods.VK_ESCAPE) _escDown = false;
                }

                // FIFO/LIFO横取り（モード中だけ・自窓前面では素通し）
                if (QueueActive && keyDown && !(IsOwnWindowForeground?.Invoke() ?? false))
                {
                    if (_ctrlDown && !_shiftDown && info.vkCode == NativeMethods.VK_V)
                    {
                        // 押しっぱなしのリピートでは進めない（1回の押下で1件）
                        if (!_vDown)
                        {
                            _vDown = true;
                            _otherKeySince = true;
                            QueuePaste?.Invoke();
                        }
                        return 1; // 元の Ctrl+V は届けない
                    }
                    if (_ctrlDown && _shiftDown && info.vkCode == NativeMethods.VK_Z)
                    {
                        if (!_zDown)
                        {
                            _zDown = true;
                            QueueUndo?.Invoke();
                        }
                        return 1;
                    }
                    if (!_ctrlDown && info.vkCode == NativeMethods.VK_ESCAPE)
                    {
                        if (!_escDown)
                        {
                            _escDown = true;
                            QueueEscape?.Invoke();
                        }
                        return 1;
                    }
                }

                if (isCtrl && keyDown)
                {
                    if (!_ctrlDown)
                    {
                        _ctrlDown = true;
                        var now = Environment.TickCount64;
                        if (DoubleCtrlEnabled
                            && !_otherKeySince
                            && now - _lastCtrlDownAt <= DoubleCtrlIntervalMs
                            && _lastCtrlDownAt != 0)
                        {
                            _lastCtrlDownAt = 0;
                            DoubleCtrl?.Invoke();
                        }
                        else
                        {
                            _lastCtrlDownAt = now;
                        }
                        _otherKeySince = false;
                    }
                }
                else if (isCtrl && keyUp)
                {
                    _ctrlDown = false;
                }
                else if (keyDown)
                {
                    _otherKeySince = true;
                }
            }
        }
        return NativeMethods.CallNextHookEx(_hook, nCode, wParam, lParam);
    }

    public void Dispose()
    {
        if (_hook != IntPtr.Zero)
        {
            NativeMethods.UnhookWindowsHookEx(_hook);
            _hook = IntPtr.Zero;
        }
    }
}

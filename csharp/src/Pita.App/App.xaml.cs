using System.Threading;
using System.Windows;
using Pita.Core;

namespace Pita.App;

public partial class App : System.Windows.Application
{
    private Mutex? _mutex;

    protected override void OnStartup(StartupEventArgs e)
    {
        // CLI起動（pita --json list 等）はGUIを出さずに実行して終了する。
        // 単一インスタンスのMutexは取らない（常駐GUIと併用できる）。
        if (Cli.IsCliInvocation(e.Args))
        {
            var exitCode = CliRunner.Run(e.Args);
            Shutdown(exitCode);
            return;
        }

        // 単一インスタンス
        _mutex = new Mutex(
            initiallyOwned: true, "pita-csharp-single-instance", out var createdNew);
        if (!createdNew)
        {
            Shutdown();
            return;
        }

        base.OnStartup(e);
        var window = new MainWindow();
        MainWindow = window;

        if (e.Args.Contains("--seed"))
            window.SeedSamples();

        // --autostart のときはトレイ常駐だけ。通常起動は表示する
        if (!e.Args.Contains("--autostart"))
            window.ShowWindow();
        else
            window.Show(); // HWND 生成のため一度出してすぐ隠す
        if (e.Args.Contains("--autostart"))
            window.Hide();
    }
}

# pita C#版（WPF）社内版

社内版として、グループがクローンして読める・ビルドできる形。
検討の経緯は `../docs/csharp-port.md`。2026-12-24に
プロトタイプから実用範囲へ拡張した（native版との差分を優先度順に実装）。

**注意**: C#化はセキュリティ対策ではない。キーボードフック＋
クリップボード監視という挙動は言語で変わらない。社内配布の前に
情報システム部門への事前確認が前提（使用APIは
`src/Pita.App/NativeMethods.cs` に全部並べてある）。

## 入っているもの

- .NET 10 WPF、420×560、墨色と生成り・高密度UI、ライト/ダークOS追従
- 履歴（テキスト10,000件・画像20件、表示25件、タイプ検索NFKC・AND、
  新しい順/よく使う順/定型文のTab切替、Alt+キー1キー選択）
  - Enter: 貼る（自動貼り付け設定、Alt/Shift併用で逆転）
  - Esc: 検索クリア → 選択解除 → キュー終了 → 閉じる
  - Ctrl+P ピン留め、F2編集、Ctrl+N新規定型文、Delete削除＋Ctrl+Z復元
  - IME変換中はキーを横取りしない
- まとめ貼り（Ctrl+クリック/Shift+クリック/Ctrl+Space選択→
  コピーした順に改行連結、画像は除く）
- FIFO/LIFO（クリボー式）
  - 選択から開始 / 1行ずつ / Ctrl+Shift+F・Lで収集開始
  - モード中のコピーは履歴に残さずキューだけに残す
  - モード中だけ Ctrl+V / Ctrl+Shift+Z / Esc を横取り
    （合成入力とpita編集中は素通し、リピートでは進めない）
  - キュー表示小窓、キュー編集（削除・Ctrl+↑↓並び替え・連結・1件戻す）
- 定型文（グループ・メモ検索、エディタ、CSV入出力
  UTF-8/Shift_JIS・BOM付き書き出し、マクロ
  `{{date}} {{time}} {{datetime}} {{clipboard}} {{fifo}} {{fifo:rest}}`）
- 画像履歴（PNG data URLで保存、サムネイル・寸法表示、「画像」で検索可）
- 除外3層: secret形式（内容を読む前に除外）＋アプリ/ウィンドウ単位＋
  文字列（トークン形式・パスワードらしき文字列・6桁コード等）。
  ユーザーパターンは平文部分一致/正規表現。監視の一時停止 Ctrl+Shift+X
- 呼び出し: Ctrl2回押し（有効/無効・間隔150〜1000ms）と
  呼び出し/FIFO/LIFOキーのキャプチャ変更（既定 Ctrl+Shift+V/F/L、
  重複・内部予約・OS競合時は旧キー保持＋エラー表示）
- 設定画面（Ctrl+,）: 一時停止・自動貼り付け・表示位置3択
  （カーソル近く/画面中央/前回位置）・除外・ホットキー・
  CSV/バックアップ入出力・履歴全消去・自動起動（既定オフのオプトイン）
- バックアップ: 平文JSON / パスフレーズ付きAES-256-GCM+PBKDF2
  （native/Tauri版と形式互換）。読み込みは上書きせず統合
- トレイ常駐（開く/一時停止/FIFO・LIFO開始/設定/終了、×はトレイへ）
- 保存: `%APPDATA%\pita-csharp\history.dpapi`（DPAPI暗号化、原子置換、
  容量ガード）と `settings.json`（native版と同じ形、未知キー保持）
  - native版とは保存先を分けている（既存履歴を壊さないため）
- CLI: `pita [--json] [--data <path>] <コマンド>`
  （list/search/get/add/delete/clear、templates、fifo/lifo、
  pause/resume、autostart、status。仕様は `../docs/cli.md`。
  secret除外は `--force` でも迂回できない）
  - 常駐GUIはCLIの変更を1秒間隔で取り込む（未保存変更があれば統合）
- 単一インスタンス、専用アイコン（exe/ウィンドウ/トレイ）

## native版との意図的な差分

- 自動更新なし（社内プロファイル: 通信ゼロ。CLIの `update check` 等は
  未対応を返す）。更新は配布責任者が版を固定して告知する運用
- 自動起動は既定オフ・明示オプトイン（native版は既定オン）
- 保存先が `%APPDATA%\pita-csharp\`（native版は `com.ksshmyr.pita`）
- GUI-CLI同期はファイル更新時刻＋統合方式
  （native版の世代番号サイドカー＋三方マージほど厳密ではない。
  同時編集で削除が復活する場合がある）
- インストーラーなし（フォルダ配布前提）

## ビルド

必要なもの: .NET 10 SDK（無料）だけ。Visual Studio は必須ではない
（VS Code + C# Dev Kit でも可。Community版は企業利用のライセンス条件に注意）。

```powershell
git clone <このリポジトリ>
cd pita\csharp
dotnet build -c Release
dotnet run --project src\Pita.App -c Release
```

見た目確認用にサンプルを入れて起動:

```powershell
dotnet run --project src\Pita.App -c Release -- --seed
```

常駐だけ起動（表示しない）:

```powershell
pita.exe --autostart
```

CLI:

```powershell
pita.exe --json search 会議
pita.exe --json add "明日の定例は10時から"
pita.exe fifo start
```

テスト:

```powershell
dotnet test tests\Pita.Core.Tests
```

## 配布形態の実測

| 形態 | サイズ | 前提 |
|---|---:|---|
| framework-dependent フォルダ | 約532KB（2026-12-24実測） | .NET 10 Desktop Runtime が入っているPC |
| self-contained フォルダ | 約173MB（2026-12-22プロトタイプ時点） | 前提なし |

```powershell
# framework-dependent
dotnet publish src\Pita.App -c Release -r win-x64 --self-contained false -o publish\framework-dependent
# self-contained
dotnet publish src\Pita.App -c Release -r win-x64 --self-contained true -o publish\self-contained
```

single-file圧縮は使わない（自己展開構造がセキュリティソフトの
ヒューリスティクスで不利になり得るため。フォルダ形態が可視で扱いやすい）。

## 構成

```
csharp/
  global.json          SDK版固定（10.0系）
  nuget.config         復元先を nuget.org のみに固定
  Pita.slnx
  src/Pita.Core/       純粋ロジック（履歴・FIFO・定型文・マクロ・ホットキー・
                       除外・設定・バックアップ・CLI）。Windows APIに触らない
  src/Pita.App/        WPFシェル＋P/Invoke（監視・フック・トレイ・DPAPI保存・CLI入口）
  tests/Pita.Core.Tests/  xUnit
```

NuGet依存は `System.Security.Cryptography.ProtectedData` 1つだけ
（Shift_JISは .NET 10 標準のCodePagesプロバイダで足りる）。
トレイは WinForms 標準の NotifyIcon を併用し、外部ライブラリを増やしていない。

## 未検証（Windows実機で確認すること）

このVMにはWineが無く、WPFの画面描画・実機挙動は未検証。
ビルド（警告0）とコアロジックのテストで確認できる範囲まで。

- 起動・表示・IME（Microsoft IME / Google日本語入力で変換・確定Enter・Esc取消）
- Ctrl2回押しフック、ホットキー登録競合、フォーカス復帰＋自動貼り付け
- FIFO/LIFOのCtrl+V横取り、キュー小窓、収集中コピー
- クリップボード監視と secret形式除外（パスワードマネージャからコピーして残らないこと）
- 画像履歴の取り込み・貼り付け、アプリ別除外のコピー元取得
- トレイ操作、DPAPI保存と再起動後の履歴復元、CLIコンソール出力
- 設定画面・定型文エディタの見た目とIME、ダークモード表示
- 社内セキュリティソフト（EDR）の反応 ※情シス確認のうえで
- 起動時間・アイドルメモリ

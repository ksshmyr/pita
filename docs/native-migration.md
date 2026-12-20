# pita ネイティブ化の検討

作成: 2026-12-20。確認日は各出典に共通して 2026-12-20。
前提: Windows専用、常駐トレイ＋グローバルホットキーでポップアップ、25件リスト、検索ボックスで日本語IME入力、キーボード操作中心。現行はTauri製、CI artifact約16.7MB、ユニット366件・E2E76件合格。

## 結論

**今すぐ全面ネイティブ化はしない。先にWindows実機で現行版を計測し、不満が数値で確定してから判断する。**

理由は3つ。

1. 日常操作（呼び出し→検索→選択→貼り付け）は既に1〜3ms級で、ネイティブ化で改善するのは冷間起動と常駐メモリだけ。その2つは実機未計測で、解くべき問題の大きさが未確定（`docs/performance.md`）。
2. 移行コストはどの路線でも23〜60人日（約5〜12週）。未計測の不満に投じるには大きい。
3. 競合調査でも、軽さはstar・ダウンロードの必要条件に近いが十分条件ではない。最軽量級のDittoは7,687 starsで、重いCopyQ（12,841）とモダンUIのEcoPaste（7,749）に並ばれる／抜かれる。機能・UI・無料/OSS・発見されやすさが同等以上に効く。

やる場合の本命は目的で分かれる。

- **軽さ・IME・アクセシビリティの正しさ最優先: Win32直（windows-rs）＋標準コントロール**（検索欄EDIT、リストowner-draw ListView）。ただし工数40〜60人日で最大。
- **開発速度と見た目の作り込み優先: Slint**。常駐メモリ7〜14MB級、AccessKit対応。ライセンス帰属表示とIME変換中表示の実機確認が条件。
- **IME・テキスト編集の確実さ優先: C# WPF**。工数23〜37人日で最少級。代償は配布サイズ（自己完結型でインストーラ約43〜56MB）と常駐メモリ約61.5MB級。

不採用: iced（安定版にアクセシビリティが無い）、WinUI 3（配布約80MB級、トレイ・ホットキーの摩擦、Microsoft自身がUWPより遅く重いと認めている）、Delphi（技術的には優秀だが有料ライセンスと全面書き換え）、Avalonia（Windows専用では利点が消え、アイドルメモリもWPFより重い）、Lazarus（IME/a11yの実績情報が薄い）。eguiは次点（IME候補確定キーの既知問題、GPU描画でメモリが膨らみやすい）。

## 候補比較（実例ベース、条件が違うため参考値）

| 候補 | 配布サイズ実例 | メモリ実例 | IME | a11y | 移行工数 |
|---|---|---|---|---|---|
| Slint | hello 7.8MB | private 7.3MB、ソフトウェア描画PSS 13.5MiB | 変換中表示が豆腐だった実測あり、現行版要確認 | AccessKit対応 | Rust路線27〜43人日に含む |
| egui | hello 7.6MB | wgpu構成126.7MB、実アプリ41〜46MiB | Tab候補確定が食われた実測あり、要確認 | AccessKit対応 | 同上 |
| iced | hello 5.4MB | private 17.2MB | 0.14.0（2025-12）で対応、実績浅い | 安定版に無し | 不採用 |
| Win32直 | 最小約134KB | 数MB級（要プロトタイプ計測） | 標準コントロールならOS任せで完璧 | 同左 | 40〜60人日 |
| C# WPF | 自己完結インストーラ約43〜56MB | アイドルprivate約61.5MB | 標準で最良級 | 標準で最良級 | 23〜37人日 |
| WinUI 3 | トリム済み実アプリ約80MB | idle約155MBの計測あり | 最良級 | 最良級 | 不採用 |
| Delphi VCL | 64bitアプリ約14MB | 軽い（公開実測乏しい） | OS任せで正しい | OS任せ | 不採用（ライセンス・書き換え） |

出典（抜粋）:
- Rust GUI同一条件計測: https://dvow.github.io/taut/costs-and-speed.html
- egui/Slint/icedのIME実機調査（2025-04）: https://code.boringcactus.com/boringcactus.com/tree/_posts/2025-04-13-2025-survey-of-rust-gui-libraries.md
- Slintライセンス: https://www.slint.dev/legal/royalty-free/
- Win32最小アプリ実例: https://jeff-mitchell.dev/blog/win32-is-the-floor-notes-on-native-guis-in-rust/
- WPF/Avalonia/WinUI計測: https://dawloom.com/blog/avalonia-vs-maui-vs-wpf/
- WinUI 3の公式見解: https://learn.microsoft.com/mt-mt/windows/apps/windows-app-sdk/migrate-to-windows-app-sdk/what-is-supported
- Tauri vs Electron vs WPF計測（Tauriアイドル141.6MB、WPF 61.5MB）: https://dawloom.com/blog/tauri-vs-electron-vs-wpf-benchmark/
- Delphi Community Edition条件: https://www.embarcadero.com/products/delphi/starter/faq

注意: 「Rust GUI＝軽い」は自動的には成り立たない。レンダラ選択（wgpu/Skia/ソフトウェア）とフォント同梱で数倍変わる。eguiはCJKフォント同梱が無くシステムフォント読み込みが必須で、Noto Sans JP同梱は1ウェイト約4.53MB増。

## 競合の実装言語と軽さの実態

| 製品 | 実装 | 配布サイズ | メモリ実例 | star（2026-12-20） |
|---|---|---|---|---|
| Clibor | Delphi（作者明言）、テキストのみ | 展開後約5MB | 信頼できる公表計測なし | なし（クローズド、2009年から17年継続） |
| Ditto | C++、Win32/MFC、SQLite | インストーラ約5.5MB | 通常約5〜25MB、データ肥大で5GB超の報告 | 7,687 |
| CopyQ | C++、Qt | Windowsインストーラ18.3MB | 約40〜80MB、タブ常駐設計 | 12,841 |
| Maccy | Swift、macOS専用 | DL 4.7MB | 公称10〜20MB級、リークで700MB〜1GB報告 | 22,743 |
| EcoPaste旧 | Rust＋Tauri v2＋React | Windowsインストーラ6.6〜6.9MB | 公式計測なし | 7,749 |
| EcoPaste現行 | Go＋AppKitへ全面書き換え、macOS専用化 | DMG 6.0MB | 公式計測なし | 同上 |

出典（抜粋）:
- CliborがDelphi: https://chigusa-web.com/blog/github-copilot/
- Ditto: https://github.com/sabrogden/Ditto
- CopyQ: https://github.com/hluk/CopyQ 、FAQ https://copyq.readthedocs.io/en/latest/faq.html
- Maccy: https://github.com/p0deje/Maccy 、リークIssue https://github.com/p0deje/Maccy/issues/1077
- EcoPaste: https://github.com/ayangweb/EcoPaste

学び:
- 配布サイズはネイティブ/Delphi/MFC/Swift/Tauriが5〜7MB級、Qt同梱CopyQが18MB級、Electronが100MB級と桁が分かれる。pitaの16.7MBはCopyQ級で、Tauri製としては削れる余地がある。
- WindowsのTauriはWebView2（Chromium）のため、インストーラが小さくても常駐メモリはElectronとほぼ互角（約108〜142MB対103〜149MB）という計測が複数ある。「Tauriだから軽い」はディスク容量については正しいが、WindowsのRAMについては誤解を招く。
- ネイティブでも履歴・画像・保存データの肥大とリークで数百MB〜GB級になる例が全製品にある。軽さを決めるのは言語より、履歴の上限・画像の扱い・ウィンドウを隠したときにWebViewを破棄するか。
- EcoPasteはTauriで7,749 stars集めた後、クロスプラットフォームを捨ててネイティブ化した。動機の一次情報は未確認だが、Tauri万能感への反例として重い。

## 現行資産と移行コスト

実測（wc）: 生産コード約9,100行＋テスト約5,200行。

- TypeScript: ロジック `src/lib/` 2,992行（うち純粋・準純粋2,046行は機械的に移植可能）、コンポーネント2,691行（ClipboardHistory.tsx 2,554行のモノリス、状態機械約1,430行が移植対象）、CSS 1,662行。
- Rust: 1,733行（全体の約19%）。フック、クリップボード監視、DPAPI、secret形式判定などWindows直結部。ネイティブ化でそのまま流用できるのは900〜1,100行程度で、全体の約1割。「Rust資産があるからRust GUI」は決め手にならない。
- クリップボード読み書き、グローバルショートカット、自動起動、単一起動、アップデーターはTauriプラグイン任せで、ネイティブ化では自前実装が必要。
- テスト: ユニット366件中約330件が仕様オラクルとして残る（edge-cases 158件が異常系の仕様書として最重要）。E2E76件はコード100%破棄、シナリオ約43件が受け入れチェックリスト化できる。
- データ互換は有利: 履歴はDPAPI暗号化JSONファイルで、新アプリが同じスキーマを読めば引き継げる。弱点は設定14キーがWebViewのlocalStorage内にあり、新アプリから読めないこと。

工数（熟練者＋AI支援、機能同等、実機あり、配布・署名除く）:
- Rust＋Slint/egui: 27〜43人日（約6〜9週）
- C# WPF: 23〜37人日（約5〜8週）。全面書き直しでも同等以下なのは、IME・テキスト編集・トレイ・a11yが標準で揃うため。
- Rust＋Win32直: 40〜60人日

## 段階移行案（やる場合）

1. **実機計測ゲート（必須）**: 現行Tauri版の冷間起動、ホットキー押下→表示遅延、アイドル時プライベートメモリ（msedgewebview2.exe子プロセス込み）、検索時IME挙動を実測する。許容できるなら移行不要。
2. **計測結果の公表**: 競合は誰もポップアップ遅延や待機メモリを統制計測で公表していない。10,000件検索1.1msとセットで公表すれば差別化になる。あわせてウィンドウ非表示時にWebViewを破棄する設計にできるか検討し、常駐メモリを削る（Tauriのままできる軽量化を先にやる）。
3. **プロトタイプ検証ゲート（2〜3人日）**: SlintとWin32直ハイブリッド（またはWPF）で検索欄＋25件リスト＋トレイ＋ホットキーだけを作り、Microsoft IMEで変換・候補確定・Escキャンセル、Narrator読み上げ、表示遅延、アイドルメモリ、exeサイズを実測して路線を確定する。
4. **オラクル駆動の本移植**: TSテスト366件から入出力フィクスチャを生成し、新実装の受け入れ条件にする。移行前に現行版へ設定エクスポート機能を足す。
5. **切り替え**: 旧新の同時常駐はフックと監視が競合し二重記録になるため、片方を一時停止＋別ホットキー＋別データフォルダで並行し、バックアップJSONで移してから切り替える。

## 未確認事項

- pita現行版の実機計測（起動・表示遅延・常駐メモリ）一切。
- Slint/egui現行版のIME変換中表示と候補確定キーの実機挙動。
- CliborとEcoPasteのメモリ使用量、各製品のポップアップ表示遅延の統制計測（公開データなし）。
- EcoPasteがネイティブ化した動機の一次情報。

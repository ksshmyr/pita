# pita ネイティブ試作比較（Slint vs Win32直）

作成: 2026-12-20。`docs/native-migration.md` の段階移行案3「プロトタイプ検証ゲート」の実施記録。
ユーザーが「試作は両方作って比べる」と決めたため、同じ最小仕様で2つ作った。

共通仕様: 420×560、検索バー＋履歴リスト25件（日本語含むダミー）、タイプで絞り込み、
↑↓選択、Enter確定、Esc終了、墨色と生成り・角丸なし・罫線・高密度。

試作の置き場所（このリポジトリ外、ローカル作業フォルダ）:

- Slint版: `~/workspace/pita-native-slint/`（Slint 1.19.1、winit + FemtoVG + accessibility）
- Win32直版: `~/workspace/pita-native-win32/`（windowsクレート0.62.2、標準EDIT＋owner-draw ListBox＋STATIC）

環境の制約: 開発VMはLinuxで、Windows実機もMSVCリンカ（link.exe）も無い。
そのためWindows版は両方とも `cargo check --target x86_64-pc-windows-msvc` の型確認まで。
Slint版だけLinux版をビルド・実行して実測とスクリーンショットを取れた。
Win32版はリンク・実行・見た目が未検証。数値はこの条件付きで読むこと。

## 比較表

| 項目 | Slint版 | Win32直版 |
|---|---|---|
| 記述量 | 411行（.slint 278＋Rust 130＋build.rs 3） | 716行（Rust 701＋build.rs 15）。うち定型コード約7割、アプリ固有は約190行 |
| Windows型確認 | `cargo check` 成功（初回4分35秒） | `cargo check` dev/releaseとも警告なし成功。buildはコード生成後 `linker 'link.exe' not found` で停止 |
| バイナリサイズ | Linux release実測 13,297,224バイト（約12.7MiB、strip+opt-s+LTO、動的リンク）。Windows版は未実測 | 未実測。直接依存はwindowsクレートのみ。既存実例（windows直書き最小アプリ約340行で約134KB）から150〜350KBと推定。確定値ではない |
| 起動 | Linux/Xvfbで自動終了300ms設定の壁時計中央値390ms（起動＋終了の上乗せ約90ms）。ソフトウェアレンダラは中央値378ms（上乗せ約78ms）。初回フレーム時刻そのものではない | 未計測。標準コントロールのみで、起動はOSのウィンドウ生成が支配的と見込まれるが、実測なしに数値は出さない |
| メモリ | Linux/Xvfb起動3秒後、既定FemtoVG（llvmpipe）RSS約150MB・12スレッド。ソフトウェアレンダラではRSS約29MB・3スレッド。Windows GPU経路とは条件が違う | 未計測。標準コントロール＋GDIブラシのみで数MB級と見込まれるが、実測なし |
| 依存数 | cargo tree（normal）Linux 347 / Windows 255、Cargo.lock全体553パッケージ | 直接依存1（windows）。推移的には実行時9クレート、proc-macro系6はビルド時のみ |
| IME | winitのIMEイベント経由（WindowsではTSF/IMM32が下回り）。変換中文字列（preedit）の下線が付かず選択範囲のように描かれる既知issue #15608（2026-12-16起票・未解決）。変換中キー横取り回避に使った `preedit-text` は公式リファレンス未掲載の内部プロパティで、将来壊れる可能性あり | 標準EDITなのでIMEはOS任せ。IMEはアプリ下層で横取りし確定文字列をWM_CHARで渡すため透過的で、IME非対応でもDefWindowProcが中継する（Microsoft公式）。変換中はEnter/Esc/↑↓を横取りしないようWM_IME_*COMPOSITIONを追跡済み |
| アクセシビリティ | accessibility feature既定有効、AccessKit経由でWindows UI Automation等に出る。list/list-item＋選択状態、live-region設定済み。ナレーター実読み上げは未検証 | MSAAはEdit/ListBox/StaticをOleacc.dllが公開し、UIAも標準コントロール向けプロキシをMicrosoftが供給。owner-drawでもLBS_HASSTRINGSで文字列保持すれば項目名が残る。ナレーター実機確認は未実施 |
| 見た目 | 自由。生成り地・墨・罫線・36px行をそのまま再現でき、Linux実描画のスクリーンショットで確認済み | 地・文字・選択行（墨地・生成り文字）・行間罫線はWM_CTLCOLOR*＋owner-drawでほぼ再現可能。変えられないのは枠線色・スクロールバー・タイトルバー・EDIT内の選択色/キャレット/プレースホルダ色・フォーカス点線（テーマ描画部分）。ダークモード追従は自前実装が要る |
| ライセンス | トリプルライセンス（GPLv3 / Royalty-free 2.0 / Commercial）から選択。Royalty-freeなら帰属表示（About画面のAboutSlintウィジェットか配布ページのバッジ）が必須。本試作には未搭載 | windowsクレートはMIT/Apache-2.0。帰属表示の追加要件なし |
| テスト | 絞り込みロジックの単体テスト2件成功。GUIキー操作はXvfb上で自動化できず未検証 | 型確認のみ。実行テストなし |

出典:

- Slintライセンス: https://www.slint.dev/legal/royalty-free/
- Slint preedit表示の既知issue: https://github.com/slint-ui/slint/issues/15608
- Win32最小アプリ実例: https://jeff-mitchell.dev/blog/win32-is-the-floor-notes-on-native-guis-in-rust/
- IMEの透過性（Microsoft公式）: https://learn.microsoft.com/en-us/windows/win32/dxtecharts/using-an-input-method-editor-in-a-game
- IMEメッセージの中継（Microsoft公式）: https://learn.microsoft.com/en-us/windows/win32/intl/ime-messages
- MSAA対応要素（Microsoft公式）: https://learn.microsoft.com/en-us/windows/win32/winauto/appendix-a--supported-user-interface-elements-reference
- UIAクライアント側プロキシ（Microsoft公式）: https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-clientsideprovider

## 分かったこと

1. **記述量はSlintが約4割少ない**（411行 vs 716行）。Win32直は定型コードが約7割で、
   ウィンドウ生成・サブクラス化・GDI生成破棄・DPI・レイアウトに費やされる。
   ただし最小試作での差であり、機能が増えるほどアプリ固有ロジック（両者共通）の比率が上がるため、
   全体工数の差はこの比率ほど開かない（`docs/native-migration.md` の見積もり: Slint 27〜43人日、Win32直40〜60人日）。
2. **軽さはWin32直が桁違い**。Slint版はLinux実測で約12.7MiB、依存553パッケージ。
   現行Tauri版のartifact約16.7MBと同級で、「ネイティブ化して軽くする」目的に対しては
   Slint既定構成では配布サイズの改善が小さい。ソフトウェアレンダラ構成でどこまで削れるかは未計測。
   Win32直は推定150〜350KBで、クリボー（展開後約5MB）やDitto（約5.5MB）よりさらに小さい級になる。
3. **IMEの確実さはWin32直**。標準EDITはOS任せで、変換中表示・候補ウィンドウ・確定キーの競合が原理的に起きない。
   Slintはpreedit表示の既知不具合と内部プロパティ依存を抱え、Windows実機確認が必須条件になる。
   pitaは検索欄で日本語IME入力が日常操作の中心なので、ここは重い。
4. **見た目の自由度はSlint**。墨色と生成りの世界観をそのまま出せる。
   Win32直は枠線・スクロールバー・タイトルバー等がテーマ描画のままで、ダークモード追従も自前。
   詰めるほど自前描画に寄り、IME/a11yをOS任せにできる利点が痩せる。
5. **メモリは条件が違いすぎて直接比較できない**。SlintのLinux/Xvfb実測（ソフトウェア描画RSS約29MB）は
   Windows GPU経路の値ではない。Win32直は未計測。両方ともWindows実機かCIでの計測が要る。

## 推奨

**ネイティブ化するならWin32直を本命にする。** 理由は、ネイティブ化の動機が「軽さと遅延のなさによる信頼」で、
その目的に対してSlint既定構成は配布サイズ約12.7MiB級・依存553パッケージと改善幅が小さく、
IMEにも既知不具合と内部プロパティ依存があるため。Win32直は推定150〜350KB、IME/a11yはOS任せで、
現行Rust資産（フック・監視・DPAPI・secret判定）と同じwindowsクレートの世界で完結する。
代償は記述量と見た目の制約で、これは「道具らしく無骨」という既存方針とはむしろ相性がよい。

ただし `docs/native-migration.md` の結論は変わらない。**全面移行の前に、現行Tauri版をWindows実機で計測すること。**
日常操作は既に1〜3ms級で、改善対象は冷間起動と常駐メモリだけ。その2つが実機で許容範囲なら移行自体が不要になる。

## 実機で確認すべき点

現行Tauri版（移行判断の前提）:

- 冷間起動時間、ホットキー押下→表示までの遅延
- アイドル時プライベートメモリ（msedgewebview2.exe子プロセス込み）
- 検索欄のIME変換・候補確定・Escキャンセル

Win32直版（CIか実機で初回ビルドして）:

- exeサイズ実測、起動時間、アイドルメモリ
- manifest埋め込み（PerMonitorV2 DPI）の効き、DPI 125/150%追従
- テーマ表示（枠線・スクロールバー・タイトルバー）と墨色と生成りの馴染み、ダークモード時の見え方
- IME変換中挙動とEN_CHANGEのタイミング、ナレーター読み上げ

Slint版（候補に残す場合）:

- Windows版バイナリサイズ（ソフトウェアレンダラ構成含む）とアイドルメモリ
- MS-IME／Google日本語入力での変換中表示、候補ウィンドウ位置、変換中キー競合
- 日本語フォント字形、DPI、最前面表示、ナレーターで選択行変更が読まれるか
- Royalty-freeライセンスの帰属表示（AboutSlint）の搭載

## スクリーンショット

Slint版（Linux/Xvfb実描画、420×560）: `~/workspace/pita-native-slint.png`（ローカル、リポジトリ外）。
Win32直版はWindows実機が無いため未撮影。

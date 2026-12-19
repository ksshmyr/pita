# 土台3製品の特徴と pita 取り込み状況（棚卸し）

確認日: 2026-12-19。既存の深掘り調査 `docs/comparison.md`（出典63件、2026-12-18確認）を土台に、
3製品の公式サイト・公式ドキュメント・GitHub（Ditto / CopyQ）を新たに調べ直し、
既存調査で漏れていた特徴・設定・弱点を補ったうえで、pita の実装状況と照合した。

- クリボーは公式サイトの公開情報のみ。リバースエンジニアリングはしていない。
- Ditto / CopyQ は GPL-3.0。コードは流用せず、設計・機能の考え方だけを参照している。
- pita の状態はコード・テスト・要件文書で判定した。Windows実機でしか確認できないものは
  「実装済み（実機未検証）」と明記し、動作確認済みとは言わない。

## 結論

pita は3製品の「全部入り」ではない。取り込み方は意図的に偏っている。

| 製品 | 核 | pita の取り込み感触 |
|---|---|---|
| クリボー | 呼び出し→選択→貼り付けの最短経路。Ctrl2回押し、1キー選択、自動貼り付け、FIFO/LIFO、定型文を一級市民にする | 核はほぼ取り込んだ。残る差はマクロ・整形・起動パラメータ・トレイ常駐まわり |
| Ditto | 形式を問わない記憶と検索。タイプ即検索、グループ/sticky、表示位置、SQLite、特殊貼り付け | 検索と表示位置は取り込んだ。形式の広さ・グループ階層・自動化は意図的に狭い |
| CopyQ | タブ＝保存ポリシーの境界、secret形式の既定無視、コマンド自動化、キーボード完結 | 思想（secret無視・キーボード完結）は借りたが、タブ/コマンド/プラグイン一式は意図的に切った。secret形式対応自体は未実装で、ここが最大の穴 |

網羅率を単一の数字にするのは正確でない（機能の粒度が製品ごとに違う）。
下の表の行数で見ると、クリボーは核の行の大半が実装済み、Dittoは半分強、
CopyQは「意図的に切った」を除けば核の一部のみ、という感触になる。

## 状態の定義

- **実装済み**: コードとテスト（単体/E2E）で確認できる。Windows実機依存のものは「（実機未検証）」を付ける。
- **部分実装**: 一部だけ入っている、または代替手段でまかなっている。
- **未実装（意図的に切った）**: `docs/requirements.md` / `docs/comparison.md` / ユーザー決定で対象外にしたもの。
- **未実装（入れるべき）**: 対象外の決定がなく、核の思想に照らして不足しているもの。優先順位は末尾。

## クリボー

核: 常駐して邪魔をせず、Ctrl2回押しで開き、1キーで選び、自動で貼って作業に戻る。
定型文とFIFO/LIFOを履歴と同格に扱う。設定は数百項目あるが、2.3.0で初期値を見直し
「設定しなくても使える」方向へ転換した。弱みは設定の多さ、テキスト専用、同期なし、
Ctrl2回押しの他アプリ衝突、migemo導入の煩雑さ。

| 特徴 | pitaの状態 | 根拠・差分 | 出典 |
|---|---|---|---|
| Ctrl2回押しで表示/非表示 | 実装済み（実機未検証） | `src-tauri/src/lib.rs` の低レベルフック（400ms窓）。他アプリ衝突・リモートデスクトップは未検証 | [公式: はじめに](https://chigusa-web.com/en/howto/basic1/) |
| 任意ホットキーへの変更・間隔調整 | 実装済み（実機未検証） | 呼び出しキーはキャプチャ変更＋競合時エラー、Ctrl2回押し間隔150〜1000ms・無効化（2026-12-19） | [公式: 設定のコツ](https://chigusa-web.com/en/apply/advanced1/) |
| 1キー選択（最大108件、修飾なし） | 部分実装 | Alt+1〜9/a〜z で表示25件まで。タイプ検索と衝突するため Alt 必須にした（UXレビューで維持決定） | `docs/comparison.md`、`docs/ux-review.md` |
| 自動貼り付け既定ON＋Altで逆転 | 実装済み（実機未検証） | 既定ON、Alt+Enter/Alt+クリックでコピーのみ。設定で既定を反転可。待ち時間90msの妥当性は未検証 | [公式: 2.3.0初期値](https://chigusa-web.com/en/info/clibor-2-3-0/) |
| 保存10,000件と表示25件の分離 | 実装済み | `src/lib/history.ts` の `MAX_HISTORY=10000` / `DISPLAY_LIMIT=25`、境界テストあり | [公式: 2.3.0初期値](https://chigusa-web.com/en/info/clibor-2-3-0/) |
| タイプ即検索（大文字小文字無視、定型文メモも対象） | 実装済み | 本文・メモ・グループをAND検索、全角/半角・半角カナ吸収、一致ハイライト | `src/lib/history.ts`、`e2e/ux-review.spec.ts` |
| migemo検索 | 未実装（意図的に切った） | ユーザーが「migemo不要、普通の検索でよい」と決定。クリボー側も外部DLL配置が必要で導入が煩雑 | `docs/requirements.md` §3 |
| FIFO/LIFO（Ctrl+Vで1件ずつ、途中編集・連結・1件戻す・改行1行ずつ） | 実装済み（実機未検証） | `src/lib/fifo.ts`＋フックでCtrl+V横取り、Ctrl+Shift+Zで戻す、Esc終了、モード表示小窓。Shift+Insert貼り付けには未対応 | [公式: FIFO/LIFO](https://chigusa-web.com/en/howto/fifo-lifo/) |
| FIFO中のコピーを履歴にも残す（2.3.0既定ON、重複も保持ON） | 部分実装（意図的な差分） | pitaはユーザー決定で「FIFOだけに残す」。クリボー既定とは逆。設定で選べる形にはなっていない | [公式: 2.3.0初期値](https://chigusa-web.com/en/info/clibor-2-3-0/) |
| 定型文（グループ・メモ・編集・CSV入出力） | 実装済み | 編集画面、CSV取り込み（UTF-8/Shift_JIS）・書き出し、メモ/グループ検索 | `src/lib/templates.ts`、`e2e/pita.spec.ts` |
| 定型文マクロ（日時＋オフセット、現在クリップボード差し込み、FIFOデータ） | 実装済み | `{{date}}`系・`{{clipboard}}`・`{{fifo}}` の狭い範囲（2026-12-19）。macro.test.ts 33件 | [公式: 定型文表示と整形](https://chigusa-web.com/en/apply/advanced3/) |
| 定型文・グループ個別ホットキー | 未実装（入れるべき） | CSVのホットキー列もなし。衝突管理とセットで検討 | `docs/comparison.md` |
| 定型文リスト表示形式のカスタマイズ（メモ/ホットキー表示タグ） | 未実装（意図的に切った） | 設定増殖を避ける方針。メモ表示は固定形式で代替 | [公式: 定型文表示と整形](https://chigusa-web.com/en/apply/advanced3/) |
| テキスト整形（行頭挿入・連番・正規表現置換・自動整形・ホットキー） | 未実装（入れるべき） | 自動整形の強制は対象外決定済み。明示操作の整形は未実装で、3製品すべてにある | [公式: 定型文表示と整形](https://chigusa-web.com/en/apply/advanced3/) |
| 除外3層（監視停止／監視ウィンドウ／除外リスト正規表現） | 部分実装 | 監視停止（Ctrl+Shift+X）と内容パターン除外（平文部分一致が既定、正規表現も可）はある。ウィンドウ監視（クラス名・タイトル・実行パスで除外/許可のみ）はない | [公式: 自動整形とバックアップ](https://chigusa-web.com/en/apply/advanced5/) |
| 常に最前面で開いたまま連続貼り付け（タブ二度押し） | 部分実装 | ウィンドウ自体は常時最前面だが、選択しても閉じずに貼り続ける専用モードはない | [公式: 実用例](https://chigusa-web.com/en/apply/how-to/) |
| ファイル/フォルダコピー時にフルパスを履歴保存 | 未実装（入れるべき） | 任意設定で複数ファイル対応。整形でファイル名だけ抽出する運用も公式にあり | [公式: 実用例](https://chigusa-web.com/en/apply/how-to/) |
| トレイ常駐（モード別アイコン、右クリックメニュー、再起動・監視停止・ホットキー無効化） | 部分実装（実機未検証） | トレイ＋右クリックメニュー＋状態ツールチップ実装（2026-12-19）。モード別アイコン変化はなし | [公式: はじめに](https://chigusa-web.com/en/howto/basic1/) |
| 自動起動をアプリ設定から登録 | 実装済み（実機未検証） | 設定トグル＋`--autostart`時は常駐のみで開始（2026-12-19） | [公式: はじめに](https://chigusa-web.com/en/howto/basic1/) |
| 起動パラメータによる外部制御（表示・FIFO・監視・バックアップ・古い履歴削除など約30種） | 未実装（入れるべき） | 既存調査で弱かった点。マウスジェスチャ/AutoHotkey/バッチから操作できる。全面CLIではなく狭い外部制御として再検討の余地 | [公式: 起動パラメータ](https://chigusa-web.com/en/apply/start-param/) |
| 保存データ暗号化＋起動パスワード | 部分実装 | WindowsはDPAPI暗号化が既定（パスワード不要）。起動パスワードは認知負荷と紛失リスクで不採用決定。Web版は平文で明示 | `src/lib/storage.ts`、`docs/requirements.md` §6 |
| バックアップ/復元（履歴・定型文・設定込み全バックアップ、世代） | 部分実装 | 手動JSON書き出し/取り込み（マージ、任意パスフレーズ暗号化）はある。設定込み全バックアップ・定期/世代バックアップはない | [公式: 移行ガイド](https://chigusa-web.com/en/migrate/) |
| 古い履歴の期限削除（分単位指定） | 未実装（入れるべき） | 件数上限の押し出しのみ。プライバシー/容量の観点で期限削除がない | [公式: 起動パラメータ](https://chigusa-web.com/en/apply/start-param/) |
| 1件あたりのサイズ上限設定 | 未実装（入れるべき） | 件数と画像20件の上限のみ。巨大テキスト1件で保存が膨らむ余地 | `docs/comparison.md` |
| 画像・HTML履歴 | 部分実装 | クリボーはテキスト専用。pitaはユーザー要望で画像履歴（最大20件）を追加し、HTMLは対象外。ここはpitaが広い | `docs/requirements.md` |
| Mac版 | 未実装（意図的に切った） | Windows専用とユーザー決定。クリボーMac版は別系統で機能差あり | [公式トップ](https://chigusa-web.com/en/) |
| 数百の設定項目・配色/フォント/透明度カスタマイズ | 未実装（意図的に切った） | 設定は最小限に絞る方針。OSのライト/ダーク追随のみ | [公式: About](https://chigusa-web.com/en/feature/) |

## Ditto

核: Windowsクリップボードの拡張として、形式を問わず全部覚えてタイプ検索で呼び戻す。
グループ/stickyで資産化し、表示位置（カーソル/キャレット近く）で往復を短くする。
SQLite保存、ローカルファースト（ログイン・クラウド・テレメトリなし）、コード署名済み配布。
弱みは平文DB、LAN同期の安全でない既定、設定の蓄積による発見性の低さ、UIの古さ、
スクリプトがASCIIのみ、特殊貼り付けを全体ホットキーから呼べない制約。

| 特徴 | pitaの状態 | 根拠・差分 | 出典 |
|---|---|---|---|
| タイプ即検索（Find As You Type） | 実装済み | AND検索＋全角/半角吸収。Dittoの正規表現/ワイルドカード検索、グループ内限定検索はない | [GitHub Wiki](https://github.com/sabrogden/Ditto/wiki) |
| 表示位置（カーソル/キャレット近く・中央・前回位置） | 部分実装 | カーソル近く（既定）・中央・前回位置＋作業領域クランプ。キャレット位置はカーソルで代替（要件の逸脱記録あり） | `src/lib/position.ts`、`docs/requirements.md` |
| テキスト・画像・HTML・RTF・カスタム形式・ファイルの保存 | 部分実装 | テキスト＋画像のみ。HTML/任意形式は対象外決定。ファイルパス保存もなし | [GitHub README](https://github.com/sabrogden/Ditto) |
| 形式ごとの捕捉選択・除外 | 未実装（意図的に切った） | 形式自体を絞っているため不要。ただしsecret形式の無視は別問題（下記） | `docs/comparison.md` |
| secret形式（ExcludeClipboardContentFromMonitorProcessing等）で保存しない | 実装済み（実機未検証） | Rust側で形式判定しイベント自体を止める（2026-12-19）。CanUploadToCloudClipboard=0単独は除外しない | [GitHub Releases](https://github.com/sabrogden/Ditto/releases)、`src/lib/exclude.ts` |
| プロセス名・対象アプリのInclude/Exclude除外 | 実装済み（実機未検証） | 実行ファイル名・タイトル指定の除外＋設定UI（2026-12-19）。Include（許可のみ）はなし | `docs/comparison.md` |
| グループ階層（ツリー、グループ間コピー/移動、グループホットキー、アプリ名同名グループ自動オープン） | 部分実装 | 定型文グループのみ。階層・ツリー・グループホットキー・自動オープンはない。Dittoに専用定型文はなくグループ+sticky+ホットキーで代替する設計 | [GitHub Issue #615](https://github.com/sabrogden/Ditto/issues/615) |
| sticky（上部/下部固定、Never Auto Delete） | 部分実装 | ピン留め＝上位固定＋削除免除のみ。下部sticky・最上部差し替え・削除免除だけの分離はない | `src/lib/history.ts` |
| 直近N件の位置指定ホットキー／クイックペースト | 部分実装 | ウィンドウ内Alt+キー（25件）のみ。全体ホットキーで直接貼る形はない | [GitHub Wiki](https://github.com/sabrogden/Ditto/wiki) |
| コピーバッファ（独立した追加クリップボード枠、リリースノートでは5枠へ拡張） | 未実装（意図的に切った） | 内部的には通常クリップボードの退避→差し替え→復元で擬似実現し、復元遅延の設定まである。複雑さに対して優先度低 | [GitHub Wiki: Copy Buffers](https://github.com/sabrogden/Ditto/wiki/Copy-Buffers) |
| F3フルプレビュー（テキスト/画像/HTML全文）、ホバープレビュー、サムネイル | 部分実装 | カーソル行の2〜3行プレビュー＋メタ情報、画像サムネイルはある。全文プレビュー画面はない | [GitHub Wiki](https://github.com/sabrogden/Ditto/wiki) |
| クリップ編集・プロパティ（Alt+Enter）、外部エディタ、画像編集 | 部分実装 | 定型文編集（F2）はあるが、履歴を定型文化せずその場で編集して貼る流れ、プロパティ表示、外部エディタ連携はない | [GitHub Wiki](https://github.com/sabrogden/Ditto/wiki) |
| プレーン貼り付け（Shift+EnterでCF_TEXTのみ、全体用コマンド） | 部分実装 | pitaのテキスト自体がプレーンなので履歴経由では成立。現在のリッチなクリップボードをそのままプレーン貼り付けする全体操作はない | [GitHub Wiki](https://github.com/sabrogden/Ditto/wiki) |
| 特殊貼り付け（大文字小文字・トリム・改行除去・日時付加・GUID・slugify・パス変換など） | 未実装（入れるべき） | 明示操作の整形としてクリボー整形と同枠。全体ホットキーから呼べないのはDitto側の既知制約 | [GitHub Releases](https://github.com/sabrogden/Ditto/releases) |
| 複数選択の連結貼り付け（区切り設定、連結結果を履歴に残す設定） | 部分実装 | まとめ貼り（改行連結、実行順バッジ付き）はある。区切り文字の設定、連結結果を履歴に残す設定はない | `src/lib/history.ts` |
| 重複集約・再コピー/貼り付けで先頭移動（無効化設定） | 部分実装 | 重複集約＋使用回数＋先頭移動はある。「先頭へ移動しない」設定はない | `src/lib/history.ts` |
| 頻度順ソート | 実装済み | 新しい順/よく使う順/定型文の切替。Dittoにないpita側の強み | `src/components/ClipboardHistory.tsx` |
| SQLite保存・DBパス変更 | 部分実装 | localStorage＋DPAPI暗号化ペイロード。10,000件＋画像20件での保存/起動性能は未計測。要件でも「件数増で再検討」 | `docs/requirements.md` §5 |
| DB暗号化 | 実装済み（実機未検証） | Dittoは平文DBが弱点として指摘され続けている。pitaはWindowsでDPAPI暗号化が既定で、ここは優位 | [GitHub Issue #657](https://github.com/sabrogden/Ditto/issues/657) |
| N日で期限切れ削除 | 未実装（入れるべき） | 件数押し出しのみ。クリボーの期限削除と同じ穴 | `docs/comparison.md` |
| LAN同期（Friendsへ送信） | 未実装（意図的に切った） | 既定パスワード・待ち受け既定ONなど安全でない既定が実証済み。個人用途では不要と決定 | `docs/requirements.md` §2 |
| ChaiScript自動化（コピー時/貼り付け時、キャンセル・変換・振り分け・sticky化） | 未実装（意図的に切った） | ASCIIのみという制約付き。全面スクリプトは概念と衝突するため対象外 | [GitHub Wiki: Scripting](https://github.com/sabrogden/Ditto/wiki/Scripting) |
| コマンドライン外部制御（/Open /Close /Disconnect /PlainTextPaste /Paste:(id) など） | 未実装（入れるべき） | 既存調査で弱かった点。クリボー起動パラメータと合わせ、狭い外部制御として再検討の余地 | [GitHub Wiki: Command Line Options](https://github.com/sabrogden/Ditto/wiki/Command-Line-Options) |
| アドイン | 未実装（意図的に切った） | 拡張機構一式は対象外 | [GitHub README](https://github.com/sabrogden/Ditto) |
| トレイ常駐・自動起動・テーマ/透明度/フォント設定 | 部分実装（実機未検証） | トレイ・自動起動トグル実装（2026-12-19）。テーマはOS追随のみ | `docs/comparison.md` |
| 配布（インストーラ/ポータブル/Chocolatey/Winget/Store、コード署名） | 部分実装 | MSI/NSIS/ポータブルzipをCIで生成。コード署名・Store・Winget等は未対応で、SmartScreen警告が出る | [GitHub README](https://github.com/sabrogden/Ditto) |
| ローカルファースト（ログイン・クラウド・テレメトリなし） | 実装済み | 更新確認のGitHub Releases API以外、外部送信なし | `src/lib/update.ts` |

## CopyQ

核: タブが保存ポリシーの境界（何を・どこへ・何件残すか）であり、
secret形式を既定で黙って無視し、コマンド（自動/メニュー/全体ショートカット/スクリプト/表示）で
変換・振り分け・除外を組み立てる。キーボード完結を公式方針に明記。
弱みは初回セットアップの重さ（全体ショートカットもプレーン貼り付けも後付け設定）、
古風なUI、Windowsでのトレイ復元・CLI出力の既知問題、フォーカスを奪う副作用、
大量アイテム/画像でのメモリ悪化、secret形式を付けないアプリからは平文で入ること。

| 特徴 | pitaの状態 | 根拠・差分 | 出典 |
|---|---|---|---|
| secret形式の既定無視（Windows: ExcludeClipboardContentFromMonitorProcessing / Clipboard Viewer Ignore / CanIncludeInClipboardHistory=0 等） | 実装済み（実機未検証） | 形式ベース判定をRust直実装（2026-12-19）。特定ウィンドウだけ許可する上書きはない | [公式: Security](https://copyq.readthedocs.io/en/latest/_sources/security.rst.txt) |
| ウィンドウタイトル/内容/形式マッチの自動除外コマンド | 部分実装 | 内容パターン除外のみ。ウィンドウ単位の除外、順序制御（除外を先に実行して機密を処理させない）はない | [公式: FAQ](https://copyq.readthedocs.io/en/latest/faq.html) |
| 一時停止（Ctrl+Shift+X） | 実装済み | 同じキーで監視停止、停止中バンド表示＋その場で再開 | `e2e/ux-review.spec.ts` |
| キーボード完結（マウスなしで全機能へ） | 実装済み | Tab/Shift+Tab、Ctrl+, 設定、F2編集、Ctrl+Spaceまとめ選択、IME変換中Enter誤爆防止、listboxセマンティクス | `docs/ux-review.md` |
| タイプで絞り込み検索 | 実装済み | AND検索＋一致ハイライト＋件数表示 | `src/lib/history.ts` |
| タブ（ユーザー作成、ツリー、ドラッグ整理、保存先タブ指定、形式で自動振り分け） | 未実装（意図的に切った） | 履歴/頻度/定型文のモード切替のみ。整理を頑張らせない方針。タブ＝ポリシー境界の思想は履歴と定型文の分離として借りた | [公式: Tabs and Items](https://copyq.readthedocs.io/en/latest/tabs-and-items.html) |
| ノート・タグ | 部分実装 | 定型文のメモ・グループのみ。一般履歴へのノート/タグはない（対象外決定） | `docs/requirements.md` §2 |
| ピン留め（行位置固定、削除不可、満杯でも落ちない） | 部分実装 | pitaのピンは上位固定＋削除免除。CopyQは現在行に固定され削除自体が不可（Windowsでは別プラグイン導入が必要）。意味が違う | [公式: Pin Items](https://copyq.readthedocs.io/en/latest/pin-items.html) |
| アイテム編集（F2）、新規作成（Ctrl+N）、Ctrl+↑↓移動、外部エディタ | 部分実装 | 定型文編集のみ。履歴のその場編集・新規アイテム作成・並び替え・外部エディタはない | [公式: Basic Usage](https://copyq.readthedocs.io/en/latest/basic-usage.html) |
| コマンド自動化（自動/メニュー/全体ショートカット、変換・振り分け・除外、共有コマンド集） | 未実装（意図的に切った） | 全面自動化は概念と衝突。ただし「除外を先に判定する」順序思想はsecret対応時に取り込むべき | [公式: Writing Commands](https://copyq.readthedocs.io/en/latest/_sources/writing-commands-and-adding-functionality.rst.txt) |
| CLI（タブ・アイテム・設定をコマンドラインで変更） | 未実装（入れるべき） | 全面CLIは対象外だが、表示/一時停止/FIFO切替程度の狭い外部制御はクリボー/Dittoと共通の再検討枠 | [公式: Command Line](https://copyq.readthedocs.io/en/latest/_sources/command-line.rst.txt) |
| プラグイン（画像・ピン・暗号化など） | 未実装（意図的に切った） | 拡張機構一式は対象外 | [公式ドキュメント](https://copyq.readthedocs.io/en/latest/basic-usage.html) |
| 任意MIME形式の保存、形式ごとの削除、形式別サイズ上限 | 未実装（意図的に切った） | テキスト＋画像のみ。形式別サイズ上限（既定100MiB、パターン指定可）は既存調査で漏れていた設定だが、形式を絞る現方針では優先度低 | [公式: FAQ](https://copyq.readthedocs.io/en/latest/faq.html) |
| 全タブ暗号化（14.0.0以降、パスワード＋外部キーストア委譲可） | 部分実装 | pitaはDPAPI既定暗号化で、パスワード入力なしに常時暗号化される点は優位。ただしエクスポートが平文になり得る点はCopyQも同じで、pitaは任意パスフレーズで回避可 | [公式: Password Protection](https://copyq.readthedocs.io/en/latest/password-protection.html) |
| バックアップ（タブ・設定・コマンドを選択して書き出し、取り込みは上書きせず新規作成） | 部分実装 | 履歴・定型文のJSON書き出し/マージ取り込みのみ。設定の書き出しはない | [公式: FAQ](https://copyq.readthedocs.io/en/latest/faq.html) |
| トレイ（メニューから番号キーで選択、全体ショートカット割当） | 部分実装（実機未検証） | トレイメニュー実装（2026-12-19）。番号キー選択・全体ショートカット割当はない | [公式: Known Issues](https://copyq.readthedocs.io/en/latest/known-issues.html) |
| 通知（コピー時の表示間隔・行数設定） | 未実装（意図的に切った） | 常駐の邪魔をしない方針。トーストは操作結果のみ | [公式: FAQ](https://copyq.readthedocs.io/en/latest/faq.html) |
| ログ（レベル・ファイル指定、F12）、セッション分離 | 未実装（入れるべき） | 障害切り分け手段がない。実機で「貼れない」時に原因を追えないのは運用上の穴 | [公式: FAQ](https://copyq.readthedocs.io/en/latest/faq.html) |
| ファイルマネージャのコピーを再利用可能に保存（text/uri-list等） | 未実装（入れるべき） | クリボーのパス保存と同じ枠。パス保存だけなら軽い | [公式: FAQ](https://copyq.readthedocs.io/en/latest/faq.html) |
| 複数選択の順序保持・連結 | 実装済み | コピーした順に連結、実行順を番号バッジ表示。CopyQは反転操作が別途必要 | `e2e/pita.spec.ts` |
| クロスプラットフォーム（Windows/macOS/Linux） | 未実装（意図的に切った） | Windows専用とユーザー決定。Web版は開発・確認用フォールバック | `docs/requirements.md` §5 |
| 初回セットアップ必須（全体ショートカット・プレーン貼り付け・自動貼り付けを自分で設定） | 実装済み（pita優位） | pitaは初期値だけで主要作業が完結する設計。CopyQの弱みを最初から避けた | [公式: FAQ](https://copyq.readthedocs.io/en/latest/faq.html) |

## pita が土台より強い点

- Windowsで保存時暗号化（DPAPI）が既定。Dittoは平文DB、CopyQは任意設定、クリボーは起動パスワード前提。
- 秘密らしい文字列（既知トークン形式、パスワード代入形式、6桁コード等）を既定で記録しない。
  除外パターンは正規表現を知らなくても平文部分一致で書ける（既定）。
- 初期値だけで呼び出し→検索→貼り付けが完結する。CopyQ式の後付けセットアップがない。
- IME変換中のEnter/矢印/Escを誤爆させない、スクリーンリーダー向けlistboxセマンティクス、
  検索一致ハイライトなど、現代的な操作安全性。
- 頻度順ソート、まとめ貼りの実行順バッジ、削除のundo。
- オープンソース（MIT）。クリボーはクローズドで、挙動を検証・改善できるのはpita側だけ。
- ローカルファーストで、LAN待ち受けのような安全でない既定を持たない。

## pita が土台より弱い点

- Windows実機未検証（Ctrl2回押し、自動貼り付け、FIFOのCtrl+V横取り、DPAPI、画像イベント）。
  機能表の「実装済み」のうち実機依存分は、まだ「書いた」段階で「動いた」段階ではない。
- secret形式・アプリ単位除外、トレイ常駐・自動起動、ホットキー変更、定型文マクロは
  2026-12-19に実装したが、Windows実機では未検証。明示整形・ファイルパス保存はない。
- 保存基盤（localStorage＋DPAPI）の上限性能未計測。世代バックアップ・設定書き出し・ログもない。
- コード署名なしでSmartScreen警告が出る。配布の信頼性でDittoに劣る。

## 「入れるべき」候補（2026-12-19に上位5件を実装）

ユーザーが「全部並行してやろう」と決定し、以下5件を実装した（実機未検証）。

1. **Windows secret形式の無視**
   `ExcludeClipboardContentFromMonitorProcessing` / `Clipboard Viewer Ignore` /
   `CanIncludeInClipboardHistory=0` / `CanUploadToCloudClipboard=0` を形式レベルで判定し、
   内容を読む前に捨てる。CopyQの核であり、Dittoもnightlyで追随した。
   文字列ヒューリスティックでは原理的に拾えないパスワードを止める、信頼の土台。
   要件文書にも未了項目として既に載っている。
2. **アプリ/ウィンドウ単位の除外**
   実行ファイル名・パス・ウィンドウタイトルで「このアプリからは記録しない」を指定できるようにする。
   クリボーの監視ウィンドウ、Dittoの対象アプリExclude、CopyQのウィンドウマッチ除外と同枠。
   secret形式を付けないアプリへの最後の防壁になる。
3. **トレイ常駐＋自動起動トグル＋状態表示**
   トレイアイコン（通常/一時停止/FIFO中で変化）、右クリックメニュー（表示・一時停止・設定・終了）、
   設定画面からの自動起動ON/OFF。3製品すべてが持つ常駐ツールの基本導線で、
   現状は「動いているか分からない」「止め方が分からない」が起き得る。
4. **ホットキー変更の逃げ道**
   呼び出しキー変更、Ctrl2回押しの間隔調整と無効化、一時停止/FIFOキーの変更。
   Ctrl2回押しは他アプリ・リモートデスクトップと衝突し得る既知の弱点で、
   衝突した利用者には代替手段が要る。設定は最小限に絞る。
5. **定型文マクロ（狭い範囲）**
   日時（書式＋前後オフセット）、現在クリップボード差し込み、定型文FIFOデータ。
   クリボーの定型文が一級市民である理由の中心で、要件ではP2後段。
   CSVまでで止めた前回の判断を覆すかどうかはユーザーの判断。

次点: 明示操作のテキスト整形（行頭挿入・連番・トリム・大文字小文字・正規表現置換）、
ファイル/フォルダパス保存（任意設定）、キャレット位置表示、
保存性能の計測と必要ならSQLite移行・世代バックアップ、
狭い外部制御（表示/一時停止/FIFO切替程度の起動パラメータ）、
期限削除・1件サイズ上限、履歴のその場編集、ログ出力。

## 出典（2026-12-19確認分）

既存調査の出典63件は `docs/comparison.md` にある。以下は今回新たに確認した公式情報。

### クリボー（公式サイトのみ）

- https://chigusa-web.com/en/ （トップ、10,000件・数百設定・Windows 10/11・Mac版別系統）
- https://chigusa-web.com/en/feature/ （About、起動パラメータ・暗号化・起動パスワード）
- https://chigusa-web.com/en/howto/basic1/ （トレイ常駐、自動起動登録、モード別アイコン）
- https://chigusa-web.com/en/howto/fifo-lifo/ （FIFO/LIFO、Shift+Insert、途中編集・連結・undo）
- https://chigusa-web.com/en/apply/how-to/ （プレーン化、常時最前面連続貼り付け、改行FIFO、ファイルパス保存、定型文FIFO）
- https://chigusa-web.com/en/apply/advanced1/ （ホットキー変更、起動パスワード、Alt逆転）
- https://chigusa-web.com/en/apply/advanced3/ （定型文表示形式、整形、マクロ）
- https://chigusa-web.com/en/apply/advanced5/ （監視ウィンドウ、バックアップ、自動整形）
- https://chigusa-web.com/en/apply/start-param/ （起動パラメータ全一覧、期限削除）
- https://chigusa-web.com/en/info/clibor-2-3-0/ （2.3.0初期値、FIFO履歴保存・重複保持の既定ON）
- https://chigusa-web.com/en/migrate/ （全バックアップ/復元、2.4.0）
- https://chigusa-web.com/en/history/ （更新履歴、2.4.0ストア版）

### Ditto（GitHub公式）

- https://github.com/sabrogden/Ditto （README、形式対応、配布形態、ローカルファースト、コード署名）
- https://github.com/sabrogden/Ditto/wiki （キー割当、F3プレビュー、グループ操作、プレーン貼り付け）
- https://github.com/sabrogden/Ditto/wiki/Scripting （ChaiScript、ASCIIのみ、キャンセル/変換/振り分け/sticky化）
- https://github.com/sabrogden/Ditto/wiki/Command-Line-Options （CLI外部制御）
- https://github.com/sabrogden/Ditto/wiki/Copy-Buffers （コピーバッファの仕組みと復元遅延）
- https://github.com/sabrogden/Ditto/releases （nightlyのsecret形式対応、特殊貼り付け追加、バッファ5枠化）
- https://github.com/sabrogden/Ditto/issues/615 （定型文の代替＝グループ+sticky+ホットキー）
- https://github.com/sabrogden/Ditto/issues/657 （平文DBへの指摘）

### CopyQ（公式ドキュメント）

- https://copyq.readthedocs.io/en/latest/basic-usage.html （F2編集、Ctrl+N、トレイ番号選択）
- https://copyq.readthedocs.io/en/latest/tabs-and-items.html （タブ、ツリー、保存ポリシー）
- https://copyq.readthedocs.io/en/latest/faq.html （プレーン貼り付け後付け設定、形式別サイズ上限、バックアップ、ログ、ファイル形式）
- https://copyq.readthedocs.io/en/latest/_sources/security.rst.txt （secret形式の既定無視と上書き）
- https://copyq.readthedocs.io/en/latest/pin-items.html （行位置固定ピン、Windowsは別プラグイン）
- https://copyq.readthedocs.io/en/latest/password-protection.html （全タブ暗号化、外部キーストア、エクスポート平文注意）
- https://copyq.readthedocs.io/en/latest/known-issues.html （Windowsトレイ復元、CLI出力、フォーカス奪取）
- https://copyq.readthedocs.io/en/latest/_sources/writing-commands-and-adding-functionality.rst.txt （コマンド種別とマッチ条件）
- https://copyq.readthedocs.io/en/latest/_sources/command-examples.rst.txt （連結・日時貼り付け・キューは共有コマンドで実現）
- https://copyq.readthedocs.io/en/latest/_sources/command-line.rst.txt （CLI）

## 未確認事項

- pitaのWindows実機動作全般（上記の通り）。CIビルド成功と実機動作は別。
- secret形式判定をTauri/Rust側でどこまで読めるか（形式列挙のAPI可否）は未検証。
  候補1の実装可否はこの検証が前提。
- Dittoのsecret形式対応が安定版に入ったかは未確認（確認できたのはnightlyのリリースノート）。
- クリボーの現行バージョンはストア版2.4.0／ポータブル版で差があり、機能差の全量は公式ページの範囲でしか確認していない。

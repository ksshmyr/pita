# クリボー・Ditto・CopyQ 深掘り比較と pita の取り込み方針

作成: 2026-12-18（深掘り版）。公開情報のみを参考にしたクリーンルーム調査。
クリボーはソース非公開のためリバースエンジニアリングはしない。公式サイト・公式ドキュメント・公開レビューから仕様と使い勝手のみを調べた。
Ditto / CopyQ は GPL-3.0 のためコードはコピーせず、README・ドキュメント・リポジトリ構造から設計思想と機能のみを調べた。
出典は各節にURLを付け、末尾に一覧を置く。確認日はすべて2026-12-18。

pitaのコンセプトは「Cliborの速さ × Dittoの記憶 × まとめ貼り」「思考を止めないコピペ」。
この文書の目的は、3製品の良いところを土台にしつつ、pitaが「設定しなくても使える初期値」と
「呼び出しから貼り付け完了までの総キー操作数の短さ」で勝つための判断材料を揃えることである。

---

## 1. 呼び出し方法と速度

| | クリボー | Ditto | CopyQ | pita現状 |
|---|---|---|---|---|
| 既定の呼び出し | Ctrl 2回押し（Shift/Alt 2回、任意ホットキーも可、間隔調整可） | Ctrl+`（日本語キーボードではCtrl+@相当、最大3つ設定可） | 既定割当なし。コマンド「Show/hide main window」に自分で割当（例 Ctrl+Shift+1） | Ctrl+Shift+V（ダブルCtrlはTauri APIで登録不可、代替） |
| 常駐 | タスクトレイ常駐、自動監視。自動起動は設定で登録 | トレイ常駐、タスクバー非表示が既定、自動起動あり | トレイ常駐。CLIは常駐プロセスが前提 | Tauri常駐想定（Windows実機未検証） |
| 表示位置 | 固定座標／キャレット位置など選択可、ドラッグ移動可 | At Caret／At Cursor／At Previous Position の3択。新規既定はcaret寄り。画面内収容が既定有効 | ウィンドウ表示（位置思想は弱い） | 固定ウィンドウ |
| 速度の根拠 | 定量ベンチなし。「軽快で邪魔にならない」が公式表現。2.3.0でちらつき解消・検索高速化 | 定量ベンチなし。「数百件でも軽い、検索が速い」とレビュー評価 | 公式ベンチなし。遅くなる条件（タブ全件メモリ保持）が文書化され、遅延読み込み対策あり | 未計測 |

出典: https://chigusa-web.com/clibor/howto/basic1/ 、https://chigusa-web.com/clibor/howto/settings/ 、https://github.com/sabrogden/Ditto/wiki 、https://deepwiki.com/sabrogden/Ditto/2.2.2-options-and-configuration 、https://copyq.readthedocs.io/en/latest/faq.html 、https://copyq.readthedocs.io/en/latest/basic-usage.html

判断:
- 速さの正体は描画速度ではなく「常駐して即表示＋手がホームポジションから離れない呼び出し＋タイプ即検索＋Enterで貼って消える」往復の短さである。pitaの性能指標は表示ミリ秒ではなく総キー操作数に置く。
- ダブルCtrlはクリボーの核だが、他アプリ衝突・リモートデスクトップ二重起動・ピンチ誤反応という弱点も公式Q&A系で知られている。pitaは当面Ctrl+Shift+Vを既定とし、低レベルフックによるダブルCtrlは「設定で有効化できる実験機能」として後段に置く。
- 表示位置はDittoの3択（caret／cursor／前回位置）が安くて効く。caret既定はキーボード派に刺さり、マルチモニタではcursorが予測可能。

## 2. 履歴の持ち方

| | クリボー | Ditto | CopyQ | pita現状 |
|---|---|---|---|---|
| 対象形式 | テキスト専用。ファイルコピーはパスをテキスト保存可 | テキスト・画像・HTML・RTF・ファイル等。形式ごとに捕捉選択 | テキスト・HTML・画像・任意MIME形式 | テキスト専用 |
| 件数 | 最大10,000件（1〜10,000設定可）。1件上限1〜1,024KB | 既定500件、変更可。上限で古いものから自動削除 | タブあたり既定200件。満杯で最下部が落ちる。ピン留めは落ちない | 最大10,000件 |
| 表示件数 | 保存と分離。初期25件（1〜108）、ページ切り替え | リスト表示、1件あたり行数設定可 | タブ内リスト | 全件リスト（仮想化なし） |
| 永続化 | 終了時保存が初期設定。定期保存・世代バックアップ・保存しない・削除も設定可。ポータブル版はexe同フォルダ、ストア版2.4.0はAppData | SQLite単一ファイル `Ditto.db`（%APPDATA%\Ditto等、パス変更可）。設定はレジストリ／ファイルの二系統 | タブごとのデータファイル＋大きなアイテム別ファイル。SQLiteではない。17.0.0で保存先がXDG／%LOCALAPPDATA%等へ移動し旧版非互換 | localStorage |
| 暗号化 | 保存データ暗号化（公式説明）。起動パスワードが暗号化キーになる | DBは平文。パスワードもそのまま残る | 任意で全タブを1パスワード暗号化（14.0.0以降推奨）。既定オフ。外部キーストア委譲可 | なし |
| 重複 | 同一内容は複数保持できない。選択で先頭へ移動（無効化設定あり） | 再コピーで既存が先頭へ移動。貼り付けでも先頭移動（無効化・その場限り回避あり） | 公式明記なし。二次情報ではハッシュで既存を探し先頭移動 | 重複集約＋使用回数加算＋先頭移動 |
| 保護 | 定型文は自動で消えない | Sticky（先頭・末尾固定）／グループ内／Never Auto Delete／ホットキー割当済み、の多層保護 | ピン留め（削除免除） | なし（使用頻度順のみ） |
| 除外 | 3層: 監視停止／監視ウィンドウ（クラス名・ウィンドウ名・実行パス・正規表現で除外または許可のみ）／除外リスト（正規表現） | 正規表現除外（プロセス名絞り込み可）、対象アプリのInclude/Exclude。Windows除外フォーマット対応はnightly段階 | 3層: secret形式の既定無視（ExcludeClipboardContentFromMonitorProcessing等）／自動コマンドでウィンドウ・内容・形式マッチ除外／一時停止（Ctrl+Shift+X） | なし |
| 期限 | 古いものから消える | N日で期限切れ設定あり（既定は日数削除なし、アイドル時実行） | 件数上限で押し出し | 件数上限で押し出し |

出典: https://chigusa-web.com/clibor/howto/settings/ 、https://chigusa-web.com/clibor/apply/advanced4/ 、https://chigusa-web.com/clibor/qa/data-security/ 、https://www.edgedrop.app/blog/is-ditto-clipboard-manager-safe 、https://copyq.readthedocs.io/en/latest/tabs-and-items.html 、https://github.com/hluk/CopyQ/blob/master/docs/security.rst

判断:
- 「保存10,000件と表示25件の分離」はクリボーの好判断。保持量と視認性を分ける。pitaも表示は上位数十件＋検索で届く設計にし、全件描画をやめる。
- 除外は文字列パターンだけではパスワードを確実に判別できない。CopyQの「secret形式の既定無視」を土台に、アプリ単位除外と一時停止を併せ持つのが現実的。Dittoの平文DB＋除外フォーマット未対応（安定版）は反面教師で、pitaは除外を最初から入れる。
- 保護はDittoの分離が上手い。位置固定（sticky）と削除免除（Never Auto Delete）と資産化（グループ）は別概念。pitaではまず「ピン留め＝削除免除＋上位固定」の1概念に絞り、増やすなら後から分ける。

## 3. 検索

| | クリボー | Ditto | CopyQ | pita現状 |
|---|---|---|---|---|
| 方式 | 検索ボックス表示＋インクリメンタルサーチ。Ctrl+Shift+Fで検索画面。Tabで検索モード切替 | 開いてそのままタイプでリアルタイム絞り込み（Find As You Type既定有効）。検索ボックスは下部 | 打鍵し始めるとそのままフィルタ。Escでキャンセル＋非表示 | タイプ検索（空白AND、大文字小文字区別なし） |
| migemo | 対応。ただし別途C/Migemoの32bit DLL＋cp932辞書を配置し設定で有効化。導入が煩雑 | なし。IME入力で文字が落ちる不具合修正がnightlyにある | なし | なし |
| 正規表現 | 検索で対応（窓の杜v1.3.0紹介）。整形はPerl 5.14互換と明記 | ワイルドカード／正規表現（大文字小文字区別なし）対応。対象は説明文／全文／Quick Pasteテキストから選択 | フィルタ中心。正規表現は自動コマンドのマッチ条件側 | なし |
| AND/OR | 公式で明示仕様を確認できず | 部分一致中心 | 部分一致中心 | 空白AND |
| 対象 | 定型文タブではメモも検索対象にできる | グループ内ではそのグループ内だけ検索 | テキスト中心。ノート／タグが対象か公式確認できず | 本文のみ |
| モード競合 | 検索有効時は1キー選択と競合するためTabで切替。Escでキーワード消去 | タイプ即検索が前提 | 打鍵フィルタが前提 | 検索欄フォーカス前提 |

出典: https://chigusa-web.com/clibor/howto/basic2/ 、https://chigusa-web.com/clibor/apply/advanced4/ 、https://forest.watch.impress.co.jp/docs/news/554597.html 、https://deepwiki.com/sabrogden/Ditto/1.2-features 、https://copyq.readthedocs.io/en/latest/basic-usage.html

判断:
- 「開く→タイプ→Enter」の3手が3製品共通の核。検索欄へのフォーカス移動を挟まないことが最優先。
- migemoは日本語履歴検索の差別化要素だが、クリボーでは外部DLL配置が必要で導入障壁が高い。pitaで同梱できれば優位になる。ただし辞書サイズと検索速度の検証が先。
- 検索入力と1キー即時選択（クリボーの1〜0/a〜z）は競合する。pitaは「タイプ＝検索、↑↓＋Enter＝選択」を基本とし、1キー選択は検索クエリが空のときだけ有効にする等のモード設計を先に決める。

## 4. 貼り付けの流れ

| | クリボー | Ditto | CopyQ | pita現状 |
|---|---|---|---|---|
| 基本 | クリック、または上下＋Enter。自動貼り付け既定ON（Ctrl+V／Shift+Insert、待ち0〜2,000ms調整可）。Alt選択でその時だけ逆転 | Enter／ダブルクリック／ドラッグで直前ウィンドウへ貼り付け、閉じる。Ctrl+Spaceで常時最前面 | Enterで全形式を載せ、元ウィンドウへShift+Insert送信（タイトル一致でCtrl+V）。トレイメニュー選択はコピーのみ | Enter／クリックでコピー後ウィンドウが隠れ、手動Ctrl+V。自動送信は誤貼り付け防止のため未実装 |
| 1キー選択 | 1〜0、a〜z、C1〜C0、Ca〜Cz、S1〜S0、Sa〜Szで最大108件を1操作選択。順序変更可 | 直近10件の位置指定ホットキー（既定未割当） | Ctrl+1〜9はタブ指定 | なし |
| プレーンテキスト | テキスト専用なので概念なし | Shift+Enterでプレーン貼り付け。専用ホットキー割当可 | 定義済みコマンドを追加して割当（後付け必須） | テキスト専用なので概念なし |
| まとめ貼り | FIFO/LIFO連続貼り付け。モード開始→順にコピー→Ctrl+V繰り返しで1件ずつ。途中編集・連結・Ctrl+Shift+Zで1件戻す。改行区切りを1行ずつ貼る機能も | 複数選択（Ctrl+クリック／Shift+矢印）→Enterで連結貼り付け。区切り設定可（既定改行）。連結結果を履歴に残す設定あり | 複数選択＋Enterで連結テキストのみ。順序キューは組み込みでなく共有コマンドで実現 | Ctrl+クリック複数選択→改行連結コピー。FIFO/LIFOはクリボー式（モード開始→コピーで集める→Ctrl+Vで1件ずつ、途中編集・連結・Ctrl+Shift+Z・改行1行ずつ。モード中のコピーは履歴に残さずキューだけ） |
| 定型文 | 一級市民。グループ、メモ、個別／グループホットキー、CSV入出力（グループ・本文・メモ・ホットキー列）、日時・クリップボード・FIFO埋め込みマクロ | 専用機能なし。グループ＋sticky＋個別ホットキー＋新規作成／編集で代替。グループにホットキーで直接開ける。アプリ名同名グループの自動オープンあり | 組み込みなし。共有コマンド「Snippets」でプレースホルダ置換。ピン留め＋専用タブ運用 | なし |
| 整形・変換 | 各行先頭挿入、連番、正規表現置換、組み合わせ、ホットキー割当、コピー時自動整形。Python/Rubyマクロは2.3.0で撤廃 | Special Paste（大文字小文字、トリム、改行除去、時刻付加、GUID、slugify等）。アドイン／ChaiScriptで貼り付け前フック（ASCIIのみ） | コマンド5種（Automatic／Menu／Global Shortcut／Script／Display）で変換・振り分け・除外を定義。共有コマンド集がエコシステム | なし |
| 編集して貼る | 編集画面あり | Ctrl+N新規、Ctrl+E編集 | F2その場編集、Ctrl+N新規、Ctrl+E外部エディタ、Edit and Pasteコマンド例 | なし |

出典: https://chigusa-web.com/clibor/howto/fifo-lifo/ 、https://chigusa-web.com/clibor/howto/basic3/ 、https://chigusa-web.com/clibor/apply/advanced3/ 、https://github.com/sabrogden/Ditto/wiki/Copy-Buffers 、https://copyq.readthedocs.io/en/latest/command-examples.html 、https://github.com/hluk/copyq-commands

判断:
- クリボーは「自動貼り付けを既定とし、Altで逆転」で最短経路を短くしている。pitaの現状（コピーして戻り手動Ctrl+V）は1手多い。自動送信は誤貼り付け事故と表裏一体なので、「既定ON＋Alt逆転＋送信キーと待ち時間の設定」をセットで入れるのがクリボー式の答え。
- FIFOは単なる連続貼り付けではなく、キュー表示・途中編集・連結・1件戻すまで含めて失敗前提で設計されている。pitaでFIFOを入れるならキュー表示とundoが必須級で、まとめコピー（連結）とは別物として扱う。
- 定型文を一級市民にするのはクリボーだけ。DittoとCopyQはグループ／タブ流用で、レビューでも手間と指摘される。日本語ユーザーの日常（挨拶、住所、定型連絡）では定型文が効くため、pitaはクリボー側に寄せる。

## 5. UIと、ユーザーの作業の流れへの寄り添い

### 3製品のUI思想

- **クリボー**: 1行1件・左端に即時選択キー・ページ単位（初期25件）というキーボード速度優先のリスト。タブは「クリップボード」と「定型文」の2枚で左右キー切替。プレビューは常設ペインにせずツールチップへ逃がし、メイン画面を小さく保つ。表示位置はキャレット／固定座標、ドラッグ移動可。「常に表示」ではフォーカスを持たず最前面に残り、入力中も更新を確認できる。寄り添いの核は「考えずに、キーボードだけで、すぐ貼り直せる」最短経路。弱みは設定画面の分類の多さと、全文確認がツールチップ設定次第なこと。
出典: https://chigusa-web.com/clibor/howto/keyboard/ 、https://chigusa-web.com/clibor/howto/basic2/
- **Ditto**: 密なリスト＋サムネイル＋ホバープレビュー（F3でフル表示）。キーボード完結度は高いが、多機能が右クリックメニューに集約され発見性が低い。テーマ・透明度・フォント・キャプションバー位置まで設定可。寄り添いの核は「開く→タイプ→Enter」の往復と、グループ／stickyによる資産化。弱みは「classic Windows utility」「dense list with a large options dialog」と評される古さと、初回ホバープレビューが出ない等の細部の粗さ。
出典: https://github.com/sabrogden/Ditto/issues/1190 、https://www.pasteableapp.com/compare/pasteable-vs-ditto/
- **CopyQ**: 「一覧＋タブ」の素朴な骨格にプラグインとテーマで肉付け。公式に「keyboard-friendly、すなわちマウスなしで全機能へ素早くアクセスできるべき」と明記。ノート・タグ・ピン留めはプラグイン実装。寄り添いの核はタブ＝保存ポリシーの境界と、コマンドによる自動化。弱みは「utilitarian」「dated」と評される見た目と、全体ショートカットやプレーン貼り付けまで後付けセットアップ必須な初回体験。
出典: https://copyq.readthedocs.io/en/latest/keyboard.html 、https://omnifeed.com/products/copyq/

共通する寄り添いは「常駐して邪魔をせず、呼ばれた瞬間に作業の文脈（キャレット位置・直前ウィンドウ・タイプ中の検索）へ戻れること」である。装飾や情報量ではなく、往復の短さと予測可能性が評価されている。

### pita現UIの問題点（スクショ ~/workspace/pita-next.png、2026-12-18確認）

1. **説明文が常時表示で画面を圧迫している**。見出し「pita クリップボード履歴」と3行の使い方説明が、毎回開くたびに視界に入る。3製品とも開いた瞬間はリストと検索だけであり、説明は初回かヘルプに逃がしている。思考を止めない道具で、読むものが最初にあるのは逆。
2. **検索欄が「箱」として独立し、タイプ即検索の文脈が弱い**。プレースホルダ「タイプして検索」はあるが、開いた瞬間にフォーカスがあるか、検索中であることが視覚的に分からない。Ditto/CopyQは打鍵そのものがフィルタであり、検索UIの存在感が小さい。
3. **並び替え切替（新しい順／よく使う順）がピルボタンで常時主張している**。使う頻度に対して面積と視覚的強さが過剰。クリボーのタブ、Dittoのグループ切替のように、状態表示は小さく、切替はキーでもできる形が合う。
4. **行の情報設計が貧しい**。本文＋「×12」の使用回数だけで、時刻、行数、文字数、種別（URL／コード／住所等）の手がかりがない。似た行が並んだとき見分けがつかない。クリボーはツールチップで日時・文字数を出し、Dittoはサムネイルと説明文を持つ。
5. **カーソル行の強調が枠線頼みで弱い**。青枠＋薄灰背景は、素早く上下したときに現在位置を追いにくい。選択（まとめコピー対象）とカーソル（現在位置）の区別も、色の濃淡だけでは伝わりにくい。
6. **1キー選択の手がかりがない**。クリボーの左端キー表示に相当するものがなく、選択は↑↓かクリックのみ。最短経路が1手長い。
7. **余白と密度が中途半端**。行間は広いのに表示件数は少なく、下半分が空白。表示25件に絞るクリボー、密なDittoと比べ、情報密度の意図が読めない。ウィンドウサイズ（420×560想定）に対してレイアウトが最適化されていない。
8. **タイポグラフィと色に意図がない**。汎用フォント、既定の青、灰色の罫線という「作りかけのWebフォーム」の見た目で、常駐する道具としての信頼感・愛着が育たない。ダークモード追従も未確認。
9. **状態のフィードバックが弱い**。コピー完了、監視中／停止中、FIFO等のモード表示が画面にない。クリボーとDittoはトレイアイコン変化でモードを示す。
10. **空状態・検索0件の案内がない**。履歴が空、検索で0件のとき何が起きるか未設計。

### frontend-design原則による再設計案

前提（スキル: ~/workspace/custom-skills/frontend_design/SKILL.md、anthropics/skills frontend-design由来）:
目的・トーン・制約を決めてから作る、汎用的なAIっぽい見た目を避ける、タイポグラフィと色に一貫性を持たせる。
ただしクリップボード履歴ツールは「思考を止めない速さ」が本質であり、装飾より視認性・操作の短さを優先する。
以下はその判断を含めた提案であり、実装はユーザーの反応を見てからとする。

- **目的**: 貼り付け先で手を止めず、呼び出し→検索または1キー選択→貼り付け完了までを最短にする。開いている時間は数秒が正常。
- **トーン**: 静かな道具。装飾を排し、密度と階層で品位を出す。色は1アクセントのみ。OSのライト／ダークに追従。
- **制約**: 小窓（420×560目安）、キーボード完結、IME入力を邪魔しない、表示は上位25件＋検索、描画は即時。

具体案:
1. **見出しと説明文を消す**。開いた画面は検索行とリストだけ。使い方は初回のみの小さなヒント（フッタに1行、数回使ったら消える）と `?` キーのヘルプに逃がす。
2. **検索行を画面上端に一体化する**。枠の箱ではなく、検索アイコン＋入力＋件数表示の1行バー。フォーカス状態をアクセント色の下線で示し、クエリがあるときだけクリア操作を見せる。
3. **行の左端に1キー選択のキーを表示する**（1〜9、a〜z…）。検索クエリが空のとき有効、タイプ中は検索優先、というモードを視覚的にも示す（キーの濃淡）。
4. **行の右端に小さなメタ情報**（相対時刻、行数、使用回数）を弱い色で置く。本文は1行省略＋選択行のみ2行まで展開、またはツールチップで全文。似た行の見分けを助ける。
5. **カーソル行は背景の面で示し、選択（まとめ対象）はチェックと左端の帯で分ける**。枠線に頼らない。上下移動に追従する最小限のモーション（装飾ではなく現在位置の追跡補助）。
6. **並び替えはフッタの小さな状態表示＋キー切替**（例: TabまたはCtrl+Tabで新しい順／よく使う順／定型文）。ピルボタンの常時主張をやめる。
7. **フッタに状態を1行**。監視中／停止、件数、モード（通常／FIFO）、主要キーのヒントを小さく置く。トレイアイコン変化と対応させる。
8. **タイポグラフィ**: 本文は読みやすい日本語フォント、コード片は等幅で判別できるよう、行内容に応じた自動切替はしない（予測可能性優先）。数字（キー、時刻、回数）は等幅寄りで揃える。色はCSS変数で一元管理し、アクセントはカーソルとフォーカスのみに使う。
9. **空状態と0件状態を設計する**。履歴なし: 「コピーするとここに溜まります」の1行。検索0件: クエリと「Escでクリア」を示す。

比較用モック: [pita-ui-redesign-mock.png](sandbox://workspace/pita-ui-redesign-mock.png)（現UIスクショと並べて確認できる提案モック。実装ではない）

## 6. 設定の量と初期値の思想

- **クリボー**: 設定項目は非常に多い（基本動作、メイン画面、フォント、保存、定型文、表示制御、ツールチップ、配色、ホットキー、FIFO/LIFO、検索など）。ただし2.3.0で初期値を大きく見直した。理由は「初回起動後に多くの設定変更が必要で、設定を終える前に使うのをやめる利用者がいた」ため。自動貼り付けON、履歴上限108→10,000、表示36→25、検索ボックス表示ON等、「設定しなくても使える」方向へ転換した。
出典: https://chigusa-web.com/en/info/clibor-2-3-0/
- **Ditto**: Optionsは9タブ前後＋Advancedダイアログ。「入れた瞬間から全部入りで動く。細部は全部設定で逃がす」思想で、20年分の設定が蓄積し発見性が犠牲になっている。既定有効は自動起動、500件、Find As You Type、貼り付けで先頭移動等。LAN受信がインストール版で既定ONなのは安全側でない既定の代表例。
出典: https://suefrantz.com/2017/08/29/ditto-clipboard-manager-windows/ 、https://www.edgedrop.app/blog/is-ditto-clipboard-manager-safe
- **CopyQ**: 既定有効は保存、Enter貼り付け、secret無視、200件上限。全体ショートカット、暗号化、プレーン貼り付け、ピン留め割当は後付け。「安全側の自動保存＋貼り付け即時、便利機能は自分で組み立てる」思想で、学習曲線の急さが繰り返し指摘される。
出典: https://copyq.readthedocs.io/en/latest/faq.html 、https://omnifeed.com/products/copyq/

判断: pitaはクリボー2.3.0の教訓を最初から取る。初期値だけで主要作業が完結し、設定は「呼び出しキー、表示位置、自動貼り付け、除外、件数」程度に絞る。設定項目の追加は、同じ不満が2回出てからにする。

## 7. 弱点・不満のまとめ

- **クリボー**: 画像・HTML非対応、同期なし、設定の多さと慣れ、Ctrl2回押しの衝突（他アプリ、リモートデスクトップ、ピンチ誤反応）、自動貼り付けの環境依存失敗、ポータブル版の配置場所とSmartScreen、migemo導入の煩雑さ、Mac版は別系統で機能差あり。
出典: https://cg-method.com/work-tools/windows-clipboard-history-vs-clibor/ 、https://chigusa-web.com/clibor/download/
- **Ditto**: LAN同期のセキュリティ（既定パスワード、インストール版はTCP 23443待ち受け既定ON）、平文DB、除外フォーマット対応がnightly止まり、フォーカス依存の貼り付け失敗、管理者権限アプリで効かない、クラッシュ・キャプチャ停止報告、open issue約800件、安定版は2025-09-27が最新で修正がnightlyに滞留、Windows専用、UIの古さ。
出典: https://www.edgedrop.app/blog/is-ditto-clipboard-manager-safe 、https://github.com/sabrogden/Ditto/releases
- **CopyQ**: 複雑さ・学習コスト・古風なUI、クラウド同期なし（フォルダ同期の自前運用のみ）、スマホなし、WindowsでCLI出力やトレイ復元の既知問題、macOS未署名でAccessibility権限の再付与、Waylandで貼り付け非対応・監視に拡張必須、大量アイテム・画像でメモリ悪化、secret形式を付けないアプリからは平文履歴に入る。開発自体は活発（17.0.0、2026年10月、スター12,833）。
出典: https://copyq.readthedocs.io/en/latest/known-issues.html 、https://github.com/hluk/CopyQ/releases/tag/v17.0.0

共通の弱点は「設定と環境依存トラブルの多さ」「平文保存が既定」「初回体験のセットアップ必須化」である。pitaの差別化はここに置ける。

## 8. pitaに取り入れる／入れない判断とロードマップ

### 取り入れる（優先順位付き）

実装済み: キーボード操作（↑↓/Enter/Esc）、使用頻度順切替、OSクリップボード自動監視（Tauriプラグイン、500msポーリング）、Ctrl+Shift+V呼び出し、コピー後ウィンドウを隠して戻る挙動。

次に実装すべき最大3つ（理由付き）:

1. **除外ルール＋一時停止（CopyQのsecret既定無視を土台）**
理由: 自動監視が入った時点で、パスワード等が履歴に残る危険が現実になった。Dittoの平文DB＋除外未対応が比較記事で低評価（Password safety 2/5）なのに対し、CopyQはsecret形式の既定無視を最初から持つ。pitaは「ExcludeClipboardContentFromMonitorProcessing／CanIncludeInClipboardHistory=0等の形式を黙って無視＋監視一時停止キー＋アプリ名／正規表現除外」を、機能追加より先に入れるべきである。信頼の土台であり、後付けすると既存履歴の汚染が残る。
2. **UI再設計（説明文削除、検索バー一体化、1キー選択表示、メタ情報、フッタ状態）**
理由: 現UIは開くたびに説明文が視界に入り、最短経路が1手長く、行の見分けもつかない。3製品の寄り添いは往復の短さと予測可能性であり、ここがpitaの体感品質を決める。frontend-design原則で目的・トーン・制約を固定し、装飾ではなく視認性と操作の短さに投資する。モックで比較してから実装する。
3. **定型文（ピン留め＋グループの最小形）**
理由: 定型文を一級市民にするのはクリボーだけで、Ditto/CopyQはグループ／タブ流用で手間と指摘される。日常の定型連絡・住所・コマンドは履歴の流れに埋もれるため、削除免除＋上位固定＋メモ検索の最小形から入れる。CSV入出力とマクロは後段。

その後のロードマップ:
4. 自動貼り付け（既定ON＋Alt逆転＋送信キー／待ち時間設定）。誤貼り付け対策とセット。
5. 表示位置3択（caret／cursor／前回位置）と画面内収容。
6. FIFO連続貼り付け（キュー表示・途中編集・連結・1件戻すまで含める）。
7. migemo同梱の検証（辞書サイズ、検索速度、IMEとの競合）。
8. 保存の暗号化とバックアップ（世代バックアップ、エクスポート）。
9. ダブルCtrl（低レベルフック、実験機能として設定で有効化）。

### 入れないもの

- **スクリプトAPI・CLI・アドイン**（CopyQ/Ditto）: 多機能化はコンセプトに反する。変換が必要になったら、明示操作の整形として最小限から再検討する。
- **LAN同期・ネットワーク共有**（Ditto）: セキュリティ既定値の事故が実証済み。個人用途では不要。
- **画像・HTML・任意形式の保存**（Ditto/CopyQ）: テキスト専念で速さとDB肥大回避を取る。必要になったら再検討。
- **タブ・タグ・ノート等の整理機能一式**（CopyQ）: 検索、頻度順、定型文で足りる。整理を頑張らせない。タブ＝ポリシー境界の思想だけ、定型文と履歴の分離として借りる。
- **自動変換・整形の強制**（クリボーの自動整形等）: 任意の明示操作なら将来検討するが、自動ではやらない。
- **見た目の高度なカスタマイズ**（CopyQ/Dittoのテーマ群）: ライト／ダーク追従と1アクセントで足りる。
- **設定項目の際限ない増殖**: 同じ不満が2回出てから足す。

## 出典一覧（確認日: 2026-12-18）

クリボー（公式中心）:
- https://chigusa-web.com/clibor/
- https://chigusa-web.com/clibor/feature/
- https://chigusa-web.com/clibor/howto/basic1/
- https://chigusa-web.com/clibor/howto/basic2/
- https://chigusa-web.com/clibor/howto/basic3/
- https://chigusa-web.com/clibor/howto/fifo-lifo/
- https://chigusa-web.com/clibor/howto/keyboard/
- https://chigusa-web.com/clibor/howto/settings/
- https://chigusa-web.com/clibor/apply/advanced1/
- https://chigusa-web.com/clibor/apply/advanced3/
- https://chigusa-web.com/clibor/apply/advanced4/
- https://chigusa-web.com/clibor/apply/advanced5/
- https://chigusa-web.com/clibor/history/
- https://chigusa-web.com/clibor/download/
- https://chigusa-web.com/clibor/qa/data-security/
- https://chigusa-web.com/clibor/terms/
- https://chigusa-web.com/en/info/clibor-2-3-0/
- https://forest.watch.impress.co.jp/docs/news/554597.html
- https://forest.watch.impress.co.jp/docs/review/20120120_506305.html
- https://forest.watch.impress.co.jp/docs/news/2139742.html
- https://cg-method.com/work-tools/windows-clipboard-history-vs-clibor/
- https://www.r-jc.jp/news-blog/9480/clibor%E3%81%AE%E4%BD%BF%E3%81%84%E6%96%B9%E5%AE%9A%E5%9E%8B%E6%96%87fifo%E6%AD%A3%E8%A6%8F%E8%A1%A8%E7%8F%BE%E3%81%A8win-v%E3%81%A8%E3%81%AE%E9%81%95%E3%81%84/

Ditto:
- https://github.com/sabrogden/Ditto
- https://github.com/sabrogden/Ditto/wiki
- https://github.com/sabrogden/Ditto/wiki/Scripting
- https://github.com/sabrogden/Ditto/wiki/Copy-Buffers
- https://github.com/sabrogden/Ditto/releases
- https://github.com/sabrogden/Ditto/issues/1190
- https://ditto-cp.sourceforge.io/
- https://deepwiki.com/sabrogden/Ditto/1.2-features
- https://deepwiki.com/sabrogden/Ditto/2.2.2-options-and-configuration
- https://www.edgedrop.app/blog/is-ditto-clipboard-manager-safe
- https://www.edgedrop.app/blog/choose-ditto-if-these-things-matter-more
- https://www.makeuseof.com/ditto-open-source-clipboard-manager-windows/
- https://omnifeed.com/products/ditto/
- https://gigazine.net/gsc_news/en/20240414-ditto-clipboard-manager/

CopyQ:
- https://github.com/hluk/CopyQ
- https://hluk.github.io/CopyQ/
- https://copyq.readthedocs.io/en/latest/basic-usage.html
- https://copyq.readthedocs.io/en/latest/tabs-and-items.html
- https://copyq.readthedocs.io/en/latest/faq.html
- https://copyq.readthedocs.io/en/latest/keyboard.html
- https://copyq.readthedocs.io/en/latest/password-protection.html
- https://copyq.readthedocs.io/en/latest/known-issues.html
- https://copyq.readthedocs.io/en/latest/command-examples.html
- https://copyq.readthedocs.io/en/latest/pin-items.html
- https://github.com/hluk/CopyQ/blob/master/docs/security.rst
- https://github.com/hluk/CopyQ/releases/tag/v17.0.0
- https://github.com/hluk/copyq-commands
- https://omnifeed.com/products/copyq/

未確認事項:
- クリボーのAND/OR検索の明示仕様
- DittoのSupported Types既定に画像が含まれるか（記事間で不一致）
- CopyQの重複処理の正確な仕様、検索がノート／タグを対象にするか、一致ハイライトの現行仕様
- 3製品とも表示速度の定量ベンチマークなし

# ニーズ調査: star獲得のためのポジション見極め

作成: 2026-12-19。英語圏（Hacker News、GitHub issues Ditto/CopyQ、Microsoft公式）、
日本語圏（クリボー公式、窓の杜、Zenn、Qiita、note）、競合star数を調べた。
頻度・強さは統計ではなく、同一テーマの反復・継続期間・乗り換え影響からの定性評価。
推測は推測と明記する。

## 結論（先に）

pitaが取るべきポジション:

> **クリボーの操作感（Ctrl2回押し・FIFO・定型文）のまま、画像履歴・IME安定・
> secret除外・オープンソースを足した、Windows専用の軽量クリップボード道具。**

「クリボーの使い勝手をオープンソースで」だけでは弱い。日本語圏で確認できた不満は
「クリボーが悪い」ではなく「操作感を維持したまま、画像・現代的UI・IME安定性・
セキュリティ・継続性を足してほしい」という形だった。英語圏でも核は同じで、
①秘密を残さない ②Win+Vより長く残る ③即検索 ④書式なし貼り付け ⑤軽い、の5点。
pitaはこの両方に既に多く答えている。足りないのは主に**露出経路（配布）**と
**実測値の公開**、そして**migemo相当**と**secret形式除外**の完成である。

## ニーズ優先順位（日英統合）

| 順位 | ニーズ | 根拠の強さ | pitaの状態 |
|---|---|---|---|
| 1 | パスワード・秘密を残さない（secret形式の自動除外、アプリ除外、一時停止、暗号化） | 英語圏最強。Ditto平文DBで社内利用禁止・CopyQ移行の事例 | 文字列ヒューリスティック除外＋一時停止＋DPAPI暗号化あり。secret形式除外は未実装 |
| 2 | 画像＋テキスト履歴の一元化 | 日本語圏最強。クリボーはテキスト専用でWin+V併用を強いられる | 画像履歴あり（PNG、サムネイル、最大20件） |
| 3 | Win+Vの上限（25件・再起動で消える・検索なし）を超える大量・永続履歴と即検索 | 日英共通。サードパーティを使う最大の理由 | 10,000件、タイプ即検索あり |
| 4 | 定型文を独立管理（グループ・メモ・検索・CSV移行・マクロ） | 日本語圏で履歴より主目的の層が目立つ | グループ・メモ・CSV入出力あり。マクロ未実装 |
| 5 | 日本語IMEで壊れない（確定Enter誤爆、IME切替クラッシュ、文字化け） | 件数は中、発生時の強さは最大 | IME変換中キー無視を実装済み。実機IME未検証 |
| 6 | FIFO/LIFOと状態フィードバック | クリボー代替の必須条件 | クリボー式Ctrl+V横取り実装済み。実機未検証 |
| 7 | 書式なし貼り付けを確実に・既定に | 英語圏で強い日常摩擦 | テキスト専用なので概念なし。画像はそのまま |
| 8 | 常駐しても軽い（実測値で示す） | 開発者層で顕著 | 未計測。実測公開が差別化になる（推測） |
| 9 | 初期設定の分かりやすさ、ホットキー誤爆対策 | クリボーの設定の多さへの不満が反復 | 初回ヒント、キー一覧あり |
| 10 | 同期（ただし全部クラウドは避けたい） | 中。定型文・設定だけ同期の需要 | 未実装。全面同期は避けるべき（推測） |
| 11 | 導入の信頼性（署名、Store、OSS、継続性） | 中〜強い。SmartScreen警告への説明 | MIT・OSS。署名なし、winget等未登録 |
| 12 | migemo相当（ローマ字で日本語検索、追加DLLなし） | 日本語圏の明確な差別化候補（推測） | 未実装（要件では不要と決定済み。要再検討） |

## 英語圏の根拠

- Ditto: パスワード安全コピーのissueが2021年から継続。平文SQLiteを理由に
  社内セキュリティ部門から利用を止められた事例、CopyQ移行、TPM/Windows Hello解錠要望。
  https://github.com/sabrogden/ditto/issues/109
  https://github.com/sabrogden/Ditto/issues/657
- CopyQ: ブラウザ拡張からコピーしたパスワードが履歴に出る問題。
  https://github.com/hluk/CopyQ/issues/1068
  公式セキュリティ文書: 秘密マークは既定で保存しないが、保存済みは暗号化なしでは平文。
  https://github.com/hluk/CopyQ/blob/master/docs/security.rst
- Win+V: 25件上限、ピン以外は再起動で消える（Microsoft公式）。
  https://www.microsoft.com/en-gb/windows/tips/clipboard-history
- 検索・書式なし貼り付けの評価（Hacker News）。
  https://news.ycombinator.com/item?id=39878752
- Dittoスター付きフィルター要望の反復と2026年のPR対応。
  https://github.com/sabrogden/Ditto/pull/1098
- 同期要望と制約（CopyQ）。
  https://github.com/hluk/CopyQ/issues/1234
- Redditは今回直接引用できる本文を取得できなかったため含めていない。

## 日本語圏の根拠

前提修正: クリボーは更新停滞していない。2026-09-05にMicrosoft Store版2.4.0公開。
不満の中心は個人開発依存・閉鎖性・継続性（推測）。
https://chigusa-web.com/clibor/
https://pc-k.co.jp/clipnote-alternative-clibor-emoji-fix-guide/

- 画像対応希望で自作に進んだ事例、Win+V併用の不満。
  https://note.com/old_house/n/n5f6f37fdccf2
  https://cg-method.com/work-tools/windows-clipboard-history-vs-clibor/
- 定型文主用途、CSV一括登録の運用（Zenn）。
  https://zenn.dev/toyokichi/articles/8edd611091d1f2
- 新規ツールCliporの訴求: 画像・テンプレート変数・AES-256-GCM・MIT。
  https://zenn.dev/hblockth/articles/windows-clipor-clipboard-manager
- 日本語検索時のクラッシュ報告（Windows側不具合とされる）。
  https://www.naporitansushi.com/clibor-japanese-search-crash/
- IME確定Enter誤爆が自作時の代表的落とし穴（Qiita）。
  https://qiita.com/taro-yamada/items/90adce965ac1b685c9ea
- FIFOを重宝する声、状態が見えにくい不満。
  https://qiita.com/kanta_claus/items/75bbd26ca44abae97da5
  https://yossense.com/clibor/
- 窓の杜レビュー（2012年、v1.2.0）: 核は定型文・検索・FIFO/LIFO・整形。
  http://forest.watch.impress.co.jp/docs/review/506305.html
- 「オープンソース化してほしい」という直接の公開要望は確認できなかった。
  OSS訴求は代替・自作ツール側に多い。信頼・継続性への期待と解釈（推測）。

## 競合star数と伸びた理由（2026-12-19確認）

| プロジェクト | 対象 | star | 直近30日 |
|---|---|---:|---:|
| p0deje/Maccy | macOS | 22,739 | +346 |
| hluk/CopyQ | Win/Mac/Linux | 12,837 | +206 |
| ayangweb/EcoPaste | macOS中心 | 7,748 | +178 |
| sabrogden/Ditto | Windows | 7,685 | +180 |
| Slackadays/Clipboard | CLI | 5,957 | +22 |
| Jeric-X/SyncClipboard | 同期型 | 5,352 | +128 |
| PasteBar/PasteBarApp | Win/Mac | 2,229 | 未確認 |

出典: 各GitHubリポジトリページ（2026-12-19クロール）、増加数はgittrend/moststarred集計。
https://github.com/p0deje/Maccy
https://github.com/hluk/CopyQ
https://github.com/sabrogden/Ditto

伸びた理由から得られる教訓:

1. **配布経路が継続流入を作る。** Dittoは7,685 starでもChocolateyだけで
   459,219ダウンロード。winget/Chocolatey/Microsoft Store/Scoop掲載が
   GitHubの話題性より効く（Windows向け）。
2. **README冒頭で価値提案を絞る。** Maccyは軽量・キーボード中心・プライバシー・
   ネイティブUI・無料OSSの5点。CopyQ/Dittoは地味でも歴史と配布網で補っている。
3. **プライバシーは全プロジェクト共通の訴求。** Ditto「No login/No cloud/
   No telemetry」、Maccyの機密形式無視、EcoPasteのトークン対策。
4. **専用型が分かりやすい。** Maccy（macOS専用）22,739、Ditto（Windows専用）定番化。
   pitaのWindows専用は弱みではない。
5. **中国語READMEとawesomeリスト掲載**がEcoPaste/SyncClipboardの急伸要因（推測）。
   英語READMEに加え、簡体字中国語READMEは検討価値がある。
6. 新規でも2年半で7,748 star（EcoPaste）は可能。見た目・プライバシー・検索の
   両立と更新頻度が効いている（推測）。

## 差別化仮説の検証

- 「クリボーの使い勝手をオープンソースで」: 土台としては正しいが、OSS化への
  直接要求は確認できず、単独では弱い。画像・IME・secret除外と束ねて初めて刺さる。
- 日本語IME対応: 件数は中だが強さ最大。「IMEで壊れない」を実機検証して
  明言できれば日本語圏の信頼材料になる。
- secret除外: 英語圏最強ニーズ。secret形式除外の完成が最大の差別化候補。
  文字列ヒューリスティックだけでは「暗号化あり」表示と同程度にしか見られない（推測）。
- 軽量: 単独の売りではなく信頼条件。メモリ・起動時間の実測公開で効く。
- 定型文: 日本語圏の柱。マクロ（日付・クリップボード差し込み）まで行くと
  クリボー・Cliporと同格になる。
- migemo相当を標準搭載: クリボーは別途DLL配置が必要。追加作業なしで
  ローマ字検索できれば明確な差別化（推測）。要件決定（migemo不要）の再検討材料。

## 提案: 優先順位付きアクション

公開前（必須）:
1. Windows実機確認（Ctrl2回押し、FIFO Ctrl+V、IME、自動貼り付け）
2. README冒頭の価値提案を5点に絞る（Maccy型）＋スクショ/GIF
3. メモリ・起動時間の実測をREADMEに載せる

公開直後:
4. winget / Chocolatey / Scoop への登録（配布経路が最大の流入源）
5. Zenn記事（日本語圏）→ Show HN / Reddit r/windows（英語圏）の順で露出
6. 簡体字中国語READMEとawesome系リスト掲載の検討

機能（ニーズ順）:
7. secret形式除外（ExcludeClipboardContentFromMonitorProcessing等）の完成
8. 定型文マクロ（日付・時刻・クリップボード差し込み）
9. migemo相当の標準搭載を再検討
10. 定型文・設定のみの選択的同期/暗号化バックアップ（履歴全面同期はしない）

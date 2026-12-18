# pita の構造図解 — 所有者向け

作成: 2026-12-18。この文書は、Rust（ラスト）や Tauri（タウリ）を知らなくても
「pita の中身がどうなっているか」「何か変えたいとき、どこを触ればいいか」が
分かるように書いた地図です。実際のコードを読んで書いています。

関連文書:

- 何を作るか・作らないか: [requirements.md](requirements.md)（要件定義）
- クリボー・Ditto・CopyQ との比較: [comparison.md](comparison.md)
- Windows でビルドする手順: [windows-build.md](windows-build.md)
- アップデートの仕組み: [updater.md](updater.md)

---

## 1. まず全体像 — pita は「2つの部屋」でできている

pita は1つのアプリですが、中は大きく2つに分かれています。

| 部屋 | 担当 | 使っている技術 | たとえ |
|---|---|---|---|
| **画面側**（フロントエンド） | 見た目、検索、履歴の管理、設定 | React + TypeScript | お店の店頭。客（あなた）が触る場所 |
| **裏側**（バックエンド） | Windows との直接のやり取り | Rust | お店の裏方。店頭からは見えない作業をする |

- **React（リアクト）**: 画面を作るための道具。Web サイトを作る技術と同じものです。
- **TypeScript（タイプスクリプト）**: 画面側のプログラム言語。JavaScript に「型のチェック」を足したもの。
- **Rust（ラスト）**: 裏側のプログラム言語。速くて堅いのが特徴です（§7）。
- **Tauri（タウリ）**: この2つを1つの Windows アプリに束ねる枠組み。
  画面表示には Windows 標準の WebView（Edge の表示エンジン）を使います。

なぜ分かれているかというと、**ブラウザの技術（画面側）だけではできないことがある**からです。
たとえば「Ctrl キーを2回押したら呼び出す」「他のアプリに Ctrl+V を送る」は、
Windows の深いところを触る必要があり、画面側の技術では届きません。
そこを裏側（Rust）が担当します。逆に、履歴の検索や並び替えのような
「頭脳」の仕事は、書きやすく直しやすい画面側に寄せてあります。

### 全体図

```mermaid
flowchart TB
    subgraph WIN["Windows（あなたのPC）"]
        OTHER["他のアプリ<br/>メモ帳・ブラウザ・Excel など"]
        CLIP["クリップボード<br/>（コピーした内容の一時置き場）"]
        KEY["キーボード"]
    end

    subgraph PITA["pita"]
        subgraph RUST["裏側（Rust） src-tauri/"]
            HOOK["Ctrl 2回押しの見張り<br/>（低レベルキーボードフック）"]
            LISTEN["クリップボード変化の通知<br/>（WM_CLIPBOARDUPDATE）"]
            PASTE["自動貼り付け<br/>（Ctrl+V を代わりに送る）"]
            DPAPI["履歴の暗号化<br/>（Windows DPAPI）"]
            WINCTL["ウィンドウの表示・非表示・位置"]
        end
        subgraph FRONT["画面側（React） src/"]
            UI["履歴リスト画面<br/>検索バー＋リスト"]
            BRAIN["履歴の頭脳<br/>追加・検索・並び替え・まとめ貼り"]
            EXCLUDE["除外ルール<br/>パスワード等を記録しない"]
            STORE["保存<br/>localStorage へ"]
        end
    end

    KEY -->|"Ctrl 2回押し"| HOOK
    HOOK --> WINCTL
    WINCTL -->|"表示する"| UI
    OTHER -->|"コピー"| CLIP
    CLIP -->|"変化を通知"| LISTEN
    LISTEN -->|"clipboard-changed"| BRAIN
    BRAIN --> EXCLUDE
    EXCLUDE -->|"問題なければ"| STORE
    UI --> BRAIN
    BRAIN -->|"選んだ内容を書き込む"| CLIP
    UI -->|"貼って"| PASTE
    PASTE -->|"Ctrl+V"| OTHER
    STORE <-->|"暗号化・復号を頼む"| DPAPI
```

---

## 2. データの流れ — コピーから貼り付けまで

普段の使い方を、裏側で何が起きているか順に追います。

### ① コピーする（履歴に溜まる）

```mermaid
sequenceDiagram
    participant あなた
    participant 他のアプリ
    participant クリップボード
    participant pita画面側
    participant 保存先

    あなた->>他のアプリ: 文章を選択して Ctrl+C
    他のアプリ->>クリップボード: 内容を置く
    クリップボード->>pita裏側: 変わったよ（WM_CLIPBOARDUPDATE）
    pita裏側->>pita画面側: clipboard-changed
    pita画面側->>クリップボード: 内容を読む
    pita画面側->>pita画面側: 除外ルールで点検<br/>（パスワードらしくないか、一時停止中でないか）
    pita画面側->>保存先: 履歴に追加して保存（暗号化あり）
```

ポイント:

- pita は Windows の**イベント通知（WM_CLIPBOARDUPDATE）**でコピーの瞬間を知ります。
  裏側（Rust）のメッセージ専用ウィンドウが通知を受け、画面側へ知らせます。
  変化がない間は何もしないので、旧来の0.5秒ポーリングより軽く、取りこぼしもありません。
  イベント登録に失敗した場合だけ、画面側がポーリングにフォールバックします。
- 覗いた内容はまず**除外ルール**（`src/lib/exclude.ts`）を通ります。
  パスワードらしい文字列、秘密鍵、API トークン、6桁の認証コードなどは記録しません。
  監視を一時停止しているときも記録しません。
- 同じ内容をもう一度コピーしたら、履歴に2件並ぶのではなく、
  **既存の1件が先頭に移動して使用回数が増えます**。
- テキストは最大10,000件、画像は最大20件まで保持します。
  画面に一度に出すのは上位25件で、残りは検索で届きます。
- 保存先は **localStorage**（ブラウザ技術の小さな保管庫）です。
  Windows 版では、保存する前に裏側（Rust）に頼んで
  **DPAPI**（Windows 標準の暗号化。あなたの Windows ユーザーに紐づく）で暗号化します。
  ファイルを持ち出しても、他のユーザーや他の PC では読めません。

### ② 呼び出す

- **Ctrl キーを2回押す**と、pita の小窓が出ます。もう一度2回押すと隠れます。
  これは裏側（Rust）の「低レベルキーボードフック」という仕組みで、
  Windows 全体のキー入力を見張っています。400ミリ秒以内の2回押しだけを拾い、
  間に他のキーが押されたら取り消すので、普通の Ctrl+C などでは誤爆しません。
- 代替として **Ctrl+Shift+V** でも出ます。
- 出る位置は「カーソル近く（既定）／画面中央／前回位置」から選べます。

### ③ 探して選ぶ

- 出た直後から、そのまま文字を打つと検索が始まります（タイプ即検索）。
  本文だけでなく、定型文のメモやグループ名も検索対象です。空白で区切ると AND 条件。
- ↑↓キーで移動、Enter で決定。Alt+数字・文字キーで直接選ぶこともできます。
- 並び替えは「新しい順／よく使う順／定型文」。
- 複数選んで「まとめ貼り」（コピーした順に改行でつないで1回で貼る）や、
  「FIFO 連続貼り付け」（コピーした順に1件ずつ貼っていく）もできます。
  FIFO は First In First Out の略で、「先に入れたものから先に出す」という意味です。

### ④ 貼り付ける

```mermaid
sequenceDiagram
    participant あなた
    participant pita画面側
    participant クリップボード
    participant pita裏側
    participant 貼り付け先アプリ

    あなた->>pita画面側: Enter（決定）
    pita画面側->>クリップボード: 選んだ内容を書き込む
    pita画面側->>pita裏側: 隠れて、貼って
    pita裏側->>pita裏側: 小窓を隠す
    Note over pita裏側: 90ミリ秒待つ<br/>（フォーカスが戻るのを待つ）
    pita裏側->>貼り付け先アプリ: Ctrl+V を送る
    貼り付け先アプリ->>クリップボード: 内容を取り出して貼る
```

- 決定すると、選んだ内容をクリップボードに書き込み、小窓が隠れて、
  裏側が貼り付け先アプリに **Ctrl+V を代わりに送ります**（自動貼り付け、既定ON）。
- Alt キーを押しながら決定すると、貼らずにコピーだけして戻ります（クリボー式の逆転）。

---

## 3. 画面側と裏側の役割分担

### 画面側（React / TypeScript）— `src/` フォルダ

「頭脳」と「見た目」はほぼ全部こちらです。

| ファイル | 役割 |
|---|---|
| `src/main.tsx` | 起動の入口。画面を描き始める |
| `src/App.tsx` | 画面の組み立て（履歴画面＋アップデート通知バナー） |
| `src/components/ClipboardHistory.tsx` | **履歴画面の本体**（約800行）。リスト表示、キー操作、設定パネル、クリップボード変化イベントの受信もここ |
| `src/components/ClipboardHistory.css` | 履歴画面の見た目（色、余白、ライト/ダーク） |
| `src/components/UpdateBanner.tsx` | 新しいバージョンがあるときの通知バナー |
| `src/lib/history.ts` | **履歴の頭脳**。追加、検索、並び替え、まとめ貼りの連結、1キー選択、相対時刻表示 |
| `src/lib/exclude.ts` | 除外ルール（パスワード等を記録しない判定） |
| `src/lib/clipboard.ts` | OS のクリップボードとの橋渡し。裏側への依頼（隠れる、貼る、表示位置）もここから |
| `src/lib/storage.ts` | 履歴の保存と読み込み（暗号化は裏側に依頼） |
| `src/lib/backup.ts` | バックアップの書き出し／読み込み（パスフレーズ暗号化つき） |
| `src/lib/fifo.ts` | FIFO 連続貼り付けのキュー（順番待ちの列） |
| `src/lib/position.ts` | 表示位置の計算（画面からはみ出さない寄せ方） |
| `src/lib/update.ts` | アップデート検知（GitHub Releases を確認） |
| `src/lib/*.test.ts` | 上記の自動テスト。`npm test` で実行 |

### 裏側（Rust）— `src-tauri/` フォルダ

Windows と直接話す仕事だけを担当します。ファイルは実質2つです。

| ファイル | 役割 |
|---|---|
| `src-tauri/src/main.rs` | 起動の入口（6行）。本体を呼ぶだけ |
| `src-tauri/src/lib.rs` | **裏側の本体**。下記の5つの仕事 |
| `src-tauri/tauri.conf.json` | アプリの設定（名前、ウィンドウサイズ 420×560、常に手前に表示、インストーラ形式） |
| `src-tauri/Cargo.toml` | 裏側が使う部品（ライブラリ）のリスト |
| `src-tauri/capabilities/default.json` | 画面側に許可する操作の一覧（クリップボードの読み書きなど）。ここにない操作は画面側からできません |

`lib.rs` の5つの仕事:

1. **Ctrl 2回押しの見張り** — Windows の低レベルキーボードフック
   （`WH_KEYBOARD_LL`）。全アプリのキー入力を横で見て、Ctrl の2回押しだけを拾います。
2. **自動貼り付け** — `SendInput` という Windows の機能で、Ctrl+V のキー入力を
   貼り付け先アプリに送ります。
3. **履歴の暗号化** — DPAPI（`CryptProtectData`）で、あなたの Windows ユーザーだけが
   読める形に暗号化・復号します。
4. **クリップボード変化の通知** — メッセージ専用ウィンドウを
   `AddClipboardFormatListener` に登録し、`WM_CLIPBOARDUPDATE` を受けたら
   画面側へ `clipboard-changed` イベントを送ります。内容の読み取りは画面側です。
5. **ウィンドウ制御** — 表示・非表示、表示位置（カーソル近く／中央／前回位置）、
   Ctrl+Shift+V の全体ショートカット登録。

画面側から裏側への依頼は5種類だけです（`lib.rs` の `invoke_handler` に登録）:

| 依頼名 | 何をするか |
|---|---|
| `hide_and_paste` | 隠れて、Ctrl+V を送る |
| `hide_window` | 位置を覚えて隠れる |
| `set_display_position` | 表示位置モードを伝える |
| `encrypt_history` | 履歴データを暗号化する |
| `decrypt_history` | 履歴データを復号する |

この5つ以外、画面側は裏側に何も頼めません。**境界がはっきりしている**のが
ブラックボックス感を消す大事なポイントです。

### プラグイン（既製品の部品）

Tauri の公式プラグインを4つ使っています。自前で書いていない部分です。

| プラグイン | 役割 |
|---|---|
| clipboard-manager | クリップボードのテキスト・画像の読み書き |
| global-shortcut | Ctrl+Shift+V の全体ショートカット |
| updater | 自動アップデート（署名鍵の設定後に有効化。現行は検知のみ） |
| process | アップデート後の再起動 |

---

## 4. 主要ファイルの地図

```
pita/
├── README.md                  ← 使い方・インストール手順
├── package.json               ← 画面側の部品リストとコマンド（npm test など）
├── index.html                 ← 画面の土台（HTML）
├── app-icon.svg               ← アプリアイコンの原稿
├── docs/                      ← ドキュメント置き場
│   ├── architecture.md        ← この文書
│   ├── requirements.md        ← 要件定義（何を作るか・作らないか）
│   ├── comparison.md          ← クリボー・Ditto・CopyQ 比較調査
│   ├── cognitive-ease-review.md ← 認知負荷（分かりやすさ）レビュー
│   ├── windows-build.md       ← Windows ビルド手順
│   └── updater.md             ← アップデートの仕組みと鍵の管理
├── src/                       ← 画面側（React / TypeScript）
│   ├── main.tsx               ← 起動の入口
│   ├── App.tsx                ← 画面の組み立て
│   ├── components/            ← 画面部品（履歴画面、通知バナー、見た目CSS）
│   └── lib/                   ← 頭脳（履歴、除外、保存、バックアップ等）＋テスト
├── src-tauri/                 ← 裏側（Rust）
│   ├── tauri.conf.json        ← アプリ設定（名前、窓サイズ、インストーラ）
│   ├── Cargo.toml             ← 裏側の部品リスト
│   ├── capabilities/          ← 画面側への許可リスト
│   └── src/
│       ├── main.rs            ← 起動の入口（6行）
│       └── lib.rs             ← 裏側の本体（約390行）
└── .github/workflows/         ← GitHub Actions（Windows ビルドの自動実行）
    └── windows-build.yml
```

規模感: 画面側の自前コードは約3,000行（テスト含む）、裏側は約390行。
**裏側は全体の1割強**です。Rust を知らなくても、pita の大半は
画面側の TypeScript でできています。

---

## 5. なぜ Tauri / Rust を選んだか

選定の経緯は要件定義と比較調査（docs/requirements.md、docs/comparison.md）にあります。要点:

- **Windows 専用でよい**（所有者の回答）。Mac 対応を捨てた分、
  Ctrl 2回押しのような Windows 固有の仕組みを正面から使えます。
- **常駐して邪魔をしない軽さ**が要る。クリップボード履歴ツールは
  一日中起動しっぱなしなので、メモリと起動の軽さが効きます。
  Tauri は Windows 標準の WebView を使うため、Chrome を丸ごと同梱する
  Electron（エレクトロン）方式より小さく軽くなります。
- **画面は Web 技術で速く作れる**。履歴リストのような画面は React が得意で、
  見た目の調整も CSS で素早く回せます。
- **OS の深いところは Rust で堅く**。キーボードフックやキー送信は
  間違えると他アプリに迷惑をかける場所です。Rust はコンパイル時
  （プログラムを機械語に翻訳する時点）にメモリ周りの間違いをほぼ潰せるので、
  「実行中に突然落ちる」事故が起きにくい言語です。
- クリボーはソース非公開のため真似は仕様・使い勝手のみ（クリーンルーム）。
  Ditto・CopyQ は GPL ライセンスのためコードは流用せず、機能アイデアのみ参考にしています。

Rust が難しいと言われるのは、所有権・借用という独特のルールで
コンパイラ（翻訳係）に細かく怒られるからです。ただ、それは
「事故る前に止めてくれる」ということでもあります。
pita の裏側は約390行と小さいので、読む・直す範囲も限られています。

---

## 6. 変更したいとき、どこを触るか早見表

| 変えたいこと | 触る場所 |
|---|---|
| 色・余白・文字サイズなど見た目 | `src/components/ClipboardHistory.css` |
| 画面の文言（ヒント、空状態の案内など） | `src/components/ClipboardHistory.tsx` |
| 検索の仕様（AND条件、対象範囲） | `src/lib/history.ts` の `searchHistory` |
| 履歴の上限件数・表示件数 | `src/lib/history.ts` の `MAX_HISTORY` / `DISPLAY_LIMIT` / `MAX_IMAGES` |
| 並び替えの種類や順序 | `src/lib/history.ts` の `sortHistory` |
| 除外ルール（何を記録しないか） | `src/lib/exclude.ts` |
| クリップボード監視の仕組み | 裏側 `src-tauri/src/lib.rs` の `clipboard_listener`（通知）と画面側 `ClipboardHistory.tsx` の受信処理 |
| まとめ貼りのつなぎ方 | `src/lib/history.ts` の `joinForPaste` |
| FIFO 連続貼り付けの挙動 | `src/lib/fifo.ts` |
| バックアップ形式 | `src/lib/backup.ts` |
| アップデート検知の挙動 | `src/lib/update.ts`、`src/components/UpdateBanner.tsx` |
| Ctrl 2回押しの間隔（400ミリ秒） | `src-tauri/src/lib.rs` の `DOUBLE_PRESS_MS` |
| 代替ショートカット（Ctrl+Shift+V） | `src-tauri/src/lib.rs` の `run()` 内 |
| 自動貼り付けの待ち時間（90ミリ秒） | `src-tauri/src/lib.rs` の `hide_and_paste` |
| 表示位置の計算 | `src-tauri/src/lib.rs` の `position_for_show`（画面側の写しは `src/lib/position.ts`） |
| ウィンドウサイズ・常に手前 | `src-tauri/tauri.conf.json` |
| アプリ名・バージョン・インストーラ | `src-tauri/tauri.conf.json`（バージョンは `src/lib/update.ts` の `APP_VERSION` と揃える） |
| 画面側に新しい OS 操作を許可する | `src-tauri/capabilities/default.json` に権限を追加 |
| 画面側→裏側の新しい依頼を増やす | `src-tauri/src/lib.rs` にコマンド追加＋`invoke_handler` 登録、画面側 `src/lib/clipboard.ts` から呼ぶ |
| インストーラ・CI ビルド | `.github/workflows/windows-build.yml` |
| アイコン | `app-icon.svg` を差し替えて再生成 |

変更したら確認すること:

- 画面側を触ったら `npm test`（自動テスト）と `npm run build`、`npm run lint`
- 裏側を触ったら Windows ビルド（GitHub Actions か実機）。
  Rust 側はこの開発環境ではコンパイル確認できないため、CI の結果が正です
- 仕様が変わったら `docs/requirements.md` も直す（要件と実装をずらさない約束）

---

## 7. 正直な未検証点

この文書を書いた時点で、まだ確かめられていないことです。

- Windows 実機での動作（Ctrl 2回押し、自動貼り付け、画像履歴）は未検証です。
  GitHub Actions の Windows ビルドが通ることと、実機で気持ちよく使えることは別です。
- 履歴10,000件＋画像20件での保存速度・容量は未計測です。
- アップデートの自動適用（第2段階）は署名鍵の設定待ちで、現行は検知と通知のみです。
- 除外ルールは文字列の見た目による判定です。Windows の
  「監視対象から除外」形式情報は現在のプラグインでは受け取れないため、
  形式ベースの無視は未実装です（`src/lib/exclude.ts` の冒頭コメント参照）。

---

## 8. 用語集（初出の平易な説明）

| 用語 | 意味 |
|---|---|
| クリップボード | コピーした内容が一時的に置かれる、Windows 共通の置き場 |
| フロントエンド／バックエンド | 画面側／裏側のこと |
| React | 画面を作るための道具（Web 技術） |
| TypeScript | 画面側の言語。JavaScript に型チェックを足したもの |
| Rust | 裏側の言語。速くて、メモリ事故をコンパイル時に潰せる |
| Tauri | 画面側と裏側を1つのデスクトップアプリに束ねる枠組み |
| WebView | アプリの中で Web ページを表示する部品。Windows では Edge のエンジン |
| コンパイル | プログラムを機械が実行できる形に翻訳すること |
| ポーリング | 変化がないか、定期的に覗きに行く方式。pita はイベント通知方式で、ポーリングは失敗時のフォールバックのみ |
| フック | OS の処理の途中に割り込んで通知をもらう仕組み |
| DPAPI | Windows 標準の暗号化。ログインユーザーに紐づく |
| localStorage | ブラウザ技術の小さな保管庫。pita の履歴の保存先 |
| FIFO | 先に入れたものから先に出す順序。コピーした順に貼るモード |
| プラグイン | 既製品の部品。Tauri 公式のものを使っている |
| CI（GitHub Actions） | コードを push すると自動でビルド・テストが走る仕組み |

# pita の構造図解 — 所有者向け

作成: 2026-12-18、更新: 2026-12-24。この文書は、Rust（ラスト）や Tauri（タウリ）を知らなくても
「pita の中身がどうなっているか」「何か変えたいとき、どこを触ればいいか」が
分かるように書いた地図です。実際のコードを読んで書いています。

pita には現在、同じ履歴ファイル（`history.dpapi`）を共有する
**Tauri版**（画面側 React + 裏側 Rust）と、**Win32直ネイティブ版＋CLI**
（`native/`、2026-12-20追加）があります。本文の図解は主に Tauri版の構造で、
native版・CLI との違いは各所に明記します。ほかに C#社内版プロトタイプ
（`csharp/`、2026-12-22作成、未push・Windows実機未検証）がありますが、
配布物ではなく社内検討用です。

現在の到達点（2026-12-21確認）: Windows CI **Run #42 成功**（両ジョブ、
nativeインストーラーのビルドとサイレントインストール／アンインストールの
スモークテスト含む）。テストは npm 389件＋native cargo 323件合格。
native artifact は 3.06MB（`pita-native-setup.exe` 949,698 bytes入り）、
Tauri版 artifact は 16.7MB。**Windows実機での動作確認は両版とも未検証**で、
Release・投稿前の関門です。

関連文書:

- 何を作るか・作らないか: [requirements.md](requirements.md)（要件定義）
- クリボー・Ditto・CopyQ との比較: [comparison.md](comparison.md)
- CLI の仕様（native版）: [cli.md](cli.md)
- native版の状態: [native-status.md](native-status.md)
- Windows でビルドする手順: [windows-build.md](windows-build.md)
- アップデートの仕組み: [updater.md](updater.md)／[native-updater.md](native-updater.md)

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
            HOOK["Ctrl 2回押し・FIFO/LIFO中のCtrl+Vの見張り<br/>（低レベルキーボードフック）"]
            LISTEN["クリップボード変化の通知<br/>（WM_CLIPBOARDUPDATE）"]
            SECRET["secret形式の判定<br/>内容を読む前に形式だけで捨てる"]
            PASTE["自動貼り付け<br/>（Ctrl+V を代わりに送る）"]
            DPAPI["履歴の暗号化<br/>（Windows DPAPI）"]
            WINCTL["ウィンドウの表示・非表示・位置<br/>トレイ常駐・自動起動・単一インスタンス"]
        end
        subgraph FRONT["画面側（React） src/"]
            UI["履歴リスト画面<br/>検索バー＋リスト"]
            BRAIN["履歴の頭脳<br/>追加・検索・並び替え・まとめ貼り"]
            EXCLUDE["除外ルール<br/>アプリ別・文字列（パスワード等）"]
            QUEUE["FIFO/LIFOキュー<br/>コピーした順／逆順に1件ずつ貼る"]
            STORE["保存<br/>history.dpapi ファイルへ"]
        end
        CLI["native版CLI<br/>履歴・定型文・キューを操作"]
    end

    KEY -->|"Ctrl 2回押し"| HOOK
    HOOK --> WINCTL
    WINCTL -->|"表示する"| UI
    OTHER -->|"コピー"| CLIP
    CLIP -->|"変化を通知"| LISTEN
    LISTEN --> SECRET
    SECRET -->|"secret形式でなければ<br/>コピー元アプリ名・タイトル付きで"| BRAIN
    BRAIN --> EXCLUDE
    EXCLUDE -->|"FIFO/LIFO収集中なら<br/>キューだけへ（履歴に残さない）"| QUEUE
    EXCLUDE -->|"問題なければ"| STORE
    UI --> BRAIN
    BRAIN -->|"選んだ内容を書き込む"| CLIP
    UI -->|"貼って"| PASTE
    QUEUE -->|"Ctrl+Vのたびに次の1件"| PASTE
    PASTE -->|"Ctrl+V"| OTHER
    STORE <-->|"暗号化・復号を頼む"| DPAPI
    CLI <-->|"同じhistory.dpapi・settings.jsonを共有<br/>世代番号＋三方マージで同期"| STORE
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
    participant pita裏側
    participant pita画面側
    participant 保存先

    あなた->>他のアプリ: 文章を選択して Ctrl+C
    他のアプリ->>クリップボード: 内容を置く（パスワードマネージャー等はsecret形式も付ける）
    クリップボード->>pita裏側: 変わったよ（WM_CLIPBOARDUPDATE）
    pita裏側->>pita裏側: secret形式の判定（内容は読まない）<br/>ExcludeClipboardContentFromMonitorProcessing等
    alt secret形式（「履歴に残すな」の意思表示）
        pita裏側-->>pita画面側: 何も知らせない（内容を読まずに捨てる）
    else 通常のコピー
        pita裏側->>pita画面側: clipboard-changed<br/>（コピー元の実行ファイル名・ウィンドウタイトル付き）
        pita画面側->>pita画面側: 一時停止中か／アプリ別除外に当たるか
        pita画面側->>クリップボード: 内容を読む
        pita画面側->>pita画面側: 文字列の除外ルールで点検<br/>（秘密鍵・既知トークン・パスワードらしい文字列・6桁コード・ユーザー指定パターン）
        alt FIFO/LIFO収集中
            pita画面側->>pita画面側: キューだけに入れる（履歴には残さない）
        else 通常
            pita画面側->>保存先: 履歴に追加して保存（DPAPI暗号化したhistory.dpapi）
        end
    end
```

ポイント:

- pita は Windows の**イベント通知（WM_CLIPBOARDUPDATE）**でコピーの瞬間を知ります。
  裏側（Rust）のメッセージ専用ウィンドウが通知を受け、画面側へ知らせます。
  変化がない間は何もしないので、旧来の0.5秒ポーリングより軽く、取りこぼしもありません。
  イベント登録に失敗した場合だけ、画面側がポーリングにフォールバックします。
- **secret形式の除外が第一の防壁**です（`src-tauri/src/clipboard_secret.rs`）。
  パスワードマネージャー等が付ける `ExcludeClipboardContentFromMonitorProcessing`、
  `Clipboard Viewer Ignore`、`CanIncludeInClipboardHistory=0` を、**内容を読む前に**
  形式だけで判定して捨てます。値が読めない場合は安全側（除外）に倒します。
  `CanUploadToCloudClipboard=0` 単独では除外しません（クラウド同期だけの拒否で、
  pita はローカル保存のみのため）。
- **アプリ別除外**（`src/lib/app-exclude.ts`）: コピー元の実行ファイル名・
  ウィンドウタイトルを指定して、そのアプリからのコピーを記録しません。
  コピー元は裏側が変化の瞬間に取得してイベントに付けます。取得できない場合は
  誤って捨てないよう素通しします。
- **文字列の除外ルール**（`src/lib/exclude.ts`）が第二の防壁です。
  秘密鍵、既知のトークン形式（GitHub/AWS/OpenAI/Slack等）、`password: …` 形式、
  6桁の認証コード、パスワードらしい単独トークン、ユーザー指定パターンは記録しません。
  監視を一時停止しているときも記録しません。
  CLI の `add` にも同じ規則が効き、`--force` でも secret除外は迂回できません
  （一時停止中だけ `--force` で記録できます）。定型文の登録は意図した登録なので除外しません。
- **FIFO/LIFO収集中のコピーはキューだけに入り、履歴には残りません**
  （所有者の決定。クリボー2.3.0の既定とは逆）。CLI の `add` も同じです。
- 同じ内容をもう一度コピーしたら、履歴に2件並ぶのではなく、
  **既存の1件が先頭に移動して使用回数が増えます**。
- テキストは最大10,000件、画像は最大20件まで保持します。
  画面に一度に出すのは上位25件で、残りは検索で届きます。
- 保存先は `%APPDATA%\com.ksshmyr.pita\history.dpapi` ファイルです
  （旧 localStorage 形式からは読み込み時に自動移行します）。
  保存する前に裏側（Rust）に頼んで
  **DPAPI**（Windows 標準の暗号化。あなたの Windows ユーザーに紐づく）で暗号化します。
  ファイルを持ち出しても、他のユーザーや他の PC では読めません。
  Tauri版・native版GUI・CLI が同じ場所・同じ形式を共有します。

### ② 呼び出す

- **Ctrl キーを2回押す**と、pita の小窓が出ます。もう一度2回押すと隠れます。
  これは裏側（Rust）の「低レベルキーボードフック」という仕組みで、
  Windows 全体のキー入力を見張っています。400ミリ秒以内の2回押しだけを拾い、
  間に他のキーが押されたら取り消すので、普通の Ctrl+C などでは誤爆しません。
- 代替として **Ctrl+Shift+V** でも出ます（呼び出しキーは変更可能。
  Ctrl 2回押しの有効／無効と間隔も設定できます）。
- 出る位置は「カーソル近く（既定）／画面中央／前回位置」から選べます。
- ×ボタンでは終了せずトレイに常駐します。終了はトレイメニューから。
  自動起動は既定で有効（オフにした選択は更新後も保持）で、単一インスタンスです。

### ③ 探して選ぶ

- 出た直後から、そのまま文字を打つと検索が始まります（タイプ即検索）。
  本文だけでなく、定型文のメモやグループ名も検索対象です。空白で区切ると AND 条件。
- ↑↓キーで移動、Enter で決定。Alt+数字・文字キーで直接選ぶこともできます。
- 並び替えは「新しい順／よく使う順／定型文」。
- 複数選んで「まとめ貼り」（コピーした順に改行でつないで1回で貼る）や、
  「FIFO/LIFO 連続貼り付け」（1件ずつ貼っていく）もできます。
  FIFO は First In First Out の略でコピーした順、LIFO はその逆順です。
  開始キーは既定 **Ctrl+Shift+F（FIFO）／Ctrl+Shift+L（LIFO）** で、両版とも変更可能
  （3用途のキーは互いに重複できません）。履歴から選んで積む方法と、
  モード開始後にコピーして集める方法（集めた分は履歴に残らない）があります。
  定型文はエディタ・CSV入出力（UTF-8/Shift_JIS）・狭いマクロ
  （日付・時刻・クリップボード・FIFO差し込み）に対応しています。

### ④ 貼り付ける

```mermaid
sequenceDiagram
    participant あなた
    participant pita画面側
    participant クリップボード
    participant pita裏側
    participant 貼り付け先アプリ

    alt 通常の選択→貼り付け
        あなた->>pita画面側: Enter（決定）
        pita画面側->>クリップボード: 選んだ内容を書き込む
        pita画面側->>pita裏側: 隠れて、貼って
        pita裏側->>pita裏側: 小窓を隠す
        Note over pita裏側: 90ミリ秒待つ<br/>（フォーカスが戻るのを待つ）
        pita裏側->>貼り付け先アプリ: Ctrl+V を送る
        貼り付け先アプリ->>クリップボード: 内容を取り出して貼る
    else FIFO/LIFO連続貼り付け（モード中だけ）
        あなた->>貼り付け先アプリ: Ctrl+V
        pita裏側->>pita裏側: モード中だけCtrl+Vを横取り
        pita裏側->>pita画面側: 次の1件を貼って（fifo_paste_now）
        pita画面側->>クリップボード: キューの次の1件を書き込む
        pita裏側->>貼り付け先アプリ: Ctrl+V を送る
        Note over pita画面側: キューを1件進める。空になったら自動終了<br/>Ctrl+Shift+Zで1件戻す／Escで終了
    end
```

- 決定すると、選んだ内容をクリップボードに書き込み、小窓が隠れて、
  裏側が貼り付け先アプリに **Ctrl+V を代わりに送ります**（自動貼り付け、既定ON）。
- Alt キーを押しながら決定すると、貼らずにコピーだけして戻ります（クリボー式の逆転）。
- FIFO/LIFOモード中だけ、裏側のフックが **Ctrl+V を横取り**して
  キューの次の1件を貼ります（FIFOはコピーした順、LIFOは逆順）。
  **Ctrl+Shift+Z** で1件戻せます（貼り付け先に入った文字は消えません）。
  **Esc** で終了し、キューが空になれば自動で終わります。
  収集中に新たにコピーした分は、FIFOでは末尾へ、LIFOでは次に貼る位置へ入ります。
  Web版（開発用）では Enter で1件ずつ進めるフォールバックです。
- CLI でも同じキューを操作できます（`fifo|lifo start/status/next/undo/stop`）。
  CLI のキューは `cli-state.json` に保存され、プロセスをまたいで継続します。

### ⑤ CLI と GUI の同期（native版）

```mermaid
sequenceDiagram
    participant CLI
    participant 共有ファイル
    participant 常駐GUI

    CLI->>共有ファイル: history.dpapi を読む
    CLI->>CLI: 追加・削除・定型文・キュー操作<br/>（secret除外はGUI監視と同じ規則、--forceでも迂回不可）
    CLI->>共有ファイル: 世代番号サイドカー付きで保存<br/>（GUIが並行保存していたら三方マージ、上書きしない）
    共有ファイル-->>常駐GUI: 世代番号・ファイルスタンプの変化を検知
    常駐GUI->>共有ファイル: 変更を取り込む
    Note over CLI,常駐GUI: 一時停止・ユーザー除外パターンは settings.json を共有<br/>pause/resume はGUIにも定期再読込で伝わる
```

- CLI（[cli.md](cli.md)）は履歴・定型文・FIFO/LIFOキュー・一時停止・
  自動起動・更新を操作でき、`--json` で1行JSONを返します（終了コード 0/1/2）。
- 保存は三方マージ経由なので、CLI実行中にGUIが保存していても上書きしません。
  常駐GUIも世代番号サイドカー（`<履歴パス>.sync.json`、本文なし）と
  ファイルスタンプでCLIの変更を検知して取り込みます。IPCは使いません。

---

## 3. 画面側と裏側の役割分担

### 画面側（React / TypeScript）— `src/` フォルダ

「頭脳」と「見た目」はほぼ全部こちらです。

| ファイル | 役割 |
|---|---|
| `src/main.tsx` | 起動の入口。画面を描き始める |
| `src/App.tsx` | 画面の組み立て（履歴画面＋アップデート通知バナー） |
| `src/components/ClipboardHistory.tsx` | **履歴画面の本体**。リスト表示、キー操作、設定パネル、クリップボード変化イベントの受信もここ |
| `src/components/ClipboardHistory.css` | 履歴画面の見た目（墨色と生成り、ライト/ダーク） |
| `src/components/UpdateBanner.tsx` | 新しいバージョンがあるときの通知バナー |
| `src/lib/history.ts` | **履歴の頭脳**。追加、検索（NFKC表記ゆれ吸収）、並び替え、まとめ貼りの連結、1キー選択、相対時刻表示 |
| `src/lib/exclude.ts` | 文字列の除外ルール（秘密鍵・トークン・パスワード等を記録しない判定） |
| `src/lib/app-exclude.ts` | アプリ別除外（コピー元の実行ファイル名・ウィンドウタイトルで判定） |
| `src/lib/clipboard.ts` | OS のクリップボードとの橋渡し。裏側への依頼（隠れる、貼る、表示位置、FIFO等）もここから |
| `src/lib/storage.ts` | 履歴の保存と読み込み（`history.dpapi`、旧localStorageから移行、容量ガード） |
| `src/lib/backup.ts` | バックアップの書き出し／読み込み（パスフレーズ暗号化つき） |
| `src/lib/fifo.ts` | FIFO/LIFO 連続貼り付けのキュー（順番待ちの列、途中編集・連結・行分割） |
| `src/lib/templates.ts` | 定型文とCSV入出力（UTF-8/Shift_JIS） |
| `src/lib/macro.ts` | 定型文マクロ（日付・時刻・クリップボード・FIFO差し込み） |
| `src/lib/hotkey.ts` | ホットキー設定（呼び出し／FIFO／LIFO、重複禁止、Ctrl 2回押し間隔） |
| `src/lib/tray.ts` / `src/lib/hint.ts` | トレイ状態の判定／初回ヒントの表示制御 |
| `src/lib/position.ts` | 表示位置の計算（画面からはみ出さない寄せ方） |
| `src/lib/update.ts` | アップデート検知（GitHub Releases を確認） |
| `src/lib/*.test.ts` | 上記の自動テスト。`npm test` で実行（Run #42時点で389件） |

### 裏側（Rust）— `src-tauri/` フォルダ

Windows と直接話す仕事だけを担当します。

| ファイル | 役割 |
|---|---|
| `src-tauri/src/main.rs` | 起動の入口。本体を呼ぶだけ |
| `src-tauri/src/lib.rs` | **裏側の本体**。下記の仕事 |
| `src-tauri/src/clipboard_secret.rs` | secret形式の判定（内容を読む前に形式だけで捨てる） |
| `src-tauri/tauri.conf.json` | アプリの設定（名前、ウィンドウサイズ 420×560、常に手前に表示、インストーラ形式） |
| `src-tauri/Cargo.toml` | 裏側が使う部品（ライブラリ）のリスト |
| `src-tauri/capabilities/default.json` | 画面側に許可する操作の一覧（クリップボードの読み書きなど）。ここにない操作は画面側からできません |

`lib.rs` の仕事:

1. **キー入力の見張り** — Windows の低レベルキーボードフック
   （`WH_KEYBOARD_LL`）。Ctrl の2回押しと、FIFO/LIFOモード中だけの
   Ctrl+V 横取り（Ctrl+Shift+Z の1件戻し含む）を拾います。
2. **自動貼り付け** — `SendInput` という Windows の機能で、Ctrl+V のキー入力を
   貼り付け先アプリに送ります。
3. **履歴の暗号化と保存** — DPAPI（`CryptProtectData`）で暗号化し、
   `history.dpapi` ファイルへ保存・読み込みします。
4. **クリップボード変化の通知** — メッセージ専用ウィンドウを
   `AddClipboardFormatListener` に登録し、`WM_CLIPBOARDUPDATE` を受けたら、
   secret形式でないことを確かめてから、コピー元アプリ名・タイトル付きで
   画面側へ `clipboard-changed` イベントを送ります。内容の読み取りは画面側です。
5. **ウィンドウ・常駐制御** — 表示・非表示、表示位置（カーソル近く／中央／前回位置）、
   呼び出しショートカット登録、トレイ常駐、自動起動（既定有効）、単一インスタンス。

画面側から裏側への依頼は次の15種類だけです（`lib.rs` の `invoke_handler` に登録）:

| 依頼名 | 何をするか |
|---|---|
| `hide_and_paste` | 隠れて、Ctrl+V を送る |
| `hide_window` | 位置を覚えて隠れる |
| `set_display_position` | 表示位置モードを伝える |
| `set_fifo_mode` / `fifo_paste_now` | FIFO/LIFOモードの開始・終了／次の1件を貼る |
| `clipboard_is_secret` | 現在のクリップボードがsecret形式か |
| `encrypt_history` / `decrypt_history` | 履歴データを暗号化・復号する |
| `save_history` / `load_history` | `history.dpapi` へ保存・読み込み |
| `set_double_ctrl` | Ctrl 2回押しの有効／無効と間隔 |
| `set_summon_hotkey` / `set_summon_hotkey_capture` | 呼び出しキーの変更・入力受付 |
| `set_paused` | 監視の一時停止・再開 |
| `mark_autostart_configured` | 自動起動の初期設定済みを記録 |

この15種類以外、画面側は裏側に何も頼めません。**境界がはっきりしている**のが
ブラックボックス感を消す大事なポイントです。

### プラグイン（既製品の部品）

Tauri の公式プラグインを4つ使っています。自前で書いていない部分です。

| プラグイン | 役割 |
|---|---|
| clipboard-manager | クリップボードのテキスト・画像の読み書き |
| global-shortcut | 呼び出しキー（既定 Ctrl+Shift+V）の全体ショートカット |
| updater | Tauri版の自動アップデート（署名鍵の設定後に有効化。現行は検知のみ。native版は自前実装で、背景ダウンロード＋SHA-256検証＋1クリック適用まで実装済み。署名鍵の生成は所有者のPC作業待ち） |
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
│   ├── cli.md                 ← native版CLIの仕様
│   ├── native-status.md       ← native版の状態・機能差分
│   ├── cognitive-ease-review.md ← 認知負荷（分かりやすさ）レビュー
│   ├── windows-build.md       ← Windows ビルド手順
│   └── updater.md             ← アップデートの仕組みと鍵の管理
├── src/                       ← Tauri版の画面側（React / TypeScript）
│   ├── main.tsx               ← 起動の入口
│   ├── App.tsx                ← 画面の組み立て
│   ├── components/            ← 画面部品（履歴画面、通知バナー、見た目CSS）
│   └── lib/                   ← 頭脳（履歴、除外、保存、定型文、FIFO/LIFO等）＋テスト
├── src-tauri/                 ← Tauri版の裏側（Rust）
│   ├── tauri.conf.json        ← アプリ設定（名前、窓サイズ、インストーラ）
│   ├── Cargo.toml             ← 裏側の部品リスト
│   ├── capabilities/          ← 画面側への許可リスト
│   └── src/
│       ├── main.rs            ← 起動の入口
│       ├── lib.rs             ← 裏側の本体
│       └── clipboard_secret.rs ← secret形式の判定
├── native/                    ← Win32直ネイティブ版＋CLI（Rust、NSISインストーラー含む）
├── csharp/                    ← C#社内版プロトタイプ（未push・実機未検証、配布物ではない）
└── .github/workflows/         ← GitHub Actions（Windows ビルドの自動実行）
    └── windows-build.yml
```

Tauri版は「頭脳は画面側 TypeScript、Windowsとの直接のやり取りは裏側 Rust」
という分担です。native版は同じ頭脳（core）を Rust に移植し、画面も Win32 で
直接描くため、artifact は 3.06MB（Tauri版 16.7MB）と小さくなっています。
履歴ファイルと設定は両版＋CLIで共有します。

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
その後、常駐時の軽さをさらに求めて Win32直ネイティブ版＋CLI（`native/`）も
追加しました（2026-12-20決定）。Tauri版は履歴として残し、どちらも同じ
履歴ファイルを使うので、行き来しても履歴は引き継がれます。

---

## 6. 変更したいとき、どこを触るか早見表

| 変えたいこと | 触る場所 |
|---|---|
| 色・余白・文字サイズなど見た目 | `src/components/ClipboardHistory.css` |
| 画面の文言（ヒント、空状態の案内など） | `src/components/ClipboardHistory.tsx` |
| 検索の仕様（AND条件、対象範囲） | `src/lib/history.ts` の `searchHistory` |
| 履歴の上限件数・表示件数 | `src/lib/history.ts` の `MAX_HISTORY` / `DISPLAY_LIMIT` / `MAX_IMAGES` |
| 並び替えの種類や順序 | `src/lib/history.ts` の `sortHistory` |
| 文字列の除外ルール（何を記録しないか） | `src/lib/exclude.ts` |
| secret形式の除外 | `src-tauri/src/clipboard_secret.rs`（native版も同じ判定） |
| アプリ別除外 | `src/lib/app-exclude.ts`（コピー元の取得は裏側） |
| クリップボード監視の仕組み | 裏側 `src-tauri/src/lib.rs` の通知処理と画面側 `ClipboardHistory.tsx` の受信処理 |
| まとめ貼りのつなぎ方 | `src/lib/history.ts` の `joinForPaste` |
| FIFO/LIFO 連続貼り付けの挙動 | `src/lib/fifo.ts`（Ctrl+V横取りは裏側、CLIは `docs/cli.md`） |
| ホットキー（呼び出し／FIFO／LIFO） | `src/lib/hotkey.ts`（呼び出しキーの検証は裏側と揃える） |
| 定型文・CSV・マクロ | `src/lib/templates.ts`、`src/lib/macro.ts` |
| CLI・GUI同期 | `docs/cli.md`（native版の `sync.rs` 三方マージ＋世代番号サイドカー） |
| バックアップ形式 | `src/lib/backup.ts` |
| アップデート検知の挙動 | `src/lib/update.ts`、`src/components/UpdateBanner.tsx` |
| Ctrl 2回押しの間隔（既定400ミリ秒、設定可） | `src/lib/hotkey.ts` と裏側 `set_double_ctrl` |
| 呼び出しキー（既定 Ctrl+Shift+V、設定可） | `src/lib/hotkey.ts` と裏側 `set_summon_hotkey`（検証規則を両方揃える） |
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

- Windows 実機での動作（インストール、自動起動、IME、Ctrl 2回押し、
  FIFO/LIFO中のCtrl+V横取り、自動貼り付け、トレイ、画像履歴）は両版とも未検証です。
  GitHub Actions Run #42 のビルド・スモークテスト成功と、実機で気持ちよく
  使えることは別です。実機確認が Release・投稿前の関門です。
- secret形式・アプリ別・文字列の三重の除外は実装済みですが、実機の
  パスワードマネージャー等との組み合わせは未検証です。
- native版の自動更新は背景ダウンロード＋SHA-256検証＋1クリック適用まで
  実装済みですが、署名鍵が未生成のため署名検証は未有効です
  （現在の信頼の根は HTTPS＋SHA-256）。Tauri版は検知と通知のみです。
- C#社内版プロトタイプ（`csharp/`）は未push・実機未検証で、
  情シス相談資料のドラフトにも空欄が残っています。配布はしていません。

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
| localStorage | ブラウザ技術の小さな保管庫。旧保存先で、現在は `history.dpapi` ファイルへ自動移行する |
| FIFO／LIFO | 先に入れたものから先に出す順序（コピーした順）／その逆順。1件ずつ貼るモード |
| secret形式 | パスワードマネージャー等が「履歴に残すな」と付けるクリップボード形式。内容を読む前に捨てる |
| CLI | コマンドラインから履歴・定型文・キューを操作する入口（native版）。GUIと同じファイルを共有し同期する |
| プラグイン | 既製品の部品。Tauri 公式のものを使っている |
| CI（GitHub Actions） | コードを push すると自動でビルド・テストが走る仕組み |

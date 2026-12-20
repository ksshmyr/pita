# pita CLI（コマンドラインインターフェース）

Win32直ネイティブ版（`~/workspace/pita-native-win32/`）の CLI 仕様。
実装は `src/cli.rs`（担当D、2026-12-20）。AIエージェント（りん）や
バッチ／AutoHotkey 等の外部ツールから、履歴・定型文・FIFO/LIFOキューを
操作するための入口。

参考にした既存製品の外部制御: クリボーの起動パラメータ（約30種）、
Ditto のコマンドラインオプション、CopyQ の CLI
（[foundation-coverage.md](foundation-coverage.md) の「未実装（入れるべき）」
だった枠）。pita では全面スクリプト化はせず、履歴・定型文・キューの
読み書きに絞った。

## 状態（2026-12-20 時点）

- **実装済み**: 本書のコマンド一式。`core/`（履歴・検索・除外・定型文CSV・
  FIFO）と `storage.rs`（DPAPI保存）に接続済みで、履歴ファイルは GUI と共有する。
  `main.rs` からも接続済み（AttachConsole方式でコンソールへ出力）。
- **GUI-CLI同期**: 保存は `sync.rs` の三方マージ経由。CLI 実行中に GUI が
  保存していても上書きせずマージする。常駐 GUI 側も世代番号サイドカー＋
  ファイルスタンプで CLI の変更を検知して取り込む。
- **設定統合**: `pause`/`resume` とユーザー除外パターンは GUI と共有する
  `settings.json`（`settings.rs`）を読み書きする。常駐 GUI は定期再読込で
  pause の変更を取り込む。旧 `cli-state.json` の `paused` は settings.json が
  無い場合の移行値として読む。
- **検証済み**: `cargo test --lib` 292件通過（Linux、2026-12-20）、
  `cargo check --target x86_64-pc-windows-msvc --all-targets` 通過。
  Windows実機でのコンソール出力・GUIとの同時動作は未検証。

## 使い方

```
pita [--json] [--data <path>] <コマンド> [引数]
```

全体フラグは `--` より前ならどこに置いてもよい。

| フラグ | 意味 |
|---|---|
| `--json` | 結果をJSONで出す。成功・失敗とも標準出力へJSONを1つだけ出す |
| `--data <path>` / `--data=<path>` | 履歴ファイルのパスを差し替える（テスト・隔離用） |
| `--help` / `-h` / `help` | コマンド一覧 |
| `--version` / `-V` / `version` | バージョン |

環境変数 `PITA_DATA_FILE` でも履歴ファイルのパスを指定できる
（`--data` が優先）。

### データの置き場所

- 履歴・定型文: `%APPDATA%\com.ksshmyr.pita\history.dpapi`
  （Windows では DPAPI 暗号化。Tauri版・GUI と同じ場所・同じ形式）。
  非 Windows では DPAPI が無いため素通し（開発・テスト用）。
- 一時停止・除外パターン: 同じフォルダの `settings.json`（GUIと共有）。
  `--data` 指定時は `<履歴パス>.settings.json`。
- CLI固有の状態（FIFO/LIFOキュー）: 同じフォルダの `cli-state.json`。
  `--data` 指定時は `<履歴パス>.cli-state.json`。
- 同期用サイドカー: `<履歴パス>.sync.json`（世代番号・書き手のみ。本文なし）。

## コマンド一覧

### 履歴

| コマンド | 意味 |
|---|---|
| `list [--limit N]` | 新しい順に一覧。既定25件、`--limit 0` で全件。定型文も含む（`pinned:true`） |
| `search <語...> [--limit N]` | 空白区切りAND検索。本文・定型文メモ・グループ名が対象、大文字小文字と全角/半角の表記ゆれ（NFKC）を吸収 |
| `get <id>` | 本文をそのまま出す（人間可読モードは本文のみ） |
| `add <本文...>` | 履歴へ追加。複数語は空白でつなぐ |
| `add --stdin` / `add -` | 標準入力から本文を読む（末尾の改行1つだけ落とす） |
| `add --force <本文...>` | 一時停止中でも記録する（secret除外は迂回できない） |
| `delete <id>`（別名 `rm`） | 削除 |
| `clear [--all]` | 履歴を消す。定型文は保持し、`--all` で定型文も消す |

`history` 前置詞は任意（`pita history list` = `pita list`）。`list` の別名は `ls`。
本文が `--force` 等のフラグ名と衝突する場合は `--` の後に置く
（`pita add -- --force`）。`-` で始まるだけの本文（`- [ ] todo`、秘密鍵ヘッダ等）は
そのまま渡せる。

`add` の振る舞い（GUIの監視経路と同じ規則）:

- **secret除外**: 秘密鍵・既知トークン形式（GitHub/AWS/OpenAI/Slack等）・
  `password: …` 形式・6桁数字単独・パスワードらしい単独トークンは
  **記録せず**、`added:false, excluded:true, reason:…` を返す（終了コード0）。
  `--force` でも迂回できない。判定は core の `exclude`（Tauri版 `exclude.ts` 移植）。
- **一時停止中**: `pause` 中は記録せず `added:false, paused:true` を返す
  （`--force` で記録）。
- **FIFO/LIFO収集中**: キューだけに入れ、履歴には残さない
  （`added:false, queued:true`）。ユーザーの決定に合わせた既定挙動。
- **重複**: 同じ本文が既にあれば新規追加せず先頭へ移動し、使用回数を増やす
  （`deduplicated:true`）。ピン留め・グループ・メモは保持される。

### 定型文

定型文は別テーブルではなく「ピン留めされた履歴項目」で、グループ・メモを持つ。

| コマンド | 意味 |
|---|---|
| `templates list [--group 名] [--limit N]` | グループ順→新しい順に一覧 |
| `templates get <id>` | 本文をそのまま出す |
| `templates add [--group 名] [--note メモ] <本文...>` | 追加（`--stdin` 可）。同じ本文があれば、その項目を定型文化してグループ・メモを更新（`updated:true`） |
| `templates delete <id>` | 定型文（項目自体）を削除 |
| `templates import <CSVパス\|->` | CSVを取り込む。`-` は標準入力 |
| `templates export [CSVパス]` | CSVを書き出す。省略時は標準出力（人間可読モードはCSVそのもの、`--json` では `csv` フィールド） |

CSV形式は Tauri版と同じ: 列は `グループ,メモ,本文`（クリボー形式を参考）。
2列は `メモ,本文`、1列は本文のみとして読み、4列目以降は本文の一部としてつなぐ。
ヘッダ行と空行は飛ばし、本文が空の行は `skipped` に数える。
文字コードは UTF-8、読めなければ Shift_JIS として読む。書き出しは
ヘッダ付き・CRLF・RFC 4180 寄りの引用。

定型文は意図して登録するものなので、`templates add` / `import` には
secret除外を適用しない（Tauri版 `createSnippet` と同じ）。履歴への `add` とは
扱いが違う点に注意。

### FIFO/LIFO連続貼り付け

`fifo` と `lifo` は同じ形。キューは `cli-state.json` に保存され、
プロセスをまたいで継続する。

| コマンド | 意味 |
|---|---|
| `fifo start [id...]` | 開始。id指定時は「指定順＝コピーした順」とみなし、FIFOはその順、LIFOは逆順に貼る。id無しは収集モードで、以降の `add` がキューだけに入る |
| `fifo status` | 状態（貼り済み件数・残り件数・次に貼るもの） |
| `fifo next` | 次の1件を出して進める。人間可読モードは本文のみ（パイプ向け） |
| `fifo undo` | 1件戻す（貼り付け先に入った文字は消さない） |
| `fifo stop` | 終了。残りは破棄し、件数を返す |

- 進行中のキューと違うモードで `next`/`undo`/`stop` するとエラー
  （`wrong_mode`）。`status` は読み取り専用なので、モードが違っても実態を返す。
- 別モードで `start` すると置き換わり、応答の `replaced` に旧モードが入る。
- `start` に存在しない id が混ざると、開始せずにエラー（部分開始しない）。

### その他

| コマンド | 意味 |
|---|---|
| `pause` / `resume` | 監視の一時停止・再開（settings.jsonへ書き、GUIと共有） |
| `autostart [status\|enable\|disable]` | Windows起動時の自動起動。既定で有効（初回起動で登録）。ポータブル版を消す前は `disable` で登録解除。履歴ファイルには触らない |
| `update [status\|check\|download\|rollback]` | 自動更新。`check` で新版確認、`download` で取得・検証して適用待ちにし、適用は設定画面の「更新を適用」から。`rollback` はポータブル版を旧版（`.old.exe`）へ戻す。詳細は docs/native-updater.md |
| `status` | バージョン・一時停止・自動起動・件数・キュー・ファイルパス |
| `version` / `help` | バージョン / コマンド一覧 |

## 出力形式

### 人間可読（既定）

- `list` / `search`: `id<TAB>本文プレビュー`（先頭行・80文字まで）。
  定型文は `[定型文]`、使用回数2回以上は `(×N)` が付く。
- `templates list`: `id<TAB>[グループ] メモ: 本文プレビュー`
- `get` / `templates get` / `fifo next`: 本文のみ。
- エラーは標準エラーへ `エラー: …`。

### JSON（`--json`）

成功時は `{"ok":true,"command":"<コマンド名>", …}` を標準出力へ1行。
失敗時も標準出力へ `{"ok":false,"error":{"code":"…","message":"…"}}` を1行。
エージェントは標準出力だけを読めばよい。

履歴項目（`items[]` / `item` / キューの `next`）の形:

```json
{
  "id": "1766190000000-1",
  "text": "会議メモ: 明日の定例は10時から",
  "kind": "text",
  "image_width": null,
  "image_height": null,
  "copied_at": 1766190000000,
  "use_count": 1,
  "pinned": false,
  "group": null,
  "note": null
}
```

- `id` は不透明な文字列として扱う（形式は将来変わり得る）。
- `copied_at` は Unix epoch ミリ秒。
- 画像項目は `kind:"image"`、`text:""`、寸法のみ返す。
  画像の data URL は巨大になり得るため含めない。CLIでは画像本文を扱わない。

コマンド別の追加フィールド:

| コマンド | フィールド |
|---|---|
| `list` / `templates list` | `count`（返した件数）, `total`（全体件数）, `items` |
| `search` | `query`, `count`, `total`, `items` |
| `get` / `templates get` | `item` |
| `add` | `added`。成功時 `deduplicated`, `id`。除外時 `excluded:true`, `reason`。一時停止時 `paused:true`。キュー収集中 `queued:true`, `queue` |
| `delete` / `templates delete` | `deleted:true`, `id` |
| `clear` | `cleared`, `kept_templates` |
| `templates add` | `added:true`, `updated`, `id` |
| `templates import` | `added`, `updated`, `skipped` |
| `templates export` | `exported`。パス指定時 `path`、標準出力時 `csv` |
| `fifo start`（lifo同様） | `started:true`, `replaced`（旧モード名 or null）, `queue` |
| `fifo status` | `queue`（未開始なら null） |
| `fifo next` / `fifo undo` | `item`, `queue`（進めた／戻した後の状態） |
| `fifo stop` | `stopped:true`, `discarded` |
| `pause` / `resume` | `paused` |
| `autostart status` / `enable` / `disable` | `autostart_enabled`, `autostart_registered`, `autostart_configured` |
| `update status` | `version`, `pending_update`（適用待ちの版・形態・置き場所・SHA-256・署名検証済みか、無ければ null）, `signature_verification_configured` |
| `update check` | `version`, `update_available`, 新版があれば `latest_version`, `url` |
| `update download` | `update_available`, 取得時は `latest_version`, `staged_path`, `sha256`, `signature_verified` |
| `update rollback` | `rolled_back:true` |
| `status` | `version`, `paused`, `autostart_enabled`, `autostart_registered`, `autostart_configured`, `history_count`, `template_count`, `queue`, `history_path`, `settings_path`, `state_path` |
| `version` | `name:"pita"`, `version` |
| `help` | `help`（一覧テキスト） |

キューの状態（`queue`）の形:

```json
{
  "mode": "fifo",
  "total": 3,
  "index": 1,
  "remaining": 2,
  "done": false,
  "next": { "id": "…", "text": "次に貼る本文", "…": "履歴項目と同じ形" }
}
```

### 終了コード

| コード | 意味 |
|---|---|
| `0` | 成功。secret除外・一時停止中で記録しなかった場合も含む（出力の `added:false` で判別） |
| `1` | 実行時エラー（対象が無い `not_found`、キュー未開始 `no_queue`、キュー完了 `queue_empty`、モード違い `wrong_mode`、戻せない `nothing_to_undo`、入出力 `io_error`、データ破損 `store_error` 等） |
| `2` | 使い方エラー（未知のコマンド／フラグ、引数不足・不正）。`error.code` は `usage` |

データファイルが壊れている場合は上書きせずにエラーで止める（履歴を守るため）。

## 使用例

エージェント（りん）が履歴・定型文を引く想定:

```powershell
# 検索してJSONで受け取る
pita --json search 会議 メモ
# {"ok":true,"command":"search","query":"会議 メモ","count":1,"total":1,"items":[{...}]}

# 定型文をグループで絞る
pita --json templates list --group 挨拶

# 本文だけ取り出す（人間可読モード）
pita get 1766190000000-1

# 履歴へ入れる（secretらしいものは記録されず、その旨が返る）
pita --json add "明日の定例は10時から"
# {"ok":true,"command":"add","added":true,"deduplicated":false,"id":"..."}
pita --json add "123456"
# {"ok":true,"command":"add","added":false,"excluded":true,"reason":"one-time-code"}

# 定型文の追加とCSV入出力
pita templates add --group 挨拶 --note 朝 "おはようございます"
pita templates export templates.csv
pita templates import templates.csv

# FIFO: 履歴から3件積んで順に取り出す
pita fifo start <id1> <id2> <id3>
pita fifo next   # 1件目の本文
pita fifo undo   # 1件戻す
pita fifo stop

# FIFO収集モード: add がキューだけに入る
pita fifo start
pita add "集める1"
pita add "集める2"
pita fifo next   # 集める1

# 状態確認
pita --json status
```

## 実装メモ

- 実装: `~/workspace/pita-native-win32/src/cli.rs`（約2,100行、テスト含む）。
  公開関数は `run_cli(args: &[String]) -> i32` と、main側の振り分け用
  `is_cli_invocation(args: &[String]) -> bool`（`--autostart` 等は GUI 扱い）。
  `lib.rs` に `pub mod cli;` を追加済み。
- ロジックは自前で持たず core を使う: 履歴追加・重複・検索（NFKC）は
  `core::history`、除外判定は `core::exclude`、定型文・CSV（Shift_JIS含む）は
  `core::templates`、キューは `core::fifo::FifoQueue`、保存は `storage`
  （DPAPI・容量ガード・原子置換）。
- `list` の並びは保存順（新しい順）で、GUIの「新しい順」のような定型文の
  上位固定はしない。`add` 直後の先頭確認を素直にするため。
- テスト: `cargo test --lib cli::`（引数解析、履歴・定型文・CSV往復、
  FIFO/LIFO、secret除外、一時停止、JSON形式、破損データで上書きしないこと）。

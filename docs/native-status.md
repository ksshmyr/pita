# pita Win32直ネイティブ版の状態

作成: 2026-12-20。ユーザーがWin32直ネイティブ化とCLI追加を決定し、移植を実施した記録。
コードは `native/` 配下（試作 `~/workspace/pita-native-win32/` から取り込み）。
同日、未実装だった8項目（定型文エディタUI、バックアップ／更新確認のUI入口、
画像の再起動後保持、シェル検索NFKC、ヒント接続、専用アイコン、
GUI-CLI同期、設定統合）を実装した。

## 移植状況

- コアロジック9モジュール（history/exclude/app_exclude/fifo/templates/macro_expand/hotkey/hint/position）: TS版から移植
- Win32シェル: 420x560・墨色と生成り・高密度・任天堂方式、検索EDIT、owner-drawリスト、設定画面、表示位置3モード、FIFOインジケータ
- クリップボード監視＋secret形式除外＋アプリ単位除外、Ctrl2回押し、FIFO/LIFO中のみCtrl+V横取り、自動貼り付け、Alt+キー1キー選択、まとめ選択、画像履歴（DIB）
- トレイ常駐・自動起動（既定で有効。初回起動で Run キーへ登録し、
  設定でオフにした選択は Tauri版と共有するマーカーで守る。CLI の
  `autostart status|enable|disable` でも切り替え可）・単一起動・呼び出し／FIFO開始／LIFO開始キー変更（既定 Ctrl+Shift+V/F/L、
  設定でキャプチャ変更、重複・競合時は旧キー保持＋エラー表示）
- 保存: DPAPI暗号化（Tauri版と同形式・同場所、履歴引き継ぎ可）、容量ガード、旧localStorage移行の読み取り口
- バックアップ: 平文／AES-256-GCM+PBKDF2、現行形式と互換（WebCryptoとの相互運用を双方向実証）
- 更新検知＋自動更新: WinHTTP直でGitHub Releases確認、日次制御・既読管理。
  自動更新は取得・検証（SHA-256必須、minisign署名は公開鍵設定後に必須）まで
  自動、適用は設定画面の「更新を適用」1クリック確認後。詳細は
  docs/native-updater.md
- CLI: 履歴・定型文・FIFO/LIFO・pause/resume/status、--json出力、secret除外はCLIでも守る。詳細は docs/cli.md。main接続済み（AttachConsole方式）

## 未実装8項目の実装（2026-12-20）

- 定型文エディタUI: 定型文表示中の「＋ 定型文」、F2／右クリック「編集する」、
  Ctrl+N で開く。グループ・メモ・本文を編集し、保存（Ctrl+Enter）・取消（Esc、
  未保存変更は1回目警告・2回目破棄）・削除（undo可）。空本文は保存不可、
  同一本文は既存項目へ統合してピン留めする。画像項目は編集不可。
- バックアップ／更新確認のUI入口: 設定画面に「書き出す／読み込む／更新確認」ボタンを追加。ファイル選択ダイアログ＋パスフレーズ
  入力パネル（空なら平文JSON、入力すれば暗号化）。読み込みは既存履歴へ
  マージする。更新確認は別スレッドで実行し、起動時の日次確認も接続した。
  新版があればリリースページを開く。
- 画像の再起動後保持: DIB⇔PNG変換（`native/src/png.rs`、依存追加なしで
  deflate/inflateを自前実装）。保存時はPNG data URL、読込時はDIBへ戻して
  表示・貼り付けできる。変換できない画像は保持して書き戻し、消さない。
- シェル検索NFKC: coreの正規化（全角/半角・半角カナ等）をシェル検索でも
  使い、項目ごとの正規化キャッシュで10,000件でもキー入力ごとに
  正規化し直さない。
- ヒント接続: core::hintの文脈判定（初回／FIFO／定型文）を接続し、
  フッター上に文脈ヒント＋閉じるボタンを表示。既読・使用回数は
  settings.jsonに保存する。
- 専用アイコン: コード生成（`native/src/icon.rs`）。墨色と生成りの
  クリップボード図案を16px/32pxで描き、ウィンドウ（大・小）と
  トレイに使う。exeファイル自体のアイコン（.ico埋め込み）は未対応。
- GUI-CLI同期: `native/src/sync.rs`。世代番号サイドカー
  （`history.dpapi.sync.json`）＋ファイルスタンプで外部変更を検知し、
  項目ID単位の三方マージで取り込む。保存はロック＋マージ経由
  （`save_history_merged`）で、GUI・CLIどちらが先に書いても
  相手の変更を上書きしない。削除vs変更は変更を残し、本文競合は
  両方残す。GUIは1秒タイマーで確認し、編集中・未保存時は次回へ回す。
- 設定統合: シェル設定・core設定JSON・CLI pauseを単一の
  `%APPDATA%\com.ksshmyr.pita\settings.json` に統合（`native/src/settings.rs`、
  libモジュール化してGUI・CLI共用）。旧レジストリ設定は初回に移行する
  （レジストリは消さない）。CLIのpause/resumeと除外パターンは
  settings.jsonを読み書きし、常駐GUIは1秒タイマーで再読込して
  pause・除外・呼び出しキー変更を取り込む。FIFO/LIFOキューだけは
  CLI固有状態として `cli-state.json` に残る。

## テスト

- `cargo test --lib`: 292件全合格（2026-12-20、8項目実装後）
- `cargo check --target x86_64-pc-windows-msvc --all-targets`: 警告なし通過
- バイナリサイズ: 未実測（Linux VMにlink.exeなし）。推定150〜350KB。CIでの実測が残る

## 自動更新（2026-12-21）

- 検知（日次）→ 裏でダウンロード・検証 → 適用待ち → 設定画面の
  「更新を適用」1クリックで置き換え・再起動。常駐アプリが勝手に
  再起動しないよう適用だけ確認制。FIFO/LIFO途中は適用を断る。
  設定で自動更新オフ可（既定オン）。手動「更新確認」は取得後にそのまま適用。
- インストーラー版（`%LOCALAPPDATA%\Programs\pita-native` 配下）は
  `pita-native-setup.exe` を `/S /UPDATE` でサイレント実行し、完了後に
  新版が常駐起動する。ポータブル版は実行中 exe を `.old.exe` へ退避して
  置き換え、再起動する。旧版は新版の初回起動確認まで残り、
  `pita update rollback` で戻せる。
- 検証: 取得先URL固定＋SHA-256必須（API digest / `.sha256`）。
  minisign署名は `UPDATE_PUBLIC_KEY` 設定後に必須化される
  （鍵生成は所有者PC作業。Tauri版と同じ鍵・手順。未設定の間は
  HTTPS + SHA-256 のみ）。設計と運用は docs/native-updater.md。
- CLI: `update status|check|download|rollback` を追加。
- リリース配布物の名前の約束とCI組み込み手順は docs/native-ci.md。
  workflow変更は所有者のWeb UI作業（workflows権限なし）。

## 残る未実装

- 自動更新の署名有効化（鍵生成・公開鍵設定・CI署名。所有者PC作業）
- exeファイル自体のアイコン埋め込みは 2026-12-24 に build.rs 方式で
  実装済み（末尾の節参照）。MSVC実リンクはCI初回ビルドで要確認

## CI

docs/native-ci.md に手順。workflow変更は所有者がWeb UI等で挿入（connectorのworkflows権限なし）。

## 実機未検証

見た目・IME・フック・トレイ・貼り付け先フォーカス復帰・DPAPI実ファイル・
CLIコンソール出力・バイナリサイズ・起動時間・メモリに加え、8項目分:
定型文エディタの見た目とIME、ファイル選択ダイアログとパスフレーズ入力、
バックアップ実ファイルの書き出し／読み込み、更新確認の通信と
リリースページ表示、画像の再起動後表示・貼り付け、ヒント表示、
アイコンの実表示、GUI-CLI同期の実プロセス間動作、レジストリからの
設定移行。Windows実機かCIでの確認が必要。

## UI刷新と不具合修正（2026-12-20夜、Wineで確認）

Wine上のスクリーンショットで見つけた不具合3件を修正した:
DrawTextWへ末尾NULを渡して豆腐になっていた問題（wide_draw分離）、
ヒント行とフッターの重なり、設定・エディタのボタン文字切れ（短縮ラベル）。
あわせて全デザインスキル（frontend-design / web-design-guidelines /
impeccable / make-interfaces-feel-better / de-ai-design）を適用して刷新:
墨色と生成り・高密度は維持し、プッシュボタンを自前描画（角丸6px・1px枠・
hover/押下/フォーカス状態、主操作だけ墨地）、選択行は墨地反転をやめて
淡い洗い＋左墨バー、クイックキーは枠囲み、メタ情報は実測幅、
グループ・メモは淡色の添え（本文の識別を優先）、ホバー/カーソル行だけ
右端に☆・編集・×を出しクリック可、検索欄プレースホルダ自前描画と
クリアボタンの場所常時確保（隣が跳ねない）、EDIT/LISTBOXの窪み枠を
平たい1px枠へ。実機の見た目・IME・フックは未検証のまま。

## インストーラーと定型文CSVボタン（2026-12-21）

- NSISインストーラー `native/installer/pita-native.nsi`: ユーザー単位
  （管理者不要）、既定配置 `%LOCALAPPDATA%\Programs\pita-native`、
  スタートメニュー登録、アンインストーラー付き。自動起動はTauri版と
  同じ仕様（初回既定オン、オフの選択は再インストールでも守る、
  アンインストールで解除。RunがTauri版など別場所を指す場合は守る）。
  CIでのビルドとサイレント入出力スモークテスト
  （`native/installer/test-installer.ps1`）の手順は docs/native-ci.md。
  workflowへのステップ追加は所有者のWeb UI作業（workflows権限なし）。
- 設定画面に「CSV取り込み」「CSV書き出し」ボタンを追加。CLIの
  templates import/export と同じcore処理（UTF-8 / Shift_JIS取り込み、
  書き出しはExcel向けBOM付きUTF-8、Tauri版と同じ）。

## ダークモード・exeアイコン・グループ候補・アクセシビリティ（2026-12-24、Wineで確認）

Tauri版との残る差分のうち実機なしで検証できるものを埋めた。

- ダークモード: 設定 `theme`（settings.json、"system" 既定＝OS追従 /
  "light" / "dark" 固定。キーが無い旧ファイルは system として読む）。
  設定画面に「配色」ボタンを追加し、押すたび OS追従→ライト→ダークを
  巡回して即時反映＋保存。OS側の切替は WM_SETTINGCHANGE 等で追随し、
  settings.json の外部変更でも取り込む。配色は `native/src/theme.rs`
  （墨色と生成りを反転。文字・弱い文字とも地色に対して WCAG AA
  4.5:1 以上をテストで検証）。タイトルバーは DWM の
  immersive dark mode、スクロールバーは DarkMode_Explorer テーマで追随
  （Wine ではどちらも効かず白いまま。実機未検証）。チェックボックスの
  箱は OS 標準描画のまま（ダークでも白い箱）。
- ハイコントラスト（forced-colors 相当）: SPI_GETHIGHCONTRAST が有効なら
  設定より優先してシステム色（COLOR_WINDOW 等）だけを使い、選択行は
  地色ではなく Highlight の枠線（カーソル太・まとめ選択細）で示す。
  フォーカス枠も太くする。Wine では再現できず未検証（配色決定は
  theme.rs のテストで検証）。
- reduced-motion 相当: SPI_GETCLIENTAREAANIMATION がオフなら押下時の
  文字ずらしを止める。native 版に遷移アニメーションは元々無い。
- exeアイコン埋め込み: build.rs が `installer/icon.ico.b64`（certutil形式、
  インストーラーと共用）を復号し、`native/src/icon_resource.rs` で
  RT_ICON×6＋RT_GROUP_ICON＋RT_MANIFEST の .res を生成してリンカへ渡す。
  rc.exe・外部クレート不要で CI（MSVC）でもそのまま埋め込める想定
  （link.exe は .res を直接受ける。生成 .res は llvm-cvtres で変換可能を
  確認）。GNU（Wine確認用）は windres で COFF 化してから渡し、変換
  できない環境では警告を出してアイコン無しで通す。マニフェストは
  従来の /MANIFEST:EMBED から .res 内 RT_MANIFEST へ一本化した
  （GNUビルドでも Common Controls v6 が効くようになり、検索欄の
  プレースホルダが cue banner と自前描画で二重に出る不具合が
  顕在化したため cue banner を外した）。
  GNU exe の PE リソースに ICON/GROUP_ICON/MANIFEST が入ることを
  llvm-readobj で確認。MSVC 実リンクは CI 初回ビルドで要確認。
- 定型文エディタのグループ候補: グループ欄を編集可能コンボボックス化し、
  ピン留め定型文の既存グループ（重複なし・名前順、Tauri版 datalist と
  同じ規則）を候補に出す。自由入力も可。一覧表示中の Esc は一覧だけ
  閉じ、もう一度 Esc でエディタを閉じる。
- アクセシビリティ（aria 相当）: ListBox 項目文字列を読み上げ名にした
  （「定型文、グループ 住所、メモ …、本文先頭、N行、まとめ選択中」。
  owner-draw なので見た目には出ない）。×ボタン・検索欄・リスト・
  エディタ各欄・除外欄には AccPropServices で名前を付け、ステータスの
  一時通知は NotifyWinEvent（aria-live 相当）で知らせる。
  スクリーンリーダー実機（ナレーター等）は未検証。
- 検証: `cargo test --lib` 334件全合格（従来323＋11）。
  `cargo check --target x86_64-pc-windows-msvc --all-targets` 警告0。
  Wine でダーク（固定・OS追随の両方）／ライト切替・設定画面・
  エディタ＋グループ候補を撮影確認
  （~/workspace/pita-native-dark-*.png、pita-native-editor*.png）。
  実機未検証: タイトルバー/スクロールバーのダーク追随、ハイコントラスト
  実表示、ナレーター読み上げ、MSVC実リンクでのアイコン表示、IME・
  フック・トレイ・EDR（従来どおり）。

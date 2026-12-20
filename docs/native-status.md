# pita Win32直ネイティブ版の状態

作成: 2026-12-20。ユーザーがWin32直ネイティブ化とCLI追加を決定し、移植を実施した記録。
コードは `native/` 配下（試作 `~/workspace/pita-native-win32/` から取り込み）。

## 移植状況

- コアロジック9モジュール（history/exclude/app_exclude/fifo/templates/macro_expand/hotkey/hint/position）: TS版から移植、Rustテスト147件
- Win32シェル: 420x560・墨色と生成り・高密度・任天堂方式、検索EDIT、owner-drawリスト、設定画面、表示位置3モード、FIFOインジケータ
- クリップボード監視＋secret形式除外＋アプリ単位除外、Ctrl2回押し、FIFO/LIFO中のみCtrl+V横取り、自動貼り付け、Alt+キー1キー選択、まとめ選択、画像履歴（DIB）
- トレイ常駐・自動起動・単一起動・呼び出しキー変更
- 保存: DPAPI暗号化（Tauri版と同形式・同場所、履歴引き継ぎ可）、容量ガード、旧localStorage移行の読み取り口
- バックアップ: 平文／AES-256-GCM+PBKDF2、現行形式と互換（WebCryptoとの相互運用を双方向実証）
- 更新検知: WinHTTP直でGitHub Releases確認、日次制御・既読管理。自動更新第2段階は未実装
- CLI: 履歴・定型文・FIFO/LIFO・pause/resume/status、--json出力、secret除外はCLIでも守る。詳細は docs/cli.md。main接続済み（AttachConsole方式）

## テスト

- `cargo test --lib`: 225件全合格（core147＋storage/backup/update55＋cli23）
- `cargo check --target x86_64-pc-windows-msvc --all-targets`: 警告なし通過
- バイナリサイズ: 未実測（Linux VMにlink.exeなし）。推定150〜350KB。CIでの実測が残る

## 未実装・未接続

- 定型文エディタUI（F2は未実装通知のみ。CSV入出力はCLI経由可）
- バックアップ／更新確認のUI入口
- 画像の再起動後保持（シェル=DIB、core=PNG data URLの変換境界未決定。Tauri版の画像は保持して書き戻すので消えない）
- 検索のNFKC正規化はcore側のみ（シェル検索は部分一致）
- ヒント表示（core::hint未接続）
- 専用アイコン（現状IDI_APPLICATION）
- GUI常駐とCLIのファイル同期（IPC/監視は未実装）
- 設定保存はレジストリ（core設定JSONと未統合）、CLI pauseはサイドカーファイル

## CI

docs/native-ci.md に手順。workflow変更は所有者がWeb UI等で挿入（connectorのworkflows権限なし）。

## 実機未検証

見た目・IME・フック・トレイ・貼り付け先フォーカス復帰・DPAPI実ファイル・CLIコンソール出力・バイナリサイズ・起動時間・メモリ。Windows実機かCIでの確認が必要。

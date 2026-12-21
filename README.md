# pita

思考を止めないコピペのための、Windows用クリップボード履歴ツール。
Cliborの速さ × Dittoの記憶 × まとめ貼り。

**pita is a Windows clipboard history tool that does not stop your flow:
double-tap Ctrl to open, type to search, Enter to paste.**

<!-- スクリーンショット: docs/images/ はバイナリのためsnapshot push不可。GitHub Web UIからアップロード後にここへ画像を差し込む -->

## 1分で試す

1. [Releases](https://github.com/ksshmyr/pita/releases) から最新の
   `pita_..._x64-setup.exe` をダウンロードしてダブルクリック
2. スタートメニューから **pita** を起動
3. 普段どおりコピーする。**Ctrlキーを2回押す**と履歴が出て、
   ↑↓で選んでEnterで貼り付けられる

インストールしたくない場合は Releases の `pita-portable.zip` を展開して
`pita.exe` を実行するだけ。

「WindowsによってPCが保護されました」と出たら、個人開発で署名がないため。
**「詳細情報」→「実行」** で進められる。心配な場合はソースを確認してほしい。

## なぜpitaか

|  | pita | Clibor | Ditto | CopyQ |
|---|---|---|---|---|
| 呼び出し | Ctrl2回押し | Ctrl2回押し | Ctrl+` | 設定次第 |
| 検索 | タイプ即検索（AND） | あり | タイプ即検索 | あり |
| FIFO連続貼り付け | Ctrl+Vで1件ずつ | Ctrl+Vで1件ずつ | なし | コマンドで代替 |
| 定型文 | グループ・メモ・CSV入出力 | 一級市民 | グループで代替 | コマンドで代替 |
| 秘密情報の除外 | 既定で記録しない | 除外リスト | 平文DBが弱点 | 形式ベースで無視 |
| 保存の暗号化 | Windows DPAPI | 暗号化 | 平文 | — |
| ソース | 公開（MIT） | 非公開 | GPL-3.0 | GPL-3.0 |

詳しい比較: [docs/comparison.md](docs/comparison.md)

## 機能

- コピーしたテキストと画像を自動で履歴に記録（テキスト最大10,000件、画像最大20件）
- Ctrl 2回押しで呼び出し（代替: Ctrl+Shift+V）、↑↓で選択、Enterで自動貼り付け（Alt+Enterはコピーのみ）
- タイプ検索（空白区切りAND、全角・半角カナ吸収）、検索一致ハイライト
- FIFO/LIFO連続貼り付け: モード開始（既定 Ctrl+Shift+F / Ctrl+Shift+L、設定で変更可）→順にコピー→Ctrl+Vを押すたびに1件ずつ。
  モード中のコピーは履歴に残さずキューだけに残す。キュー編集・連結・1件戻す・
  改行区切りを1行ずつ、に対応
- まとめ貼り: Ctrl+クリック／Shift+クリック複数選択をコピーした順に連結
- 定型文: ピン留め、グループ、メモ検索、追加・編集・削除、CSV入出力（UTF-8・Shift_JIS）
  マクロ（貼る時に展開）: `{{date}}` `{{date+1d:yyyy/MM/dd HH:mm}}` `{{clipboard}}` `{{fifo}}` `{{fifo:rest}}`
- 除外ルール: パスワードらしい文字列やトークンは既定で記録しない。
  平文・正規表現パターン追加、監視の一時停止（Ctrl+Shift+X）
- 保存はWindows DPAPIで暗号化。バックアップはパスフレーズ任意の暗号化JSON
- 新しい順 / よく使う順 / 定型文 の切り替え、Alt+1〜9/a〜z で1キー即選択
- ライト/ダークはOSに追従


## キー操作

| キー | 動作 |
|---|---|
| Ctrl 2回押し | 呼び出し |
| ↑ / ↓ | 選択移動 |
| Enter | 貼り付け（Alt+Enterはコピーのみ） |
| 文字入力 | そのまま検索 |
| Esc | 検索クリア → 選択解除 → FIFO終了 → 閉じる |
| Tab / Shift+Tab | 新しい順 / よく使う順 / 定型文 |
| Ctrl+P | ピン留め |
| Delete | 行削除（Ctrl+Zで元に戻す） |
| Ctrl+Shift+X | 監視の一時停止 |
| Ctrl+, | 設定 |
| FIFO中 Ctrl+V | 次の1件を貼る |
| FIFO中 Ctrl+Shift+Z | 1件戻す |

## 起動時に自動で立ち上げる

インストールすると既定で自動起動が有効になる（NSIS / MSI とも）。
native版インストーラー（`pita-native-setup.exe`）も同じ。
ポータブル版は初回起動で有効化される。
不要な場合は設定の「Windows起動時に自動で起動する」をオフにする。
オフにした選択はアップグレードでも守られる。

## アンインストール

Windowsの「設定」→「アプリ」→ pita →「アンインストール」。
自動起動の登録も一緒に消える。
ポータブル版は、フォルダを削除する前に設定で自動起動をオフにする
（native版は `pita autostart disable` でもよい）。

## 開発

```sh
npm install
npm test              # ユニットテスト
npm run test:e2e      # E2E（初回は npx playwright install chromium）
npm run dev           # Web版
npm run tauri dev     # デスクトップ版（要Rust）
```

- 要件定義: [docs/requirements.md](docs/requirements.md)
- 構造図解: [docs/architecture.md](docs/architecture.md)
- Windowsビルド: [docs/windows-build.md](docs/windows-build.md)
- 公開計画: [docs/launch.md](docs/launch.md)

## ライセンス

[MIT](LICENSE)

役に立ったら、starをもらえると他の人にも見つけてもらいやすくなります。
If pita saved you time, a star helps others find it.

# pita

思考を止めないコピペのための、デスクトップ用クリップボード履歴ツール。
Cliborの速さ × Dittoの記憶 × まとめ貼り。

## 機能

- コピーしたテキストと画像を自動で履歴に記録（テキスト最大10,000件、画像最大20件）
- Ctrl 2回押しで呼び出し（代替: Ctrl+Shift+V）、↑↓で選択、Enterで自動貼り付け（Alt+Enterはコピーのみ）
- タイプ検索（空白区切りAND）、Escでクリア
- Ctrl+クリック／Shift+クリック複数選択のまとめコピー（コピーした順に連結）
- 新しい順 / よく使う順 / 定型文 の切り替え（Tab）
- Alt+1〜9/a〜z で1キー即選択
- 定型文: ピン留め（Ctrl+P、削除免除＋上位固定）、グループ、メモ検索
- 除外ルール: パスワードらしい文字列やトークンは既定で記録しない。
  正規表現パターンの追加と、監視の一時停止（Ctrl+Shift+X）も可能
- ライト/ダークはOSに追従

## 使い方・ビルド

- Windowsでビルドして使う手順: [docs/windows-build.md](docs/windows-build.md)
- Tauriセットアップ: [docs/tauri-setup.md](docs/tauri-setup.md)
- 要件定義: [docs/requirements.md](docs/requirements.md)
- クリボー・Ditto・CopyQとの比較と方針: [docs/comparison.md](docs/comparison.md)

## 開発

```sh
npm install
npm test          # ユニットテスト
npm run dev       # Web版（貼り付けで履歴追加）
npm run tauri dev # デスクトップ版（要Rust）
```

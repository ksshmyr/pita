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
- 定型文: ピン留め（Ctrl+P、削除免除＋上位固定）、グループ、メモ検索、追加・編集・削除画面、CSV入出力（グループ名,メモ,本文／UTF-8・Shift_JIS対応）
- 除外ルール: パスワードらしい文字列やトークンは既定で記録しない。
  正規表現パターンの追加と、監視の一時停止（Ctrl+Shift+X）も可能
- ライト/ダークはOSに追従

## インストール（Windows、開発知識不要）

1. このページ右側の **Releases** を開き、最新版を選ぶ
2. **`pita_..._x64-setup.exe`**（インストーラ）をダウンロードする
3. ダウンロードしたファイルをダブルクリックし、画面の案内どおりに進める
4. インストールが終わったら、スタートメニューから **pita** を起動する
5. あとは普段どおりコピーするだけ。**Ctrlキーを2回押す**と履歴が出て、
   ↑↓で選んでEnterで貼り付けられる

### 「WindowsによってPCが保護されました」と出たら

個人開発のアプリのため、署名がなく警告が出ることがある。
**「詳細情報」→「実行」** の順に押せばインストールできる。
心配な場合は、このリポジトリのソースを確認してから使ってほしい。

### インストールせずに使いたい場合（ポータブル版）

Releases の **`pita-portable.zip`** をダウンロードして展開し、
中の `pita.exe` をダブルクリックするだけ。不要になったらフォルダごと消せばよい。

### パソコン起動時に自動で立ち上げたい場合

1. `Win + R` キーを押し、`shell:startup` と入力してEnter
2. 開いたフォルダに、pita のショートカットを入れる
   （スタートメニューの pita を右クリック →「ファイルの場所を開く」→
   ショートカットをコピーして貼り付け）

### アンインストール

Windowsの「設定」→「アプリ」→「インストールされているアプリ」→
**pita** →「アンインストール」。ポータブル版はフォルダを削除するだけ。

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

### E2Eテスト

Web版UIをPlaywrightで自動操作して検証します（履歴追加、検索、キーボード操作、
まとめ選択、並び替え、除外ルール、一時停止、ピン留め、FIFO、空状態）。
Ctrl2回押し・自動貼り付け・クリップボード監視などWindows実機依存の部分は対象外です。

```sh
npx playwright install chromium  # 初回のみ
npm run test:e2e
```

既存のChromiumを使う場合は `PITA_CHROMIUM=/path/to/chrome npm run test:e2e`。

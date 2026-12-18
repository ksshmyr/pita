# pita デスクトップ版（Tauri）セットアップ

pita はデスクトップアプリです。UI は Vite + React + TypeScript、
シェルは Tauri v2（Rust）です。

## 前提

- Node.js
- Rust（rustup でインストール）: https://rustup.rs
- Windows の場合: Microsoft C++ Build Tools と WebView2（通常は導入済み）

## アイコンの生成

アイコンファイル（`src-tauri/icons/`）はリポジトリに含まれていません。
元画像を用意して次を実行してください。

```sh
npm run tauri icon path/to/icon.png
```

## 開発

```sh
npm install
npm run tauri dev
```

## ビルド

```sh
npm run tauri build
```

## 現在の実装

- 履歴リストUI（クリック/Enterでコピー、タイプで検索、
  Ctrl+クリック複数選択のまとめコピー、↑↓選択、Escクリア）
- OSクリップボード自動監視（WM_CLIPBOARDUPDATEイベント通知、自分のコピーは除外）
- クイック呼び出し: Ctrl+Shift+V でウィンドウ表示/非表示
  （Clibor の Ctrl 2回押しは代替。理由は docs/windows-build.md）
- 選択後はウィンドウが隠れて貼り付け先に戻る
- 新しい順 / よく使う順 の切り替え
- 履歴は localStorage に保存（最大1万件）

## 今後の候補

- Ctrl 2回押しでの呼び出し（低レベルフックの実機検証後）
- Ctrl+V 自動送信（フォーカス遷移の安定確認後）
- 除外ルール（秘密情報を記録しない）
- 定型文（ピン留め）
- 時間の塊（セッション）表示

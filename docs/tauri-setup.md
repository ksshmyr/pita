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

- 履歴リストUI（貼り付けで追加、クリックでコピー、タイプで検索、
  Ctrl+クリック複数選択のまとめコピー）
- クイック呼び出し: Ctrl+Shift+V でウィンドウ表示/非表示
  （Clibor の Ctrl 2回押しは今後キーイベント監視で置き換え予定）
- 履歴は localStorage に保存（最大1万件）

## 今後の候補

- OSクリップボードの自動監視（コピーした瞬間に履歴へ）
- Ctrl 2回押しでの呼び出し
- 時間の塊（セッション）表示
- キーボード操作（↑↓ Enter / Esc）
- 使用頻度ベースの並び替え

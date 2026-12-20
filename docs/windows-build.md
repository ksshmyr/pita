# pita を Windows でビルドして使う手順

## できること（デスクトップ版）

- コピーしたテキストを自動で履歴に記録（WM_CLIPBOARDUPDATEイベント通知、最大10,000件、localStorage保存）
- Ctrl+Shift+V で履歴ウィンドウの表示/非表示（ダブルCtrlの代替。下記参照）
- ↑↓で選択、Enterまたはクリックでコピーしてウィンドウが隠れ、貼り付け先に戻る。そのまま Ctrl+V で貼れる
- Esc: 検索中はクリア、検索が空ならウィンドウを隠す
- タイプ検索、Ctrl+クリック複数選択のまとめコピー、新しい順/よく使う順の切り替え

## 前提のインストール（Windows）

1. Node.js LTS: https://nodejs.org/
2. Rust: https://rustup.rs/ から rustup を実行し、既定の stable を入れる
3. Microsoft C++ Build Tools: https://visualstudio.microsoft.com/visual-cpp-build-tools/
   「C++ によるデスクトップ開発」ワークロードを選ぶ
4. WebView2: Windows 11 は通常導入済み。なければ https://developer.microsoft.com/microsoft-edge/webview2/

## ビルド

```powershell
git clone https://github.com/ksshmyr/pita.git
cd pita
npm install
npm test
npm run tauri build
```

成果物は `src-tauri/target/release/` 以下。
インストーラは `src-tauri/target/release/bundle/`（msi / nsis）に出る。
普段使いはインストーラを実行する。自動起動はインストール時の既定で有効になり、設定でオフにできる（オフの選択はアップグレードでも守られ、アンインストールで登録も消える）。

開発中は次で起動できる（ホットリロード付き）。

```powershell
npm run tauri dev
```

## アイコン

`src-tauri/icons/` 一式はバイナリのためリポジトリに含まれていない。
原稿 `app-icon.svg` から生成する（CIでも同じ手順）。

```powershell
npm run tauri icon app-icon.svg
```

## GitHub Actions でのビルド検証

`.github/workflows/windows-build.yml` が、main への push と PR ごとに
windows-latest 上で次を実行する。

1. Node 22 / Rust stable（MSVC）セットアップ、Cargo キャッシュ
2. `npm ci`、`npm test`、`npm run lint`
3. `npm run tauri icon app-icon.svg` でアイコン生成
4. `npm run tauri build`
5. 成果物（msi / nsis インストーラと `pita.exe`）を
   artifact `pita-windows-<sha>` としてアップロード（30日保持）

Actions タブの実行結果から artifact をダウンロードすれば、
Windows実機に Rust 環境がなくてもインストーラを試せる。
手動実行は Actions タブの「Windows build」→ Run workflow。

## 設計上の判断と未実装部分

### ダブルCtrl呼び出しについて

クリボーの Ctrl 2回押しは、修飾キー単体の連続押しを検出する低レベルキーフックが必要で、
Tauri のグローバルショートカットAPIでは登録できない。
代替として Ctrl+Shift+V を採用している。
将来 `rdev` 等のフックで実装する場合は、誤爆（通常のCtrl操作との競合）と
セキュリティソフトの誤検知を実機で検証してから入れる。

### 選択したら貼り付け先に戻る挙動

Enter/クリックでコピー後、ウィンドウを隠す。Windowsでは直前に使っていた
アプリへフォーカスが戻るので、そのまま Ctrl+V で貼り付けられる。
Ctrl+V のキー送信まで自動化していない理由: フォーカス遷移のタイミングを誤ると
意図しない場所へ貼り付ける事故になるため。実機で安定を確認できたら
`enigo` 等で「隠す→少し待つ→Ctrl+V送信」を追加する。

### クリップボード監視の方式

公式プラグイン（tauri-plugin-clipboard-manager）に変更イベントがないため、
フロントエンドから 500ms 間隔で読み取るポーリング方式。
自分のコピーは反響として除外し、重複は履歴側で吸収する。
画像などテキストでない内容は無視する（pitaはテキスト専念）。

### 除外ルール（未実装・重要）

パスワードマネージャ等からコピーした秘密情報も履歴に残る。
Ditto/CopyQ は除外パターンを持つ。pita でも次に
「特定パターン・特定アプリ由来を記録しない」除外ルールを入れること。
それまでは、秘密情報をコピーした後は履歴から該当項目を消す運用にする。

### ビルド確認の状態

開発VMに Rust ツールチェーンがないため、ローカルではデスクトップ版ビルド未検証。
代わりに GitHub Actions（上記）が windows-latest で実ビルドして検証する。
フロントエンド（npm test / build / lint）はローカルでも通過済み。
ただし Ctrl 2回押しフックや自動貼り付けの実機挙動は CI では確認できないため、
artifact のインストーラを Windows実機で試す確認が別途必要。

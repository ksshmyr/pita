# pita-native-win32 — Win32 直書き試作

Tauri 版 pita の UI（検索欄＋履歴リスト、墨色と生成り）を、フレームワーク無しの
Win32 標準コントロール＋`windows` クレート（windows-rs）直書きでどこまで再現できるか測る試作。

## 状態（2026-12-20 時点）

- **型確認まで完了**: Linux 上で `cargo check --target x86_64-pc-windows-msvc`
  （dev / release 両方）警告なしで通過。
- **リンク・実行は未検証**: 開発環境に MSVC リンカ（`link.exe`）と Windows 実機が無い。
  `cargo build --release --target x86_64-pc-windows-msvc` はコード生成まで進み、
  `linker 'link.exe' not found` で止まることを確認済み。
- したがって見た目・IME・a11y・manifest 埋め込みはすべて**実機確認待ち**（末尾の確認リスト参照）。

## できること

- ウィンドウ 420×560（96dpi 基準、PerMonitorV2 で自前スケーリング）、最小 320×400
- 検索欄（標準 `EDIT`、キューバナー「検索…」）＋リスト（標準 `ListBox` を
  `LBS_OWNERDRAWFIXED | LBS_HASSTRINGS` で owner-draw）＋ステータス（標準 `STATIC`）
- ダミーデータ 25 件（日本語・URL・コード・定型文）。タイプで部分一致絞り込み
  （大文字小文字は無視。ひらがな⇔カタカナの同一視はしていない）
- ↑↓ / PageUp / PageDown で選択、Enter・ダブルクリックで確定
  （ステータスとタイトルバーに表示）、Esc で終了、Tab / Shift+Tab で検索欄⇔リスト移動
- IME 変換中は Enter / Esc / ↑↓ を横取りしない
  （`WM_IME_STARTCOMPOSITION`〜`ENDCOMPOSITION` を追跡し、変換確定・候補選択を IME に任せる）
- 配色は既存 pita UI v3（ライト）の値: 生成り地 `#f3eee3`、面 `#faf6ec`、墨 `#26221c`、
  muted `#575046`、罫線 `#d6cdb8`。選択行は墨地・生成り文字、行番号と行間罫線を owner-draw

## 構成

| ファイル | 内容 |
|---|---|
| `src/main.rs` | 本体すべて（701 行）。ウィンドウクラス登録、子コントロール生成、サブクラス化、owner-draw、DPI、レイアウト |
| `build.rs` | `app.manifest` を MSVC リンカ引数 `/MANIFEST:EMBED` で埋め込む（15 行） |
| `app.manifest` | Common-Controls 6.0（テーマ表示）＋ PerMonitorV2 DPI ＋ Windows 10/11 対応宣言 |
| `Cargo.toml` | 依存は `windows = "0.62"` のみ（既存 pita と同じ系統）。release は `opt-level="s"` + LTO + strip |

依存の実数（`Cargo.lock`）: 直接依存 1（windows 0.62.2）。推移的には実行時クレート 9
（windows / -core / -collections / -future / -link / -numerics / -result / -strings / -threading）、
ビルド時 proc-macro 系 6（windows-implement / -interface / syn / quote / proc-macro2 / unicode-ident）。
実行時はシステム DLL（user32 / gdi32 / comctl32 等）だけにリンクする想定。

## ビルド方法

### Windows 実機

前提: Rust（stable）＋ Visual Studio Build Tools の「C++ によるデスクトップ開発」
（MSVC リンカと Windows SDK が必要）。

```powershell
rustup target add x86_64-pc-windows-msvc   # 既定ホストが MSVC なら省略可
cargo build --release
.\target\release\pita-native-win32.exe
# サイズ実測
(Get-Item .\target\release\pita-native-win32.exe).Length
```

デバッグビルド（`cargo run`）ではコンソールが付き、release では付きません
（`#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`）。

### CI（GitHub Actions 例）

```yaml
name: windows
on: [push, workflow_dispatch]
jobs:
  build:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with:
          targets: x86_64-pc-windows-msvc
      - run: cargo build --release --target x86_64-pc-windows-msvc
      - name: size
        shell: pwsh
        run: (Get-Item target\x86_64-pc-windows-msvc\release\pita-native-win32.exe).Length
      - uses: actions/upload-artifact@v4
        with:
          name: pita-native-win32
          path: target/x86_64-pc-windows-msvc/release/pita-native-win32.exe
```

### Linux 上での型確認（リンク不可）

```bash
export PATH="$HOME/.cargo/bin:$PATH"
rustup target add x86_64-pc-windows-msvc
cargo check --target x86_64-pc-windows-msvc
```

## 計測メモ

### 記述量

- Rust 合計 **716 行**（`src/main.rs` 701 行＋`build.rs` 15 行）。うち空行を除く 659 行、
  コメント 65 行、ダミーデータ 25 行。
- 内訳（main.rs）: ヘッダ・配色定義 47 / データ 28 / ヘルパ・状態・フォント 94 /
  絞り込み・選択・確定 103 / レイアウト 26 / 配色・owner-draw 63 /
  サブクラス（キー処理）80 / wndproc 200 / main 60。
- **定型コードの割合は約 7 割**という感触。アプリ固有の判断（絞り込み・選択・確定・
  行の描き方・データ）は約 190 行（3 割弱）で、残りはウィンドウ生成、子コントロール生成、
  サブクラス化、GDI オブジェクトの生成・破棄、DPI 対応、レイアウト計算、
  `SendMessageW` の定型呼び出しといった Win32 の作法。
  ただし定型部分も「書けば終わり」ではなく、再入（`SendMessage` が同期的に自分の
  wndproc へ戻る）で `&mut` を跨がない、GetMessageW の -1、IME 変換中のキー横取り回避など、
  知らないと踏む罠が点在する。
- windows クレートの摩擦: 定数の置き場所が直感と違う（`SS_*` が
  `Win32_System_SystemServices` feature にある等）ため、feature 追加の試行錯誤が要る。
  エラーは型で出るので、生成バインディングを grep すれば解決は速い。

### バイナリサイズ（推定・未実測）

リンクできていないため**推定**。根拠は依存構成と既存実例:

- 直接依存は windows クレートのみで、これは実質「システム DLL への薄いラッパ」。
  実行時コードの本体は Rust std ＋自前コード約 700 行。
- 既存実例: windows クレート直書きの最小 Win32 アプリ（約 340 行、release）で約 134KB
  という実測報告がある（<https://jeff-mitchell.dev/blog/win32-is-the-floor-notes-on-native-guis-in-rust/>）。
  Rust の hello world 系も release + strip で 150〜300KB 程度が目安とされる。
- 本試作は `opt-level="s"` + LTO + strip、`panic=abort` なし。**推定 150〜350KB**。
  実機/CI で `Get-Item` 実測するまでは確定値として扱わないこと。
- 比較として既存 Tauri 版 pita の配布物は 16.7MB（CI artifact、2026-12-20 時点の記録）。
  桁が 2 つ違う見込みだが、Tauri 版は WebView2 前提のフル機能、本試作は UI の骨だけなので
  単純比較はできない。

### IME / a11y が OS 任せになる根拠

標準コントロールを使う限り、変換・候補ウィンドウ・スクリーンリーダー連携の実装は
アプリ側に無い。Microsoft 公式ドキュメント上の裏付け:

- IME: IME はアプリより下の層でキー入力を横取りし、確定文字列を `WM_CHAR` で渡すため
  「IME の存在はアプリに対して透過的」とされる
  (<https://learn.microsoft.com/en-us/windows/win32/dxtecharts/using-an-input-method-editor-in-a-game>)。
  IME 非対応アプリでも `DefWindowProc` が既定 IME ウィンドウへ中継する
  (<https://learn.microsoft.com/en-us/windows/win32/intl/ime-messages>)。
  標準 EDIT には変換文字列の扱いを調整する `EM_SETIMESTATUS` まで用意されている
  (<https://learn.microsoft.com/en-us/windows/win32/controls/em-setimestatus>)。
  ただし「変換中の Enter をアプリが横取りしない」配慮はアプリ側の責任として残る（本試作で実装）。
- a11y (MSAA): `Edit` / `ListBox` / `Static` などシステム提供コントロールは、
  アプリが MSAA を実装しなくても Oleacc.dll が `IAccessible` 情報を公開する
  (<https://learn.microsoft.com/en-us/windows/win32/winauto/appendix-a--supported-user-interface-elements-reference>)。
  EDIT は `ROLE_SYSTEM_TEXT` で値＝入力文字列を公開する
  (<https://learn.microsoft.com/en-us/windows/win32/winauto/edit-control>)。
- a11y (UI Automation): Microsoft は Win32 等の標準コントロール向けプロキシを供給しており、
  カスタムコントロールでなければ自前プロバイダは不要
  (<https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-clientsideprovider>、
  <https://learn.microsoft.com/en-us/windows/win32/winauto/architecture-and-interoperability>)。
- 注意: owner-draw でも `LBS_HASSTRINGS` で文字列をコントロールに保持させれば項目名は残る
  （<https://learn.microsoft.com/en-us/windows/win32/controls/list-box-styles>）。
  逆に文字列を持たせない owner-draw / 自前描画リストにすると、項目名の公開は自前実装になる。
  本試作がこの形を選んだ理由。実機で Narrator / Accessibility Insights での確認は未実施。

### 配色・見た目の自由度の限界

| 部位 | 手段 | 墨・生成りの再現 |
|---|---|---|
| ウィンドウ地 | `WM_ERASEBKGND` + ブラシ | 自由（`#f3eee3`） |
| 検索欄の文字・地 | `WM_CTLCOLOREDIT` | 自由（墨文字・`#faf6ec` 地） |
| リストの地（項目外の余白） | `WM_CTLCOLORLISTBOX` | 自由 |
| リスト項目・選択行 | owner-draw（`WM_DRAWITEM`） | 自由（墨地選択・行番号・罫線・省略表示） |
| ステータス文字・地 | `WM_CTLCOLORSTATIC` | 自由 |
| 検索欄/リストの**枠線** | `WS_BORDER` | **不可**。色はテーマ/システム任せで `#d6cdb8` にできない。枠を消して地色差だけで区切る手はあるが、フォーカス表示が弱くなる |
| **スクロールバー** | 標準 `WS_VSCROLL` | **不可**。テーマ描画のまま。色を変えるには自前スクロールバー実装が要る |
| **タイトルバー・ウィンドウ枠** | OS 描画 | **不可**（DWM の色指定 API で多少は寄せられるが、本試作では未使用）。システムがダークモードだとタイトルバーだけ暗く、生成りの本体とちぐはぐになる |
| 検索欄の**選択範囲・キャレット・プレースホルダ**色 | 標準 EDIT | **不可**（選択はシステムのハイライト色）。キューバナーの文字色も指定できない |
| フォーカス枠（点線） | `DrawFocusRect` | 形は標準の点線。色は XOR 描画で指定不可 |
| 角丸・影・余白の質感 | — | 標準コントロールは直角・影なし。v3 の「角 2px・影なし」とは相性が良いが、角丸が欲しくなると owner-draw でも枠の外は描けない |
| ダークモード追従 | — | 本試作はライト固定。追従するにはシステムテーマ検知＋配色切替＋再描画を自前で書く |

要点: 「地と文字と選択行」は標準コントロール＋owner-draw で v3 配色をほぼ再現できる。
残るのは枠線・スクロールバー・タイトルバー・EDIT 内の選択色といった
**テーマが描く部分**で、ここを詰めるほど標準コントロールを捨てて自前描画に寄り、
IME/a11y を OS 任せにできる利点が痩せていく。

owner-draw が要る箇所はリスト項目だけ（選択色を墨にするため）。
owner-draw 無しの素の ListBox だと `WM_CTLCOLORLISTBOX` で地と文字は変えられても
選択行はシステムのハイライト色（通常は青系）のままになる。

## 実機確認リスト（未検証項目）

1. `cargo build --release` が通り、exe サイズが推定範囲（150〜350KB）に収まるか
2. manifest が埋め込まれ、EDIT/ListBox/スクロールバーがテーマ表示になるか
   （クラシック表示なら `/MANIFEST:EMBED` の効き方を疑い、`mt.exe` 埋め込み等に切替）
3. 見た目: 枠線の色・太さ、フォント（Yu Gothic UI）、行高 30px の密度、余白
4. IME: 変換中の Enter（確定）/ Esc（取消）/ ↑↓（候補選択）がアプリに横取りされないか。
   変換中に絞り込みが走るか（`EN_CHANGE` のタイミング）
5. a11y: Narrator で検索欄・リスト項目が読めるか、選択変更が通知されるか
6. DPI: 125%/150% のモニタへ移動して文字・行高・レイアウトが追従するか
7. ダークモードの Windows でタイトルバーとの不整合がどの程度目立つか

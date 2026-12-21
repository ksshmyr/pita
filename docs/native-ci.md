# Win32 ネイティブ版を CI でビルドする手順

作成: 2026-12-20。対象は Win32 直ネイティブ版（`pita-native-win32`）。
ワークフローファイル（`.github/workflows/windows-build.yml`）は Muse の
GitHub App に workflows 権限がなく push できない（403。`docs/ci-windows-build-fix.md`
参照）ため、ここには変更案と適用手順だけを記録する。適用はリポジトリ所有者が
GitHub の Web 画面かローカル git で行う。

## 現行ワークフローの確認結果（2026-12-20 時点）

`.github/workflows/windows-build.yml`（参照用コピー `~/workspace/windows-build.yml`
と同一内容を確認済み）:

- トリガー: `main` への push、`v*` タグ、pull_request、workflow_dispatch
- `permissions: contents: read`（release ジョブだけ `contents: write`）
- concurrency: `windows-build-${{ github.ref }}`、古い実行はキャンセル
- ジョブ `build-windows`（windows-latest、45 分）:
  Node 22 / Rust stable（MSVC）→ `npm ci` → `npm test` → `npm run lint` →
  アイコン生成 → `npm run tauri build`（署名用 Secrets 2 つを環境変数で渡す。
  未登録なら空文字で署名なしビルド）→ ポータブル zip →
  artifact `pita-windows-<sha>`（msi / nsis / sig / pita.exe / zip、30 日保持）
- ジョブ `release`（`v*` タグ時のみ、ubuntu-latest）:
  artifact を取得し、`.sig` があれば updater 用 `latest.json` を作って
  GitHub Releases へ掲載

注意: pita はリポジトリルートに `package.json` がある構成で、`app/` 配下では
ない（実行 #4 の失敗原因）。ネイティブ版のパスを足すときもこの前提を壊さない。

## 方針

- Tauri 版ジョブ（`build-windows`）には一切触らない。ネイティブ版は
  **独立ジョブを並列追加**し、失敗しても Tauri 版 artifact は出る形にする。
- ネイティブ版コードの置き場所は移行期はサブディレクトリを想定する
  （下記 YAML の `native/` は実際の配置に合わせて置換すること。
  現在の開発ツリー名は `pita-native-win32/`）。
  切り替え完了後にルートへ移す場合は `working-directory` と
  artifact パスからプレフィックスを外すだけ。
- Secrets は不要（DPAPI・WinHTTP とも OS 機能。署名も現行同様なし）。
  Tauri 用署名 Secrets はネイティブジョブへ渡さない。
- リリース掲載（`release` ジョブ）への組み込みは切り替え判断後にする。
  先に `needs` に足すと、ネイティブ版の失敗が Tauri 版リリースまで止める。
- ブランチ保護の必須チェックにも最初は入れない。安定してから足す。

## 追加するジョブ（変更案）

`jobs:` の `build-windows` の後、`release` の前に次を挿入する。
`native` の部分は実際の配置ディレクトリ名に置換する。

```yaml
  # Win32 ネイティブ版。Tauri 版ジョブとは独立に並列で回す。
  # 失敗しても Tauri 版 artifact には影響しない。
  build-native-windows:
    runs-on: windows-latest
    timeout-minutes: 20
    defaults:
      run:
        working-directory: native
    steps:
      - name: Checkout
        uses: actions/checkout@v4

      - name: Setup Rust (stable, MSVC)
        uses: dtolnay/rust-toolchain@stable
        with:
          targets: x86_64-pc-windows-msvc

      - name: Cache Cargo
        uses: Swatinem/rust-cache@v2
        with:
          workspaces: native
          # src-tauri 側のキャッシュと混ぜない
          shared-key: native-windows

      # lib のテスト（core / storage / backup / update）と bin の
      # コンパイルをまとめて確認する。Cargo.lock はリポジトリに置き、
      # --locked で依存の勝手な更新を防ぐ。
      - name: Native tests
        run: cargo test --locked

      - name: Build native app (Windows)
        run: cargo build --release --locked

      # サイズ実測をログと Summary に残す（軽量化の判断材料）
      - name: Report exe size
        shell: pwsh
        run: |
          $exe = Get-Item target/release/pita-native-win32.exe
          "$($exe.Name): $($exe.Length) bytes" | Tee-Object -FilePath $env:GITHUB_STEP_SUMMARY -Append

      # ポータブル版: zip を展開して exe を実行するだけ。
      - name: Make portable zip
        shell: pwsh
        run: |
          New-Item -ItemType Directory -Force portable | Out-Null
          Copy-Item target/release/pita-native-win32.exe portable/
          Compress-Archive -Path portable/* -DestinationPath pita-native-portable.zip -Force

      - name: Upload native exe
        uses: actions/upload-artifact@v4
        with:
          name: pita-native-windows-${{ github.sha }}
          if-no-files-found: error
          retention-days: 30
          path: |
            native/target/release/pita-native-win32.exe
            native/pita-native-portable.zip
```

補足:

- `upload-artifact` の `path` は `working-directory` の影響を受けないため、
  リポジトリルートからの相対パスで書く（上記の通り）。
- バイナリ名は現行パッケージ名のまま `pita-native-win32.exe`。
  切り替え時に `pita.exe` へ改名する場合は、Tauri 版 artifact と
  同名衝突しないよう artifact 名・zip 名の区別を維持すること。
- トリガーに `paths:` フィルタは付けない。付けると Tauri 版ジョブの
  実行条件まで変わる。Windows ランナーの消費が気になる段階になったら、
  `dorny/paths-filter` 等でジョブ単位の条件分岐を別途入れる。
- `cargo test` にはバックアップ暗号化（PBKDF2 210,000 回）のテストが
  含まれ、数十秒かかる。20 分のタイムアウトで十分な見込みだが、
  初回実行で実測して調整すること。

### 任意: Linux での lib テストジョブ

`windows` クレートは `cfg(windows)` 限定依存にしてあるため、core /
storage / backup / update の純粋部分は Linux でもテストできる。
Windows ランナーより速く安いので、速いフィードバック用に足してもよい。

```yaml
  test-native-linux:
    runs-on: ubuntu-latest
    timeout-minutes: 15
    defaults:
      run:
        working-directory: native
    steps:
      - name: Checkout
        uses: actions/checkout@v4
      - name: Setup Rust (stable)
        uses: dtolnay/rust-toolchain@stable
      - name: Cache Cargo
        uses: Swatinem/rust-cache@v2
        with:
          workspaces: native
          shared-key: native-linux
      # bin (Win32 シェル) は Linux でビルドできないため lib のみ
      - name: Native lib tests (Linux)
        run: cargo test --lib --locked
```

## リリースへ載せる場合（切り替え判断後の第 2 段階）

1. `release` ジョブの `needs` を `[build-windows, build-native-windows]` にする。
2. artifact 取得ステップをもう 1 つ足す。

   ```yaml
       - name: Download native build artifacts
         uses: actions/download-artifact@v4
         with:
           name: pita-native-windows-${{ github.sha }}
           path: dist-native
   ```

3. `softprops/action-gh-release` の `files:` に
   `dist-native/pita-native-portable.zip` を足す。
   Tauri 版の `pita-portable.zip` と名前が分かれているので衝突しない。
4. ネイティブ版の自動更新は Tauri updater が使えないため、`latest.json`
   の生成は Tauri 版用としてそのまま残すか、切り替え時に廃止する。
   ネイティブ版は GitHub Releases API 方式の自前自動更新
   （`native/src/update.rs`、docs/native-updater.md）で、配布物の名前の
   約束は下記「自動更新用のリリース配布物」。

バージョン管理は、ネイティブ版では `native/Cargo.toml` の `version` が正
（更新検知は `CARGO_PKG_VERSION` を使う）。タグ `v*` を打つ前に、
Tauri 版の 3 か所（`docs/updater.md`）と合わせて上げること。

## 適用手順

1. ネイティブ版コードをリポジトリへ入れる（配置ディレクトリ名を決め、
   `Cargo.lock` もコミットする）。
2. GitHub の Web 画面で `.github/workflows/windows-build.yml` を開き、
   上記ジョブを `build-windows` の後・`release` の前に挿入して
   コミットする（またはローカルで編集して push）。
   `native` の置換漏れがないか確認する。
3. コミットで push トリガーが走る。Actions タブで
   `build-native-windows` が成功し、artifact
   `pita-native-windows-<sha>` が上がっていることを確認する。
   手動で回す場合は Actions →「Windows build」→ Run workflow。
4. artifact をダウンロードし、Windows 実機で確認する:
   - exe サイズが Summary の値と一致するか
   - 起動し、既存の `%APPDATA%\com.ksshmyr.pita\history.dpapi` を
     そのまま読めるか（Tauri 版からの履歴引き継ぎ）
   - バックアップの書き出し／読み込み（パスフレーズあり・なし）
   - 更新検知（新しいタグを打った後、1 日 1 回の確認で通知が出るか）
5. 問題があれば追加ジョブだけを削除すれば元に戻る
   （Tauri 版ジョブとリリース経路は無変更のため）。

## 未決事項

- ネイティブ版コードの最終配置（サブディレクトリ継続か、ルートへ移行か）と
  バイナリ名（`pita-native-win32.exe` のままか `pita.exe` か）。
- コード署名（SmartScreen 警告対策）は現行同様未対応。配布を本格化する
  段階で別途判断する。
- ネイティブ版の自動更新は実装済み（2026-12-21、docs/native-updater.md）。
  リリース配布物の名前の約束は下記「自動更新用のリリース配布物」。
  署名有効化（鍵生成・公開鍵設定・CI署名）は所有者PC作業として残る。

## native版インストーラー（NSIS）のCI組み込み（2026-12-21追加）

`build-native-windows` ジョブ自体は2026-12-20にWeb UIで挿入済み
（Run #33で成功、exe 2,351,104 bytes）。インストーラーは
`native/installer/pita-native.nsi`（ユーザー単位、自動起動既定オン、
アンインストールで解除。仕様はスクリプト冒頭コメント）。
アイコンは `src-tauri/icons/icon.ico`（バイナリのためリポジトリに無く
Tauri ジョブが生成）が無ければ、コンパイル時に同梱の
`native/installer/icon.ico.b64`（同じ絵柄の icon.ico を base64 化した
テキスト）を certutil で `native/installer/icon.ico` に復元する。
当初は `make-icon.ps1` で生成していたが、CI（Run #39）で
PowerShell ParserError になったため certutil 方式に変えた。
certutil の呼び方は素の名前でも System32 明示でも不可:
makensis は 32bit のため System32 が SysWOW64 へリダイレクト
され、そこに無い certutil が見つからない（Run #40）。
`%SystemRoot%\Sysnative\certutil.exe`（32bit プロセスから実
System32 を指す別名）を第一候補にし、Sysnative が使えない
環境（64bit makensis / 32bit Windows）向けに
`%SystemRoot%\System32\certutil.exe` へフォールバックする。
入出力パスは相対指定（`icon.ico.b64` → `icon.ico`）:
makensis は既定でスクリプトフォルダへ CD する。
FILEDIR プリデファインは起動時の相対指定（`installer\...`）の
まま展開されるため、CD 後に付けると
`installer\installer\icon.ico.b64` の二重パスになり
CertUtil が ERROR_PATH_NOT_FOUND で落ちる（Run #41）。
絵柄を変える場合は make-icon.ps1 で icon.ico を作り直し、
`certutil -encode icon.ico icon.ico.b64` で更新する。
追加のCIステップは不要。
CIでビルドするには、同ジョブの「Make portable zip」の後、
「Upload native exe」の前に次の3ステップを挿入し、upload の path に
`native/installer/pita-native-setup.exe` を1行足す。
挿入は所有者がGitHub Web UIで行う（connectorにworkflows権限なし）。

```yaml
      - name: Install NSIS
        shell: pwsh
        run: choco install nsis -y --no-progress

      - name: Build native installer (NSIS)
        shell: pwsh
        run: |
          $makensis = "${env:ProgramFiles(x86)}\NSIS\makensis.exe"
          & $makensis /DEXE_PATH="$PWD\target\release\pita-native-win32.exe" installer\pita-native.nsi
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
          $setup = Get-Item installer\pita-native-setup.exe
          "$($setup.Name): $($setup.Length) bytes" | Tee-Object -FilePath $env:GITHUB_STEP_SUMMARY -Append

      # サイレントインストール→自動起動の既定登録→オフ保持→
      # アンインストールで解除、までランナー上で実測する
      - name: Test native installer (silent install/uninstall)
        shell: pwsh
        run: ./installer/test-installer.ps1 -SetupPath "$PWD\installer\pita-native-setup.exe"
```

注意:

- ジョブの `working-directory: native` 前提の相対パス。
- バージョンはスクリプトの `VERSION` 既定値（`native/Cargo.toml` と
  合わせて上げる。CIから `/DVERSION=x.y.z` で渡してもよい）。
- スモークテストはレジストリの Run / マーカーを初期化してから回す。
  ランナーは使い捨てなので実機の状態には影響しない。
- リリース掲載は切り替え判断後。載せる場合は `release` ジョブの
  files に `pita-native-setup.exe` を足す。

## 自動更新用のリリース配布物（2026-12-21追加）

自動更新（docs/native-updater.md）は Releases の配布物を名前で選ぶ。
`v*` タグのリリースには次を置くこと。workflow 変更は所有者が
GitHub Web UI で行う（connector に workflows 権限なし）。

- `pita-native-win32.exe`（ポータブル版。zip ではなく exe 単体も置く）
- `pita-native-setup.exe`（インストーラー版）
- 各配布物の `<名前>.sha256`（`<hex>  <名前>` 形式）
- 署名有効化後は各配布物の `<名前>.sig`（minisign 署名。秘密鍵は
  GitHub Secrets、公開鍵は `native/src/update.rs` の `UPDATE_PUBLIC_KEY`）

`build-native-windows` ジョブでチェックサムを作るステップ例
（インストーラービルドの後、upload の前。upload の path にも足す）:

```yaml
      - name: Make checksums for auto-update
        shell: pwsh
        run: |
          foreach ($f in @("target/release/pita-native-win32.exe", "installer/pita-native-setup.exe")) {
            $hash = (Get-FileHash $f -Algorithm SHA256).Hash.ToLower()
            $name = Split-Path $f -Leaf
            "$hash  $name" | Set-Content -Encoding ascii "$f.sha256"
          }
```

`release` ジョブでは、native artifact のダウンロード
（上記「リリースへ載せる場合」）に加えて `files:` へ次を足す:

```yaml
            dist-native/pita-native-win32.exe
            dist-native/pita-native-win32.exe.sha256
            dist-native/pita-native-setup.exe
            dist-native/pita-native-setup.exe.sha256
```

注意:

- artifact 内の配置（`target/release/` や `installer/` のサブフォルダ）が
  そのまま残る場合は、release 側で平らに置き直してから掲載する。
  配布物名が上記と一致しないと自動更新は取得できない
  （検知通知と手動ダウンロードには倒れる）。
- バージョンは `native/Cargo.toml`・インストーラーの `VERSION`・
  Tauri版3か所（docs/updater.md）を揃えてからタグを打つ。

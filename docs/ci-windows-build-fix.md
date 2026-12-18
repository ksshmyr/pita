# Windows build CI 修正案（2026-12-18、訂正版）

## 何が間違っていたか

- 実行#1・#2: 置かれたワークフローがルートで `cargo build --release --locked` を実行する別内容で、pitaの構成と合っていなかった。
- 実行#4: 「Setup Node.js」ステップで失敗。原因は `cache-dependency-path: app/package-lock.json` のパスが解決できないこと。pitaは `app/` 配下ではなく、リポジトリルートに `package.json` / `package-lock.json` がある構成。`app/` 前提のパスはすべて誤り。

## pitaの実際の構成（2026-12-18確認）

- `package.json` / `package-lock.json`: リポジトリルート
- Rustコード: `src-tauri/`（`Cargo.toml`、`tauri.conf.json`、`src/`）
- アイコン原稿: ルートの `app-icon.svg`。生成は `npm run tauri icon app-icon.svg`
- ビルド: ルートで `npm run tauri build`（beforeBuildCommandでフロントエンドもビルドされる）
- 成果物: `src-tauri/target/release/pita.exe` と `src-tauri/target/release/bundle/` 配下の msi / nsis

## 修正方法

MuseのGitHub Appには workflows 権限がなく、ワークフローファイルのpushは403で拒否されます。そのため、リポジトリ所有者がGitHubのWeb画面で `.github/workflows/windows-build.yml` を開き、内容を下記の全文に置き換えてコミットしてください。**`app/` を付け足したり、パスを書き換えたりしないこと。** コミットするとpushトリガーでWindows buildが自動で走ります。

```yaml
name: Windows build

# pita はリポジトリルートに package.json / package-lock.json がある構成。
# app/ 配下ではない。working-directory や cache-dependency-path に
# app/ を付けると失敗する（実行#4の失敗原因）。
# Rustコードは src-tauri/ にある。

on:
  push:
    branches: [main]
    tags: ["v*"]
  pull_request:
  workflow_dispatch:

permissions:
  contents: read

concurrency:
  group: windows-build-${{ github.ref }}
  cancel-in-progress: true

jobs:
  build-windows:
    runs-on: windows-latest
    timeout-minutes: 45
    steps:
      - name: Checkout
        uses: actions/checkout@v4

      - name: Setup Node.js
        uses: actions/setup-node@v4
        with:
          node-version: 22
          cache: npm
          cache-dependency-path: package-lock.json

      - name: Setup Rust (stable, MSVC)
        uses: dtolnay/rust-toolchain@stable
        with:
          targets: x86_64-pc-windows-msvc

      - name: Cache Cargo
        uses: Swatinem/rust-cache@v2
        with:
          workspaces: src-tauri

      - name: Install frontend dependencies
        run: npm ci

      - name: Frontend tests
        run: npm test

      - name: Frontend lint
        run: npm run lint

      # アイコン一式はバイナリのためリポジトリに置かず、SVG原稿から生成する。
      - name: Generate icons
        run: npm run tauri icon app-icon.svg

      # bundle.targets は tauri.conf.json の "all"。
      # Windows では msi / nsis インストーラと exe が出る。
      # 署名鍵（docs/updater.md 第2段階）。Secrets 未登録の間は空文字で、
      # createUpdaterArtifacts: false のため署名なしビルドとして通る。
      - name: Build Tauri app (Windows)
        env:
          TAURI_SIGNING_PRIVATE_KEY: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}
          TAURI_SIGNING_PRIVATE_KEY_PASSWORD: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY_PASSWORD }}
        run: npm run tauri build

      # ポータブル版: zipを展開して pita.exe を実行するだけ。
      - name: Make portable zip
        shell: pwsh
        run: |
          New-Item -ItemType Directory -Force portable | Out-Null
          Copy-Item src-tauri/target/release/pita.exe portable/
          Copy-Item README.md portable/
          Compress-Archive -Path portable/* -DestinationPath pita-portable.zip -Force

      - name: Upload installers and exe
        uses: actions/upload-artifact@v4
        with:
          name: pita-windows-${{ github.sha }}
          if-no-files-found: error
          retention-days: 30
          path: |
            src-tauri/target/release/bundle/msi/*.msi
            src-tauri/target/release/bundle/nsis/*.exe
            src-tauri/target/release/bundle/**/*.sig
            src-tauri/target/release/pita.exe
            pita-portable.zip

  # v* タグを打ったときだけ、成果物を GitHub Releases に置く。
  release:
    if: startsWith(github.ref, 'refs/tags/v')
    needs: build-windows
    runs-on: ubuntu-latest
    permissions:
      contents: write
    steps:
      - name: Download build artifacts
        uses: actions/download-artifact@v4
        with:
          name: pita-windows-${{ github.sha }}
          path: dist

      - name: Build latest.json for updater
        shell: bash
        env:
          TAG: ${{ github.ref_name }}
          REPO: ${{ github.repository }}
        run: |
          python3 - <<'PY'
          import glob, json, os, datetime
          tag = os.environ["TAG"]
          version = tag.lstrip("v")
          repo = os.environ["REPO"]
          sigs = glob.glob("dist/**/*.sig", recursive=True)
          sig = next((s for s in sigs if "nsis" in s), sigs[0] if sigs else None)
          if not sig:
              print("no .sig found; skipping latest.json (stage 1 detection only)")
              raise SystemExit(0)
          installer = sig[:-4]
          name = os.path.basename(installer)
          manifest = {
              "version": version,
              "notes": f"pita {tag}",
              "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
              "platforms": {
                  "windows-x86_64": {
                      "signature": open(sig).read().strip(),
                      "url": f"https://github.com/{repo}/releases/download/{tag}/{name}",
                  }
              },
          }
          json.dump(manifest, open("dist/latest.json", "w"), indent=2)
          print("latest.json written for", name)
          PY

      - name: Publish GitHub Release
        uses: softprops/action-gh-release@v2
        with:
          generate_release_notes: true
          files: |
            dist/**/*.msi
            dist/**/*.exe
            dist/**/*.sig
            dist/pita-portable.zip
            dist/latest.json
```

## 成功したら確認すること

- Actionsの実行が緑になること
- artifact `pita-windows-<sha>` に msi / nsis exe / pita.exe / pita-portable.zip が入っていること
- 実機ではインストーラまたはポータブルzipで起動し、Ctrl2回押し・自動貼り付け・画像履歴を確認すること（CIでは確認できません）

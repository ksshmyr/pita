# Windows build CI 修正案（2026-12-18）

## 何が起きたか

実行#1（https://github.com/ksshmyr/pita/actions/runs/50250448405）と実行#2（https://github.com/ksshmyr/pita/actions/runs/50250509694）は、どちらも25〜28秒で失敗しました。

原因は、GitHub上に置かれた `.github/workflows/windows-build.yml` の中身が、pitaの構成と合っていないことです。現在のワークフローはリポジトリのルートで `cargo build --release --locked` を実行しますが、pitaはTauriアプリで、Rustコードは `src-tauri/` にあり、ルートに `Cargo.toml` も `Cargo.lock` もありません。さらにフロントエンド（React/Vite）のビルドも行われていないため、この形では成功しません。パッケージ手順が参照する `LICENSE-MIT` / `LICENSE-APACHE` もリポジトリにありません。

## 修正方法

MuseのGitHub Appには workflows 権限がなく、ワークフローファイルのpushは403で拒否されます（2026-12-18に再確認済み）。そのため、リポジトリ所有者がGitHubのWeb画面で `.github/workflows/windows-build.yml` を開き、内容を下記の全文に置き換えてコミットしてください。コミットするとpushトリガーでWindows buildが自動で走ります。

下記は、Node.js 22のセットアップ、`npm ci`、テスト、lint、アイコン生成、`npm run tauri build`（msi/nsisインストーラ＋exe）、ポータブルzip作成、artifactアップロード、`v*`タグ時のReleases掲載までを含む正しいワークフローです。

```yaml
name: Windows build

# pita は Windows 専用。開発VMに Rust がなくデスクトップ版が未検証のため、
# push / PR ごとに windows-latest で実ビルドして検証する。
# 成果物（インストーラと exe）は artifact としてダウンロードできる。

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

      # アイコン一式（src-tauri/icons/）はバイナリのためリポジトリに置かず、
      # SVG原稿から毎回生成する。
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

      # ポータブル版: インストール不要、zipを展開して pita.exe を実行するだけ。
      # WebView2 は Windows 11 標準搭載のため同梱しない。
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
  # 利用者は Releases ページからインストーラをダウンロードするだけでよい。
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

      # updater 用マニフェスト latest.json を組み立てる（docs/updater.md）。
      # .sig がない（署名鍵未設定）場合は作らない。その場合アプリは
      # GitHub Releases API の検知のみ（第1段階）で動く。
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
          # nsis インストーラの署名を優先する
          sig = next((s for s in sigs if "nsis" in s), sigs[0] if sigs else None)
          if not sig:
              print("no .sig found; skipping latest.json (stage 1 detection only)")
              raise SystemExit(0)
          installer = sig[:-4]  # .sig を除いた本体パス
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

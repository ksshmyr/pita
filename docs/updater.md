# アップデート検知・自動更新

## 段階分け

| 段階 | できること | 必要なもの | 状態 |
|---|---|---|---|
| 第1段階 | 起動時（1日1回まで）に GitHub Releases を見て、新バージョンがあれば画面上部に通知。ボタンで Releases ページを開いて手動ダウンロード | なし | **実装済み**（`src/lib/update.ts`、`src/components/UpdateBanner.tsx`） |
| 第2段階 | 通知からワンクリックでダウンロード→署名検証→インストール→再起動まで自動 | 署名鍵の生成、公開鍵の設定、CIへの秘密鍵登録 | 配線済み、鍵待ち（下記手順） |

第2段階の配線（updater / process プラグイン、capability、endpoint 設定）は
入っている。公開鍵が未設定の間はプラグイン経由の確認が失敗し、
自動で第1段階の検知にフォールバックする。

## 署名鍵について（重要）

Tauri updater は更新ファイルの署名検証を必須とする（無効化できない）。
これは Windows の SmartScreen 用コード署名とは別物。

- **秘密鍵をリポジトリに入れないこと。** チャットに貼るのも禁止
- 秘密鍵を失くすと、既にインストール済みの pita は二度と自動更新できない
  （新しい鍵で署名し直しても、古い公開鍵を持つアプリは受け付けない）
- 保管先: パスワードマネージャ等にバックアップし、CI用に GitHub Secrets へ登録

## 第2段階を有効化する手順（1回だけ）

1. 鍵を生成する（自分のPCで。パスワードを設定する）

   ```powershell
   npm run tauri signer generate -- -w $HOME\.tauri\pita.key
   ```

   `pita.key`（秘密鍵）と `pita.key.pub`（公開鍵）が出る。

2. 公開鍵の**中身**を `src-tauri/tauri.conf.json` の
   `plugins.updater.pubkey` に貼る（ファイルパスではない）。
   公開鍵はリポジトリに入れてよい。

3. `src-tauri/tauri.conf.json` の `bundle.createUpdaterArtifacts` を
   `true` にする。

4. GitHub リポジトリの Settings → Secrets and variables → Actions に登録する。
   - `TAURI_SIGNING_PRIVATE_KEY`: 秘密鍵ファイルの中身
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: 生成時に設定したパスワード

5. ワークフロー（`.github/workflows/windows-build.yml`）のビルドステップには
   上記2つの環境変数が既に渡るようになっている。鍵が未登録の間は空文字で、
   `createUpdaterArtifacts: false` のため署名なしビルドとして通る。

6. バージョンを上げて `v*` タグを打つと、Releases にインストーラと
   `latest.json`（更新マニフェスト）が置かれ、既存インストールが
   次回起動時に検知して自動更新できるようになる。

## リリースの出し方（バージョン管理）

1. 次の3か所のバージョンを揃えて上げる
   - `src-tauri/tauri.conf.json` の `version`
   - `src-tauri/Cargo.toml` の `version`
   - `src/lib/update.ts` の `APP_VERSION`
2. main にマージし、`v0.2.0` のようなタグを打って push する
3. GitHub Actions が Windows ビルドし、Releases に
   インストーラ（msi / nsis）、ポータブル版 zip、`latest.json` を掲載する

endpoint は
`https://github.com/ksshmyr/pita/releases/latest/download/latest.json`
で、常に最新リリースの `latest.json` を指す。

## 動作仕様

- 確認は起動時、1日1回まで（`localStorage` に最終確認時刻を保存）
- 新バージョンがあれば画面上部に小さなバナーを出す。作業は邪魔しない
- バナーを閉じたら、そのバージョンでは再表示しない
- ネットワーク失敗時は黙って何もしない（クリップボード監視に影響しない）
- draft / prerelease は検知対象外

## 未検証

- 第2段階の実更新（署名検証・インストール・再起動）は、鍵生成と
  Windows実機での確認が済むまで未検証
- 第1段階の検知は、Releases に実際に新版が置かれて初めて実地確認できる
  （バージョン比較と応答解釈はユニットテスト済み）

# 第2段階（署名鍵でワンクリック更新）有効化チェックリスト

`docs/updater.md` の第2段階を実際に有効化するための、1回だけの作業手順。
配線（プラグイン登録・capability・endpoint・CI の `latest.json` 生成）は
実装・点検済みで、残っているのは鍵まわりだけ。所要 15 分程度＋
動作確認のためのリリース 2 回。

## 先に知っておくこと

- **秘密鍵を失くすと、インストール済みの pita は二度と自動更新できない。**
  新しい鍵を作り直しても、古い公開鍵を持つアプリは受け付けない。
  秘密鍵とパスワードはパスワードマネージャ等にバックアップすること。
  GitHub Secrets は登録後に読み戻せないので、バックアップ代わりにはならない。
- **秘密鍵をリポジトリに入れない。チャットに貼らない。**
  公開鍵（`.pub`）は共有してよい。
- **順序が大事**: Secrets 登録 → `tauri.conf.json` 変更 → タグ。
  `createUpdaterArtifacts: true` を Secrets 登録前に push すると、
  CI ビルドが署名エラーで落ちる。
- 現行版（公開鍵が空のビルド）は自動更新できない。最初の署名付き
  リリースだけ手動インストールし、その次の版から自動更新になる。

## 1. 鍵を生成する（自分の PC、PowerShell）

pita のリポジトリを clone したフォルダで（`npm ci` 済みが前提）:

```powershell
New-Item -ItemType Directory -Force $HOME\.tauri | Out-Null
npm run tauri signer generate -- -w $HOME\.tauri\pita.key
```

- パスワードの入力を求められるので設定する（空でも生成できるが、
  設定を推奨。パスワードもバックアップ対象）。
- `$HOME\.tauri\pita.key`（秘密鍵）と `pita.key.pub`（公開鍵）が出る。
- 既に同名ファイルがあると上書き確認が出る。**既存の鍵があるなら
  作り直さないこと**（作り直すと旧鍵で配った版が更新できなくなる）。

## 2. バックアップする

- [ ] `pita.key` の中身とパスワードをパスワードマネージャに保存した
- [ ] もう 1 か所（別ドライブ等）にも控えがある

## 3. GitHub Secrets に登録する

https://github.com/ksshmyr/pita/settings/secrets/actions →
「New repository secret」で 2 件登録する。

| Name | Value |
|---|---|
| `TAURI_SIGNING_PRIVATE_KEY` | `pita.key` ファイルの中身そのまま |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | 生成時に設定したパスワード（空パスワードなら登録自体を省略してよい。ワークフローは空文字を渡す） |

コピーのしかた（**pita 自身がクリップボード履歴に残すので注意**）:

1. pita を一時停止する（履歴に秘密鍵を残さないため）
2. `Get-Content -Raw $HOME\.tauri\pita.key | Set-Clipboard` でコピーし、
   Secrets の Value に貼る
3. 登録後、クリップボードを別の文字列で上書きし、pita の履歴に
   残っていないか確認してから一時停止を解除する

## 4. `src-tauri/tauri.conf.json` を 2 か所変える

公開鍵は共有してよいので、**`pita.key.pub` の中身をりんに渡せば
この変更と push はこちらでやる**。自分でやる場合は以下の差分どおり。
`pubkey` に入れるのはファイルパスではなく `.pub` の中身（1 行の文字列）。

```diff
   "bundle": {
     ...
-    "createUpdaterArtifacts": false
+    "createUpdaterArtifacts": true
   },
   "plugins": {
     "updater": {
       "endpoints": [
         "https://github.com/ksshmyr/pita/releases/latest/download/latest.json"
       ],
-      "pubkey": "",
+      "pubkey": "<pita.key.pub の中身をそのまま>",
       "windows": {
         "installMode": "passive"
       }
     }
   }
```

- [ ] Secrets 登録（手順 3）が終わってから push した
- [ ] push 後、main の Windows build が緑になった
      （署名付きビルドが通った＝鍵とパスワードが正しい証拠）

## 5. 最初の署名付きリリースを出す

バージョンは次の 3 か所を揃え、**タグと必ず一致させる**
（ずれると `latest.json` の version とアプリの version が食い違い、
更新バナーが繰り返し出る）:

- `src-tauri/tauri.conf.json` の `version`
- `src-tauri/Cargo.toml` の `version`
- `src/lib/update.ts` の `APP_VERSION`

（`package.json` の `version` は対象外。）

```powershell
git tag v0.2.0
git push origin v0.2.0
```

- [ ] Actions の release ジョブまで緑になった
- [ ] Releases に `pita_0.2.0_x64-setup.exe`、`.msi`、`.sig` 2 件、
      `pita-portable.zip`、`latest.json` が並んでいる
      （現状のワークフローでは単体の `pita.exe` も一緒に載る。実害なし）
- [ ] `https://github.com/ksshmyr/pita/releases/latest/download/latest.json`
      を開き、`version`・`platforms.windows-x86_64.url`（NSIS の
      `-setup.exe` を指す）・`signature` が入っている

## 6. 動作確認（実機）

1. **初回は手動**: Releases から `pita_x.y.z_x64-setup.exe`（NSIS 版）を
   ダウンロードしてインストールする。
   `latest.json` は NSIS 版を指すので、MSI 版で入れると更新時に
   インストーラ形式が混ざる。以後は NSIS 版で統一すること。
   ポータブル版 zip は自動更新の対象外（バナーは出るが、押すと
   NSIS 版がインストールされる）。
2. **次の版を出して自動更新を見る**: バージョンを 1 つ上げてタグを打つ
   （例 `v0.2.1`）。リリース公開後に pita を起動すると上部に
   「新しいバージョン v0.2.1 があります」と出て、ボタンが
   「更新して再起動」になっているはず（「ダウンロード」のままなら
   プラグイン経由が失敗して第1段階に落ちている。下の表参照）。
3. ボタンを押す → ダウンロード → 署名検証 → passive インストール
   （進捗バーだけ出て操作不要）。Windows ではインストール時に
   アプリが自動終了し、インストーラ側で再起動する。自動で
   起ち上がらなければ手動起動してよい（更新自体は完了している）。
4. バージョン確認: アプリ内にバージョン表示はないので、
   Windows の「設定 → アプリ → pita」か、次回バナーが出ないことで見る。

確認時の注意:

- 更新チェックは**起動時・1日1回まで**。新版公開前にその日すでに
  起動していると、翌日までバナーは出ない。すぐ試したい場合は
  「新版を公開してから初回起動する」順序にするか、PC の時計を
  25 時間進めて起動し直す（終わったら時計を戻す）。
  チェック履歴は localStorage（WebView2 プロファイル）にあるが、
  そこを消すとクリップボード履歴・設定も消えるので消さないこと。
- バナーを × で閉じると、そのバージョンでは再表示されない。
- トレイ常駐でウィンドウを開いていない間はバナーに気づけない。

## トラブルシュート

| 症状 | まず疑うところ |
|---|---|
| CI が署名エラーで落ちる | Secrets の名前の綴り、秘密鍵の貼り付け時の改行欠け、パスワード不一致。`createUpdaterArtifacts: true` を Secrets 登録前に push していないか |
| Release に `latest.json` がない | `.sig` が生成されていない＝手順 4 の flag か Secrets が未了。release ジョブのログに `no .sig found` が出ているはず |
| バナーが出ない | 1日1回制限、× で閉じた、endpoint が 404（`latest.json` 未掲載） |
| ボタンが「ダウンロード」のまま | プラグイン経由の確認が失敗し第1段階にフォールバックしている。実行中アプリが公開鍵入りビルドか、`latest.json` が開けるかを確認 |
| 「更新中…」のあと無言で元に戻る | ダウンロードまたは署名検証の失敗。`pubkey` と CI の秘密鍵が同じペアか（鍵を作り直していないか）を確認。現状 UI にエラー表示はない |

## 任意: ワークフローの堅牢化（必須ではない）

個人リポジトリの通常運用では不要。fork からの PR など Secrets が
渡らないビルドでも落としたくない場合だけ、`.github/workflows/windows-build.yml`
のビルドステップを次のように変える（未検証の差分。入れる場合は
PR で一度 CI を回して確認すること）:

```diff
       - name: Build Tauri app (Windows)
         env:
           TAURI_SIGNING_PRIVATE_KEY: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}
           TAURI_SIGNING_PRIVATE_KEY_PASSWORD: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY_PASSWORD }}
-        run: npm run tauri build
+        shell: pwsh
+        run: |
+          if ([string]::IsNullOrEmpty($env:TAURI_SIGNING_PRIVATE_KEY)) {
+            # Secrets が無い環境では署名なしでビルドだけ通す
+            '{"bundle":{"createUpdaterArtifacts":false}}' | Set-Content no-updater.json
+            npm run tauri build -- --config no-updater.json
+          } else {
+            npm run tauri build
+          }
```

また、Release に単体 `pita.exe` を載せたくない場合は publish ステップの
`dist/**/*.exe` を `dist/**/nsis/*.exe` に絞る。

## 未検証

- 署名検証→インストール→再起動の実更新は、鍵生成と Windows 実機での
  確認（手順 6）が済むまで未検証。配線と `latest.json` 生成ロジックは
  点検・シミュレーション済み（2026-12-20）。

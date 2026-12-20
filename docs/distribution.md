# pita 配布経路（winget / Chocolatey / Scoop）

作成: 2026-12-20。調査時点の公式ドキュメントに基づく。登録・投稿はまだ行わない。
雛形は `packaging/` 配下にある。背景は docs/needs-research.md
（配布経路が継続流入を作る。Ditto は Chocolatey だけで約46万ダウンロード）、
公開順序は docs/launch.md を参照。

## 前提（これが揃うまでどの経路も登録しない）

1. **Windows実機確認**（docs/launch.md の最優先事項）。配布用に特に確認するもの:
   - NSISインストーラ（`pita_..._x64-setup.exe`）が `/S` でサイレント完走するか
   - インストール先とスコープ（Tauri NSIS 既定は per-user / currentUser。
     `%LOCALAPPDATA%` 配下のはずだが未確認）
   - 「アプリと機能」（ARP）の DisplayName / Publisher / DisplayVersion の実値と、
     アンインストーラ（`uninstall.exe /S`）で綺麗に消えるか
   - portable zip 展開後に `pita.exe` が単体で起動するか、データ保存先
     （`%APPDATA%` 等か実行ファイル隣か。Scoop の persist 要否が決まる）
2. **GitHub Release 作成**（`v*` タグで CI の release ジョブが
   NSIS / MSI / `pita-portable.zip` を付ける想定。docs/launch.md 参照）。
   全経路で「公式配布元の安定した HTTPS URL + SHA256」が必要になるため、
   Release アセットが確定するまでハッシュは書けない。
3. 雛形のプレースホルダ差し替え: `grep -rn __REPLACE packaging/` で全て洗い出し、
   実URL・実SHA256・実日付に置換する。SHA256 は
   `Get-FileHash <file> -Algorithm SHA256`（PowerShell）または
   `winget hash --file <file>` で算出する。
   NSIS アセット名 `pita_0.1.0_x64-setup.exe` は README の表記からの推定名なので、
   実アセット名に合わせること。バージョン 0.1.0 も `src-tauri/tauri.conf.json`
   の現行値であり、Release 時に決めたバージョンへ全ファイル揃える。

## コード署名の要否（共通）

現状 pita は署名なし（README にも SmartScreen 警告の案内あり）。

- **winget**: 署名は必須ではない。Microsoft Learn の配布経路ガイドでは
  winget マニフェストの証明書は「推奨」扱いで、リポジトリポリシーにも
  署名必須の条項はない。ただし検証パイプラインがインストーラを
  アンチウイルス検査・サイレントインストール検査にかけるため、
  署名なし＋キーボードフック／クリップボード監視という性質上、
  誤検出で検証が止まる可能性は他アプリより高い（推測）。
  ユーザー側でも SmartScreen 警告は出る。
- **Chocolatey**: 署名は必須ではない。checksum 検証とモデレーション
  （VirusTotal 検査含む）が信頼の代替になる。ただし誤検出時は
  モデレーターとのやり取りが発生しうる。
- **Scoop**: 署名は必須ではない。hash 検証のみ。SmartScreen は
  ダウンロード経路の性質上ほぼ出ない（ブラウザ経由でないため。推測）。

署名するなら **SignPath Foundation** が第一候補。OSS 向け無料コード署名で、
条件は OSI 承認ライセンス（pita は MIT で適合）、商用デュアルライセンスなし、
**署名対象の形ですでにリリース済みであること**、活発なメンテナンス、
チーム全員の MFA、リリースごとの手動承認など。
証明書の発行先は SignPath Foundation になるため、発行元表示は
「SignPath Foundation」になる。つまり **Release を1回出してからでないと申請できない**。
申請・審査には時間がかかるため、初回 Release は署名なしで出し、
並行して申請し、通ったら以降の Release から署名するのが現実的。
注意: 署名するとインストーラのバイト列が変わるため SHA256 も変わる。
署名後に各マニフェストのハッシュを再計算すること。
Tauri アップデーターの `.sig` を有効化する場合は署名後のファイルに対して
再生成が必要（docs/updater.md 参照）。

出典:
- Microsoft Learn「Choose a distribution path for your Windows app」
  https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/choose-distribution-path
- SignPath Foundation 条件 https://signpath.org/terms.html
- SignPath Foundation トップ https://signpath.org/

## 比較表

| | winget | Chocolatey | Scoop (Extras) |
|---|---|---|---|
| 到達範囲 | Windows 標準搭載。最大 | 開発者・運用層に強い。Ditto の実績あり | 開発者層。portable 前提 |
| 使うアセット | NSIS setup.exe | NSIS setup.exe | portable zip |
| 登録方法 | winget-pkgs へ PR | アカウント作成＋ `choco push` | Extras へ issue → PR |
| 審査 | 自動検証（AV・サイレント install/uninstall）＋必要に応じ手動 | validator＋verifier＋人手モデレーション（毎バージョン） | メンテナレビュー＋自動検証 |
| 署名 | 不要（推奨） | 不要 | 不要 |
| 更新運用 | バージョンごとに PR（自動化可） | バージョンごとに push＋モデレーション待ち | checkver/autoupdate で Excavator が自動更新 |
| 主なリスク | AV誤検出で検証停止、初回は時間 | モデレーション待ち、id 衝突 | 新規・小規模だと掲載を断られる可能性 |

## winget

雛形: `packaging/winget/`（version / installer / defaultLocale の3ファイル。
ManifestVersion 1.28.0、PackageIdentifier は `ksshmyr.pita`）。

必要物:
- Release アセット（NSIS setup.exe）の安定した HTTPS URL と SHA256
- サイレントインストール対応（`InstallerType: nullsoft` 指定で
  winget が `/S` を自動付与する。Microsoft Learn のインストーラ別スイッチ表でも
  Nullsoft は `/S`）
- ARP 表示と一致する Publisher / PackageName（upgrade・export の突合に使われる）

手順:
1. プレースホルダを差し替える（URL・SHA256・ReleaseDate・バージョン）。
2. Windows 実機で `winget validate --manifest packaging\winget` を通す。
3. ローカルインストールテスト:
   `winget settings --enable LocalManifestFiles`（管理者権限）→
   `winget install --manifest packaging\winget`。
   有効化できない環境では winget-pkgs の `Tools\SandboxTest.ps1` を使う。
4. microsoft/winget-pkgs を fork し、
   `manifests/k/ksshmyr/pita/<version>/` に3ファイルを置いて PR を出す。
   ルール: 1 PR = 1パッケージ・1バージョン、マニフェストファイルのみ、
   singleton 形式は不可（マルチファイル必須）、各ファイルに
   `# yaml-language-server: $schema=...` ヘッダ必須。
   代替として `wingetcreate new`（`winget install wingetcreate`）が
   対話形式でマニフェスト生成から PR 提出まで行う。
5. 検証ラベルを監視する。失敗時は winget-pkgs の ValidationFailureGuide を参照。
   Microsoft CLA の署名を求められる場合があり、それは本人が行う
   （検証が通っても CLA 未完了だとマージされない）。
6. マージ後、数時間で `winget install ksshmyr.pita` が使えるようになる。

更新運用: バージョンごとに新しいディレクトリのマニフェストで PR を出す。
`wingetcreate update` や GitHub Actions での自動提出が可能だが、
初回は手動で通し、自動化は2回目以降に検討する。

出典:
- Microsoft Learn「Create your package manifest」
  https://learn.microsoft.com/en-us/windows/package-manager/package/manifest
- Microsoft Learn「Submit packages to Windows Package Manager」
  https://learn.microsoft.com/et-ee/windows/package-manager/package/
- winget-pkgs FirstContribution（初回提出チェックリスト）
  https://tgfed.nhyvvfeijnh.workers.dev/microsoft/winget-pkgs/blob/master/doc/FirstContribution.md

## Chocolatey

雛形: `packaging/chocolatey/`（`pita.nuspec` ＋
`tools/chocolateyinstall.ps1` ＋ `tools/chocolateyuninstall.ps1`）。
バイナリ同梱ではなく公式 Release からダウンロードする形式。

必要物:
- Release アセット（NSIS setup.exe）の URL と SHA256
  （validator の必須ルール: ダウンロード系ヘルパーには checksum が必須）
- nuspec の必須メタデータ: projectUrl、licenseUrl、authors（開発者）、
  owners（パッケージ保守者）、30文字以上の description、copyright、tags（10個以下目安）
- Chocolatey アカウントと API キー
- id `pita` が未使用であることの確認（使用済みなら別 id が必要。
  他人のパッケージへの push は 403 になる）

手順:
1. プレースホルダを差し替える（URL・checksum64・バージョン・releaseNotes）。
2. Windows 実機で `choco pack` → `choco install pita --source .` で
   ローカルテスト（インストール・アンインストール両方）。
   可能なら Chocolatey Community Validation Extension で事前チェックする。
3. community.chocolatey.org でアカウント登録し、API キーを取得:
   `choco apikey add -k <API_KEY> -s https://push.chocolatey.org/`
4. `choco push pita.<version>.nupkg --source https://push.chocolatey.org/`
5. モデレーション待ち。Community Repository は全バージョンが
   validator（品質ルール）→ verifier（実際にサイレントで
   インストール／アンインストールできるか）→ 人手レビューの順に審査され、
   承認されるまで公開されない。指摘が来たら同じバージョンを修正して再 push する。
   ボランティア中心の審査のため、初回は数日〜それ以上かかることがある。

更新運用: バージョンごとに nuspec と install スクリプトの
URL・checksum を更新して push し、毎回モデレーションを通す。
自動更新パッケージ化（AU モジュール等）は後回しでよい。

出典:
- Chocolatey Docs「Moderation」
  https://docs.chocolatey.org/en-us/community-repository/moderation/
- Chocolatey Docs「Creating Chocolatey Packages - Quick Start」
  http://docs.chocolatey.org/en-us/create/create-packages-quick-start/
- Chocolatey Blog「Upcoming Changes to Package Validator」（checksum 必須化）
  https://blog.chocolatey.org/2022/08/upcoming-changes-validator/

## Scoop

雛形: `packaging/scoop/pita.json`。portable zip をそのまま使うため
インストーラ不要で、3経路の中で一番素直に合う。
`checkver: github` ＋ `autoupdate` 付きなので、Extras に入れば
Excavator が新 Release を検知して自動更新する
（zip 名にバージョンが入らないため URL はタグ部分だけ `$version` 置換。
hash は autoupdate 時にダウンロードして自動算出される）。

必要物:
- Release アセット（`pita-portable.zip`）の URL と SHA256
- SPDX ライセンス表記（MIT）、homepage、description
- 実機での install / uninstall / 起動確認

手順:
1. プレースホルダ（hash）を差し替える。
2. 実機で `scoop install .\packaging\scoop\pita.json` 相当のローカルテスト。
   Extras の作法に合わせ `bin\formatjson.ps1` で整形する。
3. ScoopInstaller/Extras にまず **package request の issue** を立て、
   メンテナの同意を得てから PR を出す（issue なしの PR は歓迎されない）。
   PR タイトルは `pita: Add version <version>` 形式。
   PR 後に `/verify` コメントで自動検証を走らせる。
4. Main bucket は CLI 中心の基準があるため対象外。GUI アプリは Extras が置き場。

リスクと代替: Extras は新規・知名度の低いアプリの掲載を断ることがある（推測。
基準は明文化されていない部分がある）。断られた場合や急ぐ場合は、
自前 bucket（例: ksshmyr/scoop-bucket リポジトリに `bucket/pita.json` を置く）を
作れば `scoop bucket add` で即配布できる。雛形はそのまま流用できる。
自前 bucket でも Excavator 相当の GitHub Actions で自動更新できる。

出典:
- ScoopInstaller/Extras https://github.com/ScoopInstaller/Extras
- Scoop Wiki「App Manifest Autoupdate」
  https://github.com/ScoopInstaller/Scoop/wiki/App-Manifest-Autoupdate

## 推奨順序

1. 実機確認 → Release v0.1.0（署名なし）— docs/launch.md の順序どおり
2. **winget**（到達範囲が最大。PR のみでアカウント追加不要）
3. **Scoop**（portable zip がそのまま使え、更新が自動。Extras の返答待ちの間に
   自前 bucket を用意してもよい）
4. **Chocolatey**（Ditto の流入実績は魅力だが、毎バージョン人手モデレーションで
   運用コストが一番高い。winget/Scoop が回ってから）
5. 並行して **SignPath Foundation 申請**（Release 済みが条件。
   通ったら署名付き Release を出し、各マニフェストのハッシュを更新する）

## 残る前提・要確認リスト

- [ ] Windows実機確認（上記「前提」1の配布関連項目を含む）
- [ ] GitHub Release 作成とアセット名の確定（NSIS 名は推定）
- [ ] プレースホルダ差し替え（`__REPLACE_...__` 全件）とバージョン統一
      （package.json の version 0.0.0 と tauri.conf.json の 0.1.0 の不一致も含む。
      docs/launch.md の手順2）
- [ ] winget: Moniker `pita` と PackageIdentifier の衝突確認、ARP 実値との一致
- [ ] Chocolatey: id `pita` の空き確認、アカウント作成
- [ ] Scoop: データ保存先の確認（persist 要否）
- [ ] SignPath Foundation: 申請可否の最終確認（条件は変わりうる）
- [ ] 登録・投稿の実行そのもの（本ドキュメントでは行わない）

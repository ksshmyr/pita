# pita 公開計画（star獲得）

作成: 2026-12-19。公開はWindows実機確認が通ってから。

## GitHubリポジトリ設定案

- 説明文（Description）:
  `Windows clipboard history that does not stop your flow — double-Ctrl to open, type to search, Enter to paste. FIFO paste, templates, secret exclusion.`
- Website: なし（将来ランディングページを作る場合に設定）
- Topics（最大20）:
  `clipboard`, `clipboard-manager`, `clipboard-history`, `windows`,
  `tauri`, `rust`, `react`, `typescript`, `productivity`, `clibor`,
  `ditto-alternative`, `fifo`, `templates`, `desktop-app`
- ソーシャルプレビュー画像: `docs/images/social-preview.png`（1280x640）
  設定手順: リポジトリ Settings → General → Social preview → Upload an image

設定変更はGitHub connectorの書き込みツールで可能か未確認。
不可の場合は上記手順を手作業で行う（説明文とトピックは About 欄の歯車から）。

## Release作成手順

1. 実機確認（Ctrl2回押し、自動貼り付け、FIFO Ctrl+V横取り、CSV選択）
2. バージョンを決める（例 v0.1.0）。`src-tauri/tauri.conf.json` と
   `package.json` の version を合わせる
3. `v*` タグをpushするとWindows CIのreleaseジョブが走り、
   インストーラとポータブルzipがReleaseに付く想定（workflow定義を確認）
4. Releaseノート: 一行説明、スクショ、インストール手順、既知の制限
   （署名なし警告、実機未検証の項目があれば正直に）
5. アップデーター署名鍵（docs/updater.md）は公開前に生成するか決める。
   鍵を失うと既存インストールの自動更新が永久に壊れる点に注意

## 投稿文案

### Zenn（日本語）

タイトル案: 「クリボーの速さが欲しくて、クリップボード履歴ツールを自作した」

本文骨子:
- 課題: コピペの往復で思考が止まる
- 土台調査: Clibor / Ditto / CopyQ の比較（docs/comparison.md）
- 作ったもの: Ctrl2回押し、タイプ即検索、FIFO連続貼り付け、定型文CSV、
  秘密情報の既定除外、DPAPI暗号化
- 技術: Tauri + React + Rust、低レベルキーボードフック、WM_CLIPBOARDUPDATE
- テスト: ユニット/E2Eの件数と、実機未検証を正直に
- リンク: GitHub、Releases

注意: Zennは宣伝だけの記事を避け、技術的な学びを中心にする。

### X（日本語）

```
クリボー式の速さが欲しくて、Windows用クリップボード履歴ツール「pita」を作りました。
Ctrl2回押しで呼び出し、タイプ検索、Enterで貼り付け。
FIFO連続貼り付け（Ctrl+Vで1件ずつ）と定型文CSV、秘密情報の既定除外つき。
https://github.com/ksshmyr/pita
```

スクショか短いGIFを添付する。GIFは実機録画が一番効く。

### Show HN（英語）

Title: `Show HN: pita – Windows clipboard history with double-Ctrl invoke and FIFO paste`

Body骨子:
- What it is, one sentence
- Why: Clibor is closed-source; Ditto stores plaintext; wanted both speed and safety
- Features: double-Ctrl, type-to-search, FIFO paste via Ctrl+V, templates with CSV,
  secret exclusion by default, DPAPI-encrypted storage
- Tech: Tauri + React + Rust
- Honest limits: unsigned installer, Windows only
- Ask for feedback, stay in comments for the first hours

注意: Show HNは本人が投稿し、最初の数時間コメントに答える。
宣伝臭い表現やstarのお願いはHNでは避ける。

### Reddit

r/windows、r/productivity、r/SideProject あたり。各サブレディットの
自己宣伝ルールを先に確認し、コピペ投稿をしない。

## 順序

1. 実機確認
2. README・設定・ソーシャルプレビュー（このドキュメント）
3. Release v0.1.0
4. Zenn記事 → X投稿（同日）
5. 反応を見てShow HN（英語READMEの充実が前提）
6. awesome系リストへの掲載提案（awesome-tauri等、ルール確認のうえ）

## 残る手作業

- Windows実機確認（最優先。これなしに公開しない）
- GitHub About設定（説明文・トピック・ソーシャルプレビュー）
- Release作成とインストーラ確認
- 投稿（Zenn / X / Show HN）。送信・投稿は本人の確認後に行う
- スクショGIFの実機録画

//! アップデート検知と自動更新 (Tauri 版 `src/lib/update.ts` 第 1 段階 +
//! `src/components/UpdateBanner.tsx` の日次制御を移植し、ネイティブ版用に
//! ダウンロード〜検証〜置き換え〜再起動までを自前実装したもの。
//! 設計の全体は `docs/native-updater.md`)。
//!
//! - 起動時 (1 日 1 回まで) に GitHub Releases API で最新版を検知する。
//! - 自動更新がオン (既定) なら、新版の配布物を裏でダウンロードして検証し、
//!   app_data_dir 配下 `updates/` へ置いて「適用待ち」にする。適用
//!   (置き換えと再起動) はユーザーの 1 クリック確認後だけ行う。
//!   常駐アプリが作業中 (FIFO 等) に勝手に再起動しないため。
//! - 検証は二重: (1) SHA-256 必須。GitHub API の asset `digest` と
//!   `<asset>.sha256` のどちらか (両方あれば一致必須) と照合する。
//!   (2) 署名 (minisign / Ed25519)。[`UPDATE_PUBLIC_KEY`] が設定されていれば
//!   `<asset>.sig` が必須で、検証に失敗したら適用しない (fail closed)。
//!   鍵は所有者 PC で生成して公開鍵だけここへ入れる (Tauri updater と同じ鍵・
//!   同じ手順。`docs/updater.md`)。未設定の間は HTTPS + SHA-256 のみで、
//!   その分だけ信頼の根拠が GitHub 側に寄ることを docs に明記する。
//! - インストーラー版は `pita-native-setup.exe` をサイレント実行
//!   (`/S /UPDATE`。完了後に新版が常駐起動する)、ポータブル版は実行中の
//!   exe を `.old.exe` へ退避して新 exe と置き換え、再起動する。
//!   旧 exe は新版の初回起動確認まで残し、失敗時は戻せる
//!   ([`rollback_portable`]、CLI `update rollback`)。
//! - ネットワーク失敗時は黙って `None` (アプリの動作を邪魔しない)。
//! - HTTP は WinHTTP (OS の TLS・プロキシ設定を使う) で、HTTP クライアント
//!   クレートは入れない。GitHub API は User-Agent 必須のため明示する。
//! - 最終確認時刻と「閉じたバージョン」は [`UpdateState`] として
//!   app_data_dir 配下 `update-state.json` に持つ (機密ではないので DPAPI 不要)。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const RELEASES_API_URL: &str =
    "https://api.github.com/repos/ksshmyr/pita/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/ksshmyr/pita/releases";

/// 現在のバージョン。Cargo.toml の version が正 (現行は tauri.conf.json /
/// Cargo.toml / update.ts の 3 か所同期だったが、ネイティブ版は 1 か所)。
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 確認間隔 (現行 `CHECK_INTERVAL_MS`: 1 日 1 回まで)。
pub const CHECK_INTERVAL_MS: i64 = 24 * 60 * 60 * 1000;

/// ポータブル版の配布物名 (Releases に置く名前。CI・リリース手順と対)。
pub const PORTABLE_ASSET_NAME: &str = "pita-native-win32.exe";
/// インストーラー版の配布物名 (同上)。
pub const INSTALLER_ASSET_NAME: &str = "pita-native-setup.exe";
/// ダウンロード上限。現行 exe 約 2.4MB・インストーラーも同規模で、
/// 際限なく読まないための歯止め。
pub const MAX_ASSET_BYTES: usize = 64 * 1024 * 1024;
/// 配布物の取得先として許す URL の接頭辞。API 応答が細工されても
/// このリポジトリの Releases 以外からは取得しない。
pub const ASSET_URL_PREFIX: &str =
    "https://github.com/ksshmyr/pita/releases/download/";

/// 自動更新の署名検証用公開鍵 (minisign 形式の base64)。
///
/// 所有者 PC で鍵を生成したら (`docs/updater.md` の手順。Tauri updater と
/// 同じ鍵でよい)、公開鍵ファイルの中身 (2 行目) をここへ入れる。
/// 設定後は `<asset>.sig` の検証が必須になり、署名の無い・合わない
/// 配布物は適用されない。秘密鍵はリポジトリにもここにも入れない。
pub const UPDATE_PUBLIC_KEY: Option<&str> = None;

/// Releases の配布物 1 件 (GitHub API の asset)。
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    /// GitHub が付ける `sha256:<hex>`。無い応答もある。
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    /// 新しいバージョン (例: "0.2.0")。
    pub version: String,
    /// リリースノート (あれば)。
    pub notes: Option<String>,
    /// ダウンロード先 (Releases ページ)。
    pub url: String,
    /// 配布物一覧。自動更新の取得元。検知だけの経路では空でもよい。
    pub assets: Vec<ReleaseAsset>,
}

impl UpdateInfo {
    /// 通知バナーの文言 (現行 UpdateBanner と同一)。
    pub fn banner_text(&self) -> String {
        format!("新しいバージョン v{} があります", self.version)
    }
}

/// "v1.2.3" / "1.2.3" を [1,2,3] に。比較できない形式は `None`
/// (現行 `parseVersion`: 前後空白と先頭の v を除き、先頭の
/// `数字.数字.数字` だけを見る。末尾の `-beta` 等は無視される)。
pub fn parse_version(raw: &str) -> Option<[u64; 3]> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let mut parts = [0u64; 3];
    let mut rest = stripped;
    for (i, part) in parts.iter_mut().enumerate() {
        let digits_len = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits_len == 0 {
            return None;
        }
        *part = rest[..digits_len].parse().ok()?;
        rest = &rest[digits_len..];
        if i < 2 {
            rest = rest.strip_prefix('.')?;
        }
    }
    Some(parts)
}

/// `latest` が `current` より新しければ true (現行 `isNewerVersion`)。
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some(a), Some(b)) = (parse_version(current), parse_version(latest)) else {
        return false;
    };
    b > a
}

/// GitHub Releases API の応答 (必要なフィールドだけ)。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: Option<String>,
    pub body: Option<String>,
    pub html_url: Option<String>,
    pub draft: Option<bool>,
    pub prerelease: Option<bool>,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

/// GitHub Releases API の応答から更新情報を取り出す
/// (純粋関数、現行 `updateFromRelease`)。
pub fn update_from_release(
    current_version: &str,
    release: &GitHubRelease,
) -> Option<UpdateInfo> {
    let tag = release.tag_name.as_deref()?;
    if tag.is_empty() || release.draft == Some(true) || release.prerelease == Some(true) {
        return None;
    }
    let version = tag
        .strip_prefix('v')
        .or_else(|| tag.strip_prefix('V'))
        .unwrap_or(tag)
        .to_string();
    if !is_newer_version(current_version, &version) {
        return None;
    }
    Some(UpdateInfo {
        version,
        notes: release
            .body
            .as_deref()
            .map(str::trim)
            .filter(|body| !body.is_empty())
            .map(str::to_string),
        url: release
            .html_url
            .clone()
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| RELEASES_PAGE_URL.to_string()),
        assets: release.assets.clone(),
    })
}

/// API 応答 JSON 文字列から更新情報を取り出す。壊れていれば `None`。
pub fn update_from_release_json(
    current_version: &str,
    json: &str,
) -> Option<UpdateInfo> {
    let release: GitHubRelease = serde_json::from_str(json).ok()?;
    update_from_release(current_version, &release)
}

/// 取得関数を注入できる形の確認。失敗はすべて `None`
/// (現行 `checkForUpdate`: ネットワーク失敗時もアプリを邪魔しない)。
pub fn check_for_update_with(
    current_version: &str,
    fetch: impl FnOnce() -> Result<String, String>,
) -> Option<UpdateInfo> {
    let json = fetch().ok()?;
    update_from_release_json(current_version, &json)
}

/// GitHub Releases API で新バージョンを確認する (Windows のみ実通信)。
/// 失敗時は `None`。ブロッキングするため UI スレッド外で呼ぶこと。
pub fn check_for_update() -> Option<UpdateInfo> {
    check_for_update_with(APP_VERSION, fetch_latest_release_json)
}

#[cfg(windows)]
fn fetch_latest_release_json() -> Result<String, String> {
    winhttp::get_json("api.github.com", "/repos/ksshmyr/pita/releases/latest")
}

#[cfg(not(windows))]
fn fetch_latest_release_json() -> Result<String, String> {
    Err("update check is only available on Windows".to_string())
}

// ---- 自動更新: 配布物の選択・検証・ステージング・適用 ----

/// インストール形態。取得する配布物と適用方法が変わる。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallKind {
    /// NSIS インストーラーで入れた版 (%LOCALAPPDATA%\Programs\pita-native)。
    Installer,
    /// exe を置いて使う版 (それ以外すべて)。
    Portable,
}

impl InstallKind {
    pub fn asset_name(self) -> &'static str {
        match self {
            InstallKind::Installer => INSTALLER_ASSET_NAME,
            InstallKind::Portable => PORTABLE_ASSET_NAME,
        }
    }
}

/// exe の場所からインストール形態を判定する (純粋関数)。
/// インストーラーの既定配置 `%LOCALAPPDATA%\Programs\pita-native\` 配下なら
/// インストーラー版。区切りは `/`・`\` どちらでも受け、大文字小文字は無視する
/// (Windows のパスは大小を区別しない)。
pub fn install_kind_from_path(exe_path: &Path, local_app_data: Option<&Path>) -> InstallKind {
    let Some(base) = local_app_data else {
        return InstallKind::Portable;
    };
    let normalize = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let install_dir = format!("{}\\programs\\pita-native", normalize(base));
    let exe = normalize(exe_path);
    if exe.starts_with(&format!("{install_dir}\\")) {
        InstallKind::Installer
    } else {
        InstallKind::Portable
    }
}

/// 現在の exe のインストール形態 (Windows 実運用用)。
pub fn current_install_kind() -> InstallKind {
    let exe = std::env::current_exe().unwrap_or_default();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    install_kind_from_path(&exe, local.as_deref())
}

/// 取得してよい配布物か。URL はこのリポジトリの Releases 配下だけ、
/// サイズは上限内 (0 は「不明」として許すが、実ダウンロード側でも上限を見る)。
pub fn validate_asset(asset: &ReleaseAsset) -> Result<(), String> {
    if !asset.browser_download_url.starts_with(ASSET_URL_PREFIX) {
        return Err(format!("配布物のURLが不正です: {}", asset.name));
    }
    if asset.size > MAX_ASSET_BYTES as u64 {
        return Err(format!("配布物が大きすぎます: {}", asset.name));
    }
    Ok(())
}

/// 形態に合う配布物を選ぶ。無ければ `None` (検知通知だけに倒す)。
pub fn select_asset<'a>(info: &'a UpdateInfo, kind: InstallKind) -> Option<&'a ReleaseAsset> {
    info.assets.iter().find(|a| a.name == kind.asset_name())
}

fn find_asset<'a>(info: &'a UpdateInfo, name: &str) -> Option<&'a ReleaseAsset> {
    info.assets.iter().find(|a| a.name == name)
}

/// バイト列の SHA-256 を小文字 hex で。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// `sha256:<hex>` 形式 (GitHub API の digest) から hex を取り出す。
pub fn parse_digest(digest: &str) -> Option<String> {
    let hex = digest.strip_prefix("sha256:")?.trim().to_lowercase();
    if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(hex)
    } else {
        None
    }
}

/// `<asset>.sha256` ファイル (`<hex>  <ファイル名>` 形式) から hex を取り出す。
/// ファイル名が書かれていれば対象と一致することも確認する。
pub fn parse_sha256_file(text: &str, asset_name: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hex) = parts.next() else { continue };
        let hex = hex.trim().to_lowercase();
        if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        match parts.next() {
            None => return Some(hex),
            Some(name) if name.trim_start_matches('*') == asset_name => return Some(hex),
            _ => continue,
        }
    }
    None
}

/// minisign 署名を検証する。公開鍵が未設定なら検証自体を行わず `Ok`
/// (呼び出し側のポリシーで必須化する。ここでは純粋な検証だけ)。
pub fn verify_signature(
    bytes: &[u8],
    signature_text: &str,
    public_key_base64: &str,
) -> Result<(), String> {
    let public_key = minisign_verify::PublicKey::from_base64(public_key_base64.trim())
        .map_err(|e| format!("更新用公開鍵を読めません: {e}"))?;
    let signature = minisign_verify::Signature::decode(signature_text)
        .map_err(|e| format!("署名を読めません: {e}"))?;
    public_key
        .verify(bytes, &signature, false)
        .map_err(|e| format!("署名が一致しません: {e}"))
}

/// 適用待ちの更新 (検証済み配布物の置き場所)。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingUpdate {
    pub version: String,
    pub kind: InstallKind,
    /// 検証済み配布物のパス (updates/<version>/<asset>)。
    pub staged_path: PathBuf,
    pub sha256: String,
    /// 署名検証まで通ったか (公開鍵未設定なら false)。
    pub signature_verified: bool,
    /// Releases ページ (詳細表示用)。
    pub url: String,
}

impl PendingUpdate {
    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let pending: Self = serde_json::from_str(&text).ok()?;
        // 置き場所の実ファイルが消えていたら適用待ちではない
        if pending.staged_path.is_file() {
            Some(pending)
        } else {
            None
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        crate::storage::atomic_write(path, text.as_bytes())
    }
}

/// 適用待ち状態ファイルの場所。
pub fn pending_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("pending-update.json")
}

/// 配布物をダウンロードして検証し、適用待ちとして置く。
///
/// `fetch` は URL → バイト列 (Windows では WinHTTP、テストでは注入)。
/// 検証のどれか 1 つでも失敗したら何も置かずに `Err` を返す:
/// - 配布物 URL・サイズ ([`validate_asset`])
/// - SHA-256: API digest と `.sha256` の少なくとも一方は必須で、
///   両方あれば一致必須。実バイト列と照合する
/// - 署名: [`UPDATE_PUBLIC_KEY`] 設定時は `.sig` 必須・検証必須
pub fn stage_update_with(
    info: &UpdateInfo,
    kind: InstallKind,
    app_data_dir: &Path,
    fetch: impl Fn(&str) -> Result<Vec<u8>, String>,
) -> Result<PendingUpdate, String> {
    let asset = select_asset(info, kind)
        .ok_or_else(|| format!("{} がリリースにありません", kind.asset_name()))?;
    validate_asset(asset)?;

    let bytes = fetch(&asset.browser_download_url)?;
    if bytes.is_empty() || bytes.len() > MAX_ASSET_BYTES {
        return Err("配布物のサイズが不正です".to_string());
    }
    if asset.size != 0 && bytes.len() as u64 != asset.size {
        return Err("配布物のサイズが API の値と一致しません".to_string());
    }
    let actual = sha256_hex(&bytes);

    // SHA-256: digest と .sha256 の照合
    let mut expected: Vec<String> = Vec::new();
    if let Some(digest) = &asset.digest {
        expected.push(
            parse_digest(digest).ok_or_else(|| "配布物の digest が読めません".to_string())?,
        );
    }
    if let Some(checksum_asset) = find_asset(info, &format!("{}.sha256", asset.name)) {
        validate_asset(checksum_asset)?;
        let text = String::from_utf8(fetch(&checksum_asset.browser_download_url)?)
            .map_err(|_| "チェックサムファイルが読めません".to_string())?;
        expected.push(
            parse_sha256_file(&text, &asset.name)
                .ok_or_else(|| "チェックサムファイルが読めません".to_string())?,
        );
    }
    if expected.is_empty() {
        return Err("SHA-256 の照合材料がありません (digest も .sha256 も無い)".to_string());
    }
    if expected.iter().any(|e| e != &actual) {
        return Err("SHA-256 が一致しません。配布物を破棄しました".to_string());
    }

    // 署名: 公開鍵が設定されていれば必須
    let mut signature_verified = false;
    if let Some(public_key) = UPDATE_PUBLIC_KEY {
        let sig_asset = find_asset(info, &format!("{}.sig", asset.name))
            .ok_or_else(|| "署名ファイル (.sig) がリリースにありません".to_string())?;
        validate_asset(sig_asset)?;
        let sig_text = String::from_utf8(fetch(&sig_asset.browser_download_url)?)
            .map_err(|_| "署名ファイルが読めません".to_string())?;
        verify_signature(&bytes, &sig_text, public_key)?;
        signature_verified = true;
    }

    let dir = app_data_dir.join("updates").join(&info.version);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let staged_path = dir.join(&asset.name);
    crate::storage::atomic_write(&staged_path, &bytes)?;

    let pending = PendingUpdate {
        version: info.version.clone(),
        kind,
        staged_path,
        sha256: actual,
        signature_verified,
        url: info.url.clone(),
    };
    pending.save(&pending_path(app_data_dir))?;
    Ok(pending)
}

/// Windows 実通信版のステージング (WinHTTP ダウンロード)。
pub fn stage_update(
    info: &UpdateInfo,
    kind: InstallKind,
    app_data_dir: &Path,
) -> Result<PendingUpdate, String> {
    stage_update_with(info, kind, app_data_dir, download_bytes)
}

#[cfg(windows)]
fn download_bytes(url: &str) -> Result<Vec<u8>, String> {
    let (host, path) = parse_https_url(url)?;
    winhttp::get_bytes(&host, &path, MAX_ASSET_BYTES, "application/octet-stream")
}

#[cfg(not(windows))]
fn download_bytes(_url: &str) -> Result<Vec<u8>, String> {
    Err("update download is only available on Windows".to_string())
}

/// `https://host/path` を (host, path) に分ける (純粋関数)。
pub fn parse_https_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "https 以外のURLは取得しません".to_string())?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if host.is_empty() || host.contains('@') || host.contains(':') {
        return Err("URLのホストが不正です".to_string());
    }
    Ok((host.to_string(), path.to_string()))
}

/// ポータブル版の旧 exe 退避先 (`pita-native-win32.exe` → `pita-native-win32.old.exe`)。
pub fn old_exe_path(current_exe: &Path) -> PathBuf {
    let stem = current_exe
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "pita".to_string());
    current_exe.with_file_name(format!("{stem}.old.exe"))
}

/// ポータブル版を置き換える。実行中の exe は Windows でもリネームできる。
/// 手順: 旧 exe を `.old.exe` へ退避 → 検証済み配布物を現在の場所へ複写。
/// 途中で失敗したら旧 exe を戻す (ロールバック)。新版の起動は呼び出し側
/// (起動に失敗したら [`rollback_portable`] で戻す)。
pub fn apply_portable(current_exe: &Path, staged_exe: &Path) -> Result<PathBuf, String> {
    let old = old_exe_path(current_exe);
    if old.exists() {
        std::fs::remove_file(&old).map_err(|e| format!("旧版の退避先を消せません: {e}"))?;
    }
    std::fs::rename(current_exe, &old)
        .map_err(|e| format!("現在のexeを退避できません: {e}"))?;
    match std::fs::copy(staged_exe, current_exe) {
        Ok(_) => Ok(old),
        Err(e) => {
            // 戻す。戻せなければ退避先の場所を伝える (手で戻せるように)
            match std::fs::rename(&old, current_exe) {
                Ok(()) => Err(format!("新版を置けませんでした (旧版に戻しました): {e}")),
                Err(restore_err) => Err(format!(
                    "新版を置けず、旧版も戻せませんでした。{} を {} へ戻してください: {e} / {restore_err}",
                    old.display(),
                    current_exe.display()
                )),
            }
        }
    }
}

/// ポータブル版を旧 exe に戻す (新版の起動失敗時・CLI `update rollback`)。
pub fn rollback_portable(current_exe: &Path) -> Result<(), String> {
    let old = old_exe_path(current_exe);
    if !old.is_file() {
        return Err("戻せる旧版 (.old.exe) がありません".to_string());
    }
    // 失敗した新版は消してから戻す (実行中でもリネームはできるが、
    // ここは終了後の想定。消せなければリネームで脇へ寄せる)
    if current_exe.exists() && std::fs::remove_file(current_exe).is_err() {
        let failed = current_exe.with_extension("failed.exe");
        let _ = std::fs::remove_file(&failed);
        std::fs::rename(current_exe, &failed)
            .map_err(|e| format!("新版を脇へ寄せられません: {e}"))?;
    }
    std::fs::rename(&old, current_exe).map_err(|e| format!("旧版を戻せません: {e}"))
}

/// 新版の初回起動時の後片付け。適用待ちの版と現在の版が一致したら
/// 更新成功として旧 exe と適用待ち状態を消す。まだ新しくない
/// (適用前) 場合は何もしない。
pub fn cleanup_after_update(app_data_dir: &Path, current_exe: &Path) {
    let path = pending_path(app_data_dir);
    let Some(pending) = PendingUpdate::load(&path) else {
        return;
    };
    if pending.version == APP_VERSION {
        let _ = std::fs::remove_file(old_exe_path(current_exe));
        let _ = std::fs::remove_file(&path);
        if let Some(dir) = pending.staged_path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// 日次確認と既読管理の状態 (現行 localStorage の
/// `pita-update-last-check` / `pita-update-dismissed-version` 相当)。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    /// 最終確認時刻 (Unix epoch ミリ秒)。未確認は 0。
    #[serde(default)]
    pub last_check_ms: i64,
    /// 通知を閉じたバージョン。このバージョンでは再表示しない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed_version: Option<String>,
}

impl UpdateState {
    /// 前回確認から 1 日以上経っていれば確認してよい
    /// (現行: `Date.now() - last < CHECK_INTERVAL_MS` なら見送る。
    /// 時計が巻き戻って未来の時刻が入っていても見送る)。
    pub fn should_check(&self, now_ms: i64) -> bool {
        now_ms - self.last_check_ms >= CHECK_INTERVAL_MS
    }

    /// この更新を通知してよいか (閉じたバージョンでは再表示しない)。
    pub fn should_notify(&self, info: &UpdateInfo) -> bool {
        self.dismissed_version.as_deref() != Some(info.version.as_str())
    }

    /// 確認済みとして記録する (現行は成否によらず確認後に時刻を保存)。
    pub fn mark_checked(&mut self, now_ms: i64) {
        self.last_check_ms = now_ms;
    }

    /// 通知を閉じたバージョンを記録する。
    pub fn dismiss(&mut self, version: &str) {
        self.dismissed_version = Some(version.to_string());
    }

    /// 状態ファイルを読む。無い・壊れている場合は初期状態
    /// (確認が 1 回余分に走るだけで害はない)。
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// 状態ファイルを原子置換で書く。
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        crate::storage::atomic_write(path, text.as_bytes())
    }
}

/// Releases ページを既定ブラウザで開く (現行 `applyUpdate` 第 1 段階の
/// `window.open` 相当)。URL は API 応答由来のため、https の
/// github.com 配下だけを開く (細工された応答で任意のものを開かせない)。
#[cfg(windows)]
pub fn open_releases_page(info: &UpdateInfo) -> Result<(), String> {
    if !info.url.starts_with("https://github.com/") {
        return Err("更新先URLが不正です".to_string());
    }
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let verb = wide("open");
    let url = wide(&info.url);
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(url.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW は成功時 32 より大きい値を返す
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err("ブラウザを開けませんでした".to_string())
    }
}

#[cfg(not(windows))]
pub fn open_releases_page(_info: &UpdateInfo) -> Result<(), String> {
    Err("only available on Windows".to_string())
}

#[cfg(windows)]
mod winhttp {
    //! WinHTTP による最小の HTTPS GET。TLS・プロキシは OS 任せ
    //! (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY)。リダイレクトは WinHTTP の
    //! 既定 (同一スキーム内は追従) に任せる。

    use std::ffi::c_void;

    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
        WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    /// Releases API 応答の上限。数十 KB 級で、際限なく読まない。
    const MAX_JSON_BYTES: usize = 1024 * 1024;
    /// 名前解決・接続・送信のタイムアウト (ミリ秒)。
    /// 起動時の確認が長引いてもアプリを止めないよう短めにする。
    const TIMEOUT_MS: i32 = 5_000;
    /// 配布物ダウンロードの受信タイムアウト。数 MB を落とすため長め。
    const DOWNLOAD_RECEIVE_TIMEOUT_MS: i32 = 60_000;

    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn get_json(host: &str, path: &str) -> Result<String, String> {
        let bytes = get_bytes(
            host,
            path,
            MAX_JSON_BYTES,
            "application/vnd.github+json",
        )?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }

    /// HTTPS GET でバイト列を取得する。`max_bytes` を超えたら打ち切る。
    /// github.com のダウンロードは署名付き CDN へリダイレクトされるが、
    /// WinHTTP の既定 (https→http 以外は追従) でそのまま取得できる。
    pub fn get_bytes(
        host: &str,
        path: &str,
        max_bytes: usize,
        accept: &str,
    ) -> Result<Vec<u8>, String> {
        unsafe {
            let agent = wide(concat!("pita/", env!("CARGO_PKG_VERSION")));
            let session = Handle(WinHttpOpen(
                PCWSTR(agent.as_ptr()),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ));
            if session.0.is_null() {
                return Err("WinHttpOpen failed".to_string());
            }
            let receive_timeout = if max_bytes > MAX_JSON_BYTES {
                DOWNLOAD_RECEIVE_TIMEOUT_MS
            } else {
                TIMEOUT_MS
            };
            WinHttpSetTimeouts(
                session.0,
                TIMEOUT_MS,
                TIMEOUT_MS,
                TIMEOUT_MS,
                receive_timeout,
            )
            .map_err(|e| e.to_string())?;

            let host_w = wide(host);
            let connect = Handle(WinHttpConnect(
                session.0,
                PCWSTR(host_w.as_ptr()),
                443,
                0,
            ));
            if connect.0.is_null() {
                return Err("WinHttpConnect failed".to_string());
            }

            let verb = wide("GET");
            let path_w = wide(path);
            let request = Handle(WinHttpOpenRequest(
                connect.0,
                PCWSTR(verb.as_ptr()),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ));
            if request.0.is_null() {
                return Err("WinHttpOpenRequest failed".to_string());
            }

            // GitHub API は Accept と User-Agent が要る
            // (User-Agent は WinHttpOpen の agent 文字列で送られる)
            let headers = wide(&format!("Accept: {accept}\r\n"));
            WinHttpAddRequestHeaders(request.0, &headers, 0)
                .map_err(|e| e.to_string())?;

            WinHttpSendRequest(request.0, None, None, 0, 0, 0)
                .map_err(|e| e.to_string())?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut())
                .map_err(|e| e.to_string())?;

            let mut status: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut c_void),
                &mut status_len,
                std::ptr::null_mut(),
            )
            .map_err(|e| e.to_string())?;
            if status != 200 {
                return Err(format!("HTTP {status}"));
            }

            let mut body: Vec<u8> = Vec::new();
            let mut buf = [0u8; 65536];
            loop {
                let mut read: u32 = 0;
                WinHttpReadData(
                    request.0,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut read,
                )
                .map_err(|e| e.to_string())?;
                if read == 0 {
                    break;
                }
                body.extend_from_slice(&buf[..read as usize]);
                if body.len() > max_bytes {
                    return Err("応答が大きすぎます".to_string());
                }
            }
            Ok(body)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_version_with_and_without_v() {
        assert_eq!(parse_version("v1.2.3"), Some([1, 2, 3]));
        assert_eq!(parse_version("0.1.0"), Some([0, 1, 0]));
        assert_eq!(parse_version(" V2.0.10 "), Some([2, 0, 10]));
        // 末尾の修飾は無視する (現行の正規表現と同じ)
        assert_eq!(parse_version("v1.2.3-beta.1"), Some([1, 2, 3]));
    }

    #[test]
    fn parse_version_unreadable_is_none() {
        assert_eq!(parse_version("latest"), None);
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("release-2"), None);
    }

    #[test]
    fn is_newer_version_detects_newer() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(is_newer_version("1.2.3", "1.3.0"));
        assert!(is_newer_version("1.2.3", "2.0.0"));
    }

    #[test]
    fn is_newer_version_ignores_same_and_older() {
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
    }

    #[test]
    fn is_newer_version_broken_input_is_false() {
        assert!(!is_newer_version("broken", "9.9.9"));
        assert!(!is_newer_version("1.0.0", "latest"));
        assert!(!is_newer_version("", ""));
    }

    fn release(tag: Option<&str>) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn update_from_release_new_release() {
        let info = update_from_release(
            "0.1.0",
            &GitHubRelease {
                tag_name: Some("v0.2.0".into()),
                body: Some("新機能".into()),
                html_url: Some("https://example.com/release".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.notes.as_deref(), Some("新機能"));
        assert_eq!(info.url, "https://example.com/release");
        assert_eq!(info.banner_text(), "新しいバージョン v0.2.0 があります");
    }

    #[test]
    fn update_from_release_ignores_draft_prerelease_same() {
        let mut draft = release(Some("v0.2.0"));
        draft.draft = Some(true);
        assert!(update_from_release("0.1.0", &draft).is_none());
        let mut prerelease = release(Some("v0.2.0"));
        prerelease.prerelease = Some(true);
        assert!(update_from_release("0.1.0", &prerelease).is_none());
        assert!(update_from_release("0.2.0", &release(Some("v0.2.0"))).is_none());
        assert!(update_from_release("0.1.0", &release(None)).is_none());
    }

    #[test]
    fn update_from_release_edges() {
        // v なしタグ、本文の空白、URL 欠け
        let mut r = release(Some("0.2.0"));
        r.body = Some("  ".into());
        let info = update_from_release("0.1.0", &r).unwrap();
        assert_eq!(info.notes, None);
        assert_eq!(info.url, RELEASES_PAGE_URL);

        // 空文字 URL は既定 URL に倒す
        let mut r = release(Some("v0.2.0"));
        r.html_url = Some(String::new());
        assert_eq!(update_from_release("0.1.0", &r).unwrap().url, RELEASES_PAGE_URL);

        // 本文は前後空白を落とす
        let mut r = release(Some("v0.2.0"));
        r.body = Some("  新機能\n".into());
        assert_eq!(
            update_from_release("0.1.0", &r).unwrap().notes.as_deref(),
            Some("新機能")
        );

        // 壊れたタグ・古い版・空タグ
        assert!(update_from_release("0.1.0", &release(Some("release-2"))).is_none());
        assert!(update_from_release("0.2.0", &release(Some("v0.1.0"))).is_none());
        assert!(update_from_release("0.1.0", &release(Some(""))).is_none());

        // draft/prerelease が明示 false なら対象
        let mut r = release(Some("v0.2.0"));
        r.draft = Some(false);
        r.prerelease = Some(false);
        assert!(update_from_release("0.1.0", &r).is_some());
    }

    #[test]
    fn check_for_update_with_fetch_injection() {
        let json = r#"{"tag_name":"v0.2.0","body":"新機能","html_url":"https://github.com/ksshmyr/pita/releases/tag/v0.2.0","draft":false,"prerelease":false}"#;
        let info = check_for_update_with("0.1.0", || Ok(json.to_string())).unwrap();
        assert_eq!(info.version, "0.2.0");

        // 取得失敗・壊れた JSON は黙って None
        assert!(check_for_update_with("0.1.0", || Err("offline".to_string())).is_none());
        assert!(check_for_update_with("0.1.0", || Ok("not json".to_string())).is_none());
        // 同版なら None
        assert!(check_for_update_with("0.2.0", || Ok(json.to_string())).is_none());
    }

    #[test]
    fn daily_check_gating() {
        let now = 1_700_000_000_000; // 現実の epoch ミリ秒 (未確認 last=0 との差が1日超)
        let mut state = UpdateState::default();
        assert!(state.should_check(now));
        state.mark_checked(now);
        assert!(!state.should_check(now + CHECK_INTERVAL_MS - 1));
        assert!(state.should_check(now + CHECK_INTERVAL_MS));
        // 時計の巻き戻りでは確認しない
        assert!(!state.should_check(0));
    }

    #[test]
    fn dismissed_version_not_notified_again() {
        let info = UpdateInfo {
            version: "0.2.0".into(),
            notes: None,
            url: RELEASES_PAGE_URL.into(),
            assets: Vec::new(),
        };
        let mut state = UpdateState::default();
        assert!(state.should_notify(&info));
        state.dismiss("0.2.0");
        assert!(!state.should_notify(&info));
        let newer = UpdateInfo {
            version: "0.3.0".into(),
            ..info
        };
        assert!(state.should_notify(&newer));
    }

    #[test]
    fn update_state_file_round_trip_and_broken_file() {
        let path = std::env::temp_dir()
            .join(format!("pita-update-test-{}", std::process::id()))
            .join("update-state.json");
        let mut state = UpdateState::default();
        state.mark_checked(12345);
        state.dismiss("0.2.0");
        state.save(&path).unwrap();
        assert_eq!(UpdateState::load(&path), state);

        std::fs::write(&path, "壊れたJSON").unwrap();
        assert_eq!(UpdateState::load(&path), UpdateState::default());

        let missing = path.with_file_name("missing.json");
        assert_eq!(UpdateState::load(&missing), UpdateState::default());
    }

    // ---- 自動更新 ----

    fn asset(name: &str, bytes: &[u8]) -> ReleaseAsset {
        ReleaseAsset {
            name: name.to_string(),
            browser_download_url: format!("{ASSET_URL_PREFIX}v0.2.0/{name}"),
            size: bytes.len() as u64,
            digest: Some(format!("sha256:{}", sha256_hex(bytes))),
        }
    }

    fn info_with_assets(assets: Vec<ReleaseAsset>) -> UpdateInfo {
        UpdateInfo {
            version: "0.2.0".into(),
            notes: None,
            url: RELEASES_PAGE_URL.into(),
            assets,
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pita-autoupdate-test-{}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn install_kind_detection() {
        let local = Path::new(r"C:\Users\a\AppData\Local");
        assert_eq!(
            install_kind_from_path(
                Path::new(r"C:\Users\a\AppData\Local\Programs\pita-native\pita-native-win32.exe"),
                Some(local)
            ),
            InstallKind::Installer
        );
        // 大小・区切り違いも同じ
        assert_eq!(
            install_kind_from_path(
                Path::new("c:/users/a/appdata/local/programs/pita-native/pita-native-win32.exe"),
                Some(local)
            ),
            InstallKind::Installer
        );
        assert_eq!(
            install_kind_from_path(Path::new(r"D:\tools\pita-native-win32.exe"), Some(local)),
            InstallKind::Portable
        );
        // 前方一致の罠 (pita-native2) はポータブル
        assert_eq!(
            install_kind_from_path(
                Path::new(r"C:\Users\a\AppData\Local\Programs\pita-native2\pita.exe"),
                Some(local)
            ),
            InstallKind::Portable
        );
        assert_eq!(
            install_kind_from_path(Path::new(r"C:\pita.exe"), None),
            InstallKind::Portable
        );
    }

    #[test]
    fn asset_selection_and_url_validation() {
        let info = info_with_assets(vec![
            asset(PORTABLE_ASSET_NAME, b"exe"),
            asset(INSTALLER_ASSET_NAME, b"setup"),
        ]);
        assert_eq!(
            select_asset(&info, InstallKind::Portable).unwrap().name,
            PORTABLE_ASSET_NAME
        );
        assert_eq!(
            select_asset(&info, InstallKind::Installer).unwrap().name,
            INSTALLER_ASSET_NAME
        );
        assert!(select_asset(&info_with_assets(vec![]), InstallKind::Portable).is_none());

        let mut evil = asset(PORTABLE_ASSET_NAME, b"exe");
        evil.browser_download_url = "https://example.com/pita-native-win32.exe".into();
        assert!(validate_asset(&evil).is_err());
        let mut huge = asset(PORTABLE_ASSET_NAME, b"exe");
        huge.size = MAX_ASSET_BYTES as u64 + 1;
        assert!(validate_asset(&huge).is_err());
    }

    #[test]
    fn sha256_parsing() {
        let hex = sha256_hex(b"test");
        assert_eq!(parse_digest(&format!("sha256:{hex}")), Some(hex.clone()));
        assert_eq!(parse_digest(&hex), None);
        assert_eq!(parse_digest("sha256:xyz"), None);
        assert_eq!(
            parse_sha256_file(&format!("{hex}  pita-native-win32.exe\n"), PORTABLE_ASSET_NAME),
            Some(hex.clone())
        );
        assert_eq!(parse_sha256_file(&hex, PORTABLE_ASSET_NAME), Some(hex.clone()));
        // 別ファイルの行は拾わない
        assert_eq!(
            parse_sha256_file(&format!("{hex}  other.exe\n"), PORTABLE_ASSET_NAME),
            None
        );
    }

    #[test]
    fn signature_verification_with_test_vector() {
        // minisign-verify の README のテストベクタ (本文 "test")
        let public_key = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        let signature = "untrusted comment: signature from minisign secret key\nRUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=\ntrusted comment: timestamp:1633700835\tfile:test\tprehashed\nwLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==";
        assert!(verify_signature(b"test", signature, public_key).is_ok());
        // 改変された本文は落ちる
        assert!(verify_signature(b"tampered", signature, public_key).is_err());
        assert!(verify_signature(b"test", "not a signature", public_key).is_err());
    }

    #[test]
    fn stage_update_downloads_verifies_and_persists() {
        let dir = temp_dir("stage-ok");
        let exe_bytes = b"new exe bytes".to_vec();
        let info = info_with_assets(vec![asset(PORTABLE_ASSET_NAME, &exe_bytes)]);
        let pending = stage_update_with(&info, InstallKind::Portable, &dir, |url| {
            assert!(url.ends_with(PORTABLE_ASSET_NAME));
            Ok(exe_bytes.clone())
        })
        .unwrap();
        assert_eq!(pending.version, "0.2.0");
        assert_eq!(pending.sha256, sha256_hex(&exe_bytes));
        assert!(!pending.signature_verified); // 公開鍵未設定
        assert_eq!(std::fs::read(&pending.staged_path).unwrap(), exe_bytes);
        // 状態ファイルから読み戻せる
        assert_eq!(PendingUpdate::load(&pending_path(&dir)), Some(pending));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stage_update_rejects_tampered_or_unverifiable() {
        let dir = temp_dir("stage-ng");
        // digest と実バイト列が合わない (改変・破損)
        let info = info_with_assets(vec![asset(PORTABLE_ASSET_NAME, b"expected")]);
        let err = stage_update_with(&info, InstallKind::Portable, &dir, |_| {
            Ok(b"tampered!".to_vec())
        })
        .unwrap_err();
        assert!(err.contains("一致しません"), "{err}");
        assert!(PendingUpdate::load(&pending_path(&dir)).is_none());

        // digest も .sha256 も無い配布物は適用しない
        let mut no_digest = asset(PORTABLE_ASSET_NAME, b"exe");
        no_digest.digest = None;
        let info = info_with_assets(vec![no_digest]);
        let err = stage_update_with(&info, InstallKind::Portable, &dir, |_| {
            Ok(b"exe".to_vec())
        })
        .unwrap_err();
        assert!(err.contains("照合材料"), "{err}");

        // 配布物そのものが無い
        let err = stage_update_with(&info_with_assets(vec![]), InstallKind::Installer, &dir, |_| {
            Ok(Vec::new())
        })
        .unwrap_err();
        assert!(err.contains(INSTALLER_ASSET_NAME), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stage_update_uses_sha256_asset_when_no_digest() {
        let dir = temp_dir("stage-sha256");
        let exe_bytes = b"setup bytes".to_vec();
        let mut setup = asset(INSTALLER_ASSET_NAME, &exe_bytes);
        setup.digest = None;
        let checksum = format!("{}  {}\n", sha256_hex(&exe_bytes), INSTALLER_ASSET_NAME);
        let mut checksum_asset = asset(&format!("{INSTALLER_ASSET_NAME}.sha256"), checksum.as_bytes());
        checksum_asset.digest = None;
        let info = info_with_assets(vec![setup, checksum_asset]);
        let pending = stage_update_with(&info, InstallKind::Installer, &dir, |url| {
            if url.ends_with(".sha256") {
                Ok(checksum.clone().into_bytes())
            } else {
                Ok(exe_bytes.clone())
            }
        })
        .unwrap();
        assert_eq!(pending.kind, InstallKind::Installer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_and_rollback_portable() {
        let dir = temp_dir("apply");
        let current = dir.join(PORTABLE_ASSET_NAME);
        let staged = dir.join("staged.exe");
        std::fs::write(&current, b"old").unwrap();
        std::fs::write(&staged, b"new").unwrap();

        let old = apply_portable(&current, &staged).unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), b"new");
        assert_eq!(std::fs::read(&old).unwrap(), b"old");
        assert_eq!(old, old_exe_path(&current));

        rollback_portable(&current).unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), b"old");
        assert!(!old.exists());
        // もう戻せない
        assert!(rollback_portable(&current).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_portable_failure_restores_old() {
        let dir = temp_dir("apply-ng");
        let current = dir.join(PORTABLE_ASSET_NAME);
        std::fs::write(&current, b"old").unwrap();
        // staged が無い → 複写失敗 → 旧版に戻る
        let err = apply_portable(&current, &dir.join("missing.exe")).unwrap_err();
        assert!(err.contains("旧版に戻しました"), "{err}");
        assert_eq!(std::fs::read(&current).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_https_url_cases() {
        assert_eq!(
            parse_https_url("https://github.com/ksshmyr/pita/releases/download/v0.2.0/x.exe")
                .unwrap(),
            (
                "github.com".to_string(),
                "/ksshmyr/pita/releases/download/v0.2.0/x.exe".to_string()
            )
        );
        assert!(parse_https_url("http://github.com/x").is_err());
        assert!(parse_https_url("https://user@github.com/x").is_err());
        assert!(parse_https_url("https:///x").is_err());
    }

    #[test]
    fn release_json_carries_assets() {
        let json = r#"{"tag_name":"v0.2.0","draft":false,"prerelease":false,
            "assets":[{"name":"pita-native-win32.exe",
                        "browser_download_url":"https://github.com/ksshmyr/pita/releases/download/v0.2.0/pita-native-win32.exe",
                        "size":123,"digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]}"#;
        let info = update_from_release_json("0.1.0", json).unwrap();
        assert_eq!(info.assets.len(), 1);
        assert_eq!(info.assets[0].size, 123);
        assert!(info.assets[0].digest.is_some());
    }
}

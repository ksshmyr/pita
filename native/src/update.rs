//! アップデート検知 (Tauri 版 `src/lib/update.ts` 第 1 段階 +
//! `src/components/UpdateBanner.tsx` の日次制御を移植)。
//!
//! - 起動時 (1 日 1 回まで) に GitHub Releases API で最新版を検知して
//!   通知するだけ。更新は Releases ページから手動ダウンロード。
//! - 第 2 段階 (Tauri updater プラグインによる自動更新) はネイティブ版では
//!   使えない。自動更新をやるなら署名検証付きの自前実装が要るため、
//!   ここでは検知と通知の材料 ([`UpdateInfo`]、表示文言、既読管理) まで。
//! - ネットワーク失敗時は黙って `None` (アプリの動作を邪魔しない)。
//! - HTTP は WinHTTP (OS の TLS・プロキシ設定を使う) で、HTTP クライアント
//!   クレートは入れない。GitHub API は User-Agent 必須のため明示する
//!   (現行はブラウザ fetch が自動で付けていた)。
//! - 最終確認時刻と「閉じたバージョン」は現行 localStorage の 2 キーに
//!   相当するものを [`UpdateState`] として JSON ファイルに持つ想定
//!   (保存先は呼び出し側が決める。推奨: app_data_dir 配下 `update-state.json`。
//!   機密ではないので DPAPI は不要)。

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const RELEASES_API_URL: &str =
    "https://api.github.com/repos/ksshmyr/pita/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/ksshmyr/pita/releases";

/// 現在のバージョン。Cargo.toml の version が正 (現行は tauri.conf.json /
/// Cargo.toml / update.ts の 3 か所同期だったが、ネイティブ版は 1 か所)。
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 確認間隔 (現行 `CHECK_INTERVAL_MS`: 1 日 1 回まで)。
pub const CHECK_INTERVAL_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    /// 新しいバージョン (例: "0.2.0")。
    pub version: String,
    /// リリースノート (あれば)。
    pub notes: Option<String>,
    /// ダウンロード先 (Releases ページ)。
    pub url: String,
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

    /// 応答本文の上限。Releases API の応答は数十 KB 級で、際限なく読まない。
    const MAX_BODY_BYTES: usize = 1024 * 1024;
    /// 名前解決・接続・送信・受信の各タイムアウト (ミリ秒)。
    /// 起動時の確認が長引いてもアプリを止めないよう短めにする。
    const TIMEOUT_MS: i32 = 5_000;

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
            WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS)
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
            let headers = wide("Accept: application/vnd.github+json\r\n");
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
                return Err(format!("GitHub API returned HTTP {status}"));
            }

            let mut body: Vec<u8> = Vec::new();
            let mut buf = [0u8; 8192];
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
                if body.len() > MAX_BODY_BYTES {
                    return Err("GitHub API response too large".to_string());
                }
            }
            String::from_utf8(body).map_err(|e| e.to_string())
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
}

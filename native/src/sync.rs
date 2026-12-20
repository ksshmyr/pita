//! GUI 常駐と CLI の履歴同期（ファイル監視＋世代番号＋三方マージ）。
//!
//! 背景: GUI はメモリ内に履歴を持ち続け、CLI は起動のたびに
//! `history.dpapi` を読んで書き戻す。同期が無いと、CLI の追加・削除が
//! GUI に反映されず、GUI の次の保存で CLI の変更を上書きしてしまう。
//! 逆に CLI の読み→書きの間に GUI が保存しても同じことが起きる。
//!
//! # 方式
//!
//! 名前付きパイプ等の常駐 IPC は使わず、履歴ファイル自体を真実として
//! 次の3層で同期する。GUI が落ちていても CLI 単体で完結し、旧 Tauri 版
//! のように通知しない書き手がいても検知できることが理由。
//!
//! 1. **世代番号サイドカー**（`<履歴パス>.sync.json`）: 書き手は履歴を
//!    保存した直後に世代番号を1つ進めて書き手（`gui`/`cli`）と履歴
//!    ファイルの長さ・ハッシュを記録する（[`bump_notice`]）。読み手は
//!    小さいこのファイルだけ見れば外部変更の有無が分かる。通知は
//!    あくまでヒントで、壊れていても・無くても同期は壊れない
//!    （2 のスタンプ比較が本体）。
//! 2. **ファイルスタンプ**（[`FileStamp`]）: 履歴ファイルの長さと更新
//!    時刻（必要なら内容ハッシュ）。通知しない書き手（旧 Tauri 版等）
//!    の変更もここで拾う。GUI は [`HistoryWatcher::poll`] をタイマー
//!    （目安 [`RECOMMENDED_POLL_MS`]）とウィンドウ表示時に呼ぶ。
//! 3. **三方マージ**（[`merge_histories`]）: 外部変更を見つけたら、
//!    前回同期時点（base）・自分の現在（local）・ファイルの現在
//!    （remote）を `HistoryItem.id`（= `model::Item::storage_id`）単位で
//!    突き合わせる。片側だけの追加・削除・変更はそのまま通り、両側が
//!    同じ項目を変えた場合だけ下記の競合方針で解決する。
//!
//! 保存側の競合（読み→書きの間に相手が書く）は、Windows では履歴
//! パスごとに名前を付けたミューテックス（[`acquire_history_lock`]）で
//! 「変更確認→マージ→保存→通知」を直列化して防ぐ。非 Windows には
//! DPAPI が無く実運用しないため、ロックは無効（開発・テスト用）で、
//! 変更確認によるベストエフォートになる。
//!
//! # 競合方針（項目単位）
//!
//! - 片側だけ追加／削除／変更: その側を採用する。
//! - 削除 vs 変更: 変更を残す（消したはずの項目が戻ることはあるが、
//!   直前にコピー・編集した内容を黙って失うよりよい）。
//! - 両側が同じ項目を変更: フィールド単位で三方マージする
//!   （`pinned`/`group`/`note` は変えた側、`use_count` は増加分の合算、
//!   `copied_at` は新しい方）。本文（テキスト／画像）まで両側が
//!   異なる内容に変えた場合は local を正とし、remote の本文を派生 id
//!   （`<id>~<ハッシュ>`）の別項目として残す。どちらも失わない。
//! - 並び順: 片側だけが並び替えたらその順序、両側が並び替えたら
//!   local の順序を保ち、remote だけにある項目は remote での前後の
//!   位置関係を保って差し込む（GUI の表示が跳ねないため）。
//! - id が空の項目（壊れた保存データの救済で生まれる）は内容ハッシュ
//!   をキーにして扱う。同一内容は1件に寄せる。
//! - マージ結果には上限（[`crate::core::history::trim_to_limit`]）を
//!   適用する。両側の追加で上限を超えた分は古い非ピンから落ちる。
//!
//! # 呼び出し側の約束
//!
//! - GUI: 起動時に [`load_history_synced`] で読み、base（読んだ項目列）
//!   と [`HistoryWatcher`] を保持する。`poll` が `Changed` なら remote を
//!   読み直して [`merge_histories`] し、結果を画面へ反映、base を
//!   remote に更新する。マージ結果が remote と違う場合は保存予約する。
//!   保存は [`save_history_merged`] 経由にし、成功したら base と
//!   watcher の基準（[`HistoryWatcher::note_own_write`]）を更新する。
//!   自分の保存による通知は watcher が自動で読み飛ばすため、保存完了
//!   のコールバックが無くても自分の変更を外部変更と誤認しない。
//! - CLI: [`load_history_synced`] で base とスタンプを取り、コマンドを
//!   実行し、書き戻しは [`save_history_merged`] 経由にする。これで
//!   実行中に GUI が保存していても上書きせずマージされる。
//! - `model::Item::storage_id` は保存・再読込・再コピーで変えないこと。
//!   id が変わると「削除＋追加」に見えてマージが効かない。新規 id は
//!   プロセス間で衝突しない形（[`new_storage_id`]）が望ましい。

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::core::history::{trim_to_limit, HistoryItem};
use crate::storage;

/// 書き手の識別子（サイドカーに記録する）。
pub const WRITER_GUI: &str = "gui";
pub const WRITER_CLI: &str = "cli";

/// GUI が [`HistoryWatcher::poll`] を呼ぶ間隔の目安。ポーリング1回は
/// サイドカー（数百バイト）と履歴ファイルのメタデータだけを読むので
/// 軽い。表示直前の確認と併用すれば体感の遅れはほぼ無い。
pub const RECOMMENDED_POLL_MS: u32 = 1500;

/// 保存ロックの待ち上限。相手の保存（最大64MiB級の暗号化＋書き込み）が
/// 終わるまで待つための値で、これを超えたら上書きせずエラーにする。
pub const LOCK_TIMEOUT: Duration = Duration::from_secs(5);

/// サイドカーの接尾辞。履歴パス全体に付ける（`history.dpapi.sync.json`）。
/// `--data` で履歴パスを差し替えても同じ規則で追随する。
pub const SYNC_FILE_SUFFIX: &str = ".sync.json";

const NOTICE_VERSION: u32 = 1;

// ---------------------------------------------------------------------------
// ハッシュと id
// ---------------------------------------------------------------------------

/// FNV-1a 64bit。暗号用途ではなく、変更検知と名前付けのための安定した
/// ハッシュ（Rust の `DefaultHasher` は版をまたいだ安定性が保証され
/// ないため、ファイルに書く値には使わない）。
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn hash_hex(bytes: &[u8]) -> String {
    format!("{:016x}", fnv1a64(bytes))
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// プロセス間で衝突しない新規 storage_id。現行の生成形
/// （`{now_ms}-{プロセス内連番}`）は GUI と CLI が同じミリ秒に発行すると
/// 衝突し得るため、pid を挟む。衝突してもマージ側で両方残すが、
/// 最初から避ける方がよい。
pub fn new_storage_id(now_ms: i64) -> String {
    let n = ID_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    format!("{now_ms}-{}-{n}", std::process::id())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// ファイルスタンプ（変更検知）
// ---------------------------------------------------------------------------

/// 履歴ファイルの「指紋」。長さ＋更新時刻でほぼ判定でき、内容ハッシュ
/// まで持てば同一長・同一時刻の書き換えも拾える。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub len: u64,
    /// 更新時刻（Unix epoch からのナノ秒）。取得できない環境では `None`。
    pub modified_nanos: Option<i128>,
    /// 内容の FNV-1a ハッシュ。メタデータだけのスタンプでは `None`。
    pub hash: Option<u64>,
}

impl FileStamp {
    /// `other` がこのスタンプと違う内容を指しているか。
    /// 両方にハッシュがあればハッシュで、無ければ長さと更新時刻で比べる。
    /// DPAPI 暗号文は同じ平文でも毎回変わるため、自分の保存後は
    /// 基準スタンプを取り直すこと（watcher の `note_own_write` 等）。
    pub fn differs_from(&self, other: &FileStamp) -> bool {
        if self.len != other.len {
            return true;
        }
        match (self.hash, other.hash) {
            (Some(a), Some(b)) => a != b,
            _ => self.modified_nanos != other.modified_nanos,
        }
    }
}

/// `Option` 同士の変更判定。ファイルの出現・消失も変更として扱う。
pub fn stamp_changed(before: Option<&FileStamp>, after: Option<&FileStamp>) -> bool {
    match (before, after) {
        (None, None) => false,
        (Some(a), Some(b)) => a.differs_from(b),
        _ => true,
    }
}

fn modified_nanos(metadata: &std::fs::Metadata) -> Option<i128> {
    let modified = metadata.modified().ok()?;
    match modified.duration_since(UNIX_EPOCH) {
        Ok(d) => Some(d.as_nanos() as i128),
        Err(e) => Some(-(e.duration().as_nanos() as i128)),
    }
}

/// メタデータだけのスタンプ（ポーリング用、ファイルは読まない）。
/// ファイルが無ければ `Ok(None)`。
pub fn stamp_file(path: &Path) -> std::io::Result<Option<FileStamp>> {
    match std::fs::metadata(path) {
        Ok(metadata) => Ok(Some(FileStamp {
            len: metadata.len(),
            modified_nanos: modified_nanos(&metadata),
            hash: None,
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// 内容ハッシュ付きスタンプ（保存直後・自分の通知の照合用）。
/// 履歴ファイル全体を読むため、ポーリングのたびには呼ばない。
pub fn stamp_file_hashed(path: &Path) -> std::io::Result<Option<FileStamp>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let metadata = std::fs::metadata(path).ok();
    Ok(Some(FileStamp {
        len: bytes.len() as u64,
        modified_nanos: metadata.as_ref().and_then(modified_nanos),
        hash: Some(fnv1a64(&bytes)),
    }))
}

// ---------------------------------------------------------------------------
// 世代番号サイドカー
// ---------------------------------------------------------------------------

/// 履歴パスに対するサイドカーのパス。
pub fn sync_file_path(history_path: &Path) -> PathBuf {
    let mut os = history_path.as_os_str().to_os_string();
    os.push(SYNC_FILE_SUFFIX);
    PathBuf::from(os)
}

/// サイドカーの中身。履歴そのものは含まない（平文を置かないため）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncNotice {
    pub version: u32,
    /// 保存のたびに1つ進む世代番号。欠番・巻き戻りがあっても
    /// 「前回と違う」ことだけを検知に使うので壊れない。
    pub generation: u64,
    pub writer: String,
    pub writer_pid: u32,
    pub updated_at_ms: i64,
    /// 保存直後の履歴ファイルの長さとハッシュ（照合用）。
    pub history_len: Option<u64>,
    pub history_hash: Option<String>,
}

impl SyncNotice {
    /// この通知が指す履歴ファイルの内容と、実際のスタンプが一致するか。
    /// ハッシュが記録されていればハッシュまで、無ければ長さだけ比べる。
    pub fn matches_stamp(&self, stamp: &FileStamp) -> bool {
        if self.history_len != Some(stamp.len) {
            return false;
        }
        match (&self.history_hash, stamp.hash) {
            (Some(expected), Some(actual)) => *expected == format!("{actual:016x}"),
            _ => true,
        }
    }
}

/// サイドカーを読む。無い・壊れている・未知の版なら `None`
/// （通知はヒントであり、読めないことで同期を止めない）。
pub fn read_notice(history_path: &Path) -> Option<SyncNotice> {
    let text = std::fs::read_to_string(sync_file_path(history_path)).ok()?;
    let notice: SyncNotice = serde_json::from_str(&text).ok()?;
    (notice.version == NOTICE_VERSION).then_some(notice)
}

/// 一時ファイル名をプロセスごとに分けた原子置換。`storage::atomic_write`
/// は一時名が固定で、GUI と CLI が同時に書くと取り合うため、サイド
/// カー（と将来の共有ファイル）はこちらを使う。
fn atomic_write_unique(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(format!(".tmp-{}-{n}", std::process::id()));
    let tmp = PathBuf::from(tmp_os);
    let write_tmp = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    };
    if let Err(error) = write_tmp() {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// 世代番号を進めてサイドカーを書く。履歴の保存が成功した直後に呼ぶ
/// （先に通知すると、読み手が古い履歴を読んで「変化なし」と誤認する）。
/// `stamp` は保存直後の履歴ファイルのスタンプ（ハッシュ付き推奨）。
///
/// 世代番号の読み→書きはロック無しだと競合して同じ番号になり得るが、
/// 検知はスタンプ比較でも行うため致命的ではない。保存ロック
/// （[`acquire_history_lock`]）の中で呼べば正確になる。
pub fn bump_notice(
    history_path: &Path,
    writer: &str,
    stamp: Option<&FileStamp>,
) -> std::io::Result<SyncNotice> {
    let generation = read_notice(history_path)
        .map(|notice| notice.generation.saturating_add(1))
        .unwrap_or(1);
    let notice = SyncNotice {
        version: NOTICE_VERSION,
        generation,
        writer: writer.to_string(),
        writer_pid: std::process::id(),
        updated_at_ms: now_ms(),
        history_len: stamp.map(|s| s.len),
        history_hash: stamp.and_then(|s| s.hash).map(|h| format!("{h:016x}")),
    };
    let body = serde_json::to_vec(&notice).expect("SyncNotice は常に直列化できる");
    atomic_write_unique(&sync_file_path(history_path), &body)?;
    Ok(notice)
}

// ---------------------------------------------------------------------------
// GUI 側ポーリング
// ---------------------------------------------------------------------------

/// 外部変更の検知結果。`stamp`/`notice` は検知時点の値で、読み直しに
/// 成功したら [`HistoryWatcher::accept`] へ渡して基準を進める。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalChange {
    pub stamp: Option<FileStamp>,
    pub notice: Option<SyncNotice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PollOutcome {
    Unchanged,
    Changed(ExternalChange),
}

/// GUI 常駐側の変更監視。前回同期時点のスタンプと通知を基準に持ち、
/// [`poll`](HistoryWatcher::poll) で外部（CLI・旧 Tauri 版等）の保存を
/// 検知する。自分の保存による通知は自動で読み飛ばす。
pub struct HistoryWatcher {
    history_path: PathBuf,
    own_writer: String,
    baseline_stamp: Option<FileStamp>,
    baseline_notice: Option<SyncNotice>,
}

impl HistoryWatcher {
    /// 現在のファイル状態を基準にして作る（起動直後・初回読込前用）。
    /// 読込と基準取得のずれを避けるなら [`load_history_synced`] の
    /// 結果から [`from_baseline`](HistoryWatcher::from_baseline) で作る。
    pub fn new(history_path: PathBuf, own_writer: &str) -> Self {
        let baseline_stamp = stamp_file(&history_path).ok().flatten();
        let baseline_notice = read_notice(&history_path);
        Self {
            history_path,
            own_writer: own_writer.to_string(),
            baseline_stamp,
            baseline_notice,
        }
    }

    pub fn from_baseline(
        history_path: PathBuf,
        own_writer: &str,
        baseline_stamp: Option<FileStamp>,
        baseline_notice: Option<SyncNotice>,
    ) -> Self {
        Self {
            history_path,
            own_writer: own_writer.to_string(),
            baseline_stamp,
            baseline_notice,
        }
    }

    pub fn history_path(&self) -> &Path {
        &self.history_path
    }

    /// 前回同期時点のスタンプ。保存時の競合確認
    /// （[`save_history_merged`] の `base_stamp`）に渡す。
    pub fn baseline_stamp(&self) -> Option<&FileStamp> {
        self.baseline_stamp.as_ref()
    }

    pub fn baseline_notice(&self) -> Option<&SyncNotice> {
        self.baseline_notice.as_ref()
    }

    /// 外部変更があるか調べる。サイドカーと履歴のメタデータだけを読む。
    ///
    /// `Changed` を返しても基準は進めない。読み直し・マージに成功したら
    /// [`accept`](HistoryWatcher::accept) で基準を進めること。失敗した
    /// 場合は次の `poll` で再び `Changed` になる（取りこぼさない）。
    pub fn poll(&mut self) -> PollOutcome {
        let stamp = stamp_file(&self.history_path).ok().flatten();
        let notice = read_notice(&self.history_path);
        if notice == self.baseline_notice
            && !stamp_changed(self.baseline_stamp.as_ref(), stamp.as_ref())
        {
            return PollOutcome::Unchanged;
        }
        // 自分の保存による通知は読み飛ばす。ただし通知の後に外部が
        // 通知なしで書き換えている可能性を、記録済みハッシュとの
        // 照合で潰す（照合のときだけ履歴ファイルを読む）。
        if let Some(notice) = &notice {
            if notice.writer == self.own_writer
                && notice.writer_pid == std::process::id()
                && notice.history_hash.is_some()
            {
                if let Ok(Some(hashed)) = stamp_file_hashed(&self.history_path) {
                    if notice.matches_stamp(&hashed) {
                        self.baseline_stamp = Some(hashed);
                        self.baseline_notice = Some(notice.clone());
                        return PollOutcome::Unchanged;
                    }
                }
            }
        }
        PollOutcome::Changed(ExternalChange { stamp, notice })
    }

    /// 読み直しに成功した状態を新しい基準にする。
    pub fn accept(&mut self, stamp: Option<FileStamp>, notice: Option<SyncNotice>) {
        self.baseline_stamp = stamp;
        self.baseline_notice = notice;
    }

    /// 自分の保存が完了したことを基準へ反映する
    /// （[`save_history_merged`] の結果をそのまま渡す）。
    pub fn note_own_write(&mut self, stamp: Option<FileStamp>, notice: Option<SyncNotice>) {
        self.accept(stamp, notice);
    }
}

// ---------------------------------------------------------------------------
// プロセス間ロック（保存の直列化）
// ---------------------------------------------------------------------------

/// 履歴ファイル単位のプロセス間ロック。保持中は他プロセスの
/// [`acquire_history_lock`] が待つ。取得したスレッドで手放すこと
/// （Windows のミューテックスは所有スレッドが解放する決まり）。
///
/// 非 Windows では何もしない（DPAPI が無く実運用しないため）。
/// その場合の保存競合はスタンプ確認によるベストエフォートになる。
pub struct HistoryLock {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
    #[cfg(not(windows))]
    _private: (),
}

/// ロック名の元になる正規化パス。相対パスは絶対化し、Windows の
/// 大文字小文字の違いを吸収する（同じファイルに同じ名前が付くように）。
#[cfg(windows)]
fn lock_name(history_path: &Path) -> String {
    let absolute = if history_path.is_absolute() {
        history_path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|dir| dir.join(history_path))
            .unwrap_or_else(|_| history_path.to_path_buf())
    };
    let normalized = absolute.to_string_lossy().to_lowercase();
    format!("Local\\pita-history-{}", hash_hex(normalized.as_bytes()))
}

/// 保存ロックを取る。`timeout` を過ぎても取れなければエラーにし、
/// 呼び出し側は上書きせずに止まる／後で再試行すること。
/// 相手プロセスが保持したまま落ちた場合は OS が解放し、
/// 放棄されたミューテックスとして取得できる（内容はファイル側の
/// 原子置換で壊れていない前提）。
pub fn acquire_history_lock(
    history_path: &Path,
    timeout: Duration,
) -> Result<HistoryLock, String> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{
            CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT,
        };
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

        let name = lock_name(history_path);
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let handle = CreateMutexW(None, false, PCWSTR(wide.as_ptr()))
                .map_err(|e| format!("履歴ロックを作れません: {e}"))?;
            let timeout_ms = timeout.as_millis().min(u32::MAX as u128) as u32;
            let wait = WaitForSingleObject(handle, timeout_ms);
            if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
                Ok(HistoryLock { handle })
            } else {
                let _ = CloseHandle(handle);
                if wait == WAIT_TIMEOUT {
                    Err("別の pita プロセスが履歴を保存中のため、保存を中止しました"
                        .to_string())
                } else {
                    Err(format!("履歴ロックの取得に失敗しました（{wait:?}）"))
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (history_path, timeout);
        Ok(HistoryLock { _private: () })
    }
}

impl Drop for HistoryLock {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::ReleaseMutex;
            let _ = ReleaseMutex(self.handle);
            let _ = CloseHandle(self.handle);
        }
    }
}

// ---------------------------------------------------------------------------
// 三方マージ
// ---------------------------------------------------------------------------

/// マージの内訳（表示・ログ用）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeStats {
    /// remote で追加され取り込んだ件数。
    pub added_from_remote: usize,
    /// remote で削除され、こちらでも消した件数。
    pub deleted_by_remote: usize,
    /// remote の変更を取り込んだ件数。
    pub updated_from_remote: usize,
    /// local だけにある（未保存の追加）件数。
    pub kept_local_only: usize,
    /// 両側が同じ項目を変えた／削除と変更がぶつかった項目の id。
    pub conflicts: Vec<String>,
    /// 本文競合で remote 側を別項目として残した件数。
    pub recovered_copies: usize,
    /// 上限適用で落とした件数。
    pub trimmed: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeOutcome {
    pub items: Vec<HistoryItem>,
    pub stats: MergeStats,
}

/// 比較用の正規化。GUI の `model::Item` は `group`/`note` を空文字で
/// 持ち、保存時に `None` へ倒すため、`Some("")` と `None` の差だけで
/// 「変更された」と誤認しないようにする。
fn normalized(item: &HistoryItem) -> HistoryItem {
    let mut item = item.clone();
    if item.group.as_deref() == Some("") {
        item.group = None;
    }
    if item.note.as_deref() == Some("") {
        item.note = None;
    }
    item
}

fn equivalent(a: &HistoryItem, b: &HistoryItem) -> bool {
    normalized(a) == normalized(b)
}

/// マージのキー。id が空の項目は内容ハッシュで代用する
/// （同一内容の空 id 項目は1件に寄る）。
fn item_key(item: &HistoryItem) -> String {
    if !item.id.is_empty() {
        return item.id.clone();
    }
    let mut seed = Vec::new();
    seed.extend_from_slice(item.text.as_bytes());
    seed.push(0);
    if let Some(url) = &item.image_data_url {
        seed.extend_from_slice(url.as_bytes());
    }
    seed.extend_from_slice(&item.copied_at.to_le_bytes());
    format!("\u{1}empty-{}", hash_hex(&seed))
}

struct Indexed<'a> {
    map: HashMap<String, &'a HistoryItem>,
    /// キーの出現順（並び順の判定用）。
    order: Vec<String>,
    /// 同じキーの2件目以降。キーでは突き合わせられないため別枠で残す。
    extras: Vec<&'a HistoryItem>,
}

fn index(items: &[HistoryItem]) -> Indexed<'_> {
    let mut indexed = Indexed {
        map: HashMap::new(),
        order: Vec::new(),
        extras: Vec::new(),
    };
    for item in items {
        let key = item_key(item);
        if indexed.map.contains_key(&key) {
            indexed.extras.push(item);
        } else {
            indexed.order.push(key.clone());
            indexed.map.insert(key, item);
        }
    }
    indexed
}

/// 本文として扱うフィールド群（テキスト／画像の実体）。
fn content_of(item: &HistoryItem) -> (String, crate::core::history::ItemKind, Option<String>, Option<u32>, Option<u32>) {
    (
        item.text.clone(),
        item.kind,
        item.image_data_url.clone(),
        item.image_width,
        item.image_height,
    )
}

fn set_content(target: &mut HistoryItem, source: &HistoryItem) {
    target.text = source.text.clone();
    target.kind = source.kind;
    target.image_data_url = source.image_data_url.clone();
    target.image_width = source.image_width;
    target.image_height = source.image_height;
}

/// フィールド単位の三方マージ。片側だけ変えたらその側、両側が同じに
/// 変えたらその値、両側が違う値に変えたら local を採り競合として返す。
fn merge_field<T: Clone + PartialEq>(
    base: &T,
    local: &T,
    remote: &T,
) -> (T, bool) {
    if local == base {
        (remote.clone(), false)
    } else if remote == base || local == remote {
        (local.clone(), false)
    } else {
        (local.clone(), true)
    }
}

fn opt_field(value: &Option<String>) -> Option<String> {
    value.clone().filter(|v| !v.is_empty())
}

/// 両側が同じ項目を変更した場合の統合。本文まで両側が異なる内容に
/// 変えていたら、remote の本文を派生 id の別項目として返す（第2要素）。
fn merge_modified(
    base: Option<&HistoryItem>,
    local: &HistoryItem,
    remote: &HistoryItem,
    stats: &mut MergeStats,
) -> (HistoryItem, Option<HistoryItem>) {
    let mut merged = normalized(local);
    let remote_norm = normalized(remote);
    let mut conflict = false;

    // 本文: 三方で比べ、両側が違う内容に変えたら local を正として
    // remote を別項目に退避する。
    let mut recovered = None;
    match base {
        Some(base) => {
            let base_norm = normalized(base);
            if content_of(local) == content_of(&base_norm) {
                set_content(&mut merged, &remote_norm);
            } else if content_of(remote) == content_of(&base_norm)
                || content_of(local) == content_of(remote)
            {
                // local の本文を維持
            } else {
                conflict = true;
                recovered = Some(recovered_copy(&remote_norm));
            }
            let (pinned, c) = merge_field(&base_norm.pinned, &merged.pinned, &remote_norm.pinned);
            merged.pinned = pinned;
            conflict |= c;
            let (group, c) = merge_field(
                &opt_field(&base_norm.group),
                &opt_field(&merged.group),
                &opt_field(&remote_norm.group),
            );
            merged.group = group;
            conflict |= c;
            let (note, c) = merge_field(
                &opt_field(&base_norm.note),
                &opt_field(&merged.note),
                &opt_field(&remote_norm.note),
            );
            merged.note = note;
            conflict |= c;
            // 使用回数は増加分を合算する（両側で使われた分を失わない）。
            let delta_local = merged.use_count as i64 - base_norm.use_count as i64;
            let delta_remote = remote_norm.use_count as i64 - base_norm.use_count as i64;
            merged.use_count = (base_norm.use_count as i64 + delta_local + delta_remote)
                .clamp(1, u32::MAX as i64) as u32;
        }
        None => {
            // base が無い（両側が同じ id で追加した）: 本文が違えば
            // remote を別項目に退避し、属性は失わない側へ寄せる。
            if content_of(local) != content_of(remote) {
                conflict = true;
                recovered = Some(recovered_copy(&remote_norm));
            }
            merged.pinned = merged.pinned || remote_norm.pinned;
            if opt_field(&merged.group).is_none() {
                merged.group = opt_field(&remote_norm.group);
            } else if opt_field(&merged.group) != opt_field(&remote_norm.group)
                && opt_field(&remote_norm.group).is_some()
            {
                conflict = true;
            }
            if opt_field(&merged.note).is_none() {
                merged.note = opt_field(&remote_norm.note);
            } else if opt_field(&merged.note) != opt_field(&remote_norm.note)
                && opt_field(&remote_norm.note).is_some()
            {
                conflict = true;
            }
            merged.use_count = merged.use_count.max(remote_norm.use_count).max(1);
        }
    }
    merged.copied_at = merged.copied_at.max(remote_norm.copied_at);
    if conflict {
        stats.conflicts.push(local.id.clone());
    }
    if recovered.is_some() {
        stats.recovered_copies += 1;
    }
    (merged, recovered)
}

/// 本文競合で退避する remote 側の項目。派生 id は内容から決まるため、
/// 同じ競合を再マージしても増殖しない。
fn recovered_copy(remote: &HistoryItem) -> HistoryItem {
    let mut copy = remote.clone();
    let seed = format!(
        "{}\u{0}{}",
        remote.text,
        remote.image_data_url.as_deref().unwrap_or("")
    );
    let base_id = if remote.id.is_empty() {
        "recovered".to_string()
    } else {
        remote.id.clone()
    };
    copy.id = format!("{base_id}~{}", &hash_hex(seed.as_bytes())[..8]);
    copy
}

/// base（前回同期時点）・local（自分の現在）・remote（ファイルの現在）
/// の三方マージ。方針はモジュール冒頭の「競合方針」参照。
///
/// GUI の外部変更取り込みと、保存時の競合解決（[`save_history_merged`]）
/// の両方で使う。どちらが local かで競合時の優先が決まるため、GUI は
/// 自分を local、CLI の保存時も自分（コマンド結果）を local にする。
pub fn merge_histories(
    base: &[HistoryItem],
    local: &[HistoryItem],
    remote: &[HistoryItem],
) -> MergeOutcome {
    let base_i = index(base);
    let local_i = index(local);
    let remote_i = index(remote);
    let mut stats = MergeStats::default();

    // キーごとの存否・内容の決定。並び順は後段で付ける。
    let mut result: HashMap<String, HistoryItem> = HashMap::new();
    // 本文競合で退避した項目（本体キーの直後へ置く）。
    let mut recovered_after: HashMap<String, Vec<HistoryItem>> = HashMap::new();

    let mut keys: Vec<&String> = Vec::new();
    let mut seen: HashSet<&String> = HashSet::new();
    for key in local_i.order.iter().chain(remote_i.order.iter()).chain(base_i.order.iter()) {
        if seen.insert(key) {
            keys.push(key);
        }
    }

    for key in keys {
        let b = base_i.map.get(key).copied();
        let l = local_i.map.get(key).copied();
        let r = remote_i.map.get(key).copied();
        match (b, l, r) {
            (Some(b), Some(l), Some(r)) => {
                if equivalent(l, b) {
                    if !equivalent(r, b) {
                        stats.updated_from_remote += 1;
                    }
                    result.insert(key.clone(), normalized(r));
                } else if equivalent(r, b) || equivalent(l, r) {
                    result.insert(key.clone(), normalized(l));
                } else {
                    let (merged, recovered) =
                        merge_modified(Some(b), l, r, &mut stats);
                    if !equivalent(&merged, l) {
                        stats.updated_from_remote += 1;
                    }
                    result.insert(key.clone(), merged);
                    if let Some(copy) = recovered {
                        recovered_after.entry(key.clone()).or_default().push(copy);
                    }
                }
            }
            (Some(b), Some(l), None) => {
                // remote で削除された。local で変更していなければ消す。
                if equivalent(l, b) {
                    stats.deleted_by_remote += 1;
                } else {
                    stats.conflicts.push(l.id.clone());
                    result.insert(key.clone(), normalized(l));
                }
            }
            (Some(b), None, Some(r)) => {
                // local で削除した。remote で変更されていれば残す。
                if !equivalent(r, b) {
                    stats.conflicts.push(r.id.clone());
                    stats.updated_from_remote += 1;
                    result.insert(key.clone(), normalized(r));
                }
            }
            (None, Some(l), Some(r)) => {
                if equivalent(l, r) {
                    result.insert(key.clone(), normalized(l));
                } else {
                    let (merged, recovered) =
                        merge_modified(None, l, r, &mut stats);
                    result.insert(key.clone(), merged);
                    if let Some(copy) = recovered {
                        recovered_after.entry(key.clone()).or_default().push(copy);
                    }
                }
            }
            (None, Some(l), None) => {
                stats.kept_local_only += 1;
                result.insert(key.clone(), normalized(l));
            }
            (None, None, Some(r)) => {
                stats.added_from_remote += 1;
                result.insert(key.clone(), normalized(r));
            }
            (Some(_), None, None) | (None, None, None) => {}
        }
    }

    // 並び順: 片側だけが並び替えたらその側、両側なら local を主にする。
    let order_of = |indexed: &Indexed| -> Vec<String> {
        indexed
            .order
            .iter()
            .filter(|key| result.contains_key(*key) && base_i.map.contains_key(*key))
            .cloned()
            .collect()
    };
    let base_order = order_of(&base_i);
    let local_reordered = order_of(&local_i) != base_order;
    let remote_reordered = order_of(&remote_i) != base_order;
    let (primary, secondary) = if remote_reordered && !local_reordered {
        (&remote_i, &local_i)
    } else {
        (&local_i, &remote_i)
    };

    // secondary にしか無いキーは、secondary での直前の primary キーの
    // 後ろへ差し込む（無ければ先頭）。同じ錨のものは出現順を保つ。
    let primary_keys: HashSet<&String> = primary
        .order
        .iter()
        .filter(|key| result.contains_key(*key))
        .collect();
    let mut insert_after: HashMap<Option<String>, Vec<String>> = HashMap::new();
    let mut anchor: Option<String> = None;
    for key in &secondary.order {
        if primary_keys.contains(key) {
            anchor = Some(key.clone());
        } else if result.contains_key(key) {
            insert_after.entry(anchor.clone()).or_default().push(key.clone());
        }
    }

    let mut items: Vec<HistoryItem> = Vec::new();
    let mut emitted: HashSet<String> = HashSet::new();
    let emit = |key: &str,
                    items: &mut Vec<HistoryItem>,
                    emitted: &mut HashSet<String>| {
        if !emitted.insert(key.to_string()) {
            return;
        }
        if let Some(item) = result.get(key) {
            items.push(item.clone());
        }
        if let Some(copies) = recovered_after.get(key) {
            for copy in copies {
                // 派生 id が既にある（前回の競合で取り込み済み）なら増やさない。
                if !items.iter().any(|i| i.id == copy.id) {
                    items.push(copy.clone());
                }
            }
        }
    };
    if let Some(head) = insert_after.get(&None) {
        for key in head.clone() {
            emit(&key, &mut items, &mut emitted);
        }
    }
    for key in &primary.order {
        if !result.contains_key(key) {
            continue;
        }
        emit(key, &mut items, &mut emitted);
        if let Some(followers) = insert_after.get(&Some(key.clone())) {
            for follower in followers.clone() {
                emit(&follower, &mut items, &mut emitted);
            }
        }
    }
    // 念のため未出力分（通常は無い）を末尾へ。
    for key in &secondary.order {
        if result.contains_key(key) {
            emit(key, &mut items, &mut emitted);
        }
    }

    // 重複 id の余り（extras）: 既存と同一内容でなければ末尾に残す。
    // base の extras は削除判定に使えないため対象外。
    for extra in local_i.extras.iter().chain(remote_i.extras.iter()) {
        let extra = normalized(extra);
        if !items.iter().any(|i| equivalent(i, &extra)) {
            items.push(extra);
        }
    }

    let before_trim = items.len();
    let items = trim_to_limit(items);
    stats.trimmed = before_trim - items.len();
    MergeOutcome { items, stats }
}

// ---------------------------------------------------------------------------
// 読込・保存の同期ラッパー
// ---------------------------------------------------------------------------

/// [`load_history_synced`] の結果。`items` を base として保持し、
/// `stamp`/`notice` を watcher の基準と保存時の競合確認に使う。
#[derive(Clone, Debug)]
pub struct SyncedLoad {
    pub items: Vec<HistoryItem>,
    pub source: storage::LoadSource,
    pub stamp: Option<FileStamp>,
    pub notice: Option<SyncNotice>,
}

/// 履歴を読み、読んだ内容と対応するスタンプ・通知を一緒に返す。
/// 読込の最中に外部が書き換えた場合は読み直す（最大3回）。それでも
/// 安定しない場合は、古い側のスタンプを返して次の `poll` で
/// 変更として検知させる（取りこぼし防止）。
pub fn load_history_synced(
    history_path: &Path,
    mut protect: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
    mut unprotect: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<SyncedLoad, String> {
    let mut last: Option<SyncedLoad> = None;
    for _ in 0..3 {
        let before = stamp_file(history_path).ok().flatten();
        let outcome =
            storage::load_history_with(history_path, None, &mut protect, &mut unprotect)?;
        let after = stamp_file(history_path).ok().flatten();
        let notice = read_notice(history_path);
        let stable = !stamp_changed(before.as_ref(), after.as_ref());
        last = Some(SyncedLoad {
            items: outcome.items,
            source: outcome.source,
            // 不安定なまま終わる場合は before を基準にし、poll に拾わせる。
            stamp: if stable { after } else { before },
            notice,
        });
        if stable {
            break;
        }
    }
    Ok(last.expect("ループは最低1回回る"))
}

/// [`save_history_merged`] の結果。
#[derive(Clone, Debug)]
pub struct MergedSaveOutcome {
    /// 実際にファイルへ書かれた項目列（容量ガードで落ちた分を除く）。
    /// 次回の base として保持する。
    pub items: Vec<HistoryItem>,
    /// 容量ガードで保存対象から外れた項目（`storage::SaveResult` と同じ）。
    pub dropped: Vec<HistoryItem>,
    /// 保存直前に外部変更があり、マージしてから書いたか。
    pub external_merged: bool,
    /// マージ時の内訳（外部変更が無ければ `None`）。
    pub merge_stats: Option<MergeStats>,
    /// 保存直後の履歴ファイルのスタンプ（ハッシュ付き）。
    pub stamp: Option<FileStamp>,
    /// 書いたサイドカー通知。通知に失敗しても保存自体は成功として
    /// 扱い、`notice_error` に理由を入れる（検知はスタンプでも効く）。
    pub notice: Option<SyncNotice>,
    pub notice_error: Option<String>,
}

/// 競合を潰してから保存する書き込み口。GUI・CLI の保存はここを通す。
///
/// - `base`: 前回同期時点の項目列、`base_stamp`: その時点のスタンプ。
/// - `local`: 今回書きたい項目列（自分の現在の状態）。
/// - ロックの中で現在のファイルを確認し、`base_stamp` から変わって
///   いれば remote を読んで [`merge_histories`] してから書く。
///   変わっていなければそのまま書く。
/// - 保存後に世代番号サイドカーを進める。
///
/// ロックが取れない場合はエラーを返し、何も書かない。呼び出し側は
/// 未保存状態を保ったまま後で再試行すること。
pub fn save_history_merged(
    history_path: &Path,
    base: &[HistoryItem],
    base_stamp: Option<&FileStamp>,
    local: &[HistoryItem],
    writer: &str,
    mut protect: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
    mut unprotect: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<MergedSaveOutcome, String> {
    let _lock = acquire_history_lock(history_path, LOCK_TIMEOUT)?;

    let current_stamp = stamp_file(history_path).ok().flatten();
    let external_changed = stamp_changed(base_stamp, current_stamp.as_ref());

    let (to_save, merge_stats) = if external_changed {
        // ファイルが消えている場合も load は空を返す（全削除として扱う）。
        let remote = storage::load_history_with(
            history_path,
            None,
            &mut protect,
            &mut unprotect,
        )?
        .items;
        let merged = merge_histories(base, local, &remote);
        (merged.items, Some(merged.stats))
    } else {
        (local.to_vec(), None)
    };

    let save_result =
        storage::save_history_with(history_path, &to_save, &mut protect)?;

    // base として保持すべきは「実際に書かれた分」。容量ガードで落ちた
    // 項目を除く（同一項目が複数ある場合は1件ずつ対応付ける）。
    let mut items = to_save;
    for dropped in &save_result.dropped {
        if let Some(pos) = items.iter().position(|item| item == dropped) {
            items.remove(pos);
        }
    }

    let stamp = stamp_file_hashed(history_path).ok().flatten();
    let (notice, notice_error) = match bump_notice(history_path, writer, stamp.as_ref()) {
        Ok(notice) => (Some(notice), None),
        Err(error) => (None, Some(error.to_string())),
    };

    Ok(MergedSaveOutcome {
        items,
        dropped: save_result.dropped,
        external_merged: external_changed,
        merge_stats,
        stamp,
        notice,
        notice_error,
    })
}


// ---------------------------------------------------------------------------
// 既定パス向けの簡易API（GUI配線用）
// ---------------------------------------------------------------------------

/// 既定の履歴ファイル（`storage::history_file_path`）の変化検知用
/// スタンプ。`(長さ, 更新時刻と世代番号のハッシュ)` で、等値比較だけに
/// 使う。ファイルが無ければ `None`。世代番号を含むため、通知する
/// 書き手（CLI等）の保存は同一長・同一時刻でも検知できる。
/// 自分の保存後は取り直して基準を更新すること。
pub fn history_stamp() -> Option<(u64, u64)> {
    let path = storage::history_file_path().ok()?;
    let stamp = stamp_file(&path).ok().flatten()?;
    let notice = read_notice(&path);
    let mut seed = Vec::new();
    seed.extend_from_slice(&stamp.modified_nanos.unwrap_or(0).to_le_bytes());
    seed.extend_from_slice(&notice.as_ref().map(|n| n.generation).unwrap_or(0).to_le_bytes());
    seed.extend_from_slice(&notice.as_ref().map(|n| n.writer_pid).unwrap_or(0).to_le_bytes());
    Some((stamp.len, fnv1a64(&seed)))
}

/// 既定の履歴ファイルを保存した直後に世代番号を進める（GUI用）。
/// CLI は書き手を正しく記録するため [`notify_history_changed_as`] か
/// [`save_history_merged`] を使うこと。失敗しても保存自体は済んでいる
/// 前提で、ここでは黙って諦める（検知はスタンプでも効く）。
pub fn notify_history_changed() {
    let _ = notify_history_changed_as(WRITER_GUI);
}

/// [`notify_history_changed`] の書き手指定版。
pub fn notify_history_changed_as(writer: &str) -> Result<SyncNotice, String> {
    let path = storage::history_file_path()?;
    let stamp = stamp_file_hashed(&path).ok().flatten();
    bump_notice(&path, writer, stamp.as_ref()).map_err(|e| e.to_string())
}

/// base を持たない簡易マージ（GUI配線用）。存在と並び順は remote
/// （ファイル側）を正とし、CLI の追加・削除をそのまま反映する。
/// 両方にある項目は新しい方（`copied_at`、次に `use_count`）の内容を
/// 採り、`use_count` は大きい方を残す。
///
/// 制約: local にだけある項目（未保存の GUI 追加）は「remote で削除
/// された」と区別できないため落とす。呼び出し側は未保存変更がある
/// 間は呼ばないこと（`history_dirty` ガード等）。base を保持できる
/// なら、削除と追加を正しく区別できる [`merge_histories`] が推奨。
pub fn merge_external(
    current: Vec<HistoryItem>,
    remote: Vec<HistoryItem>,
) -> Vec<HistoryItem> {
    let current_by_id: HashMap<&str, &HistoryItem> = current
        .iter()
        .filter(|item| !item.id.is_empty())
        .map(|item| (item.id.as_str(), item))
        .collect();
    remote
        .into_iter()
        .map(|remote_item| {
            let Some(local_item) = current_by_id.get(remote_item.id.as_str()) else {
                return remote_item;
            };
            let local_newer = local_item.copied_at > remote_item.copied_at
                || (local_item.copied_at == remote_item.copied_at
                    && local_item.use_count > remote_item.use_count);
            let mut merged = if local_newer {
                (*local_item).clone()
            } else {
                remote_item.clone()
            };
            merged.use_count = local_item.use_count.max(remote_item.use_count);
            merged.copied_at = local_item.copied_at.max(remote_item.copied_at);
            merged
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn item(id: &str, text: &str) -> HistoryItem {
        HistoryItem::new_text(id, text, 1000)
    }

    fn ids(items: &[HistoryItem]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    fn temp_history_path(name: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir()
            .join(format!("pita-sync-test-{}-{n}", std::process::id()))
            .join(name)
    }

    fn identity(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok(bytes.to_vec())
    }

    #[test]
    fn fnv1a64_matches_known_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn new_storage_id_is_unique_and_carries_pid() {
        let a = new_storage_id(1700);
        let b = new_storage_id(1700);
        assert_ne!(a, b);
        assert!(a.starts_with(&format!("1700-{}-", std::process::id())));
    }

    #[test]
    fn stamp_differs_by_len_hash_and_mtime() {
        let base = FileStamp { len: 10, modified_nanos: Some(100), hash: None };
        assert!(!base.differs_from(&base.clone()));
        assert!(base.differs_from(&FileStamp { len: 11, ..base.clone() }));
        assert!(base.differs_from(&FileStamp {
            modified_nanos: Some(101),
            ..base.clone()
        }));
        // 両方にハッシュがあれば時刻が違っても内容で判定する
        let hashed = FileStamp { hash: Some(42), ..base.clone() };
        assert!(!hashed.differs_from(&FileStamp {
            modified_nanos: Some(999),
            ..hashed.clone()
        }));
        assert!(hashed.differs_from(&FileStamp { hash: Some(43), ..hashed.clone() }));
        // 出現・消失は変更
        assert!(stamp_changed(None, Some(&base)));
        assert!(stamp_changed(Some(&base), None));
        assert!(!stamp_changed(None, None));
    }

    #[test]
    fn notice_roundtrip_and_generation_increments() {
        let path = temp_history_path("history.dpapi");
        assert_eq!(
            sync_file_path(&path).file_name().unwrap(),
            "history.dpapi.sync.json"
        );
        assert!(read_notice(&path).is_none());

        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"encrypted").unwrap();
        let stamp = stamp_file_hashed(&path).unwrap().unwrap();
        let first = bump_notice(&path, WRITER_CLI, Some(&stamp)).unwrap();
        assert_eq!(first.generation, 1);
        assert_eq!(first.writer, WRITER_CLI);
        assert!(first.matches_stamp(&stamp));
        assert_eq!(read_notice(&path), Some(first));

        let second = bump_notice(&path, WRITER_GUI, Some(&stamp)).unwrap();
        assert_eq!(second.generation, 2);

        // 壊れたサイドカーは None（同期を止めない）
        std::fs::write(sync_file_path(&path), "not json").unwrap();
        assert!(read_notice(&path).is_none());
        // 壊れた状態からの bump は世代1から再開する
        assert_eq!(bump_notice(&path, WRITER_GUI, None).unwrap().generation, 1);
    }

    #[test]
    fn watcher_detects_external_and_ignores_own_write() {
        let path = temp_history_path("history.dpapi");
        let initial = vec![item("a", "最初")];
        storage::save_history_with(&path, &initial, identity).unwrap();
        let loaded = load_history_synced(&path, identity, identity).unwrap();
        let mut watcher = HistoryWatcher::from_baseline(
            path.clone(),
            WRITER_GUI,
            loaded.stamp.clone(),
            loaded.notice.clone(),
        );
        assert_eq!(watcher.poll(), PollOutcome::Unchanged);

        // 自分の保存（保存スレッド相当）: 通知が進んでも外部変更にしない
        let own = save_history_merged(
            &path,
            &loaded.items,
            loaded.stamp.as_ref(),
            &[item("b", "自分の追加"), item("a", "最初")],
            WRITER_GUI,
            identity,
            identity,
        )
        .unwrap();
        assert!(!own.external_merged);
        assert_eq!(watcher.poll(), PollOutcome::Unchanged);
        // 基準が自分の保存後へ進んでいる
        assert_eq!(watcher.baseline_notice(), own.notice.as_ref());

        // CLI の保存: 検知し、accept するまで繰り返し Changed になる
        let cli_items = vec![item("c", "CLIの追加"), item("b", "自分の追加"), item("a", "最初")];
        storage::save_history_with(&path, &cli_items, identity).unwrap();
        let cli_stamp = stamp_file_hashed(&path).unwrap();
        bump_notice(&path, WRITER_CLI, cli_stamp.as_ref()).unwrap();
        let PollOutcome::Changed(change) = watcher.poll() else {
            panic!("CLIの変更を検知すべき");
        };
        assert_eq!(change.notice.as_ref().unwrap().writer, WRITER_CLI);
        assert!(matches!(watcher.poll(), PollOutcome::Changed(_)));
        watcher.accept(change.stamp, change.notice);
        assert_eq!(watcher.poll(), PollOutcome::Unchanged);

        // 通知しない書き手（旧Tauri版相当）: スタンプだけで検知する
        storage::save_history_with(&path, &[item("d", "通知なしの変更です")], identity)
            .unwrap();
        assert!(matches!(watcher.poll(), PollOutcome::Changed(_)));
    }

    #[test]
    fn watcher_detects_tamper_after_own_notice() {
        let path = temp_history_path("history.dpapi");
        storage::save_history_with(&path, &[item("a", "最初")], identity).unwrap();
        let loaded = load_history_synced(&path, identity, identity).unwrap();
        let mut watcher = HistoryWatcher::from_baseline(
            path.clone(),
            WRITER_GUI,
            loaded.stamp.clone(),
            loaded.notice.clone(),
        );
        save_history_merged(
            &path,
            &loaded.items,
            loaded.stamp.as_ref(),
            &[item("b", "自分の追加"), item("a", "最初")],
            WRITER_GUI,
            identity,
            identity,
        )
        .unwrap();
        // 自分の通知の後に、通知なしで書き換えられたら外部変更として拾う
        storage::save_history_with(&path, &[item("x", "横からの書き換え")], identity)
            .unwrap();
        assert!(matches!(watcher.poll(), PollOutcome::Changed(_)));
    }

    #[test]
    fn merge_takes_remote_add_delete_and_update() {
        let base = vec![item("a", "A"), item("b", "B"), item("c", "C")];
        let local = base.clone();
        let mut updated_a = item("a", "A");
        updated_a.pinned = true;
        let remote = vec![item("x", "CLI追加"), updated_a, item("c", "C")];
        let outcome = merge_histories(&base, &local, &remote);
        assert_eq!(ids(&outcome.items), ["x", "a", "c"]);
        assert!(outcome.items[1].pinned);
        assert_eq!(outcome.stats.added_from_remote, 1);
        assert_eq!(outcome.stats.deleted_by_remote, 1);
        assert_eq!(outcome.stats.updated_from_remote, 1);
        assert!(outcome.stats.conflicts.is_empty());
    }

    #[test]
    fn merge_keeps_local_add_and_delete() {
        let base = vec![item("a", "A"), item("b", "B")];
        let local = vec![item("n", "GUI追加"), item("a", "A")];
        let remote = base.clone();
        let outcome = merge_histories(&base, &local, &remote);
        assert_eq!(ids(&outcome.items), ["n", "a"]);
        assert_eq!(outcome.stats.kept_local_only, 1);
    }

    #[test]
    fn merge_delete_vs_modify_keeps_modified() {
        let base = vec![item("a", "A"), item("b", "B")];
        // remote が a を消し、local が a を変更（再コピー）した
        let mut recopied = item("a", "A");
        recopied.copied_at = 2000;
        recopied.use_count = 2;
        let outcome = merge_histories(&base, &[recopied, item("b", "B")], &[item("b", "B")]);
        assert_eq!(ids(&outcome.items), ["a", "b"]);
        assert_eq!(outcome.stats.conflicts, ["a"]);
        assert_eq!(outcome.stats.deleted_by_remote, 0);

        // 逆向き: local が消し、remote がピン留めした
        let mut pinned = item("a", "A");
        pinned.pinned = true;
        let outcome = merge_histories(&base, &[item("b", "B")], &[pinned, item("b", "B")]);
        assert_eq!(ids(&outcome.items), ["a", "b"]);
        assert_eq!(outcome.stats.conflicts, ["a"]);
    }

    #[test]
    fn merge_field_level_combines_both_sides() {
        let mut base_item = item("a", "A");
        base_item.use_count = 5;
        base_item.group = Some("連絡".into());
        let mut local_item = base_item.clone();
        local_item.use_count = 7; // GUIで2回使った
        local_item.copied_at = 3000;
        let mut remote_item = base_item.clone();
        remote_item.use_count = 6; // CLIで1回使った
        remote_item.pinned = true;
        remote_item.note = Some("朝の挨拶".into());
        let outcome = merge_histories(&[base_item], &[local_item], &[remote_item]);
        let merged = &outcome.items[0];
        assert_eq!(merged.use_count, 8, "増加分を合算する");
        assert_eq!(merged.copied_at, 3000);
        assert!(merged.pinned);
        assert_eq!(merged.group.as_deref(), Some("連絡"));
        assert_eq!(merged.note.as_deref(), Some("朝の挨拶"));
        assert!(outcome.stats.conflicts.is_empty());
    }

    #[test]
    fn merge_group_conflict_prefers_local_and_reports() {
        let mut base_item = item("a", "A");
        base_item.group = Some("元".into());
        let mut local_item = base_item.clone();
        local_item.group = Some("GUI側".into());
        let mut remote_item = base_item.clone();
        remote_item.group = Some("CLI側".into());
        let outcome = merge_histories(&[base_item], &[local_item], &[remote_item]);
        assert_eq!(outcome.items[0].group.as_deref(), Some("GUI側"));
        assert_eq!(outcome.stats.conflicts, ["a"]);
    }

    #[test]
    fn merge_text_conflict_keeps_both() {
        let base = vec![item("a", "元の本文")];
        let local = vec![item("a", "GUIで編集")];
        let remote = vec![item("a", "CLIで編集")];
        let outcome = merge_histories(&base, &local, &remote);
        assert_eq!(outcome.items.len(), 2);
        assert_eq!(outcome.items[0].id, "a");
        assert_eq!(outcome.items[0].text, "GUIで編集");
        assert!(outcome.items[1].id.starts_with("a~"));
        assert_eq!(outcome.items[1].text, "CLIで編集");
        assert_eq!(outcome.stats.conflicts, ["a"]);
        assert_eq!(outcome.stats.recovered_copies, 1);
        // 同じ入力で再マージしても派生 id は同じ（増殖しない）
        let again = merge_histories(&base, &local, &remote);
        assert_eq!(ids(&again.items), ids(&outcome.items));
    }

    #[test]
    fn merge_both_added_same_id_keeps_both_texts() {
        // id 衝突（同じミリ秒に GUI と CLI が発行）でも本文を失わない
        let outcome = merge_histories(
            &[],
            &[item("1700-1", "GUIの本文")],
            &[item("1700-1", "CLIの本文")],
        );
        assert_eq!(outcome.items.len(), 2);
        let texts: Vec<&str> = outcome.items.iter().map(|i| i.text.as_str()).collect();
        assert!(texts.contains(&"GUIの本文"));
        assert!(texts.contains(&"CLIの本文"));
    }

    #[test]
    fn merge_order_follows_the_side_that_reordered() {
        let base = vec![item("a", "A"), item("b", "B"), item("c", "C")];
        // remote だけ並び替え（CLIで b を再追加して先頭へ等）
        let remote = vec![item("b", "B"), item("a", "A"), item("c", "C")];
        let outcome = merge_histories(&base, &base, &remote);
        assert_eq!(ids(&outcome.items), ["b", "a", "c"]);

        // 両側が並び替えたら local の順序を保ち、remote 追加は
        // remote での位置関係で差し込む
        let local = vec![item("c", "C"), item("b", "B"), item("a", "A")];
        let remote = vec![item("b", "B"), item("a", "A"), item("x", "X"), item("c", "C")];
        let outcome = merge_histories(&base, &local, &remote);
        assert_eq!(ids(&outcome.items), ["c", "b", "a", "x"]);

        // remote 追加の差し込み位置（先頭・途中）
        let base = vec![item("a", "A"), item("b", "B")];
        let remote = vec![item("x", "X"), item("a", "A"), item("y", "Y"), item("b", "B")];
        let outcome = merge_histories(&base, &base, &remote);
        assert_eq!(ids(&outcome.items), ["x", "a", "y", "b"]);
    }

    #[test]
    fn merge_empty_group_string_is_not_a_change() {
        // GUI の model は group="" で持ち、保存で None に倒れる。
        // その差だけで「local が変更した」と誤認しない。
        let base = vec![item("a", "A")];
        let mut local_item = item("a", "A");
        local_item.group = Some(String::new());
        let remote: Vec<HistoryItem> = vec![]; // CLI が削除した
        let outcome = merge_histories(&base, &[local_item], &remote);
        assert!(outcome.items.is_empty());
        assert_eq!(outcome.stats.deleted_by_remote, 1);
    }

    #[test]
    fn merge_empty_id_and_duplicate_id_items_survive() {
        let base = vec![item("", "空id")];
        let remote = vec![item("", "空id"), item("", "空idの追加")];
        let outcome = merge_histories(&base, &base, &remote);
        assert_eq!(outcome.items.len(), 2);
        assert_eq!(outcome.stats.added_from_remote, 1);

        // 同じ id が2件ある壊れたデータでも、余りを落とさない
        let base = vec![item("a", "1件目")];
        let local = vec![item("a", "1件目"), item("a", "2件目")];
        let outcome = merge_histories(&base, &local, &base);
        assert_eq!(outcome.items.len(), 2);
    }

    #[test]
    fn merge_applies_history_limit() {
        // 画像は20件まで（core の上限）。マージ結果にも効く。
        let local: Vec<HistoryItem> = (0..21)
            .map(|i| HistoryItem {
                kind: crate::core::history::ItemKind::Image,
                image_data_url: Some(format!("data:image/png;base64,{i}")),
                ..item(&format!("img{i}"), "")
            })
            .collect();
        let outcome = merge_histories(&[], &local, &[]);
        assert_eq!(outcome.items.len(), 20);
        assert_eq!(outcome.stats.trimmed, 1);
    }

    #[test]
    fn save_merged_merges_external_change_instead_of_overwriting() {
        let path = temp_history_path("history.dpapi");
        storage::save_history_with(&path, &[item("a", "A")], identity).unwrap();
        let loaded = load_history_synced(&path, identity, identity).unwrap();

        // 読み込んだ後に CLI が追加・保存した
        storage::save_history_with(&path, &[item("x", "CLI追加"), item("a", "A")], identity)
            .unwrap();
        let cli_stamp = stamp_file_hashed(&path).unwrap();
        bump_notice(&path, WRITER_CLI, cli_stamp.as_ref()).unwrap();

        // GUI は古い base のまま自分の追加を保存しようとする
        let outcome = save_history_merged(
            &path,
            &loaded.items,
            loaded.stamp.as_ref(),
            &[item("b", "GUI追加"), item("a", "A")],
            WRITER_GUI,
            identity,
            identity,
        )
        .unwrap();
        assert!(outcome.external_merged);
        let saved_ids = ids(&outcome.items);
        assert!(saved_ids.contains(&"x"), "CLIの追加を上書きしない: {saved_ids:?}");
        assert!(saved_ids.contains(&"b"));
        assert!(saved_ids.contains(&"a"));
        // 通知は GUI の保存として世代が進んでいる
        let notice = outcome.notice.unwrap();
        assert_eq!(notice.writer, WRITER_GUI);
        assert_eq!(notice.generation, 2);
        // ファイルの中身も outcome と一致する
        let reread = load_history_synced(&path, identity, identity).unwrap();
        assert_eq!(ids(&reread.items), saved_ids);
        assert_eq!(reread.notice, Some(notice));
    }

    #[test]
    fn save_merged_without_external_change_writes_local_as_is() {
        let path = temp_history_path("history.dpapi");
        let first = save_history_merged(
            &path,
            &[],
            None,
            &[item("a", "A")],
            WRITER_CLI,
            identity,
            identity,
        )
        .unwrap();
        assert!(!first.external_merged);
        assert_eq!(first.notice.as_ref().unwrap().generation, 1);

        let second = save_history_merged(
            &path,
            &first.items,
            first.stamp.as_ref(),
            &[item("b", "B"), item("a", "A")],
            WRITER_CLI,
            identity,
            identity,
        )
        .unwrap();
        assert!(!second.external_merged);
        assert_eq!(ids(&second.items), ["b", "a"]);
        assert_eq!(second.notice.as_ref().unwrap().generation, 2);
    }

    #[test]
    fn save_merged_treats_deleted_file_as_external_delete() {
        let path = temp_history_path("history.dpapi");
        storage::save_history_with(&path, &[item("a", "A"), item("b", "B")], identity)
            .unwrap();
        let loaded = load_history_synced(&path, identity, identity).unwrap();
        std::fs::remove_file(&path).unwrap();
        // GUI 側で a を変更していた場合は残り、未変更の b は消えたまま
        let mut changed_a = item("a", "A");
        changed_a.pinned = true;
        let outcome = save_history_merged(
            &path,
            &loaded.items,
            loaded.stamp.as_ref(),
            &[changed_a, item("b", "B")],
            WRITER_GUI,
            identity,
            identity,
        )
        .unwrap();
        assert!(outcome.external_merged);
        assert_eq!(ids(&outcome.items), ["a"]);
    }

    #[test]
    fn merge_external_reflects_remote_add_and_delete() {
        let current = vec![item("a", "A"), item("b", "CLIが消した")];
        let remote = vec![item("x", "CLI追加"), item("a", "A")];
        let merged = merge_external(current, remote);
        assert_eq!(ids(&merged), ["x", "a"]);
    }

    #[test]
    fn merge_external_keeps_newer_local_version_and_use_count() {
        let mut local_item = item("a", "A");
        local_item.copied_at = 5000; // GUIで再コピーして先頭へ来た
        local_item.use_count = 3;
        let mut remote_item = item("a", "A");
        remote_item.pinned = true; // CLIで定型文化した（時刻は古い）
        remote_item.use_count = 2;
        let merged = merge_external(vec![local_item], vec![remote_item]);
        assert_eq!(merged[0].copied_at, 5000);
        assert_eq!(merged[0].use_count, 3);
        // 簡易マージの制約: 新しい方の内容を丸ごと採るため
        // remote のピン留めは残らない（三方マージなら残る）
        assert!(!merged[0].pinned);
    }

    #[test]
    fn lock_acquire_and_drop() {
        let path = temp_history_path("history.dpapi");
        let lock = acquire_history_lock(&path, Duration::from_millis(100)).unwrap();
        drop(lock);
        // 解放後は再取得できる
        let _lock = acquire_history_lock(&path, Duration::from_millis(100)).unwrap();
    }
}

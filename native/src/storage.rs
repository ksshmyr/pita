//! 履歴の保存 (Tauri 版 `src/lib/storage.ts` + `src-tauri/src/lib.rs` の DPAPI 部を移植)。
//!
//! 方針は現行と同一:
//! - Windows では DPAPI (CryptProtectData、現在の Windows ユーザーに紐づく暗号化。
//!   追加エントロピー `pita-history-v1` も現行と同一) で暗号化したバイナリを
//!   `%APPDATA%\com.ksshmyr.pita\history.dpapi` へ置く。現行 Tauri 版と
//!   同じ場所・同じ形式なので、移行時にそのまま引き継げる。
//! - 書き込みは一時ファイル + rename の原子置換 (現行 `atomic_write` と同一)。
//! - 容量ガード: 1 件上限を超える項目と、平文予算 (64MiB) に収まらない
//!   古い非ピン留め項目 (画像→テキストの順) は保存対象から外し、
//!   [`SaveResult::dropped`] で呼び出し側へ知らせる。保存自体が失敗したときも
//!   同じ順序で落として再試行する (現行 `writeWithRetry`)。
//! - 旧 localStorage 形式 (平文 JSON 配列 / `{v:2,enc:"dpapi",data:base64}` の
//!   envelope) は [`parse_legacy_history`] が読み取り口。ネイティブ版からは
//!   WebView2 の localStorage (LevelDB) を直接読めないため、旧キーの値文字列を
//!   呼び出し側が渡す形にし、移行 (ファイルへ書く→読み戻して件数と id 列が
//!   一致→旧キー削除可) の判定までを [`load_history_with`] が担う。
//!   旧キーの削除自体は呼び出し側の仕事 ([`LoadOutcome::legacy_can_be_deleted`])。
//!
//! 現行との意図的な差分:
//! - Web 版フォールバック (平文 localStorage) と「ファイル保存失敗時に旧経路へ
//!   退避」は無い。ネイティブ版には退避先の localStorage が無く、平文へ黙って
//!   落とすのは現行も避けているため、失敗はそのままエラーにする。
//! - 項目サイズのキャッシュ (現行はロングタスク回避の WeakMap) は持たない。
//!   Rust では 10,000 件の JSON 化でも数 ms 級で、保存は UI スレッド外で
//!   行う前提。画像 data URL が大きい場合の再直列化が気になれば、
//!   [`drop_oldest_to_fit_with`] に計測関数を差し替えられる。
//! - 型の壊れた項目の扱い: 現行 `parseItems` は `text` が文字列の項目を
//!   そのまま残す (他フィールドが壊れていても)。ここでは既知フィールドの
//!   型が壊れていれば既定値/未設定に倒して残す。未知フィールドは
//!   core の型に無いため落ちる (下記)。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;

/// Tauri 版の app identifier。app_data_dir (`%APPDATA%\com.ksshmyr.pita`) と
/// 同じ場所を使うための定数。変えると既存履歴を引き継げない。
pub const APP_IDENTIFIER: &str = "com.ksshmyr.pita";
pub const HISTORY_FILE_NAME: &str = "history.dpapi";
/// 旧 localStorage のキー名 (移行元の識別用)。
pub const HISTORY_STORAGE_KEY: &str = "pita-history";

/// 1 件上限 (現行 `MAX_TEXT_ITEM_BYTES` / `MAX_IMAGE_ITEM_CHARS` と同一)。
/// テキストは UTF-8 バイト数、画像は PNG data URL の文字数。
/// ピン留めも対象 (保存が失敗し続けるより、落として知らせる)。
pub const MAX_TEXT_ITEM_BYTES: usize = 1024 * 1024;
pub const MAX_IMAGE_ITEM_CHARS: usize = 16 * 1024 * 1024;

/// ファイル保存の平文予算 (現行 `MAX_HISTORY_PLAINTEXT_BYTES` と同一)。
pub const MAX_HISTORY_PLAINTEXT_BYTES: usize = 64 * 1024 * 1024;

/// 履歴 1 件は core の型を使う (JSON 形式は Tauri 版 `HistoryItem` と同一)。
/// 未知フィールドは core 型に無いため再保存で落ちる (現行 TS は素通しするが、
/// 既知フィールドだけが仕様であり、将来フィールド追加時は core 型へ足す)。
pub use crate::core::history::{HistoryItem, ItemKind};

/// 容量ガードの結果。`dropped` は保存対象から外した項目
/// (画面上の履歴には残るため、呼び出し側で知らせる)。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrimResult {
    pub kept: Vec<HistoryItem>,
    pub dropped: Vec<HistoryItem>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveResult {
    /// 容量ガード・再試行で保存対象から外した項目 (現行と同じ順序:
    /// 1 件上限 → 予算超過 → 保存失敗時の再試行)。
    pub dropped: Vec<HistoryItem>,
}

/// 履歴ファイルの読み書きを直列化する (現行 `HISTORY_FILE_LOCK` と同一目的)。
/// 保存が重なったときに一時ファイルを取り合ったり、書きかけを読んだりしない。
static HISTORY_FILE_LOCK: Mutex<()> = Mutex::new(());

fn lock_history_file() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    HISTORY_FILE_LOCK
        .lock()
        .map_err(|_| "履歴ファイルの状態を読めません".to_string())
}

/// `%APPDATA%\com.ksshmyr.pita`。Windows では SHGetKnownFolderPath
/// (FOLDERID_RoamingAppData) で引く (環境変数 APPDATA の改変に引きずられない)。
/// 非 Windows では APPDATA 環境変数に倒す (テスト・開発用)。
pub fn app_data_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        roaming_app_data().map(|dir| dir.join(APP_IDENTIFIER))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("APPDATA")
            .map(|dir| PathBuf::from(dir).join(APP_IDENTIFIER))
            .ok_or_else(|| "APPDATA が設定されていません".to_string())
    }
}

#[cfg(windows)]
fn roaming_app_data() -> Result<PathBuf, String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_RoamingAppData, SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};

    unsafe {
        let pwstr = SHGetKnownFolderPath(&FOLDERID_RoamingAppData, KNOWN_FOLDER_FLAG(0), None)
            .map_err(|e| e.to_string())?;
        let path = pwstr.to_string().map_err(|e| e.to_string());
        CoTaskMemFree(Some(pwstr.0.cast()));
        path.map(PathBuf::from)
    }
}

pub fn history_file_path() -> Result<PathBuf, String> {
    Ok(app_data_dir()?.join(HISTORY_FILE_NAME))
}

/// 一時ファイルへ書いて rename で原子的に置換する (現行 `atomic_write` と同一)。
/// 書き込み途中で落ちても、旧ファイルが壊れた中身に置き換わることはない。
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    // history.dpapi -> history.dpapi.tmp (同じフォルダ内なので rename が原子的に効く)
    let tmp = path.with_extension("dpapi.tmp");
    let write_tmp = || -> Result<(), String> {
        let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        // rename の前にディスクへ寄せる (電源断で空ファイルにならないため)
        file.sync_all().map_err(|e| e.to_string())?;
        Ok(())
    };
    if let Err(error) = write_tmp() {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    std::fs::rename(&tmp, path).map_err(|error| {
        let _ = std::fs::remove_file(&tmp);
        error.to_string()
    })
}

/// ファイルが無い場合だけ `None`。それ以外の失敗 (権限・破損等) は `Err` にして、
/// 「未保存」と誤認して上書きしないようにする (現行 `read_file_if_exists`)。
fn read_file_if_exists(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

/// 既知フィールドの型が壊れている項目を、現行のように捨てずに既定値へ倒す。
/// `text` が文字列でない項目だけは呼び出し側で先に除く。
fn sanitize_item(mut value: Value) -> Option<HistoryItem> {
    let obj = value.as_object_mut()?;
    if !matches!(obj.get("text"), Some(Value::String(_))) {
        return None;
    }
    // 文字列でない id は空に、数値でない copiedAt/useCount は 0 に倒す
    if !matches!(obj.get("id"), Some(Value::String(_))) {
        obj.insert("id".into(), Value::String(String::new()));
    }
    if !matches!(obj.get("copiedAt"), Some(v) if v.as_i64().is_some()) {
        obj.insert("copiedAt".into(), Value::from(0));
    }
    if !matches!(obj.get("useCount"), Some(v) if v.as_u64().is_some_and(|n| n <= u32::MAX as u64)) {
        obj.insert("useCount".into(), Value::from(0));
    }
    // 型の合わない任意フィールドは未設定として落とす
    if !matches!(obj.get("kind").and_then(Value::as_str), Some("text" | "image")) {
        obj.remove("kind");
    }
    for key in ["imageDataUrl", "group", "note"] {
        if matches!(obj.get(key), Some(v) if !v.is_string()) {
            obj.remove(key);
        }
    }
    for key in ["imageWidth", "imageHeight"] {
        if matches!(obj.get(key), Some(v) if v.as_u64().is_none()) {
            obj.remove(key);
        }
    }
    if matches!(obj.get("pinned"), Some(v) if !v.is_boolean()) {
        obj.remove("pinned");
    }
    serde_json::from_value(value).ok()
}

/// 平文 JSON (履歴配列) を読む。配列でなければ例外、`text` の無い項目は捨てる
/// (現行 `parseItems`)。
pub fn parse_items(text: &str) -> Result<Vec<HistoryItem>, String> {
    let parsed: Value =
        serde_json::from_str(text).map_err(|_| "保存済み履歴の形式が不正です".to_string())?;
    parse_items_value(&parsed)
}

pub(crate) fn parse_items_value(parsed: &Value) -> Result<Vec<HistoryItem>, String> {
    let array = parsed
        .as_array()
        .ok_or_else(|| "保存済み履歴の形式が不正です".to_string())?;
    Ok(array
        .iter()
        .filter_map(|item| sanitize_item(item.clone()))
        .collect())
}

/// 項目 1 件の JSON 化サイズ (区切りのカンマ込み)。予算計算の単位。
pub fn item_json_bytes(item: &HistoryItem) -> usize {
    serde_json::to_vec(item).map(|v| v.len() + 1).unwrap_or(0)
}

/// 1 件上限を超える項目を保存対象から外す (現行 `applyPerItemCap`)。
pub fn apply_per_item_cap(items: Vec<HistoryItem>) -> TrimResult {
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for item in items {
        let oversized = if item.is_image() {
            // 現行は data URL の文字数 (UTF-16 コード単位)。data URL は ASCII
            // なのでバイト数と一致する。
            item.image_data_url.as_deref().map_or(0, str::len) > MAX_IMAGE_ITEM_CHARS
        } else {
            item.text.len() > MAX_TEXT_ITEM_BYTES
        };
        if oversized {
            dropped.push(item);
        } else {
            kept.push(item);
        }
    }
    TrimResult { kept, dropped }
}

/// 予算に収まるまで、古い非ピン留め画像→古い非ピン留めテキストの順に落とす
/// (現行 `dropOldestToFit`)。ピン留めは落とさない (予算超過のまま返し、
/// 保存側の成否に委ねる)。履歴は新しい順に並んでいる前提で、末尾が最も古い。
pub fn drop_oldest_to_fit(items: Vec<HistoryItem>, budget: usize) -> TrimResult {
    drop_oldest_to_fit_with(items, budget, item_json_bytes)
}

pub fn drop_oldest_to_fit_with(
    items: Vec<HistoryItem>,
    budget: usize,
    measure_item: impl Fn(&HistoryItem) -> usize,
) -> TrimResult {
    let sizes: Vec<usize> = items.iter().map(&measure_item).collect();
    let mut total = 2 + sizes.iter().sum::<usize>();
    if total <= budget {
        return TrimResult {
            kept: items,
            dropped: Vec::new(),
        };
    }

    let mut drop_order: Vec<usize> = Vec::new();
    for i in (0..items.len()).rev() {
        if !items[i].pinned && items[i].is_image() {
            drop_order.push(i);
        }
    }
    for i in (0..items.len()).rev() {
        if !items[i].pinned && !items[i].is_image() {
            drop_order.push(i);
        }
    }

    let mut drop_indexes = std::collections::HashSet::new();
    for index in drop_order {
        if total <= budget {
            break;
        }
        drop_indexes.insert(index);
        total -= sizes[index];
    }
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        if drop_indexes.contains(&i) {
            dropped.push(item);
        } else {
            kept.push(item);
        }
    }
    TrimResult { kept, dropped }
}

/// 古い非ピン留め画像を最大 `count` 件落とす (現行 `dropOldestImages`)。
fn drop_oldest_images(items: Vec<HistoryItem>, count: usize) -> TrimResult {
    let mut drop_indexes = std::collections::HashSet::new();
    for i in (0..items.len()).rev() {
        if drop_indexes.len() >= count {
            break;
        }
        if !items[i].pinned && items[i].is_image() {
            drop_indexes.insert(i);
        }
    }
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        if drop_indexes.contains(&i) {
            dropped.push(item);
        } else {
            kept.push(item);
        }
    }
    TrimResult { kept, dropped }
}

/// 保存を試し、失敗したら古い非ピン留め画像 (まず 1 件、次に全部) →
/// 古い非ピン留めテキスト (予算を半分ずつ) の順に落として再試行する
/// (現行 `writeWithRetry`)。落とせるものが無くなったら最後のエラーを返す。
fn write_with_retry<E>(
    items: Vec<HistoryItem>,
    mut write: impl FnMut(&[HistoryItem]) -> Result<(), E>,
    measure_item: impl Fn(&HistoryItem) -> usize,
) -> Result<TrimResult, E> {
    let mut kept = items;
    let mut dropped: Vec<HistoryItem> = Vec::new();
    let mut stage = 0usize;
    loop {
        match write(&kept) {
            Ok(()) => return Ok(TrimResult { kept, dropped }),
            Err(error) => {
                let has_non_pinned_image =
                    kept.iter().any(|item| !item.pinned && item.is_image());
                let next = if stage == 0 && has_non_pinned_image {
                    Some(drop_oldest_images(kept, 1))
                } else if stage == 1 && has_non_pinned_image {
                    Some(drop_oldest_images(kept, usize::MAX))
                } else {
                    let total = 2 + kept.iter().map(&measure_item).sum::<usize>();
                    let trimmed = drop_oldest_to_fit_with(kept, total / 2, &measure_item);
                    if trimmed.dropped.is_empty() {
                        None
                    } else {
                        Some(trimmed)
                    }
                };
                stage += 1;
                match next {
                    Some(next) if !next.dropped.is_empty() => {
                        dropped.extend(next.dropped);
                        kept = next.kept;
                    }
                    _ => return Err(error),
                }
            }
        }
    }
}

fn save_inner(
    path: &Path,
    items: &[HistoryItem],
    protect: &mut impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<SaveResult, String> {
    let capped = apply_per_item_cap(items.to_vec());
    let fitted = drop_oldest_to_fit(capped.kept, MAX_HISTORY_PLAINTEXT_BYTES);
    let result = write_with_retry(
        fitted.kept,
        |kept| {
            let plaintext =
                serde_json::to_string(kept).map_err(|e| e.to_string())?;
            let encrypted = protect(plaintext.as_bytes())?;
            atomic_write(path, &encrypted)
        },
        item_json_bytes,
    )?;
    let mut dropped = capped.dropped;
    dropped.extend(fitted.dropped);
    dropped.extend(result.dropped);
    Ok(SaveResult { dropped })
}

/// 履歴を暗号化して保存する。暗号化関数を注入できる形 (テスト・非 Windows 用)。
/// 数十 MB 級になり得るため、呼び出し側は UI スレッド外で呼ぶこと。
pub fn save_history_with(
    path: &Path,
    items: &[HistoryItem],
    mut protect: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<SaveResult, String> {
    let _guard = lock_history_file()?;
    save_inner(path, items, &mut protect)
}

/// 履歴を DPAPI 暗号化して `history.dpapi` へ保存する (主経路)。
pub fn save_history(items: &[HistoryItem]) -> Result<SaveResult, String> {
    let path = history_file_path()?;
    save_history_with(&path, items, dpapi_protect)
}

/// 旧 localStorage の値 (`pita-history` キーの中身) を読む読み取り口。
/// 平文 JSON 配列と DPAPI envelope の両方を受け、どちらでもない
/// オブジェクトは空履歴として扱う (現行 `readLegacyHistory`)。
/// 壊れた JSON・base64・復号失敗は例外。
pub fn parse_legacy_history(
    raw: &str,
    mut unprotect: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<Vec<HistoryItem>, String> {
    use base64::Engine;
    let parsed: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if parsed.is_array() {
        return parse_items_value(&parsed);
    }
    let is_envelope = parsed.get("v").and_then(Value::as_i64) == Some(2)
        && parsed.get("enc").and_then(Value::as_str) == Some("dpapi")
        && parsed.get("data").and_then(Value::as_str).is_some();
    if is_envelope {
        let data = parsed["data"].as_str().expect("checked above");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| e.to_string())?;
        let plaintext = unprotect(&bytes)?;
        let text = String::from_utf8(plaintext).map_err(|e| e.to_string())?;
        return parse_items(&text);
    }
    Ok(Vec::new())
}

/// 読み込み結果の出所。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadSource {
    /// `history.dpapi` から読んだ (主経路)。
    File,
    /// ファイルが無く旧形式から読み、ファイルへ移行も完了した。
    LegacyMigrated,
    /// 旧形式から読んだが移行は未完了 (次回起動か次の保存で再試行される)。
    Legacy,
    /// ファイルも旧形式も無い (初回起動)。
    Empty,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LoadOutcome {
    pub items: Vec<HistoryItem>,
    pub source: LoadSource,
    /// 移行の読み戻し確認 (件数と id 列の一致) が済み、旧 localStorage キーを
    /// 消してよいか。消す操作自体は呼び出し側が行う。
    pub legacy_can_be_deleted: bool,
}

fn load_file_items(
    path: &Path,
    unprotect: &mut impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<Option<Vec<HistoryItem>>, String> {
    match read_file_if_exists(path)? {
        None => Ok(None),
        Some(encrypted) => {
            let bytes = unprotect(&encrypted)?;
            let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
            parse_items(&text).map(Some)
        }
    }
}

/// 旧形式のデータをファイルへ移行する (ベストエフォート、現行
/// `migrateLegacyToFile`)。容量ガードは通さずそのまま書き、読み戻して
/// 件数と id 列が一致したときだけ `true` を返す。失敗しても旧データは残る。
fn migrate_legacy_to_file(
    path: &Path,
    items: &[HistoryItem],
    protect: &mut impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
    unprotect: &mut impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> bool {
    let write = (|| -> Result<(), String> {
        let plaintext = serde_json::to_string(items).map_err(|e| e.to_string())?;
        let encrypted = protect(plaintext.as_bytes())?;
        atomic_write(path, &encrypted)
    })();
    if write.is_err() {
        return false;
    }
    match load_file_items(path, unprotect) {
        Ok(Some(verified)) => {
            verified.len() == items.len()
                && verified
                    .iter()
                    .zip(items.iter())
                    .all(|(a, b)| a.id == b.id)
        }
        _ => false,
    }
}

/// 保存済み履歴を読む。ファイルが主経路、旧形式は移行・フォールバック用
/// (現行 `loadStoredHistory`)。`legacy_raw` は旧 localStorage キーの値で、
/// 無ければ `None`。
///
/// - ファイルが読めればそれを返す (旧形式には触らない)。
/// - ファイルが読めない (破損・別ユーザーの暗号文等) ときは旧形式で読む。
///   旧形式にも無ければエラーを返し、空で上書きさせない。
/// - ファイルが無く旧形式があれば読み、ファイルへ移行を試みる。
pub fn load_history_with(
    path: &Path,
    legacy_raw: Option<&str>,
    mut protect: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
    mut unprotect: impl FnMut(&[u8]) -> Result<Vec<u8>, String>,
) -> Result<LoadOutcome, String> {
    let _guard = lock_history_file()?;
    let legacy_items = |unprotect: &mut dyn FnMut(&[u8]) -> Result<Vec<u8>, String>| {
        legacy_raw.map(|raw| parse_legacy_history(raw, unprotect))
    };

    match load_file_items(path, &mut unprotect) {
        Ok(Some(items)) => Ok(LoadOutcome {
            items,
            source: LoadSource::File,
            legacy_can_be_deleted: false,
        }),
        Ok(None) => {
            // ファイルが無い: 旧形式にあれば読み、ファイルへ移行する
            match legacy_items(&mut unprotect) {
                None => Ok(LoadOutcome {
                    items: Vec::new(),
                    source: LoadSource::Empty,
                    legacy_can_be_deleted: false,
                }),
                Some(Err(error)) => Err(error),
                Some(Ok(items)) => {
                    let migrated =
                        migrate_legacy_to_file(path, &items, &mut protect, &mut unprotect);
                    Ok(LoadOutcome {
                        items,
                        source: if migrated {
                            LoadSource::LegacyMigrated
                        } else {
                            LoadSource::Legacy
                        },
                        legacy_can_be_deleted: migrated,
                    })
                }
            }
        }
        Err(file_error) => {
            // ファイルが読めないときは旧形式で救済する。旧形式も読めなければ
            // ファイル側のエラーを返し、空で上書きさせない。
            match legacy_items(&mut unprotect) {
                Some(Ok(items)) => Ok(LoadOutcome {
                    items,
                    source: LoadSource::Legacy,
                    legacy_can_be_deleted: false,
                }),
                _ => Err(file_error),
            }
        }
    }
}

/// `history.dpapi` を読む (旧形式の値が手元にある場合は
/// [`load_history_with`] に渡す)。
pub fn load_history() -> Result<LoadOutcome, String> {
    let path = history_file_path()?;
    load_history_with(&path, None, dpapi_protect, dpapi_unprotect)
}

/// DPAPI 暗号化 (現行 `dpapi::protect` と同一。エントロピーも同一なので
/// Tauri 版が書いた暗号文をそのまま読める)。
#[cfg(windows)]
pub fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    dpapi::protect(plaintext)
}

#[cfg(not(windows))]
pub fn dpapi_protect(_plaintext: &[u8]) -> Result<Vec<u8>, String> {
    Err("DPAPI is only available on Windows".to_string())
}

#[cfg(windows)]
pub fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    dpapi::unprotect(data)
}

#[cfg(not(windows))]
pub fn dpapi_unprotect(_data: &[u8]) -> Result<Vec<u8>, String> {
    Err("DPAPI is only available on Windows".to_string())
}

#[cfg(windows)]
mod dpapi {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    /// この用途に紐づける追加エントロピー (秘密ではない)。現行と同一値。
    const ENTROPY: &[u8] = b"pita-history-v1";

    fn blob_of(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr() as *mut u8,
        }
    }

    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        let bytes =
            unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
        unsafe {
            let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        }
        bytes
    }

    pub fn protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
        let input = blob_of(plaintext);
        let entropy = blob_of(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        unsafe {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(take(out))
    }

    pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
        let input = blob_of(data);
        let entropy = blob_of(ENTROPY);
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        unsafe {
            CryptUnprotectData(
                &input,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(take(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn item(id: &str, text: &str) -> HistoryItem {
        HistoryItem::new_text(id, text, 1000)
    }

    fn image_item(id: &str, data_url_len: usize) -> HistoryItem {
        HistoryItem {
            kind: ItemKind::Image,
            image_data_url: Some(format!(
                "data:image/png;base64,{}",
                "A".repeat(data_url_len)
            )),
            image_width: Some(100),
            image_height: Some(100),
            ..item(id, "")
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir()
            .join(format!("pita-storage-test-{}-{n}", std::process::id()))
            .join(name)
    }

    /// テスト用「暗号化」: 恒等変換 (storage.test.ts のモックと同じ)。
    fn identity(bytes: &[u8]) -> Result<Vec<u8>, String> {
        Ok(bytes.to_vec())
    }

    fn legacy_envelope(items: &[HistoryItem]) -> String {
        let bytes = serde_json::to_vec(items).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!(r#"{{"v":2,"enc":"dpapi","data":"{data}"}}"#)
    }

    fn ids(items: &[HistoryItem]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn file_is_primary_and_legacy_untouched() {
        let path = temp_path(HISTORY_FILE_NAME);
        let file_items = vec![item("f1", "ファイル側")];
        save_history_with(&path, &file_items, identity).unwrap();
        let legacy = legacy_envelope(&[item("l1", "旧側")]);
        let outcome =
            load_history_with(&path, Some(&legacy), identity, identity).unwrap();
        assert_eq!(outcome.items, file_items);
        assert_eq!(outcome.source, LoadSource::File);
        assert!(!outcome.legacy_can_be_deleted);
    }

    #[test]
    fn migrates_legacy_envelope_and_allows_deleting_old_key() {
        let path = temp_path(HISTORY_FILE_NAME);
        let legacy_items = vec![item("a", "ひとつ"), item("b", "ふたつ")];
        let legacy = legacy_envelope(&legacy_items);
        let outcome =
            load_history_with(&path, Some(&legacy), identity, identity).unwrap();
        assert_eq!(outcome.items, legacy_items);
        assert_eq!(outcome.source, LoadSource::LegacyMigrated);
        assert!(outcome.legacy_can_be_deleted);
        // ファイルへ書かれている
        let reread = load_history_with(&path, None, identity, identity).unwrap();
        assert_eq!(reread.items, legacy_items);
    }

    #[test]
    fn migrates_legacy_plain_json() {
        let path = temp_path(HISTORY_FILE_NAME);
        let legacy_items = vec![item("a", "平文時代")];
        let legacy = serde_json::to_string(&legacy_items).unwrap();
        let outcome =
            load_history_with(&path, Some(&legacy), identity, identity).unwrap();
        assert_eq!(outcome.items, legacy_items);
        assert_eq!(outcome.source, LoadSource::LegacyMigrated);
        assert!(outcome.legacy_can_be_deleted);
    }

    #[test]
    fn migration_verify_mismatch_keeps_legacy() {
        // 書き込みは成功するが読み戻しで件数が合わない状況:
        // protect は恒等、unprotect は空配列を返す
        let path = temp_path(HISTORY_FILE_NAME);
        let legacy_items = vec![item("a", "ひとつ"), item("b", "ふたつ")];
        let legacy = legacy_envelope(&legacy_items);
        let mut unprotect_calls = 0;
        let outcome = load_history_with(
            &path,
            Some(&legacy),
            identity,
            |bytes| {
                unprotect_calls += 1;
                if unprotect_calls == 1 {
                    Ok(bytes.to_vec()) // 旧 envelope の復号
                } else {
                    Ok(b"[]".to_vec()) // 読み戻し確認
                }
            },
        )
        .unwrap();
        assert_eq!(outcome.items, legacy_items);
        assert_eq!(outcome.source, LoadSource::Legacy);
        assert!(!outcome.legacy_can_be_deleted);
    }

    #[test]
    fn migration_write_failure_keeps_legacy_readable() {
        let path = temp_path(HISTORY_FILE_NAME);
        let legacy_items = vec![item("a", "ひとつ")];
        let legacy = legacy_envelope(&legacy_items);
        let outcome = load_history_with(
            &path,
            Some(&legacy),
            |_| Err("disk full".to_string()),
            identity,
        )
        .unwrap();
        assert_eq!(outcome.items, legacy_items);
        assert_eq!(outcome.source, LoadSource::Legacy);
        assert!(!outcome.legacy_can_be_deleted);
    }

    #[test]
    fn file_read_failure_falls_back_to_legacy() {
        let path = temp_path(HISTORY_FILE_NAME);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"encrypted").unwrap();
        let legacy_items = vec![item("a", "旧側で救済")];
        let legacy = legacy_envelope(&legacy_items);
        let mut calls = 0;
        let outcome = load_history_with(
            &path,
            Some(&legacy),
            identity,
            |bytes| {
                calls += 1;
                if calls == 1 {
                    Err("decrypt failed".to_string())
                } else {
                    Ok(bytes.to_vec())
                }
            },
        )
        .unwrap();
        assert_eq!(outcome.items, legacy_items);
        assert_eq!(outcome.source, LoadSource::Legacy);
    }

    #[test]
    fn file_read_failure_without_legacy_is_error_not_empty() {
        let path = temp_path(HISTORY_FILE_NAME);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"encrypted").unwrap();
        let result = load_history_with(&path, None, identity, |_| {
            Err("decrypt failed".to_string())
        });
        assert_eq!(result.unwrap_err(), "decrypt failed");
    }

    #[test]
    fn corrupt_file_content_falls_back_to_legacy() {
        let path = temp_path(HISTORY_FILE_NAME);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{壊れたJSON").unwrap();
        let legacy_items = vec![item("a", "旧側")];
        let legacy = serde_json::to_string(&legacy_items).unwrap();
        let outcome =
            load_history_with(&path, Some(&legacy), identity, identity).unwrap();
        assert_eq!(outcome.items, legacy_items);
    }

    #[test]
    fn no_file_no_legacy_is_empty() {
        let path = temp_path(HISTORY_FILE_NAME);
        let outcome = load_history_with(&path, None, identity, identity).unwrap();
        assert!(outcome.items.is_empty());
        assert_eq!(outcome.source, LoadSource::Empty);
    }

    #[test]
    fn save_writes_file_atomically_without_tmp_left() {
        let path = temp_path(HISTORY_FILE_NAME);
        let items = vec![item("a", "hello")];
        let result = save_history_with(&path, &items, identity).unwrap();
        assert!(result.dropped.is_empty());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            serde_json::to_string(&items).unwrap()
        );
        assert!(!path.with_extension("dpapi.tmp").exists());
        // 上書き保存もできる (rename の置換)
        let items2 = vec![item("b", "world")];
        save_history_with(&path, &items2, identity).unwrap();
        let outcome = load_history_with(&path, None, identity, identity).unwrap();
        assert_eq!(outcome.items, items2);
    }

    #[test]
    fn per_item_cap_drops_oversized_text_and_image() {
        let path = temp_path(HISTORY_FILE_NAME);
        let items = vec![
            item("huge-text", &"a".repeat(MAX_TEXT_ITEM_BYTES + 1)),
            image_item("huge-image", MAX_IMAGE_ITEM_CHARS),
            item("normal", "ふつう"),
        ];
        let result = save_history_with(&path, &items, identity).unwrap();
        assert_eq!(ids(&result.dropped), ["huge-text", "huge-image"]);
        let saved: Vec<HistoryItem> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(ids(&saved), ["normal"]);
    }

    #[test]
    fn drop_oldest_to_fit_images_then_texts_never_pinned() {
        let mut pinned = item("pinned-old", &"p".repeat(100));
        pinned.pinned = true;
        let items = vec![
            item("text-new", &"n".repeat(100)),
            image_item("image-mid", 100),
            item("text-mid", &"m".repeat(100)),
            image_item("image-old", 100),
            item("text-old", &"o".repeat(100)),
            pinned,
        ];
        let measure = |i: &HistoryItem| serde_json::to_string(i).unwrap().len() + 1;
        let size_of = |list: &[HistoryItem]| {
            list.iter().map(measure).sum::<usize>() + 2
        };

        // 画像 2 件分だけ落とせば収まる予算
        let budget = size_of(&items) - measure(&items[3]) - measure(&items[1]);
        let after = drop_oldest_to_fit_with(items.clone(), budget, measure);
        assert_eq!(ids(&after.dropped), ["image-mid", "image-old"]);
        assert_eq!(
            ids(&after.kept),
            ["text-new", "text-mid", "text-old", "pinned-old"]
        );

        // 極小予算でもピン留めは残る
        let tiny = drop_oldest_to_fit_with(items, 10, measure);
        assert_eq!(ids(&tiny.kept), ["pinned-old"]);
        assert_eq!(
            ids(&tiny.dropped),
            ["text-new", "image-mid", "text-mid", "image-old", "text-old"]
        );
    }

    #[test]
    fn save_failure_retries_dropping_oldest_image_first() {
        let path = temp_path(HISTORY_FILE_NAME);
        let items = vec![
            item("text-new", "new"),
            image_item("image-new", 10),
            image_item("image-old", 10),
        ];
        // image-old を含む平文の暗号化だけ失敗させる (disk full の代用)
        let result = save_history_with(&path, &items, |bytes| {
            if String::from_utf8_lossy(bytes).contains("image-old") {
                Err("disk full".to_string())
            } else {
                Ok(bytes.to_vec())
            }
        })
        .unwrap();
        assert_eq!(ids(&result.dropped), ["image-old"]);
        let saved: Vec<HistoryItem> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(ids(&saved), ["text-new", "image-new"]);
    }

    #[test]
    fn persistent_save_failure_drops_all_images_then_old_texts() {
        let path = temp_path(HISTORY_FILE_NAME);
        let items = vec![
            item("text-1", &"a".repeat(500)),
            item("text-2", &"b".repeat(500)),
            image_item("image-1", 500),
            item("text-3", &"c".repeat(500)),
            image_item("image-2", 500),
            item("text-4", &"d".repeat(500)),
        ];
        // text-1 だけなら入る容量しかない想定
        let result = save_history_with(&path, &items, |bytes| {
            if bytes.len() > 700 {
                Err("disk full".to_string())
            } else {
                Ok(bytes.to_vec())
            }
        })
        .unwrap();
        assert_eq!(
            ids(&result.dropped),
            ["image-2", "image-1", "text-2", "text-3", "text-4"]
        );
        let saved: Vec<HistoryItem> =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(ids(&saved), ["text-1"]);
    }

    #[test]
    fn parse_items_sanitizes_broken_types() {
        let text = r#"[
            {"id":"a","text":"ok","copiedAt":1,"useCount":2,"futureField":{"x":1}},
            {"id":1,"text":"型壊れ","copiedAt":"1","useCount":"1","pinned":"yes"},
            {"id":"b"},
            null,
            "文字列"
        ]"#;
        let items = parse_items(text).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].id, "");
        assert_eq!(items[1].copied_at, 0);
        assert!(!items[1].pinned);
    }

    #[test]
    fn parse_items_rejects_non_array() {
        assert!(parse_items("{}").is_err());
        assert!(parse_items("not json").is_err());
    }

    #[test]
    fn parse_legacy_non_envelope_object_is_empty() {
        assert!(parse_legacy_history("{}", identity).unwrap().is_empty());
        assert!(parse_legacy_history(r#"{"v":1,"enc":"dpapi","data":"AAAA"}"#, identity)
            .unwrap()
            .is_empty());
        assert!(parse_legacy_history("not json", identity).is_err());
    }

    #[test]
    fn history_item_json_matches_ts_shape() {
        // TS: {id,text,kind,imageDataUrl,imageWidth,imageHeight,copiedAt,useCount,pinned,group,note}
        let mut it = image_item("img", 4);
        it.pinned = true;
        it.group = Some("連絡".into());
        let value: Value = serde_json::to_value(&it).unwrap();
        let keys: Vec<&str> = value.as_object().unwrap().keys().map(|k| k.as_str()).collect();
        for key in [
            "id",
            "text",
            "kind",
            "imageDataUrl",
            "imageWidth",
            "imageHeight",
            "copiedAt",
            "useCount",
            "pinned",
            "group",
        ] {
            assert!(keys.contains(&key), "missing {key}: {keys:?}");
        }
        assert!(!keys.contains(&"note")); // 未設定は省略
    }
}

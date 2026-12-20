//! 履歴のコアロジック (`history.ts` の移植)。
//!
//! TS 版との差分:
//! - `now` は全関数で引数注入 (TS の `Date.now()` 既定値は呼び出し側が渡す)。
//! - `format_relative_time` の「M/d」表示はローカル日付が要るため、
//!   UTC オフセット秒を引数で受ける (Win32 側が `GetTimeZoneInformation`
//!   等から求める)。
//! - 検索の正規化キャッシュ (WeakMap) は移植していない。Rust では
//!   10,000 件の NFKC 正規化が TS より速く、まず実測してから判断する。
//!   項目が書き換えられても古い結果を返さない、という TS 版の保証は
//!   キャッシュ自体が無いことで自動的に満たされる。
//! - `localeCompare(..., 'ja')` は ICU が無いためコードポイント順で代用する
//!   (グループ名の並びが TS 版と微妙に違う場合がある)。
//! - `pinned` は `Option<bool>` ではなく `bool` (既定 false)。
//!   JSON では false のとき省略し、TS 版の保存形式と互換に保つ。

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    #[default]
    Text,
    Image,
}

fn is_text(kind: &ItemKind) -> bool {
    *kind == ItemKind::Text
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryItem {
    pub id: String,
    /// テキスト項目の本文。画像項目では空文字
    pub text: String,
    #[serde(default, skip_serializing_if = "is_text")]
    pub kind: ItemKind,
    /// 画像項目の PNG data URL
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_data_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_height: Option<u32>,
    /// コピー時刻 (Unix epoch ミリ秒)
    pub copied_at: i64,
    pub use_count: u32,
    /// 定型文（ピン留め）: 削除免除＋上位固定
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    /// 定型文のグループ名
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// 定型文のメモ（検索対象）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl HistoryItem {
    pub fn new_text(id: impl Into<String>, text: impl Into<String>, copied_at: i64) -> Self {
        HistoryItem {
            id: id.into(),
            text: text.into(),
            kind: ItemKind::Text,
            image_data_url: None,
            image_width: None,
            image_height: None,
            copied_at,
            use_count: 1,
            pinned: false,
            group: None,
            note: None,
        }
    }

    pub fn is_image(&self) -> bool {
        self.kind == ItemKind::Image
    }
}

pub const MAX_HISTORY: usize = 10000;
/// 一度に描画する上限。保存件数と表示件数を分離する（クリボー式）。
pub const DISPLAY_LIMIT: usize = 25;
/// 画像は容量が大きいため保持件数を分ける
pub const MAX_IMAGES: usize = 20;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn next_id(now: i64) -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    format!("{now}-{n}")
}

/// 上限で押し出す。ピン留め（定型文）は削除免除で、
/// 上限はピン留めでない履歴に対してだけ効く。
pub fn trim_to_limit(items: Vec<HistoryItem>) -> Vec<HistoryItem> {
    // id ではなく位置で判定する（壊れた取込データで id が重複しても上限を守る）
    let mut rest_count = 0usize;
    let mut image_count = 0usize;
    items
        .into_iter()
        .filter(|item| {
            if item.pinned {
                return true;
            }
            rest_count += 1;
            if rest_count > MAX_HISTORY {
                return false;
            }
            if item.is_image() {
                image_count += 1;
                if image_count > MAX_IMAGES {
                    return false;
                }
            }
            true
        })
        .collect()
}

pub struct ImageInput {
    pub data_url: String,
    pub width: u32,
    pub height: u32,
}

/// 画像を履歴に追加する。同じ画像は重複させず先頭へ移動する。
pub fn add_image_to_history(
    items: &[HistoryItem],
    image: &ImageInput,
    now: i64,
) -> Vec<HistoryItem> {
    if image.data_url.is_empty() {
        return items.to_vec();
    }
    let existing = items
        .iter()
        .find(|item| item.is_image() && item.image_data_url.as_deref() == Some(&image.data_url));
    let existing_id = existing.map(|item| item.id.clone());
    let rest: Vec<HistoryItem> = items
        .iter()
        .filter(|item| Some(&item.id) != existing_id.as_ref())
        .cloned()
        .collect();
    let head = match existing {
        Some(existing) => HistoryItem {
            copied_at: now,
            use_count: existing.use_count + 1,
            ..existing.clone()
        },
        None => HistoryItem {
            id: next_id(now),
            text: String::new(),
            kind: ItemKind::Image,
            image_data_url: Some(image.data_url.clone()),
            image_width: Some(image.width),
            image_height: Some(image.height),
            copied_at: now,
            use_count: 1,
            pinned: false,
            group: None,
            note: None,
        },
    };
    let mut next = Vec::with_capacity(rest.len() + 1);
    next.push(head);
    next.extend(rest);
    trim_to_limit(next)
}

/// 履歴に1件追加する。同じテキストが既にあれば重複させず、
/// 先頭へ移動して使用回数を増やす（FIFOの気持ちよさを保つ）。
/// ピン留め・グループ・メモは再コピーでも保持する。
pub fn add_to_history(items: &[HistoryItem], text: &str, now: i64) -> Vec<HistoryItem> {
    if text.trim().is_empty() {
        return items.to_vec();
    }
    let existing = items.iter().find(|item| item.text == text);
    let rest: Vec<HistoryItem> = items
        .iter()
        .filter(|item| item.text != text)
        .cloned()
        .collect();
    let head = match existing {
        Some(existing) => HistoryItem {
            copied_at: now,
            use_count: existing.use_count + 1,
            ..existing.clone()
        },
        None => HistoryItem::new_text(next_id(now), text, now),
    };
    let mut next = Vec::with_capacity(rest.len() + 1);
    next.push(head);
    next.extend(rest);
    trim_to_limit(next)
}

// NFKCで全角英数字・半角カナ等の表記ゆれを吸収する
pub fn normalize_for_search(value: &str) -> String {
    value.nfkc().collect::<String>().to_lowercase()
}

/// 検索クエリを NFKC 正規化して空白区切りのキーワード列にする。
/// シェル側の検索（model）もこれを通し、CLI/core と判定を一致させる。
pub fn search_keywords(query: &str) -> Vec<String> {
    normalize_for_search(query)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// 1件が検索キーワード（AND）に当たるか。本文に加えて定型文のメモと
/// グループ名、画像の「画像 image」ラベルも検索対象にする。
pub fn matches_search(
    text: &str,
    note: Option<&str>,
    group: Option<&str>,
    is_image: bool,
    keywords: &[String],
) -> bool {
    if keywords.is_empty() {
        return true;
    }
    let haystack = normalize_for_search(&format!(
        "{}\n{}\n{}\n{}",
        text,
        if is_image { "画像 image" } else { "" },
        note.unwrap_or(""),
        group.unwrap_or(""),
    ));
    keywords.iter().all(|keyword| haystack.contains(keyword.as_str()))
}

/// インクリメンタル検索。大文字小文字を区別せず、空白区切りはAND条件。
/// 本文に加えて定型文のメモとグループ名も検索対象にする。
pub fn search_history(items: &[HistoryItem], query: &str) -> Vec<HistoryItem> {
    let keywords = search_keywords(query);
    if keywords.is_empty() {
        return items.to_vec();
    }
    items
        .iter()
        .filter(|item| {
            matches_search(
                &item.text,
                item.note.as_deref(),
                item.group.as_deref(),
                item.is_image(),
                &keywords,
            )
        })
        .cloned()
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    Recent,
    Frequent,
    Snippets,
}

pub const SORT_MODES: [SortMode; 3] = [SortMode::Recent, SortMode::Frequent, SortMode::Snippets];

impl SortMode {
    pub fn label(&self) -> &'static str {
        match self {
            SortMode::Recent => "新しい順",
            SortMode::Frequent => "よく使う順",
            SortMode::Snippets => "定型文",
        }
    }
}

/// 並び替え。recent は履歴の並び（新しい順）、
/// frequent は使用回数の多い順（同数なら新しい順）、
/// snippets は定型文だけをグループ順→新しい順。
/// recent / frequent ではピン留めを上位に固定する。
/// 元の配列は変更しない。
pub fn sort_history(items: &[HistoryItem], mode: SortMode) -> Vec<HistoryItem> {
    if mode == SortMode::Snippets {
        let mut snippets: Vec<HistoryItem> =
            items.iter().filter(|item| item.pinned).cloned().collect();
        // TS の localeCompare('ja') の代用としてコードポイント順を使う
        snippets.sort_by(|a, b| {
            a.group
                .as_deref()
                .unwrap_or("")
                .cmp(b.group.as_deref().unwrap_or(""))
                .then(b.copied_at.cmp(&a.copied_at))
        });
        return snippets;
    }
    let mut pinned: Vec<HistoryItem> = items.iter().filter(|item| item.pinned).cloned().collect();
    let mut rest: Vec<HistoryItem> = items.iter().filter(|item| !item.pinned).cloned().collect();
    if mode == SortMode::Frequent {
        let by_use = |a: &HistoryItem, b: &HistoryItem| {
            b.use_count
                .cmp(&a.use_count)
                .then(b.copied_at.cmp(&a.copied_at))
        };
        pinned.sort_by(by_use);
        rest.sort_by(by_use);
    }
    pinned.extend(rest);
    pinned
}

/// ピン留めの切り替え。外すときはグループ・メモも残す（再ピン留めで復活）。
pub fn toggle_pin(items: &[HistoryItem], id: &str) -> Vec<HistoryItem> {
    items
        .iter()
        .map(|item| {
            if item.id == id {
                HistoryItem {
                    pinned: !item.pinned,
                    ..item.clone()
                }
            } else {
                item.clone()
            }
        })
        .collect()
}

#[derive(Debug, Default, Clone)]
pub struct SnippetMeta {
    pub group: Option<String>,
    pub note: Option<String>,
}

/// 定型文のグループとメモを設定する。空文字は未設定に戻す。
pub fn set_snippet_meta(items: &[HistoryItem], id: &str, meta: &SnippetMeta) -> Vec<HistoryItem> {
    let clean = |v: &Option<String>| -> Option<String> {
        v.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    items
        .iter()
        .map(|item| {
            if item.id == id {
                HistoryItem {
                    pinned: true,
                    group: clean(&meta.group),
                    note: clean(&meta.note),
                    ..item.clone()
                }
            } else {
                item.clone()
            }
        })
        .collect()
}

/// キーボード選択の移動。端では止まる（循環しない）。空リストは -1。
pub fn move_selection(current: i64, delta: i64, length: i64) -> i64 {
    if length <= 0 {
        return -1;
    }
    if current < 0 {
        return if delta > 0 {
            0
        } else if delta < 0 {
            length - 1
        } else {
            -1
        };
    }
    (current + delta).clamp(0, length - 1)
}

/// まとめ貼り用に、選択した項目を「コピーした順（古い順）」で連結する。
/// 履歴は新しい順に並んでいるため、選択集合を逆順にたどる。
pub fn join_for_paste(items: &[HistoryItem], selected_ids: &HashSet<String>) -> String {
    items
        .iter()
        .filter(|item| selected_ids.contains(&item.id) && !item.is_image())
        .rev()
        .map(|item| item.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

const QUICK_KEYS: &[u8] = b"123456789abcdefghijklmnopqrstuvwxyz";

/// 行の左端に出す1キー選択のキー。範囲外は空文字。
pub fn quick_key_for_index(index: usize) -> String {
    QUICK_KEYS
        .get(index)
        .map(|b| (*b as char).to_string())
        .unwrap_or_default()
}

/// 押されたキーに対応する行番号。なければ -1。
pub fn index_for_quick_key(key: &str) -> i64 {
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return -1;
    };
    let lower = c.to_ascii_lowercase();
    QUICK_KEYS
        .iter()
        .position(|b| *b as char == lower)
        .map(|i| i as i64)
        .unwrap_or(-1)
}

/// 相対時刻の短い表示（行の右端メタ情報用）。
/// 30日以上前は「M/d」になるため、ローカル日付を求める UTC オフセット秒が要る。
pub fn format_relative_time(timestamp: i64, now: i64, utc_offset_seconds: i64) -> String {
    let diff = (now - timestamp).max(0);
    let minutes = diff / 60000;
    if minutes < 1 {
        return "今".to_string();
    }
    if minutes < 60 {
        return format!("{minutes}分前");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours}時間前");
    }
    let days = hours / 24;
    if days < 30 {
        return format!("{days}日前");
    }
    let (_, month, day) = civil_from_unix_ms(timestamp, utc_offset_seconds);
    format!("{month}/{day}")
}

/// Unix epoch ミリ秒 + UTC オフセットから (年, 月, 日) を求める。
/// Howard Hinnant の civil-from-days アルゴリズム。
pub(crate) fn civil_from_unix_ms(unix_ms: i64, utc_offset_seconds: i64) -> (i64, u32, u32) {
    let local_seconds = unix_ms.div_euclid(1000) + utc_offset_seconds;
    let days = local_seconds.div_euclid(86400);
    civil_from_days(days)
}

pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097); // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400); // [0, 399]
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64; // [0, 11]
    let doy = (153 * mp + 2) / 5 + d as i64 - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub struct RemovedItem {
    pub item: HistoryItem,
    pub index: usize,
}

pub struct RemoveResult {
    pub items: Vec<HistoryItem>,
    pub removed: Option<RemovedItem>,
}

/// 1件削除する。元に戻す用に、削除した項目と元の位置も返す。
pub fn remove_from_history(items: &[HistoryItem], id: &str) -> RemoveResult {
    let Some(index) = items.iter().position(|item| item.id == id) else {
        return RemoveResult {
            items: items.to_vec(),
            removed: None,
        };
    };
    RemoveResult {
        items: items.iter().filter(|item| item.id != id).cloned().collect(),
        removed: Some(RemovedItem {
            item: items[index].clone(),
            index,
        }),
    }
}

/// 削除した項目を元の位置へ戻す。既にあれば何もしない。
pub fn restore_to_history(items: &[HistoryItem], removed: &RemovedItem) -> Vec<HistoryItem> {
    if items.iter().any(|item| item.id == removed.item.id) {
        return items.to_vec();
    }
    let mut next = items.to_vec();
    let at = removed.index.min(next.len());
    next.insert(at, removed.item.clone());
    trim_to_limit(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, text: &str) -> HistoryItem {
        HistoryItem::new_text(id, text, 0)
    }

    fn ids(items: &[HistoryItem]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    fn texts(items: &[HistoryItem]) -> Vec<&str> {
        items.iter().map(|i| i.text.as_str()).collect()
    }

    // --- addToHistory ---

    #[test]
    fn add_new_item_goes_to_head() {
        let items = add_to_history(&[item("1", "old")], "new", 100);
        assert_eq!(texts(&items), ["new", "old"]);
    }

    #[test]
    fn add_same_text_dedupes_moves_to_head_and_counts() {
        let items = add_to_history(&[item("1", "a"), item("2", "b")], "b", 100);
        assert_eq!(texts(&items), ["b", "a"]);
        assert_eq!(items[0].use_count, 2);
        assert_eq!(items[0].copied_at, 100);
    }

    #[test]
    fn add_blank_text_is_noop() {
        let before = vec![item("1", "a")];
        assert_eq!(add_to_history(&before, "   ", 100), before);
    }

    // --- searchHistory ---

    fn search_items() -> Vec<HistoryItem> {
        vec![
            item("1", "Docker build"),
            item("2", "docker run"),
            item("3", "error log"),
        ]
    }

    #[test]
    fn search_is_case_insensitive() {
        assert_eq!(search_history(&search_items(), "DOCKER").len(), 2);
    }

    #[test]
    fn search_whitespace_is_and() {
        assert_eq!(ids(&search_history(&search_items(), "docker build")), ["1"]);
    }

    #[test]
    fn search_empty_query_returns_all() {
        assert_eq!(search_history(&search_items(), "").len(), 3);
    }

    #[test]
    fn search_sees_mutated_item_content() {
        // TS 版の正規化キャッシュ整合テストに相当 (キャッシュが無いので常に最新)
        let mut mutable = item("9", "りんご");
        assert_eq!(search_history(std::slice::from_ref(&mutable), "りんご").len(), 1);
        mutable.text = "みかん".to_string();
        assert_eq!(search_history(std::slice::from_ref(&mutable), "りんご").len(), 0);
        assert_eq!(search_history(std::slice::from_ref(&mutable), "みかん").len(), 1);
    }

    #[test]
    fn search_normalizes_nfkc() {
        // TS 版コメントの仕様: 全角英数字の表記ゆれを吸収する
        let items = vec![item("1", "Ｄｏｃｋｅｒ")];
        assert_eq!(search_history(&items, "docker").len(), 1);
    }

    // --- joinForPaste ---

    #[test]
    fn join_for_paste_oldest_first() {
        let items = vec![item("3", "c"), item("2", "b"), item("1", "a")];
        let sel: HashSet<String> = ["1", "3"].iter().map(|s| s.to_string()).collect();
        assert_eq!(join_for_paste(&items, &sel), "a\nc");
        let all: HashSet<String> = ["1", "2", "3"].iter().map(|s| s.to_string()).collect();
        assert_eq!(join_for_paste(&items, &all), "a\nb\nc");
    }

    #[test]
    fn join_for_paste_empty_selection() {
        assert_eq!(join_for_paste(&[item("1", "a")], &HashSet::new()), "");
    }

    // --- sortHistory ---

    fn sort_items() -> Vec<HistoryItem> {
        vec![
            HistoryItem { copied_at: 300, use_count: 1, ..item("1", "a") },
            HistoryItem { copied_at: 200, use_count: 5, ..item("2", "b") },
            HistoryItem { copied_at: 100, use_count: 5, ..item("3", "c") },
        ]
    }

    #[test]
    fn sort_recent_keeps_order() {
        assert_eq!(ids(&sort_history(&sort_items(), SortMode::Recent)), ["1", "2", "3"]);
    }

    #[test]
    fn sort_frequent_by_use_then_recency() {
        assert_eq!(ids(&sort_history(&sort_items(), SortMode::Frequent)), ["2", "3", "1"]);
    }

    #[test]
    fn sort_does_not_mutate_input() {
        let items = sort_items();
        let _ = sort_history(&items, SortMode::Frequent);
        assert_eq!(ids(&items), ["1", "2", "3"]);
    }

    // --- moveSelection ---

    #[test]
    fn move_selection_stops_at_ends() {
        assert_eq!(move_selection(0, 1, 3), 1);
        assert_eq!(move_selection(2, 1, 3), 2);
        assert_eq!(move_selection(0, -1, 3), 0);
    }

    #[test]
    fn move_selection_from_unselected() {
        assert_eq!(move_selection(-1, 1, 3), 0);
        assert_eq!(move_selection(-1, -1, 3), 2);
    }

    #[test]
    fn move_selection_empty_list() {
        assert_eq!(move_selection(0, 1, 0), -1);
    }

    // --- 定型文（ピン留め） ---

    fn pinned_items() -> Vec<HistoryItem> {
        vec![
            HistoryItem { copied_at: 300, use_count: 1, ..item("1", "新しい履歴") },
            HistoryItem {
                copied_at: 100,
                use_count: 3,
                pinned: true,
                group: Some("連絡".into()),
                note: Some("朝礼".into()),
                ..item("2", "挨拶文")
            },
            HistoryItem {
                copied_at: 200,
                use_count: 1,
                pinned: true,
                group: Some("個人".into()),
                ..item("3", "住所")
            },
        ]
    }

    #[test]
    fn pinned_stays_on_top_in_recent_and_frequent() {
        let items = pinned_items();
        assert_eq!(ids(&sort_history(&items, SortMode::Recent)), ["2", "3", "1"]);
        assert_eq!(sort_history(&items, SortMode::Frequent)[0].id, "2");
    }

    #[test]
    fn snippets_only_pinned_group_order() {
        // 個人 < 連絡 (コードポイント順でも TS の ja 照合でも同じ結果)
        assert_eq!(ids(&sort_history(&pinned_items(), SortMode::Snippets)), ["3", "2"]);
    }

    #[test]
    fn toggle_pin_keeps_group_and_note() {
        let items = pinned_items();
        let unpinned = toggle_pin(&items, "2");
        assert!(!unpinned[1].pinned);
        assert_eq!(unpinned[1].group.as_deref(), Some("連絡"));
        assert!(toggle_pin(&unpinned, "2")[1].pinned);
    }

    #[test]
    fn set_snippet_meta_pins_and_clears() {
        let items = pinned_items();
        let meta = SnippetMeta {
            group: Some(" 仕事 ".into()),
            note: Some("報告用".into()),
        };
        let updated = set_snippet_meta(&items, "1", &meta);
        assert!(updated[0].pinned);
        assert_eq!(updated[0].group.as_deref(), Some("仕事"));
        assert_eq!(updated[0].note.as_deref(), Some("報告用"));
        let cleared = set_snippet_meta(
            &updated,
            "1",
            &SnippetMeta { group: Some(String::new()), note: Some(String::new()) },
        );
        assert_eq!(cleared[0].group, None);
        assert_eq!(cleared[0].note, None);
    }

    #[test]
    fn recopy_keeps_pin_group_note() {
        let updated = add_to_history(&pinned_items(), "挨拶文", 400);
        assert!(updated[0].pinned);
        assert_eq!(updated[0].group.as_deref(), Some("連絡"));
        assert_eq!(updated[0].note.as_deref(), Some("朝礼"));
    }

    #[test]
    fn note_and_group_are_searchable() {
        let items = pinned_items();
        assert_eq!(ids(&search_history(&items, "朝礼")), ["2"]);
        assert_eq!(ids(&search_history(&items, "個人")), ["3"]);
    }

    // --- 1キー選択と相対時刻 ---

    #[test]
    fn quick_keys_map_to_index() {
        assert_eq!(quick_key_for_index(0), "1");
        assert_eq!(quick_key_for_index(9), "a");
        assert_eq!(quick_key_for_index(100), "");
        assert_eq!(index_for_quick_key("1"), 0);
        assert_eq!(index_for_quick_key("A"), 9);
        assert_eq!(index_for_quick_key("!"), -1);
    }

    #[test]
    fn relative_time_short_labels() {
        // 2026-12-18T12:00:00 JST 相当。相対表示はオフセットに依らない
        let now = days_from_civil(2026, 12, 18) * 86400_000 + 12 * 3600_000;
        assert_eq!(format_relative_time(now - 30_000, now, 9 * 3600), "今");
        assert_eq!(format_relative_time(now - 5 * 60_000, now, 9 * 3600), "5分前");
        assert_eq!(format_relative_time(now - 3 * 3600_000, now, 9 * 3600), "3時間前");
        assert_eq!(format_relative_time(now - 2 * 86400_000, now, 9 * 3600), "2日前");
    }

    #[test]
    fn relative_time_old_shows_month_day_in_local_time() {
        // 2026-01-02 00:30 JST = 2026-01-01 15:30 UTC。JST では 1/2、UTC では 1/1
        let ts = days_from_civil(2026, 1, 1) * 86400_000 + (15 * 3600 + 30 * 60) * 1000;
        let now = ts + 60 * 86400_000;
        assert_eq!(format_relative_time(ts, now, 9 * 3600), "1/2");
        assert_eq!(format_relative_time(ts, now, 0), "1/1");
    }

    // --- 画像履歴 ---

    fn img() -> ImageInput {
        ImageInput {
            data_url: "data:image/png;base64,AAA".into(),
            width: 800,
            height: 600,
        }
    }

    #[test]
    fn image_goes_to_head_and_dedupes() {
        let once = add_image_to_history(&[item("1", "text")], &img(), 100);
        assert_eq!(once[0].kind, ItemKind::Image);
        assert_eq!(once[0].image_width, Some(800));
        let twice = add_image_to_history(&once, &img(), 200);
        assert_eq!(twice.len(), 2);
        assert_eq!(twice[0].use_count, 2);
    }

    #[test]
    fn image_searchable_and_excluded_from_join() {
        let items = add_image_to_history(&[item("1", "hello")], &img(), 100);
        assert_eq!(search_history(&items, "画像").len(), 1);
        let ids_set: HashSet<String> = items.iter().map(|i| i.id.clone()).collect();
        assert_eq!(join_for_paste(&items, &ids_set), "hello");
    }

    // --- 削除と元に戻す ---

    #[test]
    fn remove_and_restore_at_original_position() {
        let items = vec![item("1", "a"), item("2", "b"), item("3", "c")];
        let result = remove_from_history(&items, "2");
        assert_eq!(ids(&result.items), ["1", "3"]);
        let removed = result.removed.expect("removed");
        assert_eq!(removed.item.text, "b");
        assert_eq!(ids(&restore_to_history(&result.items, &removed)), ["1", "2", "3"]);
    }

    #[test]
    fn remove_missing_and_double_restore_are_noop() {
        let items = vec![item("1", "a")];
        let result = remove_from_history(&items, "x");
        assert_eq!(result.items, items);
        assert!(result.removed.is_none());
        let removed = RemovedItem { item: item("1", "a"), index: 0 };
        assert_eq!(restore_to_history(&items, &removed), items);
    }

    // --- 上限 (TS テストには無いが trimToLimit の仕様確認) ---

    #[test]
    fn trim_exempts_pinned_and_caps_images() {
        let mut items: Vec<HistoryItem> = (0..MAX_IMAGES + 5)
            .map(|i| HistoryItem {
                kind: ItemKind::Image,
                image_data_url: Some(format!("data:{i}")),
                ..item(&i.to_string(), "")
            })
            .collect();
        items.push(HistoryItem { pinned: true, ..item("pin", "定型文") });
        let trimmed = trim_to_limit(items);
        assert_eq!(trimmed.iter().filter(|i| i.is_image()).count(), MAX_IMAGES);
        assert!(trimmed.iter().any(|i| i.id == "pin"));
    }
}

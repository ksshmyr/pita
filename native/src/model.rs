//! シェル側の履歴・キュー表現。
//!
//! core/ との接続状態:
//!   - 除外判定・マクロ展開・履歴保存（テキスト）は core / storage へ接続済み
//!     （`main.rs: app_excluded` / `text_excluded` / `write_item` /
//!     `load_history` / `save_history_now`）
//!   - この型（履歴・検索・キュー）は core::history / core::fifo と
//!     仕様を揃えたシェル側表現。置き換えの接続点は次の3か所:
//!     1. 監視で拾った1件の投入 … `main.rs: on_clipboard_update`
//!     2. 表示用の一覧 … `main.rs: refilter`（検索は NFKC 正規化が core 側）
//!     3. 確定時の使用回数・先頭移動 … `main.rs: confirm_item`
//!   - 画像の形式が core=PNG data URL、シェル=DIB バイト列で異なるため、
//!     統合時に変換境界（DIB⇔PNG）を決める必要がある。現状、保存済みの
//!     画像項目は表示せず保持して書き戻すだけにしている。
//! 仕様の数値（上限・表示件数・クイックキー）は現行 Tauri 版
//! `src/lib/history.ts` / `src/lib/fifo.ts` に合わせた。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use crate::core::history::{normalize_for_search, search_keywords};

pub const MAX_HISTORY: usize = 10_000;
pub const MAX_IMAGES: usize = 20;
/// 一度にリストへ載せる上限。履歴10,000件を全部 ListBox に入れると
/// 絞り込みのたびに重いので、表示は先頭からこの件数まで（現行は25件表示だが、
/// ネイティブ版はスクロールできるので広げる。検索で絞れば奥も出る）。
pub const DISPLAY_LIMIT: usize = 500;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Text,
    Image,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: u64,
    /// 保存形式（HistoryItem.id）の文字列ID。CLI/GUI同期で項目を特定する
    /// ための安定IDで、再保存や再コピーで変えない。空なら保存時に振る。
    pub storage_id: String,
    pub kind: ItemKind,
    /// テキスト本文。画像では空。
    pub text: String,
    /// 画像の DIB バイト列（BITMAPINFOHEADER + ビット）。貼り付け・サムネイル用。
    /// TODO(core接続): core が PNG 等で保持するなら、ここは変換境界になる。
    pub dib: Vec<u8>,
    /// DIB のクリップボード形式（CF_DIB=8 / CF_DIBV5=17）。
    pub dib_format: u32,
    pub image_width: i32,
    pub image_height: i32,
    pub copied_at_ms: u64,
    pub use_count: u32,
    pub pinned: bool,
    pub group: String,
    pub note: String,
}

impl Item {
    pub fn text_item(id: u64, text: String, now_ms: u64) -> Self {
        Self {
            id,
            storage_id: String::new(),
            kind: ItemKind::Text,
            text,
            dib: Vec::new(),
            dib_format: 0,
            image_width: 0,
            image_height: 0,
            copied_at_ms: now_ms,
            use_count: 1,
            pinned: false,
            group: String::new(),
            note: String::new(),
        }
    }

    pub fn image_item(
        id: u64,
        dib: Vec<u8>,
        dib_format: u32,
        width: i32,
        height: i32,
        now_ms: u64,
    ) -> Self {
        Self {
            id,
            storage_id: String::new(),
            kind: ItemKind::Image,
            text: String::new(),
            dib,
            dib_format,
            image_width: width,
            image_height: height,
            copied_at_ms: now_ms,
            use_count: 1,
            pinned: false,
            group: String::new(),
            note: String::new(),
        }
    }

    /// リスト1行目の表示文字列（a11y の項目名も兼ねる）。
    pub fn first_line(&self) -> String {
        match self.kind {
            ItemKind::Image => format!("画像 {}×{}", self.image_width, self.image_height),
            ItemKind::Text => self
                .text
                .lines()
                .next()
                .unwrap_or("")
                .trim_end_matches('\r')
                .to_string(),
        }
    }

    pub fn line_count(&self) -> usize {
        if self.kind == ItemKind::Image {
            1
        } else {
            self.text.lines().count().max(1)
        }
    }

    fn image_hash(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.dib.hash(&mut h);
        h.finish()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortMode {
    Recent,
    Frequent,
    Snippets,
}

impl SortMode {
    pub fn label(self) -> &'static str {
        match self {
            SortMode::Recent => "新しい順",
            SortMode::Frequent => "よく使う順",
            SortMode::Snippets => "定型文",
        }
    }
    pub fn cycle(self, dir: i32) -> Self {
        let all = [SortMode::Recent, SortMode::Frequent, SortMode::Snippets];
        let i = all.iter().position(|m| *m == self).unwrap_or(0) as i32;
        all[(i + dir).rem_euclid(3) as usize]
    }
}

/// 履歴本体。新しい順に並ぶ（ピン留めも位置はそのまま、表示時に上位固定）。
pub struct History {
    pub items: Vec<Item>,
    next_id: u64,
    /// NFKC正規化済み検索対象のキャッシュ（id → (内容ハッシュ, 正規化文字列)）。
    /// キー入力のたびに10,000件を正規化し直さないため。内容が変われば
    /// ハッシュ不一致で作り直す。
    search_cache: std::cell::RefCell<std::collections::HashMap<u64, (u64, String)>>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
            search_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
        }
    }
}

impl History {
    pub fn next_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn trim(&mut self) {
        // ピン留めは上限免除。上限は非ピンに対してだけ効く（現行仕様）。
        let mut rest = 0usize;
        let mut images = 0usize;
        self.items.retain(|item| {
            if item.pinned {
                return true;
            }
            rest += 1;
            if rest > MAX_HISTORY {
                return false;
            }
            if item.kind == ItemKind::Image {
                images += 1;
                if images > MAX_IMAGES {
                    return false;
                }
            }
            true
        });
    }

    /// テキスト追加。同じ本文があれば重複させず先頭へ移し使用回数を増やす。
    /// 空白だけは記録しない。追加（または移動）した項目の id を返す。
    pub fn add_text(&mut self, text: &str, now_ms: u64) -> Option<u64> {
        if text.trim().is_empty() {
            return None;
        }
        if let Some(pos) = self
            .items
            .iter()
            .position(|i| i.kind == ItemKind::Text && i.text == text)
        {
            let mut item = self.items.remove(pos);
            item.copied_at_ms = now_ms;
            item.use_count += 1;
            let id = item.id;
            self.items.insert(0, item);
            return Some(id);
        }
        let id = self.next_id();
        let mut item = Item::text_item(id, text.to_string(), now_ms);
        item.storage_id = format!("{now_ms}-{id}");
        self.items.insert(0, item);
        self.trim();
        Some(id)
    }

    /// 画像追加。同じ DIB は重複させず先頭へ。
    pub fn add_image(
        &mut self,
        dib: Vec<u8>,
        dib_format: u32,
        width: i32,
        height: i32,
        now_ms: u64,
    ) -> Option<u64> {
        if dib.is_empty() {
            return None;
        }
        let mut probe = Item::image_item(0, dib, dib_format, width, height, now_ms);
        let hash = probe.image_hash();
        if let Some(pos) = self
            .items
            .iter()
            .position(|i| i.kind == ItemKind::Image && i.image_hash() == hash)
        {
            let mut item = self.items.remove(pos);
            item.copied_at_ms = now_ms;
            item.use_count += 1;
            let id = item.id;
            self.items.insert(0, item);
            return Some(id);
        }
        probe.id = self.next_id();
        probe.storage_id = format!("{}-{}", now_ms, probe.id);
        let id = probe.id;
        self.items.insert(0, probe);
        self.trim();
        Some(id)
    }

    pub fn get(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    pub fn remove(&mut self, id: u64) -> Option<(Item, usize)> {
        let pos = self.items.iter().position(|i| i.id == id)?;
        Some((self.items.remove(pos), pos))
    }

    pub fn restore(&mut self, item: Item, index: usize) {
        if self.items.iter().any(|i| i.id == item.id) {
            return;
        }
        let at = index.min(self.items.len());
        self.items.insert(at, item);
        self.trim();
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        let item = self.items.iter_mut().find(|i| i.id == id)?;
        item.pinned = !item.pinned;
        Some(item.pinned)
    }

    fn item_matches(&self, item: &Item, keywords: &[String]) -> bool {
        if keywords.is_empty() {
            return true;
        }
        let mut hasher = DefaultHasher::new();
        item.text.hash(&mut hasher);
        item.note.hash(&mut hasher);
        item.group.hash(&mut hasher);
        (item.kind == ItemKind::Image).hash(&mut hasher);
        let hash = hasher.finish();
        let haystack = {
            let mut cache = self.search_cache.borrow_mut();
            match cache.get(&item.id) {
                Some((cached_hash, text)) if *cached_hash == hash => text.clone(),
                _ => {
                    let text = normalize_for_search(&format!(
                        "{}\n{}\n{}\n{}",
                        item.text,
                        if item.kind == ItemKind::Image {
                            "画像 image"
                        } else {
                            ""
                        },
                        item.note,
                        item.group,
                    ));
                    cache.insert(item.id, (hash, text.clone()));
                    text
                }
            }
        };
        keywords.iter().all(|k| haystack.contains(k.as_str()))
    }

    /// 表示用の一覧（id 列）。並び替え→検索（core の NFKC 正規化・空白区切り AND）→上限。
    pub fn visible_ids(&self, mode: SortMode, query: &str) -> Vec<u64> {
        let mut ordered: Vec<&Item> = match mode {
            SortMode::Snippets => {
                let mut v: Vec<&Item> = self.items.iter().filter(|i| i.pinned).collect();
                v.sort_by(|a, b| {
                    a.group
                        .cmp(&b.group)
                        .then(b.copied_at_ms.cmp(&a.copied_at_ms))
                });
                v
            }
            SortMode::Recent => {
                let (pinned, rest): (Vec<&Item>, Vec<&Item>) =
                    self.items.iter().partition(|i| i.pinned);
                pinned.into_iter().chain(rest).collect()
            }
            SortMode::Frequent => {
                let (mut pinned, mut rest): (Vec<&Item>, Vec<&Item>) =
                    self.items.iter().partition(|i| i.pinned);
                let by_use = |a: &&Item, b: &&Item| {
                    b.use_count
                        .cmp(&a.use_count)
                        .then(b.copied_at_ms.cmp(&a.copied_at_ms))
                };
                pinned.sort_by(by_use);
                rest.sort_by(by_use);
                pinned.into_iter().chain(rest).collect()
            }
        };
        let keywords = search_keywords(query);
        if !keywords.is_empty() {
            ordered.retain(|item| self.item_matches(item, &keywords));
        }
        ordered
            .into_iter()
            .take(DISPLAY_LIMIT)
            .map(|i| i.id)
            .collect()
    }

    pub fn filtered_count(&self, mode: SortMode, query: &str) -> usize {
        // 上限で切る前の件数（フッタ表示用）。visible_ids と同じ条件で数える。
        // 件数が多いときの二重走査は許容（検索はキー入力ごとだが単純な走査）。
        let keywords = search_keywords(query);
        self.items
            .iter()
            .filter(|item| mode != SortMode::Snippets || item.pinned)
            .filter(|item| self.item_matches(item, &keywords))
            .count()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QueueMode {
    Fifo,
    Lifo,
}

impl QueueMode {
    pub fn label(self) -> &'static str {
        match self {
            QueueMode::Fifo => "FIFO",
            QueueMode::Lifo => "LIFO",
        }
    }
}

/// FIFO/LIFO 連続貼り付けキュー（クリボー式）。貼る順に並ぶ。
pub struct Queue {
    pub items: Vec<Item>,
    pub index: usize,
    pub mode: QueueMode,
}

impl Queue {
    pub fn empty(mode: QueueMode) -> Self {
        Self {
            items: Vec::new(),
            index: 0,
            mode,
        }
    }

    /// 選択集合から作る。履歴は新しい順なので FIFO は逆順、LIFO はそのまま。
    pub fn from_selection(history: &History, selected: &[u64], mode: QueueMode) -> Self {
        let mut items: Vec<Item> = history
            .items
            .iter()
            .filter(|i| selected.contains(&i.id))
            .cloned()
            .collect();
        if mode == QueueMode::Fifo {
            items.reverse();
        }
        Self {
            items,
            index: 0,
            mode,
        }
    }

    /// 改行区切りテキストを1行ずつ貼るキューにする。
    pub fn from_lines(source: &Item, mode: QueueMode, first_id: u64) -> Self {
        let lines: Vec<&str> = source
            .text
            .lines()
            .map(|l| l.trim_end_matches('\r'))
            .filter(|l| !l.is_empty())
            .collect();
        let mut items: Vec<Item> = lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let mut item = Item::text_item(
                    first_id + i as u64,
                    line.to_string(),
                    source.copied_at_ms,
                );
                item.pinned = source.pinned;
                item
            })
            .collect();
        if mode == QueueMode::Lifo {
            items.reverse();
        }
        Self {
            items,
            index: 0,
            mode,
        }
    }

    /// モード中にコピーした1件を入れる。FIFO は末尾、LIFO は次に貼る位置。
    pub fn append(&mut self, item: Item) {
        match self.mode {
            QueueMode::Fifo => self.items.push(item),
            QueueMode::Lifo => {
                let at = self.index.min(self.items.len());
                self.items.insert(at, item);
            }
        }
    }

    pub fn current(&self) -> Option<&Item> {
        self.items.get(self.index)
    }

    pub fn remaining(&self) -> usize {
        self.items.len().saturating_sub(self.index)
    }

    pub fn done(&self) -> bool {
        self.index >= self.items.len()
    }

    pub fn advance(&mut self) {
        self.index = (self.index + 1).min(self.items.len());
    }

    pub fn undo(&mut self) {
        self.index = self.index.saturating_sub(1);
    }

    pub fn remove_at(&mut self, position: usize) -> bool {
        if position < self.index || position >= self.items.len() {
            return false;
        }
        self.items.remove(position);
        true
    }

    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        let in_range = |p: usize| p >= self.index && p < self.items.len();
        if !in_range(from) || !in_range(to) || from == to {
            return false;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        true
    }

    /// 残りを改行連結（画像は除いて数える）。
    pub fn join_remaining(&self) -> (String, usize, usize) {
        let rest = &self.items[self.index.min(self.items.len())..];
        let texts: Vec<&str> = rest
            .iter()
            .filter(|i| i.kind != ItemKind::Image)
            .map(|i| i.text.as_str())
            .collect();
        let skipped = rest.len() - texts.len();
        (texts.join("\n"), texts.len(), skipped)
    }
}

/// キュー表示用の短いプレビュー。
pub fn preview(item: &Item) -> String {
    if item.kind == ItemKind::Image {
        return format!("画像 {}×{}", item.image_width, item.image_height);
    }
    let first = item.text.lines().next().unwrap_or("");
    let chars: Vec<char> = first.chars().collect();
    if chars.len() > 40 {
        format!("{}…", chars[..40].iter().collect::<String>())
    } else {
        first.to_string()
    }
}

/// 定型文エディタのグループ候補（Tauri 版 datalist と同じ規則:
/// ピン留め項目のグループだけ、重複なし、名前順）。
/// core::templates::snippet_groups のシェル表現版。
pub fn snippet_group_candidates(items: &[Item]) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for item in items {
        let group = item.group.trim();
        if item.pinned && !group.is_empty() && !groups.iter().any(|g| g == group) {
            groups.push(group.to_string());
        }
    }
    groups.sort();
    groups
}

/// スクリーンリーダー向けの項目名（Tauri 版 aria-label 相当）。
/// owner-draw ListBox の項目文字列として入れ、見た目には出ない。
/// 本文先頭だけでは定型文か・何行か・まとめ選択中かが伝わらないため補う。
pub fn accessible_label(item: &Item, multi_selected: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    if item.pinned {
        parts.push("定型文".to_string());
    }
    if !item.group.trim().is_empty() {
        parts.push(format!("グループ {}", item.group.trim()));
    }
    if !item.note.trim().is_empty() {
        parts.push(format!("メモ {}", item.note.trim()));
    }
    parts.push(preview(item));
    if item.line_count() > 1 {
        parts.push(format!("{}行", item.line_count()));
    }
    if multi_selected {
        parts.push("まとめ選択中".to_string());
    }
    parts.join("、")
}

const QUICK_KEYS: &[u8] = b"123456789abcdefghijklmnopqrstuvwxyz";

/// 行の左端に出す1キー選択のキー（Alt+このキー）。
pub fn quick_key_for_index(index: usize) -> Option<char> {
    QUICK_KEYS.get(index).map(|b| *b as char)
}

/// 押されたキー（VK コード）に対応する行番号。
pub fn index_for_quick_vk(vk: u32) -> Option<usize> {
    let ch = match vk {
        0x31..=0x39 => (b'1' + (vk - 0x31) as u8) as char, // '1'..'9'
        0x41..=0x5A => (b'a' + (vk - 0x41) as u8) as char, // 'a'..'z'
        _ => return None,
    };
    QUICK_KEYS.iter().position(|b| *b as char == ch)
}

/// 相対時刻の短い表示（行の右端メタ情報用）。
pub fn format_relative_time(timestamp_ms: u64, now_ms: u64) -> String {
    let diff = now_ms.saturating_sub(timestamp_ms);
    let minutes = diff / 60_000;
    if minutes < 1 {
        "今".to_string()
    } else if minutes < 60 {
        format!("{minutes}分前")
    } else if minutes < 60 * 24 {
        format!("{}時間前", minutes / 60)
    } else if minutes < 60 * 24 * 30 {
        format!("{}日前", minutes / (60 * 24))
    } else {
        // 日付変換は core 接続後に寄せる。ここでは日数で出す。
        format!("{}日前", minutes / (60 * 24))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history_with(texts: &[&str]) -> History {
        let mut history = History::default();
        for (i, text) in texts.iter().enumerate() {
            history.add_text(text, 1_000 + i as u64);
        }
        history
    }

    #[test]
    fn search_absorbs_fullwidth_and_halfwidth_variants() {
        // シェル検索も core と同じ NFKC 正規化を通す（全角⇔半角・半角カナ）
        let history = history_with(&["ABC会議メモ", "カタカナのメモ", "関係ない"]);
        assert_eq!(
            history.visible_ids(SortMode::Recent, "ａｂｃ").len(),
            1,
            "全角小文字クエリで半角大文字本文に当たる"
        );
        assert_eq!(
            history.visible_ids(SortMode::Recent, "ｶﾀｶﾅ").len(),
            1,
            "半角カナクエリで全角カナ本文に当たる"
        );
        assert_eq!(history.filtered_count(SortMode::Recent, "ＡＢＣ"), 1);
    }

    #[test]
    fn search_matches_note_group_and_image_label() {
        let mut history = history_with(&["本文だけ"]);
        history.items[0].pinned = true;
        history.items[0].group = "連絡".into();
        history.items[0].note = "朝の挨拶".into();
        assert_eq!(history.visible_ids(SortMode::Snippets, "連絡").len(), 1);
        assert_eq!(history.visible_ids(SortMode::Snippets, "挨拶").len(), 1);
        history.add_image(vec![1, 2, 3], 8, 10, 10, 2_000);
        assert_eq!(history.visible_ids(SortMode::Recent, "画像").len(), 1);
        assert_eq!(history.visible_ids(SortMode::Recent, "image").len(), 1);
    }

    #[test]
    fn search_cache_follows_edits() {
        let mut history = history_with(&["古い本文"]);
        assert_eq!(history.visible_ids(SortMode::Recent, "古い").len(), 1);
        history.items[0].text = "新しい本文".into();
        assert_eq!(history.visible_ids(SortMode::Recent, "古い").len(), 0);
        assert_eq!(history.visible_ids(SortMode::Recent, "新しい").len(), 1);
    }

    #[test]
    fn group_candidates_only_pinned_unique_sorted() {
        let mut history = history_with(&["a", "b", "c", "d", "e"]);
        // items は新しい順: e d c b a
        history.items[0].group = "通常側".into(); // 未ピン留めは候補に出ない
        history.items[1].pinned = true;
        history.items[1].group = "連絡".into();
        history.items[2].pinned = true;
        history.items[2].group = "住所".into();
        history.items[3].pinned = true;
        history.items[3].group = "連絡".into(); // 重複は1つ
        history.items[4].pinned = true;
        history.items[4].group = "  ".into(); // 空白だけは出ない
        assert_eq!(
            snippet_group_candidates(&history.items),
            ["住所", "連絡"]
        );
        assert!(snippet_group_candidates(&[]).is_empty());
    }

    #[test]
    fn accessible_label_carries_kind_group_note_and_selection() {
        let mut history = history_with(&["一行目\n二行目"]);
        assert_eq!(accessible_label(&history.items[0], false), "一行目、2行");
        history.items[0].pinned = true;
        history.items[0].group = "連絡".into();
        history.items[0].note = "朝の挨拶".into();
        assert_eq!(
            accessible_label(&history.items[0], true),
            "定型文、グループ 連絡、メモ 朝の挨拶、一行目、2行、まとめ選択中"
        );
        history.add_image(vec![1], 8, 800, 600, 2_000);
        assert_eq!(accessible_label(&history.items[0], false), "画像 800×600");
    }

    #[test]
    fn new_items_get_stable_storage_id() {
        let mut history = History::default();
        let id = history.add_text("保存ID", 1_700_000_000_000).unwrap();
        let item = history.get(id).unwrap();
        assert_eq!(item.storage_id, format!("1700000000000-{id}"));
        // 再コピーで先頭へ移っても保存IDは変わらない（CLIのidが安定する）
        history.add_text("別の本文", 1_700_000_001_000);
        history.add_text("保存ID", 1_700_000_002_000);
        assert_eq!(history.items[0].storage_id, format!("1700000000000-{id}"));
    }
}

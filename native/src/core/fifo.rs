//! FIFO/LIFO連続貼り付け（クリボー式） (`fifo.ts` の移植)。
//! モード開始→順にコピーして集める→Ctrl+Vを押すたびに1件ずつ貼る。
//! Windows版は低レベルフックがモード中だけCtrl+Vを横取りする。
//! 間違えたら1件戻せる（undo）。undoはキューの位置を戻すだけで、
//! 貼り付け先に入った文字は消さない。
//!
//! TS 版との差分: 純粋関数で新しいキューを返す代わりに、
//! `&mut self` のメソッドで状態を進める (UI 側が1つのキューを保持する
//! 形に合わせた)。順序・境界の仕様は同一。

use super::history::HistoryItem;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueMode {
    /// コピーした順
    Fifo,
    /// コピーと逆順
    Lifo,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FifoQueue {
    /// 貼る順に並んだ項目のスナップショット
    pub items: Vec<HistoryItem>,
    /// 次に貼る項目の位置。items.len() なら完了
    pub index: usize,
    pub mode: QueueMode,
}

impl FifoQueue {
    /// 選択集合からキューを作る。履歴は新しい順に並んでいるため、
    /// FIFO（コピーした順）はその逆順、LIFOはそのままの順になる。
    /// 画像もキューに入れられる。
    pub fn start(items: &[HistoryItem], selected_ids: &HashSet<String>, mode: QueueMode) -> Self {
        let mut selected: Vec<HistoryItem> = items
            .iter()
            .filter(|item| selected_ids.contains(&item.id))
            .cloned()
            .collect();
        if mode == QueueMode::Fifo {
            selected.reverse();
        }
        FifoQueue { items: selected, index: 0, mode }
    }

    pub fn start_fifo(items: &[HistoryItem], selected_ids: &HashSet<String>) -> Self {
        Self::start(items, selected_ids, QueueMode::Fifo)
    }

    pub fn start_lifo(items: &[HistoryItem], selected_ids: &HashSet<String>) -> Self {
        Self::start(items, selected_ids, QueueMode::Lifo)
    }

    /// 空のキュー（モード開始してからコピーで集める用）。
    pub fn empty(mode: QueueMode) -> Self {
        FifoQueue { items: Vec::new(), index: 0, mode }
    }

    /// モード中にコピーした1件をキューへ入れる。
    /// FIFOは末尾（貼る順の最後）、LIFOは次に貼る位置（直近コピーが先）。
    pub fn append(&mut self, item: HistoryItem) {
        match self.mode {
            QueueMode::Fifo => self.items.push(item),
            QueueMode::Lifo => self.items.insert(self.index, item),
        }
    }

    /// 途中編集: 残り（未貼り付け）の項目を削除する。貼り済みは消せない。
    pub fn remove_item(&mut self, position: usize) {
        if position < self.index || position >= self.items.len() {
            return;
        }
        self.items.remove(position);
    }

    /// 途中編集: 残りの範囲内で並び替える。範囲外の移動は無効。
    pub fn move_item(&mut self, from: usize, to: usize) {
        let in_range = |p: usize| p >= self.index && p < self.items.len();
        if !in_range(from) || !in_range(to) || from == to {
            return;
        }
        let moved = self.items.remove(from);
        self.items.insert(to, moved);
    }

    /// 連結: 残りを改行連結する。画像は連結できないので除いて数える。
    pub fn join_remaining(&self) -> JoinRemaining {
        let rest = &self.items[self.index.min(self.items.len())..];
        let texts: Vec<&str> = rest
            .iter()
            .filter(|item| !item.is_image())
            .map(|item| item.text.as_str())
            .collect();
        JoinRemaining {
            text: texts.join("\n"),
            count: texts.len(),
            skipped: rest.len() - texts.len(),
        }
    }

    pub fn current(&self) -> Option<&HistoryItem> {
        self.items.get(self.index)
    }

    /// 残り件数（次に貼る1件を含む）。
    pub fn remaining(&self) -> usize {
        self.items.len().saturating_sub(self.index)
    }

    pub fn done(&self) -> bool {
        self.index >= self.items.len()
    }

    /// 1件貼ったので次へ進む。完了後に呼んでも進みすぎない。
    pub fn advance(&mut self) {
        self.index = (self.index + 1).min(self.items.len());
    }

    /// 1件戻す。先頭では戻らない。
    pub fn undo(&mut self) {
        self.index = self.index.saturating_sub(1);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRemaining {
    pub text: String,
    pub count: usize,
    pub skipped: usize,
}

/// 改行区切りを1行ずつに分ける。CRLF/CR/LF対応、空行は飛ばす。
pub fn split_lines(text: &str) -> Vec<String> {
    text.split("\r\n")
        .flat_map(|part| part.split(['\r', '\n']))
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// 複数行テキストを1行ずつ貼るキューにする（クリボーの改行区切り貼り付け）。
pub fn queue_from_lines(item: &HistoryItem, mode: QueueMode) -> FifoQueue {
    let lines = split_lines(&item.text);
    let mut items: Vec<HistoryItem> = lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| HistoryItem {
            id: format!("{}-line-{i}", item.id),
            text: line,
            copied_at: item.copied_at,
            use_count: 1,
            // 定型文の行は定型文のまま（貼る時にマクロ展開するため）
            pinned: item.pinned,
            ..HistoryItem::new_text("", "", 0)
        })
        .collect();
    if mode == QueueMode::Lifo {
        items.reverse();
    }
    FifoQueue { items, index: 0, mode }
}

/// キュー表示用の短いプレビュー。
pub fn fifo_preview(item: &HistoryItem) -> String {
    if item.is_image() {
        let w = item.image_width.map(|v| v.to_string()).unwrap_or_else(|| "?".into());
        let h = item.image_height.map(|v| v.to_string()).unwrap_or_else(|| "?".into());
        return format!("画像 {w}×{h}");
    }
    let first_line = item.text.split('\n').next().unwrap_or("");
    // コードポイント単位で切る（絵文字のサロゲートペアを割らない）
    let chars: Vec<char> = first_line.chars().collect();
    if chars.len() > 40 {
        format!("{}…", chars[..40].iter().collect::<String>())
    } else {
        first_line.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::super::history::ItemKind;
    use super::*;

    fn item(id: &str, text: &str, copied_at: i64) -> HistoryItem {
        HistoryItem::new_text(id, text, copied_at)
    }

    // 履歴は新しい順
    fn history() -> Vec<HistoryItem> {
        vec![item("c", "3番目", 300), item("b", "2番目", 200), item("a", "1番目", 100)]
    }

    fn sel(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    fn ids(queue: &FifoQueue) -> Vec<&str> {
        queue.items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn start_fifo_oldest_first() {
        let queue = FifoQueue::start_fifo(&history(), &sel(&["a", "b", "c"]));
        assert_eq!(ids(&queue), ["a", "b", "c"]);
        assert_eq!(queue.current().map(|i| i.text.as_str()), Some("1番目"));
        assert_eq!(queue.remaining(), 3);
    }

    #[test]
    fn start_fifo_only_selected() {
        let queue = FifoQueue::start_fifo(&history(), &sel(&["c"]));
        assert_eq!(ids(&queue), ["c"]);
    }

    #[test]
    fn advance_until_done_and_not_beyond() {
        let mut queue = FifoQueue::start_fifo(&history(), &sel(&["a", "b"]));
        queue.advance();
        assert_eq!(queue.current().map(|i| i.id.as_str()), Some("b"));
        queue.advance();
        assert!(queue.done());
        assert_eq!(queue.current(), None);
        assert_eq!(queue.remaining(), 0);
        // 完了後に進めても壊れない
        queue.advance();
        assert_eq!(queue.index, 2);
    }

    #[test]
    fn undo_goes_back_and_stops_at_head() {
        let mut queue = FifoQueue::start_fifo(&history(), &sel(&["a", "b", "c"]));
        queue.undo();
        assert_eq!(queue.index, 0);
        queue.advance();
        queue.advance();
        queue.undo();
        assert_eq!(queue.current().map(|i| i.id.as_str()), Some("b"));
    }

    #[test]
    fn preview_truncates_long_line_and_shows_image_size() {
        let long = item("x", &"あ".repeat(50), 0);
        assert_eq!(fifo_preview(&long).chars().count(), 41);
        let image = HistoryItem {
            kind: ItemKind::Image,
            image_width: Some(800),
            image_height: Some(600),
            ..item("i", "", 0)
        };
        assert_eq!(fifo_preview(&image), "画像 800×600");
    }

    #[test]
    fn start_lifo_newest_first() {
        let queue = FifoQueue::start_lifo(&history(), &sel(&["a", "b", "c"]));
        assert_eq!(queue.mode, QueueMode::Lifo);
        assert_eq!(ids(&queue), ["c", "b", "a"]);
    }

    #[test]
    fn start_queue_switches_order_by_mode() {
        assert_eq!(
            ids(&FifoQueue::start(&history(), &sel(&["a", "c"]), QueueMode::Fifo)),
            ["a", "c"]
        );
        assert_eq!(
            ids(&FifoQueue::start(&history(), &sel(&["a", "c"]), QueueMode::Lifo)),
            ["c", "a"]
        );
    }

    #[test]
    fn append_fifo_tail_lifo_head() {
        let mut fifo = FifoQueue::empty(QueueMode::Fifo);
        fifo.append(item("a", "1", 100));
        fifo.append(item("b", "2", 200));
        assert_eq!(ids(&fifo), ["a", "b"]);

        let mut lifo = FifoQueue::empty(QueueMode::Lifo);
        lifo.append(item("a", "1", 100));
        lifo.append(item("b", "2", 200));
        assert_eq!(ids(&lifo), ["b", "a"]);
    }

    #[test]
    fn append_after_advance() {
        let mut fifo = FifoQueue::start_fifo(&history(), &sel(&["a", "b"]));
        fifo.advance();
        fifo.append(item("z", "9", 900));
        assert_eq!(ids(&fifo), ["a", "b", "z"]);

        let mut lifo = FifoQueue::start_lifo(&history(), &sel(&["a", "b"]));
        lifo.advance();
        lifo.append(item("z", "9", 900));
        assert_eq!(ids(&lifo), ["b", "z", "a"]);
    }

    #[test]
    fn remove_remaining_only() {
        let mut queue = FifoQueue::start_fifo(&history(), &sel(&["a", "b", "c"]));
        queue.advance();
        let mut removed = queue.clone();
        removed.remove_item(2);
        assert_eq!(ids(&removed), ["a", "b"]);
        // 貼り済み・範囲外は無効 (TS 版は同一オブジェクトを返す)
        let before = queue.clone();
        queue.remove_item(0);
        assert_eq!(queue, before);
        queue.remove_item(99);
        assert_eq!(queue, before);
    }

    #[test]
    fn move_within_remaining_only() {
        let mut queue = FifoQueue::start_fifo(&history(), &sel(&["a", "b", "c"]));
        queue.move_item(2, 0);
        assert_eq!(ids(&queue), ["c", "a", "b"]);

        let mut advanced = FifoQueue::start_fifo(&history(), &sel(&["a", "b", "c"]));
        advanced.advance();
        let before = advanced.clone();
        advanced.move_item(2, 0);
        assert_eq!(advanced, before);

        let mut queue = FifoQueue::start_fifo(&history(), &sel(&["a", "b", "c"]));
        let before = queue.clone();
        queue.move_item(0, 99);
        assert_eq!(queue, before);
    }

    #[test]
    fn join_remaining_counts_images_as_skipped() {
        let mut queue = FifoQueue::start_fifo(&history(), &sel(&["a", "b", "c"]));
        queue.advance();
        assert_eq!(
            queue.join_remaining(),
            JoinRemaining { text: "2番目\n3番目".into(), count: 2, skipped: 0 }
        );
        let mut with_image = FifoQueue::empty(QueueMode::Fifo);
        with_image.append(HistoryItem { kind: ItemKind::Image, ..item("i", "", 0) });
        assert_eq!(
            with_image.join_remaining(),
            JoinRemaining { text: String::new(), count: 0, skipped: 1 }
        );
    }

    #[test]
    fn split_lines_handles_crlf_cr_lf_and_blanks() {
        assert_eq!(split_lines("甲\r\n乙\r丙\n\n丁\n"), ["甲", "乙", "丙", "丁"]);
        assert_eq!(split_lines("単一行"), ["単一行"]);
        assert!(split_lines("\n\n").is_empty());
    }

    #[test]
    fn queue_from_lines_fifo_and_lifo() {
        let src = item("m", "甲\n乙\n丙", 100);
        let fifo = queue_from_lines(&src, QueueMode::Fifo);
        assert_eq!(
            fifo.items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
            ["甲", "乙", "丙"]
        );
        let lifo = queue_from_lines(&src, QueueMode::Lifo);
        assert_eq!(
            lifo.items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(),
            ["丙", "乙", "甲"]
        );
        assert_ne!(fifo.items[0].id, fifo.items[1].id);
    }

    #[test]
    fn queue_from_lines_keeps_pinned() {
        let src = HistoryItem { pinned: true, ..item("m", "{{date}}\n{{time}}", 100) };
        assert!(queue_from_lines(&src, QueueMode::Fifo).items.iter().all(|i| i.pinned));
        let plain = item("m", "甲\n乙", 100);
        assert!(queue_from_lines(&plain, QueueMode::Fifo).items.iter().all(|i| !i.pinned));
    }
}

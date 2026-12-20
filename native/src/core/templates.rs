//! 定型文の作成・編集・CSV入出力 (`templates.ts` の移植)。
//!
//! TS 版との差分:
//! - `now` は引数注入。グループ名の並びは `localeCompare('ja')` の
//!   代わりにコードポイント順 (history と同じ)。
//! - Shift_JIS 復号は `encoding_rs` (TextDecoder と同じ WHATWG 仕様)。

use super::history::{sort_history, HistoryItem, SortMode};
use std::sync::atomic::{AtomicU64, Ordering};

/// 定型文の下書き。グループ・メモは任意、本文が本体。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnippetDraft {
    pub group: Option<String>,
    pub note: Option<String>,
    pub text: String,
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn next_id(now: i64) -> String {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    format!("snippet-{now}-{n}")
}

fn normalize(draft: &SnippetDraft) -> SnippetDraft {
    let clean = |v: &Option<String>| -> Option<String> {
        v.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    SnippetDraft {
        group: clean(&draft.group),
        note: clean(&draft.note),
        text: draft.text.clone(),
    }
}

/// 定型文を新規作成する。同じ本文が履歴にあれば重複させず、
/// その項目を定型文化してグループ・メモを更新する（使用回数は保つ）。
/// 本文が空白だけなら何もしない。
pub fn create_snippet(items: &[HistoryItem], draft: &SnippetDraft, now: i64) -> Vec<HistoryItem> {
    if draft.text.trim().is_empty() {
        return items.to_vec();
    }
    let SnippetDraft { group, note, text } = normalize(draft);
    if let Some(existing) = items.iter().find(|item| item.text == text && !item.is_image()) {
        let existing_id = existing.id.clone();
        return items
            .iter()
            .map(|item| {
                if item.id == existing_id {
                    HistoryItem {
                        pinned: true,
                        group: group.clone(),
                        note: note.clone(),
                        ..item.clone()
                    }
                } else {
                    item.clone()
                }
            })
            .collect();
    }
    let head = HistoryItem {
        id: next_id(now),
        text,
        copied_at: now,
        use_count: 1,
        pinned: true,
        group,
        note,
        ..HistoryItem::new_text("", "", 0)
    };
    let mut next = Vec::with_capacity(items.len() + 1);
    next.push(head);
    next.extend(items.iter().cloned());
    next
}

/// 定型文を編集する（本文・グループ・メモ）。編集した項目は定型文のまま。
/// 新しい本文が別項目と重なる場合は、その別項目を取り除いて1件に統合する。
/// 本文が空白だけ、または対象がなければ何もしない。
pub fn update_snippet(items: &[HistoryItem], id: &str, draft: &SnippetDraft) -> Vec<HistoryItem> {
    if draft.text.trim().is_empty() {
        return items.to_vec();
    }
    if !items.iter().any(|item| item.id == id) {
        return items.to_vec();
    }
    let SnippetDraft { group, note, text } = normalize(draft);
    items
        .iter()
        .filter(|item| item.id == id || item.text != text || item.is_image())
        .map(|item| {
            if item.id == id {
                HistoryItem {
                    text: text.clone(),
                    pinned: true,
                    group: group.clone(),
                    note: note.clone(),
                    ..item.clone()
                }
            } else {
                item.clone()
            }
        })
        .collect()
}

/// 定型文で使われているグループ名の一覧（入力候補用）。
pub fn snippet_groups(items: &[HistoryItem]) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    for item in items {
        if item.pinned {
            if let Some(group) = &item.group {
                if !groups.contains(group) {
                    groups.push(group.clone());
                }
            }
        }
    }
    groups.sort();
    groups
}

/// CSVのバイト列を文字列にする。UTF-8として厳密に読めればUTF-8、
/// 読めなければShift_JISとして読む（クリボー等Windows由来のCSV対策）。
pub fn decode_csv_bytes(bytes: &[u8]) -> String {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => encoding_rs::SHIFT_JIS.decode(bytes).0.into_owned(),
    };
    text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_string()
}

/// RFC 4180寄りのCSVパーサ。引用符内のカンマ・改行・二重引用符に対応。
fn parse_csv_rows(text: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut field_started = false;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if in_quotes {
            if ch == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    field.push('"');
                    i += 1;
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' && !field_started {
            in_quotes = true;
            field_started = true;
        } else if ch == ',' {
            row.push(std::mem::take(&mut field));
            field_started = false;
        } else if ch == '\n' || ch == '\r' {
            if ch == '\r' && chars.get(i + 1) == Some(&'\n') {
                i += 1;
            }
            row.push(std::mem::take(&mut field));
            field_started = false;
            rows.push(std::mem::take(&mut row));
        } else {
            field.push(ch);
            field_started = true;
        }
        i += 1;
    }
    if field_started || !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

const HEADER_CELLS: [&str; 7] = ["グループ", "グループ名", "メモ", "本文", "group", "note", "text"];

pub struct ParsedTemplatesCsv {
    pub rows: Vec<SnippetDraft>,
    pub skipped: usize,
}

/// 定型文CSVを読む。列は グループ名,メモ,本文（クリボー形式を参考）。
/// 2列はメモ,本文、1列は本文として読み、4列目以降は本文の一部としてつなぐ。
/// ヘッダ行と空行は飛ばし、本文が空の行は skipped に数える。
pub fn parse_templates_csv(text: &str) -> ParsedTemplatesCsv {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut rows = Vec::new();
    let mut skipped = 0usize;
    let mut seen_content = false;
    for cells in parse_csv_rows(text) {
        if cells.iter().all(|cell| cell.trim().is_empty()) {
            continue;
        }
        let is_first_row = !seen_content;
        seen_content = true;
        if is_first_row
            && cells.len() >= 2
            && cells
                .iter()
                .all(|cell| HEADER_CELLS.contains(&cell.trim().to_lowercase().as_str()))
        {
            continue;
        }
        let (group, note, body) = if cells.len() >= 3 {
            (
                Some(cells[0].clone()),
                Some(cells[1].clone()),
                cells[2..].join(","),
            )
        } else if cells.len() == 2 {
            (None, Some(cells[0].clone()), cells[1].clone())
        } else {
            (None, None, cells[0].clone())
        };
        if body.trim().is_empty() {
            skipped += 1;
            continue;
        }
        rows.push(normalize(&SnippetDraft { group, note, text: body }));
    }
    ParsedTemplatesCsv { rows, skipped }
}

pub struct ImportResult {
    pub items: Vec<HistoryItem>,
    pub added: usize,
    pub updated: usize,
}

/// CSVで読んだ定型文を履歴へ取り込む。同じ本文は更新、なければ追加。
/// 定型文ビューはグループ順→新しい順のため、ファイルで上にある行ほど
/// 新しい扱いにして、ファイルの並びが画面でも保たれるようにする。
pub fn import_templates(
    items: &[HistoryItem],
    rows: &[SnippetDraft],
    now: i64,
) -> ImportResult {
    let mut next = items.to_vec();
    let mut added = 0usize;
    let mut updated = 0usize;
    for (index, row) in rows.iter().enumerate() {
        if row.text.trim().is_empty() {
            continue;
        }
        let exists = next.iter().any(|item| item.text == row.text && !item.is_image());
        next = create_snippet(&next, row, now + (rows.len() - index) as i64);
        if exists {
            updated += 1;
        } else {
            added += 1;
        }
    }
    ImportResult { items: next, added, updated }
}

fn escape_csv_field(value: &str) -> String {
    if value.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// 定型文だけを グループ,メモ,本文 のCSVにする（定型文ビューの並び順）。
pub fn templates_to_csv(items: &[HistoryItem]) -> String {
    let mut lines = vec!["グループ,メモ,本文".to_string()];
    for item in sort_history(items, SortMode::Snippets) {
        if item.is_image() {
            continue;
        }
        lines.push(
            [
                item.group.as_deref().unwrap_or(""),
                item.note.as_deref().unwrap_or(""),
                item.text.as_str(),
            ]
            .iter()
            .map(|v| escape_csv_field(v))
            .collect::<Vec<_>>()
            .join(","),
        );
    }
    lines.join("\r\n") + "\r\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str) -> HistoryItem {
        HistoryItem { id: text.to_string(), copied_at: 1000, ..HistoryItem::new_text(text, text, 1000) }
    }

    fn draft(group: Option<&str>, note: Option<&str>, text: &str) -> SnippetDraft {
        SnippetDraft {
            group: group.map(str::to_string),
            note: note.map(str::to_string),
            text: text.to_string(),
        }
    }

    // --- 定型文の作成と編集 ---

    #[test]
    fn create_snippet_goes_to_head_pinned() {
        let items = vec![item("履歴")];
        let next = create_snippet(
            &items,
            &draft(Some("連絡"), Some("挨拶"), "お世話になっております"),
            2000,
        );
        assert_eq!(next[0].text, "お世話になっております");
        assert!(next[0].pinned);
        assert_eq!(next[0].group.as_deref(), Some("連絡"));
        assert_eq!(next[0].note.as_deref(), Some("挨拶"));
        assert_eq!(next.len(), 2);
    }

    #[test]
    fn create_snippet_blank_text_noop() {
        let items = vec![item("履歴")];
        assert_eq!(create_snippet(&items, &draft(None, None, "  \n "), 2000), items);
    }

    #[test]
    fn create_snippet_existing_text_updates_meta_keeps_count() {
        let items = vec![HistoryItem { use_count: 3, ..item("同じ文") }];
        let next = create_snippet(&items, &draft(Some("連絡"), None, "同じ文"), 2000);
        assert_eq!(next.len(), 1);
        assert!(next[0].pinned);
        assert_eq!(next[0].group.as_deref(), Some("連絡"));
        assert_eq!(next[0].use_count, 3);
    }

    #[test]
    fn update_snippet_changes_fields_and_clears_empty_meta() {
        let items = vec![HistoryItem {
            id: "a".into(),
            pinned: true,
            group: Some("旧".into()),
            note: Some("旧メモ".into()),
            ..item("旧本文")
        }];
        let next = update_snippet(&items, "a", &draft(Some(""), Some("新メモ"), "新本文"));
        assert_eq!(next[0].text, "新本文");
        assert_eq!(next[0].note.as_deref(), Some("新メモ"));
        assert!(next[0].pinned);
        assert_eq!(next[0].group, None);
    }

    #[test]
    fn update_snippet_merges_duplicate_body() {
        let items = vec![
            HistoryItem { id: "a".into(), pinned: true, ..item("編集中") },
            HistoryItem { id: "b".into(), ..item("既にある文") },
        ];
        let next = update_snippet(&items, "a", &draft(None, None, "既にある文"));
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].id, "a");
    }

    #[test]
    fn snippet_groups_only_pinned_unique() {
        let items = vec![
            HistoryItem { pinned: true, group: Some("連絡".into()), ..item("1") },
            HistoryItem { pinned: true, group: Some("連絡".into()), ..item("2") },
            HistoryItem { pinned: true, group: Some("住所".into()), ..item("3") },
            HistoryItem { group: Some("履歴側".into()), ..item("4") },
            HistoryItem { pinned: true, ..item("5") },
        ];
        assert_eq!(snippet_groups(&items), ["住所", "連絡"]);
    }

    // --- CSV取り込み ---

    #[test]
    fn parse_csv_three_columns_skips_header() {
        let parsed = parse_templates_csv(
            "グループ,メモ,本文\n連絡,挨拶,お世話になっております\n住所,,東京都千代田区\n",
        );
        assert_eq!(
            parsed.rows,
            [
                draft(Some("連絡"), Some("挨拶"), "お世話になっております"),
                draft(Some("住所"), None, "東京都千代田区"),
            ]
        );
        assert_eq!(parsed.skipped, 0);
    }

    #[test]
    fn parse_csv_quoted_commas_newlines_and_quotes() {
        let parsed = parse_templates_csv(
            "連絡,複数行,\"一行目,カンマ入り\n二行目\"\"引用\"\"\"\r\n,メモだけ,本文です\r\n",
        );
        assert_eq!(
            parsed.rows,
            [
                draft(Some("連絡"), Some("複数行"), "一行目,カンマ入り\n二行目\"引用\""),
                draft(None, Some("メモだけ"), "本文です"),
            ]
        );
    }

    #[test]
    fn parse_csv_two_and_one_columns_and_skipped() {
        let parsed = parse_templates_csv("挨拶,こんにちは\n本文だけの行\n連絡,メモ,\n\n");
        assert_eq!(
            parsed.rows,
            [
                draft(None, Some("挨拶"), "こんにちは"),
                draft(None, None, "本文だけの行"),
            ]
        );
        assert_eq!(parsed.skipped, 1);
    }

    #[test]
    fn parse_csv_extra_columns_join_into_body() {
        let parsed = parse_templates_csv("連絡,メモ,本文,続き");
        assert_eq!(parsed.rows, [draft(Some("連絡"), Some("メモ"), "本文,続き")]);
    }

    #[test]
    fn decode_csv_bytes_utf8_and_shift_jis_and_bom() {
        let utf8 = "\u{FEFF}連絡,挨拶,本文".as_bytes();
        assert_eq!(decode_csv_bytes(utf8), "連絡,挨拶,本文");
        // 「連絡,挨拶,本文」のShift_JISバイト列
        let sjis: [u8; 14] = [
            0x98, 0x41, 0x97, 0x8d, 0x2c, 0x88, 0xa5, 0x8e, 0x41, 0x2c, 0x96, 0x7b, 0x95, 0xb6,
        ];
        assert_eq!(decode_csv_bytes(&sjis), "連絡,挨拶,本文");
    }

    #[test]
    fn import_templates_counts_and_keeps_file_order() {
        let items = vec![HistoryItem { id: "old".into(), copied_at: 500, ..item("既存の文") }];
        let rows = vec![
            draft(Some("連絡"), None, "一つ目"),
            draft(Some("連絡"), Some("更新"), "既存の文"),
            draft(Some("連絡"), None, "二つ目"),
        ];
        let result = import_templates(&items, &rows, 10000);
        assert_eq!(result.added, 2);
        assert_eq!(result.updated, 1);
        let pinned: Vec<&HistoryItem> = result.items.iter().filter(|i| i.pinned).collect();
        assert_eq!(pinned.len(), 3);
        let first = pinned.iter().find(|i| i.text == "一つ目").unwrap();
        let second = pinned.iter().find(|i| i.text == "二つ目").unwrap();
        // 定型文ビューは新しい順なので、ファイルで上にある行ほど新しい扱いにする
        assert!(first.copied_at > second.copied_at);
        let old = pinned.iter().find(|i| i.id == "old").unwrap();
        assert_eq!(old.note.as_deref(), Some("更新"));
    }

    // --- CSV書き出し ---

    #[test]
    fn templates_to_csv_only_snippets_with_quoting() {
        let items = vec![
            item("履歴は出ない"),
            HistoryItem {
                pinned: true,
                group: Some("連絡".into()),
                note: Some("メモ,カンマ".into()),
                ..item("改行\n入り")
            },
            HistoryItem { pinned: true, ..item("普通の文") },
        ];
        assert_eq!(
            templates_to_csv(&items),
            "グループ,メモ,本文\r\n,,普通の文\r\n連絡,\"メモ,カンマ\",\"改行\n入り\"\r\n"
        );
    }

    #[test]
    fn csv_round_trip() {
        let items = vec![
            HistoryItem {
                pinned: true,
                group: Some("連絡".into()),
                note: Some("挨拶".into()),
                ..item("一行目\n二行目\"引用\"")
            },
            HistoryItem { pinned: true, group: Some("住所".into()), ..item("住所です") },
        ];
        let parsed = parse_templates_csv(&templates_to_csv(&items));
        assert_eq!(parsed.skipped, 0);
        assert_eq!(
            parsed.rows,
            [
                draft(Some("住所"), None, "住所です"),
                draft(Some("連絡"), Some("挨拶"), "一行目\n二行目\"引用\""),
            ]
        );
    }
}

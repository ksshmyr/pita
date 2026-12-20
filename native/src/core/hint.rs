//! 説明表示の段階的開示（任天堂方式） (`hint.ts` の移植)。
//! 説明は一度見せたら減らし、文脈が変わった時（FIFO開始・定型文ビュー）
//! だけ、その文脈の説明を一度だけ出す。同じ説明を繰り返さない。

use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HintContext {
    First,
    Fifo,
    Snippets,
}

pub const HINT_CONTEXTS: [HintContext; 3] =
    [HintContext::First, HintContext::Fifo, HintContext::Snippets];

impl HintContext {
    pub fn as_str(&self) -> &'static str {
        match self {
            HintContext::First => "first",
            HintContext::Fifo => "fifo",
            HintContext::Snippets => "snippets",
        }
    }

    pub fn from_str(value: &str) -> Option<HintContext> {
        HINT_CONTEXTS.iter().find(|c| c.as_str() == value).copied()
    }

    pub fn text(&self) -> &'static str {
        match self {
            HintContext::First => "タイプで検索 · ↑↓+Enterで貼る · 設定はCtrl+,",
            HintContext::Fifo => "Ctrl+Vで1件ずつ貼る · Escで終了",
            HintContext::Snippets => "定型文: Enterで貼る · F2で編集",
        }
    }
}

/// 初回ヒントは、閉じなくても5回使ったら役目を終える
pub const FIRST_HINT_USE_LIMIT: u32 = 5;

pub fn parse_seen_hints(raw: Option<&str>, legacy_first_done: bool) -> HashSet<HintContext> {
    let mut seen = HashSet::new();
    if legacy_first_done {
        seen.insert(HintContext::First);
    }
    let Some(raw) = raw.filter(|s| !s.is_empty()) else {
        return seen;
    };
    // 壊れた保存値は未読として扱う（説明が一度多く出るだけ）
    if let Ok(serde_json::Value::Array(values)) = serde_json::from_str::<serde_json::Value>(raw) {
        for value in values {
            if let Some(context) = value.as_str().and_then(HintContext::from_str) {
                seen.insert(context);
            }
        }
    }
    seen
}

pub fn serialize_seen_hints(seen: &HashSet<HintContext>) -> String {
    let values: Vec<&str> = HINT_CONTEXTS
        .iter()
        .filter(|context| seen.contains(context))
        .map(|context| context.as_str())
        .collect();
    serde_json::to_string(&values).unwrap()
}

pub fn mark_hint_seen(
    seen: &HashSet<HintContext>,
    context: HintContext,
) -> HashSet<HintContext> {
    let mut next = seen.clone();
    next.insert(context);
    next
}

pub fn should_show_hint(
    context: HintContext,
    seen: &HashSet<HintContext>,
    use_count: u32,
) -> bool {
    if seen.contains(&context) {
        return false;
    }
    if context == HintContext::First && use_count >= FIRST_HINT_USE_LIMIT {
        return false;
    }
    true
}

pub struct ActiveHintInput<'a> {
    pub queue_active: bool,
    pub snippets_view: bool,
    pub seen: &'a HashSet<HintContext>,
    pub use_count: u32,
}

/// 今の文脈で出す説明を1つ決める。
/// 文脈が変わった直後（FIFO中・定型文ビュー）を初回説明より優先する。
pub fn active_hint_context(input: &ActiveHintInput) -> Option<HintContext> {
    let mut candidates = Vec::new();
    if input.queue_active {
        candidates.push(HintContext::Fifo);
    }
    if input.snippets_view {
        candidates.push(HintContext::Snippets);
    }
    candidates.push(HintContext::First);
    candidates
        .into_iter()
        .find(|context| should_show_hint(*context, input.seen, input.use_count))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(
        queue_active: bool,
        snippets_view: bool,
        seen: &HashSet<HintContext>,
        use_count: u32,
    ) -> ActiveHintInput<'_> {
        ActiveHintInput { queue_active, snippets_view, seen, use_count }
    }

    #[test]
    fn first_hint_shows_until_closed() {
        let seen = parse_seen_hints(None, false);
        assert!(should_show_hint(HintContext::First, &seen, 0));
        let closed = mark_hint_seen(&seen, HintContext::First);
        assert!(!should_show_hint(HintContext::First, &closed, 0));
    }

    #[test]
    fn first_hint_expires_after_five_uses() {
        let seen = parse_seen_hints(None, false);
        assert!(should_show_hint(HintContext::First, &seen, 4));
        assert!(!should_show_hint(HintContext::First, &seen, 5));
    }

    #[test]
    fn legacy_first_done_is_carried_over() {
        let seen = parse_seen_hints(None, true);
        assert!(seen.contains(&HintContext::First));
        assert!(!seen.contains(&HintContext::Fifo));
    }

    #[test]
    fn broken_saved_values_and_unknown_contexts_ignored() {
        assert_eq!(parse_seen_hints(Some("{壊れた"), false).len(), 0);
        assert_eq!(
            parse_seen_hints(Some(r#"["fifo","unknown",42]"#), false),
            HashSet::from([HintContext::Fifo])
        );
        assert_eq!(parse_seen_hints(Some(r#"{"fifo":true}"#), false).len(), 0);
    }

    #[test]
    fn serialize_round_trip() {
        let seen = mark_hint_seen(
            &mark_hint_seen(&HashSet::new(), HintContext::Snippets),
            HintContext::First,
        );
        assert_eq!(parse_seen_hints(Some(&serialize_seen_hints(&seen)), false), seen);
    }

    #[test]
    fn context_hint_shows_once_on_context_change() {
        let first_done = parse_seen_hints(Some(r#"["first"]"#), false);
        // 通常文脈では何も出ない
        assert_eq!(active_hint_context(&input(false, false, &first_done, 9)), None);
        // FIFO開始という文脈変化でFIFOの説明が出る
        assert_eq!(
            active_hint_context(&input(true, false, &first_done, 9)),
            Some(HintContext::Fifo)
        );
        // 一度閉じたらFIFOでも出ない
        let fifo_done = mark_hint_seen(&first_done, HintContext::Fifo);
        assert_eq!(active_hint_context(&input(true, false, &fifo_done, 9)), None);
        // 定型文ビューは別の文脈として一度だけ出る
        assert_eq!(
            active_hint_context(&input(false, true, &fifo_done, 9)),
            Some(HintContext::Snippets)
        );
    }

    #[test]
    fn context_hint_beats_first_then_falls_back() {
        let seen = parse_seen_hints(None, false);
        assert_eq!(
            active_hint_context(&input(true, false, &seen, 0)),
            Some(HintContext::Fifo)
        );
        let fifo_seen = mark_hint_seen(&seen, HintContext::Fifo);
        assert_eq!(
            active_hint_context(&input(true, false, &fifo_seen, 0)),
            Some(HintContext::First)
        );
    }
}

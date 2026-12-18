export interface HistoryItem {
  id: string
  text: string
  copiedAt: number
  useCount: number
}

export const MAX_HISTORY = 10000

let counter = 0
function nextId(now: number): string {
  counter += 1
  return `${now}-${counter}`
}

/**
 * 履歴に1件追加する。同じテキストが既にあれば重複させず、
 * 先頭へ移動して使用回数を増やす（FIFOの気持ちよさを保つ）。
 */
export function addToHistory(
  items: HistoryItem[],
  text: string,
  now: number = Date.now(),
): HistoryItem[] {
  const trimmed = text.trim()
  if (!trimmed) return items
  const existing = items.find((item) => item.text === text)
  const rest = items.filter((item) => item.text !== text)
  const head: HistoryItem = existing
    ? { ...existing, copiedAt: now, useCount: existing.useCount + 1 }
    : { id: nextId(now), text, copiedAt: now, useCount: 1 }
  return [head, ...rest].slice(0, MAX_HISTORY)
}

/** インクリメンタル検索。大文字小文字を区別せず、空白区切りはAND条件。 */
export function searchHistory(items: HistoryItem[], query: string): HistoryItem[] {
  const keywords = query.toLowerCase().split(/\s+/).filter(Boolean)
  if (keywords.length === 0) return items
  return items.filter((item) => {
    const haystack = item.text.toLowerCase()
    return keywords.every((keyword) => haystack.includes(keyword))
  })
}

export type SortMode = 'recent' | 'frequent'

/**
 * 並び替え。recent は履歴の並び（新しい順）のまま、
 * frequent は使用回数の多い順（同数なら新しい順）。
 * 元の配列は変更しない。
 */
export function sortHistory(items: HistoryItem[], mode: SortMode): HistoryItem[] {
  if (mode === 'recent') return items
  return [...items].sort(
    (a, b) => b.useCount - a.useCount || b.copiedAt - a.copiedAt,
  )
}

/** キーボード選択の移動。端では止まる（循環しない）。空リストは -1。 */
export function moveSelection(current: number, delta: number, length: number): number {
  if (length === 0) return -1
  if (current < 0) return delta > 0 ? 0 : length - 1
  return Math.min(length - 1, Math.max(0, current + delta))
}

/**
 * まとめ貼り用に、選択した項目を「コピーした順（古い順）」で連結する。
 * 履歴は新しい順に並んでいるため、選択集合を逆順にたどる。
 */
export function joinForPaste(items: HistoryItem[], selectedIds: ReadonlySet<string>): string {
  return items
    .filter((item) => selectedIds.has(item.id))
    .reverse()
    .map((item) => item.text)
    .join('\n')
}

export interface HistoryItem {
  id: string
  /** テキスト項目の本文。画像項目では空文字 */
  text: string
  kind?: 'text' | 'image'
  /** 画像項目のPNG data URL */
  imageDataUrl?: string
  imageWidth?: number
  imageHeight?: number
  copiedAt: number
  useCount: number
  /** 定型文（ピン留め）: 削除免除＋上位固定 */
  pinned?: boolean
  /** 定型文のグループ名 */
  group?: string
  /** 定型文のメモ（検索対象） */
  note?: string
}

export const MAX_HISTORY = 10000
/** 一度に描画する上限。保存件数と表示件数を分離する（クリボー式）。 */
export const DISPLAY_LIMIT = 25
/** 画像は容量が大きいため保持件数を分ける */
export const MAX_IMAGES = 20

let counter = 0
function nextId(now: number): string {
  counter += 1
  return `${now}-${counter}`
}

/**
 * 上限で押し出す。ピン留め（定型文）は削除免除で、
 * 上限はピン留めでない履歴に対してだけ効く。
 */
export function trimToLimit(items: HistoryItem[]): HistoryItem[] {
  // id ではなく位置で判定する（壊れた取込データで id が重複しても上限を守る）
  let restCount = 0
  let imageCount = 0
  return items.filter((item) => {
    if (item.pinned) return true
    restCount += 1
    if (restCount > MAX_HISTORY) return false
    if (item.kind === 'image') {
      imageCount += 1
      if (imageCount > MAX_IMAGES) return false
    }
    return true
  })
}

/** 画像を履歴に追加する。同じ画像は重複させず先頭へ移動する。 */
export function addImageToHistory(
  items: HistoryItem[],
  image: { dataUrl: string; width: number; height: number },
  now: number = Date.now(),
): HistoryItem[] {
  if (!image.dataUrl) return items
  const existing = items.find(
    (item) => item.kind === 'image' && item.imageDataUrl === image.dataUrl,
  )
  const rest = items.filter((item) => item.id !== existing?.id)
  const head: HistoryItem = existing
    ? { ...existing, copiedAt: now, useCount: existing.useCount + 1 }
    : {
        id: nextId(now),
        text: '',
        kind: 'image',
        imageDataUrl: image.dataUrl,
        imageWidth: image.width,
        imageHeight: image.height,
        copiedAt: now,
        useCount: 1,
      }
  return trimToLimit([head, ...rest])
}

/**
 * 履歴に1件追加する。同じテキストが既にあれば重複させず、
 * 先頭へ移動して使用回数を増やす（FIFOの気持ちよさを保つ）。
 * ピン留め・グループ・メモは再コピーでも保持する。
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
  return trimToLimit([head, ...rest])
}

/**
 * インクリメンタル検索。大文字小文字を区別せず、空白区切りはAND条件。
 * 本文に加えて定型文のメモとグループ名も検索対象にする。
 */
// NFKCで全角英数字・半角カナ等の表記ゆれを吸収する
const normalizeForSearch = (value: string) =>
  value.normalize('NFKC').toLowerCase()

/**
 * 正規化済み検索対象のキャッシュ。10,000件では毎キー入力で全件を
 * NFKC正規化すると約12msかかり、1フレーム（16.7ms）を圧迫する
 * （docs/performance.md）。項目は不変として扱う前提だが、万一
 * 同じオブジェクトが書き換えられても古い結果を返さないよう、
 * 元フィールドとの一致を確認してから使う。
 */
const haystackCache = new WeakMap<
  HistoryItem,
  { text: string; kind?: string; note?: string; group?: string; haystack: string }
>()

function haystackFor(item: HistoryItem): string {
  const cached = haystackCache.get(item)
  if (
    cached &&
    cached.text === item.text &&
    cached.kind === item.kind &&
    cached.note === item.note &&
    cached.group === item.group
  ) {
    return cached.haystack
  }
  const haystack = normalizeForSearch(
    [
      item.text,
      item.kind === 'image' ? '画像 image' : '',
      item.note ?? '',
      item.group ?? '',
    ].join('\n'),
  )
  haystackCache.set(item, {
    text: item.text,
    kind: item.kind,
    note: item.note,
    group: item.group,
    haystack,
  })
  return haystack
}

export function searchHistory(items: HistoryItem[], query: string): HistoryItem[] {
  const keywords = normalizeForSearch(query).split(/\s+/).filter(Boolean)
  if (keywords.length === 0) return items
  return items.filter((item) => {
    const haystack = haystackFor(item)
    return keywords.every((keyword) => haystack.includes(keyword))
  })
}

export type SortMode = 'recent' | 'frequent' | 'snippets'

export const SORT_MODES: SortMode[] = ['recent', 'frequent', 'snippets']

export const SORT_LABELS: Record<SortMode, string> = {
  recent: '新しい順',
  frequent: 'よく使う順',
  snippets: '定型文',
}

/**
 * 並び替え。recent は履歴の並び（新しい順）、
 * frequent は使用回数の多い順（同数なら新しい順）、
 * snippets は定型文だけをグループ順→新しい順。
 * recent / frequent ではピン留めを上位に固定する。
 * 元の配列は変更しない。
 */
export function sortHistory(items: HistoryItem[], mode: SortMode): HistoryItem[] {
  if (mode === 'snippets') {
    return items
      .filter((item) => item.pinned)
      .sort(
        (a, b) =>
          (a.group ?? '').localeCompare(b.group ?? '', 'ja') ||
          b.copiedAt - a.copiedAt,
      )
  }
  const pinned = items.filter((item) => item.pinned)
  const rest = items.filter((item) => !item.pinned)
  if (mode === 'frequent') {
    const byUse = (a: HistoryItem, b: HistoryItem) =>
      b.useCount - a.useCount || b.copiedAt - a.copiedAt
    return [...pinned.sort(byUse), ...rest.sort(byUse)]
  }
  return [...pinned, ...rest]
}

/** ピン留めの切り替え。外すときはグループ・メモも残す（再ピン留めで復活）。 */
export function togglePin(items: HistoryItem[], id: string): HistoryItem[] {
  return items.map((item) =>
    item.id === id ? { ...item, pinned: !item.pinned } : item,
  )
}

/** 定型文のグループとメモを設定する。空文字は未設定に戻す。 */
export function setSnippetMeta(
  items: HistoryItem[],
  id: string,
  meta: { group?: string; note?: string },
): HistoryItem[] {
  return items.map((item) =>
    item.id === id
      ? {
          ...item,
          pinned: true,
          group: meta.group?.trim() || undefined,
          note: meta.note?.trim() || undefined,
        }
      : item,
  )
}

/** キーボード選択の移動。端では止まる（循環しない）。空リストは -1。 */
export function moveSelection(current: number, delta: number, length: number): number {
  if (length <= 0) return -1
  if (current < 0) return delta > 0 ? 0 : delta < 0 ? length - 1 : -1
  return Math.min(length - 1, Math.max(0, current + delta))
}

/**
 * まとめ貼り用に、選択した項目を「コピーした順（古い順）」で連結する。
 * 履歴は新しい順に並んでいるため、選択集合を逆順にたどる。
 */
export function joinForPaste(items: HistoryItem[], selectedIds: ReadonlySet<string>): string {
  return items
    .filter((item) => selectedIds.has(item.id) && item.kind !== 'image')
    .reverse()
    .map((item) => item.text)
    .join('\n')
}

const QUICK_KEYS = '123456789abcdefghijklmnopqrstuvwxyz'

/** 行の左端に出す1キー選択のキー。範囲外は空文字。 */
export function quickKeyForIndex(index: number): string {
  return QUICK_KEYS[index] ?? ''
}

/** 押されたキーに対応する行番号。なければ -1。 */
export function indexForQuickKey(key: string): number {
  if (key.length !== 1) return -1
  return QUICK_KEYS.indexOf(key.toLowerCase())
}

/** 相対時刻の短い表示（行の右端メタ情報用）。 */
export function formatRelativeTime(timestamp: number, now: number = Date.now()): string {
  const diff = Math.max(0, now - timestamp)
  const minutes = Math.floor(diff / 60000)
  if (minutes < 1) return '今'
  if (minutes < 60) return `${minutes}分前`
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return `${hours}時間前`
  const days = Math.floor(hours / 24)
  if (days < 30) return `${days}日前`
  const date = new Date(timestamp)
  return `${date.getMonth() + 1}/${date.getDate()}`
}

/** 1件削除する。元に戻す用に、削除した項目と元の位置も返す。 */
export function removeFromHistory(
  items: HistoryItem[],
  id: string,
): { items: HistoryItem[]; removed?: { item: HistoryItem; index: number } } {
  const index = items.findIndex((item) => item.id === id)
  if (index < 0) return { items }
  return {
    items: items.filter((item) => item.id !== id),
    removed: { item: items[index], index },
  }
}

/** 削除した項目を元の位置へ戻す。既にあれば何もしない。 */
export function restoreToHistory(
  items: HistoryItem[],
  removed: { item: HistoryItem; index: number },
): HistoryItem[] {
  if (items.some((item) => item.id === removed.item.id)) return items
  const next = [...items]
  next.splice(Math.min(Math.max(removed.index, 0), next.length), 0, removed.item)
  return trimToLimit(next)
}

import type { HistoryItem } from './history'

/**
 * FIFO/LIFO連続貼り付け（クリボー式）。
 * モード開始→順にコピーして集める→Ctrl+Vを押すたびに1件ずつ貼る。
 * Windows版は低レベルフックがモード中だけCtrl+Vを横取りし、
 * Web版はEnterで1件ずつ進めるフォールバック。
 * 間違えたら1件戻せる（undo）。undoはキューの位置を戻すだけで、
 * 貼り付け先に入った文字は消さない。
 */
export type QueueMode = 'fifo' | 'lifo'

export interface FifoQueue {
  /** 貼る順に並んだ項目のスナップショット */
  items: HistoryItem[]
  /** 次に貼る項目の位置。items.length なら完了 */
  index: number
  /** fifo: コピーした順 / lifo: コピーと逆順 */
  mode: QueueMode
}

/**
 * 選択集合からキューを作る。履歴は新しい順に並んでいるため、
 * FIFO（コピーした順）はその逆順、LIFOはそのままの順になる。
 * 画像もキューに入れられる。
 */
export function startQueue(
  items: HistoryItem[],
  selectedIds: ReadonlySet<string>,
  mode: QueueMode,
): FifoQueue {
  const selected = items.filter((item) => selectedIds.has(item.id))
  return {
    items: mode === 'fifo' ? selected.reverse() : selected,
    index: 0,
    mode,
  }
}

export function startFifo(
  items: HistoryItem[],
  selectedIds: ReadonlySet<string>,
): FifoQueue {
  return startQueue(items, selectedIds, 'fifo')
}

export function startLifo(
  items: HistoryItem[],
  selectedIds: ReadonlySet<string>,
): FifoQueue {
  return startQueue(items, selectedIds, 'lifo')
}

/** 空のキュー（モード開始してからコピーで集める用）。 */
export function emptyQueue(mode: QueueMode): FifoQueue {
  return { items: [], index: 0, mode }
}

/**
 * モード中にコピーした1件をキューへ入れる。
 * FIFOは末尾（貼る順の最後）、LIFOは次に貼る位置（直近コピーが先）。
 */
export function appendToQueue(queue: FifoQueue, item: HistoryItem): FifoQueue {
  const items = [...queue.items]
  if (queue.mode === 'fifo') items.push(item)
  else items.splice(queue.index, 0, item)
  return { ...queue, items }
}

/** 途中編集: 残り（未貼り付け）の項目を削除する。貼り済みは消せない。 */
export function removeQueueItem(queue: FifoQueue, position: number): FifoQueue {
  if (position < queue.index || position >= queue.items.length) return queue
  return { ...queue, items: queue.items.filter((_, i) => i !== position) }
}

/** 途中編集: 残りの範囲内で並び替える。範囲外の移動は無効。 */
export function moveQueueItem(
  queue: FifoQueue,
  from: number,
  to: number,
): FifoQueue {
  const inRange = (p: number) => p >= queue.index && p < queue.items.length
  if (!inRange(from) || !inRange(to) || from === to) return queue
  const items = [...queue.items]
  const [moved] = items.splice(from, 1)
  items.splice(to, 0, moved)
  return { ...queue, items }
}

/** 連結: 残りを改行連結する。画像は連結できないので除いて数える。 */
export function joinQueueRemaining(queue: FifoQueue): {
  text: string
  count: number
  skipped: number
} {
  const rest = queue.items.slice(queue.index)
  const texts = rest.filter((item) => item.kind !== 'image')
  return {
    text: texts.map((item) => item.text).join('\n'),
    count: texts.length,
    skipped: rest.length - texts.length,
  }
}

/** 改行区切りを1行ずつに分ける。CRLF/CR/LF対応、空行は飛ばす。 */
export function splitLines(text: string): string[] {
  return text.split(/\r\n|\r|\n/).filter((line) => line.length > 0)
}

/** 複数行テキストを1行ずつ貼るキューにする（クリボーの改行区切り貼り付け）。 */
export function queueFromLines(
  item: HistoryItem,
  mode: QueueMode = 'fifo',
): FifoQueue {
  const lines = splitLines(item.text)
  const items: HistoryItem[] = lines.map((line, i) => ({
    id: `${item.id}-line-${i}`,
    text: line,
    copiedAt: item.copiedAt,
    useCount: 1,
    // 定型文の行は定型文のまま（貼る時にマクロ展開するため）
    ...(item.pinned ? { pinned: true } : {}),
  }))
  return { items: mode === 'fifo' ? items : items.reverse(), index: 0, mode }
}

export function fifoCurrent(queue: FifoQueue): HistoryItem | null {
  return queue.items[queue.index] ?? null
}

/** 残り件数（次に貼る1件を含む）。 */
export function fifoRemaining(queue: FifoQueue): number {
  return Math.max(0, queue.items.length - queue.index)
}

export function fifoDone(queue: FifoQueue): boolean {
  return queue.index >= queue.items.length
}

/** 1件貼ったので次へ進む。完了後に呼んでも進みすぎない。 */
export function fifoAdvance(queue: FifoQueue): FifoQueue {
  return { ...queue, index: Math.min(queue.items.length, queue.index + 1) }
}

/** 1件戻す。先頭では戻らない。 */
export function fifoUndo(queue: FifoQueue): FifoQueue {
  return { ...queue, index: Math.max(0, queue.index - 1) }
}

/** キュー表示用の短いプレビュー。 */
export function fifoPreview(item: HistoryItem): string {
  if (item.kind === 'image') return `画像 ${item.imageWidth ?? '?'}×${item.imageHeight ?? '?'}`
  const firstLine = item.text.split('\n')[0]
  // コードポイント単位で切る（絵文字のサロゲートペアを割らない）
  const chars = [...firstLine]
  return chars.length > 40 ? `${chars.slice(0, 40).join('')}…` : firstLine
}

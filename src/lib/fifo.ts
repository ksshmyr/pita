import type { HistoryItem } from './history'

/**
 * FIFO連続貼り付け（クリボーの失敗前提設計が土台）。
 * コピーした順（古い順）に1件ずつ貼るためのキュー。
 * 貼るたびに次へ進み、間違えたら1件戻せる（undo）。
 * undo はキューの位置を戻すだけで、貼り付け先に入った文字は消さない。
 */
export interface FifoQueue {
  /** 貼る順に並んだ項目のスナップショット */
  items: HistoryItem[]
  /** 次に貼る項目の位置。items.length なら完了 */
  index: number
}

/**
 * 選択集合からキューを作る。履歴は新しい順に並んでいるため、
 * コピーした順（古い順）はその逆順になる（joinForPaste と同じ考え方）。
 * 画像もキューに入れられる。
 */
export function startFifo(
  items: HistoryItem[],
  selectedIds: ReadonlySet<string>,
): FifoQueue {
  return {
    items: items.filter((item) => selectedIds.has(item.id)).reverse(),
    index: 0,
  }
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

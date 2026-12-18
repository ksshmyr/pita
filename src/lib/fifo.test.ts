import { describe, expect, it } from 'vitest'
import {
  fifoAdvance,
  fifoCurrent,
  fifoDone,
  fifoPreview,
  fifoRemaining,
  fifoUndo,
  startFifo,
} from './fifo'
import type { HistoryItem } from './history'

function item(id: string, text: string, copiedAt: number): HistoryItem {
  return { id, text, copiedAt, useCount: 1 }
}

// 履歴は新しい順
const history = [item('c', '3番目', 300), item('b', '2番目', 200), item('a', '1番目', 100)]

describe('startFifo', () => {
  it('コピーした順（古い順）に並ぶ', () => {
    const queue = startFifo(history, new Set(['a', 'b', 'c']))
    expect(queue.items.map((i) => i.id)).toEqual(['a', 'b', 'c'])
    expect(fifoCurrent(queue)?.text).toBe('1番目')
    expect(fifoRemaining(queue)).toBe(3)
  })
  it('選択していない項目は入らない', () => {
    const queue = startFifo(history, new Set(['c']))
    expect(queue.items.map((i) => i.id)).toEqual(['c'])
  })
})

describe('fifoAdvance / fifoUndo', () => {
  it('進むと次が現在になり、最後で完了する', () => {
    let queue = startFifo(history, new Set(['a', 'b']))
    queue = fifoAdvance(queue)
    expect(fifoCurrent(queue)?.id).toBe('b')
    queue = fifoAdvance(queue)
    expect(fifoDone(queue)).toBe(true)
    expect(fifoCurrent(queue)).toBeNull()
    expect(fifoRemaining(queue)).toBe(0)
    // 完了後に進めても壊れない
    expect(fifoAdvance(queue).index).toBe(2)
  })
  it('undoで1件戻り、先頭では戻らない', () => {
    let queue = startFifo(history, new Set(['a', 'b', 'c']))
    queue = fifoUndo(queue)
    expect(queue.index).toBe(0)
    queue = fifoAdvance(fifoAdvance(queue))
    queue = fifoUndo(queue)
    expect(fifoCurrent(queue)?.id).toBe('b')
  })
})

describe('fifoPreview', () => {
  it('長い1行は切り詰め、画像は寸法を出す', () => {
    expect(fifoPreview(item('x', 'あ'.repeat(50), 0))).toHaveLength(41)
    expect(
      fifoPreview({ id: 'i', text: '', kind: 'image', imageWidth: 800, imageHeight: 600, copiedAt: 0, useCount: 1 }),
    ).toBe('画像 800×600')
  })
})

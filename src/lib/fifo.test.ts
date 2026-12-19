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

import {
  appendToQueue,
  emptyQueue,
  joinQueueRemaining,
  moveQueueItem,
  queueFromLines,
  removeQueueItem,
  splitLines,
  startLifo,
  startQueue,
} from './fifo'

describe('LIFO', () => {
  it('新しい順（コピーと逆順）に貼る', () => {
    const queue = startLifo(history, new Set(['a', 'b', 'c']))
    expect(queue.mode).toBe('lifo')
    expect(queue.items.map((i) => i.id)).toEqual(['c', 'b', 'a'])
  })
  it('startQueueはモードで順序を切り替える', () => {
    expect(startQueue(history, new Set(['a', 'c']), 'fifo').items.map((i) => i.id)).toEqual(['a', 'c'])
    expect(startQueue(history, new Set(['a', 'c']), 'lifo').items.map((i) => i.id)).toEqual(['c', 'a'])
  })
})

describe('コピーで集める（appendToQueue）', () => {
  it('FIFOは末尾へ、LIFOは次に貼る位置へ入る', () => {
    let fifo = emptyQueue('fifo')
    fifo = appendToQueue(fifo, item('a', '1', 100))
    fifo = appendToQueue(fifo, item('b', '2', 200))
    expect(fifo.items.map((i) => i.id)).toEqual(['a', 'b'])

    let lifo = emptyQueue('lifo')
    lifo = appendToQueue(lifo, item('a', '1', 100))
    lifo = appendToQueue(lifo, item('b', '2', 200))
    expect(lifo.items.map((i) => i.id)).toEqual(['b', 'a'])
  })
  it('貼り進めた後でも残りの先頭側へ入る（LIFO）/末尾へ入る（FIFO）', () => {
    const fifo = appendToQueue(fifoAdvance(startFifo(history, new Set(['a', 'b']))), item('z', '9', 900))
    expect(fifo.items.map((i) => i.id)).toEqual(['a', 'b', 'z'])
    const lifo = appendToQueue(fifoAdvance(startLifo(history, new Set(['a', 'b']))), item('z', '9', 900))
    expect(lifo.items.map((i) => i.id)).toEqual(['b', 'z', 'a'])
  })
})

describe('途中編集（削除・並び替え）', () => {
  it('残りの項目を削除できる。貼り済みは消せない', () => {
    const queue = fifoAdvance(startFifo(history, new Set(['a', 'b', 'c'])))
    expect(removeQueueItem(queue, 2).items.map((i) => i.id)).toEqual(['a', 'b'])
    expect(removeQueueItem(queue, 0)).toBe(queue)
    expect(removeQueueItem(queue, 99)).toBe(queue)
  })
  it('残りの範囲で並び替えできる。範囲外は無効', () => {
    const queue = startFifo(history, new Set(['a', 'b', 'c']))
    expect(moveQueueItem(queue, 2, 0).items.map((i) => i.id)).toEqual(['c', 'a', 'b'])
    const advanced = fifoAdvance(queue)
    expect(moveQueueItem(advanced, 2, 0)).toBe(advanced)
    expect(moveQueueItem(queue, 0, 99)).toBe(queue)
  })
})

describe('連結（joinQueueRemaining）', () => {
  it('残りを改行連結し、画像は除いて数える', () => {
    const queue = fifoAdvance(startFifo(history, new Set(['a', 'b', 'c'])))
    expect(joinQueueRemaining(queue)).toEqual({ text: '2番目\n3番目', count: 2, skipped: 0 })
    const withImage = appendToQueue(emptyQueue('fifo'), {
      id: 'i', text: '', kind: 'image', copiedAt: 0, useCount: 1,
    })
    expect(joinQueueRemaining(withImage)).toEqual({ text: '', count: 0, skipped: 1 })
  })
})

describe('改行区切りを1行ずつ（splitLines / queueFromLines）', () => {
  it('CRLF・CR・LFを分け、空行は飛ばす', () => {
    expect(splitLines('甲\r\n乙\r丙\n\n丁\n')).toEqual(['甲', '乙', '丙', '丁'])
    expect(splitLines('単一行')).toEqual(['単一行'])
    expect(splitLines('\n\n')).toEqual([])
  })
  it('行ごとにキュー項目になる。LIFOは逆順', () => {
    const src = item('m', '甲\n乙\n丙', 100)
    expect(queueFromLines(src).items.map((i) => i.text)).toEqual(['甲', '乙', '丙'])
    expect(queueFromLines(src, 'lifo').items.map((i) => i.text)).toEqual(['丙', '乙', '甲'])
    expect(queueFromLines(src).items[0].id).not.toBe(queueFromLines(src).items[1].id)
  })
  it('定型文を分けると各行も定型文のまま（マクロ展開の対象にする）', () => {
    const src = { ...item('m', '{{date}}\n{{time}}', 100), pinned: true }
    expect(queueFromLines(src).items.every((i) => i.pinned)).toBe(true)
    const plain = item('m', '甲\n乙', 100)
    expect(queueFromLines(plain).items.every((i) => !i.pinned)).toBe(true)
  })
})

import { describe, expect, it } from 'vitest'
import { addToHistory, joinForPaste, searchHistory, type HistoryItem } from './history'

const item = (id: string, text: string, copiedAt = 0): HistoryItem => ({
  id,
  text,
  copiedAt,
  useCount: 1,
})

describe('addToHistory', () => {
  it('新しい項目が先頭に入る', () => {
    const items = addToHistory([item('1', 'old')], 'new', 100)
    expect(items.map((i) => i.text)).toEqual(['new', 'old'])
  })

  it('同じテキストは重複せず先頭へ移動し使用回数が増える', () => {
    const items = addToHistory([item('1', 'a'), item('2', 'b')], 'b', 100)
    expect(items.map((i) => i.text)).toEqual(['b', 'a'])
    expect(items[0].useCount).toBe(2)
    expect(items[0].copiedAt).toBe(100)
  })

  it('空白だけのテキストは追加しない', () => {
    const before = [item('1', 'a')]
    expect(addToHistory(before, '   ')).toBe(before)
  })
})

describe('searchHistory', () => {
  const items = [item('1', 'Docker build'), item('2', 'docker run'), item('3', 'error log')]

  it('大文字小文字を区別しない', () => {
    expect(searchHistory(items, 'DOCKER')).toHaveLength(2)
  })

  it('空白区切りはAND条件になる', () => {
    expect(searchHistory(items, 'docker build').map((i) => i.id)).toEqual(['1'])
  })

  it('空クエリは全件返す', () => {
    expect(searchHistory(items, '')).toHaveLength(3)
  })
})

describe('joinForPaste', () => {
  it('選択項目をコピーした順（古い順）で改行連結する', () => {
    // 履歴は新しい順: c, b, a の順にコピーされた想定
    const items = [item('3', 'c'), item('2', 'b'), item('1', 'a')]
    expect(joinForPaste(items, new Set(['1', '3']))).toBe('a\nc')
    expect(joinForPaste(items, new Set(['1', '2', '3']))).toBe('a\nb\nc')
  })

  it('未選択なら空文字', () => {
    expect(joinForPaste([item('1', 'a')], new Set())).toBe('')
  })
})

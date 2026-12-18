import { describe, expect, it } from 'vitest'
import {
  addToHistory,
  joinForPaste,
  moveSelection,
  searchHistory,
  sortHistory,
  type HistoryItem,
} from './history'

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

describe('sortHistory', () => {
  const items: HistoryItem[] = [
    { id: '1', text: 'a', copiedAt: 300, useCount: 1 },
    { id: '2', text: 'b', copiedAt: 200, useCount: 5 },
    { id: '3', text: 'c', copiedAt: 100, useCount: 5 },
  ]

  it('recent は元の並びのまま', () => {
    expect(sortHistory(items, 'recent').map((i) => i.id)).toEqual(['1', '2', '3'])
  })

  it('frequent は使用回数の多い順、同数なら新しい順', () => {
    expect(sortHistory(items, 'frequent').map((i) => i.id)).toEqual(['2', '3', '1'])
  })

  it('元の配列を変更しない', () => {
    sortHistory(items, 'frequent')
    expect(items.map((i) => i.id)).toEqual(['1', '2', '3'])
  })
})

describe('moveSelection', () => {
  it('上下に移動し端で止まる', () => {
    expect(moveSelection(0, 1, 3)).toBe(1)
    expect(moveSelection(2, 1, 3)).toBe(2)
    expect(moveSelection(0, -1, 3)).toBe(0)
  })

  it('未選択からは先頭または末尾へ', () => {
    expect(moveSelection(-1, 1, 3)).toBe(0)
    expect(moveSelection(-1, -1, 3)).toBe(2)
  })

  it('空リストは -1', () => {
    expect(moveSelection(0, 1, 0)).toBe(-1)
  })
})

describe('shouldRecord', () => {
  it('新しいテキストだけ記録する', async () => {
    const { shouldRecord } = await import('./clipboard')
    expect(shouldRecord(null, 'abc')).toBe(true)
    expect(shouldRecord('abc', 'abc')).toBe(false)
    expect(shouldRecord('abc', '  ')).toBe(false)
    expect(shouldRecord('abc', 'def')).toBe(true)
  })
})

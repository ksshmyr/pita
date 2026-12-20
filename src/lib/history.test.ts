import { describe, expect, it } from 'vitest'
import {
  addImageToHistory,
  addToHistory,
  formatRelativeTime,
  indexForQuickKey,
  joinForPaste,
  moveSelection,
  quickKeyForIndex,
  searchHistory,
  setSnippetMeta,
  sortHistory,
  togglePin,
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

  it('正規化キャッシュがあっても書き換えられた項目は新しい内容で検索する', () => {
    const mutable = item('9', 'りんご')
    expect(searchHistory([mutable], 'りんご')).toHaveLength(1)
    mutable.text = 'みかん'
    expect(searchHistory([mutable], 'りんご')).toHaveLength(0)
    expect(searchHistory([mutable], 'みかん')).toHaveLength(1)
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

describe('定型文（ピン留め）', () => {
  const items: HistoryItem[] = [
    { id: '1', text: '新しい履歴', copiedAt: 300, useCount: 1 },
    { id: '2', text: '挨拶文', copiedAt: 100, useCount: 3, pinned: true, group: '連絡', note: '朝礼' },
    { id: '3', text: '住所', copiedAt: 200, useCount: 1, pinned: true, group: '個人' },
  ]

  it('recent / frequent ではピン留めが上位に固定される', () => {
    expect(sortHistory(items, 'recent').map((i) => i.id)).toEqual(['2', '3', '1'])
    expect(sortHistory(items, 'frequent')[0].id).toBe('2')
  })

  it('snippets は定型文だけをグループ順に返す', () => {
    expect(sortHistory(items, 'snippets').map((i) => i.id)).toEqual(['3', '2'])
  })

  it('togglePin で切り替わり、グループとメモは残る', () => {
    const unpinned = togglePin(items, '2')
    expect(unpinned[1].pinned).toBe(false)
    expect(unpinned[1].group).toBe('連絡')
    expect(togglePin(unpinned, '2')[1].pinned).toBe(true)
  })

  it('setSnippetMeta はピン留めしてグループとメモを設定する', () => {
    const updated = setSnippetMeta(items, '1', { group: ' 仕事 ', note: '報告用' })
    expect(updated[0]).toMatchObject({ pinned: true, group: '仕事', note: '報告用' })
    const cleared = setSnippetMeta(updated, '1', { group: '', note: '' })
    expect(cleared[0].group).toBeUndefined()
    expect(cleared[0].note).toBeUndefined()
  })

  it('再コピーしてもピン留めとメモが保持される', () => {
    const updated = addToHistory(items, '挨拶文', 400)
    expect(updated[0]).toMatchObject({ pinned: true, group: '連絡', note: '朝礼' })
  })

  it('メモとグループも検索対象になる', () => {
    expect(searchHistory(items, '朝礼').map((i) => i.id)).toEqual(['2'])
    expect(searchHistory(items, '個人').map((i) => i.id)).toEqual(['3'])
  })
})

describe('1キー選択と相対時刻', () => {
  it('キーと行番号が対応する', () => {
    expect(quickKeyForIndex(0)).toBe('1')
    expect(quickKeyForIndex(9)).toBe('a')
    expect(quickKeyForIndex(100)).toBe('')
    expect(indexForQuickKey('1')).toBe(0)
    expect(indexForQuickKey('A')).toBe(9)
    expect(indexForQuickKey('!')).toBe(-1)
  })

  it('相対時刻を短く表示する', () => {
    const now = new Date('2026-12-18T12:00:00').getTime()
    expect(formatRelativeTime(now - 30000, now)).toBe('今')
    expect(formatRelativeTime(now - 5 * 60000, now)).toBe('5分前')
    expect(formatRelativeTime(now - 3 * 3600000, now)).toBe('3時間前')
    expect(formatRelativeTime(now - 2 * 86400000, now)).toBe('2日前')
  })
})

describe('shouldRecord: 一時停止と除外', () => {
  it('一時停止中は記録しない', async () => {
    const { shouldRecord } = await import('./clipboard')
    expect(shouldRecord(null, 'hello', { paused: true })).toBe(false)
    expect(shouldRecord(null, 'hello', { paused: false })).toBe(true)
  })

  it('除外ルール該当は記録しない', async () => {
    const { shouldRecord } = await import('./clipboard')
    expect(shouldRecord(null, 'password=hunter2secret')).toBe(false)
    expect(shouldRecord(null, '社外秘メモ', { userPatterns: ['^社外秘'] })).toBe(false)
    expect(shouldRecord(null, '普通のメモ', { userPatterns: ['^社外秘'] })).toBe(true)
  })
})

describe('画像履歴', () => {
  const img = { dataUrl: 'data:image/png;base64,AAA', width: 800, height: 600 }

  it('画像が先頭に入り、同じ画像は重複しない', () => {
    const once = addImageToHistory([item('1', 'text')], img, 100)
    expect(once[0]).toMatchObject({ kind: 'image', imageWidth: 800 })
    const twice = addImageToHistory(once, img, 200)
    expect(twice).toHaveLength(2)
    expect(twice[0].useCount).toBe(2)
  })

  it('画像は「画像」で検索でき、まとめ貼りからは除かれる', () => {
    const items = addImageToHistory([item('1', 'hello')], img, 100)
    expect(searchHistory(items, '画像')).toHaveLength(1)
    const ids = new Set(items.map((i) => i.id))
    expect(joinForPaste(items, ids)).toBe('hello')
  })
})

describe('削除と元に戻す', () => {
  it('削除した項目を元の位置へ戻せる', async () => {
    const { removeFromHistory, restoreToHistory } = await import('./history')
    const items = [item('1', 'a'), item('2', 'b'), item('3', 'c')]
    const { items: after, removed } = removeFromHistory(items, '2')
    expect(after.map((i) => i.id)).toEqual(['1', '3'])
    expect(removed?.item.text).toBe('b')
    expect(restoreToHistory(after, removed!).map((i) => i.id)).toEqual(['1', '2', '3'])
  })

  it('存在しないIDの削除と二重復元は何もしない', async () => {
    const { removeFromHistory, restoreToHistory } = await import('./history')
    const items = [item('1', 'a')]
    expect(removeFromHistory(items, 'x').items).toBe(items)
    expect(restoreToHistory(items, { item: item('1', 'a'), index: 0 })).toBe(items)
  })
})

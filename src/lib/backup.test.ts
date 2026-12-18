import { describe, expect, it } from 'vitest'
import {
  createBackup,
  decryptBackup,
  encryptBackup,
  isEncryptedBackupText,
  mergeHistories,
  parseBackup,
} from './backup'
import type { HistoryItem } from './history'

function item(id: string, text: string, copiedAt: number, extra: Partial<HistoryItem> = {}): HistoryItem {
  return { id, text, copiedAt, useCount: 1, ...extra }
}

describe('parseBackup', () => {
  it('書き出したものを読み戻せる', () => {
    const backup = createBackup([item('a', 'hello', 100)], 200)
    const parsed = parseBackup(JSON.stringify(backup))
    expect(parsed.items).toHaveLength(1)
    expect(parsed.exportedAt).toBe(200)
  })
  it('pita以外のJSONは例外', () => {
    expect(() => parseBackup('{"app":"other"}')).toThrow()
    expect(() => parseBackup('not json')).toThrow()
  })
  it('壊れた項目は捨てる', () => {
    const text = JSON.stringify({
      app: 'pita', kind: 'backup', version: 1, exportedAt: 0,
      items: [item('a', 'ok', 1), { id: 1 }, null],
    })
    expect(parseBackup(text).items).toHaveLength(1)
  })
})

describe('encryptBackup / decryptBackup', () => {
  it('パスフレーズで往復できる', async () => {
    const text = await encryptBackup([item('a', '秘密のメモ', 100)], 'correct horse', 200)
    expect(isEncryptedBackupText(text)).toBe(true)
    expect(text).not.toContain('秘密のメモ')
    const restored = await decryptBackup(text, 'correct horse')
    expect(restored.items[0].text).toBe('秘密のメモ')
  })
  it('パスフレーズ違いは例外', async () => {
    const text = await encryptBackup([item('a', 'x', 100)], 'right')
    await expect(decryptBackup(text, 'wrong')).rejects.toThrow()
    await expect(decryptBackup(text, '')).rejects.toThrow()
  })
})

describe('mergeHistories', () => {
  it('重複はまとめ、ピン留めとメモを残す', () => {
    const current = [item('a', '同じ', 100, { useCount: 2 })]
    const incoming = [
      item('b', '同じ', 200, { pinned: true, note: 'メモ', useCount: 5 }),
      item('c', '別', 150),
    ]
    const merged = mergeHistories(current, incoming)
    expect(merged).toHaveLength(2)
    const same = merged.find((i) => i.text === '同じ')
    expect(same?.pinned).toBe(true)
    expect(same?.note).toBe('メモ')
    expect(same?.useCount).toBe(5)
    expect(merged[0].text).toBe('同じ')
  })
})

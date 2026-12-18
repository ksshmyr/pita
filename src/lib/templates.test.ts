import { describe, expect, it } from 'vitest'
import type { HistoryItem } from './history'
import {
  createSnippet,
  decodeCsvBytes,
  importTemplates,
  parseTemplatesCsv,
  snippetGroups,
  templatesToCsv,
  updateSnippet,
} from './templates'

function item(partial: Partial<HistoryItem> & { text: string }): HistoryItem {
  return { id: partial.text, copiedAt: 1000, useCount: 1, ...partial }
}

describe('定型文の作成と編集', () => {
  it('新規作成はピン留め項目として先頭に入る', () => {
    const items = [item({ text: '履歴' })]
    const next = createSnippet(
      items,
      { group: '連絡', note: '挨拶', text: 'お世話になっております' },
      2000,
    )
    expect(next[0]).toMatchObject({
      text: 'お世話になっております',
      pinned: true,
      group: '連絡',
      note: '挨拶',
    })
    expect(next).toHaveLength(2)
  })

  it('本文が空なら何もしない', () => {
    const items = [item({ text: '履歴' })]
    expect(createSnippet(items, { text: '  \n ' })).toBe(items)
  })

  it('同じ本文が既にあれば重複させず定型文化してメタを更新する', () => {
    const items = [item({ text: '同じ文', useCount: 3 })]
    const next = createSnippet(items, { group: '連絡', text: '同じ文' })
    expect(next).toHaveLength(1)
    expect(next[0]).toMatchObject({ pinned: true, group: '連絡', useCount: 3 })
  })

  it('編集で本文・グループ・メモを変えられる。空のメタは未設定に戻る', () => {
    const items = [item({ id: 'a', text: '旧本文', pinned: true, group: '旧', note: '旧メモ' })]
    const next = updateSnippet(items, 'a', { group: '', note: '新メモ', text: '新本文' })
    expect(next[0]).toMatchObject({ text: '新本文', note: '新メモ', pinned: true })
    expect(next[0].group).toBeUndefined()
  })

  it('編集先の本文が別項目と重なる場合は1件に統合する', () => {
    const items = [
      item({ id: 'a', text: '編集中', pinned: true }),
      item({ id: 'b', text: '既にある文' }),
    ]
    const next = updateSnippet(items, 'a', { text: '既にある文' })
    expect(next).toHaveLength(1)
    expect(next[0].id).toBe('a')
  })

  it('グループ一覧は定型文のものだけを重複なく返す', () => {
    const items = [
      item({ text: '1', pinned: true, group: '連絡' }),
      item({ text: '2', pinned: true, group: '連絡' }),
      item({ text: '3', pinned: true, group: '住所' }),
      item({ text: '4', group: '履歴側' }),
      item({ text: '5', pinned: true }),
    ]
    expect(snippetGroups(items)).toEqual(['住所', '連絡'])
  })
})

describe('CSV取り込み', () => {
  it('グループ,メモ,本文 の3列を読む。ヘッダ行は飛ばす', () => {
    const { rows, skipped } = parseTemplatesCsv(
      'グループ,メモ,本文\n連絡,挨拶,お世話になっております\n住所,,東京都千代田区\n',
    )
    expect(rows).toEqual([
      { group: '連絡', note: '挨拶', text: 'お世話になっております' },
      { group: '住所', note: undefined, text: '東京都千代田区' },
    ])
    expect(skipped).toBe(0)
  })

  it('引用符の中のカンマ・改行・二重引用符を読む', () => {
    const { rows } = parseTemplatesCsv(
      '連絡,複数行,"一行目,カンマ入り\n二行目""引用"""\r\n,メモだけ,本文です\r\n',
    )
    expect(rows).toEqual([
      { group: '連絡', note: '複数行', text: '一行目,カンマ入り\n二行目"引用"' },
      { group: undefined, note: 'メモだけ', text: '本文です' },
    ])
  })

  it('2列はメモ,本文、1列は本文として読む。本文が空の行は数えて飛ばす', () => {
    const { rows, skipped } = parseTemplatesCsv('挨拶,こんにちは\n本文だけの行\n連絡,メモ,\n\n')
    expect(rows).toEqual([
      { group: undefined, note: '挨拶', text: 'こんにちは' },
      { group: undefined, note: undefined, text: '本文だけの行' },
    ])
    expect(skipped).toBe(1)
  })

  it('4列以上は4列目以降を本文の一部としてつなぐ', () => {
    const { rows } = parseTemplatesCsv('連絡,メモ,本文,続き')
    expect(rows).toEqual([{ group: '連絡', note: 'メモ', text: '本文,続き' }])
  })

  it('UTF-8とShift_JISの両方を復号できる。BOMは落とす', () => {
    const utf8 = new TextEncoder().encode('﻿連絡,挨拶,本文')
    expect(decodeCsvBytes(utf8)).toBe('連絡,挨拶,本文')
    // 「連絡,挨拶,本文」のShift_JISバイト列
    const sjis = new Uint8Array([
      0x98, 0x41, 0x97, 0x8d, 0x2c, 0x88, 0xa5, 0x8e, 0x41, 0x2c, 0x96, 0x7b, 0x95, 0xb6,
    ])
    expect(decodeCsvBytes(sjis)).toBe('連絡,挨拶,本文')
  })

  it('取り込みは新規追加と既存更新を分け、ファイルの並びを保つ', () => {
    const items = [item({ id: 'old', text: '既存の文', copiedAt: 500 })]
    const result = importTemplates(
      items,
      [
        { group: '連絡', text: '一つ目' },
        { group: '連絡', note: '更新', text: '既存の文' },
        { group: '連絡', text: '二つ目' },
      ],
      10000,
    )
    expect(result.added).toBe(2)
    expect(result.updated).toBe(1)
    const pinned = result.items.filter((i) => i.pinned)
    expect(pinned).toHaveLength(3)
    const first = pinned.find((i) => i.text === '一つ目')!
    const second = pinned.find((i) => i.text === '二つ目')!
    // 定型文ビューは新しい順なので、ファイルで上にある行ほど新しい扱いにする
    expect(first.copiedAt).toBeGreaterThan(second.copiedAt)
    expect(pinned.find((i) => i.id === 'old')).toMatchObject({ note: '更新' })
  })
})

describe('CSV書き出し', () => {
  it('定型文だけをヘッダ付きで書き出し、必要な引用をする', () => {
    const items = [
      item({ text: '履歴は出ない' }),
      item({ text: '改行\n入り', pinned: true, group: '連絡', note: 'メモ,カンマ' }),
      item({ text: '普通の文', pinned: true }),
    ]
    const csv = templatesToCsv(items)
    expect(csv).toBe(
      'グループ,メモ,本文\r\n,,普通の文\r\n連絡,"メモ,カンマ","改行\n入り"\r\n',
    )
  })

  it('書き出して読み戻すと元に戻る', () => {
    const items = [
      item({ text: '一行目\n二行目"引用"', pinned: true, group: '連絡', note: '挨拶' }),
      item({ text: '住所です', pinned: true, group: '住所' }),
    ]
    const { rows, skipped } = parseTemplatesCsv(templatesToCsv(items))
    expect(skipped).toBe(0)
    expect(rows).toEqual([
      { group: '住所', note: undefined, text: '住所です' },
      { group: '連絡', note: '挨拶', text: '一行目\n二行目"引用"' },
    ])
  })
})

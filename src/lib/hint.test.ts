import { describe, expect, it } from 'vitest'
import {
  activeHintContext,
  markHintSeen,
  parseSeenHints,
  serializeSeenHints,
  shouldShowHint,
} from './hint'

describe('説明表示の段階的開示', () => {
  it('未読の初回ヒントは出す。閉じたら二度と出さない', () => {
    const seen = parseSeenHints(null, false)
    expect(shouldShowHint('first', seen, 0)).toBe(true)
    const closed = markHintSeen(seen, 'first')
    expect(shouldShowHint('first', closed, 0)).toBe(false)
  })

  it('初回ヒントは5回使ったら閉じなくても消える', () => {
    const seen = parseSeenHints(null, false)
    expect(shouldShowHint('first', seen, 4)).toBe(true)
    expect(shouldShowHint('first', seen, 5)).toBe(false)
  })

  it('旧形式（pita-first-hint=done）は初回既読として引き継ぐ', () => {
    const seen = parseSeenHints(null, true)
    expect(seen.has('first')).toBe(true)
    expect(seen.has('fifo')).toBe(false)
  })

  it('壊れた保存値・未知の文脈は無視する', () => {
    expect(parseSeenHints('{壊れた', false).size).toBe(0)
    expect(parseSeenHints('["fifo","unknown",42]', false)).toEqual(new Set(['fifo']))
    expect(parseSeenHints('{"fifo":true}', false).size).toBe(0)
  })

  it('保存と読み戻しが往復する', () => {
    const seen = markHintSeen(markHintSeen(new Set(), 'snippets'), 'first')
    expect(parseSeenHints(serializeSeenHints(seen), false)).toEqual(seen)
  })

  it('文脈が変わった時だけ、その文脈の説明を一度出す', () => {
    const firstDone = parseSeenHints('["first"]', false)
    // 通常文脈では何も出ない
    expect(
      activeHintContext({ queueActive: false, snippetsView: false, seen: firstDone, useCount: 9 }),
    ).toBeNull()
    // FIFO開始という文脈変化でFIFOの説明が出る
    expect(
      activeHintContext({ queueActive: true, snippetsView: false, seen: firstDone, useCount: 9 }),
    ).toBe('fifo')
    // 一度閉じたらFIFOでも出ない
    const fifoDone = markHintSeen(firstDone, 'fifo')
    expect(
      activeHintContext({ queueActive: true, snippetsView: false, seen: fifoDone, useCount: 9 }),
    ).toBeNull()
    // 定型文ビューは別の文脈として一度だけ出る
    expect(
      activeHintContext({ queueActive: false, snippetsView: true, seen: fifoDone, useCount: 9 }),
    ).toBe('snippets')
  })

  it('文脈の説明は初回説明より優先し、閉じたら初回に戻る', () => {
    const seen = parseSeenHints(null, false)
    expect(
      activeHintContext({ queueActive: true, snippetsView: false, seen, useCount: 0 }),
    ).toBe('fifo')
    expect(
      activeHintContext({
        queueActive: true,
        snippetsView: false,
        seen: markHintSeen(seen, 'fifo'),
        useCount: 0,
      }),
    ).toBe('first')
  })
})

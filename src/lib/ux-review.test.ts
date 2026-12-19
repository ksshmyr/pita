import { describe, expect, it } from 'vitest'
import { checkExcluded } from './exclude'
import { shouldRecord } from './clipboard'

describe('除外パターンの平文モード', () => {
  it('平文モードでは正規表現の記号をそのままの文字として扱う', () => {
    // 正規表現なら a.c は abc に当たるが、平文では当たらない
    expect(checkExcluded('abc', ['a.c'], 'plain').excluded).toBe(false)
    expect(checkExcluded('a.cを含む文', ['a.c'], 'plain').excluded).toBe(true)
  })

  it('平文モードは大文字小文字を区別しない部分一致', () => {
    expect(checkExcluded('社外秘の資料', ['社外秘'], 'plain').excluded).toBe(true)
    expect(checkExcluded('SECRET memo', ['secret'], 'plain').excluded).toBe(true)
  })

  it('既定は従来どおり正規表現として扱う', () => {
    expect(checkExcluded('abc', ['a.c']).excluded).toBe(true)
    expect(checkExcluded('abc', ['a.c'], 'regex').excluded).toBe(true)
  })

  it('shouldRecordへ平文モードが伝わる', () => {
    expect(
      shouldRecord(null, '社外秘の資料', { userPatterns: ['社外秘'], patternMode: 'plain' }),
    ).toBe(false)
    expect(
      shouldRecord(null, '通常のメモ', { userPatterns: ['社外秘'], patternMode: 'plain' }),
    ).toBe(true)
  })
})

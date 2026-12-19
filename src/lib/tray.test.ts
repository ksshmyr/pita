import { describe, expect, it } from 'vitest'
import { autostartUiState, isPauseChangedPayload } from './tray'

describe('isPauseChangedPayload', () => {
  it('真偽値だけを受け付ける', () => {
    expect(isPauseChangedPayload(true)).toBe(true)
    expect(isPauseChangedPayload(false)).toBe(true)
    expect(isPauseChangedPayload('true')).toBe(false)
    expect(isPauseChangedPayload(null)).toBe(false)
    expect(isPauseChangedPayload(undefined)).toBe(false)
    expect(isPauseChangedPayload({ paused: true })).toBe(false)
  })
})

describe('autostartUiState', () => {
  it('Web版では常に無効表示', () => {
    expect(autostartUiState(false, true, false)).toEqual({
      checked: true,
      disabled: true,
    })
    expect(autostartUiState(false, null, false)).toEqual({
      checked: false,
      disabled: true,
    })
  })

  it('状態を取得できていない間は操作できない', () => {
    expect(autostartUiState(true, null, false)).toEqual({
      checked: false,
      disabled: true,
    })
  })

  it('取得できたら実状態を反映して操作できる', () => {
    expect(autostartUiState(true, true, false)).toEqual({
      checked: true,
      disabled: false,
    })
    expect(autostartUiState(true, false, false)).toEqual({
      checked: false,
      disabled: false,
    })
  })

  it('切り替え中は二重操作できない', () => {
    expect(autostartUiState(true, true, true).disabled).toBe(true)
  })
})

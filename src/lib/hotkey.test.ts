import { describe, expect, it } from 'vitest'
import {
  clampDoubleCtrlInterval,
  DEFAULT_HOTKEY_SETTINGS,
  hotkeyFromKeyEvent,
  hotkeyLabel,
  normalizeHotkey,
  parseHotkeySettings,
  serializeHotkeySettings,
} from './hotkey'

describe('normalizeHotkey', () => {
  it('既定の Ctrl+Shift+V を正規形にする', () => {
    expect(normalizeHotkey('ctrl+shift+KeyV')).toEqual({
      ok: true,
      value: 'ctrl+shift+KeyV',
    })
  })

  it('表記ゆれ（Control / 空白 / 順序 / 小文字キー）を吸収する', () => {
    expect(normalizeHotkey(' Shift + Control + v ')).toEqual({
      ok: true,
      value: 'ctrl+shift+KeyV',
    })
    expect(normalizeHotkey('option+command+Digit1')).toEqual({
      ok: true,
      value: 'alt+super+Digit1',
    })
    expect(normalizeHotkey('ctrl+alt+space')).toEqual({
      ok: true,
      value: 'ctrl+alt+Space',
    })
    expect(normalizeHotkey('ctrl+shift+,')).toEqual({
      ok: true,
      value: 'ctrl+shift+Comma',
    })
  })

  it('修飾キー1つ＋ファンクションキーは許可する', () => {
    expect(normalizeHotkey('ctrl+F9')).toEqual({ ok: true, value: 'ctrl+F9' })
    expect(normalizeHotkey('alt+F12')).toEqual({ ok: true, value: 'alt+F12' })
  })

  it('修飾キーなし・Shiftだけ・修飾キー1つの通常キーは弾く（全アプリで文字入力を奪うため）', () => {
    for (const input of ['KeyV', 'shift+KeyV', 'ctrl+KeyC', 'alt+KeyA', 'super+KeyV']) {
      const result = normalizeHotkey(input)
      expect(result.ok, input).toBe(false)
    }
  })

  it('pita内部で使うキーと衝突する組み合わせは用途付きで弾く', () => {
    const cases: [string, string][] = [
      ['ctrl+shift+KeyX', '監視の一時停止'],
      ['ctrl+shift+KeyF', 'FIFO'],
      ['ctrl+shift+KeyL', 'LIFO'],
      ['ctrl+shift+KeyZ', 'キューを1件戻す'],
      ['ctrl+KeyV', '貼り付け'],
      ['ctrl+Comma', '設定'],
    ]
    for (const [input, usage] of cases) {
      const result = normalizeHotkey(input)
      expect(result.ok, input).toBe(false)
      if (!result.ok) expect(result.reason).toContain(usage)
    }
  })

  it('編集・IME・システム系の主キーは弾く', () => {
    for (const input of [
      'ctrl+shift+Enter',
      'ctrl+shift+Tab',
      'ctrl+shift+Escape',
      'ctrl+shift+Backspace',
      'ctrl+shift+Convert',
      'ctrl+shift+Numpad1',
      'ctrl+shift+F13',
    ]) {
      expect(normalizeHotkey(input).ok, input).toBe(false)
    }
  })

  it('壊れた入力を弾く', () => {
    for (const input of [
      '',
      'ctrl+',
      'ctrl+ctrl+KeyV',
      'ctrl+shift+KeyV+KeyA',
      'ctrl+shift+UnknownKey',
      'ctrl+shift',
      null,
      undefined,
      42,
      {},
    ]) {
      expect(normalizeHotkey(input).ok, String(input)).toBe(false)
    }
  })
})

describe('hotkeyLabel', () => {
  it('表示用ラベルにする', () => {
    expect(hotkeyLabel('ctrl+shift+KeyV')).toBe('Ctrl+Shift+V')
    expect(hotkeyLabel('ctrl+alt+Space')).toBe('Ctrl+Alt+Space')
    expect(hotkeyLabel('alt+super+Digit1')).toBe('Alt+Win+1')
    expect(hotkeyLabel('ctrl+F9')).toBe('Ctrl+F9')
    expect(hotkeyLabel('ctrl+shift+Comma')).toBe('Ctrl+Shift+,')
    expect(hotkeyLabel('ctrl+shift+ArrowUp')).toBe('Ctrl+Shift+↑')
  })
})

describe('hotkeyFromKeyEvent（キャプチャ）', () => {
  const base = { ctrlKey: false, altKey: false, shiftKey: false, metaKey: false }

  it('押した組み合わせを記録する（物理キー位置 code 基準）', () => {
    expect(
      hotkeyFromKeyEvent({ ...base, code: 'KeyB', key: 'B', ctrlKey: true, altKey: true }),
    ).toEqual({ status: 'captured', value: 'ctrl+alt+KeyB' })
    // 日本語配列でも code が同じなら同じ組み合わせになる
    expect(
      hotkeyFromKeyEvent({ ...base, code: 'Semicolon', key: ';', ctrlKey: true, shiftKey: true }),
    ).toEqual({ status: 'captured', value: 'ctrl+shift+Semicolon' })
  })

  it('修飾キーだけ押している間は待つ', () => {
    for (const code of ['ControlLeft', 'ShiftRight', 'AltLeft', 'MetaLeft']) {
      expect(
        hotkeyFromKeyEvent({ ...base, code, key: 'Control', ctrlKey: true }),
      ).toEqual({ status: 'pending' })
    }
  })

  it('Escで取消できる', () => {
    expect(hotkeyFromKeyEvent({ ...base, code: 'Escape', key: 'Escape' })).toEqual({
      status: 'cancel',
    })
  })

  it('衝突・修飾不足は理由付きで無効にする', () => {
    const reserved = hotkeyFromKeyEvent({
      ...base,
      code: 'KeyX',
      key: 'X',
      ctrlKey: true,
      shiftKey: true,
    })
    expect(reserved.status).toBe('invalid')
    if (reserved.status === 'invalid') expect(reserved.reason).toContain('監視の一時停止')

    const weak = hotkeyFromKeyEvent({ ...base, code: 'KeyC', key: 'c', ctrlKey: true })
    expect(weak.status).toBe('invalid')
  })
})

describe('clampDoubleCtrlInterval', () => {
  it('150〜1000ms、50ms刻みに丸める', () => {
    expect(clampDoubleCtrlInterval(400)).toBe(400)
    expect(clampDoubleCtrlInterval(430)).toBe(450)
    expect(clampDoubleCtrlInterval(10)).toBe(150)
    expect(clampDoubleCtrlInterval(5000)).toBe(1000)
    expect(clampDoubleCtrlInterval(Number.NaN)).toBe(400)
    expect(clampDoubleCtrlInterval('300')).toBe(400)
  })
})

describe('parseHotkeySettings / serializeHotkeySettings', () => {
  it('未保存・壊れたJSONは既定値になる', () => {
    expect(parseHotkeySettings(null)).toEqual(DEFAULT_HOTKEY_SETTINGS)
    expect(parseHotkeySettings('{broken')).toEqual(DEFAULT_HOTKEY_SETTINGS)
    expect(parseHotkeySettings('"text"')).toEqual(DEFAULT_HOTKEY_SETTINGS)
  })

  it('保存した設定を読み戻せる', () => {
    const settings = {
      summon: 'ctrl+alt+KeyB',
      doubleCtrlEnabled: false,
      doubleCtrlIntervalMs: 600,
    }
    expect(parseHotkeySettings(serializeHotkeySettings(settings))).toEqual(settings)
  })

  it('一部だけ壊れていても、読める項目は活かす', () => {
    expect(
      parseHotkeySettings(
        JSON.stringify({
          summon: 'ctrl+shift+KeyX', // 内部キーと衝突 → 既定へ
          doubleCtrlEnabled: false,
          doubleCtrlIntervalMs: 99999, // 範囲外 → 丸める
        }),
      ),
    ).toEqual({
      summon: DEFAULT_HOTKEY_SETTINGS.summon,
      doubleCtrlEnabled: false,
      doubleCtrlIntervalMs: 1000,
    })
  })

  it('serialize は正規化してから書く', () => {
    expect(
      JSON.parse(
        serializeHotkeySettings({
          summon: 'Shift+Control+v',
          doubleCtrlEnabled: true,
          doubleCtrlIntervalMs: 430,
        }),
      ),
    ).toEqual({
      summon: 'ctrl+shift+KeyV',
      doubleCtrlEnabled: true,
      doubleCtrlIntervalMs: 450,
    })
  })
})

import { describe, expect, it } from 'vitest'
import {
  clampDoubleCtrlInterval,
  DEFAULT_HOTKEY_SETTINGS,
  hotkeyFromKeyEvent,
  hotkeyLabel,
  hotkeyMatchesEvent,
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

describe('normalizeHotkey（用途別）', () => {
  it('FIFO/LIFO開始は自分の既定キーを許可し、他用途の既定は用途名付きで弾く', () => {
    expect(normalizeHotkey('ctrl+shift+KeyF', { purpose: 'fifo' })).toEqual({
      ok: true,
      value: 'ctrl+shift+KeyF',
    })
    expect(normalizeHotkey('ctrl+shift+KeyL', { purpose: 'lifo' })).toEqual({
      ok: true,
      value: 'ctrl+shift+KeyL',
    })
    const fifoAsLifo = normalizeHotkey('ctrl+shift+KeyL', { purpose: 'fifo' })
    expect(fifoAsLifo.ok).toBe(false)
    if (!fifoAsLifo.ok) expect(fifoAsLifo.reason).toContain('LIFO開始')
    const summonAsFifo = normalizeHotkey('ctrl+shift+KeyV', { purpose: 'fifo' })
    expect(summonAsFifo.ok).toBe(false)
    if (!summonAsFifo.ok) expect(summonAsFifo.reason).toContain('呼び出し')
  })

  it('内部予約はどの用途でも弾く', () => {
    for (const purpose of ['summon', 'fifo', 'lifo'] as const) {
      for (const input of [
        'ctrl+shift+KeyX',
        'ctrl+shift+KeyZ',
        'ctrl+KeyV',
        'ctrl+Comma',
        'ctrl+KeyP',
        'ctrl+Space',
        'ctrl+KeyZ',
      ]) {
        expect(normalizeHotkey(input, { purpose }).ok, `${purpose} ${input}`).toBe(false)
      }
    }
  })

  it('検証規則は呼び出しキーと同じ（修飾2つ以上、Shift以外1つ+F1〜F12可）', () => {
    expect(normalizeHotkey('ctrl+KeyF', { purpose: 'fifo' }).ok).toBe(false)
    expect(normalizeHotkey('shift+KeyF', { purpose: 'fifo' }).ok).toBe(false)
    expect(normalizeHotkey('ctrl+F9', { purpose: 'fifo' })).toEqual({
      ok: true,
      value: 'ctrl+F9',
    })
    expect(normalizeHotkey('alt+F2', { purpose: 'lifo' })).toEqual({
      ok: true,
      value: 'alt+F2',
    })
    expect(normalizeHotkey('ctrl+shift+Enter', { purpose: 'fifo' }).ok).toBe(false)
  })

  it('現在の設定を渡すと、他用途の現在の組み合わせと重複する入力を弾く', () => {
    const current = {
      summon: 'ctrl+shift+KeyF',
      fifo: 'ctrl+alt+KeyG',
      lifo: 'ctrl+alt+KeyH',
    }
    // FIFO開始を変更済みなので、既定の Ctrl+Shift+F は呼び出しキーにできる
    // （ただし現在の呼び出しキー自体でもあるので、自分の用途は予約から外れる）
    expect(normalizeHotkey('ctrl+shift+KeyF', { purpose: 'summon', current })).toEqual({
      ok: true,
      value: 'ctrl+shift+KeyF',
    })
    // FIFO開始に現在の呼び出しキーは割り当てられない
    const duplicate = normalizeHotkey('ctrl+shift+KeyF', { purpose: 'fifo', current })
    expect(duplicate.ok).toBe(false)
    if (!duplicate.ok) expect(duplicate.reason).toContain('呼び出し')
    // LIFO開始に現在のFIFO開始キーは割り当てられない
    const duplicateLifo = normalizeHotkey('ctrl+alt+KeyG', { purpose: 'lifo', current })
    expect(duplicateLifo.ok).toBe(false)
    if (!duplicateLifo.ok) expect(duplicateLifo.reason).toContain('FIFO開始')
    // 空いた既定キーは他用途に割り当てられる
    expect(normalizeHotkey('ctrl+shift+KeyL', { purpose: 'fifo', current })).toEqual({
      ok: true,
      value: 'ctrl+shift+KeyL',
    })
  })

  it('自分の現在のキーは予約から外れる（キャプチャで無変更で閉じられる）', () => {
    const current = {
      summon: 'ctrl+alt+KeyB',
      fifo: 'ctrl+alt+KeyG',
      lifo: 'ctrl+alt+KeyH',
    }
    for (const purpose of ['summon', 'fifo', 'lifo'] as const) {
      expect(normalizeHotkey(current[purpose], { purpose, current })).toEqual({
        ok: true,
        value: current[purpose],
      })
    }
  })
})

describe('hotkeyFromKeyEvent（用途別キャプチャ）', () => {
  const base = { ctrlKey: false, altKey: false, shiftKey: false, metaKey: false }

  it('FIFO開始のキャプチャでは既定の Ctrl+Shift+F を記録できる', () => {
    expect(
      hotkeyFromKeyEvent(
        { ...base, code: 'KeyF', key: 'F', ctrlKey: true, shiftKey: true },
        { purpose: 'fifo', current: DEFAULT_HOTKEY_SETTINGS },
      ),
    ).toEqual({ status: 'captured', value: 'ctrl+shift+KeyF' })
  })

  it('他用途の現在のキーは用途名付きで無効になる', () => {
    const result = hotkeyFromKeyEvent(
      { ...base, code: 'KeyF', key: 'F', ctrlKey: true, shiftKey: true },
      { purpose: 'summon', current: DEFAULT_HOTKEY_SETTINGS },
    )
    expect(result.status).toBe('invalid')
    if (result.status === 'invalid') expect(result.reason).toContain('FIFO開始')
  })
})

describe('hotkeyMatchesEvent（イベント一致判定）', () => {
  const base = { ctrlKey: false, altKey: false, shiftKey: false, metaKey: false }

  it('修飾キーの完全一致＋物理キーcodeで一致する', () => {
    expect(
      hotkeyMatchesEvent('ctrl+shift+KeyF', {
        ...base,
        code: 'KeyF',
        key: 'F',
        ctrlKey: true,
        shiftKey: true,
      }),
    ).toBe(true)
    // key（文字）が違っても code が同じなら一致する（日本語配列でも同じ位置）
    expect(
      hotkeyMatchesEvent('ctrl+alt+Semicolon', {
        ...base,
        code: 'Semicolon',
        key: '+',
        ctrlKey: true,
        altKey: true,
      }),
    ).toBe(true)
    expect(
      hotkeyMatchesEvent('super+shift+KeyL', {
        ...base,
        code: 'KeyL',
        key: 'L',
        shiftKey: true,
        metaKey: true,
      }),
    ).toBe(true)
    expect(
      hotkeyMatchesEvent('ctrl+F2', { ...base, code: 'F2', key: 'F2', ctrlKey: true }),
    ).toBe(true)
  })

  it('余分・不足の修飾キーや違う主キーは一致しない', () => {
    const event = {
      ...base,
      code: 'KeyF',
      key: 'F',
      ctrlKey: true,
      shiftKey: true,
    }
    expect(hotkeyMatchesEvent('ctrl+shift+KeyF', { ...event, altKey: true })).toBe(false)
    expect(hotkeyMatchesEvent('ctrl+shift+KeyF', { ...event, shiftKey: false })).toBe(false)
    expect(hotkeyMatchesEvent('ctrl+shift+KeyF', { ...event, metaKey: true })).toBe(false)
    expect(hotkeyMatchesEvent('ctrl+shift+KeyL', event)).toBe(false)
    expect(hotkeyMatchesEvent('ctrl+F2', { ...base, code: 'F2', key: 'F2' })).toBe(false)
    expect(hotkeyMatchesEvent('broken', event)).toBe(false)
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
      fifo: 'ctrl+alt+KeyG',
      lifo: 'ctrl+alt+KeyH',
      doubleCtrlEnabled: false,
      doubleCtrlIntervalMs: 600,
    }
    expect(parseHotkeySettings(serializeHotkeySettings(settings))).toEqual(settings)
  })

  it('保存JSONのキー順は summon,fifo,lifo,doubleCtrlEnabled,doubleCtrlIntervalMs', () => {
    expect(Object.keys(JSON.parse(serializeHotkeySettings(DEFAULT_HOTKEY_SETTINGS)))).toEqual([
      'summon',
      'fifo',
      'lifo',
      'doubleCtrlEnabled',
      'doubleCtrlIntervalMs',
    ])
  })

  it('旧保存値（fifo/lifo無し）は既定で読める', () => {
    expect(
      parseHotkeySettings(
        JSON.stringify({
          summon: 'ctrl+alt+KeyB',
          doubleCtrlEnabled: false,
          doubleCtrlIntervalMs: 600,
        }),
      ),
    ).toEqual({
      summon: 'ctrl+alt+KeyB',
      fifo: 'ctrl+shift+KeyF',
      lifo: 'ctrl+shift+KeyL',
      doubleCtrlEnabled: false,
      doubleCtrlIntervalMs: 600,
    })
  })

  it('一部だけ壊れていても、読める項目は活かす', () => {
    expect(
      parseHotkeySettings(
        JSON.stringify({
          summon: 'ctrl+shift+KeyX', // 内部キーと衝突 → 既定へ
          fifo: 'ctrl+alt+KeyG',
          lifo: 'broken', // 読めない → 既定へ
          doubleCtrlEnabled: false,
          doubleCtrlIntervalMs: 99999, // 範囲外 → 丸める
        }),
      ),
    ).toEqual({
      summon: DEFAULT_HOTKEY_SETTINGS.summon,
      fifo: 'ctrl+alt+KeyG',
      lifo: DEFAULT_HOTKEY_SETTINGS.lifo,
      doubleCtrlEnabled: false,
      doubleCtrlIntervalMs: 1000,
    })
  })

  it('serialize は正規化してから書く', () => {
    expect(
      JSON.parse(
        serializeHotkeySettings({
          summon: 'Shift+Control+v',
          fifo: 'alt+control+g',
          lifo: 'ctrl+shift+KeyL',
          doubleCtrlEnabled: true,
          doubleCtrlIntervalMs: 430,
        }),
      ),
    ).toEqual({
      summon: 'ctrl+shift+KeyV',
      fifo: 'ctrl+alt+KeyG',
      lifo: 'ctrl+shift+KeyL',
      doubleCtrlEnabled: true,
      doubleCtrlIntervalMs: 450,
    })
  })

  it('summon がFIFO既定でも、fifo が変更済みならそのまま読める', () => {
    expect(
      parseHotkeySettings(
        JSON.stringify({
          summon: 'ctrl+shift+KeyF',
          fifo: 'ctrl+alt+KeyG',
          lifo: 'ctrl+shift+KeyL',
          doubleCtrlEnabled: true,
          doubleCtrlIntervalMs: 400,
        }),
      ),
    ).toMatchObject({
      summon: 'ctrl+shift+KeyF',
      fifo: 'ctrl+alt+KeyG',
      lifo: 'ctrl+shift+KeyL',
    })
  })

  it('重複した保存値は summon > fifo > lifo の優先順位で倒す', () => {
    // summon と fifo が同じ → summon を残し fifo を既定へ
    expect(
      parseHotkeySettings(
        JSON.stringify({ summon: 'ctrl+alt+KeyB', fifo: 'ctrl+alt+KeyB' }),
      ),
    ).toMatchObject({ summon: 'ctrl+alt+KeyB', fifo: 'ctrl+shift+KeyF' })
    // fifo と lifo が同じ → fifo を残し lifo を既定へ
    expect(
      parseHotkeySettings(
        JSON.stringify({ fifo: 'ctrl+alt+KeyG', lifo: 'ctrl+alt+KeyG' }),
      ),
    ).toMatchObject({ fifo: 'ctrl+alt+KeyG', lifo: 'ctrl+shift+KeyL' })
    // 全部同じ → summon だけ残る
    expect(
      parseHotkeySettings(
        JSON.stringify({
          summon: 'ctrl+alt+KeyB',
          fifo: 'ctrl+alt+KeyB',
          lifo: 'ctrl+alt+KeyB',
        }),
      ),
    ).toMatchObject({
      summon: 'ctrl+alt+KeyB',
      fifo: 'ctrl+shift+KeyF',
      lifo: 'ctrl+shift+KeyL',
    })
  })

  it('既定が他用途と重なる場合は次点（ctrl+alt+…）へ倒す', () => {
    // summon が FIFO既定を取っている → fifo は次点
    expect(
      parseHotkeySettings(JSON.stringify({ summon: 'ctrl+shift+KeyF' })),
    ).toMatchObject({ summon: 'ctrl+shift+KeyF', fifo: 'ctrl+alt+KeyF' })
    // summon と fifo が同じで、それが FIFO既定 → fifo は次点
    expect(
      parseHotkeySettings(
        JSON.stringify({ summon: 'ctrl+shift+KeyF', fifo: 'ctrl+shift+KeyF' }),
      ),
    ).toMatchObject({ summon: 'ctrl+shift+KeyF', fifo: 'ctrl+alt+KeyF' })
    // fifo が LIFO既定を取っている → lifo は次点
    expect(
      parseHotkeySettings(JSON.stringify({ fifo: 'ctrl+shift+KeyL' })),
    ).toMatchObject({ fifo: 'ctrl+shift+KeyL', lifo: 'ctrl+alt+KeyL' })
    // summon が壊れていて fifo が summon既定を取っている
    // → summon（優先）が既定を取り、fifo が既定へ倒れる
    expect(
      parseHotkeySettings(
        JSON.stringify({ summon: 'broken', fifo: 'ctrl+shift+KeyV' }),
      ),
    ).toMatchObject({ summon: 'ctrl+shift+KeyV', fifo: 'ctrl+shift+KeyF' })
  })

  it('既定と次点の両方が取られていても重複しない組み合わせへ倒す', () => {
    expect(
      parseHotkeySettings(
        JSON.stringify({
          summon: 'ctrl+shift+KeyL',
          fifo: 'ctrl+alt+KeyL',
          lifo: 'broken',
        }),
      ),
    ).toMatchObject({
      summon: 'ctrl+shift+KeyL',
      fifo: 'ctrl+alt+KeyL',
      lifo: 'ctrl+alt+shift+KeyL',
    })
  })

  it('serialize でも重複はサニタイズされる', () => {
    expect(
      JSON.parse(
        serializeHotkeySettings({
          summon: 'ctrl+shift+KeyF',
          fifo: 'ctrl+shift+KeyF',
          lifo: 'ctrl+shift+KeyL',
          doubleCtrlEnabled: true,
          doubleCtrlIntervalMs: 400,
        }),
      ),
    ).toMatchObject({ summon: 'ctrl+shift+KeyF', fifo: 'ctrl+alt+KeyF' })
  })
})

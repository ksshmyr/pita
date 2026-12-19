import { describe, expect, it } from 'vitest'
import { expandMacros, inspectMacros } from './macro'

// 2026-12-19 は土曜日。ローカル時刻で組み立てる（TZに依存しない）。
const NOW = new Date(2026, 11, 19, 9, 5, 3)

describe('日時マクロ', () => {
  it('{{date}} は yyyy/MM/dd、{{time}} は HH:mm、{{datetime}} は両方', () => {
    expect(expandMacros('{{date}}', { now: NOW }).text).toBe('2026/12/19')
    expect(expandMacros('{{time}}', { now: NOW }).text).toBe('09:05')
    expect(expandMacros('{{datetime}}', { now: NOW }).text).toBe('2026/12/19 09:05')
  })

  it('書式指定できる（コロンを含む時刻書式も可）', () => {
    expect(expandMacros('{{date:yyyy-MM-dd HH:mm:ss}}', { now: NOW }).text).toBe(
      '2026-12-19 09:05:03',
    )
    expect(expandMacros('{{date:yyyy年M月d日}}', { now: NOW }).text).toBe('2026年12月19日')
    expect(expandMacros('{{date:yy/M/d H:m:s}}', { now: NOW }).text).toBe('26/12/19 9:5:3')
  })

  it('曜日・午前午後・12時間表記', () => {
    expect(expandMacros('{{date:EEE}}', { now: NOW }).text).toBe('土')
    expect(expandMacros('{{date:EEEE}}', { now: NOW }).text).toBe('土曜日')
    expect(expandMacros('{{time:a hh:mm}}', { now: NOW }).text).toBe('午前 09:05')
    const pm = new Date(2026, 11, 19, 15, 5)
    expect(expandMacros('{{time:a h:mm}}', { now: pm }).text).toBe('午後 3:05')
    const midnight = new Date(2026, 11, 19, 0, 5)
    expect(expandMacros('{{time:h:mm}}', { now: midnight }).text).toBe('12:05')
  })

  it("引用符で囲んだ部分は書式記号でもそのまま出す", () => {
    expect(expandMacros("{{date:yyyy/MM/dd'T'HH:mm}}", { now: NOW }).text).toBe(
      '2026/12/19T09:05',
    )
    expect(expandMacros("{{date:'date:' yyyy}}", { now: NOW }).text).toBe('date: 2026')
  })

  it('オフセット: +1d / -3h / +1w / +30m / -90s', () => {
    expect(expandMacros('{{date+1d}}', { now: NOW }).text).toBe('2026/12/20')
    expect(expandMacros('{{date-1d}}', { now: NOW }).text).toBe('2026/12/18')
    expect(expandMacros('{{time-3h}}', { now: NOW }).text).toBe('06:05')
    expect(expandMacros('{{date+1w}}', { now: NOW }).text).toBe('2026/12/26')
    expect(expandMacros('{{time+30m}}', { now: NOW }).text).toBe('09:35')
    expect(expandMacros('{{time-90s:HH:mm:ss}}', { now: NOW }).text).toBe('09:03:33')
  })

  it('オフセットと書式の併用・複合オフセット', () => {
    expect(expandMacros('{{date+1d:yyyy/MM/dd HH:mm}}', { now: NOW }).text).toBe(
      '2026/12/20 09:05',
    )
    expect(expandMacros('{{datetime+1d+12h}}', { now: NOW }).text).toBe('2026/12/20 21:05')
    expect(expandMacros('{{date+1d-2h:MM/dd HH:mm}}', { now: NOW }).text).toBe('12/20 07:05')
  })

  it('月・年のオフセットは月末で丸める（1/31 +1M → 2/28）', () => {
    const jan31 = new Date(2026, 0, 31, 9, 0)
    expect(expandMacros('{{date+1M}}', { now: jan31 }).text).toBe('2026/02/28')
    const leap = new Date(2028, 1, 29, 9, 0)
    expect(expandMacros('{{date+1y}}', { now: leap }).text).toBe('2029/02/28')
    expect(expandMacros('{{date-1M}}', { now: NOW }).text).toBe('2026/11/19')
  })

  it('年またぎ・日またぎ', () => {
    const nye = new Date(2026, 11, 31, 23, 30)
    expect(expandMacros('{{datetime+1h}}', { now: nye }).text).toBe('2027/01/01 00:30')
  })

  it('前後の空白と大文字の名前を許す', () => {
    expect(expandMacros('{{ date }}', { now: NOW }).text).toBe('2026/12/19')
    expect(expandMacros('{{DATE}}', { now: NOW }).text).toBe('2026/12/19')
    expect(expandMacros('{{date +1d : yyyy/MM/dd}}', { now: NOW }).text).toBe('2026/12/20')
  })

  it('同じ展開内では now が共通（日付と時刻がずれない）', () => {
    const result = expandMacros('{{date}} {{time}} {{date+1d}}', { now: NOW })
    expect(result.text).toBe('2026/12/19 09:05 2026/12/20')
    expect(result.warnings).toEqual([])
  })
})

describe('クリップボード差し込み', () => {
  it('{{clipboard}} に現在の内容を差し込む', () => {
    const result = expandMacros('件名: {{clipboard}} です', {
      now: NOW,
      clipboard: '請求書',
    })
    expect(result.text).toBe('件名: 請求書 です')
    expect(result.warnings).toEqual([])
  })

  it('空文字のクリップボードは空に展開する（警告なし）', () => {
    const result = expandMacros('[{{clipboard}}]', { now: NOW, clipboard: '' })
    expect(result.text).toBe('[]')
    expect(result.warnings).toEqual([])
  })

  it('読めない（null/未指定）ときは記法を残して警告する', () => {
    for (const clipboard of [null, undefined]) {
      const result = expandMacros('[{{clipboard}}]', { now: NOW, clipboard })
      expect(result.text).toBe('[{{clipboard}}]')
      expect(result.warnings).toEqual([
        { macro: '{{clipboard}}', reason: 'clipboard-unavailable' },
      ])
    }
  })

  it('差し込んだ内容の中のマクロは再展開しない', () => {
    const result = expandMacros('{{clipboard}}', { now: NOW, clipboard: '{{date}}' })
    expect(result.text).toBe('{{date}}')
  })

  it('複数回使っても同じ内容が入る', () => {
    const result = expandMacros('{{clipboard}}/{{clipboard}}', {
      now: NOW,
      clipboard: '甲',
    })
    expect(result.text).toBe('甲/甲')
  })
})

describe('FIFO差し込み', () => {
  it('{{fifo}} は次の1件を差し込み、1件消費する', () => {
    const result = expandMacros('宛先: {{fifo}}', { now: NOW, fifo: ['田中', '佐藤'] })
    expect(result.text).toBe('宛先: 田中')
    expect(result.fifoConsumed).toBe(1)
    expect(result.warnings).toEqual([])
  })

  it('{{fifo}} を複数書くと順に消費する', () => {
    const result = expandMacros('{{fifo}} と {{fifo}}', {
      now: NOW,
      fifo: ['田中', '佐藤', '鈴木'],
    })
    expect(result.text).toBe('田中 と 佐藤')
    expect(result.fifoConsumed).toBe(2)
  })

  it('{{fifo:rest}} は残り全部を改行連結して全部消費する', () => {
    const result = expandMacros('一覧:\n{{fifo:rest}}', {
      now: NOW,
      fifo: ['甲', '乙', '丙'],
    })
    expect(result.text).toBe('一覧:\n甲\n乙\n丙')
    expect(result.fifoConsumed).toBe(3)
  })

  it('{{fifo:all}} は rest の別名。next→rest の順でも消費が続く', () => {
    const result = expandMacros('{{fifo}} / {{fifo:all}}', {
      now: NOW,
      fifo: ['甲', '乙', '丙'],
    })
    expect(result.text).toBe('甲 / 乙\n丙')
    expect(result.fifoConsumed).toBe(3)
  })

  it('キューが空なら記法を残して警告し、消費しない', () => {
    for (const fifo of [[], undefined]) {
      const result = expandMacros('[{{fifo}}]', { now: NOW, fifo })
      expect(result.text).toBe('[{{fifo}}]')
      expect(result.fifoConsumed).toBe(0)
      expect(result.warnings).toEqual([{ macro: '{{fifo}}', reason: 'fifo-empty' }])
    }
    const rest = expandMacros('[{{fifo:rest}}]', { now: NOW, fifo: [] })
    expect(rest.text).toBe('[{{fifo:rest}}]')
    expect(rest.warnings).toEqual([{ macro: '{{fifo:rest}}', reason: 'fifo-empty' }])
  })

  it('足りない分だけ記法が残る', () => {
    const result = expandMacros('{{fifo}} {{fifo}}', { now: NOW, fifo: ['甲'] })
    expect(result.text).toBe('甲 {{fifo}}')
    expect(result.fifoConsumed).toBe(1)
    expect(result.warnings).toHaveLength(1)
  })

  it('次が画像（null）なら差し込まず消費もしない', () => {
    const result = expandMacros('[{{fifo}}]', { now: NOW, fifo: [null, '甲'] })
    expect(result.text).toBe('[{{fifo}}]')
    expect(result.fifoConsumed).toBe(0)
    expect(result.warnings).toEqual([{ macro: '{{fifo}}', reason: 'fifo-image' }])
  })

  it('rest は画像を除いて連結し、画像分も消費して警告する', () => {
    const result = expandMacros('{{fifo:rest}}', { now: NOW, fifo: ['甲', null, '乙'] })
    expect(result.text).toBe('甲\n乙')
    expect(result.fifoConsumed).toBe(3)
    expect(result.warnings).toEqual([{ macro: '{{fifo:rest}}', reason: 'fifo-image' }])
  })

  it('rest が画像だけなら記法を残し消費しない', () => {
    const result = expandMacros('[{{fifo:rest}}]', { now: NOW, fifo: [null] })
    expect(result.text).toBe('[{{fifo:rest}}]')
    expect(result.fifoConsumed).toBe(0)
    expect(result.warnings).toEqual([{ macro: '{{fifo:rest}}', reason: 'fifo-image' }])
  })

  it('差し込んだFIFOデータの中のマクロは再展開しない', () => {
    const result = expandMacros('{{fifo}}', { now: NOW, fifo: ['{{date}}'] })
    expect(result.text).toBe('{{date}}')
  })
})

describe('未知・不正なマクロ', () => {
  it('未知の名前はそのまま残して警告する', () => {
    const result = expandMacros('{{foo}} {{date}}', { now: NOW })
    expect(result.text).toBe('{{foo}} 2026/12/19')
    expect(result.warnings).toEqual([{ macro: '{{foo}}', reason: 'unknown' }])
  })

  it('不正なオフセット・引数はそのまま残して警告する', () => {
    const cases = [
      '{{date+1x}}',
      '{{date+1}}',
      '{{date1d}}',
      '{{date:}}',
      '{{clipboard:foo}}',
      '{{clipboard+1d}}',
      '{{fifo:foo}}',
      '{{fifo+1}}',
      '{{}}',
      '{{ }}',
    ]
    for (const macro of cases) {
      const result = expandMacros(macro, { now: NOW, clipboard: '甲', fifo: ['乙'] })
      expect(result.text, macro).toBe(macro)
      expect(result.warnings, macro).toHaveLength(1)
      expect(result.fifoConsumed, macro).toBe(0)
    }
  })

  it('閉じ忘れ・単独の波括弧はそのまま（警告なし）', () => {
    const result = expandMacros('{{date と {date} と }}', { now: NOW })
    expect(result.text).toBe('{{date と {date} と }}')
    expect(result.warnings).toEqual([])
  })

  it('\\{{ でエスケープすると記法のまま出る', () => {
    const result = expandMacros('\\{{date}} は {{date}}', { now: NOW })
    expect(result.text).toBe('{{date}} は 2026/12/19')
    expect(result.warnings).toEqual([])
  })

  it('マクロのない文はそのまま', () => {
    const result = expandMacros('普通の定型文です。', { now: NOW })
    expect(result).toEqual({ text: '普通の定型文です。', warnings: [], fifoConsumed: 0 })
  })
})

describe('inspectMacros', () => {
  it('マクロの有無と、必要な入力を判定する', () => {
    expect(inspectMacros('普通の文')).toEqual({
      hasMacro: false,
      needsClipboard: false,
      needsFifo: false,
    })
    expect(inspectMacros('{{date}}')).toEqual({
      hasMacro: true,
      needsClipboard: false,
      needsFifo: false,
    })
    expect(inspectMacros('{{clipboard}} と {{fifo:rest}}')).toEqual({
      hasMacro: true,
      needsClipboard: true,
      needsFifo: true,
    })
  })

  it('未知・不正なマクロも hasMacro だが、入力は要求しない', () => {
    expect(inspectMacros('{{foo}} {{clipboard:x}}')).toEqual({
      hasMacro: true,
      needsClipboard: false,
      needsFifo: false,
    })
  })

  it('エスケープされた記法はマクロとみなさない', () => {
    expect(inspectMacros('\\{{clipboard}}').hasMacro).toBe(false)
  })
})

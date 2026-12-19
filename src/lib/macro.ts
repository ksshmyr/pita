/**
 * 定型文マクロ（クリボーの定型文マクロの狭い範囲）。
 * 編集中・保存時は記法のまま持ち、貼り付け/コピーの実行時にだけ展開する。
 *
 * 記法:
 *   {{date}}                        今日の日付（yyyy/MM/dd）
 *   {{time}}                        現在時刻（HH:mm）
 *   {{datetime}}                    日時（yyyy/MM/dd HH:mm）
 *   {{date:yyyy-MM-dd HH:mm:ss}}    書式指定（: の後ろが書式。時刻のコロンも可）
 *   {{date+1d}} {{time-3h}}         オフセット（単位 y M w d h m s、複合可: +1d+12h）
 *   {{date+1d:yyyy/MM/dd}}          オフセット＋書式
 *   {{clipboard}}                   現在のクリップボード内容を差し込む
 *   {{fifo}}                        FIFO/LIFOキューの次の1件を差し込み、1件消費する
 *   {{fifo:rest}}                   キューの残り全部を改行連結して全部消費する（all も可）
 *   \{{date}}                       エスケープ（記法のまま出す）
 *
 * 書式記号: yyyy yy / MM M（月）/ dd d / HH H（24時）/ hh h（12時）/
 *           mm m（分）/ ss s / EEE（土）/ EEEE（土曜日）/ a（午前・午後）。
 *           '...' で囲むと記号でもそのまま出る。記号でない文字はそのまま。
 * オフセット単位: y=年 M=月 w=週 d=日 h=時 m=分 s=秒（M と m は大文字小文字で区別）。
 *
 * 未知・不正なマクロ、読めないクリップボード、空のキューは、
 * 記法をそのまま残して warnings に理由を返す（貼り付け先で気づけるように）。
 * 差し込んだ内容（クリップボード/FIFOデータ）の中の記法は再展開しない。
 */

export interface MacroContext {
  /** 基準時刻。省略時は実行時刻。1回の展開では全マクロ共通 */
  now?: Date
  /** 現在のクリップボード内容。null/未指定は「読めなかった」 */
  clipboard?: string | null
  /**
   * FIFO/LIFOキューの残り（貼る順）。画像などテキストでない項目は null。
   * 未指定は空のキュー扱い。
   */
  fifo?: readonly (string | null)[]
}

export type MacroWarningReason =
  | 'unknown'
  | 'invalid'
  | 'clipboard-unavailable'
  | 'fifo-empty'
  | 'fifo-image'

export interface MacroWarning {
  /** 展開できなかった記法そのまま（例: {{foo}}） */
  macro: string
  reason: MacroWarningReason
}

export interface MacroResult {
  text: string
  warnings: MacroWarning[]
  /** キュー先頭から消費した件数（呼び出し側がキューの位置を進める） */
  fifoConsumed: number
}

export interface MacroInfo {
  /** 未知・不正なものも含め、展開対象の記法があるか */
  hasMacro: boolean
  /** 有効な {{clipboard}} があり、クリップボードを読む必要があるか */
  needsClipboard: boolean
  /** 有効な {{fifo}} 系があり、キューを参照する必要があるか */
  needsFifo: boolean
}

type ParsedMacro =
  | { kind: 'date'; format: string; offset: OffsetTerm[] }
  | { kind: 'clipboard' }
  | { kind: 'fifo'; rest: boolean }
  | { kind: 'unknown' }
  | { kind: 'invalid' }

interface OffsetTerm {
  amount: number
  unit: string
}

const DEFAULT_FORMATS: Record<string, string> = {
  date: 'yyyy/MM/dd',
  time: 'HH:mm',
  datetime: 'yyyy/MM/dd HH:mm',
}

const OFFSET_RE = /^([+-]\d+[yMwdhms])+$/
const OFFSET_TERM_RE = /([+-]\d+)([yMwdhms])/g

/** {{...}} の中身を解釈する。名前は大文字小文字を区別しない。 */
function parseMacro(inner: string): ParsedMacro {
  const trimmed = inner.trim()
  const nameMatch = /^([A-Za-z]+)([\s\S]*)$/.exec(trimmed)
  if (!nameMatch) return { kind: 'invalid' }
  const name = nameMatch[1].toLowerCase()
  const rest = nameMatch[2].trim()

  if (name in DEFAULT_FORMATS) {
    const colon = rest.indexOf(':')
    const offsetPart = (colon >= 0 ? rest.slice(0, colon) : rest).trim()
    const format = colon >= 0 ? rest.slice(colon + 1).trim() : DEFAULT_FORMATS[name]
    if (!format) return { kind: 'invalid' }
    const offset: OffsetTerm[] = []
    if (offsetPart) {
      if (!OFFSET_RE.test(offsetPart)) return { kind: 'invalid' }
      for (const term of offsetPart.matchAll(OFFSET_TERM_RE)) {
        offset.push({ amount: Number(term[1]), unit: term[2] })
      }
    }
    return { kind: 'date', format, offset }
  }

  if (name === 'clipboard') {
    return rest === '' ? { kind: 'clipboard' } : { kind: 'invalid' }
  }

  if (name === 'fifo') {
    if (rest === '' || rest === ':next') return { kind: 'fifo', rest: false }
    if (rest === ':rest' || rest === ':all') return { kind: 'fifo', rest: true }
    return { kind: 'invalid' }
  }

  return { kind: 'unknown' }
}

// \{{ はエスケープ。走査前にプレースホルダへ退避し、最後に戻す。
// プレースホルダは通常の定型文に現れない制御文字を使う。
const ESCAPED_OPEN = '\u0000pita-macro-open\u0000'
const MACRO_RE = /\{\{([^{}]*)\}\}/g

function* scanMacros(text: string): Generator<{ raw: string; parsed: ParsedMacro }> {
  const unescaped = text.replace(/\\\{\{/g, ESCAPED_OPEN)
  for (const match of unescaped.matchAll(MACRO_RE)) {
    yield { raw: match[0], parsed: parseMacro(match[1]) }
  }
}

/** 展開前に、クリップボード読みやキュー参照が要るかを判定する。 */
export function inspectMacros(text: string): MacroInfo {
  const info: MacroInfo = { hasMacro: false, needsClipboard: false, needsFifo: false }
  for (const { parsed } of scanMacros(text)) {
    info.hasMacro = true
    if (parsed.kind === 'clipboard') info.needsClipboard = true
    if (parsed.kind === 'fifo') info.needsFifo = true
  }
  return info
}

/** 月・年の加減。月末日は移動先の月末で丸める（1/31 +1M → 2/28）。 */
function addMonths(date: Date, months: number): void {
  const day = date.getDate()
  date.setDate(1)
  date.setMonth(date.getMonth() + months)
  const lastDay = new Date(date.getFullYear(), date.getMonth() + 1, 0).getDate()
  date.setDate(Math.min(day, lastDay))
}

function applyOffset(now: Date, offset: OffsetTerm[]): Date {
  const date = new Date(now.getTime())
  for (const { amount, unit } of offset) {
    switch (unit) {
      case 'y':
        addMonths(date, amount * 12)
        break
      case 'M':
        addMonths(date, amount)
        break
      case 'w':
        date.setDate(date.getDate() + amount * 7)
        break
      case 'd':
        date.setDate(date.getDate() + amount)
        break
      case 'h':
        date.setHours(date.getHours() + amount)
        break
      case 'm':
        date.setMinutes(date.getMinutes() + amount)
        break
      case 's':
        date.setSeconds(date.getSeconds() + amount)
        break
    }
  }
  return date
}

const WEEKDAYS = ['日', '月', '火', '水', '木', '金', '土']
const pad2 = (n: number) => String(n).padStart(2, '0')

/** 書式記号を置換する。長い記号から先に見る（EEEE > EEE、yyyy > yy）。 */
function formatDate(date: Date, format: string): string {
  const hour12 = date.getHours() % 12 === 0 ? 12 : date.getHours() % 12
  const tokens: [string, string][] = [
    ['yyyy', String(date.getFullYear()).padStart(4, '0')],
    ['EEEE', `${WEEKDAYS[date.getDay()]}曜日`],
    ['EEE', WEEKDAYS[date.getDay()]],
    ['yy', pad2(date.getFullYear() % 100)],
    ['MM', pad2(date.getMonth() + 1)],
    ['dd', pad2(date.getDate())],
    ['HH', pad2(date.getHours())],
    ['hh', pad2(hour12)],
    ['mm', pad2(date.getMinutes())],
    ['ss', pad2(date.getSeconds())],
    ['M', String(date.getMonth() + 1)],
    ['d', String(date.getDate())],
    ['H', String(date.getHours())],
    ['h', String(hour12)],
    ['m', String(date.getMinutes())],
    ['s', String(date.getSeconds())],
    ['a', date.getHours() < 12 ? '午前' : '午後'],
  ]
  let out = ''
  let i = 0
  while (i < format.length) {
    if (format[i] === "'") {
      if (format[i + 1] === "'") {
        out += "'"
        i += 2
        continue
      }
      const end = format.indexOf("'", i + 1)
      if (end < 0) {
        out += format.slice(i + 1)
        break
      }
      out += format.slice(i + 1, end)
      i = end + 1
      continue
    }
    const token = tokens.find(([symbol]) => format.startsWith(symbol, i))
    if (token) {
      out += token[1]
      i += token[0].length
    } else {
      out += format[i]
      i += 1
    }
  }
  return out
}

/**
 * 定型文のマクロを展開する純粋関数。
 * now・clipboard・fifo は引数注入（テストと実行経路の分離のため）。
 */
export function expandMacros(text: string, context: MacroContext = {}): MacroResult {
  const now = context.now ?? new Date()
  const fifo = context.fifo ?? []
  const warnings: MacroWarning[] = []
  let fifoConsumed = 0

  const unescaped = text.replace(/\\\{\{/g, ESCAPED_OPEN)
  const expanded = unescaped.replace(MACRO_RE, (raw: string, inner: string) => {
    const parsed = parseMacro(inner)
    switch (parsed.kind) {
      case 'date': {
        const date = applyOffset(now, parsed.offset)
        if (Number.isNaN(date.getTime())) {
          warnings.push({ macro: raw, reason: 'invalid' })
          return raw
        }
        return formatDate(date, parsed.format)
      }
      case 'clipboard': {
        if (context.clipboard == null) {
          warnings.push({ macro: raw, reason: 'clipboard-unavailable' })
          return raw
        }
        return context.clipboard
      }
      case 'fifo': {
        const remaining = fifo.slice(fifoConsumed)
        if (remaining.length === 0) {
          warnings.push({ macro: raw, reason: 'fifo-empty' })
          return raw
        }
        if (!parsed.rest) {
          const next = remaining[0]
          if (next == null) {
            warnings.push({ macro: raw, reason: 'fifo-image' })
            return raw
          }
          fifoConsumed += 1
          return next
        }
        const texts = remaining.filter((item): item is string => item != null)
        if (texts.length === 0) {
          warnings.push({ macro: raw, reason: 'fifo-image' })
          return raw
        }
        if (texts.length < remaining.length) {
          warnings.push({ macro: raw, reason: 'fifo-image' })
        }
        fifoConsumed += remaining.length
        return texts.join('\n')
      }
      case 'unknown':
        warnings.push({ macro: raw, reason: 'unknown' })
        return raw
      case 'invalid':
        warnings.push({ macro: raw, reason: 'invalid' })
        return raw
    }
  })

  return {
    text: expanded.split(ESCAPED_OPEN).join('{{'),
    warnings,
    fifoConsumed,
  }
}

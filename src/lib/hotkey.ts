/**
 * 呼び出しホットキーの設定（純粋ロジック）。
 *
 * - 呼び出しキー: global-shortcut（既定 Ctrl+Shift+V）を変更可能にする。
 *   正規形は "ctrl+shift+KeyV" のような文字列で、主キーは物理キー位置
 *   （KeyboardEvent.code / global-hotkey の Code 名）で持つ。
 *   日本語配列でも同じ位置のキーが同じ組み合わせになる。
 *   Rust側（src-tauri/src/lib.rs の parse_summon_hotkey）が同じ規則で
 *   検証するので、規則を変えるときは両方を揃えること。
 * - Ctrl 2回押し: 有効/無効と間隔（既定400ms）を調整可能にする。
 *   実際の検出は Rust側の低レベルフックが担う。
 *
 * 登録（OSへの global-shortcut 登録）の成否はここでは扱わない。
 * 競合で登録に失敗したときの「旧設定に戻す」は呼び出し側の責務。
 */

export interface HotkeySettings {
  /** 呼び出しキーの正規形（例: 'ctrl+shift+KeyV'） */
  summon: string
  /** Ctrl 2回押しで呼び出すか */
  doubleCtrlEnabled: boolean
  /** Ctrl 2回押しとみなす間隔（ミリ秒） */
  doubleCtrlIntervalMs: number
}

export const HOTKEY_STORAGE_KEY = 'pita-hotkey'

export const DOUBLE_CTRL_INTERVAL_DEFAULT = 400
export const DOUBLE_CTRL_INTERVAL_MIN = 150
export const DOUBLE_CTRL_INTERVAL_MAX = 1000
export const DOUBLE_CTRL_INTERVAL_STEP = 50

export const DEFAULT_HOTKEY_SETTINGS: HotkeySettings = {
  summon: 'ctrl+shift+KeyV',
  doubleCtrlEnabled: true,
  doubleCtrlIntervalMs: DOUBLE_CTRL_INTERVAL_DEFAULT,
}

type Modifier = 'ctrl' | 'alt' | 'shift' | 'super'

/** 正規形での修飾キーの並び（表示もこの順） */
const MODIFIER_ORDER: Modifier[] = ['ctrl', 'alt', 'shift', 'super']

const MODIFIER_ALIASES: Record<string, Modifier> = {
  ctrl: 'ctrl',
  control: 'ctrl',
  alt: 'alt',
  option: 'alt',
  shift: 'shift',
  super: 'super',
  meta: 'super',
  cmd: 'super',
  command: 'super',
  win: 'super',
  windows: 'super',
}

/**
 * 主キーに使える物理キー（KeyboardEvent.code）。
 * Enter / Tab / Esc / Backspace 等の編集・システムキー、IMEキー
 * （変換/無変換/かな）、テンキー（機種差が大きい）は含めない。
 */
const ALLOWED_KEYS = new Set<string>([
  ...'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('').map((c) => `Key${c}`),
  ...'0123456789'.split('').map((c) => `Digit${c}`),
  ...Array.from({ length: 12 }, (_, i) => `F${i + 1}`),
  'Space',
  'Comma',
  'Period',
  'Slash',
  'Semicolon',
  'Quote',
  'BracketLeft',
  'BracketRight',
  'Minus',
  'Equal',
  'Backslash',
  'Backquote',
  'ArrowUp',
  'ArrowDown',
  'ArrowLeft',
  'ArrowRight',
  'Home',
  'End',
  'PageUp',
  'PageDown',
  'Insert',
  'Delete',
])

const KEY_ALIASES: Record<string, string> = {
  ' ': 'Space',
  space: 'Space',
  ',': 'Comma',
  '.': 'Period',
  '/': 'Slash',
  ';': 'Semicolon',
  "'": 'Quote',
  '[': 'BracketLeft',
  ']': 'BracketRight',
  '-': 'Minus',
  '=': 'Equal',
  '\\': 'Backslash',
  '`': 'Backquote',
  up: 'ArrowUp',
  down: 'ArrowDown',
  left: 'ArrowLeft',
  right: 'ArrowRight',
  del: 'Delete',
  pgup: 'PageUp',
  pgdn: 'PageDown',
}

/**
 * pita内部で既に使っている組み合わせ（正規形 → 用途）。
 * 呼び出しキーにすると全アプリで横取りして内部操作を壊すため禁止する。
 * 修飾キー不足の規則でも弾けるものも、理由を具体的に出すため載せる。
 */
export const RESERVED_HOTKEYS: Record<string, string> = {
  'ctrl+shift+KeyX': '監視の一時停止',
  'ctrl+shift+KeyF': 'FIFO開始',
  'ctrl+shift+KeyL': 'LIFO開始',
  'ctrl+shift+KeyZ': 'キューを1件戻す',
  'ctrl+KeyV': '貼り付け（FIFOモード中はキューの次を貼る）',
  'ctrl+Comma': '設定の開閉',
  'ctrl+KeyP': '定型文にピン留め',
  'ctrl+Space': 'まとめ選択',
  'ctrl+KeyZ': '削除の取り消し／キューを1件戻す',
}

export type HotkeyValidation =
  | { ok: true; value: string }
  | { ok: false; reason: string }

function normalizeKeyToken(token: string): string | null {
  const lower = token.toLowerCase()
  if (lower in KEY_ALIASES) return KEY_ALIASES[lower]
  if (/^[a-z]$/.test(lower)) return `Key${lower.toUpperCase()}`
  if (/^[0-9]$/.test(lower)) return `Digit${lower}`
  // Code名そのもの（KeyV / Digit1 / F9 / Space / ArrowUp …）は大文字小文字を吸収
  for (const key of ALLOWED_KEYS) {
    if (key.toLowerCase() === lower) return key
  }
  return null
}

/**
 * 呼び出しキーの入力を検証して正規形にする。
 * 規則:
 * - 修飾キーは2つ以上。ただし Shift以外1つ＋F1〜F12 は可
 *   （Ctrl+C のような単独修飾を全アプリから奪わないため）
 * - 主キーは ALLOWED_KEYS のみ
 * - RESERVED_HOTKEYS と衝突しない
 */
export function normalizeHotkey(input: unknown): HotkeyValidation {
  if (typeof input !== 'string' || input.trim() === '') {
    return { ok: false, reason: 'キーの組み合わせが空です' }
  }
  const modifiers = new Set<Modifier>()
  let mainKey: string | null = null
  for (const rawToken of input.split('+')) {
    const token = rawToken.trim()
    if (token === '') {
      return { ok: false, reason: `キーの組み合わせを読めません: ${input}` }
    }
    const modifier = MODIFIER_ALIASES[token.toLowerCase()]
    if (modifier) {
      if (mainKey) {
        return { ok: false, reason: '修飾キーは主キーより前に書いてください' }
      }
      if (modifiers.has(modifier)) {
        return { ok: false, reason: `修飾キーが重複しています: ${token}` }
      }
      modifiers.add(modifier)
      continue
    }
    if (mainKey) {
      return { ok: false, reason: '主キーは1つだけにしてください' }
    }
    mainKey = normalizeKeyToken(token)
    if (!mainKey) {
      return {
        ok: false,
        reason: `「${token}」は呼び出しキーに使えません（文字・数字・F1〜F12・記号キーなどを使ってください）`,
      }
    }
  }
  if (!mainKey) {
    return { ok: false, reason: '修飾キーだけでは呼び出しキーにできません' }
  }
  const value = [...MODIFIER_ORDER.filter((m) => modifiers.has(m)), mainKey].join('+')
  const reservedUsage = RESERVED_HOTKEYS[value]
  if (reservedUsage) {
    return {
      ok: false,
      reason: `${hotkeyLabel(value)} は「${reservedUsage}」で使っているため、呼び出しキーにできません`,
    }
  }
  const isFunctionKey = /^F([1-9]|1[0-2])$/.test(mainKey)
  const singleNonShift = modifiers.size === 1 && !modifiers.has('shift')
  if (modifiers.size < 2 && !(singleNonShift && isFunctionKey)) {
    return {
      ok: false,
      reason:
        '修飾キーを2つ以上組み合わせてください（F1〜F12 のときだけ1つでも可）。' +
        '単独の組み合わせは他のアプリの操作を奪ってしまいます',
    }
  }
  return { ok: true, value }
}

const KEY_LABELS: Record<string, string> = {
  Space: 'Space',
  Comma: ',',
  Period: '.',
  Slash: '/',
  Semicolon: ';',
  Quote: "'",
  BracketLeft: '[',
  BracketRight: ']',
  Minus: '-',
  Equal: '=',
  Backslash: '\\',
  Backquote: '`',
  ArrowUp: '↑',
  ArrowDown: '↓',
  ArrowLeft: '←',
  ArrowRight: '→',
  PageUp: 'PageUp',
  PageDown: 'PageDown',
}

const MODIFIER_LABELS: Record<Modifier, string> = {
  ctrl: 'Ctrl',
  alt: 'Alt',
  shift: 'Shift',
  super: 'Win',
}

/** 正規形を表示用ラベルにする（例: 'ctrl+shift+KeyV' → 'Ctrl+Shift+V'）。 */
export function hotkeyLabel(value: string): string {
  return value
    .split('+')
    .map((token) => {
      if (token in MODIFIER_LABELS) return MODIFIER_LABELS[token as Modifier]
      if (/^Key[A-Z]$/.test(token)) return token.slice(3)
      if (/^Digit[0-9]$/.test(token)) return token.slice(5)
      return KEY_LABELS[token] ?? token
    })
    .join('+')
}

export interface HotkeyKeyEventLike {
  code: string
  key: string
  ctrlKey: boolean
  altKey: boolean
  shiftKey: boolean
  metaKey: boolean
}

export type HotkeyCaptureResult =
  | { status: 'captured'; value: string }
  | { status: 'pending' }
  | { status: 'cancel' }
  | { status: 'invalid'; reason: string }

const MODIFIER_CODES = new Set([
  'ControlLeft',
  'ControlRight',
  'ShiftLeft',
  'ShiftRight',
  'AltLeft',
  'AltRight',
  'MetaLeft',
  'MetaRight',
  'CapsLock',
])

/**
 * キー入力キャプチャ: 押された組み合わせを判定する。
 * 修飾キーだけの間は pending、Esc は cancel。
 * 主キーは物理キー位置（code）で記録する。
 */
export function hotkeyFromKeyEvent(event: HotkeyKeyEventLike): HotkeyCaptureResult {
  if (event.code === 'Escape') return { status: 'cancel' }
  if (MODIFIER_CODES.has(event.code)) return { status: 'pending' }
  const parts: string[] = []
  if (event.ctrlKey) parts.push('ctrl')
  if (event.altKey) parts.push('alt')
  if (event.shiftKey) parts.push('shift')
  if (event.metaKey) parts.push('super')
  parts.push(event.code)
  const result = normalizeHotkey(parts.join('+'))
  return result.ok
    ? { status: 'captured', value: result.value }
    : { status: 'invalid', reason: result.reason }
}

/** Ctrl 2回押しの間隔を 150〜1000ms・50ms刻みに丸める。不正値は既定400。 */
export function clampDoubleCtrlInterval(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) {
    return DOUBLE_CTRL_INTERVAL_DEFAULT
  }
  const stepped =
    Math.round(value / DOUBLE_CTRL_INTERVAL_STEP) * DOUBLE_CTRL_INTERVAL_STEP
  return Math.min(
    DOUBLE_CTRL_INTERVAL_MAX,
    Math.max(DOUBLE_CTRL_INTERVAL_MIN, stepped),
  )
}

/**
 * localStorage の保存値を読む。壊れた項目だけ既定値へ倒し、
 * 読める項目は活かす（設定全体を失わない）。
 */
export function parseHotkeySettings(raw: string | null): HotkeySettings {
  if (!raw) return { ...DEFAULT_HOTKEY_SETTINGS }
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  } catch {
    return { ...DEFAULT_HOTKEY_SETTINGS }
  }
  if (!parsed || typeof parsed !== 'object') return { ...DEFAULT_HOTKEY_SETTINGS }
  const record = parsed as Record<string, unknown>
  const summon = normalizeHotkey(record.summon)
  return {
    summon: summon.ok ? summon.value : DEFAULT_HOTKEY_SETTINGS.summon,
    doubleCtrlEnabled:
      typeof record.doubleCtrlEnabled === 'boolean'
        ? record.doubleCtrlEnabled
        : DEFAULT_HOTKEY_SETTINGS.doubleCtrlEnabled,
    doubleCtrlIntervalMs: clampDoubleCtrlInterval(record.doubleCtrlIntervalMs),
  }
}

/** 保存用に正規化して文字列化する。不正な呼び出しキーは既定値へ倒す。 */
export function serializeHotkeySettings(settings: HotkeySettings): string {
  const summon = normalizeHotkey(settings.summon)
  return JSON.stringify({
    summon: summon.ok ? summon.value : DEFAULT_HOTKEY_SETTINGS.summon,
    doubleCtrlEnabled: settings.doubleCtrlEnabled,
    doubleCtrlIntervalMs: clampDoubleCtrlInterval(settings.doubleCtrlIntervalMs),
  })
}

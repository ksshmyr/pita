/**
 * ホットキーの設定（純粋ロジック）。
 *
 * - 呼び出しキー: global-shortcut（既定 Ctrl+Shift+V）を変更可能にする。
 * - FIFO/LIFO開始キー: ウィンドウ内ショートカット
 *   （既定 Ctrl+Shift+F / Ctrl+Shift+L）を変更可能にする。OS登録はしない。
 *   正規形は "ctrl+shift+KeyV" のような文字列で、主キーは物理キー位置
 *   （KeyboardEvent.code / global-hotkey の Code 名）で持つ。
 *   日本語配列でも同じ位置のキーが同じ組み合わせになる。
 *   3用途は同じ検証規則で、互いに重複できない。
 *   Rust側（src-tauri/src/lib.rs の parse_summon_hotkey）が呼び出しキーに
 *   ついて同じ規則で検証する（FIFO/LIFO の現在値を受け取り重複を弾く）ので、
 *   規則を変えるときは両方を揃えること。
 * - Ctrl 2回押し: 有効/無効と間隔（既定400ms）を調整可能にする。
 *   実際の検出は Rust側の低レベルフックが担う。
 *
 * 登録（OSへの global-shortcut 登録）の成否はここでは扱わない。
 * 競合で登録に失敗したときの「旧設定に戻す」は呼び出し側の責務。
 */

/** ホットキーの用途 */
export type HotkeyPurpose = 'summon' | 'fifo' | 'lifo'

/** 用途の表示名（重複エラーの理由表示に使う） */
export const HOTKEY_PURPOSE_LABELS: Record<HotkeyPurpose, string> = {
  summon: '呼び出し',
  fifo: 'FIFO開始',
  lifo: 'LIFO開始',
}

export interface HotkeySettings {
  /** 呼び出しキーの正規形（例: 'ctrl+shift+KeyV'） */
  summon: string
  /** FIFO開始キーの正規形（例: 'ctrl+shift+KeyF'） */
  fifo: string
  /** LIFO開始キーの正規形（例: 'ctrl+shift+KeyL'） */
  lifo: string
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
  fifo: 'ctrl+shift+KeyF',
  lifo: 'ctrl+shift+KeyL',
  doubleCtrlEnabled: true,
  doubleCtrlIntervalMs: DOUBLE_CTRL_INTERVAL_DEFAULT,
}

/**
 * 壊れた/重複した保存値を倒すときの候補（優先順）。
 * 既定が他用途と重なる場合は次点（ctrl+alt+…）にする。
 * 3番目以降は、既定と次点の両方が他用途に取られている場合の逃げ道
 * （他用途は最大2つなので、3番目で必ず空く）。
 */
const FALLBACK_HOTKEYS: Record<HotkeyPurpose, string[]> = (() => {
  const modifierCombos = [
    'ctrl+shift',
    'ctrl+alt',
    'ctrl+alt+shift',
    'alt+shift',
    'super+shift',
    'ctrl+super',
  ]
  const letters: Record<HotkeyPurpose, string> = {
    summon: 'KeyV',
    fifo: 'KeyF',
    lifo: 'KeyL',
  }
  return {
    summon: modifierCombos.map((mods) => `${mods}+${letters.summon}`),
    fifo: modifierCombos.map((mods) => `${mods}+${letters.fifo}`),
    lifo: modifierCombos.map((mods) => `${mods}+${letters.lifo}`),
  }
})()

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
 * 用途によらず禁止する内部予約（正規形 → 用途）。
 * どのホットキーに割り当てても内部操作を壊すため禁止する。
 * 修飾キー不足の規則でも弾けるものも、理由を具体的に出すため載せる。
 */
export const INTERNAL_RESERVED_HOTKEYS: Record<string, string> = {
  'ctrl+shift+KeyX': '監視の一時停止',
  'ctrl+shift+KeyZ': 'キューを1件戻す',
  'ctrl+KeyV': '貼り付け（FIFOモード中はキューの次を貼る）',
  'ctrl+Comma': '設定の開閉',
  'ctrl+KeyP': '定型文にピン留め',
  'ctrl+Space': 'まとめ選択',
  'ctrl+KeyZ': '削除の取り消し／キューを1件戻す',
}

/**
 * 既定設定での予約一覧（内部予約＋FIFO/LIFO開始の既定）。
 * normalizeHotkey の既定動作（呼び出しキー検証・他用途は既定値）で
 * 弾かれる組み合わせと一致する。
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

interface ParsedCombination {
  value: string
  modifiers: Set<Modifier>
  mainKey: string
}

/**
 * 組み合わせの表記だけを解析して正規形にする（予約・修飾数規則は見ない）。
 * 現在値との重複判定やイベント一致判定で、表記ゆれを吸収するために使う。
 */
function parseCombination(
  input: unknown,
  purpose: HotkeyPurpose,
): { ok: true; parsed: ParsedCombination } | { ok: false; reason: string } {
  const purposeLabel = HOTKEY_PURPOSE_LABELS[purpose]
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
        reason: `「${token}」は${purposeLabel}キーに使えません（文字・数字・F1〜F12・記号キーなどを使ってください）`,
      }
    }
  }
  if (!mainKey) {
    return { ok: false, reason: `修飾キーだけでは${purposeLabel}キーにできません` }
  }
  const value = [...MODIFIER_ORDER.filter((m) => modifiers.has(m)), mainKey].join('+')
  return { ok: true, parsed: { value, modifiers, mainKey } }
}

/**
 * 指定した予約一覧に対して組み合わせを検証する。
 * 規則:
 * - 修飾キーは2つ以上。ただし Shift以外1つ＋F1〜F12 は可
 *   （Ctrl+C のような単独修飾を全アプリから奪わないため）
 * - 主キーは ALLOWED_KEYS のみ
 * - reserved（内部予約＋他用途の現在の組み合わせ）と衝突しない
 */
function validateHotkey(
  input: unknown,
  purpose: HotkeyPurpose,
  reserved: Record<string, string>,
): HotkeyValidation {
  const parsedResult = parseCombination(input, purpose)
  if (!parsedResult.ok) return parsedResult
  const { value, modifiers, mainKey } = parsedResult.parsed
  const reservedUsage = reserved[value]
  if (reservedUsage) {
    return {
      ok: false,
      reason:
        `${hotkeyLabel(value)} は「${reservedUsage}」で使っているため、` +
        `${HOTKEY_PURPOSE_LABELS[purpose]}キーにできません`,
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

export interface NormalizeHotkeyOptions {
  /** 検証対象の用途。既定は 'summon'（従来動作） */
  purpose?: HotkeyPurpose
  /**
   * 各用途の現在の組み合わせ。他用途の値と重複する入力を弾く。
   * 未指定の用途は既定値とみなす。検証対象自身の項目は無視するので、
   * キャプチャで自分の現在のキーを押しても無効にならない。
   */
  current?: Partial<Record<HotkeyPurpose, string>>
}

/**
 * ホットキーの入力を検証して正規形にする。
 * オプション省略時は従来どおり呼び出しキーの検証で、
 * ctrl+shift+KeyF / KeyL は FIFO/LIFO開始として弾く。
 * 用途と現在の設定を渡すと、予約をその用途向けに差し替える
 * （例: FIFO開始を変更済みなら ctrl+shift+KeyF を呼び出しキーにできる）。
 */
export function normalizeHotkey(
  input: unknown,
  options: NormalizeHotkeyOptions = {},
): HotkeyValidation {
  const purpose = options.purpose ?? 'summon'
  const reserved: Record<string, string> = { ...INTERNAL_RESERVED_HOTKEYS }
  for (const other of ['summon', 'fifo', 'lifo'] as const) {
    if (other === purpose) continue
    const currentValue = options.current?.[other] ?? DEFAULT_HOTKEY_SETTINGS[other]
    const parsed = parseCombination(currentValue, other)
    // 読めない現在値は重複判定のしようがないので無視する
    if (parsed.ok) reserved[parsed.parsed.value] = HOTKEY_PURPOSE_LABELS[other]
  }
  return validateHotkey(input, purpose, reserved)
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
 * options で用途と現在の設定を渡すと、その用途向けの予約で検証する
 * （自分の現在のキーを押した場合は captured になり、無変更で閉じられる）。
 */
export function hotkeyFromKeyEvent(
  event: HotkeyKeyEventLike,
  options: NormalizeHotkeyOptions = {},
): HotkeyCaptureResult {
  if (event.code === 'Escape') return { status: 'cancel' }
  if (MODIFIER_CODES.has(event.code)) return { status: 'pending' }
  const parts: string[] = []
  if (event.ctrlKey) parts.push('ctrl')
  if (event.altKey) parts.push('alt')
  if (event.shiftKey) parts.push('shift')
  if (event.metaKey) parts.push('super')
  parts.push(event.code)
  const result = normalizeHotkey(parts.join('+'), options)
  return result.ok
    ? { status: 'captured', value: result.value }
    : { status: 'invalid', reason: result.reason }
}

/**
 * キーイベントが設定した組み合わせと一致するか。
 * 修飾キーは完全一致（余分な修飾キーが付いていたら不一致）、
 * 主キーは物理キー位置（code）で比べる。
 */
export function hotkeyMatchesEvent(value: string, event: HotkeyKeyEventLike): boolean {
  const parsed = parseCombination(value, 'summon')
  if (!parsed.ok) return false
  const { modifiers, mainKey } = parsed.parsed
  return (
    mainKey === event.code &&
    modifiers.has('ctrl') === event.ctrlKey &&
    modifiers.has('alt') === event.altKey &&
    modifiers.has('shift') === event.shiftKey &&
    modifiers.has('super') === event.metaKey
  )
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
 * 3用途の組み合わせをサニタイズする。
 * 優先順位は summon > fifo > lifo: 先に確定した用途を残し、
 * 壊れた/重複した項目は既定へ倒す。既定が他用途と重なる場合は
 * 次点（ctrl+alt+KeyV / KeyF / KeyL）、それも重なればさらに次の候補にする。
 * 旧保存値（fifo/lifo 無し）は既定で補う。
 */
export function sanitizeHotkeySettings(
  input: Partial<Record<HotkeyPurpose, unknown>>,
): Record<HotkeyPurpose, string> {
  const reserved: Record<string, string> = { ...INTERNAL_RESERVED_HOTKEYS }
  const decided = {} as Record<HotkeyPurpose, string>
  for (const purpose of ['summon', 'fifo', 'lifo'] as const) {
    const candidate = validateHotkey(input[purpose], purpose, reserved)
    const value = candidate.ok
      ? candidate.value
      : // 候補は内部予約と重ならず、他用途は最大2つなので必ず空きがある
        FALLBACK_HOTKEYS[purpose].find((fallback) => !(fallback in reserved))!
    decided[purpose] = value
    reserved[value] = HOTKEY_PURPOSE_LABELS[purpose]
  }
  return decided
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
  const hotkeys = sanitizeHotkeySettings(record)
  return {
    summon: hotkeys.summon,
    fifo: hotkeys.fifo,
    lifo: hotkeys.lifo,
    doubleCtrlEnabled:
      typeof record.doubleCtrlEnabled === 'boolean'
        ? record.doubleCtrlEnabled
        : DEFAULT_HOTKEY_SETTINGS.doubleCtrlEnabled,
    doubleCtrlIntervalMs: clampDoubleCtrlInterval(record.doubleCtrlIntervalMs),
  }
}

/**
 * 保存用に正規化して文字列化する。不正・重複した項目は既定値へ倒す。
 * キー順は summon, fifo, lifo, doubleCtrlEnabled, doubleCtrlIntervalMs。
 */
export function serializeHotkeySettings(settings: HotkeySettings): string {
  const hotkeys = sanitizeHotkeySettings(settings)
  return JSON.stringify({
    summon: hotkeys.summon,
    fifo: hotkeys.fifo,
    lifo: hotkeys.lifo,
    doubleCtrlEnabled: settings.doubleCtrlEnabled,
    doubleCtrlIntervalMs: clampDoubleCtrlInterval(settings.doubleCtrlIntervalMs),
  })
}

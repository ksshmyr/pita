import type { PatternMode } from './exclude'

/**
 * アプリ / ウィンドウ単位の除外: パスワードマネージャーや銀行サイト等、
 * コピー元そのものを指定して履歴に残さないための判定。
 *
 * コピー元（実行ファイル名・ウィンドウタイトル）は Rust 側が
 * クリップボード変化の瞬間に取得し、"clipboard-changed" イベントの
 * payload として渡す。Web版や取得失敗時は source 不明として素通しする
 * （誤って通常のコピーを捨てない、exclude.ts と同じ方針）。
 *
 * 照合形式は既存の文字列除外に合わせ、patternMode を共有する:
 * - 'plain': 大文字小文字を区別しない部分一致（既定）
 * - 'regex': 正規表現。ただし実行ファイル名・タイトルは Windows の
 *   名前なので、文字列除外と違い大文字小文字を区別しない
 */

export interface ClipboardSource {
  /** コピー元の実行ファイル名（例: "KeePass.exe"）。取得できなければ null */
  processName?: string | null
  /** コピー元ウィンドウのタイトル。取得できなければ null */
  windowTitle?: string | null
}

export type AppExcludeKind = 'app' | 'title'

export interface AppExcludeRule {
  id: string
  /** 'app' = 実行ファイル名、'title' = ウィンドウタイトル */
  kind: AppExcludeKind
  pattern: string
}

export interface AppExcludeDecision {
  excluded: boolean
  /** 当たったルール（設定画面の警告や将来の通知用） */
  rule?: AppExcludeRule
}

/** 保存・表示が際限なく増えないための上限 */
const MAX_RULES = 100

export function createAppExcludeRule(kind: AppExcludeKind = 'app'): AppExcludeRule {
  const id =
    typeof crypto !== 'undefined' && 'randomUUID' in crypto
      ? crypto.randomUUID()
      : `rule-${Date.now()}-${Math.random().toString(36).slice(2)}`
  return { id, kind, pattern: '' }
}

/**
 * アプリ指定をフルパスで書かれても効くよう、平文モードでは
 * ファイル名部分だけを取り出す（"C:\...\KeePass.exe" → "KeePass.exe"）。
 * 正規表現モードではパターンを書き換えない。
 */
function plainNeedle(rule: AppExcludeRule): string {
  const pattern = rule.pattern.trim()
  if (rule.kind !== 'app') return pattern.toLowerCase()
  const base = pattern.split(/[\\/]/).filter(Boolean).pop() ?? pattern
  return base.toLowerCase()
}

function ruleMatches(
  rule: AppExcludeRule,
  source: ClipboardSource,
  patternMode: PatternMode,
): boolean {
  const target = rule.kind === 'app' ? source.processName : source.windowTitle
  if (!target || !target.trim()) return false
  if (!rule.pattern.trim()) return false
  if (patternMode === 'plain') {
    return target.toLowerCase().includes(plainNeedle(rule))
  }
  try {
    return new RegExp(rule.pattern, 'i').test(target)
  } catch {
    // 壊れたパターンは無視する（設定画面で警告する）
    return false
  }
}

/**
 * コピー元が除外ルールに当たるか判定する。
 * source 不明（null / フィールド欠け）のルールは当たらない。
 */
export function checkAppExcluded(
  source: ClipboardSource | null | undefined,
  rules: AppExcludeRule[] | undefined,
  patternMode: PatternMode = 'plain',
): AppExcludeDecision {
  if (!source || !rules || rules.length === 0) return { excluded: false }
  for (const rule of rules) {
    if (ruleMatches(rule, source, patternMode)) return { excluded: true, rule }
  }
  return { excluded: false }
}

/** 正規表現として読めないルール（設定画面の警告用）。平文モードでは常に空。 */
export function invalidAppExcludeRules(
  rules: AppExcludeRule[],
  patternMode: PatternMode,
): AppExcludeRule[] {
  if (patternMode !== 'regex') return []
  return rules.filter((rule) => {
    if (!rule.pattern.trim()) return false
    try {
      new RegExp(rule.pattern, 'i')
      return false
    } catch {
      return true
    }
  })
}

function cleanField(value: unknown): string | null {
  return typeof value === 'string' && value.trim() ? value : null
}

/**
 * "clipboard-changed" イベントの payload を検証して取り出す。
 * 旧 Rust（payload なし）や壊れた値は null = source 不明として素通しする。
 */
export function parseClipboardSource(payload: unknown): ClipboardSource | null {
  if (!payload || typeof payload !== 'object') return null
  const record = payload as Record<string, unknown>
  const processName = cleanField(record.processName)
  const windowTitle = cleanField(record.windowTitle)
  if (processName === null && windowTitle === null) return null
  return { processName, windowTitle }
}

/**
 * localStorage に保存したルール一覧を復元する。
 * 壊れた保存値で設定画面ごと落ちないよう、不正な要素は落とす。
 * 編集中の空パターンは残す（追加直後の行が再読込で消えないように）。
 */
export function parseAppExcludeRules(raw: string | null): AppExcludeRule[] {
  if (!raw) return []
  let parsed: unknown
  try {
    parsed = JSON.parse(raw)
  } catch {
    return []
  }
  if (!Array.isArray(parsed)) return []
  const rules: AppExcludeRule[] = []
  for (const entry of parsed) {
    if (rules.length >= MAX_RULES) break
    if (!entry || typeof entry !== 'object') continue
    const record = entry as Record<string, unknown>
    if (record.kind !== 'app' && record.kind !== 'title') continue
    if (typeof record.pattern !== 'string') continue
    const id =
      typeof record.id === 'string' && record.id ? record.id : createAppExcludeRule().id
    rules.push({ id, kind: record.kind, pattern: record.pattern })
  }
  return rules
}

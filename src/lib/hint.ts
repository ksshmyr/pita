/**
 * 説明表示の段階的開示（任天堂方式）。
 * 説明は一度見せたら減らし、文脈が変わった時（FIFO開始・定型文ビュー）
 * だけ、その文脈の説明を一度だけ出す。同じ説明を繰り返さない。
 */
export type HintContext = 'first' | 'fifo' | 'snippets'

export const HINT_CONTEXTS: readonly HintContext[] = ['first', 'fifo', 'snippets']

export const HINT_TEXTS: Record<HintContext, string> = {
  first: 'タイプで検索 · ↑↓+Enterで貼る · 設定はCtrl+,',
  fifo: 'Ctrl+Vで1件ずつ貼る · Escで終了',
  snippets: '定型文: Enterで貼る · F2で編集',
}

/** 初回ヒントは、閉じなくても5回使ったら役目を終える */
export const FIRST_HINT_USE_LIMIT = 5

export function parseSeenHints(
  raw: string | null,
  legacyFirstDone: boolean,
): ReadonlySet<HintContext> {
  const seen = new Set<HintContext>()
  if (legacyFirstDone) seen.add('first')
  if (!raw) return seen
  try {
    const parsed: unknown = JSON.parse(raw)
    if (Array.isArray(parsed)) {
      for (const value of parsed) {
        if (HINT_CONTEXTS.includes(value as HintContext)) {
          seen.add(value as HintContext)
        }
      }
    }
  } catch {
    // 壊れた保存値は未読として扱う（説明が一度多く出るだけ）
  }
  return seen
}

export function serializeSeenHints(seen: ReadonlySet<HintContext>): string {
  return JSON.stringify(HINT_CONTEXTS.filter((context) => seen.has(context)))
}

export function markHintSeen(
  seen: ReadonlySet<HintContext>,
  context: HintContext,
): ReadonlySet<HintContext> {
  if (seen.has(context)) return seen
  return new Set([...seen, context])
}

export function shouldShowHint(
  context: HintContext,
  seen: ReadonlySet<HintContext>,
  useCount: number,
): boolean {
  if (seen.has(context)) return false
  if (context === 'first' && useCount >= FIRST_HINT_USE_LIMIT) return false
  return true
}

/**
 * 今の文脈で出す説明を1つ決める。
 * 文脈が変わった直後（FIFO中・定型文ビュー）を初回説明より優先する。
 */
export function activeHintContext(input: {
  queueActive: boolean
  snippetsView: boolean
  seen: ReadonlySet<HintContext>
  useCount: number
}): HintContext | null {
  const candidates: HintContext[] = []
  if (input.queueActive) candidates.push('fifo')
  if (input.snippetsView) candidates.push('snippets')
  candidates.push('first')
  for (const context of candidates) {
    if (shouldShowHint(context, input.seen, input.useCount)) return context
  }
  return null
}

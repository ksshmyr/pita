import { sortHistory, type HistoryItem } from './history'

/** 定型文の下書き。グループ・メモは任意、本文が本体。 */
export interface SnippetDraft {
  group?: string
  note?: string
  text: string
}

let counter = 0
function nextId(now: number): string {
  counter += 1
  return `snippet-${now}-${counter}`
}

function normalize(draft: SnippetDraft): SnippetDraft {
  return {
    group: draft.group?.trim() || undefined,
    note: draft.note?.trim() || undefined,
    text: draft.text,
  }
}

/**
 * 定型文を新規作成する。同じ本文が履歴にあれば重複させず、
 * その項目を定型文化してグループ・メモを更新する（使用回数は保つ）。
 * 本文が空白だけなら何もしない。
 */
export function createSnippet(
  items: HistoryItem[],
  draft: SnippetDraft,
  now: number = Date.now(),
): HistoryItem[] {
  if (!draft.text.trim()) return items
  const { group, note, text } = normalize(draft)
  const existing = items.find((item) => item.text === text && item.kind !== 'image')
  if (existing) {
    return items.map((item) =>
      item.id === existing.id ? { ...item, pinned: true, group, note } : item,
    )
  }
  const head: HistoryItem = {
    id: nextId(now),
    text,
    copiedAt: now,
    useCount: 1,
    pinned: true,
    group,
    note,
  }
  return [head, ...items]
}

/**
 * 定型文を編集する（本文・グループ・メモ）。編集した項目は定型文のまま。
 * 新しい本文が別項目と重なる場合は、その別項目を取り除いて1件に統合する。
 * 本文が空白だけ、または対象がなければ何もしない。
 */
export function updateSnippet(
  items: HistoryItem[],
  id: string,
  draft: SnippetDraft,
): HistoryItem[] {
  if (!draft.text.trim()) return items
  if (!items.some((item) => item.id === id)) return items
  const { group, note, text } = normalize(draft)
  return items
    .filter((item) => item.id === id || item.text !== text || item.kind === 'image')
    .map((item) =>
      item.id === id ? { ...item, text, pinned: true, group, note } : item,
    )
}

/** 定型文で使われているグループ名の一覧（入力候補用）。 */
export function snippetGroups(items: HistoryItem[]): string[] {
  const groups = new Set<string>()
  for (const item of items) {
    if (item.pinned && item.group) groups.add(item.group)
  }
  return [...groups].sort((a, b) => a.localeCompare(b, 'ja'))
}

/**
 * CSVのバイト列を文字列にする。UTF-8として厳密に読めればUTF-8、
 * 読めなければShift_JISとして読む（クリボー等Windows由来のCSV対策）。
 */
export function decodeCsvBytes(bytes: Uint8Array): string {
  let text: string
  try {
    text = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
  } catch {
    text = new TextDecoder('shift_jis').decode(bytes)
  }
  return text.replace(/^\uFEFF/, '')
}

/** RFC 4180寄りのCSVパーサ。引用符内のカンマ・改行・二重引用符に対応。 */
function parseCsvRows(text: string): string[][] {
  const rows: string[][] = []
  let row: string[] = []
  let field = ''
  let inQuotes = false
  let fieldStarted = false
  const pushField = () => {
    row.push(field)
    field = ''
    fieldStarted = false
  }
  const pushRow = () => {
    pushField()
    rows.push(row)
    row = []
  }
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]
    if (inQuotes) {
      if (ch === '"') {
        if (text[i + 1] === '"') {
          field += '"'
          i++
        } else {
          inQuotes = false
        }
      } else {
        field += ch
      }
    } else if (ch === '"' && !fieldStarted) {
      inQuotes = true
      fieldStarted = true
    } else if (ch === ',') {
      pushField()
    } else if (ch === '\n' || ch === '\r') {
      if (ch === '\r' && text[i + 1] === '\n') i++
      pushRow()
    } else {
      field += ch
      fieldStarted = true
    }
  }
  if (fieldStarted || field !== '' || row.length > 0) pushRow()
  return rows
}

const HEADER_CELLS = new Set(['グループ', 'グループ名', 'メモ', '本文', 'group', 'note', 'text'])

/**
 * 定型文CSVを読む。列は グループ名,メモ,本文（クリボー形式を参考）。
 * 2列はメモ,本文、1列は本文として読み、4列目以降は本文の一部としてつなぐ。
 * ヘッダ行と空行は飛ばし、本文が空の行は skipped に数える。
 */
export function parseTemplatesCsv(text: string): { rows: SnippetDraft[]; skipped: number } {
  const rows: SnippetDraft[] = []
  let skipped = 0
  const parsed = parseCsvRows(text.replace(/^\uFEFF/, ''))
  let seenContent = false
  parsed.forEach((cells) => {
    if (cells.every((cell) => cell.trim() === '')) return
    const isFirstRow = !seenContent
    seenContent = true
    if (
      isFirstRow &&
      cells.length >= 2 &&
      cells.every((cell) => HEADER_CELLS.has(cell.trim().toLowerCase()))
    ) {
      return
    }
    let group: string | undefined
    let note: string | undefined
    let body: string
    if (cells.length >= 3) {
      ;[group, note] = cells
      body = cells.slice(2).join(',')
    } else if (cells.length === 2) {
      ;[note, body] = cells
    } else {
      ;[body] = cells
    }
    if (!body.trim()) {
      skipped++
      return
    }
    rows.push(normalize({ group, note, text: body }))
  })
  return { rows, skipped }
}

/**
 * CSVで読んだ定型文を履歴へ取り込む。同じ本文は更新、なければ追加。
 * 定型文ビューはグループ順→新しい順のため、ファイルで上にある行ほど
 * 新しい扱いにして、ファイルの並びが画面でも保たれるようにする。
 */
export function importTemplates(
  items: HistoryItem[],
  rows: SnippetDraft[],
  now: number = Date.now(),
): { items: HistoryItem[]; added: number; updated: number } {
  let next = items
  let added = 0
  let updated = 0
  rows.forEach((row, index) => {
    if (!row.text.trim()) return
    const exists = next.some((item) => item.text === row.text && item.kind !== 'image')
    next = createSnippet(next, row, now + (rows.length - index))
    if (exists) updated++
    else added++
  })
  return { items: next, added, updated }
}

function escapeCsvField(value: string): string {
  return /[",\r\n]/.test(value) ? `"${value.replace(/"/g, '""')}"` : value
}

/** 定型文だけを グループ,メモ,本文 のCSVにする（定型文ビューの並び順）。 */
export function templatesToCsv(items: HistoryItem[]): string {
  const lines = ['グループ,メモ,本文']
  for (const item of sortHistory(items, 'snippets')) {
    if (item.kind === 'image') continue
    lines.push(
      [item.group ?? '', item.note ?? '', item.text].map(escapeCsvField).join(','),
    )
  }
  return lines.join('\r\n') + '\r\n'
}

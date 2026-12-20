import type { HistoryItem } from './history'
import { isTauri } from './clipboard'

/**
 * 履歴の保存。
 *
 * 方針: Windows版（Tauri）はDPAPI（CryptProtectData、現在のWindowsユーザーに
 * 紐づく暗号化）で暗号化したバイナリを、app_data_dir 配下の
 * history.dpapi（%APPDATA%\com.ksshmyr.pita\history.dpapi）へ保存する
 * （保存先移行の第1段階。localStorageの5MiB上限では仕様の
 * 10,000件＋画像20件に収まらないため。docs/storage-measurement.md）。
 * パスワード入力は不要で、ファイルを持ち出しても他ユーザー・他PCでは読めない。
 *
 * 旧形式（DPAPI暗号文のbase64をlocalStorageキー `pita-history` に置く形式と、
 * それ以前の平文JSON配列）は読み込み時に移行する。移行は
 * 「ファイルへ書く→読み戻して件数とid列が一致→localStorageキーを削除」の順で、
 * 途中で失敗しても旧データは残る。ファイルが読めないときは旧経路へ
 * フォールバックして読み、データを失わない。
 *
 * Web版は開発・確認用フォールバックのため平文のまま（設定画面に明示する）。
 *
 * 容量ガード（第0段階）: 1件上限を超える項目と、保存先の予算に収まらない
 * 古い非ピン留め項目（画像→テキストの順）は保存対象から外し、
 * SaveHistoryResult.dropped で呼び出し側へ知らせる（画面上の履歴は残る）。
 * 保存自体が失敗したときも、同じ順序で落として再試行する。
 */

export const HISTORY_STORAGE_KEY = 'pita-history'

/**
 * 1件上限。巨大コピー1件で保存全体が壊れないための上限で、
 * ピン留めも対象（保存が失敗し続けるより、落として知らせる）。
 * テキストはUTF-8バイト数（クリボーの設定上限1,024KBに合わせた）、
 * 画像はPNG data URLの文字数（約12MBのPNGまで。FHD写真のPNGは
 * 約8.8M文字で収まり、4K写真級は外れる）。
 */
export const MAX_TEXT_ITEM_BYTES = 1024 * 1024
export const MAX_IMAGE_ITEM_CHARS = 16 * 1024 * 1024

/**
 * ファイル保存の平文予算。仕様上限の現実的な最大（標準テキスト＋
 * 混在画像20枚で約39MB）に余裕を持たせ、保存のたびの全体書き直しが
 * 際限なく重くならないよう頭打ちにする。
 */
export const MAX_HISTORY_PLAINTEXT_BYTES = 64 * 1024 * 1024

/**
 * localStorage経路（Web版・旧経路フォールバック）の予算。
 * 上限5,242,880文字（5MiB）の85%。設定類のキーと余裕分を見込む。
 */
export const LOCAL_STORAGE_BUDGET_CHARS = Math.floor(5 * 1024 * 1024 * 0.85)

/** DPAPI暗号文の固定増加分（ヘッダ・IV・MAC等）の見積もり */
const DPAPI_OVERHEAD_BYTES = 512
/** envelope JSON（{"v":2,"enc":"dpapi","data":""}）の文字数見積もり */
const ENVELOPE_OVERHEAD_CHARS = 64

export interface SaveHistoryResult {
  /** 実際に保存した先。file=history.dpapi、localStorage=Web版または旧経路 */
  backend: 'file' | 'localStorage'
  /** Windows版でファイル保存に失敗し、旧経路へ退避して保存したか */
  fellBack: boolean
  /**
   * 容量ガードで保存対象から外した項目（1件上限・予算超過・保存失敗時の
   * 再試行で落とした分）。画面上の履歴には残るため、呼び出し側で知らせる。
   */
  dropped: HistoryItem[]
}

interface EncryptedEnvelope {
  v: 2
  enc: 'dpapi'
  data: string
}

interface TrimResult {
  kept: HistoryItem[]
  dropped: HistoryItem[]
}

/**
 * history.dpapi が存在すると確認できているか。
 * 存在するのに旧経路へ書くと新旧データが分岐し、次回起動で古い方を
 * 読んでしまうため、ファイル保存の失敗時に旧経路へ退避してよいのは
 * 「ファイルが無い」と確認できたときだけにする。
 */
let historyFileKnownToExist = false

function isEnvelope(value: unknown): value is EncryptedEnvelope {
  if (!value || typeof value !== 'object') return false
  const envelope = value as Record<string, unknown>
  return envelope.v === 2 && envelope.enc === 'dpapi' && typeof envelope.data === 'string'
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = ''
  const chunk = 0x8000
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk))
  }
  return btoa(binary)
}

function base64ToBytes(base64: string): number[] {
  const binary = atob(base64)
  const bytes = new Array<number>(binary.length)
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i)
  return bytes
}

function parseItems(text: string): HistoryItem[] {
  const parsed: unknown = JSON.parse(text)
  if (!Array.isArray(parsed)) {
    throw new Error('保存済み履歴の形式が不正です')
  }
  return parsed.filter(
    (i): i is HistoryItem =>
      Boolean(i) && typeof (i as HistoryItem).text === 'string',
  )
}

async function invokeCommand<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<T>(command, args)
}

const textEncoder = new TextEncoder()

function utf8Length(text: string): number {
  return textEncoder.encode(text).length
}

/**
 * 項目サイズのキャッシュ。保存のたびに10,000件すべてをJSON化＋
 * UTF-8化して測り直すと数十msのロングタスクになる
 * （docs/performance.md）。項目は不変として扱う前提だが、同じ
 * オブジェクトが書き換えられても古いサイズを使わないよう、
 * JSON化に影響する全フィールドの一致を確認してから使う。
 */
interface ItemSizes {
  id: string
  text: string
  kind?: string
  imageDataUrl?: string
  imageWidth?: number
  imageHeight?: number
  copiedAt: number
  useCount: number
  pinned?: boolean
  group?: string
  note?: string
  jsonBytes?: number
  jsonChars?: number
  textBytes?: number
}

const itemSizeCache = new WeakMap<HistoryItem, ItemSizes>()

function sizesFor(item: HistoryItem): ItemSizes {
  const cached = itemSizeCache.get(item)
  if (
    cached &&
    cached.id === item.id &&
    cached.text === item.text &&
    cached.kind === item.kind &&
    cached.imageDataUrl === item.imageDataUrl &&
    cached.imageWidth === item.imageWidth &&
    cached.imageHeight === item.imageHeight &&
    cached.copiedAt === item.copiedAt &&
    cached.useCount === item.useCount &&
    cached.pinned === item.pinned &&
    cached.group === item.group &&
    cached.note === item.note
  ) {
    return cached
  }
  const sizes: ItemSizes = {
    id: item.id,
    text: item.text,
    kind: item.kind,
    imageDataUrl: item.imageDataUrl,
    imageWidth: item.imageWidth,
    imageHeight: item.imageHeight,
    copiedAt: item.copiedAt,
    useCount: item.useCount,
    pinned: item.pinned,
    group: item.group,
    note: item.note,
  }
  itemSizeCache.set(item, sizes)
  return sizes
}

/** 項目1件のJSON化サイズ（区切りのカンマ込み）。予算計算の単位。 */
function itemJsonBytes(item: HistoryItem): number {
  const sizes = sizesFor(item)
  sizes.jsonBytes ??= utf8Length(JSON.stringify(item)) + 1
  return sizes.jsonBytes
}

function itemJsonChars(item: HistoryItem): number {
  const sizes = sizesFor(item)
  sizes.jsonChars ??= JSON.stringify(item).length + 1
  return sizes.jsonChars
}

function itemTextBytes(item: HistoryItem): number {
  const sizes = sizesFor(item)
  sizes.textBytes ??= utf8Length(item.text)
  return sizes.textBytes
}

/** 1件上限を超える項目を保存対象から外す。 */
export function applyPerItemCap(items: HistoryItem[]): TrimResult {
  const kept: HistoryItem[] = []
  const dropped: HistoryItem[] = []
  for (const item of items) {
    const oversized =
      item.kind === 'image'
        ? (item.imageDataUrl?.length ?? 0) > MAX_IMAGE_ITEM_CHARS
        : itemTextBytes(item) > MAX_TEXT_ITEM_BYTES
    if (oversized) dropped.push(item)
    else kept.push(item)
  }
  return { kept, dropped }
}

/**
 * 予算に収まるまで、古い非ピン留め画像→古い非ピン留めテキストの順に落とす。
 * ピン留めは落とさない（予算超過のまま返し、保存側の成否に委ねる）。
 * 履歴は新しい順に並んでいる前提で、末尾が最も古い。
 */
export function dropOldestToFit(
  items: HistoryItem[],
  budget: number,
  measureItem: (item: HistoryItem) => number = itemJsonBytes,
): TrimResult {
  const sizes = items.map(measureItem)
  let total = 2 + sizes.reduce((sum, size) => sum + size, 0)
  if (total <= budget) return { kept: items, dropped: [] }

  const dropOrder: number[] = []
  for (let i = items.length - 1; i >= 0; i -= 1) {
    if (!items[i].pinned && items[i].kind === 'image') dropOrder.push(i)
  }
  for (let i = items.length - 1; i >= 0; i -= 1) {
    if (!items[i].pinned && items[i].kind !== 'image') dropOrder.push(i)
  }

  const dropIndexes = new Set<number>()
  for (const index of dropOrder) {
    if (total <= budget) break
    dropIndexes.add(index)
    total -= sizes[index]
  }
  return {
    kept: items.filter((_, i) => !dropIndexes.has(i)),
    dropped: items.filter((_, i) => dropIndexes.has(i)),
  }
}

/** 古い非ピン留め画像を最大 count 件落とす。 */
function dropOldestImages(items: HistoryItem[], count: number): TrimResult {
  const dropIndexes = new Set<number>()
  for (let i = items.length - 1; i >= 0 && dropIndexes.size < count; i -= 1) {
    if (!items[i].pinned && items[i].kind === 'image') dropIndexes.add(i)
  }
  return {
    kept: items.filter((_, i) => !dropIndexes.has(i)),
    dropped: items.filter((_, i) => dropIndexes.has(i)),
  }
}

/**
 * 保存を試し、失敗したら古い非ピン留め画像（まず1件、次に全部）→
 * 古い非ピン留めテキスト（予算を半分ずつ）の順に落として再試行する。
 * 落とせるものが無くなったら最後のエラーを投げる。
 */
async function writeWithRetry(
  items: HistoryItem[],
  write: (kept: HistoryItem[]) => Promise<void>,
  measureItem: (item: HistoryItem) => number,
): Promise<TrimResult> {
  let kept = items
  const dropped: HistoryItem[] = []
  let stage = 0
  for (;;) {
    try {
      await write(kept)
      return { kept, dropped }
    } catch (error) {
      const hasNonPinnedImage = kept.some(
        (item) => !item.pinned && item.kind === 'image',
      )
      let next: TrimResult | null
      if (stage === 0 && hasNonPinnedImage) {
        next = dropOldestImages(kept, 1)
      } else if (stage === 1 && hasNonPinnedImage) {
        next = dropOldestImages(kept, Number.POSITIVE_INFINITY)
      } else {
        const total = 2 + kept.reduce((sum, item) => sum + measureItem(item), 0)
        const trimmed = dropOldestToFit(kept, Math.floor(total / 2), measureItem)
        next = trimmed.dropped.length > 0 ? trimmed : null
      }
      stage += 1
      if (!next || next.dropped.length === 0) throw error
      dropped.push(...next.dropped)
      kept = next.kept
    }
  }
}

/**
 * 旧経路（localStorage）から読む。キーが無ければ null。
 * 暗号化形式はRust側で復号する。壊れていれば例外を投げる。
 */
async function readLegacyHistory(): Promise<HistoryItem[] | null> {
  const raw = localStorage.getItem(HISTORY_STORAGE_KEY)
  if (raw === null) return null
  const parsed: unknown = JSON.parse(raw)
  if (Array.isArray(parsed)) return parseItems(raw)
  if (isEnvelope(parsed)) {
    if (!isTauri()) {
      throw new Error('暗号化された履歴はWindows版でしか読めません')
    }
    const plaintext = await invokeCommand<string>('decrypt_history', {
      data: base64ToBytes(parsed.data),
    })
    return parseItems(plaintext)
  }
  return []
}

/**
 * 旧経路のデータをファイルへ移行する（ベストエフォート）。
 * 読み戻して件数とid列が一致したときだけ旧キーを削除する。
 * 失敗しても旧データは残り、次回起動か次の保存で再試行される。
 */
async function migrateLegacyToFile(items: HistoryItem[]): Promise<void> {
  try {
    await invokeCommand('save_history', { plaintext: JSON.stringify(items) })
    const verify = await invokeCommand<string | null>('load_history')
    if (verify === null) return
    const verified = parseItems(verify)
    if (verified.length !== items.length) return
    if (!verified.every((item, i) => item.id === items[i].id)) return
    historyFileKnownToExist = true
    localStorage.removeItem(HISTORY_STORAGE_KEY)
  } catch {
    // 移行失敗時は旧キーを残す（データは失われない）
  }
}

/** 保存済み履歴を読む。Windows版はファイルが主経路、旧経路は移行・フォールバック用。 */
export async function loadStoredHistory(): Promise<HistoryItem[]> {
  if (!isTauri()) {
    return (await readLegacyHistory()) ?? []
  }

  let filePlaintext: string | null
  try {
    filePlaintext = await invokeCommand<string | null>('load_history')
  } catch (fileError) {
    // ファイルが読めない（破損・別ユーザーの暗号文等）ときは旧経路で読む。
    // 旧経路にも無ければエラーを投げ、空で上書きさせない。
    const legacy = await readLegacyHistory().catch(() => null)
    if (legacy !== null) return legacy
    throw fileError
  }

  if (filePlaintext !== null) {
    historyFileKnownToExist = true
    try {
      return parseItems(filePlaintext)
    } catch (parseError) {
      const legacy = await readLegacyHistory().catch(() => null)
      if (legacy !== null) return legacy
      throw parseError
    }
  }

  // ファイルが無い: 旧経路にあれば読み、ファイルへ移行する
  const legacy = await readLegacyHistory()
  if (legacy === null) return []
  await migrateLegacyToFile(legacy)
  return legacy
}

/** history.dpapi へ保存する。予算超過分は事前に、保存失敗時は再試行で落とす。 */
async function writeToFile(items: HistoryItem[]): Promise<TrimResult> {
  const fitted = dropOldestToFit(items, MAX_HISTORY_PLAINTEXT_BYTES)
  const result = await writeWithRetry(
    fitted.kept,
    async (kept) => {
      await invokeCommand('save_history', { plaintext: JSON.stringify(kept) })
    },
    itemJsonBytes,
  )
  return { kept: result.kept, dropped: [...fitted.dropped, ...result.dropped] }
}

/** envelope形式でlocalStorageに収まる平文バイト数の予算。 */
function envelopePlainBudgetBytes(): number {
  return (
    Math.floor((LOCAL_STORAGE_BUDGET_CHARS - ENVELOPE_OVERHEAD_CHARS) / 4) * 3 -
    DPAPI_OVERHEAD_BYTES
  )
}

/**
 * localStorageへ保存する。encrypted=true は旧経路（DPAPI＋base64）、
 * false はWeb版（平文）。どちらも予算に収まるよう事前に落とし、
 * 容量超過で失敗したらさらに落として再試行する。
 * 暗号化に失敗したら例外を投げ、平文へ黙って落とさない。
 */
async function writeToLocalStorage(
  items: HistoryItem[],
  encrypted: boolean,
): Promise<TrimResult> {
  const measureItem = encrypted ? itemJsonBytes : itemJsonChars
  const budget = encrypted ? envelopePlainBudgetBytes() : LOCAL_STORAGE_BUDGET_CHARS
  const fitted = dropOldestToFit(items, budget, measureItem)
  const result = await writeWithRetry(
    fitted.kept,
    async (kept) => {
      const plaintext = JSON.stringify(kept)
      if (!encrypted) {
        localStorage.setItem(HISTORY_STORAGE_KEY, plaintext)
        return
      }
      const encryptedBytes = await invokeCommand<number[]>('encrypt_history', {
        plaintext,
      })
      const envelope: EncryptedEnvelope = {
        v: 2,
        enc: 'dpapi',
        data: bytesToBase64(new Uint8Array(encryptedBytes)),
      }
      localStorage.setItem(HISTORY_STORAGE_KEY, JSON.stringify(envelope))
    },
    measureItem,
  )
  return { kept: result.kept, dropped: [...fitted.dropped, ...result.dropped] }
}

/**
 * 履歴を保存する。Windows版は history.dpapi が主経路で、
 * ファイルがまだ無く保存にも失敗したときだけ旧経路へ退避する。
 * Web版は平文localStorage。容量ガードで落とした分は戻り値で知らせる。
 */
export async function saveStoredHistory(
  items: HistoryItem[],
): Promise<SaveHistoryResult> {
  const capped = applyPerItemCap(items)

  if (!isTauri()) {
    const result = await writeToLocalStorage(capped.kept, false)
    return {
      backend: 'localStorage',
      fellBack: false,
      dropped: [...capped.dropped, ...result.dropped],
    }
  }

  try {
    const result = await writeToFile(capped.kept)
    historyFileKnownToExist = true
    return {
      backend: 'file',
      fellBack: false,
      dropped: [...capped.dropped, ...result.dropped],
    }
  } catch (fileError) {
    if (historyFileKnownToExist) throw fileError
    // ファイルが既にあるなら旧経路へ書くと新旧が分岐する。
    // 「ファイルが無い」ことを確認できたときだけ旧経路へ退避する。
    let existing: string | null
    try {
      existing = await invokeCommand<string | null>('load_history')
    } catch {
      throw fileError
    }
    if (existing !== null) {
      historyFileKnownToExist = true
      throw fileError
    }
    const result = await writeToLocalStorage(capped.kept, true)
    return {
      backend: 'localStorage',
      fellBack: true,
      dropped: [...capped.dropped, ...result.dropped],
    }
  }
}

import { MAX_HISTORY, MAX_IMAGES, type HistoryItem } from './history'

/**
 * バックアップの書き出し／読み込み。
 *
 * 方針（requirements.md §6 の判断）:
 * - 保存時暗号化はWindows DPAPI（OSキーストア相当、パスワード不要）。storage.ts 参照。
 * - バックアップファイルは別PCへ持ち出せる必要があるためDPAPIでは読めない。
 *   パスフレーズを入れた場合だけ AES-GCM（PBKDF2-SHA256）で暗号化し、
 *   空なら平文JSON。どちらかはファイル形式で判別できる。
 */

export const BACKUP_VERSION = 1
const PBKDF2_ITERATIONS = 210_000

export interface PlainBackup {
  app: 'pita'
  kind: 'backup'
  version: number
  exportedAt: number
  items: HistoryItem[]
}

export interface EncryptedBackup {
  app: 'pita'
  kind: 'encrypted-backup'
  version: number
  exportedAt: number
  kdf: { name: 'PBKDF2'; hash: 'SHA-256'; iterations: number; salt: string }
  cipher: { name: 'AES-GCM'; iv: string }
  data: string
}

export function createBackup(items: HistoryItem[], now: number = Date.now()): PlainBackup {
  return { app: 'pita', kind: 'backup', version: BACKUP_VERSION, exportedAt: now, items }
}

function isHistoryItem(value: unknown): value is HistoryItem {
  if (!value || typeof value !== 'object') return false
  const item = value as Record<string, unknown>
  return (
    typeof item.id === 'string' &&
    typeof item.text === 'string' &&
    typeof item.copiedAt === 'number' &&
    typeof item.useCount === 'number'
  )
}

/** 平文バックアップとして読む。形式が違えば例外。壊れた項目は捨てる。 */
export function parseBackup(text: string): PlainBackup {
  const parsed = JSON.parse(text) as Partial<PlainBackup>
  if (parsed.app !== 'pita' || parsed.kind !== 'backup' || !Array.isArray(parsed.items)) {
    throw new Error('pitaのバックアップファイルではありません')
  }
  return {
    app: 'pita',
    kind: 'backup',
    version: typeof parsed.version === 'number' ? parsed.version : BACKUP_VERSION,
    exportedAt: typeof parsed.exportedAt === 'number' ? parsed.exportedAt : 0,
    items: parsed.items.filter(isHistoryItem),
  }
}

export function isEncryptedBackupText(text: string): boolean {
  try {
    const parsed = JSON.parse(text) as Partial<EncryptedBackup>
    return parsed.app === 'pita' && parsed.kind === 'encrypted-backup'
  } catch {
    return false
  }
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = ''
  const chunk = 0x8000
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk))
  }
  return btoa(binary)
}

function base64ToBytes(base64: string): Uint8Array {
  const binary = atob(base64)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i)
  return bytes
}

async function deriveKey(
  passphrase: string,
  salt: Uint8Array,
  iterations: number,
): Promise<CryptoKey> {
  const material = await crypto.subtle.importKey(
    'raw',
    new TextEncoder().encode(passphrase),
    'PBKDF2',
    false,
    ['deriveKey'],
  )
  return crypto.subtle.deriveKey(
    { name: 'PBKDF2', hash: 'SHA-256', salt: salt as BufferSource, iterations },
    material,
    { name: 'AES-GCM', length: 256 },
    false,
    ['encrypt', 'decrypt'],
  )
}

/** パスフレーズで暗号化したバックアップ文字列を作る。 */
export async function encryptBackup(
  items: HistoryItem[],
  passphrase: string,
  now: number = Date.now(),
): Promise<string> {
  if (!passphrase) throw new Error('パスフレーズが空です')
  const salt = crypto.getRandomValues(new Uint8Array(16))
  const iv = crypto.getRandomValues(new Uint8Array(12))
  const key = await deriveKey(passphrase, salt, PBKDF2_ITERATIONS)
  const plaintext = new TextEncoder().encode(JSON.stringify(createBackup(items, now)))
  const ciphertext = await crypto.subtle.encrypt(
    { name: 'AES-GCM', iv: iv as BufferSource },
    key,
    plaintext as BufferSource,
  )
  const encrypted: EncryptedBackup = {
    app: 'pita',
    kind: 'encrypted-backup',
    version: BACKUP_VERSION,
    exportedAt: now,
    kdf: {
      name: 'PBKDF2',
      hash: 'SHA-256',
      iterations: PBKDF2_ITERATIONS,
      salt: bytesToBase64(salt),
    },
    cipher: { name: 'AES-GCM', iv: bytesToBase64(iv) },
    data: bytesToBase64(new Uint8Array(ciphertext)),
  }
  return JSON.stringify(encrypted, null, 2)
}

/** 暗号化バックアップを復号する。パスフレーズ違いは例外。 */
export async function decryptBackup(
  text: string,
  passphrase: string,
): Promise<PlainBackup> {
  if (!passphrase) throw new Error('パスフレーズを入力してください')
  const parsed = JSON.parse(text) as EncryptedBackup
  if (parsed.app !== 'pita' || parsed.kind !== 'encrypted-backup') {
    throw new Error('暗号化バックアップではありません')
  }
  const key = await deriveKey(
    passphrase,
    base64ToBytes(parsed.kdf.salt),
    parsed.kdf.iterations,
  )
  let plaintext: ArrayBuffer
  try {
    plaintext = await crypto.subtle.decrypt(
      { name: 'AES-GCM', iv: base64ToBytes(parsed.cipher.iv) as BufferSource },
      key,
      base64ToBytes(parsed.data) as BufferSource,
    )
  } catch {
    throw new Error('パスフレーズが違うか、ファイルが壊れています')
  }
  return parseBackup(new TextDecoder().decode(plaintext))
}

function dedupeKey(item: HistoryItem): string {
  return item.kind === 'image' ? `image:${item.imageDataUrl ?? ''}` : `text:${item.text}`
}

/**
 * 読み込んだ履歴を今の履歴へ統合する（上書きしない）。
 * 同じ内容は1件にまとめ、使用回数は大きい方、ピン留めはどちらかにあれば残し、
 * グループ・メモは設定されている方を残す。新しい順に並べ直し上限も守る。
 */
export function mergeHistories(
  current: HistoryItem[],
  incoming: HistoryItem[],
): HistoryItem[] {
  const byKey = new Map<string, HistoryItem>()
  for (const item of [...current, ...incoming]) {
    const key = dedupeKey(item)
    const existing = byKey.get(key)
    if (!existing) {
      byKey.set(key, item)
      continue
    }
    const newer = item.copiedAt >= existing.copiedAt ? item : existing
    byKey.set(key, {
      ...newer,
      useCount: Math.max(existing.useCount, item.useCount),
      pinned: existing.pinned || item.pinned || undefined,
      group: existing.group ?? item.group,
      note: existing.note ?? item.note,
    })
  }
  const merged = [...byKey.values()].sort((a, b) => b.copiedAt - a.copiedAt)
  const pinned = merged.filter((item) => item.pinned)
  const rest = merged.filter((item) => !item.pinned).slice(0, MAX_HISTORY)
  const images = merged.filter((item) => item.kind === 'image' && !item.pinned)
  const excessImages = new Set(images.slice(MAX_IMAGES).map((item) => item.id))
  const kept = new Set([...pinned, ...rest].map((item) => item.id))
  return merged.filter((item) => kept.has(item.id) && !excessImages.has(item.id))
}

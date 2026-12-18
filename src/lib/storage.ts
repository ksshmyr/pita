import type { HistoryItem } from './history'
import { isTauri } from './clipboard'

/**
 * 履歴の保存。
 *
 * 方針: Windows版（Tauri）はDPAPI（CryptProtectData、現在のWindowsユーザーに
 * 紐づく暗号化）で暗号化してlocalStorageへ置く。パスワード入力は不要で、
 * ファイルを持ち出しても他ユーザー・他PCでは読めない。
 * Web版は開発・確認用フォールバックのため平文のまま（設定画面に明示する）。
 * 旧形式（平文JSON配列）は読み込み時に移行する。
 */

export const HISTORY_STORAGE_KEY = 'pita-history'

interface EncryptedEnvelope {
  v: 2
  enc: 'dpapi'
  data: string
}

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
  const parsed = JSON.parse(text) as HistoryItem[]
  return Array.isArray(parsed)
    ? parsed.filter((i) => i && typeof i.text === 'string')
    : []
}

/** 保存済み履歴を読む。暗号化形式はRust側で復号する。 */
export async function loadStoredHistory(): Promise<HistoryItem[]> {
  const raw = localStorage.getItem(HISTORY_STORAGE_KEY)
  if (!raw) return []
  const parsed: unknown = JSON.parse(raw)
  if (Array.isArray(parsed)) return parseItems(raw)
  if (isEnvelope(parsed)) {
    if (!isTauri()) {
      throw new Error('暗号化された履歴はWindows版でしか読めません')
    }
    const { invoke } = await import('@tauri-apps/api/core')
    const plaintext = await invoke<string>('decrypt_history', {
      data: base64ToBytes(parsed.data),
    })
    return parseItems(plaintext)
  }
  return []
}

/**
 * 履歴を保存する。Windows版はDPAPI暗号化、Web版は平文。
 * 暗号化に失敗したら例外を投げ、平文へ黙って落とさない。
 */
export async function saveStoredHistory(items: HistoryItem[]): Promise<void> {
  const plaintext = JSON.stringify(items)
  if (!isTauri()) {
    localStorage.setItem(HISTORY_STORAGE_KEY, plaintext)
    return
  }
  const { invoke } = await import('@tauri-apps/api/core')
  const encrypted = await invoke<number[]>('encrypt_history', { plaintext })
  const envelope: EncryptedEnvelope = {
    v: 2,
    enc: 'dpapi',
    data: bytesToBase64(new Uint8Array(encrypted)),
  }
  localStorage.setItem(HISTORY_STORAGE_KEY, JSON.stringify(envelope))
}

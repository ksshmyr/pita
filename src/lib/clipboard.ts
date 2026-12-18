import { checkExcluded } from './exclude'

/**
 * OSクリップボードとの橋渡し。
 * Tauri（デスクトップ版）では公式プラグインを使い、
 * Web版では navigator.clipboard にフォールバックする。
 * Web版は権限の都合で自動監視できないため、貼り付け（Ctrl+V）で追加する。
 */

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

export async function readClipboardText(): Promise<string> {
  if (isTauri()) {
    const { readText } = await import('@tauri-apps/plugin-clipboard-manager')
    return readText()
  }
  return navigator.clipboard.readText()
}

export async function writeClipboardText(text: string): Promise<void> {
  if (isTauri()) {
    const { writeText } = await import('@tauri-apps/plugin-clipboard-manager')
    await writeText(text)
    return
  }
  await navigator.clipboard.writeText(text)
}

/**
 * 選択後にウィンドウを隠して、貼り付け先アプリへフォーカスを戻す。
 * Windowsでは隠れたウィンドウの代わりに直前のアプリがアクティブになるため、
 * そのまま Ctrl+V で貼り付けられる。
 * キー入力の自動送信（Ctrl+Vの代行）は未実装: 送信先を誤ると事故になるため、
 * まずは「隠れて戻る」までを確実にする（docs/windows-build.md 参照）。
 */
export async function hideWindow(): Promise<void> {
  if (!isTauri()) return
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  await getCurrentWindow().hide()
}


export interface RecordOptions {
  /** 監視の一時停止中か */
  paused?: boolean
  /** ユーザー追加の除外パターン（正規表現、1件1パターン） */
  userPatterns?: string[]
}

/**
 * 監視で拾ったテキストを履歴に入れるべきか。
 * 自分のコピーの反響、一時停止中、除外ルール該当を除く。
 */
export function shouldRecord(
  lastSeen: string | null,
  text: string,
  options: RecordOptions = {},
): boolean {
  if (options.paused) return false
  if (text.trim().length === 0 || text === lastSeen) return false
  return !checkExcluded(text, options.userPatterns).excluded
}

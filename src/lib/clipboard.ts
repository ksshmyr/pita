import { checkExcluded, type PatternMode } from './exclude'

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
  // Rust側で前回位置を記録してから隠す（表示位置「前回位置」のため）
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('hide_window')
}

/** 表示位置モードをRust側へ伝える（次回表示から効く）。 */
export async function setDisplayPosition(mode: string): Promise<void> {
  if (!isTauri()) return
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('set_display_position', { mode })
}


export interface RecordOptions {
  /** 監視の一時停止中か */
  paused?: boolean
  /** ユーザー追加の除外パターン（1件1パターン） */
  userPatterns?: string[]
  /** 除外パターンの解釈。平文（部分一致）か正規表現か */
  patternMode?: PatternMode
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
  return !checkExcluded(text, options.userPatterns, options.patternMode).excluded
}

export interface ClipboardImage {
  dataUrl: string
  width: number
  height: number
}

/** RGBAバッファをPNG data URLにする（保存とサムネイル表示用）。 */
function rgbaToPngDataUrl(rgba: Uint8Array, width: number, height: number): string {
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  const context = canvas.getContext('2d')
  if (!context) throw new Error('canvas 2d context unavailable')
  context.putImageData(
    new ImageData(new Uint8ClampedArray(rgba), width, height),
    0,
    0,
  )
  return canvas.toDataURL('image/png')
}

/** OSクリップボードの画像を読む。画像でなければ例外。Tauri版のみ。 */
export async function readClipboardImage(): Promise<ClipboardImage> {
  const { readImage } = await import('@tauri-apps/plugin-clipboard-manager')
  const image = await readImage()
  const size = await image.size()
  const rgba = await image.rgba()
  return {
    dataUrl: rgbaToPngDataUrl(rgba, size.width, size.height),
    width: size.width,
    height: size.height,
  }
}

/** PNG data URLの画像をOSクリップボードへ書く。Tauri版のみ。 */
export async function writeClipboardImage(dataUrl: string): Promise<void> {
  const element = new Image()
  await new Promise<void>((resolve, reject) => {
    element.onload = () => resolve()
    element.onerror = () => reject(new Error('image decode failed'))
    element.src = dataUrl
  })
  const canvas = document.createElement('canvas')
  canvas.width = element.naturalWidth
  canvas.height = element.naturalHeight
  const context = canvas.getContext('2d')
  if (!context) throw new Error('canvas 2d context unavailable')
  context.drawImage(element, 0, 0)
  const { data } = context.getImageData(0, 0, canvas.width, canvas.height)
  const { Image: TauriImage } = await import('@tauri-apps/api/image')
  const { writeImage } = await import('@tauri-apps/plugin-clipboard-manager')
  const image = await TauriImage.new(
    new Uint8Array(data.buffer, data.byteOffset, data.byteLength),
    canvas.width,
    canvas.height,
  )
  await writeImage(image)
}

/**
 * ウィンドウを隠して、貼り付け先へ Ctrl+V を送る（自動貼り付け、既定ON）。
 * Alt併用の選択では呼ばず、コピーのみで戻る（クリボー式の逆転）。
 */
export async function hideAndPaste(): Promise<void> {
  if (!isTauri()) return
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('hide_and_paste')
}

/**
 * FIFO/LIFOモードの開始・終了をRust側へ伝える（Windows版のみ）。
 * モード中だけ低レベルフックがCtrl+V / Ctrl+Shift+Z / Escを横取りし、
 * "fifo-paste-request" 等のイベントでフロントへ知らせる。
 * 開始時はウィンドウが小さなモード表示（フォーカスを奪わない）になり、
 * 終了時は通常表示に戻って隠れる。
 */
export async function setFifoMode(active: boolean): Promise<void> {
  if (!isTauri()) return
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('set_fifo_mode', { active })
}

/**
 * クリップボードへ入れた次の1件を、貼り付け先へCtrl+Vで送る。
 * フックが横取りした元のCtrl+Vの代わりに、こちらが合成入力を送る。
 * 合成入力はフック側で見分けて横取りしない。
 */
export async function fifoPasteNow(): Promise<void> {
  if (!isTauri()) return
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('fifo_paste_now')
}

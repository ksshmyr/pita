import {
  checkAppExcluded,
  type AppExcludeRule,
  type ClipboardSource,
} from './app-exclude'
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

/**
 * 現在のクリップボードが Windows の secret 形式
 * （ExcludeClipboardContentFromMonitorProcessing /
 * CanIncludeInClipboardHistory=0 等）か。Rust側が形式だけを見て判定し、
 * 内容は読まない。監視イベントはRust側でも止まるが、起動直後の1回や
 * ポーリングフォールバックでも内容を読む前に捨てられるよう、
 * 読み取り前にこれを確認する。Web版には形式情報が無いので常に false。
 * コマンド自体が失敗した場合は従来動作（文字列の除外ルール）に任せる。
 */
export async function isClipboardSecret(): Promise<boolean> {
  if (!isTauri()) return false
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    return await invoke<boolean>('clipboard_is_secret')
  } catch {
    return false
  }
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
  /** 除外パターンの解釈。平文（部分一致）か正規表現か。アプリ除外と共有 */
  patternMode?: PatternMode
  /** アプリ / ウィンドウ単位の除外ルール */
  appRules?: AppExcludeRule[]
  /** コピー元（Rust側が取得）。不明なら null / 未指定で素通し */
  source?: ClipboardSource | null
}

/**
 * 監視で拾ったテキストを履歴に入れるべきか。
 * 自分のコピーの反響、一時停止中、除外ルール該当（文字列・コピー元）を除く。
 * FIFO/LIFOモード中のコピーもこの判定を通るため、除外アプリからの
 * コピーは履歴にもキューにも入らない（文字列除外と同じ扱い）。
 */
export function shouldRecord(
  lastSeen: string | null,
  text: string,
  options: RecordOptions = {},
): boolean {
  if (options.paused) return false
  if (text.trim().length === 0 || text === lastSeen) return false
  if (checkAppExcluded(options.source, options.appRules, options.patternMode).excluded) {
    return false
  }
  return !checkExcluded(text, options.userPatterns, options.patternMode).excluded
}

/**
 * 監視で拾った画像を履歴（FIFO中はキュー）に入れるべきか。
 * 画像には文字列除外が効かないため、一時停止とコピー元除外だけを見る。
 * 除外アプリのスクリーンショット等が履歴に残る抜け道を塞ぐ。
 */
export function shouldRecordImage(options: RecordOptions = {}): boolean {
  if (options.paused) return false
  return !checkAppExcluded(options.source, options.appRules, options.patternMode).excluded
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

/**
 * 呼び出しキー（global-shortcut）をRust側で登録し直す。
 * 現在のFIFO/LIFO開始キーも渡し、Rust側で重複を弾く
 * （FIFO/LIFO自体はウィンドウ内ショートカットでOS登録しない）。
 * 他アプリと競合して登録できない場合は例外を投げる。
 * そのとき旧キーは登録されたまま残る（Rust側で保証）ので、
 * 呼び出し側は設定を旧値のままにしてエラーを表示すればよい。
 * Web版では何もしない（設定は保存され、Windows版で効く）。
 */
export async function applySummonHotkey(
  accelerator: string,
  fifo: string,
  lifo: string,
): Promise<void> {
  if (!isTauri()) return
  const { invoke } = await import('@tauri-apps/api/core')
  try {
    await invoke('set_summon_hotkey', { accelerator, fifo, lifo })
  } catch (error) {
    throw new Error(typeof error === 'string' ? error : '登録に失敗しました', { cause: error })
  }
}

/**
 * キー入力キャプチャ中は現在の呼び出しキーを一時的に外す。
 * 外さないと、今の組み合わせを押した瞬間にウィンドウが閉じてしまう。
 * capturing=false で元のキーを登録し直す（取消時）。
 * 新しいキーを applySummonHotkey で確定した場合はそちらが
 * 一時停止状態を引き継ぐので、false を呼ぶ必要はない。
 */
export async function setSummonHotkeyCapture(capturing: boolean): Promise<void> {
  if (!isTauri()) return
  const { invoke } = await import('@tauri-apps/api/core')
  try {
    await invoke('set_summon_hotkey_capture', { capturing })
  } catch (error) {
    throw new Error(
      typeof error === 'string' ? error : '呼び出しキーの切り替えに失敗しました',
      { cause: error },
    )
  }
}

/** Ctrl 2回押しの有効/無効と間隔をRust側フックへ伝える。 */
export async function applyDoubleCtrlSettings(
  enabled: boolean,
  intervalMs: number,
): Promise<void> {
  if (!isTauri()) return
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('set_double_ctrl', { enabled, intervalMs })
}

/**
 * 表示位置（Dittoの3択が土台）。
 * caret位置はWindows API検証が要るため、まずはカーソル近くで代替する。
 * 実際の移動はRust側（toggle_main_window）が行い、ここの計算はその鏡像で、
 * クランプ計算をテスト可能にするために置く。
 */
export type DisplayPositionMode = 'cursor' | 'center' | 'previous'

export const DISPLAY_POSITION_MODES: DisplayPositionMode[] = [
  'cursor',
  'center',
  'previous',
]

export const DISPLAY_POSITION_LABELS: Record<DisplayPositionMode, string> = {
  cursor: 'カーソル近く',
  center: '画面中央',
  previous: '前回位置',
}

export function isDisplayPositionMode(value: unknown): value is DisplayPositionMode {
  return DISPLAY_POSITION_MODES.includes(value as DisplayPositionMode)
}

export interface Point {
  x: number
  y: number
}

export interface Size {
  width: number
  height: number
}

export interface Rect extends Point, Size {}

/** カーソルから少しずらして開く（カーソル自体を隠さないため）。 */
export const CURSOR_OFFSET = 12

/**
 * ウィンドウが作業領域（タスクバーを除く）からはみ出さないよう寄せる。
 * ウィンドウが作業領域より大きい場合は左上に合わせる。
 */
export function clampToWorkArea(pos: Point, size: Size, area: Rect): Point {
  const maxX = area.x + Math.max(0, area.width - size.width)
  const maxY = area.y + Math.max(0, area.height - size.height)
  return {
    x: Math.min(Math.max(pos.x, area.x), maxX),
    y: Math.min(Math.max(pos.y, area.y), maxY),
  }
}

/**
 * モードごとの表示位置。previous で前回位置がなければ中央に倒す。
 * center は作業領域の中央。
 */
export function computeDisplayPosition(
  mode: DisplayPositionMode,
  args: { cursor: Point; size: Size; workArea: Rect; previous: Point | null },
): Point {
  const { cursor, size, workArea, previous } = args
  if (mode === 'previous' && previous) {
    return clampToWorkArea(previous, size, workArea)
  }
  if (mode === 'cursor') {
    return clampToWorkArea(
      { x: cursor.x + CURSOR_OFFSET, y: cursor.y + CURSOR_OFFSET },
      size,
      workArea,
    )
  }
  return clampToWorkArea(
    {
      x: workArea.x + Math.floor((workArea.width - size.width) / 2),
      y: workArea.y + Math.floor((workArea.height - size.height) / 2),
    },
    size,
    workArea,
  )
}

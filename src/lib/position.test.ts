import { describe, expect, it } from 'vitest'
import { clampToWorkArea, computeDisplayPosition } from './position'

const area = { x: 0, y: 0, width: 1920, height: 1040 }
const size = { width: 420, height: 560 }

describe('clampToWorkArea', () => {
  it('右下にはみ出す位置を作業領域内へ寄せる', () => {
    expect(clampToWorkArea({ x: 1800, y: 900 }, size, area)).toEqual({
      x: 1500,
      y: 480,
    })
  })
  it('負の座標（左モニタ）でも作業領域の原点を下限にする', () => {
    const left = { x: -1920, y: 0, width: 1920, height: 1040 }
    expect(clampToWorkArea({ x: -2000, y: -10 }, size, left)).toEqual({
      x: -1920,
      y: 0,
    })
  })
  it('ウィンドウが作業領域より大きければ左上に合わせる', () => {
    expect(
      clampToWorkArea({ x: 100, y: 100 }, { width: 2000, height: 1200 }, area),
    ).toEqual({ x: 0, y: 0 })
  })
})

describe('computeDisplayPosition', () => {
  it('カーソル近くは少しずらして開く', () => {
    expect(
      computeDisplayPosition('cursor', {
        cursor: { x: 500, y: 300 },
        size,
        workArea: area,
        previous: null,
      }),
    ).toEqual({ x: 512, y: 312 })
  })
  it('画面中央は作業領域の中央', () => {
    expect(
      computeDisplayPosition('center', {
        cursor: { x: 0, y: 0 },
        size,
        workArea: area,
        previous: null,
      }),
    ).toEqual({ x: 750, y: 240 })
  })
  it('前回位置があればそこ、なければ中央に倒す', () => {
    expect(
      computeDisplayPosition('previous', {
        cursor: { x: 0, y: 0 },
        size,
        workArea: area,
        previous: { x: 100, y: 120 },
      }),
    ).toEqual({ x: 100, y: 120 })
    expect(
      computeDisplayPosition('previous', {
        cursor: { x: 0, y: 0 },
        size,
        workArea: area,
        previous: null,
      }),
    ).toEqual({ x: 750, y: 240 })
  })
})

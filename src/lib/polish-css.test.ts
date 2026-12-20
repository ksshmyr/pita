import { describe, expect, it } from 'vitest'
import css from '../components/ClipboardHistory.css?raw'
import banner from '../components/UpdateBanner.css?raw'

// 全デザインスキル適用の回帰ガード。見た目の数値そのものではなく、
// 「隣を動かさない」「隠れた操作は受けない」「動きは止められる」
// という約束がCSSから消えていないことを守る。

describe('polish css guard', () => {
  it('transition: all を使わない', () => {
    expect(css).not.toMatch(/transition:\s*all/)
    expect(banner).not.toMatch(/transition:\s*all/)
  })

  it('hoverはhoverできる入力に限定する受け皿がある', () => {
    expect(css).toContain('@media (hover: none)')
  })

  it('reduced-motionでtransitionと押下スケールを止める', () => {
    expect(css).toContain('@media (prefers-reduced-motion: reduce)')
    expect(banner).toContain('@media (prefers-reduced-motion: reduce)')
  })

  it('数字はtabular-numsで桁揺れを防ぐ', () => {
    expect(css).toContain('font-variant-numeric: tabular-nums')
  })

  it('隠れた操作ボタンはpointer-eventsを受けない', () => {
    expect(css).toMatch(/\.queue-item-actions \{\s*pointer-events: none/)
    expect(css).toMatch(/\.item-actions \{\s*pointer-events: none/)
  })

  it('disabledは押下スケールを出さない', () => {
    expect(css).toMatch(/button:disabled \{[^}]*transform: none/)
  })
})

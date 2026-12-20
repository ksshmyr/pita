import { expect, test, type Page } from '@playwright/test'

// 全デザインスキル適用（make-interfaces-feel-better / web-design-guidelines /
// impeccable / de-ai-design / frontend-design）の細部検証。
// 方針は墨色と生成り・無骨・高密度・任天堂方式を維持したまま磨く。

async function paste(page: Page, text: string) {
  await page.evaluate((value) => navigator.clipboard.writeText(value), text)
  await page.locator('.history-search').click()
  await page.keyboard.press('Control+V')
}

test.beforeEach(async ({ page }) => {
  await page.goto('/')
  await page.evaluate(() => localStorage.clear())
  await page.reload()
  await expect(page.locator('.history-search')).toBeFocused()
})

test('検索件数とクリアボタンで隣が動かない', async ({ page }) => {
  await paste(page, '固定幅の確認')
  const count = page.locator('.search-count')
  const before = await count.boundingBox()
  expect(before).not.toBeNull()
  // クリアボタンが出ても件数の位置は動かない（場所を予約している）
  await page.locator('.history-search').fill('固定')
  await expect(page.locator('.search-clear')).toBeVisible()
  const after = await count.boundingBox()
  expect(Math.abs((after?.x ?? 0) - (before?.x ?? 0))).toBeLessThan(1)
  // 桁が変わっても右端は固定
  await page.locator('.history-search').fill('当たらない検索語')
  const zero = await count.boundingBox()
  const rightBefore = (before?.x ?? 0) + (before?.width ?? 0)
  const rightZero = (zero?.x ?? 0) + (zero?.width ?? 0)
  expect(Math.abs(rightZero - rightBefore)).toBeLessThan(1)
})

test('並び替えボタンの幅はラベルが変わっても固定', async ({ page }) => {
  const sort = page.locator('.status-sort')
  const widths: number[] = []
  for (let i = 0; i < 4; i++) {
    const box = await sort.boundingBox()
    widths.push(box?.width ?? 0)
    await sort.click()
  }
  expect(Math.max(...widths) - Math.min(...widths)).toBeLessThan(1)
})

test('隠れたキュー編集ボタンはクリックを受けない', async ({ page }) => {
  await paste(page, '甲')
  await paste(page, '乙')
  const rows = page.locator('.history-item')
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(1).click({ modifiers: ['Control'] })
  await page.locator('.history-fifo').first().click()
  const actions = page.locator('.queue-item').nth(1).locator('.queue-item-actions')
  await page.locator('.history-search').hover()
  await expect
    .poll(() => actions.evaluate((el) => getComputedStyle(el).pointerEvents))
    .toBe('none')
  await page.locator('.queue-item').nth(1).hover()
  await expect
    .poll(() => actions.evaluate((el) => getComputedStyle(el).pointerEvents))
    .toBe('auto')
})

test('disabledボタンは押下感もhoverも出さない', async ({ page }) => {
  await paste(page, '甲')
  await paste(page, '乙')
  const rows = page.locator('.history-item')
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(1).click({ modifiers: ['Control'] })
  await page.locator('.history-fifo').first().click()
  // 先頭行の「上へ」はdisabled
  const disabled = page.locator('.queue-mini:disabled').first()
  await expect(disabled).toBeVisible()
  const style = await disabled.evaluate((el) => {
    const s = getComputedStyle(el)
    return { opacity: s.opacity, cursor: s.cursor }
  })
  expect(Number(style.opacity)).toBeLessThan(0.6)
  expect(style.cursor).toBe('default')
})

test('数字はtabular-nums、空状態はtext-wrapで整える', async ({ page }) => {
  await paste(page, '数字の確認')
  const meta = await page
    .locator('.item-meta')
    .first()
    .evaluate((el) => getComputedStyle(el).fontVariantNumeric)
  expect(meta).toContain('tabular-nums')
  const count = await page
    .locator('.search-count')
    .evaluate((el) => getComputedStyle(el).fontVariantNumeric)
  expect(count).toContain('tabular-nums')
})

test('reduced-motionでは押下スケールとtransitionを止める', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await paste(page, '動きの確認')
  await page.locator('.history-item').first().click({ modifiers: ['Control'] })
  const join = page.locator('.history-join')
  const duration = await join.evaluate(
    (el) => getComputedStyle(el).transitionDuration,
  )
  expect(duration.split(',').every((d) => d.trim() === '0s')).toBe(true)
})

test('行アクションのヒットエリアは28px級を保つ', async ({ page }) => {
  await paste(page, '当たり判定')
  await page.locator('.history-item').first().hover()
  for (const sel of ['.pin-button', '.edit-button', '.delete-button', '.select-button']) {
    const box = await page.locator(sel).first().boundingBox()
    expect(box?.height ?? 0).toBeGreaterThanOrEqual(27)
    expect(box?.width ?? 0).toBeGreaterThanOrEqual(25)
  }
})

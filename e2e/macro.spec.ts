import { expect, test, type Page } from '@playwright/test'

async function paste(page: Page, text: string) {
  await page.evaluate((value) => navigator.clipboard.writeText(value), text)
  await page.locator('.history-search').click()
  await page.keyboard.press('Control+V')
}

async function clipboardText(page: Page): Promise<string> {
  return page.evaluate(() => navigator.clipboard.readText())
}

/** 定型文ビューへ移動して定型文を1件追加する（ビューに留まる）。 */
async function addSnippet(page: Page, body: string) {
  if ((await page.locator('.status-sort').textContent()) !== '定型文') {
    await page.keyboard.press('Tab')
    await page.keyboard.press('Tab')
    await expect(page.locator('.status-sort')).toHaveText('定型文')
  }
  await page.locator('.snippet-add').click()
  await expect(page.locator('.snippet-macro-help')).toContainText('{{date}}')
  await page.getByLabel('定型文の本文').fill(body)
  await page.locator('.snippet-save').click()
  await expect(page.locator('.history-notice')).toContainText('定型文に保存しました')
}

test.beforeEach(async ({ page }) => {
  await page.goto('/')
  await page.evaluate(() => localStorage.clear())
  await page.reload()
  await expect(page.locator('.history-search')).toBeFocused()
})

test('日時マクロ: 貼る時に展開し、保存は記法のまま。未知マクロは残る', async ({ page }) => {
  await addSnippet(page, '期限: {{date+1d:yyyy/MM/dd}} {{foo}}')
  // 一覧表示は記法のまま
  await expect(page.locator('.history-item .item-text').first()).toContainText('{{date+1d')

  const tomorrow = new Date()
  tomorrow.setDate(tomorrow.getDate() + 1)
  const pad = (n: number) => String(n).padStart(2, '0')
  const expected = `期限: ${tomorrow.getFullYear()}/${pad(tomorrow.getMonth() + 1)}/${pad(tomorrow.getDate())} {{foo}}`

  await page.locator('.history-item').first().click()
  await expect.poll(() => clipboardText(page)).toBe(expected)
  await expect(page.locator('.history-notice')).toContainText(
    'マクロの一部を展開できませんでした',
  )
})

test('クリップボード差し込み: 現在の内容が入り、展開結果は履歴に増えない', async ({ page }) => {
  await addSnippet(page, '件名: {{clipboard}}')
  await page.evaluate(() => navigator.clipboard.writeText('請求書123'))
  await page.locator('.history-item').first().click()
  await expect.poll(() => clipboardText(page)).toBe('件名: 請求書123')
  await expect(page.locator('.history-item')).toHaveCount(1)
})

test('FIFO差し込み: 次の1件を引いてキューが進む', async ({ page }) => {
  await addSnippet(page, '宛先: {{fifo}}')
  await page.keyboard.press('Tab') // 定型文 → 新しい順
  await paste(page, '甲')
  await paste(page, '乙')
  // 行は 定型文 / 乙 / 甲 の順。乙と甲を選んでFIFO開始（貼る順は甲→乙）
  const rows = page.locator('.history-item')
  await rows.nth(1).click({ modifiers: ['Control'] })
  await rows.nth(2).click({ modifiers: ['Control'] })
  await page.locator('.history-fifo').first().click()
  await expect(page.locator('.queue-bar')).toContainText('残り2件')

  await rows.nth(0).click()
  await expect.poll(() => clipboardText(page)).toBe('宛先: 甲')
  await expect(page.locator('.queue-bar')).toContainText('残り1件')
  await expect(page.locator('.queue-bar')).toContainText('乙')

  await rows.nth(0).click()
  await expect.poll(() => clipboardText(page)).toBe('宛先: 乙')
  await expect(page.locator('.queue-bar')).toHaveCount(0)
})

test('FIFO差し込み: {{fifo:rest}} は残り全部を連結して消費する', async ({ page }) => {
  await addSnippet(page, '一覧:\n{{fifo:rest}}')
  await page.keyboard.press('Tab')
  await paste(page, '甲')
  await paste(page, '乙')
  const rows = page.locator('.history-item')
  await rows.nth(1).click({ modifiers: ['Control'] })
  await rows.nth(2).click({ modifiers: ['Control'] })
  await page.locator('.history-fifo').first().click()
  await expect(page.locator('.queue-bar')).toContainText('残り2件')

  await rows.nth(0).click()
  await expect.poll(() => clipboardText(page)).toBe('一覧:\n甲\n乙')
  await expect(page.locator('.queue-bar')).toHaveCount(0)
})

test('通常の履歴はマクロ展開しない', async ({ page }) => {
  await paste(page, '{{date}}')
  await page.locator('.history-item').first().click()
  await expect.poll(() => clipboardText(page)).toBe('{{date}}')
})

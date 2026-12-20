import { expect, test, type Page } from '@playwright/test'

async function paste(page: Page, text: string) {
  await page.evaluate((value) => navigator.clipboard.writeText(value), text)
  await page.locator('.history-search').click()
  await page.keyboard.press('Control+V')
}

async function clipboardText(page: Page): Promise<string> {
  return page.evaluate(() => navigator.clipboard.readText())
}

test.beforeEach(async ({ page }) => {
  await page.goto('/')
  await page.evaluate(() => localStorage.clear())
  await page.reload()
  await expect(page.locator('.history-search')).toBeFocused()
})

test('LIFO: コピーと逆順に1件ずつ貼れる', async ({ page }) => {
  await paste(page, '甲')
  await paste(page, '乙')
  await paste(page, '丙')
  const rows = page.locator('.history-item')
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(1).click({ modifiers: ['Control'] })
  await rows.nth(2).click({ modifiers: ['Control'] })
  await page.getByRole('button', { name: 'LIFO', exact: true }).click()
  await expect(page.locator('.queue-bar')).toContainText('LIFO 残り3件 · 次丙')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('丙')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('乙')
  // Ctrl+Shift+Zで1件戻す
  await page.keyboard.press('Control+Shift+Z')
  await expect(page.locator('.queue-bar')).toContainText('残り2件')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('乙')
})

test('キュー途中編集: 削除と並び替えと連結', async ({ page }) => {
  await paste(page, '一')
  await paste(page, '二')
  await paste(page, '三')
  const rows = page.locator('.history-item')
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(1).click({ modifiers: ['Control'] })
  await rows.nth(2).click({ modifiers: ['Control'] })
  await page.locator('.history-fifo').first().click()
  await expect(page.locator('.queue-item')).toHaveCount(3)
  // 「二」をキューから外す（途中編集は行に触れた時だけ出す）
  await page.locator('.queue-item').nth(1).hover()
  await page.getByRole('button', { name: '「二」をキューから外す' }).click()
  await expect(page.locator('.queue-item')).toHaveCount(2)
  // 「三」を前へ
  await page.locator('.queue-item').nth(1).hover()
  await page.getByRole('button', { name: '「三」を1つ前へ' }).click()
  await expect(page.locator('.queue-bar')).toContainText('FIFO 残り2件 · 次三')
  // 残りを連結
  await page.getByRole('button', { name: '連結' }).click()
  await expect.poll(() => clipboardText(page)).toBe('三\n一')
  await expect(page.locator('.queue-bar')).toHaveCount(0)
})

test('改行区切りを1行ずつ貼る', async ({ page }) => {
  await paste(page, 'りんご\nみかん\nぶどう')
  await page.locator('.history-item').nth(0).click({ modifiers: ['Control'] })
  await page.getByRole('button', { name: '1行ずつ' }).click()
  await expect(page.locator('.queue-bar')).toContainText('残り3件')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('りんご')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('みかん')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('ぶどう')
  await expect(page.locator('.queue-bar')).toHaveCount(0)
})

test('コピーで集める: 空キュー開始後に貼り付けが集まる', async ({ page }) => {
  await page.keyboard.press('Control+Shift+F')
  await expect(page.locator('.queue-bar')).toContainText('コピーすると集まります')
  await paste(page, '集める一')
  await paste(page, '集める二')
  await expect(page.locator('.queue-bar')).toContainText('残り2件')
  await expect(page.locator('.queue-bar')).toContainText('集める一')
  // モード中のコピーは履歴に残らない
  await expect(page.locator('.history-item')).toHaveCount(0)
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('集める一')
  // Esc段階操作: 検索・選択がなければキュー終了
  await page.keyboard.press('Escape')
  await expect(page.locator('.queue-bar')).toHaveCount(0)
  // モード終了後は通常どおり履歴に記録される
  await paste(page, '終了後のメモ')
  await expect(page.locator('.history-item .item-text')).toHaveText(['終了後のメモ'])
})

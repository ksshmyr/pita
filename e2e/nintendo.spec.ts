import { expect, test, type Page } from '@playwright/test'

// 任天堂方式「使われないボタンを隠す」の検証。
// 初見で使われない要素は常時出さず、ホバー/カーソル/文脈がある時だけ出す。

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

test('ピン留め行でも操作ボタンは常時出さず、印だけ見せてホバーで出す', async ({ page }) => {
  await paste(page, '定型文になる行')
  await paste(page, '普通の行')
  const rows = page.locator('.history-item')
  await rows.nth(1).hover()
  await page.waitForTimeout(350) // 出現直後の誤クリック防止ガードが解けるまで
  await rows.nth(1).locator('.pin-button').click()
  await expect(page.locator('.pinned-mark')).toBeVisible()

  // カーソルを別行へ移し、マウスも外すと操作ボタンは隠れる
  await page.locator('.history-search').click()
  await page.keyboard.press('ArrowDown')
  await page.locator('.history-search').hover()
  const pinnedRow = page.locator('.history-item.pinned')
  await expect(pinnedRow).not.toHaveClass(/cursor/)
  await expect
    .poll(() =>
      pinnedRow
        .locator('.item-actions')
        .evaluate((el) => getComputedStyle(el).visibility),
    )
    .toBe('hidden')
  // ホバーすれば出る
  await pinnedRow.hover()
  await expect
    .poll(() =>
      pinnedRow
        .locator('.item-actions')
        .evaluate((el) => getComputedStyle(el).visibility),
    )
    .toBe('visible')
})

test('アイコン記号ではなくSVGと文字ラベルを使う', async ({ page }) => {
  await paste(page, 'アイコン確認')
  await expect(page.locator('.search-icon svg')).toBeVisible()
  await expect(page.locator('.pin-button svg')).toHaveCount(1)
  await expect(page.locator('.edit-button svg')).toHaveCount(1)
  await expect(page.locator('.status-settings')).toHaveText('設定')
  const bodyText = await page.locator('body').innerText()
  for (const symbol of ['⌕', '☆', '★', '✎', '⚙']) {
    expect(bodyText).not.toContain(symbol)
  }
})

test('FIFOバーは文脈があるボタンだけ出す（戻す・連結）', async ({ page }) => {
  await paste(page, '一')
  await paste(page, '二')
  const rows = page.locator('.history-item')
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(1).click({ modifiers: ['Control'] })
  await page.locator('.history-fifo').first().click()
  await expect(page.locator('.queue-bar')).toBeVisible()
  // まだ1件も貼っていないので「1件戻す」は出さない。残り2件なので連結は出す
  await expect(page.getByRole('button', { name: '1件戻す' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: '残りを連結' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'FIFOを終了' })).toBeVisible()

  await page.keyboard.press('Enter')
  // 1件進んだら「1件戻す」が出て、残り1件では連結は消える
  await expect(page.getByRole('button', { name: '1件戻す' })).toBeVisible()
  await expect(page.getByRole('button', { name: '残りを連結' })).toHaveCount(0)
})

test('キューの途中編集ボタンは行に触れた時だけ出す', async ({ page }) => {
  await paste(page, '甲')
  await paste(page, '乙')
  const rows = page.locator('.history-item')
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(1).click({ modifiers: ['Control'] })
  await page.locator('.history-fifo').first().click()
  const queueItem = page.locator('.queue-item').nth(1)
  await expect
    .poll(() =>
      queueItem
        .locator('.queue-item-actions')
        .evaluate((el) => getComputedStyle(el).opacity),
    )
    .toBe('0')
  await queueItem.hover()
  await expect
    .poll(() =>
      queueItem
        .locator('.queue-item-actions')
        .evaluate((el) => getComputedStyle(el).opacity),
    )
    .toBe('1')
})

test('説明は一度で減らし、文脈が変わった時だけ再表示する', async ({ page }) => {
  await paste(page, '説明の行')
  // 初回ヒントとフッタ説明が出ている
  await expect(page.locator('.first-hint')).toContainText('タイプで検索')
  await expect(page.locator('.status-hints')).toBeVisible()
  await page.locator('.first-hint-close').click()
  await expect(page.locator('.first-hint')).toHaveCount(0)
  await expect(page.locator('.status-hints')).toHaveCount(0)

  // FIFO開始という文脈変化で、FIFOの説明が一度だけ出る
  await page.keyboard.press('Control+Shift+F')
  await expect(page.locator('.first-hint')).toContainText('1件ずつ貼る')
  await page.locator('.first-hint-close').click()
  await page.keyboard.press('Escape')
  await expect(page.locator('.queue-bar')).toHaveCount(0)
  await page.keyboard.press('Control+Shift+F')
  await expect(page.locator('.first-hint')).toHaveCount(0)
  await page.keyboard.press('Escape')

  // 定型文ビューも別の文脈として一度だけ出る
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await expect(page.locator('.status-sort')).toHaveText('定型文')
  await expect(page.locator('.first-hint')).toContainText('定型文: Enterで貼る')
  await page.locator('.first-hint-close').click()
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await expect(page.locator('.status-sort')).toHaveText('定型文')
  await expect(page.locator('.first-hint')).toHaveCount(0)
})

test('定型文が無い間はCSV書き出しを出さない', async ({ page }) => {
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await expect(page.locator('.status-sort')).toHaveText('定型文')
  await expect(page.getByRole('button', { name: 'CSV書き出し' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'CSV取り込み' })).toBeVisible()
})

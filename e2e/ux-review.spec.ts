import { expect, test, type Page } from '@playwright/test'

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

test('IME変換中のEnter・矢印で誤って貼り付け・移動しない', async ({ page }) => {
  await paste(page, '一番目')
  await paste(page, '二番目')
  await page.evaluate(() => navigator.clipboard.writeText('変換前'))
  await page.locator('.history-search').dispatchEvent('keydown', {
    key: 'Enter',
    isComposing: true,
  })
  await page.locator('.history-search').dispatchEvent('keydown', {
    key: 'ArrowDown',
    isComposing: true,
  })
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('二番目')
  await expect
    .poll(() => page.evaluate(() => navigator.clipboard.readText()))
    .toBe('変換前')
})

test('設定パネル内ではTabが通常のフォーカス移動になる', async ({ page }) => {
  await page.locator('.status-settings').click()
  await expect(page.locator('.settings-panel')).toBeVisible()
  await page.locator('.settings-panel input[type="checkbox"]').first().focus()
  await page.keyboard.press('Tab')
  // 並び替えが切り替わらず、次のチェックボックスへ進む
  await expect(page.locator('.status-sort')).toHaveText('新しい順')
  await expect(page.locator('.settings-panel input[type="checkbox"]').nth(1)).toBeFocused()
})

test('Shift+Tabで並び替えを逆回しできる', async ({ page }) => {
  await page.keyboard.press('Shift+Tab')
  await expect(page.locator('.status-sort')).toHaveText('定型文')
})

test('Ctrl+,で設定を開閉でき、F2でカーソル行を編集できる', async ({ page }) => {
  await paste(page, '編集対象')
  await page.keyboard.press('Control+,')
  await expect(page.locator('.settings-panel')).toBeVisible()
  await page.keyboard.press('Control+,')
  await expect(page.locator('.settings-panel')).toHaveCount(0)
  await page.keyboard.press('F2')
  await expect(page.locator('.snippet-editor')).toBeVisible()
  await expect(page.locator('.snippet-body')).toHaveValue('編集対象')
})

test('Ctrl+Spaceでカーソル行をまとめ選択できる', async ({ page }) => {
  await paste(page, '甲')
  await paste(page, '乙')
  await page.keyboard.press('Control+Space')
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Control+Space')
  await expect(page.locator('.history-item.selected')).toHaveCount(2)
  await expect(page.locator('.join-actions')).toBeVisible()
})

test('マウスだけでも行の選択ボタンでまとめ選択できる', async ({ page }) => {
  await paste(page, '甲')
  await paste(page, '乙')
  const rows = page.locator('.history-item')
  await rows.nth(0).hover()
  await rows.nth(0).locator('.select-button').click()
  await rows.nth(1).hover()
  await rows.nth(1).locator('.select-button').click()
  await expect(page.locator('.history-item.selected')).toHaveCount(2)
  // 選択解除ボタンで戻れる
  await page.locator('.join-clear').click()
  await expect(page.locator('.history-item.selected')).toHaveCount(0)
})

test('検索一致箇所がハイライトされる', async ({ page }) => {
  await paste(page, '明日の会議は10時から')
  await page.locator('.history-search').fill('会議')
  await expect(page.locator('.history-item mark')).toHaveText('会議')
})

test('PageDown・Endで大きく移動できる', async ({ page }) => {
  for (let i = 1; i <= 15; i++) await paste(page, `項目${i}`)
  await page.keyboard.press('PageDown')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('項目5')
  await page.keyboard.press('End')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('項目1')
  await page.keyboard.press('Home')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('項目15')
})

test('ウィンドウ再フォーカスで検索と選択がリセットされる', async ({ page }) => {
  await paste(page, 'りんご')
  await paste(page, 'みかん')
  await page.locator('.history-search').fill('りんご')
  await expect(page.locator('.history-item')).toHaveCount(1)
  await page.evaluate(() => window.dispatchEvent(new Event('focus')))
  await expect(page.locator('.history-search')).toHaveValue('')
  await expect(page.locator('.history-item')).toHaveCount(2)
})

test('初回ヒントが表示され、閉じると再表示されない', async ({ page }) => {
  await expect(page.locator('.first-hint')).toBeVisible()
  await page.locator('.first-hint-close').click()
  await expect(page.locator('.first-hint')).toHaveCount(0)
  await page.reload()
  await expect(page.locator('.first-hint')).toHaveCount(0)
})

test('検索中はCtrl+Zが検索文字の取り消しを優先する', async ({ page }) => {
  await paste(page, '消す行')
  await page.keyboard.press('Delete')
  await expect(page.locator('.history-item')).toHaveCount(0)
  await page.locator('.history-search').fill('あ')
  await page.keyboard.press('Control+z')
  await expect(page.locator('.history-search')).toHaveValue('')
  await expect(page.locator('.history-item')).toHaveCount(0)
})

test('定型文エディタで未保存変更があるとEsc1回では破棄されない', async ({ page }) => {
  await paste(page, '元の本文')
  await page.keyboard.press('F2')
  await page.locator('.snippet-body').fill('書き換えた本文')
  await page.keyboard.press('Escape')
  await expect(page.locator('.snippet-editor')).toBeVisible()
  await expect(page.locator('.history-notice')).toContainText('もう一度Esc')
  await page.keyboard.press('Escape')
  await expect(page.locator('.snippet-editor')).toHaveCount(0)
})

test('リストがlistboxとして読み上げ可能で、カーソルがactivedescendantで示される', async ({ page }) => {
  await paste(page, '一番目')
  await paste(page, '二番目')
  await expect(page.locator('.history-list')).toHaveAttribute('role', 'listbox')
  await expect(page.locator('.history-item').first()).toHaveAttribute('role', 'option')
  const active = await page.locator('.history-search').getAttribute('aria-activedescendant')
  expect(active).toBeTruthy()
  await expect(page.locator(`#${active}`)).toContainText('二番目')
  await expect(page.locator('html')).toHaveAttribute('lang', 'ja')
})

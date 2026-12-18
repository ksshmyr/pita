// 定型文画面のスクリーンショット。先に `npm run build && npm run preview` で
// http://127.0.0.1:4173 を起動しておくこと。
// 使い方: node e2e/templates-screenshot.mjs [出力パス]
import { chromium } from '@playwright/test'
const browser = await chromium.launch({ executablePath: process.env.PITA_CHROMIUM })
const context = await browser.newContext({
  viewport: { width: 440, height: 720 },
  permissions: ['clipboard-read', 'clipboard-write'],
})
const page = await context.newPage()
await page.goto('http://127.0.0.1:4173')
await page.evaluate(() => localStorage.clear())
await page.reload()
await page.locator('.history-search').click()
await page.keyboard.press('Tab')
await page.keyboard.press('Tab')
const add = async (group, note, text) => {
  await page.locator('.snippet-add').click()
  await page.getByLabel('定型文のグループ').fill(group)
  await page.getByLabel('定型文のメモ').fill(note)
  await page.getByLabel('定型文の本文').fill(text)
  await page.locator('.snippet-save').click()
}
await add('連絡', '挨拶', 'お世話になっております。\n久門です。')
await add('連絡', 'お礼', 'ありがとうございます。\n確認いたしました。')
await add('住所', '自宅', '兵庫県明石市')
await add('連絡', '締め', 'よろしくお願いいたします。')
await page.locator('.history-item').first().hover()
await page.locator('.edit-button').first().click()
await page.waitForTimeout(300)
await page.screenshot({ path: process.argv[2] ?? 'pita-templates.png' })
await browser.close()
console.log('saved', process.argv[2] ?? 'pita-templates.png')

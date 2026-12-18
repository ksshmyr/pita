// E2E確認用スクリーンショット。先に `npm run build && npm run preview` で
// http://127.0.0.1:4173 を起動しておくこと。
// 使い方: node e2e/screenshot.mjs [出力パス]
import { chromium } from '@playwright/test'

const out = process.argv[2] ?? 'pita-e2e.png'
const browser = await chromium.launch(
  process.env.PITA_CHROMIUM ? { executablePath: process.env.PITA_CHROMIUM } : {},
)
const context = await browser.newContext({
  viewport: { width: 440, height: 720 },
  permissions: ['clipboard-read', 'clipboard-write'],
})
const page = await context.newPage()
await page.goto('http://127.0.0.1:4173')
await page.evaluate(() => localStorage.clear())
await page.reload()
for (const text of [
  'お世話になっております。久門です。',
  '明日の会議は10時からです',
  'https://github.com/ksshmyr/pita',
  '東京都千代田区丸の内1-1-1',
  'まとめ貼りのテスト行',
]) {
  await page.evaluate((value) => navigator.clipboard.writeText(value), text)
  await page.locator('.history-search').click()
  await page.keyboard.press('Control+V')
}
await page.locator('.history-item').nth(4).locator('.pin-button').click()
await page.keyboard.press('ArrowDown')
await page.screenshot({ path: out })
await browser.close()
console.log(`saved ${out}`)

import { chromium } from '@playwright/test'
const browser = await chromium.launch({ executablePath: process.env.PITA_CHROMIUM })
const context = await browser.newContext({ viewport: { width: 420, height: 560 }, permissions: ['clipboard-read','clipboard-write'] })
const page = await context.newPage()
await page.goto('http://127.0.0.1:4173')
await page.evaluate(() => localStorage.clear())
await page.reload()
const texts = ['東京都千代田区丸の内1-1-1','明日の会議は10時からです','お世話になっております。久門です。','https://github.com/ksshmyr/pita','来週月曜10時に打ち合わせ','請求書の送付先はこちらです','03-1234-5678','会議室Bを予約しました']
for (const text of texts) {
  await page.evaluate((v) => navigator.clipboard.writeText(v), text)
  await page.locator('.history-search').click()
  await page.keyboard.press('Control+V')
}
// 定型文を1件ピン留め（印だけ常時、操作ボタンは隠れる）
await page.keyboard.press('ArrowDown')
await page.keyboard.press('Control+p')
await page.keyboard.press('ArrowUp')
// 初回ヒントを閉じた経験者の状態
await page.locator('.first-hint-close').click()
await page.locator('.history-search').hover()
await page.screenshot({ path: '/tmp/pita-nintendo-normal.png' })
// FIFO文脈: 戻す/連結は文脈がある時だけ、説明は文脈変化で一度だけ
const rows = page.locator('.history-item')
await rows.nth(1).click({ modifiers: ['Control'] })
await rows.nth(2).click({ modifiers: ['Control'] })
await rows.nth(3).click({ modifiers: ['Control'] })
await page.locator('.history-fifo').first().click()
await page.locator('.history-search').hover()
await page.screenshot({ path: '/tmp/pita-nintendo-fifo.png' })
await browser.close()
console.log('saved')

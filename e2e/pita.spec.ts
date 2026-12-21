import { expect, test, type Page } from '@playwright/test'

/** Web版の履歴追加経路（貼り付け）を実イベントで再現する。 */
async function paste(page: Page, text: string) {
  await page.evaluate((value) => navigator.clipboard.writeText(value), text)
  await page.locator('.history-search').click()
  await page.keyboard.press('Control+V')
}

async function clipboardText(page: Page): Promise<string> {
  return page.evaluate(() => navigator.clipboard.readText())
}

function itemTexts(page: Page) {
  return page.locator('.history-item .item-text')
}

test.beforeEach(async ({ page }) => {
  await page.goto('/')
  await page.evaluate(() => localStorage.clear())
  await page.reload()
  await expect(page.locator('.history-search')).toBeFocused()
})

test('空状態が表示される', async ({ page }) => {
  await expect(page.locator('.empty-state')).toContainText('コピーすると、ここに溜まります。')
  await expect(page.locator('.empty-state')).toContainText('Ctrl 2回押しで呼び出し')
  await expect(page.locator('.search-count')).toHaveText('0件')
})

test('貼り付けで履歴に追加されリストに表示される', async ({ page }) => {
  await paste(page, '明日の会議は10時からです')
  await expect(itemTexts(page)).toHaveText(['明日の会議は10時からです'])
  await expect(page.locator('.history-notice')).toHaveText('履歴に追加しました')
  await paste(page, '二つ目のメモ')
  await expect(itemTexts(page)).toHaveText(['二つ目のメモ', '明日の会議は10時からです'])
  await expect(page.locator('.search-count')).toHaveText('2件')
})

test('タイプ即検索で絞り込み、0件状態とEscクリアが効く', async ({ page }) => {
  await paste(page, 'りんごのメモ')
  await paste(page, 'みかんのメモ')
  await page.locator('.history-search').fill('りんご')
  await expect(itemTexts(page)).toHaveText(['りんごのメモ'])
  await page.locator('.history-search').fill('存在しない言葉')
  await expect(page.locator('.empty-state')).toContainText('に当たるものはありません')
  await page.keyboard.press('Escape')
  await expect(page.locator('.history-search')).toHaveValue('')
  await expect(itemTexts(page)).toHaveCount(2)
})

test('キーボード操作: ↑↓で選択しEnterでコピーできる', async ({ page }) => {
  await paste(page, '一番目')
  await paste(page, '二番目')
  await paste(page, '三番目')
  // 新しい順: 三番目, 二番目, 一番目。カーソルは先頭
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('三番目')
  await page.keyboard.press('ArrowDown')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('二番目')
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('ArrowDown') // 端で止まる
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('一番目')
  await page.keyboard.press('ArrowUp')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('二番目')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('二番目')
})

test('Ctrl+クリックとShift+クリックでまとめ選択し、まとめコピーできる', async ({ page }) => {
  await paste(page, '甲')
  await paste(page, '乙')
  await paste(page, '丙')
  await paste(page, '丁')
  // 新しい順: 丁, 丙, 乙, 甲
  const rows = page.locator('.history-item')
  await rows.nth(3).click({ modifiers: ['Control'] }) // 甲
  await rows.nth(1).click({ modifiers: ['Control'] }) // 丙（アンカー=1）
  await expect(page.locator('.history-item.selected')).toHaveCount(2)
  await rows.nth(2).click({ modifiers: ['Shift'] }) // 丙〜乙の範囲を追加
  await expect(page.locator('.history-item.selected')).toHaveCount(3)
  await page.locator('.history-join').click()
  // まとめコピーはコピーした順（古い順）に連結される
  await expect.poll(() => clipboardText(page)).toBe('甲\n乙\n丙')
  await expect(page.locator('.history-item.selected')).toHaveCount(0)
})

test('並び替え切り替え: よく使う順になる', async ({ page }) => {
  await paste(page, 'よく使う文')
  await paste(page, 'たまに使う文')
  // 「よく使う文」を2回使って使用回数を上げる
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Enter')
  await expect(page.locator('.status-sort')).toHaveText('新しい順')
  await page.keyboard.press('Tab')
  await expect(page.locator('.status-sort')).toHaveText('よく使う順')
  await expect(itemTexts(page).first()).toHaveText('よく使う文')
  await expect(page.locator('.history-item').first()).toContainText('×')
})

test('除外ルール: パスワードらしい文字列は記録されない', async ({ page }) => {
  await paste(page, 'password=hunter2secret')
  await expect(itemTexts(page)).toHaveCount(0)
  await expect(page.locator('.history-notice')).toContainText('除外ルール')
  await paste(page, '482910')
  await expect(itemTexts(page)).toHaveCount(0)
  await paste(page, '普通の文章は記録される')
  await expect(itemTexts(page)).toHaveText(['普通の文章は記録される'])
})

test('一時停止トグル: 停止中は貼り付けても記録されない', async ({ page }) => {
  await page.keyboard.press('Control+Shift+X')
  await expect(page.locator('.status-watch')).toHaveText('監視停止中')
  await paste(page, '停止中のメモ')
  await expect(itemTexts(page)).toHaveCount(0)
  await expect(page.locator('.history-notice')).toContainText('一時停止中')
  await page.keyboard.press('Control+Shift+X')
  await expect(page.locator('.status-watch')).not.toHaveText('監視停止中')
  await paste(page, '再開後のメモ')
  await expect(itemTexts(page)).toHaveText(['再開後のメモ'])
})

test('ピン留めして定型文ビューに表示される', async ({ page }) => {
  await paste(page, 'お世話になっております')
  await paste(page, '一時的なメモ')
  await page.locator('.history-item').nth(1).hover()
  await page.waitForTimeout(350) // 出現直後の誤クリック防止ガードが解けるまで待つ
  await page.locator('.history-item').nth(1).locator('.pin-button').click()
  await expect(page.locator('.history-notice')).toContainText('ピン留めしました')
  // Tabで 新しい順 → よく使う順 → 定型文
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await expect(page.locator('.status-sort')).toHaveText('定型文')
  await expect(itemTexts(page)).toHaveText(['お世話になっております'])
})

test('FIFOキュー: コピーした順に1件ずつ貼れる', async ({ page }) => {
  await paste(page, '最初に貼る')
  await paste(page, '次に貼る')
  await paste(page, '最後に貼る')
  const rows = page.locator('.history-item')
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(1).click({ modifiers: ['Control'] })
  await rows.nth(2).click({ modifiers: ['Control'] })
  await page.locator('.history-fifo').first().click()
  await expect(page.locator('.queue-bar')).toContainText('残り3件')
  await expect(page.locator('.queue-bar')).toContainText('最初に貼る')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('最初に貼る')
  await expect(page.locator('.queue-bar')).toContainText('残り2件')
  // 1件戻す
  await page.keyboard.press('Control+Z')
  await expect(page.locator('.queue-bar')).toContainText('残り3件')
  await page.keyboard.press('Enter')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('次に貼る')
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('最後に貼る')
  await expect(page.locator('.queue-bar')).toHaveCount(0)
})

test('行削除と元に戻す: Deleteキーとトーストで回復できる', async ({ page }) => {
  await paste(page, '消す行')
  await paste(page, '残す行')
  await expect(itemTexts(page)).toHaveText(['残す行', '消す行'])
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Delete')
  await expect(itemTexts(page)).toHaveText(['残す行'])
  await expect(page.locator('.history-notice')).toContainText('1件削除しました')
  await page.locator('.notice-undo').click()
  await expect(itemTexts(page)).toHaveText(['残す行', '消す行'])
  // ×ボタンでも消せて、Ctrl+Zでも戻せる
  await page.locator('.history-item').nth(0).locator('.delete-button').click()
  await expect(itemTexts(page)).toHaveText(['消す行'])
  await page.keyboard.press('Control+Z')
  await expect(itemTexts(page)).toHaveText(['残す行', '消す行'])
})

test('設定: キー操作一覧と自動貼り付けの既定切替', async ({ page }) => {
  await paste(page, '複数行のメモ\n二行目です\n三行目です')
  // カーソル行プレビューに二行目が出る
  await expect(page.locator('.item-preview')).toContainText('二行目です')
  await page.locator('.status-settings').click()
  await expect(page.locator('.key-list')).toContainText('Ctrl 2回押し')
  await expect(page.locator('.key-list')).toContainText('Delete')
  const autoPaste = page.getByLabel(/選んだら自動で貼り付ける/)
  await expect(autoPaste).toBeChecked()
  await autoPaste.uncheck()
  await expect(page.locator('.status-hints')).toContainText('Enter コピー')
  await page.reload()
  await expect(page.locator('.status-hints')).toContainText('Enter コピー')
})

test('設定: 呼び出しキーをキャプチャで変更でき、衝突は弾かれて永続化される', async ({ page }) => {
  await page.locator('.status-settings').click()
  await expect(page.locator('[data-hotkey="summon"]')).toHaveText('Ctrl+Shift+V')

  // 内部キー（Ctrl+Shift+X=監視の一時停止）は理由付きで弾かれ、元のまま
  await page.getByRole('button', { name: '呼び出しキーを変更', exact: true }).click()
  await expect(page.locator('[data-hotkey="summon"]')).toContainText('キーを押してください')
  await page.keyboard.press('Control+Shift+X')
  await expect(page.locator('.settings-warning')).toContainText('監視の一時停止')
  await page.keyboard.press('Escape')
  await expect(page.locator('[data-hotkey="summon"]')).toHaveText('Ctrl+Shift+V')

  // 押した組み合わせがそのまま記録される
  await page.getByRole('button', { name: '呼び出しキーを変更', exact: true }).click()
  await page.keyboard.press('Control+Alt+B')
  await expect(page.locator('[data-hotkey="summon"]')).toHaveText('Ctrl+Alt+B')
  await expect(page.locator('.key-list')).toContainText('代替 Ctrl+Alt+B')

  // Ctrl 2回押しの間隔と無効化
  const interval = page.getByLabel(/2回押しとみなす間隔/)
  await interval.focus()
  await page.keyboard.press('ArrowRight')
  await expect(page.locator('.hotkey-interval-value')).toHaveText('450ms')
  await page.getByLabel(/Ctrl 2回押しで呼び出す/).uncheck()
  await expect(interval).toBeDisabled()

  // 再読み込みしても残る
  await page.reload()
  await page.locator('.status-settings').click()
  await expect(page.locator('[data-hotkey="summon"]')).toHaveText('Ctrl+Alt+B')
  await expect(page.getByLabel(/Ctrl 2回押しで呼び出す/)).not.toBeChecked()
  await expect(page.locator('.hotkey-interval-value')).toHaveText('450ms')

  // 既定に戻せる
  await page.getByRole('button', { name: '既定に戻す' }).click()
  await expect(page.locator('[data-hotkey="summon"]')).toHaveText('Ctrl+Shift+V')
  await expect(page.getByLabel(/Ctrl 2回押しで呼び出す/)).toBeChecked()
  await expect(page.locator('.hotkey-interval-value')).toHaveText('400ms')
})

test('設定: FIFO/LIFO開始キーをキャプチャで変更でき、変更後のキーで開始する', async ({ page }) => {
  await page.locator('.status-settings').click()
  await expect(page.locator('[data-hotkey="fifo"]')).toHaveText('Ctrl+Shift+F')
  await expect(page.locator('[data-hotkey="lifo"]')).toHaveText('Ctrl+Shift+L')

  // 他用途（LIFO開始）のキーは理由付きで弾かれ、キャプチャは続く
  await page.getByRole('button', { name: 'FIFO開始キーを変更', exact: true }).click()
  await expect(page.locator('[data-hotkey="fifo"]')).toContainText('キーを押してください')
  await page.keyboard.press('Control+Shift+L')
  await expect(page.locator('.settings-warning')).toContainText('LIFO開始')
  await expect(page.locator('[data-hotkey="fifo"]')).toContainText('キーを押してください')

  // 自分の現在のキーを押すと無変更で閉じる
  await page.keyboard.press('Control+Shift+F')
  await expect(page.locator('[data-hotkey="fifo"]')).toHaveText('Ctrl+Shift+F')

  // FIFO開始を Ctrl+Alt+G、LIFO開始を Ctrl+Alt+H に変更する
  await page.getByRole('button', { name: 'FIFO開始キーを変更', exact: true }).click()
  await page.keyboard.press('Control+Alt+G')
  await expect(page.locator('[data-hotkey="fifo"]')).toHaveText('Ctrl+Alt+G')
  await expect(page.locator('.key-list')).toContainText('Ctrl+Alt+G')
  await page.getByRole('button', { name: 'LIFO開始キーを変更', exact: true }).click()
  await page.keyboard.press('Escape')
  await expect(page.locator('[data-hotkey="lifo"]')).toHaveText('Ctrl+Shift+L')
  await page.getByRole('button', { name: 'LIFO開始キーを変更', exact: true }).click()
  await page.keyboard.press('Control+Alt+H')
  await expect(page.locator('[data-hotkey="lifo"]')).toHaveText('Ctrl+Alt+H')

  // 再読み込みしても残る
  await page.reload()
  await page.locator('.status-settings').click()
  await expect(page.locator('[data-hotkey="fifo"]')).toHaveText('Ctrl+Alt+G')
  await expect(page.locator('[data-hotkey="lifo"]')).toHaveText('Ctrl+Alt+H')

  // 旧キーでは開始せず、新キーで開始する
  await page.locator('.status-settings').click()
  await page.locator('.history-search').click()
  await page.keyboard.press('Control+Shift+F')
  await expect(page.locator('.queue-bar')).toHaveCount(0)
  await page.keyboard.press('Control+Alt+G')
  await expect(page.locator('.queue-bar')).toContainText('FIFO')
  await page.keyboard.press('Escape')
  await expect(page.locator('.queue-bar')).toHaveCount(0)
  await page.keyboard.press('Control+Alt+H')
  await expect(page.locator('.queue-bar')).toContainText('LIFO')
  await page.keyboard.press('Escape')
  await expect(page.locator('.queue-bar')).toHaveCount(0)

  // 既定に戻すとFIFO/LIFO開始キーも既定に戻る
  await page.locator('.status-settings').click()
  await page.getByRole('button', { name: '既定に戻す' }).click()
  await expect(page.locator('[data-hotkey="fifo"]')).toHaveText('Ctrl+Shift+F')
  await expect(page.locator('[data-hotkey="lifo"]')).toHaveText('Ctrl+Shift+L')
})

test('定型文: 追加・編集・削除がエディタでできる', async ({ page }) => {
  // Tabで定型文ビューへ（新しい順 → よく使う順 → 定型文）
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await expect(page.locator('.status-sort')).toHaveText('定型文')
  await expect(page.locator('.empty-state')).toContainText('定型文はまだありません')

  await page.locator('.snippet-add').click()
  await page.getByLabel('定型文のグループ').fill('連絡')
  await page.getByLabel('定型文のメモ').fill('挨拶')
  await page.getByLabel('定型文の本文').fill('お世話になっております。\n久門です。')
  await page.locator('.snippet-save').click()
  await expect(page.locator('.history-notice')).toContainText('定型文に保存しました')
  await expect(page.locator('.group-header')).toHaveText('連絡')
  await expect(itemTexts(page)).toHaveText(['お世話になっております。'])

  // メモで検索して、Enterで本文全体がコピーされる（履歴と同じ操作感）
  await page.locator('.history-search').fill('挨拶')
  await expect(itemTexts(page)).toHaveCount(1)
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('お世話になっております。\n久門です。')
  await page.keyboard.press('Escape')

  // ✎で本文を編集
  await page.locator('.history-item').first().hover()
  await page.locator('.edit-button').first().click()
  await page.getByLabel('定型文の本文').fill('お世話になっております。\n久門隼也です。')
  await page.locator('.snippet-save').click()
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('お世話になっております。\n久門隼也です。')

  // エディタから削除して、元に戻す
  await page.locator('.history-item').first().hover()
  await page.locator('.edit-button').first().click()
  await page.locator('.snippet-delete').click()
  await expect(itemTexts(page)).toHaveCount(0)
  await page.locator('.notice-undo').click()
  await expect(itemTexts(page)).toHaveText(['お世話になっております。'])
})

test('定型文CSV: Shift_JIS取り込みと書き出し', async ({ page }) => {
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await expect(page.locator('.status-sort')).toHaveText('定型文')

  // 「グループ,メモ,本文\n連絡,挨拶,こんにちは\n住所,,東京都\n」のShift_JIS
  const sjisCsv = Buffer.from(
    '834f838b815b83762c838183822c967b95b60a' +
      '9841978d2c88a58e412c82b182f182c982bf82cd0a' +
      '8f5a8f8a2c2c938c8b9e93730a',
    'hex',
  )
  await page.locator('input[accept=".csv,text/csv"]').setInputFiles({
    name: 'templates.csv',
    mimeType: 'text/csv',
    buffer: sjisCsv,
  })
  await expect(page.locator('.history-notice')).toContainText('追加2件')
  await expect(page.locator('.group-header')).toHaveText(['住所', '連絡'])
  await expect(itemTexts(page)).toHaveText(['東京都', 'こんにちは'])

  // 書き出しはBOM付きUTF-8で、読み戻せる形
  const downloadPromise = page.waitForEvent('download')
  await page.getByRole('button', { name: 'CSV書き出し' }).click()
  const download = await downloadPromise
  const path = await download.path()
  const { readFileSync } = await import('node:fs')
  const csv = readFileSync(path!, 'utf-8')
  expect(csv).toContain('グループ,メモ,本文')
  expect(csv).toContain('連絡,挨拶,こんにちは')
  expect(csv).toContain('住所,,東京都')
})

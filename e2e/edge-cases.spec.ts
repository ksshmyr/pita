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

/** コピーが起きていないことを確かめるための番兵をクリップボードへ置く。 */
async function setClipboardSentinel(page: Page) {
  await page.evaluate(() => navigator.clipboard.writeText('番兵テキスト'))
}

function itemTexts(page: Page) {
  return page.locator('.history-item .item-text')
}

interface SeedItem {
  text: string
  pinned?: boolean
  group?: string
  note?: string
  useCount?: number
}

/** localStorageへ履歴を直接仕込んでリロードする（先頭が最新）。 */
async function seedHistory(page: Page, seed: (string | SeedItem)[]) {
  const now = Date.now()
  const items = seed.map((entry, index) => {
    const item: SeedItem = typeof entry === 'string' ? { text: entry } : entry
    return {
      id: `seed-${index}`,
      text: item.text,
      copiedAt: now - index * 60_000,
      useCount: item.useCount ?? 1,
      pinned: item.pinned ?? false,
      group: item.group,
      note: item.note,
    }
  })
  await page.evaluate(
    (value) => localStorage.setItem('pita-history', value),
    JSON.stringify(items),
  )
  await page.reload()
  await expect(page.locator('.history-search')).toBeFocused()
}

test.beforeEach(async ({ page }) => {
  await page.goto('/')
  await page.evaluate(() => localStorage.clear())
  await page.reload()
  await expect(page.locator('.history-search')).toBeFocused()
})

test('大量データ: 120件でも表示は25件までで、奥の項目も検索できる', async ({ page }) => {
  const seed = Array.from({ length: 120 }, (_, i) => {
    const n = String(120 - i).padStart(3, '0')
    return `項目${n} 共通メモ`
  })
  await seedHistory(page, seed)

  await expect(page.locator('.search-count')).toHaveText('25/120件')
  await expect(itemTexts(page)).toHaveCount(25)
  await expect(itemTexts(page).first()).toHaveText('項目120 共通メモ')
  await expect(itemTexts(page).last()).toHaveText('項目096 共通メモ')

  // ↓を押し続けても表示25件の末尾で止まる
  for (let i = 0; i < 30; i++) await page.keyboard.press('ArrowDown')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('項目096 共通メモ')

  // 表示範囲の外（下位）にある項目も検索で引ける
  await page.locator('.history-search').fill('項目007')
  await expect(page.locator('.search-count')).toHaveText('1件')
  await expect(itemTexts(page)).toHaveText(['項目007 共通メモ'])

  // 全件に当たる検索でも表示は25件まで
  await page.locator('.history-search').fill('共通メモ')
  await expect(page.locator('.search-count')).toHaveText('25/120件')
  await expect(itemTexts(page)).toHaveCount(25)

  // 部分一致の件数も正しい（項目010〜項目019）
  await page.locator('.history-search').fill('項目01')
  await expect(page.locator('.search-count')).toHaveText('10件')
  await expect(itemTexts(page)).toHaveCount(10)
})

test('キーボードの端: 先頭で↑・末尾で↓しても循環せず、範囲外のAltキーも無害', async ({ page }) => {
  await paste(page, '一番目')
  await paste(page, '二番目')
  await paste(page, '三番目')
  // 新しい順: 三番目, 二番目, 一番目
  await page.keyboard.press('ArrowUp')
  await page.keyboard.press('ArrowUp')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('三番目')
  for (let i = 0; i < 5; i++) await page.keyboard.press('ArrowDown')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('一番目')
  await page.keyboard.press('ArrowDown')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('一番目')

  // 存在しない行のAlt+数字では何もコピーされない
  await setClipboardSentinel(page)
  await page.keyboard.press('Alt+9')
  await expect.poll(() => clipboardText(page)).toBe('番兵テキスト')
  await expect(itemTexts(page)).toHaveText(['三番目', '二番目', '一番目'])

  // 範囲内のAlt+数字はその行をコピーする
  await page.keyboard.press('Alt+2')
  await expect.poll(() => clipboardText(page)).toBe('二番目')
})

test('空リスト: Enter/Esc/Delete/↑↓が無害で、その後の追加もEnterでコピーできる', async ({ page }) => {
  await setClipboardSentinel(page)
  await page.keyboard.press('Enter')
  await page.keyboard.press('Delete')
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('ArrowUp')
  await page.keyboard.press('Escape')
  await expect(page.locator('.empty-state')).toContainText('コピーすると、ここに溜まります。')
  await expect(page.locator('.search-count')).toHaveText('0件')
  await expect.poll(() => clipboardText(page)).toBe('番兵テキスト')

  // 空リストで↑↓したあとに追加された行にもカーソルが乗り、Enterでコピーできる
  await paste(page, '空のあとに追加')
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('空のあとに追加')
  await setClipboardSentinel(page)
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('空のあとに追加')
})

test('検索0件から×クリアで復帰し、日本語のAND検索が効く', async ({ page }) => {
  await paste(page, '大阪の会議メモ')
  await paste(page, '東京の買い物メモ')
  await paste(page, '東京の会議メモ')

  await page.locator('.history-search').fill('東京 会議')
  await expect(itemTexts(page)).toHaveText(['東京の会議メモ'])

  await page.locator('.history-search').fill('存在しない日本語')
  await expect(page.locator('.search-count')).toHaveText('0件')
  await expect(page.locator('.empty-state')).toContainText('「存在しない日本語」に当たるものはありません')
  await expect(itemTexts(page)).toHaveCount(0)

  await page.locator('.search-clear').click()
  await expect(page.locator('.history-search')).toHaveValue('')
  await expect(page.locator('.history-search')).toBeFocused()
  await expect(itemTexts(page)).toHaveCount(3)
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('東京の会議メモ')
})

test('設定の永続化: 並び替え・自動貼り付け既定・表示位置がリロード後も保持される', async ({ page }) => {
  await page.keyboard.press('Tab') // 新しい順 → よく使う順
  await expect(page.locator('.status-sort')).toHaveText('よく使う順')

  await page.locator('.status-settings').click()
  const autoPaste = page.getByLabel(/選んだら自動で貼り付ける/)
  await expect(autoPaste).toBeChecked()
  await autoPaste.uncheck()
  await page.getByLabel('画面中央').check()
  await expect(page.locator('.status-hints')).toContainText('Enter コピー')

  await page.reload()
  await expect(page.locator('.status-sort')).toHaveText('よく使う順')
  await expect(page.locator('.status-hints')).toContainText('Enter コピー')
  await page.locator('.status-settings').click()
  await expect(page.getByLabel(/選んだら自動で貼り付ける/)).not.toBeChecked()
  await expect(page.getByLabel('画面中央')).toBeChecked()
  await expect(page.getByLabel('カーソル近く')).not.toBeChecked()
})

test('除外パターンの永続化と、不正な正規表現の警告', async ({ page }) => {
  await page.locator('.status-settings').click()
  // 既定は平文モード（そのままの文字で除外）
  await page.getByLabel(/除外する文字列/).fill('社外秘')

  await page.reload()
  await page.locator('.status-settings').click()
  await expect(page.getByLabel(/除外する文字列/)).toHaveValue('社外秘')
  await page.keyboard.press('Escape') // 設定を閉じる
  await expect(page.locator('.settings-panel')).toHaveCount(0)

  await paste(page, '社外秘の資料')
  await expect(itemTexts(page)).toHaveCount(0)
  await expect(page.locator('.history-notice')).toContainText('除外ルール')
  await paste(page, '公開資料')
  await expect(itemTexts(page)).toHaveText(['公開資料'])

  // 正規表現モードでは壊れた正規表現が警告され、通常の記録は止まらない
  await page.locator('.status-settings').click()
  await page.getByLabel(/そのままの文字で除外する/).uncheck()
  await page.getByLabel(/除外パターン/).fill('[未閉じ')
  await expect(page.locator('.settings-warning')).toContainText('正規表現として読めない行があります')
  await page.locator('.status-settings').click()
  await paste(page, '通常メモ')
  await expect(itemTexts(page)).toHaveText(['通常メモ', '公開資料'])
})

test('設定の入力欄ではDelete/Enter/↑↓/Alt+数字が履歴操作にならない', async ({ page }) => {
  await paste(page, '守りたい一行目')
  await paste(page, '守りたい二行目')
  await setClipboardSentinel(page)

  await page.locator('.status-settings').click()
  const patterns = page.getByLabel(/除外する文字列/)
  await patterns.fill('abc\ndef')
  await patterns.press('Control+Home')
  await patterns.press('Delete') // 文字の削除であって、行の削除ではない
  await expect(patterns).toHaveValue('bc\ndef')
  await patterns.press('ArrowDown')
  await patterns.press('Enter') // 改行の入力であって、コピーではない
  await patterns.press('Alt+1')
  await expect(itemTexts(page)).toHaveCount(2)
  await expect.poll(() => clipboardText(page)).toBe('番兵テキスト')

  const passphrase = page.getByLabel(/バックアップのパスフレーズ/)
  await passphrase.fill('ひみつ')
  await passphrase.press('Home')
  await passphrase.press('Delete')
  await expect(passphrase).toHaveValue('みつ')
  await passphrase.press('Enter')
  await expect(itemTexts(page)).toHaveCount(2)
  await expect.poll(() => clipboardText(page)).toBe('番兵テキスト')
})

test('行削除→元に戻す→再削除を繰り返せて、全削除後のundoは最後の1件だけ戻る', async ({ page }) => {
  await paste(page, '甲の行')
  await paste(page, '乙の行')
  await paste(page, '丙の行')
  // 新しい順: 丙, 乙, 甲
  await page.keyboard.press('ArrowDown') // 乙
  await page.keyboard.press('Delete')
  await expect(itemTexts(page)).toHaveText(['丙の行', '甲の行'])
  await page.locator('.notice-undo').click()
  await expect(itemTexts(page)).toHaveText(['丙の行', '乙の行', '甲の行'])

  // 戻した行をもう一度Deleteで消し、Ctrl+Zで戻す
  await expect(page.locator('.history-item.cursor .item-text')).toHaveText('乙の行')
  await page.keyboard.press('Delete')
  await expect(itemTexts(page)).toHaveText(['丙の行', '甲の行'])
  await page.keyboard.press('Control+Z')
  await expect(itemTexts(page)).toHaveText(['丙の行', '乙の行', '甲の行'])

  // ×ボタンで消して戻す
  await page.locator('.history-item').nth(0).hover()
  await page.locator('.history-item').nth(0).locator('.delete-button').click()
  await expect(itemTexts(page)).toHaveText(['乙の行', '甲の行'])
  await page.locator('.notice-undo').click()
  await expect(itemTexts(page)).toHaveText(['丙の行', '乙の行', '甲の行'])

  // 全部消すと空状態になり、undoで戻るのは最後に消した1件だけ
  await page.locator('.history-search').click()
  await page.keyboard.press('Delete')
  await page.keyboard.press('Delete')
  await page.keyboard.press('Delete')
  await expect(itemTexts(page)).toHaveCount(0)
  await expect(page.locator('.empty-state')).toContainText('コピーすると、ここに溜まります。')
  await page.locator('.notice-undo').click()
  await expect(itemTexts(page)).toHaveText(['甲の行'])
})

test('定型文: 複数追加してメモ・グループで日本語検索しEnterコピー、空本文は保存できない', async ({ page }) => {
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await expect(page.locator('.status-sort')).toHaveText('定型文')

  await page.locator('.snippet-add').click()
  await page.getByLabel('定型文のグループ').fill('連絡')
  await page.getByLabel('定型文のメモ').fill('会議案内')
  await page.getByLabel('定型文の本文').fill('来週の会議は火曜10時からです。')
  await page.locator('.snippet-save').click()
  await expect(itemTexts(page)).toHaveCount(1)

  await page.locator('.snippet-add').click()
  await page.getByLabel('定型文のグループ').fill('住所')
  await page.getByLabel('定型文のメモ').fill('自宅')
  await page.getByLabel('定型文の本文').fill('東京都千代田区1-1-1')
  await page.locator('.snippet-save').click()
  await expect(itemTexts(page)).toHaveCount(2)
  await expect(page.locator('.group-header')).toHaveCount(2)

  // メモで検索してEnterコピー
  await page.locator('.history-search').fill('会議案内')
  await expect(itemTexts(page)).toHaveText(['来週の会議は火曜10時からです。'])
  await setClipboardSentinel(page)
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe('来週の会議は火曜10時からです。')

  // グループ名で検索
  await page.locator('.history-search').fill('住所')
  await expect(itemTexts(page)).toHaveText(['東京都千代田区1-1-1'])
  await page.keyboard.press('Escape')
  await expect(itemTexts(page)).toHaveCount(2)

  // 本文が空のままでは保存できず、エディタは開いたまま
  await page.locator('.snippet-add').click()
  await page.getByLabel('定型文のグループ').fill('連絡')
  await page.locator('.snippet-save').click()
  await expect(page.locator('.history-notice')).toContainText('本文を入力してください')
  await expect(page.locator('.snippet-editor')).toHaveCount(1)
  // 未保存の変更があるため、1回目の「やめる」では破棄されず警告が出る
  await page.locator('.snippet-cancel').click()
  await expect(page.locator('.snippet-editor')).toHaveCount(1)
  await page.locator('.snippet-cancel').click()
  await expect(page.locator('.snippet-editor')).toHaveCount(0)
  await expect(itemTexts(page)).toHaveCount(2)
})

test('定型文CSV: 空・ヘッダのみ・本文なし行の混在でも壊れず既存が残る', async ({ page }) => {
  await seedHistory(page, [
    { text: '既存の定型文', pinned: true, group: '連絡', note: '既存' },
  ])
  await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await expect(page.locator('.status-sort')).toHaveText('定型文')
  await expect(itemTexts(page)).toHaveText(['既存の定型文'])

  const csvInput = page.locator('input[accept=".csv,text/csv"]')

  // 空ファイル
  await csvInput.setInputFiles({ name: 'empty.csv', mimeType: 'text/csv', buffer: Buffer.from('') })
  await expect(page.locator('.history-notice')).toContainText('取り込める定型文がありませんでした')
  await expect(itemTexts(page)).toHaveText(['既存の定型文'])

  // ヘッダだけ
  await csvInput.setInputFiles({
    name: 'header.csv',
    mimeType: 'text/csv',
    buffer: Buffer.from('グループ,メモ,本文\n', 'utf-8'),
  })
  await expect(page.locator('.history-notice')).toContainText('取り込める定型文がありませんでした')
  await expect(itemTexts(page)).toHaveText(['既存の定型文'])

  // 本文なし行と有効行の混在: 有効行だけ取り込まれ、飛ばした件数が知らされる
  await csvInput.setInputFiles({
    name: 'mixed.csv',
    mimeType: 'text/csv',
    buffer: Buffer.from('グループ,メモ,本文\n連絡,挨拶,\n住所,,大阪府大阪市\n,,\n', 'utf-8'),
  })
  await expect(page.locator('.history-notice')).toContainText('追加1件')
  await expect(page.locator('.history-notice')).toContainText('本文なし1件を飛ばしました')
  await expect(itemTexts(page)).toHaveCount(2)
  await expect(itemTexts(page)).toContainText(['既存の定型文'])
  await expect(page.locator('.history-item', { hasText: '大阪府大阪市' })).toHaveCount(1)
})

test('一時停止はリロード後も保持され、解除後は記録が再開する', async ({ page }) => {
  await page.keyboard.press('Control+Shift+X')
  await expect(page.locator('.status-watch')).toHaveText('監視停止中')

  await page.reload()
  await expect(page.locator('.status-watch')).toHaveText('監視停止中')
  await paste(page, '停止中に貼ったメモ')
  await expect(itemTexts(page)).toHaveCount(0)
  await expect(page.locator('.history-notice')).toContainText('一時停止中')

  // 設定のチェックを外して解除する
  await page.locator('.status-settings').click()
  await page.getByLabel(/監視を一時停止する/).uncheck()
  await page.locator('.status-settings').click()
  await expect(page.locator('.status-watch')).not.toHaveText('監視停止中')

  await paste(page, '再開後に貼ったメモ')
  await expect(itemTexts(page)).toHaveText(['再開後に貼ったメモ'])

  // 履歴と解除状態はリロード後も残る
  await page.waitForTimeout(400) // 保存のデバウンス(250ms)を待つ
  await page.reload()
  await expect(itemTexts(page)).toHaveText(['再開後に貼ったメモ'])
  await expect(page.locator('.status-watch')).not.toHaveText('監視停止中')
})

test('まとめ選択: 全選択相当→1件解除→Escで全解除→再び全選択してまとめコピー', async ({ page }) => {
  await paste(page, '甲')
  await paste(page, '乙')
  await paste(page, '丙')
  await paste(page, '丁')
  // 新しい順: 丁, 丙, 乙, 甲
  const rows = page.locator('.history-item')
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(3).click({ modifiers: ['Shift'] })
  await expect(page.locator('.history-item.selected')).toHaveCount(4)
  await expect(page.locator('.history-join')).toHaveText('4件をまとめて貼る')

  // Ctrl+クリックで1件だけ解除
  await rows.nth(1).click({ modifiers: ['Control'] })
  await expect(page.locator('.history-item.selected')).toHaveCount(3)
  await expect(page.locator('.history-join')).toHaveText('3件をまとめて貼る')

  // Escで選択を全解除
  await page.locator('.history-search').click()
  await page.keyboard.press('Escape')
  await expect(page.locator('.history-item.selected')).toHaveCount(0)
  await expect(page.locator('.join-actions')).toHaveCount(0)

  // もう一度全選択してまとめコピー（コピーした順＝古い順に連結）
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(3).click({ modifiers: ['Shift'] })
  await expect(page.locator('.history-item.selected')).toHaveCount(4)
  await page.locator('.history-join').click()
  await expect.poll(() => clipboardText(page)).toBe('甲\n乙\n丙\n丁')
  await expect(page.locator('.history-item.selected')).toHaveCount(0)
})

test('Shift+クリック単独（アンカーなし）はコピーせず、その行を選択する', async ({ page }) => {
  await paste(page, '甲のメモ')
  await paste(page, '乙のメモ')
  await paste(page, '丙のメモ')
  await setClipboardSentinel(page)

  await page.locator('.history-item').nth(2).click({ modifiers: ['Shift'] })
  await expect(page.locator('.history-item.selected')).toHaveCount(1)
  await expect(page.locator('.history-item.selected .item-text')).toHaveText('甲のメモ')
  await expect(page.locator('.history-join')).toHaveText('1件をまとめて貼る')
  // コピーも並び替えも起きていない
  await expect.poll(() => clipboardText(page)).toBe('番兵テキスト')
  await expect(itemTexts(page)).toHaveText(['丙のメモ', '乙のメモ', '甲のメモ'])
})

test('検索で絞ったあとのShift+クリックが、絞る前のアンカーで範囲選択しない', async ({ page }) => {
  await paste(page, '共通あ')
  await paste(page, '共通い')
  await paste(page, '別う')
  // 新しい順: 別う, 共通い, 共通あ
  await page.locator('.history-item').nth(2).click({ modifiers: ['Control'] }) // 共通あ、アンカー=2
  await expect(page.locator('.history-item.selected')).toHaveCount(1)

  await page.locator('.history-search').fill('共通')
  await expect(itemTexts(page)).toHaveText(['共通い', '共通あ'])
  // 選択済みの行をShift+クリックしたら、その行の選択解除だけが起きる
  // （古いアンカー2からの範囲選択で共通いまで選ばれてはいけない）
  await page.locator('.history-item').nth(1).click({ modifiers: ['Shift'] })
  await expect(page.locator('.history-item.selected')).toHaveCount(0)
  await expect(page.locator('.join-actions')).toHaveCount(0)
})

test('重複貼り付けは1件にまとまって先頭へ移り、空白だけの貼り付けは記録されない', async ({ page }) => {
  await paste(page, '同じメモ')
  await paste(page, '別のメモ')
  await paste(page, '同じメモ')
  await expect(page.locator('.search-count')).toHaveText('2件')
  await expect(itemTexts(page)).toHaveText(['同じメモ', '別のメモ'])
  await expect(page.locator('.history-item').first()).toContainText('×2')

  await paste(page, '   ')
  await expect(page.locator('.search-count')).toHaveText('2件')
  await expect(itemTexts(page)).toHaveText(['同じメモ', '別のメモ'])
  await expect(page.locator('.history-notice')).toContainText('空白だけ')
})

test('壊れたlocalStorage履歴でも起動でき、貼り付けで復旧する', async ({ page }) => {
  await page.evaluate(() => localStorage.setItem('pita-history', '{壊れたJSON'))
  await page.reload()
  await expect(page.locator('.history-notice')).toContainText('保存済み履歴を読めませんでした')
  await expect(page.locator('.empty-state')).toContainText('コピーすると、ここに溜まります。')

  await paste(page, '復旧メモ')
  await expect(itemTexts(page)).toHaveText(['復旧メモ'])
  await page.waitForTimeout(400)
  await page.reload()
  await expect(itemTexts(page)).toHaveText(['復旧メモ'])

  // 配列でないJSONでも落ちない
  await page.evaluate(() => localStorage.setItem('pita-history', '{"foo":1}'))
  await page.reload()
  await expect(page.locator('.search-count')).toHaveText('0件')
  await paste(page, 'もう一度復旧')
  await expect(itemTexts(page)).toHaveText(['もう一度復旧'])
})

test('壊れたバックアップファイルを取り込んでも既存の履歴が残る', async ({ page }) => {
  await paste(page, '守りたいメモ')
  await page.locator('.status-settings').click()
  const backupInput = page.locator('input[accept="application/json,.json"]')

  await backupInput.setInputFiles({
    name: 'broken.json',
    mimeType: 'application/json',
    buffer: Buffer.from('これはJSONではない', 'utf-8'),
  })
  await expect(page.locator('.history-notice')).toBeVisible()
  await expect(page.locator('.history-notice')).not.toContainText('読み込みました')
  await expect(itemTexts(page)).toHaveText(['守りたいメモ'])

  await backupInput.setInputFiles({
    name: 'other.json',
    mimeType: 'application/json',
    buffer: Buffer.from('{"app":"other","kind":"backup","items":[]}', 'utf-8'),
  })
  await expect(page.locator('.history-notice')).toContainText('pitaのバックアップファイルではありません')
  await expect(itemTexts(page)).toHaveText(['守りたいメモ'])
})

test('長文・複数行・絵文字でも全文がEnterでコピーされる', async ({ page }) => {
  const longText = `先頭行🎉\n${'あ'.repeat(10_000)}\n末尾行`
  await paste(page, longText)
  await expect(itemTexts(page)).toHaveText(['先頭行🎉'])
  await expect(page.locator('.history-item').first()).toContainText('3行')

  await setClipboardSentinel(page)
  await page.keyboard.press('Enter')
  await expect.poll(() => clipboardText(page)).toBe(longText)
})

test('選択中の行を消すと選択数が減り、検索中のDeleteは検索文字の編集になる', async ({ page }) => {
  await paste(page, '甲メモ')
  await paste(page, '乙メモ')
  await paste(page, '丙メモ')
  // 新しい順: 丙メモ, 乙メモ, 甲メモ
  const rows = page.locator('.history-item')
  await rows.nth(0).click({ modifiers: ['Control'] })
  await rows.nth(1).click({ modifiers: ['Control'] })
  await expect(page.locator('.history-join')).toHaveText('2件をまとめて貼る')

  // 選択中の行を×で消すと、まとめコピーの件数からも外れる
  await rows.nth(0).hover()
  await rows.nth(0).locator('.delete-button').click()
  await expect(itemTexts(page)).toHaveText(['乙メモ', '甲メモ'])
  await expect(page.locator('.history-join')).toHaveText('1件をまとめて貼る')
  await page.keyboard.press('Escape')
  await expect(page.locator('.join-actions')).toHaveCount(0)

  // 検索中はDeleteで行が消えず、検索文字の削除として働く
  await page.locator('.history-search').fill('乙メモ')
  await expect(itemTexts(page)).toHaveText(['乙メモ'])
  await page.keyboard.press('Delete') // キャレット末尾では何も消えない
  await expect(page.locator('.history-search')).toHaveValue('乙メモ')
  await expect(itemTexts(page)).toHaveText(['乙メモ'])
  await page.keyboard.press('Home')
  await page.keyboard.press('Delete') // 「乙」が消えて「メモ」検索になる
  await expect(page.locator('.history-search')).toHaveValue('メモ')
  await expect(itemTexts(page)).toHaveText(['乙メモ', '甲メモ'])
})

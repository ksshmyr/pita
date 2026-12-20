// pita の速度計測（Web版で計測可能な範囲）。
// 使い方: node --expose-gc scripts/measure-performance.mjs
// 決定論的な履歴10,000件（docs/storage-measurement.md の「標準」分布に近い
// カテゴリ構成）を作り、実物の src/lib/history.ts を直接 import して測る。
// Windows実機の起動・呼び出し・DPAPI・ファイル書き込みはここでは測れない
// （docs/performance.md に未検証として明記）。
import {
  addToHistory,
  searchHistory,
  sortHistory,
} from '../src/lib/history.ts'

// --- 決定論的乱数（mulberry32） ---
function rng(seed) {
  let a = seed >>> 0
  return () => {
    a |= 0
    a = (a + 0x6d2b79f5) | 0
    let t = Math.imul(a ^ (a >>> 15), 1 | a)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}
const rand = rng(20261220)
const pick = (arr) => arr[Math.floor(rand() * arr.length)]

const JP =
  '会議の資料を確認してください。明日の午前中までに共有をお願いします。' +
  '在庫の棚卸し結果と発注リストを添付しました。ご確認のほどよろしくお願いいたします。'
const EN =
  'The quick brown fox jumps over the lazy dog. Please review the attached document and reply by Friday. '
const CODE =
  'const result = items.filter((item) => item.pinned).map((item) => item.text)\n' +
  'if (result.length > 0) { console.log(result.join("\\n")) }\n'

function makeText(category, i) {
  switch (category) {
    case 'short':
      return pick(['住所', '電話番号', '会議室A', 'パスワード以外', 'TODO', 'メモ']) + i
    case 'url':
      return `https://example.com/articles/${i}?utm_source=newsletter&page=${i % 50}`
    case 'sentence':
      return (JP + EN).slice(0, 90 + Math.floor(rand() * 80)) + ` (${i})`
    case 'code':
      return CODE.repeat(3 + Math.floor(rand() * 4)) + `// case ${i}`
    case 'long':
      return (JP + EN).repeat(6 + Math.floor(rand() * 6)) + ` (${i})`
    case 'huge':
      return (JP + EN + CODE).repeat(40) + ` (${i})`
    default:
      return `item-${i}`
  }
}

// storage-measurement.md「標準」分布に近い構成（合計10,000件）
const PLAN = [
  ['short', 3518],
  ['url', 1486],
  ['sentence', 2527],
  ['code', 1268],
  ['long', 595],
  ['huge', 74],
  ['short', 532],
]

function makeItems() {
  const items = []
  let i = 0
  for (const [category, count] of PLAN) {
    for (let n = 0; n < count; n += 1) {
      i += 1
      items.push({
        id: `${1700000000000 + i}-${i}`,
        text: makeText(category, i),
        copiedAt: 1700000000000 + i * 60000,
        useCount: 1 + Math.floor(rand() * rand() * 50),
        ...(i % 100 === 0
          ? { pinned: true, group: `グループ${i % 7}`, note: `定型メモ${i}` }
          : {}),
      })
    }
  }
  // 新しい順（実アプリの並び）
  return items.reverse()
}

const items = makeItems()
const totalChars = items.reduce((sum, item) => sum + item.text.length, 0)

// --- 計測ヘルパー ---
function bench(name, fn, iterations = 50) {
  // ウォームアップ
  for (let i = 0; i < 5; i += 1) fn()
  const times = []
  for (let i = 0; i < iterations; i += 1) {
    const start = performance.now()
    fn()
    times.push(performance.now() - start)
  }
  times.sort((a, b) => a - b)
  const median = times[Math.floor(times.length / 2)]
  const p95 = times[Math.min(times.length - 1, Math.floor(times.length * 0.95))]
  console.log(
    `${name.padEnd(44)} median ${median.toFixed(2).padStart(8)} ms  p95 ${p95.toFixed(2).padStart(8)} ms  min ${times[0].toFixed(2)} ms`,
  )
  return median
}

console.log(
  `items=${items.length} totalTextChars=${totalChars} avgChars=${(totalChars / items.length).toFixed(0)} pinned=${items.filter((i) => i.pinned).length}`,
)
console.log('--- 検索（10,000件、1キー入力あたり） ---')
bench('search "会議"（よく当たる）', () => searchHistory(items, '会議'))
bench('search "example.com"（URL）', () => searchHistory(items, 'example.com'))
bench('search "会議 資料"（AND）', () => searchHistory(items, '会議 資料'))
bench('search "zzzqqq"（0件）', () => searchHistory(items, 'zzzqqq'))
bench('search "定型メモ"（メモ対象）', () => searchHistory(items, '定型メモ'))
bench('search ""（空クエリ）', () => searchHistory(items, ''))

console.log('--- 並び替え（10,000件） ---')
bench('sort recent', () => sortHistory(items, 'recent'))
bench('sort frequent', () => sortHistory(items, 'frequent'))
bench('sort snippets', () => sortHistory(items, 'snippets'))
bench('search+sort frequent（現行の毎キー処理）', () =>
  sortHistory(searchHistory(items, '会議'), 'frequent'),
)

console.log('--- 履歴追加（10,000件に対して1件） ---')
bench('add 新規テキスト', () => addToHistory(items, '新しいコピー内容です'))
const oldest = items[items.length - 1].text
bench('add 既存（最古・重複移動）', () => addToHistory(items, oldest))

console.log('--- 保存・読込（JSON化。DPAPI/ファイルI/Oは除く） ---')
let json = ''
bench(
  'JSON.stringify 全体',
  () => {
    json = JSON.stringify(items)
  },
  20,
)
console.log(`  JSON bytes=${new TextEncoder().encode(json).length}`)
bench('JSON.parse 全体', () => JSON.parse(json), 20)
bench(
  'TextEncoder.encode（保存前バイト化）',
  () => new TextEncoder().encode(json),
  20,
)

// 保存時の容量ガードは項目ごとにJSON化＋UTF-8化してサイズを測る。
// storage.ts は拡張子なしimportのためNodeから直接読めないので、
// 同じ操作をここで再現する（キャッシュ導入後は初回のみこのコスト）。
bench(
  '容量ガード相当（全件JSON化+UTF-8化、キャッシュ前）',
  () => {
    let total = 0
    for (const item of items) {
      total += new TextEncoder().encode(JSON.stringify(item)).length + 1
      total += new TextEncoder().encode(item.text).length
    }
    return total
  },
  10,
)

console.log('--- メモリ ---')
if (global.gc) global.gc()
const before = process.memoryUsage().heapUsed
const parsed = JSON.parse(json)
if (global.gc) global.gc()
const after = process.memoryUsage().heapUsed
console.log(
  `  10,000件保持のヒープ増分 約${((after - before) / 1024 / 1024).toFixed(1)} MiB（parsed ${parsed.length}件、JSON文字列自体は除く近似）`,
)

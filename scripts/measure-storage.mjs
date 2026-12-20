#!/usr/bin/env node
/**
 * pita 履歴保存容量の計測（docs/storage-measurement.md の根拠）。
 *
 * 現在の保存形式（src/lib/storage.ts / history.ts / clipboard.ts）を再現する:
 *   HistoryItem[] を JSON.stringify
 *   → Windows版は DPAPI (CryptProtectData) で全体を暗号化
 *   → base64 化して {"v":2,"enc":"dpapi","data":"..."} を
 *     localStorage キー "pita-history" に保存
 * 画像は canvas.toDataURL('image/png') の data URL が JSON 内に入るため、
 * PNG バイト列は data URL の base64（4/3倍）と外側の base64（4/3倍）で
 * 二重に膨らむ（約1.78倍）。
 *
 * テキストは現実的な長さ分布で決定論的（固定シード）に生成し、
 * 画像は実際に PNG をエンコードしてバイト数を測る。
 * DPAPI 暗号文は平文長 + 固定オーバーヘッドとして扱う（下記 DPAPI_OVERHEAD）。
 *
 * 使い方: node scripts/measure-storage.mjs [--json]
 */

import { deflateSync } from 'node:zlib'

// ---------------------------------------------------------------- 定数

/** history.ts の上限 */
const MAX_HISTORY = 10000
const MAX_IMAGES = 20

/**
 * localStorage 上限。MDN / Microsoft Edge ドキュメントは「約5MiB/origin」。
 * Chromium 実測ではキー+値の合計 5,242,880 UTF-16 コードユニット（文字数）。
 * 本アプリの保存値は base64 の ASCII なので「文字数 = バイト数」で比較できる。
 */
const QUOTA_CHARS = 5 * 1024 * 1024 // 5,242,880

/**
 * DPAPI (CryptProtectData) 暗号文の平文に対する増加分。
 * ヘッダ・IV・MAC 等の固定長で、実測例では数百バイト程度。
 * ここでは保守的に 512 バイトと置く（全体が MB 単位のため判断に影響しない）。
 */
const DPAPI_OVERHEAD_BYTES = 512

/** 履歴以外の localStorage キー（設定類）の概算。除外パターン等を含む余裕分。 */
const OTHER_KEYS_CHARS = 4096

const HISTORY_KEY = 'pita-history'

// ---------------------------------------------------------------- 乱数（決定論的）

function mulberry32(seed) {
  let a = seed >>> 0
  return () => {
    a |= 0
    a = (a + 0x6d2b79f5) | 0
    let t = Math.imul(a ^ (a >>> 15), 1 | a)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

const rand = mulberry32(20261220)
const pick = (arr) => arr[Math.floor(rand() * arr.length)]
const intBetween = (min, max) => min + Math.floor(rand() * (max - min + 1))

/** 対数一様分布で長さを引く（短い側に寄る現実的な分布にする） */
function logUniform(min, max) {
  return Math.round(Math.exp(Math.log(min) + rand() * (Math.log(max) - Math.log(min))))
}

// ---------------------------------------------------------------- テキスト生成

const JP_WORDS = [
  '会議', '資料', '確認', 'お願いします', 'ありがとうございます', '在庫', '部品', '棚卸し',
  '見積書', '納期', '発注', '請求書', '住所', '電話番号', 'メールアドレス', 'パスワード',
  '明石市', '保育園', '迎え', '買い物', '牛乳', '卵', '洗剤', '予約', '変更', 'キャンセル',
  '添付ファイル', 'ご確認ください', 'よろしくお願いいたします', '承知しました', '対応します',
]
const EN_WORDS = [
  'function', 'const', 'return', 'import', 'export', 'history', 'clipboard', 'storage',
  'undefined', 'localhost', 'build', 'deploy', 'error', 'warning', 'config', 'settings',
]

function jpText(chars) {
  let s = ''
  while (s.length < chars) s += pick(JP_WORDS)
  return s.slice(0, chars)
}

function sentence(chars) {
  let s = ''
  while (s.length < chars) s += `${jpText(intBetween(8, 24))}。`
  return s.slice(0, chars)
}

function urlText() {
  const host = pick(['github.com', 'example.co.jp', 'docs.google.com', 'qiita.com', 'zenn.dev'])
  const path = Array.from({ length: intBetween(2, 5) }, () => pick(EN_WORDS)).join('/')
  const query = rand() < 0.5 ? `?q=${pick(EN_WORDS)}&page=${intBetween(1, 99)}&ref=share` : ''
  return `https://${host}/${path}${query}`
}

function codeText(chars) {
  const lines = []
  let total = 0
  while (total < chars) {
    const line = pick([
      `  const ${pick(EN_WORDS)} = await fetch("${urlText()}");`,
      `  if (${pick(EN_WORDS)} !== undefined) { return ${pick(EN_WORDS)}; }`,
      `  // ${jpText(intBetween(6, 20))}`,
      `  console.log("${pick(EN_WORDS)}", ${pick(EN_WORDS)});`,
      `}`,
      ``,
    ])
    lines.push(line)
    total += line.length + 1
  }
  return lines.join('\n')
}

function idText() {
  return pick([
    () => `090-${intBetween(1000, 9999)}-${intBetween(1000, 9999)}`,
    () => `${intBetween(100, 999)}-${intBetween(1000, 9999)}`,
    () => `user${intBetween(1, 9999)}@example.co.jp`,
    () => `${intBetween(1000000000, 9999999999)}`,
    () => jpText(intBetween(4, 12)),
  ])()
}

/**
 * テキスト1件をカテゴリ分布から生成する。
 * weight: 出現割合 / make: 本文生成（長さは文字数ベース）
 */
const CATEGORIES = {
  short: { label: '短文・単語（日英）', make: () => jpText(logUniform(3, 30)) },
  id: { label: '電話・番号・ID', make: () => idText() },
  url: { label: 'URL', make: () => urlText() },
  sentence: { label: '文章（メール・チャット）', make: () => sentence(logUniform(30, 300)) },
  code: { label: 'コード・ログ', make: () => codeText(logUniform(100, 1500)) },
  long: { label: '長文（文書・記事）', make: () => sentence(logUniform(500, 4000)) },
  huge: { label: '巨大（ファイル全体等）', make: () => codeText(logUniform(4000, 30000)) },
}

/** シナリオ別のカテゴリ割合（合計1） */
const TEXT_SCENARIOS = {
  light: {
    label: '軽い使い方（短文中心）',
    weights: { short: 0.55, id: 0.1, url: 0.15, sentence: 0.15, code: 0.04, long: 0.01, huge: 0 },
  },
  moderate: {
    label: '中程度（長文・巨大はまれ）',
    weights: { short: 0.45, id: 0.07, url: 0.16, sentence: 0.22, code: 0.08, long: 0.02, huge: 0 },
  },
  typical: {
    label: '標準想定（仕事+日常の混合）',
    weights: { short: 0.35, id: 0.05, url: 0.15, sentence: 0.25, code: 0.13, long: 0.06, huge: 0.01 },
  },
  heavy: {
    label: '重い使い方（コード・長文多め）',
    weights: { short: 0.2, id: 0.03, url: 0.1, sentence: 0.22, code: 0.3, long: 0.12, huge: 0.03 },
  },
}

function makeText(weights) {
  let r = rand()
  for (const [name, w] of Object.entries(weights)) {
    if (r < w) return { category: name, text: CATEGORIES[name].make() }
    r -= w
  }
  return { category: 'short', text: CATEGORIES.short.make() }
}

// ---------------------------------------------------------------- HistoryItem 構築

const BASE_TIME = 1766000000000 // 13桁 epoch ms（実データと同じ桁数）

function textItem(index, text) {
  // history.ts addToHistory と同じ形: { id, text, copiedAt, useCount }
  return { id: `${BASE_TIME - index * 60000}-${index + 1}`, text, copiedAt: BASE_TIME - index * 60000, useCount: 1 }
}

function imageItem(index, png) {
  // history.ts addImageToHistory と同じ形
  return {
    id: `${BASE_TIME - index * 60000}-${index + 1}`,
    text: '',
    kind: 'image',
    imageDataUrl: png.dataUrl,
    imageWidth: png.width,
    imageHeight: png.height,
    copiedAt: BASE_TIME - index * 60000,
    useCount: 1,
  }
}

function pinnedItem(index) {
  // 定型文: pinned + group + note 付き（上限の対象外）
  return {
    id: `${BASE_TIME - index * 60000}-pin${index}`,
    text: sentence(logUniform(20, 200)),
    copiedAt: BASE_TIME - index * 60000,
    useCount: intBetween(1, 50),
    pinned: true,
    group: pick(['仕事', '日常', '住所', '挨拶']),
    note: jpText(intBetween(4, 16)),
  }
}

// ---------------------------------------------------------------- PNG 実エンコード

const CRC_TABLE = (() => {
  const table = new Int32Array(256)
  for (let n = 0; n < 256; n++) {
    let c = n
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1
    table[n] = c
  }
  return table
})()

function crc32(buf) {
  let c = 0xffffffff
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8)
  return (c ^ 0xffffffff) >>> 0
}

function pngChunk(type, data) {
  const len = Buffer.alloc(4)
  len.writeUInt32BE(data.length)
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data])
  const crc = Buffer.alloc(4)
  crc.writeUInt32BE(crc32(body))
  return Buffer.concat([len, body, crc])
}

/** RGBA バッファを PNG にエンコードする（canvas.toDataURL('image/png') 相当） */
function encodePng(rgba, width, height) {
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(width, 0)
  ihdr.writeUInt32BE(height, 4)
  ihdr[8] = 8 // bit depth
  ihdr[9] = 6 // color type RGBA
  // 各行にフィルタ種別0（None）を付ける。ブラウザのエンコーダはフィルタ最適化を
  // 行うため実サイズはこれよりやや小さくなり得る（保守側の見積もり）。
  const raw = Buffer.alloc(height * (1 + width * 4))
  for (let y = 0; y < height; y++) {
    raw[y * (1 + width * 4)] = 0
    rgba.copy(raw, y * (1 + width * 4) + 1, y * width * 4, (y + 1) * width * 4)
  }
  const idat = deflateSync(raw, { level: 6 })
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    pngChunk('IHDR', ihdr),
    pngChunk('IDAT', idat),
    pngChunk('IEND', Buffer.alloc(0)),
  ])
}

function makeRgba(width, height, fill) {
  const buf = Buffer.alloc(width * height * 4)
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const [r, g, b] = fill(x, y)
      const o = (y * width + x) * 4
      buf[o] = r
      buf[o + 1] = g
      buf[o + 2] = b
      buf[o + 3] = 255
    }
  }
  return buf
}

/**
 * UIスクリーンショット風。
 * 実物の目安: リポジトリ同梱のアプリ画面PNGは 440×720 で約65KB、
 * 852×1204 で約226KB（画素あたり約0.21B）。同じ密度ならFHDで約430KB。
 * 平坦な矩形だけだと圧縮が効きすぎて実物より一桁小さくなるため、
 * グラデーション背景・アンチエイリアス付き文字バー・カラフルなアイコン・
 * 写真サムネイル領域・微小なディザを入れて実物密度に寄せる。
 */
function uiScreenshot(width, height) {
  const rects = Array.from({ length: 14 }, () => ({
    x: intBetween(0, Math.max(0, width - 400)),
    y: intBetween(0, Math.max(0, height - 300)),
    w: intBetween(200, 700),
    h: intBetween(120, 450),
    c: [intBetween(225, 250), intBetween(225, 250), intBetween(230, 255)],
  }))
  // 文字バー: 本体（濃）+ 上下1pxのAAフリンジ（中間色、濃さはバーごとに違う）
  const mask = new Uint8Array(width * height) // 0=なし 1=AA 2=本体
  const shade = new Uint8Array(width * height)
  const barCount = Math.floor((width * height) / 9000)
  for (let i = 0; i < barCount; i++) {
    const bx = intBetween(10, Math.max(11, width - 220))
    const by = intBetween(10, height - 14)
    const bw = intBetween(30, 210)
    const dark = intBetween(30, 90)
    for (let x = bx; x < Math.min(width, bx + bw); x++) {
      // 文字の字間っぽく数pxごとに欠けさせる
      if ((x - bx) % intBetween(9, 14) === 0) continue
      for (let dy = 0; dy < 9; dy++) {
        const idx = (by + dy) * width + x
        mask[idx] = dy === 0 || dy === 8 ? 1 : 2
        shade[idx] = dark
      }
    }
  }
  // アイコン風の色付き小矩形（内部に模様）
  const icons = Array.from({ length: Math.floor((width * height) / 60000) }, () => ({
    x: intBetween(0, width - 48),
    y: intBetween(0, height - 48),
    c: [intBetween(40, 230), intBetween(40, 230), intBetween(40, 230)],
  }))
  // 写真サムネイル領域（画面の約12%）: 弱いノイズ付きグラデーション
  const photo = { x: Math.floor(width * 0.55), y: Math.floor(height * 0.15), w: Math.floor(width * 0.32), h: Math.floor(height * 0.26) }
  return makeRgba(width, height, (x, y) => {
    const idx = y * width + x
    if (mask[idx] === 2) return [shade[idx], shade[idx] + 3, shade[idx] + 8]
    if (mask[idx] === 1) return [150 + (shade[idx] % 40), 152 + (shade[idx] % 40), 158 + (shade[idx] % 40)]
    if (x >= photo.x && x < photo.x + photo.w && y >= photo.y && y < photo.y + photo.h) {
      const n = Math.round((rand() - 0.5) * 2 * 6)
      return [
        Math.max(0, Math.min(255, 90 + Math.round(((x - photo.x) / photo.w) * 120) + n)),
        Math.max(0, Math.min(255, 120 + Math.round(((y - photo.y) / photo.h) * 80) + n)),
        Math.max(0, Math.min(255, 180 - Math.round(((x - photo.x) / photo.w) * 60) + n)),
      ]
    }
    for (const icon of icons) {
      if (x >= icon.x && x < icon.x + 40 && y >= icon.y && y < icon.y + 40) {
        const stripe = ((x - icon.x) + (y - icon.y)) % 9 < 4 ? 0 : 45
        return [Math.min(255, icon.c[0] + stripe), Math.min(255, icon.c[1] + stripe), Math.min(255, icon.c[2] + stripe)]
      }
    }
    for (const r of rects) {
      if (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h) {
        return y - r.y < 30 ? [208, 214, 226] : r.c
      }
    }
    // 壁紙グラデーション + 微小ディザ
    const d = 0 // 実スクショの平坦部は完全平坦。ディザを入れると圧縮が壊れて過大になる
    return [
      Math.max(0, Math.min(255, 225 + Math.round((y / height) * 20) + d)),
      Math.max(0, Math.min(255, 232 + Math.round((x / width) * 12) + d)),
      242 + d,
    ]
  })
}

/** 写真風: グラデーション + 画素ノイズ（PNGでは圧縮が効きにくい） */
function photoLike(width, height, noise = 22) {
  return makeRgba(width, height, (x, y) => {
    const n = () => Math.round((rand() - 0.5) * 2 * noise)
    return [
      Math.max(0, Math.min(255, Math.round((x / width) * 200 + 30) + n())),
      Math.max(0, Math.min(255, Math.round((y / height) * 180 + 40) + n())),
      Math.max(0, Math.min(255, 160 - Math.round((x / width) * 80) + n())),
    ]
  })
}

function pngPrototype(label, width, height, rgba) {
  const png = encodePng(rgba, width, height)
  const dataUrl = `data:image/png;base64,${png.toString('base64')}`
  return { label, width, height, pngBytes: png.length, dataUrl }
}

// ---------------------------------------------------------------- 容量計算

const utf8Bytes = (s) => Buffer.byteLength(s, 'utf8')
const base64Len = (bytes) => Math.ceil(bytes / 3) * 4

/**
 * items を現在の形式で保存したときのサイズ。
 * plaintextBytes: JSON の UTF-8 バイト数（DPAPI 入力）
 * storedChars: localStorage に入る文字列長（envelope JSON。ASCIIなので文字数=バイト数）
 */
function measureStored(items) {
  const plaintext = JSON.stringify(items)
  const plaintextBytes = utf8Bytes(plaintext)
  const envelope = JSON.stringify({
    v: 2,
    enc: 'dpapi',
    data: 'A'.repeat(base64Len(plaintextBytes + DPAPI_OVERHEAD_BYTES)),
  })
  return { plaintextBytes, storedChars: envelope.length }
}

/** 画像を大量に含む場合の算術計算（巨大文字列の生成を避ける。式は measureStored と同じ） */
function measureStoredArithmetic(textItems, imagePngs) {
  const textJson = JSON.stringify(textItems)
  // 配列要素の追加分: カンマ + 各画像アイテムの JSON 長
  let plaintextBytes = utf8Bytes(textJson)
  for (const png of imagePngs) {
    const itemJsonBytes = utf8Bytes(JSON.stringify(imageItem(0, { ...png, dataUrl: '' }))) + png.dataUrl.length
    plaintextBytes += 1 + itemJsonBytes // 先頭カンマ分（空配列の誤差は数バイト）
  }
  const storedChars =
    JSON.stringify({ v: 2, enc: 'dpapi', data: '' }).length +
    base64Len(plaintextBytes + DPAPI_OVERHEAD_BYTES)
  return { plaintextBytes, storedChars }
}

const fmt = (n) => Math.round(n).toLocaleString('en-US')
const mib = (chars) => `${(chars / 1024 / 1024).toFixed(2)} MiB`
const pctOfQuota = (chars) => `${((chars / QUOTA_CHARS) * 100).toFixed(1)}%`

// ---------------------------------------------------------------- 計測本体

function buildTextItems(count, weights) {
  const items = []
  const stats = {}
  for (let i = 0; i < count; i++) {
    const { category, text } = makeText(weights)
    items.push(textItem(i, text))
    const s = (stats[category] ??= { count: 0, chars: 0, utf8: 0 })
    s.count += 1
    s.chars += text.length
    s.utf8 += utf8Bytes(text)
  }
  return { items, stats }
}

function main() {
  const asJson = process.argv.includes('--json')
  const out = { quotaChars: QUOTA_CHARS, scenarios: [], images: [], breakEven: {} }

  // --- 画像プロトタイプ（実 PNG エンコード）
  const prototypes = [
    pngPrototype('小さい切り取り 800×600（UI）', 800, 600, uiScreenshot(800, 600)),
    pngPrototype('FHDスクリーンショット 1920×1080（UI）', 1920, 1080, uiScreenshot(1920, 1080)),
    pngPrototype('4Kスクリーンショット 3840×2160（UI）', 3840, 2160, uiScreenshot(3840, 2160)),
    pngPrototype('FHD写真風 1920×1080（ノイズ多）', 1920, 1080, photoLike(1920, 1080)),
    pngPrototype('小さい写真風 800×600（ノイズ多）', 800, 600, photoLike(800, 600)),
  ]
  for (const p of prototypes) {
    out.images.push({
      label: p.label,
      pngBytes: p.pngBytes,
      dataUrlChars: p.dataUrl.length,
      // この画像1件が最終保存文字列に占める分（data URL 長 × 外側base64 4/3）
      storedCharsPerImage: Math.round(p.dataUrl.length * (4 / 3)),
    })
  }
  const byLabel = Object.fromEntries(prototypes.map((p) => [p.label, p]))
  const uiFhd = prototypes[1]
  const uiSmall = prototypes[0]
  const photoFhd = prototypes[3]

  // --- テキストのみ 10,000件
  const textSets = {}
  for (const [name, scenario] of Object.entries(TEXT_SCENARIOS)) {
    const { items, stats } = buildTextItems(MAX_HISTORY, scenario.weights)
    textSets[name] = items
    const m = measureStored(items)
    const totalChars = items.reduce((a, i) => a + i.text.length, 0)
    out.scenarios.push({
      name: `text-${name}`,
      label: `テキスト10,000件のみ・${scenario.label}`,
      avgTextChars: Math.round(totalChars / MAX_HISTORY),
      categoryStats: Object.fromEntries(
        Object.entries(stats).map(([k, s]) => [
          k,
          { count: s.count, avgChars: Math.round(s.chars / s.count), avgUtf8Bytes: Math.round(s.utf8 / s.count) },
        ]),
      ),
      ...m,
      quotaPct: (m.storedChars / QUOTA_CHARS) * 100,
    })
  }

  // --- 標準想定 + 画像20件（上限の実態: 非ピン留め合計10,000件に画像20件を含む）
  const typical9980 = textSets.typical.slice(0, MAX_HISTORY - MAX_IMAGES)
  const imageSets = [
    { label: '標準テキスト9,980件 + 小さい切り取り(UI 800×600)×20', pngs: Array(MAX_IMAGES).fill(uiSmall) },
    { label: '標準テキスト9,980件 + FHDスクショ(UI)×20', pngs: Array(MAX_IMAGES).fill(uiFhd) },
    { label: '標準テキスト9,980件 + FHD写真風×20', pngs: Array(MAX_IMAGES).fill(photoFhd) },
    {
      label: '標準テキスト9,980件 + 混在（小UI×10/FHD UI×7/FHD写真×3）',
      pngs: [...Array(10).fill(uiSmall), ...Array(7).fill(uiFhd), ...Array(3).fill(photoFhd)],
    },
    { label: '軽いテキスト9,980件 + FHDスクショ(UI)×20', pngs: Array(MAX_IMAGES).fill(uiFhd), base: textSets.light.slice(0, MAX_HISTORY - MAX_IMAGES) },
    { label: '重いテキスト9,980件 + FHDスクショ(UI)×20', pngs: Array(MAX_IMAGES).fill(uiFhd), base: textSets.heavy.slice(0, MAX_HISTORY - MAX_IMAGES) },
  ]
  for (const set of imageSets) {
    const m = measureStoredArithmetic(set.base ?? typical9980, set.pngs)
    out.scenarios.push({
      name: 'mixed',
      label: set.label,
      ...m,
      quotaPct: (m.storedChars / QUOTA_CHARS) * 100,
    })
  }

  // --- 画像20件のみ（テキストなし）: 画像単独の寄与を分離する
  for (const p of prototypes) {
    const m = measureStoredArithmetic([], Array(MAX_IMAGES).fill(p))
    out.scenarios.push({
      name: 'images-only',
      label: `画像のみ×20 ${p.label}`,
      ...m,
      quotaPct: (m.storedChars / QUOTA_CHARS) * 100,
    })
  }

  // --- 定型文（ピン留め・上限対象外）100件を標準想定に上乗せ
  const pinned = Array.from({ length: 100 }, (_, i) => pinnedItem(i))
  const withPinned = measureStored([...pinned, ...textSets.typical])
  out.scenarios.push({
    name: 'pinned',
    label: '標準テキスト10,000件 + 定型文（ピン留め）100件',
    ...withPinned,
    quotaPct: (withPinned.storedChars / QUOTA_CHARS) * 100,
  })

  // --- 検証: 算術計算と実文字列化の一致（小規模）
  const checkItems = [...typical9980.slice(0, 50), imageItem(1, uiSmall), imageItem(2, uiFhd)]
  const checkActual = measureStored(checkItems)
  const checkArith = measureStoredArithmetic(typical9980.slice(0, 50), [uiSmall, uiFhd])
  out.validation = {
    actualStoredChars: checkActual.storedChars,
    arithmeticStoredChars: checkArith.storedChars,
    diffChars: checkArith.storedChars - checkActual.storedChars,
  }

  // --- 損益分岐
  const typical = out.scenarios.find((s) => s.name === 'text-typical')
  const budgetChars = QUOTA_CHARS - OTHER_KEYS_CHARS
  // 画像なしで10,000件入る平均平文バイト/件
  const maxPlaintextBytes = Math.floor(((budgetChars - 30) / 4) * 3) - DPAPI_OVERHEAD_BYTES
  out.breakEven = {
    // 1件あたりの平均 JSON（UTF-8）バイト上限
    maxAvgPlaintextBytesPerItem: Math.floor(maxPlaintextBytes / MAX_HISTORY),
    typicalAvgPlaintextBytesPerItem: Math.round(typical.plaintextBytes / MAX_HISTORY),
    // 標準テキスト9,980件の残り枠で入る画像1件あたりの PNG バイト上限（20件時）
    maxAvgPngBytesPerImageWithTypicalText: Math.floor(
      ((maxPlaintextBytes - measureStored(typical9980).plaintextBytes) / MAX_IMAGES) * (3 / 4) - 120,
    ),
    // 標準テキストと同居できる各プロトタイプの最大枚数
    maxImagesWithTypicalText: Object.fromEntries(
      prototypes.map((p) => {
        const perImagePlaintext = p.dataUrl.length + 120
        const room = maxPlaintextBytes - measureStored(typical9980).plaintextBytes
        return [p.label, Math.max(0, Math.floor(room / perImagePlaintext))]
      }),
    ),
    // 画像なし・標準分布で上限に達する件数（平均単価からの線形換算）
    typicalItemsAtQuota: Math.floor(maxPlaintextBytes / (typical.plaintextBytes / MAX_HISTORY)),
    // 感度表: 平均平文バイト/件 → 10,000件の保存文字列長と上限比（画像なし）
    sensitivity: [150, 250, 392, 500, 700, 1000].map((avgBytes) => {
      const stored = 30 + base64Len(avgBytes * MAX_HISTORY + DPAPI_OVERHEAD_BYTES)
      return { avgPlaintextBytesPerItem: avgBytes, storedChars: stored, quotaPct: (stored / QUOTA_CHARS) * 100 }
    }),
  }

  // --- 代替保存（ファイル/SQLite）との比較用: 標準+FHD UI×20 の素のバイト数
  const altPlaintext = measureStoredArithmetic(typical9980, Array(MAX_IMAGES).fill(uiFhd)).plaintextBytes
  out.alternatives = {
    label: '標準テキスト9,980件 + FHDスクショ(UI)×20',
    currentStoredChars: out.scenarios.find((s) => s.label.includes('FHDスクショ(UI)×20') && s.label.startsWith('標準')).storedChars,
    // DPAPI暗号文をバイナリファイルに置く場合（base64なし）
    binaryFileBytes: altPlaintext + DPAPI_OVERHEAD_BYTES,
    // SQLite: テキストUTF-8 + 画像PNGバイナリ + 行オーバーヘッド概算100B/行（暗号化なし前提）
    sqliteApproxBytes:
      typical9980.reduce((a, i) => a + utf8Bytes(i.text), 0) +
      MAX_IMAGES * uiFhd.pngBytes +
      MAX_HISTORY * 100,
  }

  if (asJson) {
    console.log(JSON.stringify(out, null, 2))
    return
  }

  console.log(`localStorage 上限（想定）: ${fmt(QUOTA_CHARS)} 文字 = ${mib(QUOTA_CHARS)}（キー+値、他キー余裕 ${fmt(OTHER_KEYS_CHARS)} 文字）`)
  console.log('')
  console.log('■ 画像プロトタイプ（実PNGエンコード）')
  for (const img of out.images) {
    console.log(
      `  ${img.label}: PNG ${fmt(img.pngBytes)} B / data URL ${fmt(img.dataUrlChars)} 文字 / 保存文字列換算 ${fmt(img.storedCharsPerImage)} 文字/件（上限の ${pctOfQuota(img.storedCharsPerImage)}）`,
    )
  }
  console.log('')
  console.log('■ シナリオ（保存文字列長 = localStorage 消費文字数）')
  for (const s of out.scenarios) {
    const verdict = s.storedChars + OTHER_KEYS_CHARS <= QUOTA_CHARS ? 'OK ' : '超過'
    console.log(
      `  [${verdict}] ${s.label}\n       平文JSON ${fmt(s.plaintextBytes)} B → 保存 ${fmt(s.storedChars)} 文字（${mib(s.storedChars)}、上限の ${s.quotaPct.toFixed(1)}%）${s.avgTextChars ? ` / 平均本文 ${s.avgTextChars} 文字` : ''}`,
    )
  }
  console.log('')
  console.log('■ 損益分岐')
  const be = out.breakEven
  console.log(`  画像なし10,000件の平均平文上限: ${fmt(be.maxAvgPlaintextBytesPerItem)} B/件（標準想定の実平均 ${fmt(be.typicalAvgPlaintextBytesPerItem)} B/件）`)
  console.log(`  標準分布のまま上限に達する件数（画像なし）: 約 ${fmt(be.typicalItemsAtQuota)} 件`)
  console.log(`  標準テキスト9,980件と同居し20枚入る画像の平均PNG上限: ${fmt(be.maxAvgPngBytesPerImageWithTypicalText)} B/枚`)
  for (const [label, n] of Object.entries(be.maxImagesWithTypicalText)) {
    console.log(`  標準テキスト9,980件と同居できる最大枚数 ${label}: ${n} 枚`)
  }
  console.log('  感度表（画像なし10,000件、平均平文B/件 → 上限比）: ' +
    be.sensitivity.map((r) => `${r.avgPlaintextBytesPerItem}B=${r.quotaPct.toFixed(0)}%`).join(' / '))
  console.log('')
  console.log('■ 代替保存との比較（標準テキスト9,980件 + FHDスクショUI×20）')
  console.log(`  現在（DPAPI+base64→localStorage）: ${fmt(out.alternatives.currentStoredChars)} 文字`)
  console.log(`  DPAPI暗号文バイナリファイル: ${fmt(out.alternatives.binaryFileBytes)} B`)
  console.log(`  SQLite概算（画像はPNGバイナリ、暗号化なし）: ${fmt(out.alternatives.sqliteApproxBytes)} B`)
  console.log('')
  console.log(`検証（算術 vs 実文字列化）: 差 ${out.validation.diffChars} 文字`)
}

main()

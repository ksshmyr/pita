import { describe, expect, it, vi } from 'vitest'
import {
  createBackup,
  decryptBackup,
  encryptBackup,
  isEncryptedBackupText,
  mergeHistories,
  parseBackup,
} from './backup'
import { shouldRecord } from './clipboard'
import { checkExcluded, invalidPatterns } from './exclude'
import {
  fifoAdvance,
  fifoCurrent,
  fifoDone,
  fifoPreview,
  fifoRemaining,
  fifoUndo,
  startFifo,
} from './fifo'
import {
  addImageToHistory,
  addToHistory,
  DISPLAY_LIMIT,
  formatRelativeTime,
  indexForQuickKey,
  joinForPaste,
  MAX_HISTORY,
  MAX_IMAGES,
  moveSelection,
  quickKeyForIndex,
  removeFromHistory,
  restoreToHistory,
  searchHistory,
  setSnippetMeta,
  sortHistory,
  togglePin,
  type HistoryItem,
} from './history'
import {
  clampToWorkArea,
  computeDisplayPosition,
  CURSOR_OFFSET,
  isDisplayPositionMode,
} from './position'
import { loadStoredHistory, saveStoredHistory } from './storage'
import {
  createSnippet,
  decodeCsvBytes,
  importTemplates,
  parseTemplatesCsv,
  snippetGroups,
  templatesToCsv,
  updateSnippet,
} from './templates'
import { isNewerVersion, parseVersion, updateFromRelease } from './update'

function item(
  id: string,
  text: string,
  copiedAt = 0,
  extra: Partial<HistoryItem> = {},
): HistoryItem {
  return { id, text, copiedAt, useCount: 1, ...extra }
}

function imageItem(
  id: string,
  copiedAt = 0,
  extra: Partial<HistoryItem> = {},
): HistoryItem {
  return {
    id,
    text: '',
    kind: 'image',
    imageDataUrl: `data:image/png;base64,${id}`,
    imageWidth: 100,
    imageHeight: 50,
    copiedAt,
    useCount: 1,
    ...extra,
  }
}

/** 新しい順に n 件の通常履歴を作る（id は t0 が最新） */
function manyItems(n: number): HistoryItem[] {
  return Array.from({ length: n }, (_, i) => item(`t${i}`, `text-${i}`, n - i))
}

describe('上限の定数', () => {
  it('保存10000・表示25・画像20', () => {
    expect(MAX_HISTORY).toBe(10000)
    expect(DISPLAY_LIMIT).toBe(25)
    expect(MAX_IMAGES).toBe(20)
  })
})

describe('履歴上限10000の境界', () => {
  it('ちょうど10000件までは何も落ちない', () => {
    const before = manyItems(MAX_HISTORY - 1)
    const after = addToHistory(before, 'newest', MAX_HISTORY + 1)
    expect(after).toHaveLength(MAX_HISTORY)
    expect(after[0].text).toBe('newest')
    expect(after.at(-1)?.id).toBe(`t${MAX_HISTORY - 2}`)
  })

  it('10000件に1件足すと最古が落ちる', () => {
    const after = addToHistory(manyItems(MAX_HISTORY), 'newest', MAX_HISTORY + 1)
    expect(after).toHaveLength(MAX_HISTORY)
    expect(after.some((i) => i.id === `t${MAX_HISTORY - 1}`)).toBe(false)
    expect(after.at(-1)?.id).toBe(`t${MAX_HISTORY - 2}`)
  })

  it('既存テキストの再コピーは上限でも件数を増やさず最古も落とさない', () => {
    const before = manyItems(MAX_HISTORY)
    const after = addToHistory(before, `text-${MAX_HISTORY - 1}`, MAX_HISTORY + 1)
    expect(after).toHaveLength(MAX_HISTORY)
    expect(after[0].id).toBe(`t${MAX_HISTORY - 1}`)
    expect(after[0].useCount).toBe(2)
  })

  it('ピン留めは上限の外で、通常履歴10000件と共存する', () => {
    const pinned = item('pin', '定型文', 1, { pinned: true })
    const after = addToHistory([pinned, ...manyItems(MAX_HISTORY)], 'newest', 99999)
    expect(after).toHaveLength(MAX_HISTORY + 1)
    expect(after.some((i) => i.id === 'pin')).toBe(true)
    // 通常履歴側の最古だけが落ちる
    expect(after.some((i) => i.id === `t${MAX_HISTORY - 1}`)).toBe(false)
  })

  it('ピン留め自体が10000件を超えても全件残る', () => {
    const pinnedMany = Array.from({ length: MAX_HISTORY + 5 }, (_, i) =>
      item(`p${i}`, `pin-${i}`, i, { pinned: true }),
    )
    const after = addToHistory(pinnedMany, 'newest', 99999)
    expect(after).toHaveLength(MAX_HISTORY + 6)
  })

  it('復元で上限を超えたら最古の通常履歴が落ちる', () => {
    const full = manyItems(MAX_HISTORY)
    const restored = restoreToHistory(full, { item: item('back', '戻す', 5), index: 0 })
    expect(restored).toHaveLength(MAX_HISTORY)
    expect(restored[0].id).toBe('back')
    expect(restored.some((i) => i.id === `t${MAX_HISTORY - 1}`)).toBe(false)
  })

  it('上限いっぱいの末尾へ復元した通常項目は上限で落ちる（ピン留めは残る）', () => {
    const full = manyItems(MAX_HISTORY)
    const restored = restoreToHistory(full, {
      item: item('back', '戻す', 5),
      index: MAX_HISTORY,
    })
    expect(restored.some((i) => i.id === 'back')).toBe(false)
    const restoredPin = restoreToHistory(full, {
      item: item('back', '戻す', 5, { pinned: true }),
      index: MAX_HISTORY,
    })
    expect(restoredPin).toHaveLength(MAX_HISTORY + 1)
    expect(restoredPin.at(-1)?.id).toBe('back')
  })
})

describe('画像上限20の境界', () => {
  const img = (n: number) => ({
    dataUrl: `data:image/png;base64,IMG${n}`,
    width: 10,
    height: 10,
  })

  it('ちょうど20枚までは落ちず、21枚目で最古の画像だけ落ちる', () => {
    let items: HistoryItem[] = [item('text', 'テキストは残る', 0)]
    for (let n = 0; n < MAX_IMAGES; n++) items = addImageToHistory(items, img(n), n + 1)
    expect(items.filter((i) => i.kind === 'image')).toHaveLength(MAX_IMAGES)
    items = addImageToHistory(items, img(99), 100)
    const images = items.filter((i) => i.kind === 'image')
    expect(images).toHaveLength(MAX_IMAGES)
    expect(images.some((i) => i.imageDataUrl === img(0).dataUrl)).toBe(false)
    expect(images[0].imageDataUrl).toBe(img(99).dataUrl)
    expect(items.some((i) => i.id === 'text')).toBe(true)
  })

  it('ピン留め画像は20枚の枠の外', () => {
    const pinnedImage = imageItem('pin-img', 1, { pinned: true })
    let items: HistoryItem[] = [pinnedImage]
    for (let n = 0; n < MAX_IMAGES; n++) items = addImageToHistory(items, img(n), n + 2)
    expect(items.filter((i) => i.kind === 'image')).toHaveLength(MAX_IMAGES + 1)
    expect(items.some((i) => i.id === 'pin-img')).toBe(true)
  })

  it('上限到達時に既存の最古画像を再コピーしても他は落ちない', () => {
    let items: HistoryItem[] = []
    for (let n = 0; n < MAX_IMAGES; n++) items = addImageToHistory(items, img(n), n + 1)
    const after = addImageToHistory(items, img(0), 100)
    expect(after).toHaveLength(MAX_IMAGES)
    expect(after[0].imageDataUrl).toBe(img(0).dataUrl)
    expect(after[0].useCount).toBe(2)
  })

  it('空のdataUrlは追加せず、同じ配列を返す', () => {
    const before = [item('a', 'x')]
    expect(addImageToHistory(before, { dataUrl: '', width: 1, height: 1 })).toBe(before)
  })

  it('ピン留め画像の再コピーはピン留めを保つ', () => {
    const before = [imageItem('p', 1, { pinned: true, group: '図' })]
    const after = addImageToHistory(
      before,
      { dataUrl: 'data:image/png;base64,p', width: 100, height: 50 },
      2,
    )
    expect(after[0]).toMatchObject({ pinned: true, group: '図', useCount: 2 })
  })
})

describe('addToHistory の端', () => {
  it('前後空白だけ違うテキストは別項目として扱う', () => {
    const after = addToHistory([item('1', 'abc')], ' abc ', 100)
    expect(after.map((i) => i.text)).toEqual([' abc ', 'abc'])
  })

  it('重複が既に複数あっても1件にまとめる', () => {
    const before = [item('1', 'dup', 30), item('2', 'other', 20), item('3', 'dup', 10)]
    const after = addToHistory(before, 'dup', 100)
    expect(after.map((i) => i.id)).toEqual(['1', '2'])
  })

  it('画像項目はテキスト追加で消えない', () => {
    const after = addToHistory([imageItem('img', 1)], 'hello', 2)
    expect(after).toHaveLength(2)
    expect(after[1].kind).toBe('image')
  })

  it('全角空白だけ・改行だけは追加しない', () => {
    const before = [item('1', 'a')]
    expect(addToHistory(before, '　')).toBe(before)
    expect(addToHistory(before, '\n\t ')).toBe(before)
  })
})

describe('searchHistory の端', () => {
  const items: HistoryItem[] = [
    item('1', 'Docker Build ログ', 400),
    item('2', 'docker run', 300),
    item('3', '会議メモ', 200, { pinned: true, group: '仕事', note: '朝礼で共有' }),
    imageItem('4', 100, { note: '画面キャプチャ' }),
  ]

  it('AND条件は本文・メモ・グループをまたいでも効く', () => {
    expect(searchHistory(items, '会議 朝礼').map((i) => i.id)).toEqual(['3'])
    expect(searchHistory(items, '仕事 会議').map((i) => i.id)).toEqual(['3'])
    expect(searchHistory(items, '会議 夕礼')).toEqual([])
  })

  it('全角空白・タブ・改行・連続空白でもANDに分かれる', () => {
    expect(searchHistory(items, 'docker　build').map((i) => i.id)).toEqual(['1'])
    expect(searchHistory(items, 'docker\tbuild').map((i) => i.id)).toEqual(['1'])
    expect(searchHistory(items, '  docker   build  ').map((i) => i.id)).toEqual(['1'])
    expect(searchHistory(items, 'docker\nbuild').map((i) => i.id)).toEqual(['1'])
  })

  it('空白だけ（全角含む）のクエリは全件', () => {
    expect(searchHistory(items, '　 ')).toHaveLength(4)
    expect(searchHistory(items, '\t\n')).toHaveLength(4)
  })

  it('日本語の部分一致と大文字小文字', () => {
    expect(searchHistory(items, 'ログ').map((i) => i.id)).toEqual(['1'])
    expect(searchHistory(items, 'BUILD').map((i) => i.id)).toEqual(['1'])
    expect(searchHistory(items, 'Build ログ').map((i) => i.id)).toEqual(['1'])
  })

  it('全角英数字・半角カナのクエリでも当たる', () => {
    expect(searchHistory(items, 'ＤＯＣＫＥＲ').map((i) => i.id)).toEqual(['1', '2'])
    const kana = [item('k', 'カタカナの文')]
    expect(searchHistory(kana, 'ｶﾀｶﾅ').map((i) => i.id)).toEqual(['k'])
    expect(searchHistory([item('n', '第３版')], '3').map((i) => i.id)).toEqual(['n'])
  })

  it('画像は「画像」「image」両方で当たり、メモとのANDも効く', () => {
    expect(searchHistory(items, '画像').map((i) => i.id)).toEqual(['4'])
    expect(searchHistory(items, 'IMAGE').map((i) => i.id)).toEqual(['4'])
    expect(searchHistory(items, '画像 キャプチャ').map((i) => i.id)).toEqual(['4'])
    expect(searchHistory(items, '画像 会議')).toEqual([])
  })

  it('正規表現の特殊文字は文字通り探す', () => {
    const dotted = [item('a', 'file.txt'), item('b', 'fileXtxt'), item('c', 'a+b (c)')]
    expect(searchHistory(dotted, 'file.txt').map((i) => i.id)).toEqual(['a'])
    expect(searchHistory(dotted, 'a+b').map((i) => i.id)).toEqual(['c'])
    expect(searchHistory(dotted, '(c)').map((i) => i.id)).toEqual(['c'])
  })

  it('結果の並びは元の順を保ち、元配列を変えない', () => {
    const before = items.map((i) => i.id)
    expect(searchHistory(items, 'docker').map((i) => i.id)).toEqual(['1', '2'])
    expect(items.map((i) => i.id)).toEqual(before)
    expect(searchHistory([], 'x')).toEqual([])
  })
})

describe('joinForPaste の端', () => {
  const items = [
    item('3', '三行目\n続き', 300),
    imageItem('img', 250),
    item('2', '二', 200),
    item('1', '一', 100),
  ]

  it('選択順によらずコピー順（古い順）で、画像は飛ばす', () => {
    expect(joinForPaste(items, new Set(['3', '1', 'img', '2']))).toBe('一\n二\n三行目\n続き')
  })

  it('存在しないIDは無視し、画像だけの選択は空文字', () => {
    expect(joinForPaste(items, new Set(['nope', '2']))).toBe('二')
    expect(joinForPaste(items, new Set(['img']))).toBe('')
    expect(joinForPaste([], new Set(['1']))).toBe('')
  })

  it('空テキスト項目は空行として残る', () => {
    const withEmpty = [item('2', 'b', 200), item('e', '', 150), item('1', 'a', 100)]
    expect(joinForPaste(withEmpty, new Set(['1', 'e', '2']))).toBe('a\n\nb')
  })
})

describe('sortHistory / ピン留め操作の端', () => {
  it('snippets は同グループ内では新しい順、定型文がなければ空', () => {
    const items = [
      item('1', 'a', 100, { pinned: true, group: '連絡' }),
      item('2', 'b', 300, { pinned: true, group: '連絡' }),
      item('3', 'c', 200, { pinned: true, group: '連絡' }),
    ]
    expect(sortHistory(items, 'snippets').map((i) => i.id)).toEqual(['2', '3', '1'])
    expect(sortHistory([item('x', '通常')], 'snippets')).toEqual([])
    expect(sortHistory([], 'frequent')).toEqual([])
  })

  it('frequent はピン留め内でも使用回数順で、通常項目は後ろ', () => {
    const items = [
      item('1', '通常多', 100, { useCount: 99 }),
      item('2', 'ピン少', 100, { pinned: true, useCount: 1 }),
      item('3', 'ピン多', 100, { pinned: true, useCount: 5 }),
    ]
    expect(sortHistory(items, 'frequent').map((i) => i.id)).toEqual(['3', '2', '1'])
  })

  it('存在しないIDへのtogglePin/setSnippetMetaは何も変えない', () => {
    const items = [item('1', 'a')]
    expect(togglePin(items, 'nope')).toEqual(items)
    expect(setSnippetMeta(items, 'nope', { group: 'g' })).toEqual(items)
  })

  it('setSnippetMeta の空白だけのメタは未設定に戻る', () => {
    const items = [item('1', 'a', 0, { pinned: true, group: '旧', note: '旧' })]
    const after = setSnippetMeta(items, '1', { group: '　', note: ' ' })
    expect(after[0].group).toBeUndefined()
    expect(after[0].note).toBeUndefined()
    expect(after[0].pinned).toBe(true)
  })
})

describe('removeFromHistory / restoreToHistory の端', () => {
  const items = [item('1', 'a'), item('2', 'b'), item('3', 'c')]

  it('先頭・末尾の削除と復元', () => {
    const head = removeFromHistory(items, '1')
    expect(head.items.map((i) => i.id)).toEqual(['2', '3'])
    expect(restoreToHistory(head.items, head.removed!).map((i) => i.id)).toEqual([
      '1',
      '2',
      '3',
    ])
    const tail = removeFromHistory(items, '3')
    expect(restoreToHistory(tail.items, tail.removed!).map((i) => i.id)).toEqual([
      '1',
      '2',
      '3',
    ])
  })

  it('復元位置が範囲外でも端に寄せて壊れない', () => {
    expect(
      restoreToHistory(items, { item: item('9', 'z'), index: 999 }).map((i) => i.id),
    ).toEqual(['1', '2', '3', '9'])
    expect(
      restoreToHistory(items, { item: item('9', 'z'), index: -1 }).map((i) => i.id),
    ).toEqual(['9', '1', '2', '3'])
  })

  it('空リストからの削除は何もしない', () => {
    expect(removeFromHistory([], 'x')).toEqual({ items: [] })
  })
})

describe('除外ルール: 誤検知しない（通常テキストを捨てない）', () => {
  const normal = [
    // URL（パス・クエリ・日本語パス）
    'https://example.com/articles/2026-12-19-release-notes',
    'https://example.com/search?q=docker+build&page=2',
    'https://example.com/password-reset',
    'www.example.co.jp/path/to/page.html',
    // メール
    'first.last+news-2026@sub.example.co.jp',
    'user_name123@example.com',
    // ファイル名・パス
    'IMG_20261219_101530.jpg',
    'report-2026-final_v2.xlsx',
    'UserProfile2026_v2.tsx',
    'C:\\Users\\jun\\Documents\\2026年_報告書.xlsx',
    '/home/jun/workspace/pita/src/lib/edge-cases.test.ts',
    // 識別子・ハッシュ・UUID
    '550e8400-e29b-41d4-a716-446655440000',
    'da39a3ee5e6b4b0d3255bfef95601890afd80709',
    'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855',
    '01ARZ3NDEKTSV4RRFFQ69G5FAV',
    'feature/keyboard-and-frequency-sort',
    // ネットワーク表記
    '192.168.1.1',
    '00:1A:2B:3C:4D:5E',
    '2001:0db8:85a3:0000:0000:8a2e:0370:7334',
    '+81-90-1234-5678',
    // 番号類
    '978-4-06-123456-7',
    '4242-4242-4242-4242',
    '〒100-0001',
    'v1.2.3-beta.1+build.5',
    // 日本語文（数字・記号入りでも）
    '会議は12月19日10:00からです！資料は3部用意してください。',
    'パスワードを忘れた場合は管理者へ連絡してください',
    '合計は12,800円（税込）です',
    // 英文・コマンド
    'The quick brown fox jumps over the lazy dog 1234567890',
    'git commit -m "fix: keyboard selection"',
    'npm run build && npm test',
    // 公開鍵・証明書は秘密ではない
    '-----BEGIN PUBLIC KEY-----\nabc\n-----END PUBLIC KEY-----',
    '-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----',
    // 桁数違いの数字
    '12345',
    '1234567',
    '20261219',
  ]
  for (const text of normal) {
    it(`記録する: ${text.slice(0, 40)}`, () => {
      expect(checkExcluded(text).excluded).toBe(false)
    })
  }
})

describe('除外ルール: 見逃さない（秘密を残さない）', () => {
  it('各種サービスのトークン形式', () => {
    const tokens = [
      'sk_live_' + 'A1b2C3d4E5f6G7h8I9j0K1l2',
      'rk_test_' + 'A1b2C3d4E5f6G7h8I9j0K1l2',
      'whsec_' + 'A1b2C3d4E5f6G7h8I9j0K1l2',
      'npm_' + 'A'.repeat(36),
      'SG.' + 'A'.repeat(22) + '.' + 'B'.repeat(43),
      'glpat-' + 'A1b2C3d4E5f6G7h8I9j0',
      'hf_' + 'A'.repeat(34),
      'GOCSPX-' + 'A1b2C3d4E5f6G7h8I9j0K1',
      'xoxb-1234567890-abcdefghij',
      'AIza' + 'A'.repeat(35),
    ]
    for (const token of tokens) {
      expect(checkExcluded(token), token.slice(0, 12)).toEqual({
        excluded: true,
        reason: 'known-token',
      })
    }
  })

  it('文中に埋まったトークンも除外する', () => {
    const text = `設定値は ghp_${'A'.repeat(30)} です。共有しないでください`
    expect(checkExcluded(text).reason).toBe('known-token')
    expect(checkExcluded('Authorization: Bearer abcdefghijklmnopqrst').reason).toBe(
      'known-token',
    )
    expect(checkExcluded('bearer abcdefghijklmnopqrst').reason).toBe('known-token')
  })

  it('秘密鍵ブロックの各種ヘッダ', () => {
    for (const header of [
      'PRIVATE KEY',
      'RSA PRIVATE KEY',
      'EC PRIVATE KEY',
      'OPENSSH PRIVATE KEY',
      'ENCRYPTED PRIVATE KEY',
      'PGP PRIVATE KEY BLOCK',
    ]) {
      const pem = `-----BEGIN ${header}-----\nabc\n-----END ${header}-----`
      expect(checkExcluded(pem).reason, header).toBe('private-key')
    }
  })

  it('認証情報の代入形式のバリエーション', () => {
    const cases = [
      'Password: hunter2',
      'pwd=hunter2',
      'api-key=abcdef123456',
      'access_token: abcdef123456',
      'client_secret=abcdef123456',
      'secret_key=abcdef123456',
      '"password": "hunter2"',
      "'api_key': 'abcdef123456'",
      'export API_KEY=abcdef123456',
    ]
    for (const text of cases) {
      expect(checkExcluded(text).reason, text).toBe('credential-assignment')
    }
  })

  it('6桁コードの境界（前後空白・全角・先頭ゼロ）', () => {
    expect(checkExcluded('012345').reason).toBe('one-time-code')
    expect(checkExcluded('  482910\n').reason).toBe('one-time-code')
    expect(checkExcluded('４８２９１０').reason).toBe('one-time-code')
    expect(checkExcluded('482910.').excluded).toBe(false)
    expect(checkExcluded('482 910').excluded).toBe(false)
    expect(checkExcluded('482910\n789').excluded).toBe(false)
  })

  it('パスワードらしいトークンの長さ境界 12〜64', () => {
    const make = (n: number) => 'Aa1!' + 'x'.repeat(n - 4)
    expect(checkExcluded(make(11)).excluded).toBe(false)
    expect(checkExcluded(make(12)).reason).toBe('password-like')
    expect(checkExcluded(make(64)).reason).toBe('password-like')
    expect(checkExcluded(make(65)).excluded).toBe(false)
  })

  it('文字種3種以上で除外、2種以下は記録する', () => {
    expect(checkExcluded('ABCDEFGH123!').reason).toBe('password-like')
    expect(checkExcluded('abcdefgh1234').excluded).toBe(false)
    expect(checkExcluded('Abcdefghijkl').excluded).toBe(false)
    expect(checkExcluded('P@ssw0rd123!').reason).toBe('password-like')
  })

  it('空・空白だけは理由なしで除外', () => {
    expect(checkExcluded('')).toEqual({ excluded: true })
    expect(checkExcluded('　\n ')).toEqual({ excluded: true })
  })
})

describe('除外ルール: ユーザーパターン', () => {
  it('壊れたパターンが混ざっても有効なパターンは効く（順序によらない）', () => {
    expect(checkExcluded('社外秘メモ', ['([', '^社外秘']).reason).toBe('user-pattern')
    expect(checkExcluded('社外秘メモ', ['^社外秘', '([']).reason).toBe('user-pattern')
    expect(checkExcluded('普通のメモ', ['([', '*bad', '\\']).excluded).toBe(false)
  })

  it('空・空白だけのパターンは無視する', () => {
    expect(checkExcluded('何でも', ['', '   ', '　']).excluded).toBe(false)
    expect(invalidPatterns(['', '  ', '^ok'])).toEqual([])
  })

  it('invalidPatterns は壊れた行だけを順序どおり返す', () => {
    expect(invalidPatterns(['([', '^ok', '*x', 'a{2,1}', '正常'])).toEqual([
      '([',
      '*x',
      'a{2,1}',
    ])
    // JS正規表現にないフラグ記法は壊れたものとして扱う
    expect(invalidPatterns(['(?i)secret'])).toEqual(['(?i)secret'])
    expect(checkExcluded('secretです', ['(?i)secret']).excluded).toBe(false)
  })

  it('選択肢パターンと全体一致パターン', () => {
    expect(checkExcluded('部外秘の資料', ['社外秘|部外秘']).reason).toBe('user-pattern')
    expect(checkExcluded('何でも除外', ['.*']).reason).toBe('user-pattern')
  })
})

describe('shouldRecord の端', () => {
  it('一時停止・反響・除外・空白の組み合わせ', () => {
    expect(shouldRecord(null, 'hello', { paused: true })).toBe(false)
    expect(shouldRecord('hello', 'hello ')).toBe(true)
    expect(shouldRecord(null, '482910')).toBe(false)
    expect(shouldRecord(null, '普通のメモ', { userPatterns: ['(['] })).toBe(true)
    expect(shouldRecord(null, '社外秘', { paused: false, userPatterns: ['^社外秘'] })).toBe(
      false,
    )
  })
})

describe('FIFO異常系', () => {
  const history = [item('c', '3番目', 300), imageItem('img', 250), item('a', '1番目', 100)]

  it('空キューでは完了扱いで、advance/undoしても壊れない', () => {
    const queue = startFifo(history, new Set())
    expect(queue.items).toEqual([])
    expect(fifoDone(queue)).toBe(true)
    expect(fifoCurrent(queue)).toBeNull()
    expect(fifoRemaining(queue)).toBe(0)
    expect(fifoAdvance(queue).index).toBe(0)
    expect(fifoUndo(queue).index).toBe(0)
    expect(startFifo([], new Set(['a'])).items).toEqual([])
    expect(startFifo(history, new Set(['nope'])).items).toEqual([])
  })

  it('画像混在でもコピー順に並び、完了後にundoで最後へ戻れる', () => {
    let queue = startFifo(history, new Set(['a', 'img', 'c']))
    expect(queue.items.map((i) => i.id)).toEqual(['a', 'img', 'c'])
    queue = fifoAdvance(fifoAdvance(fifoAdvance(queue)))
    expect(fifoDone(queue)).toBe(true)
    expect(fifoAdvance(queue).index).toBe(3)
    queue = fifoUndo(queue)
    expect(fifoCurrent(queue)?.id).toBe('c')
    expect(fifoRemaining(queue)).toBe(1)
    queue = fifoUndo(fifoUndo(fifoUndo(queue)))
    expect(queue.index).toBe(0)
    expect(fifoCurrent(queue)?.id).toBe('a')
  })

  it('元の履歴の並びを変えない', () => {
    startFifo(history, new Set(['a', 'c']))
    expect(history.map((i) => i.id)).toEqual(['c', 'img', 'a'])
  })

  it('preview の切り詰め境界（40文字ちょうど・改行・空）', () => {
    expect(fifoPreview(item('x', 'あ'.repeat(40), 0))).toBe('あ'.repeat(40))
    expect(fifoPreview(item('x', 'あ'.repeat(41), 0))).toBe(`${'あ'.repeat(40)}…`)
    expect(fifoPreview(item('x', '一行目\n二行目は出ない', 0))).toBe('一行目')
    expect(fifoPreview(item('x', '', 0))).toBe('')
    expect(fifoPreview(item('x', '\n二行目', 0))).toBe('')
  })

  it('preview は絵文字（サロゲートペア）を割らない', () => {
    const preview = fifoPreview(item('x', '😀'.repeat(41), 0))
    expect(preview).toBe(`${'😀'.repeat(40)}…`)
    expect(fifoPreview(item('x', '😀'.repeat(40), 0))).toBe('😀'.repeat(40))
  })

  it('preview の画像寸法なしは ? 表示', () => {
    const noSize: HistoryItem = { id: 'i', text: '', kind: 'image', copiedAt: 0, useCount: 1 }
    expect(fifoPreview(noSize)).toBe('画像 ?×?')
    expect(fifoPreview({ ...noSize, imageWidth: 800 })).toBe('画像 800×?')
  })
})

describe('定型文CSV: 壊れた入力', () => {
  it('空入力・空行だけ・ヘッダのみは0件', () => {
    expect(parseTemplatesCsv('')).toEqual({ rows: [], skipped: 0 })
    expect(parseTemplatesCsv('\n\n\r\n')).toEqual({ rows: [], skipped: 0 })
    expect(parseTemplatesCsv('グループ,メモ,本文\n')).toEqual({ rows: [], skipped: 0 })
    expect(parseTemplatesCsv('グループ,メモ,本文')).toEqual({ rows: [], skipped: 0 })
    expect(parseTemplatesCsv(',,')).toEqual({ rows: [], skipped: 0 })
    expect(parseTemplatesCsv(' , , ')).toEqual({ rows: [], skipped: 0 })
  })

  it('先頭の空行のあとのヘッダもヘッダとして飛ばす', () => {
    const { rows } = parseTemplatesCsv('\n\nグループ,メモ,本文\n連絡,,挨拶文\n')
    expect(rows).toEqual([{ group: '連絡', note: undefined, text: '挨拶文' }])
  })

  it('英語ヘッダ・空白入りヘッダも飛ばし、2行目のヘッダ風データは残す', () => {
    expect(parseTemplatesCsv('group,note,text\n連絡,,本文').rows).toHaveLength(1)
    expect(parseTemplatesCsv('Group, Note , Text\n連絡,,本文').rows).toHaveLength(1)
    const { rows } = parseTemplatesCsv('連絡,,本文\nグループ,メモ,本文')
    expect(rows).toEqual([
      { group: '連絡', note: undefined, text: '本文' },
      { group: 'グループ', note: 'メモ', text: '本文' },
    ])
  })

  it('閉じていない引用符は末尾まで本文として読む（落とさない）', () => {
    expect(parseTemplatesCsv('連絡,メモ,"閉じていない本文').rows).toEqual([
      { group: '連絡', note: 'メモ', text: '閉じていない本文' },
    ])
    expect(parseTemplatesCsv('"一行目\n二行目').rows).toEqual([
      { group: undefined, note: undefined, text: '一行目\n二行目' },
    ])
    expect(parseTemplatesCsv('"').rows).toEqual([])
  })

  it('引用符まわりの緩い入力', () => {
    // 閉じ引用符のあとの文字はそのままつながる
    expect(parseTemplatesCsv('連絡,メモ,"本文"続き').rows[0].text).toBe('本文続き')
    // フィールド途中の素の引用符は文字として残る
    expect(parseTemplatesCsv('連絡,メモ,ab"cd').rows[0].text).toBe('ab"cd')
    // 末尾の二重引用符
    expect(parseTemplatesCsv('連絡,メモ,"a"""').rows[0].text).toBe('a"')
    // 引用された空本文は skipped
    expect(parseTemplatesCsv('連絡,メモ,""')).toEqual({ rows: [], skipped: 1 })
  })

  it('列数がばらばらでも読める', () => {
    const { rows, skipped } = parseTemplatesCsv(
      ['本文だけ', 'メモ,本文2', '連絡,メモ,本文3', '連絡,メモ,本文4,続き,さらに', '連絡,メモ,'].join(
        '\n',
      ),
    )
    expect(rows.map((r) => r.text)).toEqual(['本文だけ', '本文2', '本文3', '本文4,続き,さらに'])
    expect(skipped).toBe(1)
  })

  it('末尾カンマは本文末尾のカンマになる', () => {
    expect(parseTemplatesCsv('連絡,メモ,本文,').rows[0].text).toBe('本文,')
  })

  it('CRだけ・CRLF・LF混在の改行', () => {
    const { rows } = parseTemplatesCsv('連絡,,一\r住所,,二\r\n個人,,三\n')
    expect(rows.map((r) => r.text)).toEqual(['一', '二', '三'])
  })

  it('グループ・メモの前後空白は落とし、本文の空白は保つ', () => {
    const { rows } = parseTemplatesCsv(' 連絡 , メモ , 本文の前後空白 ')
    expect(rows).toEqual([{ group: '連絡', note: 'メモ', text: ' 本文の前後空白 ' }])
  })

  it('BOM付き文字列も読める', () => {
    expect(parseTemplatesCsv('﻿グループ,メモ,本文\n連絡,,挨拶').rows).toEqual([
      { group: '連絡', note: undefined, text: '挨拶' },
    ])
  })

  it('本文が空白だけの行は skipped に数える', () => {
    const { rows, skipped } = parseTemplatesCsv('連絡,メモ,   \n連絡,メモ,本文')
    expect(rows).toHaveLength(1)
    expect(skipped).toBe(1)
  })
})

describe('定型文CSV: バイト列の復号', () => {
  it('空・ASCII・UTF-8 BOM', () => {
    expect(decodeCsvBytes(new Uint8Array())).toBe('')
    expect(decodeCsvBytes(new TextEncoder().encode('a,b,c'))).toBe('a,b,c')
    const bom = new Uint8Array([0xef, 0xbb, 0xbf, ...new TextEncoder().encode('連絡,,本文')])
    expect(decodeCsvBytes(bom)).toBe('連絡,,本文')
  })

  it('Shift_JIS（半角カナ含む）', () => {
    // 「住所,メモ,東京都」のShift_JISバイト列
    const sjis = new Uint8Array([
      143, 90, 143, 138, 44, 131, 129, 131, 130, 44, 147, 140, 139, 158, 147, 115,
    ])
    expect(decodeCsvBytes(sjis)).toBe('住所,メモ,東京都')
    // 「ｶﾀｶﾅ,ﾒﾓ,本文です」のShift_JISバイト列
    const half = new Uint8Array([
      182, 192, 182, 197, 44, 210, 211, 44, 150, 123, 149, 182, 130, 197, 130, 183,
    ])
    expect(decodeCsvBytes(half)).toBe('ｶﾀｶﾅ,ﾒﾓ,本文です')
    expect(parseTemplatesCsv(decodeCsvBytes(sjis)).rows).toEqual([
      { group: '住所', note: 'メモ', text: '東京都' },
    ])
  })
})

describe('定型文CSV: 書き出し往復', () => {
  it('特殊文字・前後空白・空メタが往復で保たれる', () => {
    const items = [
      item('1', 'カンマ,引用"改行\n入り', 300, {
        pinned: true,
        group: '連絡,重要',
        note: 'メモ"付き"',
      }),
      item('2', ' 前後空白 ', 200, { pinned: true }),
      item('3', '"引用で始まる', 100, { pinned: true, group: '個人' }),
    ]
    const { rows, skipped } = parseTemplatesCsv(templatesToCsv(items))
    expect(skipped).toBe(0)
    expect(rows).toEqual([
      { group: undefined, note: undefined, text: ' 前後空白 ' },
      { group: '個人', note: undefined, text: '"引用で始まる' },
      { group: '連絡,重要', note: 'メモ"付き"', text: 'カンマ,引用"改行\n入り' },
    ])
  })

  it('定型文がなければヘッダだけ、ピン留め画像と通常履歴は出ない', () => {
    expect(templatesToCsv([])).toBe('グループ,メモ,本文\r\n')
    expect(templatesToCsv([item('1', '通常'), imageItem('i', 0, { pinned: true })])).toBe(
      'グループ,メモ,本文\r\n',
    )
    expect(parseTemplatesCsv(templatesToCsv([]))).toEqual({ rows: [], skipped: 0 })
  })

  it('取り込んで書き出すとグループ・メモ・本文が保たれる', () => {
    const csv = 'グループ,メモ,本文\r\n連絡,挨拶,お世話になっております\r\n住所,,東京都\r\n'
    const { rows } = parseTemplatesCsv(csv)
    const { items, added, updated } = importTemplates([], rows, 10000)
    expect({ added, updated }).toEqual({ added: 2, updated: 0 })
    expect(parseTemplatesCsv(templatesToCsv(items)).rows).toEqual(
      expect.arrayContaining(rows),
    )
  })
})

describe('定型文の作成・編集・取り込みの端', () => {
  it('ファイル内の重複行は追加1・更新1になる', () => {
    const result = importTemplates(
      [],
      [
        { group: '旧', text: '同じ文' },
        { group: '新', note: 'メモ', text: '同じ文' },
      ],
      10000,
    )
    expect(result.added).toBe(1)
    expect(result.updated).toBe(1)
    expect(result.items).toHaveLength(1)
    expect(result.items[0]).toMatchObject({ group: '新', note: 'メモ', pinned: true })
  })

  it('本文が空白だけの取り込み行は数えない', () => {
    const result = importTemplates([], [{ text: '  ' }, { text: '本文' }], 10000)
    expect(result.added).toBe(1)
    expect(result.updated).toBe(0)
    expect(result.items.map((i) => i.text)).toEqual(['本文'])
  })

  it('存在しないIDの編集と空白本文の編集は何もしない', () => {
    const items = [item('a', '本文', 0, { pinned: true })]
    expect(updateSnippet(items, 'nope', { text: '新' })).toBe(items)
    expect(updateSnippet(items, 'a', { text: '　' })).toBe(items)
  })

  it('編集先が画像の本文（空文字）と重なっても画像は消えない', () => {
    const items = [item('a', '編集中', 0, { pinned: true }), imageItem('img', 0)]
    const next = updateSnippet(items, 'a', { text: '新しい本文' })
    expect(next).toHaveLength(2)
    expect(next.some((i) => i.kind === 'image')).toBe(true)
  })

  it('createSnippet は既存の通常履歴を定型文化し、位置は変えない', () => {
    const items = [item('1', '新しい', 300), item('2', '対象', 200), item('3', '古い', 100)]
    const next = createSnippet(items, { group: '連絡', text: '対象' }, 400)
    expect(next.map((i) => i.id)).toEqual(['1', '2', '3'])
    expect(next[1]).toMatchObject({ pinned: true, group: '連絡', copiedAt: 200 })
  })

  it('snippetGroups は空・通常履歴のみでは空配列', () => {
    expect(snippetGroups([])).toEqual([])
    expect(snippetGroups([item('1', 'a', 0, { group: '通常側' })])).toEqual([])
  })
})

describe('バックアップ: 平文の往復と形式違い', () => {
  it('全フィールドが往復で保たれる', () => {
    const items = [
      item('a', '挨拶', 100, { pinned: true, group: '連絡', note: '朝礼', useCount: 7 }),
      imageItem('img', 90),
      item('b', '通常', 80),
    ]
    const parsed = parseBackup(JSON.stringify(createBackup(items, 12345)))
    expect(parsed).toEqual({
      app: 'pita',
      kind: 'backup',
      version: 1,
      exportedAt: 12345,
      items,
    })
  })

  it('空の履歴も往復できる', () => {
    expect(parseBackup(JSON.stringify(createBackup([], 1))).items).toEqual([])
  })

  it('形式違いはすべて例外', () => {
    const bad = [
      'not json',
      '',
      'null',
      '123',
      '"文字列"',
      '[]',
      '{"app":"pita","kind":"encrypted-backup","items":[]}',
      '{"app":"PITA","kind":"backup","items":[]}',
      '{"app":"pita","kind":"backup","items":{}}',
      '{"app":"pita","kind":"backup"}',
    ]
    for (const text of bad) {
      expect(() => parseBackup(text), text).toThrow('pitaのバックアップファイルではありません')
    }
  })

  it('version/exportedAt が欠け・型違いでも既定値で読む', () => {
    const parsed = parseBackup(
      JSON.stringify({ app: 'pita', kind: 'backup', version: 'x', items: [] }),
    )
    expect(parsed.version).toBe(1)
    expect(parsed.exportedAt).toBe(0)
  })

  it('型の壊れた項目だけ捨てる', () => {
    const text = JSON.stringify({
      app: 'pita',
      kind: 'backup',
      version: 1,
      exportedAt: 0,
      items: [
        item('ok', '正常', 1),
        { id: 1, text: 'x', copiedAt: 1, useCount: 1 },
        { id: 'a', copiedAt: 1, useCount: 1 },
        { id: 'b', text: 'x', copiedAt: '1', useCount: 1 },
        { id: 'c', text: 'x', copiedAt: 1, useCount: '1' },
        null,
        '文字列',
        [1, 2],
      ],
    })
    expect(parseBackup(text).items.map((i) => i.id)).toEqual(['ok'])
  })

  it('isEncryptedBackupText の判定', () => {
    expect(isEncryptedBackupText(JSON.stringify(createBackup([], 1)))).toBe(false)
    expect(isEncryptedBackupText('not json')).toBe(false)
    expect(isEncryptedBackupText('null')).toBe(false)
    expect(isEncryptedBackupText('[]')).toBe(false)
    expect(
      isEncryptedBackupText('{"app":"pita","kind":"encrypted-backup"}'),
    ).toBe(true)
  })
})

describe('バックアップ: 暗号化の往復と異常系', () => {
  it('日本語・絵文字のパスフレーズでも往復できる', async () => {
    const text = await encryptBackup([item('a', '秘密', 100)], '合言葉🔑パス', 200)
    const restored = await decryptBackup(text, '合言葉🔑パス')
    expect(restored.items[0].text).toBe('秘密')
    expect(restored.exportedAt).toBe(200)
  })

  it('同じ内容でも暗号文は毎回変わり、どちらも復号できる', async () => {
    const a = await encryptBackup([item('a', 'x', 1)], 'pass')
    const b = await encryptBackup([item('a', 'x', 1)], 'pass')
    expect(a).not.toBe(b)
    expect((await decryptBackup(a, 'pass')).items).toHaveLength(1)
    expect((await decryptBackup(b, 'pass')).items).toHaveLength(1)
  })

  it('空パスフレーズは暗号化・復号とも例外、空白だけは使える', async () => {
    await expect(encryptBackup([], '')).rejects.toThrow()
    const text = await encryptBackup([item('a', 'x', 1)], '   ')
    expect((await decryptBackup(text, '   ')).items).toHaveLength(1)
    await expect(decryptBackup(text, '')).rejects.toThrow()
  })

  it('改ざん（data/salt/iv）は例外', async () => {
    const text = await encryptBackup([item('a', 'x', 1)], 'pass')
    interface EncryptedJson {
      data: string
      kdf: { salt: string }
      cipher: { iv: string }
    }
    const tamper = (mutate: (obj: EncryptedJson) => void) => {
      const obj = JSON.parse(text) as EncryptedJson
      mutate(obj)
      return JSON.stringify(obj)
    }
    const flip = (s: string) => (s[0] === 'A' ? 'B' : 'A') + s.slice(1)
    await expect(
      decryptBackup(tamper((o) => { o.data = flip(o.data) }), 'pass'),
    ).rejects.toThrow('パスフレーズが違うか、ファイルが壊れています')
    await expect(
      decryptBackup(tamper((o) => { o.kdf.salt = flip(o.kdf.salt) }), 'pass'),
    ).rejects.toThrow()
    await expect(
      decryptBackup(tamper((o) => { o.cipher.iv = flip(o.cipher.iv) }), 'pass'),
    ).rejects.toThrow()
  })

  it('平文バックアップや壊れたJSONを復号しようとすると例外', async () => {
    await expect(
      decryptBackup(JSON.stringify(createBackup([], 1)), 'pass'),
    ).rejects.toThrow('暗号化バックアップではありません')
    await expect(decryptBackup('not json', 'pass')).rejects.toThrow()
    await expect(decryptBackup('null', 'pass')).rejects.toThrow(
      '暗号化バックアップではありません',
    )
  })

  it('kdf/cipher が欠けた・型が壊れた暗号化形式は分かりやすい例外', async () => {
    const base = { app: 'pita', kind: 'encrypted-backup', version: 1, exportedAt: 0 }
    const cases = [
      { ...base },
      { ...base, kdf: { salt: 'AAAA', iterations: 1000 }, data: 'AAAA' },
      { ...base, cipher: { iv: 'AAAA' }, data: 'AAAA' },
      {
        ...base,
        kdf: { salt: 123, iterations: 1000 },
        cipher: { iv: 'AAAA' },
        data: 'AAAA',
      },
      {
        ...base,
        kdf: { salt: '!!!not-base64!!!', iterations: 1000 },
        cipher: { iv: 'AAAA' },
        data: 'AAAA',
      },
    ]
    for (const obj of cases) {
      await expect(decryptBackup(JSON.stringify(obj), 'pass')).rejects.toThrow(
        '暗号化バックアップの形式が壊れています',
      )
    }
  })

  it('異常なiterations（0・負・巨大・小数）は鍵導出前に弾く', async () => {
    const text = await encryptBackup([item('a', 'x', 1)], 'pass')
    for (const iterations of [0, -1, 1.5, 999_999_999]) {
      const obj = JSON.parse(text)
      obj.kdf.iterations = iterations
      await expect(
        decryptBackup(JSON.stringify(obj), 'pass'),
      ).rejects.toThrow('暗号化バックアップの形式が壊れています')
    }
  })
})

describe('バックアップ: merge競合', () => {
  it('空同士・片方だけ', () => {
    expect(mergeHistories([], [])).toEqual([])
    expect(mergeHistories([item('a', 'x', 1)], []).map((i) => i.id)).toEqual(['a'])
    expect(mergeHistories([], [item('b', 'y', 1)]).map((i) => i.id)).toEqual(['b'])
  })

  it('新しい方のグループ・メモを優先し、なければ古い方を残す', () => {
    const current = [item('a', '同じ', 100, { pinned: true, group: '旧', note: '旧メモ' })]
    const incoming = [item('b', '同じ', 200, { pinned: true, group: '新' })]
    const merged = mergeHistories(current, incoming)
    expect(merged).toHaveLength(1)
    expect(merged[0].group).toBe('新')
    expect(merged[0].note).toBe('旧メモ')
    expect(merged[0].copiedAt).toBe(200)
  })

  it('使用回数は大きい方、ピン留めはどちらかにあれば残る', () => {
    const merged = mergeHistories(
      [item('a', '同じ', 200, { useCount: 3 })],
      [item('b', '同じ', 100, { useCount: 9, pinned: true })],
    )
    expect(merged[0]).toMatchObject({ useCount: 9, pinned: true, copiedAt: 200 })
    const unpinned = mergeHistories([item('a', 'x', 1)], [item('b', 'x', 2)])
    expect(unpinned[0].pinned).toBeUndefined()
  })

  it('画像はdataUrlで重複判定し、dataUrlなし画像同士は別物として残る', () => {
    const same = mergeHistories([imageItem('a', 100)], [
      { ...imageItem('b', 200), imageDataUrl: 'data:image/png;base64,a' },
    ])
    expect(same).toHaveLength(1)
    expect(same[0].copiedAt).toBe(200)
    const broken: HistoryItem[] = [
      { id: 'x', text: '', kind: 'image', copiedAt: 100, useCount: 1 },
      { id: 'y', text: '', kind: 'image', copiedAt: 200, useCount: 1 },
    ]
    expect(mergeHistories(broken, [])).toHaveLength(2)
  })

  it('テキスト項目と画像項目は本文が同じ空文字でも別物', () => {
    const merged = mergeHistories([item('t', '', 100)], [imageItem('img', 200)])
    expect(merged).toHaveLength(2)
  })

  it('同じIDで内容が違う項目は、IDを振り直して両方残す', () => {
    const merged = mergeHistories(
      [item('dup', 'こちら', 100)],
      [item('dup', 'あちら', 200)],
    )
    expect(merged).toHaveLength(2)
    expect(new Set(merged.map((i) => i.id)).size).toBe(2)
    expect(merged.map((i) => i.text).sort()).toEqual(['あちら', 'こちら'])
  })

  it('新しい順に並び、同時刻は現在の履歴が先', () => {
    const merged = mergeHistories(
      [item('a', '現在', 100)],
      [item('b', '取込', 100), item('c', '最新', 300)],
    )
    expect(merged.map((i) => i.id)).toEqual(['c', 'a', 'b'])
  })

  it('mergeでも上限10000とピン留め免除を守る', () => {
    const current = manyItems(MAX_HISTORY)
    const incoming = [
      item('pin', '定型文', MAX_HISTORY + 2, { pinned: true }),
      item('new', '新規', MAX_HISTORY + 1),
    ]
    const merged = mergeHistories(current, incoming)
    expect(merged).toHaveLength(MAX_HISTORY + 1)
    expect(merged.some((i) => i.id === 'pin')).toBe(true)
    expect(merged.some((i) => i.id === `t${MAX_HISTORY - 1}`)).toBe(false)
  })

  it('mergeでも画像20上限とピン留め画像免除を守る', () => {
    const images = Array.from({ length: MAX_IMAGES + 3 }, (_, i) =>
      imageItem(`img${i}`, 1000 - i),
    )
    const merged = mergeHistories(images, [imageItem('pin-img', 2000, { pinned: true })])
    expect(merged.filter((i) => i.kind === 'image')).toHaveLength(MAX_IMAGES + 1)
    expect(merged.some((i) => i.id === 'pin-img')).toBe(true)
    // 最古の画像から落ちる
    expect(merged.some((i) => i.id === `img${MAX_IMAGES + 2}`)).toBe(false)
  })
})

describe('位置計算の端', () => {
  const area = { x: 0, y: 0, width: 1920, height: 1040 }
  const size = { width: 420, height: 560 }

  it('作業領域内・ちょうど端の位置はそのまま', () => {
    expect(clampToWorkArea({ x: 100, y: 100 }, size, area)).toEqual({ x: 100, y: 100 })
    expect(clampToWorkArea({ x: 1500, y: 480 }, size, area)).toEqual({ x: 1500, y: 480 })
    expect(clampToWorkArea({ x: 0, y: 0 }, size, area)).toEqual({ x: 0, y: 0 })
  })

  it('片方向だけ作業領域より大きい場合はその方向だけ原点に寄る', () => {
    expect(
      clampToWorkArea({ x: 100, y: 100 }, { width: 3000, height: 560 }, area),
    ).toEqual({ x: 0, y: 100 })
    expect(
      clampToWorkArea({ x: 100, y: 100 }, { width: 420, height: 3000 }, area),
    ).toEqual({ x: 100, y: 0 })
  })

  it('ウィンドウと作業領域が同じ大きさなら原点固定', () => {
    expect(
      clampToWorkArea({ x: 500, y: 500 }, { width: 1920, height: 1040 }, area),
    ).toEqual({ x: 0, y: 0 })
  })

  it('原点がずれた作業領域（サブモニタ）でもクランプする', () => {
    const sub = { x: 1920, y: -200, width: 1280, height: 720 }
    expect(clampToWorkArea({ x: 0, y: -500 }, size, sub)).toEqual({ x: 1920, y: -200 })
    expect(clampToWorkArea({ x: 9999, y: 9999 }, size, sub)).toEqual({
      x: 1920 + 1280 - 420,
      y: -200 + 720 - 560,
    })
    expect(
      computeDisplayPosition('center', {
        cursor: { x: 0, y: 0 },
        size,
        workArea: sub,
        previous: null,
      }),
    ).toEqual({ x: 1920 + 430, y: -200 + 80 })
  })

  it('カーソルが右下隅でもはみ出さない', () => {
    expect(
      computeDisplayPosition('cursor', {
        cursor: { x: 1919, y: 1039 },
        size,
        workArea: area,
        previous: null,
      }),
    ).toEqual({ x: 1500, y: 480 })
    expect(CURSOR_OFFSET).toBe(12)
  })

  it('中央配置は奇数差でも整数座標になる', () => {
    const odd = { x: 0, y: 0, width: 1001, height: 701 }
    expect(
      computeDisplayPosition('center', {
        cursor: { x: 0, y: 0 },
        size: { width: 400, height: 500 },
        workArea: odd,
        previous: null,
      }),
    ).toEqual({ x: 300, y: 100 })
  })

  it('前回位置が作業領域外なら寄せ、原点(0,0)は有効な前回位置', () => {
    expect(
      computeDisplayPosition('previous', {
        cursor: { x: 500, y: 500 },
        size,
        workArea: area,
        previous: { x: 9999, y: -50 },
      }),
    ).toEqual({ x: 1500, y: 0 })
    expect(
      computeDisplayPosition('previous', {
        cursor: { x: 500, y: 500 },
        size,
        workArea: area,
        previous: { x: 0, y: 0 },
      }),
    ).toEqual({ x: 0, y: 0 })
  })

  it('表示位置モードの判定', () => {
    expect(isDisplayPositionMode('cursor')).toBe(true)
    expect(isDisplayPositionMode('center')).toBe(true)
    expect(isDisplayPositionMode('previous')).toBe(true)
    for (const bad of ['CURSOR', '', null, undefined, 0, {}, ['cursor']]) {
      expect(isDisplayPositionMode(bad)).toBe(false)
    }
  })
})

describe('バージョン比較の境界と壊れた形式', () => {
  it('parseVersion の境界', () => {
    expect(parseVersion('V2.0.0')).toEqual([2, 0, 0])
    expect(parseVersion('  v1.2.3  ')).toEqual([1, 2, 3])
    expect(parseVersion('01.02.003')).toEqual([1, 2, 3])
    expect(parseVersion('0.0.0')).toEqual([0, 0, 0])
    expect(parseVersion('10.20.30')).toEqual([10, 20, 30])
  })

  it('parseVersion の壊れた形式は null', () => {
    for (const bad of ['', 'v', '1', '1.2', 'v1.2', '1.2.x', 'a.b.c', 'release-1.2.3', '-1.2.3', '1..3']) {
      expect(parseVersion(bad), bad).toBeNull()
    }
  })

  it('isNewerVersion は数値として比べる（0.10 > 0.9）', () => {
    expect(isNewerVersion('0.9.9', '0.10.0')).toBe(true)
    expect(isNewerVersion('0.10.0', '0.9.9')).toBe(false)
    expect(isNewerVersion('0.999.999', '1.0.0')).toBe(true)
    expect(isNewerVersion('1.0.0', '0.999.999')).toBe(false)
    expect(isNewerVersion('v1.2.3', '1.2.3')).toBe(false)
    expect(isNewerVersion('1.2.3', '1.2.4')).toBe(true)
    expect(isNewerVersion('1.2.3', '1.3.0')).toBe(true)
    expect(isNewerVersion('1.2.3', '2.0.0')).toBe(true)
  })

  it('どちらかが壊れていれば新しいとは判定しない', () => {
    expect(isNewerVersion('broken', '9.9.9')).toBe(false)
    expect(isNewerVersion('1.0.0', 'latest')).toBe(false)
    expect(isNewerVersion('', '')).toBe(false)
  })

  it('updateFromRelease の端', () => {
    // vなしタグ、本文の空白、URL欠け
    expect(updateFromRelease('0.1.0', { tag_name: '0.2.0', body: '  ' })).toEqual({
      version: '0.2.0',
      notes: undefined,
      url: 'https://github.com/ksshmyr/pita/releases',
    })
    // 空文字URLは既定URLに倒す
    expect(
      updateFromRelease('0.1.0', { tag_name: 'v0.2.0', html_url: '' })?.url,
    ).toBe('https://github.com/ksshmyr/pita/releases')
    // 本文は前後空白を落とす
    expect(
      updateFromRelease('0.1.0', { tag_name: 'v0.2.0', body: '  新機能\n' })?.notes,
    ).toBe('新機能')
    // 壊れたタグ・古い版・空タグ
    expect(updateFromRelease('0.1.0', { tag_name: 'release-2' })).toBeNull()
    expect(updateFromRelease('0.2.0', { tag_name: 'v0.1.0' })).toBeNull()
    expect(updateFromRelease('0.1.0', { tag_name: '' })).toBeNull()
    expect(
      updateFromRelease('0.1.0', { tag_name: 'v0.2.0', draft: false, prerelease: false }),
    ).not.toBeNull()
  })
})

describe('moveSelection の端', () => {
  it('大きなdeltaでも端で止まる', () => {
    expect(moveSelection(0, 100, 5)).toBe(4)
    expect(moveSelection(4, -100, 5)).toBe(0)
    expect(moveSelection(2, 0, 5)).toBe(2)
  })

  it('未選択でdelta0なら未選択のまま', () => {
    expect(moveSelection(-1, 0, 5)).toBe(-1)
    expect(moveSelection(-1, 1, 1)).toBe(0)
    expect(moveSelection(-1, -1, 1)).toBe(0)
  })

  it('現在位置が範囲外でも範囲内へ寄る', () => {
    expect(moveSelection(99, -1, 5)).toBe(4)
    expect(moveSelection(99, 1, 5)).toBe(4)
    expect(moveSelection(0, 1, 1)).toBe(0)
    expect(moveSelection(0, -1, 0)).toBe(-1)
    expect(moveSelection(-1, 1, 0)).toBe(-1)
  })
})

describe('quickKey の端', () => {
  it('キー割り当ての全範囲', () => {
    expect(quickKeyForIndex(0)).toBe('1')
    expect(quickKeyForIndex(8)).toBe('9')
    expect(quickKeyForIndex(9)).toBe('a')
    expect(quickKeyForIndex(34)).toBe('z')
    expect(quickKeyForIndex(35)).toBe('')
    expect(quickKeyForIndex(-1)).toBe('')
    expect(quickKeyForIndex(1.5)).toBe('')
  })

  it('逆引きは1文字だけ受け付ける', () => {
    expect(indexForQuickKey('9')).toBe(8)
    expect(indexForQuickKey('z')).toBe(34)
    expect(indexForQuickKey('Z')).toBe(34)
    expect(indexForQuickKey('0')).toBe(-1)
    expect(indexForQuickKey('')).toBe(-1)
    expect(indexForQuickKey('ab')).toBe(-1)
    expect(indexForQuickKey('12')).toBe(-1)
    expect(indexForQuickKey(' ')).toBe(-1)
    expect(indexForQuickKey('１')).toBe(-1)
    expect(indexForQuickKey('Enter')).toBe(-1)
  })

  it('表示上限25件ぶんのキーがある', () => {
    for (let i = 0; i < DISPLAY_LIMIT; i++) {
      expect(indexForQuickKey(quickKeyForIndex(i))).toBe(i)
    }
  })
})

describe('formatRelativeTime の境界', () => {
  const now = new Date('2026-12-19T12:00:00').getTime()
  const min = 60000
  const hour = 60 * min
  const day = 24 * hour

  it('分・時間・日の切り替わり', () => {
    expect(formatRelativeTime(now, now)).toBe('今')
    expect(formatRelativeTime(now - 59_999, now)).toBe('今')
    expect(formatRelativeTime(now - min, now)).toBe('1分前')
    expect(formatRelativeTime(now - 59 * min - 59_999, now)).toBe('59分前')
    expect(formatRelativeTime(now - hour, now)).toBe('1時間前')
    expect(formatRelativeTime(now - 23 * hour - 59 * min, now)).toBe('23時間前')
    expect(formatRelativeTime(now - day, now)).toBe('1日前')
    expect(formatRelativeTime(now - 29 * day, now)).toBe('29日前')
  })

  it('30日以上は月/日表示', () => {
    const old = new Date('2026-11-19T12:00:00').getTime()
    expect(now - old).toBe(30 * day)
    expect(formatRelativeTime(old, now)).toBe('11/19')
    expect(formatRelativeTime(new Date('2025-01-05T12:00:00').getTime(), now)).toBe('1/5')
  })

  it('未来の時刻は「今」に寄せる', () => {
    expect(formatRelativeTime(now + hour, now)).toBe('今')
    expect(formatRelativeTime(now + 365 * day, now)).toBe('今')
  })
})

describe('storage（Web版フォールバック）の端', () => {
  function stubLocalStorage(initial: Record<string, string> = {}) {
    const store = new Map(Object.entries(initial))
    vi.stubGlobal('localStorage', {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => store.set(key, value),
    })
    return store
  }

  it('未保存なら空、保存したものが読み戻せる', async () => {
    stubLocalStorage()
    expect(await loadStoredHistory()).toEqual([])
    const items = [item('a', 'hello', 100)]
    await saveStoredHistory(items)
    expect(await loadStoredHistory()).toEqual(items)
    vi.unstubAllGlobals()
  })

  it('壊れた保存内容は例外か空に倒れる', async () => {
    stubLocalStorage({ 'pita-history': 'not json' })
    await expect(loadStoredHistory()).rejects.toThrow()
    stubLocalStorage({ 'pita-history': '{"unknown":true}' })
    expect(await loadStoredHistory()).toEqual([])
    stubLocalStorage({ 'pita-history': '[{"text":"ok"},null,{"text":1},"x"]' })
    const loaded = await loadStoredHistory()
    expect(loaded).toHaveLength(1)
    expect(loaded[0].text).toBe('ok')
    vi.unstubAllGlobals()
  })

  it('暗号化形式はWeb版では読めず例外（平文へ落とさない）', async () => {
    stubLocalStorage({
      'pita-history': JSON.stringify({ v: 2, enc: 'dpapi', data: 'AAAA' }),
    })
    await expect(loadStoredHistory()).rejects.toThrow(
      '暗号化された履歴はWindows版でしか読めません',
    )
    vi.unstubAllGlobals()
  })
})

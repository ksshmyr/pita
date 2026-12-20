import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { HistoryItem } from './history'

/**
 * 保存先移行（第1段階: history.dpapi）＋容量ガード（第0段階）のテスト。
 * TauriコマンドとlocalStorageをモックし、移行・フォールバック・
 * 落とす順序を検証する。実機のDPAPIとファイル書き込みは未検証
 * （docs/storage-measurement.md）。
 */

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }))

vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke }))

function item(id: string, text: string, extra: Partial<HistoryItem> = {}): HistoryItem {
  return { id, text, copiedAt: 1000, useCount: 1, ...extra }
}

function imageItem(
  id: string,
  dataUrlLength: number,
  extra: Partial<HistoryItem> = {},
): HistoryItem {
  return item(id, '', {
    kind: 'image',
    imageDataUrl: `data:image/png;base64,${'A'.repeat(dataUrlLength)}`,
    imageWidth: 100,
    imageHeight: 100,
    ...extra,
  })
}

let store: Map<string, string>

function stubLocalStorage(initial: Record<string, string> = {}) {
  store = new Map(Object.entries(initial))
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => store.set(key, value),
    removeItem: (key: string) => store.delete(key),
  })
  return store
}

function setTauri(enabled: boolean) {
  vi.stubGlobal('window', enabled ? { __TAURI_INTERNALS__: {} } : {})
}

/** 旧形式envelope（DPAPI暗号文のbase64）をモック暗号化で作る */
function legacyEnvelope(items: HistoryItem[]): string {
  const bytes = new TextEncoder().encode(JSON.stringify(items))
  let binary = ''
  for (const byte of bytes) binary += String.fromCharCode(byte)
  return JSON.stringify({ v: 2, enc: 'dpapi', data: btoa(binary) })
}

interface FakeBackend {
  file: string | null
  saveCalls: string[]
}

/** Rust側コマンドの偽実装。encrypt/decryptは恒等変換で代用する。 */
function fakeTauriBackend(initialFile: string | null = null): FakeBackend {
  const state: FakeBackend = { file: initialFile, saveCalls: [] }
  mocks.invoke.mockImplementation(
    async (command: string, args?: Record<string, unknown>) => {
      switch (command) {
        case 'load_history':
          return state.file
        case 'save_history':
          state.saveCalls.push(args?.plaintext as string)
          state.file = args?.plaintext as string
          return undefined
        case 'encrypt_history':
          return Array.from(new TextEncoder().encode(args?.plaintext as string))
        case 'decrypt_history':
          return new TextDecoder().decode(new Uint8Array(args?.data as number[]))
        default:
          throw new Error(`unknown command: ${command}`)
      }
    },
  )
  return state
}

async function importStorage() {
  return import('./storage')
}

beforeEach(() => {
  vi.resetModules()
  mocks.invoke.mockReset()
  stubLocalStorage()
  setTauri(true)
})

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('loadStoredHistory（ファイル主経路と移行）', () => {
  it('ファイルがあればそれを読み、旧localStorageには触らない', async () => {
    const fileItems = [item('f1', 'ファイル側')]
    const legacyItems = [item('l1', '旧側')]
    fakeTauriBackend(JSON.stringify(fileItems))
    stubLocalStorage({ 'pita-history': legacyEnvelope(legacyItems) })
    const { loadStoredHistory } = await importStorage()

    expect(await loadStoredHistory()).toEqual(fileItems)
    expect(store.has('pita-history')).toBe(true)
  })

  it('ファイルが無く旧envelopeがあれば移行し、確認後に旧キーを消す', async () => {
    const legacyItems = [item('a', 'ひとつ'), item('b', 'ふたつ')]
    const backend = fakeTauriBackend(null)
    stubLocalStorage({ 'pita-history': legacyEnvelope(legacyItems) })
    const { loadStoredHistory } = await importStorage()

    expect(await loadStoredHistory()).toEqual(legacyItems)
    expect(backend.saveCalls).toEqual([JSON.stringify(legacyItems)])
    expect(backend.file).toBe(JSON.stringify(legacyItems))
    expect(store.has('pita-history')).toBe(false)
  })

  it('ファイルが無く旧平文JSONがあれば移行する', async () => {
    const legacyItems = [item('a', '平文時代')]
    const backend = fakeTauriBackend(null)
    stubLocalStorage({ 'pita-history': JSON.stringify(legacyItems) })
    const { loadStoredHistory } = await importStorage()

    expect(await loadStoredHistory()).toEqual(legacyItems)
    expect(backend.file).toBe(JSON.stringify(legacyItems))
    expect(store.has('pita-history')).toBe(false)
  })

  it('移行の読み戻しで件数が一致しなければ旧キーを残す', async () => {
    const legacyItems = [item('a', 'ひとつ'), item('b', 'ふたつ')]
    let loadCount = 0
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === 'load_history') {
        loadCount += 1
        return loadCount === 1 ? null : '[]'
      }
      if (command === 'save_history') return undefined
      if (command === 'decrypt_history') return JSON.stringify(legacyItems)
      throw new Error(`unknown command: ${command}`)
    })
    stubLocalStorage({ 'pita-history': legacyEnvelope(legacyItems) })
    const { loadStoredHistory } = await importStorage()

    expect(await loadStoredHistory()).toEqual(legacyItems)
    expect(store.has('pita-history')).toBe(true)
  })

  it('移行のファイル書き込みに失敗しても旧データを読めて旧キーが残る', async () => {
    const legacyItems = [item('a', 'ひとつ')]
    mocks.invoke.mockImplementation(
      async (command: string, args?: Record<string, unknown>) => {
        if (command === 'load_history') return null
        if (command === 'save_history') throw new Error('disk full')
        if (command === 'decrypt_history') {
          return new TextDecoder().decode(new Uint8Array(args?.data as number[]))
        }
        throw new Error(`unknown command: ${command}`)
      },
    )
    stubLocalStorage({ 'pita-history': legacyEnvelope(legacyItems) })
    const { loadStoredHistory } = await importStorage()

    expect(await loadStoredHistory()).toEqual(legacyItems)
    expect(store.has('pita-history')).toBe(true)
  })

  it('ファイル読込に失敗したら旧経路へフォールバックする', async () => {
    const legacyItems = [item('a', '旧側で救済')]
    mocks.invoke.mockImplementation(
      async (command: string, args?: Record<string, unknown>) => {
        if (command === 'load_history') throw new Error('decrypt failed')
        if (command === 'decrypt_history') {
          return new TextDecoder().decode(new Uint8Array(args?.data as number[]))
        }
        throw new Error(`unknown command: ${command}`)
      },
    )
    stubLocalStorage({ 'pita-history': legacyEnvelope(legacyItems) })
    const { loadStoredHistory } = await importStorage()

    expect(await loadStoredHistory()).toEqual(legacyItems)
  })

  it('ファイル読込に失敗し旧経路にも無ければ例外（空で上書きさせない）', async () => {
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === 'load_history') throw new Error('decrypt failed')
      throw new Error(`unknown command: ${command}`)
    })
    const { loadStoredHistory } = await importStorage()

    await expect(loadStoredHistory()).rejects.toThrow('decrypt failed')
  })

  it('ファイルの中身が壊れていれば旧経路へフォールバックする', async () => {
    const legacyItems = [item('a', '旧側')]
    fakeTauriBackend('{壊れたJSON')
    stubLocalStorage({ 'pita-history': JSON.stringify(legacyItems) })
    const { loadStoredHistory } = await importStorage()

    expect(await loadStoredHistory()).toEqual(legacyItems)
  })

  it('ファイルも旧経路も無ければ空', async () => {
    fakeTauriBackend(null)
    const { loadStoredHistory } = await importStorage()

    expect(await loadStoredHistory()).toEqual([])
  })
})

describe('saveStoredHistory（ファイル主経路と退避）', () => {
  it('Windows版はファイルへ保存し、localStorageには書かない', async () => {
    const items = [item('a', 'hello')]
    const backend = fakeTauriBackend(null)
    const { saveStoredHistory } = await importStorage()

    const result = await saveStoredHistory(items)
    expect(result).toEqual({ backend: 'file', fellBack: false, dropped: [] })
    expect(backend.file).toBe(JSON.stringify(items))
    expect(store.size).toBe(0)
  })

  it('ファイル保存に失敗しファイルが無ければ旧経路へ退避する', async () => {
    const items = [item('a', 'hello')]
    mocks.invoke.mockImplementation(
      async (command: string, args?: Record<string, unknown>) => {
        if (command === 'save_history') throw new Error('app_data_dir unwritable')
        if (command === 'load_history') return null
        if (command === 'encrypt_history') {
          return Array.from(new TextEncoder().encode(args?.plaintext as string))
        }
        throw new Error(`unknown command: ${command}`)
      },
    )
    const { saveStoredHistory } = await importStorage()

    const result = await saveStoredHistory(items)
    expect(result.backend).toBe('localStorage')
    expect(result.fellBack).toBe(true)
    const envelope = JSON.parse(store.get('pita-history') as string) as {
      v: number
      enc: string
    }
    expect(envelope.v).toBe(2)
    expect(envelope.enc).toBe('dpapi')
  })

  it('ファイルが既にあるのに保存失敗したら旧経路へ書かず例外（新旧分岐防止）', async () => {
    const items = [item('a', 'hello'), item('b', 'world')]
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === 'save_history') throw new Error('disk full')
      if (command === 'load_history') return JSON.stringify([item('old', '旧')])
      throw new Error(`unknown command: ${command}`)
    })
    const { saveStoredHistory } = await importStorage()

    await expect(saveStoredHistory(items)).rejects.toThrow('disk full')
    expect(store.size).toBe(0)
  })

  it('読み込みでファイル存在を確認済みなら保存失敗時に退避しない', async () => {
    const backend = fakeTauriBackend(JSON.stringify([item('old', '旧')]))
    const { loadStoredHistory, saveStoredHistory } = await importStorage()
    await loadStoredHistory()

    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === 'save_history') throw new Error('disk full')
      throw new Error(`unexpected command: ${command}`)
    })
    await expect(saveStoredHistory([item('a', 'hello')])).rejects.toThrow('disk full')
    expect(backend.file).toBe(JSON.stringify([item('old', '旧')]))
    expect(store.size).toBe(0)
  })
})

describe('容量ガード（第0段階）', () => {
  it('1件上限を超えるテキストと画像は保存対象から外れ、他は保存される', async () => {
    const backend = fakeTauriBackend(null)
    const { saveStoredHistory, MAX_TEXT_ITEM_BYTES, MAX_IMAGE_ITEM_CHARS } =
      await importStorage()
    const items = [
      item('huge-text', 'a'.repeat(MAX_TEXT_ITEM_BYTES + 1)),
      imageItem('huge-image', MAX_IMAGE_ITEM_CHARS),
      item('normal', 'ふつう'),
    ]

    const result = await saveStoredHistory(items)
    expect(result.dropped.map((i) => i.id)).toEqual(['huge-text', 'huge-image'])
    expect(JSON.parse(backend.file as string)).toEqual([items[2]])
  })

  it('予算超過では古い画像→古いテキストの順に落とし、ピン留めは落とさない', async () => {
    const { dropOldestToFit } = await importStorage()
    // 新しい順。サイズは本文長で調整する
    const items = [
      item('text-new', 'n'.repeat(100)),
      imageItem('image-mid', 100),
      item('text-mid', 'm'.repeat(100)),
      imageItem('image-old', 100),
      item('text-old', 'o'.repeat(100)),
      item('pinned-old', 'p'.repeat(100), { pinned: true }),
    ]
    const sizeOf = (list: HistoryItem[]) =>
      list.reduce((sum, i) => sum + JSON.stringify(i).length + 1, 2)
    const measure = (i: HistoryItem) => JSON.stringify(i).length + 1

    // 画像2件分だけ落とせば収まる予算
    const budgetForImages = sizeOf(items) - measure(items[3]) - measure(items[1])
    const afterImages = dropOldestToFit(items, budgetForImages, measure)
    expect(afterImages.dropped.map((i) => i.id)).toEqual(['image-mid', 'image-old'])
    expect(afterImages.kept.map((i) => i.id)).toEqual([
      'text-new',
      'text-mid',
      'text-old',
      'pinned-old',
    ])

    // サイズキャッシュがあっても書き換えられた項目は新しいサイズで測る
    const mutable = item('mutable', 'x'.repeat(10))
    expect(dropOldestToFit([mutable], 200).kept).toHaveLength(1)
    mutable.text = 'x'.repeat(500)
    expect(dropOldestToFit([mutable], 200).kept).toHaveLength(0)

    // さらに古いテキストまで落とす予算でもピン留めは残る
    const tiny = dropOldestToFit(items, 10, measure)
    expect(tiny.kept.map((i) => i.id)).toEqual(['pinned-old'])
    expect(tiny.dropped.map((i) => i.id)).toEqual([
      'text-new',
      'image-mid',
      'text-mid',
      'image-old',
      'text-old',
    ])
  })

  it('保存失敗時はまず古い画像1件を落として再試行する', async () => {
    const items = [
      item('text-new', 'new'),
      imageItem('image-new', 10),
      imageItem('image-old', 10),
    ]
    const saved: string[] = []
    mocks.invoke.mockImplementation(
      async (command: string, args?: Record<string, unknown>) => {
        if (command === 'save_history') {
          const plaintext = args?.plaintext as string
          if (plaintext.includes('image-old')) throw new Error('disk full')
          saved.push(plaintext)
          return undefined
        }
        throw new Error(`unknown command: ${command}`)
      },
    )
    const { saveStoredHistory } = await importStorage()

    const result = await saveStoredHistory(items)
    expect(result.backend).toBe('file')
    expect(result.dropped.map((i) => i.id)).toEqual(['image-old'])
    expect(
      (JSON.parse(saved[0]) as HistoryItem[]).map((i) => i.id),
    ).toEqual(['text-new', 'image-new'])
  })

  it('保存が失敗し続ける場合は画像全部→古いテキストの順に落とす', async () => {
    const items = [
      item('text-1', 'a'.repeat(500)),
      item('text-2', 'b'.repeat(500)),
      imageItem('image-1', 500),
      item('text-3', 'c'.repeat(500)),
      imageItem('image-2', 500),
      item('text-4', 'd'.repeat(500)),
    ]
    let finalSaved = ''
    mocks.invoke.mockImplementation(
      async (command: string, args?: Record<string, unknown>) => {
        if (command === 'save_history') {
          const plaintext = args?.plaintext as string
          // text-1 だけなら入る容量しかない想定
          if (plaintext.length > 700) throw new Error('disk full')
          finalSaved = plaintext
          return undefined
        }
        throw new Error(`unknown command: ${command}`)
      },
    )
    const { saveStoredHistory } = await importStorage()

    const result = await saveStoredHistory(items)
    expect(result.backend).toBe('file')
    // 画像が先に全部落ち、その後テキストが古い側から落ちる
    expect(result.dropped.map((i) => i.id)).toEqual([
      'image-2',
      'image-1',
      'text-2',
      'text-3',
      'text-4',
    ])
    expect((JSON.parse(finalSaved) as HistoryItem[]).map((i) => i.id)).toEqual([
      'text-1',
    ])
  })

  it('旧経路へ退避するときはlocalStorage予算に収まるよう古い順に落とす', async () => {
    // 1件900KB×6件=約5.4MB。envelope予算（平文約3.3MB）には収まらない
    const items = Array.from({ length: 6 }, (_, i) =>
      item(`t${i}`, 'a'.repeat(900_000)),
    )
    mocks.invoke.mockImplementation(
      async (command: string, args?: Record<string, unknown>) => {
        if (command === 'save_history') throw new Error('unwritable')
        if (command === 'load_history') return null
        if (command === 'encrypt_history') {
          return Array.from(new TextEncoder().encode(args?.plaintext as string))
        }
        throw new Error(`unknown command: ${command}`)
      },
    )
    const { saveStoredHistory, LOCAL_STORAGE_BUDGET_CHARS } = await importStorage()

    const result = await saveStoredHistory(items)
    expect(result.fellBack).toBe(true)
    // 新しい3件が残り、古い3件が落ちる
    expect(result.dropped.map((i) => i.id)).toEqual(['t3', 't4', 't5'])
    expect((store.get('pita-history') as string).length).toBeLessThanOrEqual(
      LOCAL_STORAGE_BUDGET_CHARS,
    )
  })

  it('Web版で容量超過したら落として再試行し、落とした分を返す', async () => {
    setTauri(false)
    const quota = 2000
    vi.stubGlobal('localStorage', {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => {
        if (value.length > quota) {
          const error = new Error('quota')
          error.name = 'QuotaExceededError'
          throw error
        }
        store.set(key, value)
      },
      removeItem: (key: string) => store.delete(key),
    })
    const items = Array.from({ length: 6 }, (_, i) =>
      item(`t${i}`, 'a'.repeat(500)),
    )
    const { saveStoredHistory } = await importStorage()

    const result = await saveStoredHistory(items)
    expect(result.backend).toBe('localStorage')
    expect(result.fellBack).toBe(false)
    expect(result.dropped.length).toBeGreaterThan(0)
    // 落ちるのは古い方から
    expect(result.dropped.map((i) => i.id)).toContain('t5')
    expect((store.get('pita-history') as string).length).toBeLessThanOrEqual(quota)
  })
})

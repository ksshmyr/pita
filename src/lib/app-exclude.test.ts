import { describe, expect, it } from 'vitest'
import {
  checkAppExcluded,
  createAppExcludeRule,
  invalidAppExcludeRules,
  parseAppExcludeRules,
  parseClipboardSource,
  type AppExcludeRule,
} from './app-exclude'
import { shouldRecord, shouldRecordImage } from './clipboard'

const app = (pattern: string): AppExcludeRule => ({ id: `app-${pattern}`, kind: 'app', pattern })
const title = (pattern: string): AppExcludeRule => ({
  id: `title-${pattern}`,
  kind: 'title',
  pattern,
})

describe('checkAppExcluded: 平文（部分一致）が既定', () => {
  it('実行ファイル名の部分一致・大文字小文字無視で除外する', () => {
    const source = { processName: 'KeePass.exe', windowTitle: 'Database.kdbx - KeePass' }
    expect(checkAppExcluded(source, [app('keepass')])).toEqual({
      excluded: true,
      rule: app('keepass'),
    })
    expect(checkAppExcluded(source, [app('KeePass.exe')]).excluded).toBe(true)
    expect(checkAppExcluded(source, [app('1password')]).excluded).toBe(false)
  })

  it('ウィンドウタイトルの部分一致で除外する', () => {
    const source = { processName: 'chrome.exe', windowTitle: '○○銀行 ログイン - Google Chrome' }
    expect(checkAppExcluded(source, [title('銀行')]).excluded).toBe(true)
    expect(checkAppExcluded(source, [title('証券')]).excluded).toBe(false)
  })

  it('アプリ指定はタイトルに、タイトル指定は実行ファイル名に当たらない', () => {
    const source = { processName: 'chrome.exe', windowTitle: 'KeePass の使い方' }
    expect(checkAppExcluded(source, [app('keepass')]).excluded).toBe(false)
    expect(checkAppExcluded(source, [title('chrome.exe')]).excluded).toBe(false)
  })

  it('平文では正規表現の記号をそのままの文字として見る', () => {
    const source = { processName: 'axb.exe', windowTitle: 'a(b' }
    expect(checkAppExcluded(source, [app('a.b')]).excluded).toBe(false)
    expect(checkAppExcluded({ processName: 'a.b.exe' }, [app('a.b')]).excluded).toBe(true)
    expect(checkAppExcluded(source, [title('a(b')]).excluded).toBe(true)
  })

  it('フルパスで書かれたアプリ指定はファイル名部分で照合する', () => {
    const source = { processName: 'KeePass.exe' }
    expect(
      checkAppExcluded(source, [app('C:\\Program Files\\KeePass\\KeePass.exe')]).excluded,
    ).toBe(true)
    expect(checkAppExcluded(source, [app('C:/Tools/KeePass.exe')]).excluded).toBe(true)
  })

  it('空・空白だけのルールは無視する', () => {
    const source = { processName: 'KeePass.exe', windowTitle: 'KeePass' }
    expect(checkAppExcluded(source, [app(''), app('   '), title('')]).excluded).toBe(false)
    expect(checkAppExcluded(source, []).excluded).toBe(false)
    expect(checkAppExcluded(source, undefined).excluded).toBe(false)
  })
})

describe('checkAppExcluded: source不明は素通し（Web版・取得失敗）', () => {
  const rules = [app('keepass'), title('銀行')]
  it('source自体がなければ除外しない', () => {
    expect(checkAppExcluded(null, rules).excluded).toBe(false)
    expect(checkAppExcluded(undefined, rules).excluded).toBe(false)
    expect(checkAppExcluded({}, rules).excluded).toBe(false)
  })

  it('対象フィールドだけ欠けていればそのルールは当たらない', () => {
    expect(checkAppExcluded({ windowTitle: '通常のメモ' }, rules).excluded).toBe(false)
    expect(checkAppExcluded({ processName: 'notepad.exe' }, rules).excluded).toBe(false)
    expect(checkAppExcluded({ processName: null, windowTitle: null }, rules).excluded).toBe(
      false,
    )
    expect(checkAppExcluded({ processName: '', windowTitle: '' }, rules).excluded).toBe(false)
  })
})

describe('checkAppExcluded: 正規表現モード（既存の除外パターン形式に合わせる）', () => {
  it('正規表現で照合し、大文字小文字は区別しない（Windowsの名前のため）', () => {
    const source = { processName: 'KeePass.exe', windowTitle: '○○銀行 ログイン' }
    expect(checkAppExcluded(source, [app('^keepass\\.exe$')], 'regex').excluded).toBe(true)
    expect(checkAppExcluded(source, [app('^keepass$')], 'regex').excluded).toBe(false)
    expect(checkAppExcluded(source, [title('銀行.*ログイン')], 'regex').excluded).toBe(true)
  })

  it('壊れた正規表現は無視し、警告対象として返せる', () => {
    const source = { processName: 'KeePass.exe' }
    expect(checkAppExcluded(source, [app('([')], 'regex').excluded).toBe(false)
    expect(invalidAppExcludeRules([app('(['), title('^ok'), app('')], 'regex')).toEqual([
      app('(['),
    ])
    // 平文モードでは記号も通常の文字なので警告しない
    expect(invalidAppExcludeRules([app('([')], 'plain')).toEqual([])
  })
})

describe('parseClipboardSource: Rustイベントのpayload検証', () => {
  it('processName / windowTitle を取り出す', () => {
    expect(
      parseClipboardSource({ processName: 'KeePass.exe', windowTitle: 'KeePass' }),
    ).toEqual({ processName: 'KeePass.exe', windowTitle: 'KeePass' })
    expect(parseClipboardSource({ processName: 'notepad.exe', windowTitle: null })).toEqual({
      processName: 'notepad.exe',
      windowTitle: null,
    })
  })

  it('旧形式（payloadなし）や壊れた値は null（不明）にする', () => {
    expect(parseClipboardSource(null)).toBeNull()
    expect(parseClipboardSource(undefined)).toBeNull()
    expect(parseClipboardSource('KeePass.exe')).toBeNull()
    expect(parseClipboardSource({ processName: 42, windowTitle: {} })).toBeNull()
    expect(parseClipboardSource({ processName: '', windowTitle: '  ' })).toBeNull()
  })
})

describe('parseAppExcludeRules: localStorageの復元', () => {
  it('保存したルールをそのまま読める', () => {
    const rules = [app('keepass'), title('銀行')]
    expect(parseAppExcludeRules(JSON.stringify(rules))).toEqual(rules)
  })

  it('未保存・壊れたJSON・配列でない値は空にする', () => {
    expect(parseAppExcludeRules(null)).toEqual([])
    expect(parseAppExcludeRules('')).toEqual([])
    expect(parseAppExcludeRules('{broken')).toEqual([])
    expect(parseAppExcludeRules('{"kind":"app"}')).toEqual([])
  })

  it('不正な要素は落とし、id欠けは補う。編集中の空ルールは残す', () => {
    const parsed = parseAppExcludeRules(
      JSON.stringify([
        { kind: 'app', pattern: 'keepass' },
        { kind: 'unknown', pattern: 'x' },
        { kind: 'title', pattern: 42 },
        'keepass',
        { id: 'blank', kind: 'app', pattern: '' },
      ]),
    )
    expect(parsed).toHaveLength(2)
    expect(parsed[0]).toMatchObject({ kind: 'app', pattern: 'keepass' })
    expect(parsed[0].id).toBeTruthy()
    expect(parsed[1]).toEqual({ id: 'blank', kind: 'app', pattern: '' })
  })

  it('createAppExcludeRule は一意なidを持つ空ルールを作る', () => {
    const a = createAppExcludeRule()
    const b = createAppExcludeRule('title')
    expect(a).toMatchObject({ kind: 'app', pattern: '' })
    expect(b.kind).toBe('title')
    expect(a.id).not.toBe(b.id)
  })
})

describe('shouldRecord / shouldRecordImage への統合', () => {
  const rules = [app('keepass'), title('銀行')]
  const secretSource = { processName: 'KeePass.exe', windowTitle: 'KeePass' }

  it('除外アプリからの通常テキストも記録しない', () => {
    expect(
      shouldRecord(null, '普通のメモ', { appRules: rules, source: secretSource }),
    ).toBe(false)
    expect(
      shouldRecord(null, '普通のメモ', {
        appRules: rules,
        source: { processName: 'notepad.exe', windowTitle: 'メモ帳' },
      }),
    ).toBe(true)
  })

  it('source不明（Web版）は従来どおり記録する', () => {
    expect(shouldRecord(null, '普通のメモ', { appRules: rules, source: null })).toBe(true)
    expect(shouldRecord(null, '普通のメモ', { appRules: rules })).toBe(true)
  })

  it('一時停止・文字列除外・反響の既存仕様を壊さない', () => {
    expect(shouldRecord(null, '普通のメモ', { paused: true, source: secretSource })).toBe(
      false,
    )
    expect(
      shouldRecord(null, '482910', { appRules: rules, source: { processName: 'notepad.exe' } }),
    ).toBe(false)
    expect(shouldRecord('同じ文', '同じ文', { appRules: rules, source: secretSource })).toBe(
      false,
    )
  })

  it('画像も除外アプリからは記録しない（一時停止・source不明の扱いは同じ）', () => {
    expect(shouldRecordImage({ appRules: rules, source: secretSource })).toBe(false)
    expect(shouldRecordImage({ appRules: rules, source: null })).toBe(true)
    expect(shouldRecordImage({ paused: true })).toBe(false)
    expect(shouldRecordImage()).toBe(true)
  })
})

import { describe, expect, it } from 'vitest'
import { checkExcluded, invalidPatterns } from './exclude'

describe('checkExcluded: 秘密は記録しない', () => {
  it('秘密鍵ブロックを除外する', () => {
    const pem = '-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----'
    expect(checkExcluded(pem)).toEqual({ excluded: true, reason: 'private-key' })
  })

  it('既知のトークン形式を除外する', () => {
    expect(checkExcluded('AKIAIOSFODNN7EXAMPLE').reason).toBe('known-token')
    expect(checkExcluded('ghp_1234567890abcdefghijklmnopqrstuv').reason).toBe('known-token')
    expect(checkExcluded('sk-ant-api03-1234567890abcdefghijklmnopqrst').reason).toBe(
      'known-token',
    )
    expect(
      checkExcluded('eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signaturepart1').reason,
    ).toBe('known-token')
  })

  it('パスワード代入形式を除外する', () => {
    expect(checkExcluded('password=hunter2secret').reason).toBe('credential-assignment')
    expect(checkExcluded('API_KEY: abcdef123456').reason).toBe('credential-assignment')
  })

  it('6桁コード単独を除外する', () => {
    expect(checkExcluded('482910').reason).toBe('one-time-code')
  })

  it('パスワードらしい単独トークンを除外する', () => {
    expect(checkExcluded('Xk9#mQ2$vL8pRw').reason).toBe('password-like')
  })

  it('ユーザー除外パターンに当たれば除外する', () => {
    expect(checkExcluded('社外秘の資料です', ['^社外秘'])).toEqual({
      excluded: true,
      reason: 'user-pattern',
    })
  })

  it('壊れたユーザー除外パターンは無視する', () => {
    expect(checkExcluded('普通のテキスト', ['(['])).toEqual({ excluded: false })
    expect(invalidPatterns(['([', '^ok', ''])).toEqual(['(['])
  })
})

describe('checkExcluded: 通常テキストは捨てない', () => {
  const normal = [
    '明日の会議は10時からです',
    'https://example.com/some/long/path?query=1',
    'user.name+tag@example.co.jp',
    'C:\\Users\\jun\\Documents\\report.xlsx',
    '/home/jun/workspace/pita/src/lib/history.ts',
    'docker compose up -d --build',
    '東京都千代田区丸の内1-1-1',
    '090-1234-5678',
    '2026-12-18',
    'feature/keyboard-and-frequency-sort',
    'ClipboardHistory.tsx',
    'ありがとうございます。確認しました。',
    '1234567',
  ]
  for (const text of normal) {
    it(`記録する: ${text}`, () => {
      expect(checkExcluded(text).excluded).toBe(false)
    })
  }
})

import { describe, expect, it } from 'vitest'
import { isNewerVersion, parseVersion, updateFromRelease } from './update'

describe('parseVersion', () => {
  it('v付き・なし両方読める', () => {
    expect(parseVersion('v1.2.3')).toEqual([1, 2, 3])
    expect(parseVersion('0.1.0')).toEqual([0, 1, 0])
  })
  it('読めない形式は null', () => {
    expect(parseVersion('latest')).toBeNull()
    expect(parseVersion('')).toBeNull()
  })
})

describe('isNewerVersion', () => {
  it('新しい版を検知する', () => {
    expect(isNewerVersion('0.1.0', '0.2.0')).toBe(true)
    expect(isNewerVersion('0.1.0', 'v0.1.1')).toBe(true)
    expect(isNewerVersion('0.9.9', '1.0.0')).toBe(true)
  })
  it('同じ・古い版は検知しない', () => {
    expect(isNewerVersion('0.1.0', '0.1.0')).toBe(false)
    expect(isNewerVersion('0.2.0', '0.1.9')).toBe(false)
  })
})

describe('updateFromRelease', () => {
  it('新しいリリースを更新情報にする', () => {
    const info = updateFromRelease('0.1.0', {
      tag_name: 'v0.2.0',
      body: '新機能',
      html_url: 'https://example.com/release',
    })
    expect(info).toEqual({
      version: '0.2.0',
      notes: '新機能',
      url: 'https://example.com/release',
    })
  })
  it('draft / prerelease / 同版は無視する', () => {
    expect(updateFromRelease('0.1.0', { tag_name: 'v0.2.0', draft: true })).toBeNull()
    expect(
      updateFromRelease('0.1.0', { tag_name: 'v0.2.0', prerelease: true }),
    ).toBeNull()
    expect(updateFromRelease('0.2.0', { tag_name: 'v0.2.0' })).toBeNull()
    expect(updateFromRelease('0.1.0', {})).toBeNull()
  })
})

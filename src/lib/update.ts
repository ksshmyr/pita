/**
 * アップデート検知。
 *
 * 段階分け（docs/updater.md 参照）:
 * - 第1段階（現行）: GitHub Releases API で最新版を検知して通知するだけ。
 *   署名鍵がなくても動く。更新は Releases ページから手動ダウンロード。
 * - 第2段階: Tauri updater プラグインで検知→ダウンロード→署名検証→
 *   インストール→再起動まで自動化する。署名鍵の生成と
 *   tauri.conf.json への公開鍵設定が済むと、checkForUpdate が
 *   プラグイン経由を優先するようになる（失敗時は第1段階へフォールバック）。
 */

export const RELEASES_API_URL =
  'https://api.github.com/repos/ksshmyr/pita/releases/latest'
export const RELEASES_PAGE_URL = 'https://github.com/ksshmyr/pita/releases'

/** tauri.conf.json の version と揃えること。Tauri版では実行時に上書きされる。 */
export const APP_VERSION = '0.1.0'

export interface UpdateInfo {
  /** 新しいバージョン（例: "0.2.0"） */
  version: string
  /** リリースノート（あれば） */
  notes?: string
  /** ダウンロード先（Releases ページ） */
  url: string
  /** 第2段階: updater プラグインの Update オブジェクト（自動更新可能） */
  pluginUpdate?: unknown
}

/** "v1.2.3" / "1.2.3" を [1,2,3] に。比較できない形式は null。 */
export function parseVersion(raw: string): [number, number, number] | null {
  const match = raw.trim().replace(/^v/i, '').match(/^(\d+)\.(\d+)\.(\d+)/)
  if (!match) return null
  return [Number(match[1]), Number(match[2]), Number(match[3])]
}

/** latest が current より新しければ true。 */
export function isNewerVersion(current: string, latest: string): boolean {
  const a = parseVersion(current)
  const b = parseVersion(latest)
  if (!a || !b) return false
  for (let i = 0; i < 3; i++) {
    if (b[i] !== a[i]) return b[i] > a[i]
  }
  return false
}

interface GitHubRelease {
  tag_name?: string
  body?: string
  html_url?: string
  draft?: boolean
  prerelease?: boolean
}

/** GitHub Releases API の応答から更新情報を取り出す（純粋関数、テスト対象）。 */
export function updateFromRelease(
  currentVersion: string,
  release: GitHubRelease,
): UpdateInfo | null {
  if (!release.tag_name || release.draft || release.prerelease) return null
  const version = release.tag_name.replace(/^v/i, '')
  if (!isNewerVersion(currentVersion, version)) return null
  return {
    version,
    notes: release.body?.trim() || undefined,
    url: release.html_url ?? RELEASES_PAGE_URL,
  }
}

async function currentVersion(): Promise<string> {
  try {
    const { getVersion } = await import('@tauri-apps/api/app')
    return await getVersion()
  } catch {
    return APP_VERSION
  }
}

/** 第2段階: updater プラグイン経由の確認。未設定・失敗時は null。 */
async function checkViaPlugin(): Promise<UpdateInfo | null> {
  const { check } = await import('@tauri-apps/plugin-updater')
  const update = await check()
  if (!update) return null
  return {
    version: update.version,
    notes: update.body || undefined,
    url: RELEASES_PAGE_URL,
    pluginUpdate: update,
  }
}

/** 第1段階: GitHub Releases API 経由の検知のみ。 */
async function checkViaGitHub(): Promise<UpdateInfo | null> {
  const res = await fetch(RELEASES_API_URL, {
    headers: { Accept: 'application/vnd.github+json' },
  })
  if (!res.ok) return null
  const release = (await res.json()) as GitHubRelease
  return updateFromRelease(await currentVersion(), release)
}

/**
 * 新バージョンがあれば UpdateInfo、なければ null。
 * ネットワーク失敗時も null（アプリの動作を邪魔しない）。
 */
export async function checkForUpdate(): Promise<UpdateInfo | null> {
  try {
    const viaPlugin = await checkViaPlugin()
    if (viaPlugin) return viaPlugin
  } catch {
    // 公開鍵未設定など。第1段階へフォールバックする。
  }
  try {
    return await checkViaGitHub()
  } catch {
    return null
  }
}

/**
 * 更新を適用する。第2段階（pluginUpdate あり）ならダウンロード→
 * 署名検証→インストール→再起動。第1段階では Releases ページを開く。
 */
export async function applyUpdate(info: UpdateInfo): Promise<void> {
  const pluginUpdate = info.pluginUpdate as
    | { downloadAndInstall: () => Promise<void> }
    | undefined
  if (pluginUpdate) {
    await pluginUpdate.downloadAndInstall()
    const { relaunch } = await import('@tauri-apps/plugin-process')
    await relaunch()
    return
  }
  window.open(info.url, '_blank', 'noopener')
}

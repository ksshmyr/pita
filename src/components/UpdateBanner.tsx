import { useEffect, useState } from 'react'
import { applyUpdate, checkForUpdate, type UpdateInfo } from '../lib/update'
import './UpdateBanner.css'

const DISMISSED_KEY = 'pita-update-dismissed-version'
const LAST_CHECK_KEY = 'pita-update-last-check'
const CHECK_INTERVAL_MS = 24 * 60 * 60 * 1000

/**
 * 起動時（1日1回まで）に新バージョンを確認し、あれば小さく知らせる。
 * 作業の邪魔をしないよう、閉じたらそのバージョンでは再表示しない。
 */
export default function UpdateBanner() {
  const [info, setInfo] = useState<UpdateInfo | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    const last = Number(localStorage.getItem(LAST_CHECK_KEY) ?? 0)
    if (Date.now() - last < CHECK_INTERVAL_MS) return
    let cancelled = false
    checkForUpdate().then((found) => {
      localStorage.setItem(LAST_CHECK_KEY, String(Date.now()))
      if (cancelled || !found) return
      if (localStorage.getItem(DISMISSED_KEY) === found.version) return
      setInfo(found)
    })
    return () => {
      cancelled = true
    }
  }, [])

  if (!info) return null

  const autoUpdatable = Boolean(info.pluginUpdate)

  return (
    <div className="update-banner" role="status">
      <span className="update-banner-text">
        新しいバージョン v{info.version} があります
      </span>
      <button
        type="button"
        className="update-banner-action"
        disabled={busy}
        onClick={async () => {
          setBusy(true)
          try {
            await applyUpdate(info)
          } catch {
            setBusy(false)
          }
        }}
      >
        {busy ? '更新中…' : autoUpdatable ? '更新して再起動' : 'ダウンロード'}
      </button>
      <button
        type="button"
        className="update-banner-close"
        aria-label="この通知を閉じる"
        onClick={() => {
          localStorage.setItem(DISMISSED_KEY, info.version)
          setInfo(null)
        }}
      >
        ×
      </button>
    </div>
  )
}

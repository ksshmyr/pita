import { isTauri } from './clipboard'

/**
 * トレイ常駐・自動起動との橋渡し（Windows版のみ）。
 * 一時停止の真実の源はフロントの paused 状態で、Rust側は
 * トレイのツールチップとメニュー文言の表示にだけ使う。
 * - フロント → Rust: setPausedInTray（起動時＋変更時）
 * - Rust → フロント: "pause-changed" イベント（トレイメニュー操作時）
 * set_paused はイベントを返さないので、往復ループにはならない。
 */

export const PAUSE_CHANGED_EVENT = 'pause-changed'

/** pause-changed のペイロードが想定どおり真偽値か確かめる。 */
export function isPauseChangedPayload(payload: unknown): payload is boolean {
  return typeof payload === 'boolean'
}

/** paused 状態をトレイ表示（ツールチップ・メニュー文言）へ同期する。 */
export async function setPausedInTray(paused: boolean): Promise<void> {
  if (!isTauri()) return
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('set_paused', { paused })
}

/**
 * 自動起動トグルの表示状態。
 * Web版と、状態を取得できていない間は操作できないようにする
 * （分からないまま切り替えて実状態と食い違うのを防ぐ）。
 */
export function autostartUiState(
  tauri: boolean,
  enabled: boolean | null,
  busy: boolean,
): { checked: boolean; disabled: boolean } {
  return {
    checked: enabled === true,
    disabled: !tauri || enabled === null || busy,
  }
}

/** 自動起動が有効か。Web版では null（対象外）。 */
export async function isAutostartEnabled(): Promise<boolean | null> {
  if (!isTauri()) return null
  const { isEnabled } = await import('@tauri-apps/plugin-autostart')
  return isEnabled()
}

/**
 * 自動起動の ON/OFF。Web版では何もしない。
 * 自動起動はインストール／初回起動で既定オンになるため、トグルしたら
 * 「既定を適用済み」マーカーも書いて、オフの選択がアップグレードで
 * 既定オンに戻らないようにする。
 */
export async function setAutostartEnabled(enabled: boolean): Promise<void> {
  if (!isTauri()) return
  const { enable, disable } = await import('@tauri-apps/plugin-autostart')
  if (enabled) await enable()
  else await disable()
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('mark_autostart_configured')
}

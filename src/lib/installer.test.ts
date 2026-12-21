import { describe, expect, it } from 'vitest'
import tauriConfRaw from '../../src-tauri/tauri.conf.json?raw'
import hooks from '../../src-tauri/windows/hooks.nsh?raw'
import wxs from '../../src-tauri/windows/fragments/autostart.wxs?raw'
import tauriLib from '../../src-tauri/src/lib.rs?raw'
import nativeSettings from '../../native/src/settings.rs?raw'
import nativeNsi from '../../native/installer/pita-native.nsi?raw'
import nativeMain from '../../native/src/main.rs?raw'

/**
 * インストーラーの自動起動既定オンが、NSIS / MSI / アプリ側で
 * ずれないように固定するテスト。
 * 仕様: 初回インストールで既定オン、設定でオフにした選択は
 * アップグレードでも守る、アンインストールで登録を消す。
 * マーカーは HKCU\Software\ksshmyr\pita の AutostartConfigured。
 */

describe('installer autostart default', () => {
  it('tauri.conf.json wires NSIS hooks and WiX fragment', () => {
    const conf = JSON.parse(tauriConfRaw)
    expect(conf.bundle.windows.nsis.installerHooks).toBe('./windows/hooks.nsh')
    expect(conf.bundle.windows.wix.fragmentPaths).toEqual([
      './windows/fragments/autostart.wxs',
    ])
    expect(conf.bundle.windows.wix.componentRefs).toEqual(['PitaAutostartMarker'])
  })

  it('NSIS hooks register on first install, preserve off, remove on uninstall', () => {
    // 初回だけ StartupApproved まで有効化する
    expect(hooks).toContain('NSIS_HOOK_PREINSTALL')
    expect(hooks).toContain('NSIS_HOOK_POSTINSTALL')
    expect(hooks).toContain('AutostartConfigured')
    expect(hooks).toContain(
      'WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "pita"',
    )
    expect(hooks).toContain('--autostart')
    expect(hooks).toContain('StartupApproved\\Run')
    expect(hooks).toContain('020000000000000000000000')
    // オフの選択（マーカーあり・Runなし）では再登録しない分岐がある
    expect(hooks).toContain('$PitaAutostartConfigured != 1')
    expect(hooks).toContain('$PitaAutostartRegistered != ""')
    // アンインストールで消す。アップグレード中の旧版削除では消さない
    expect(hooks).toContain('NSIS_HOOK_POSTUNINSTALL')
    expect(hooks).toContain('$UpdateMode <> 1')
    expect(hooks).toContain(
      'DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "pita"',
    )
    expect(hooks).toContain('DeleteRegValue HKCU "Software\\ksshmyr\\pita" "AutostartConfigured"')
  })

  it('WiX fragment registers on first install, preserves off, removes on uninstall', () => {
    expect(wxs).toContain('Id="PitaAutostartMarker"')
    expect(wxs).toContain('Name="AutostartConfigured"')
    expect(wxs).toContain('PITA_AUTOSTART_CONFIGURED')
    expect(wxs).toContain('PITA_AUTOSTART_REGISTERED')
    // 初回は登録＋有効化、既にオンならパスだけ更新、オフなら何もしない
    expect(wxs).toContain(
      'NOT PITA_AUTOSTART_CONFIGURED OR PITA_AUTOSTART_REGISTERED',
    )
    expect(wxs).toContain('NOT PITA_AUTOSTART_CONFIGURED')
    expect(wxs).toContain('[INSTALLDIR]pita.exe')
    expect(wxs).toContain('--autostart')
    expect(wxs).toContain('020000000000000000000000')
    // HKCU へ書くためユーザー権限で実行する
    expect(wxs).toContain('Impersonate="yes"')
    // アンインストールで消す。メジャーアップグレードでは消さない
    expect(wxs).toContain('REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE')
    expect(wxs).toContain('delete HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run')
  })

  it('native NSIS installer registers on first install, preserves off, removes on uninstall', () => {
    expect(nativeNsi).toContain('RequestExecutionLevel user')
    expect(nativeNsi).toContain('AutostartConfigured')
    expect(nativeNsi).toContain(
      'WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "pita"',
    )
    expect(nativeNsi).toContain('--autostart')
    expect(nativeNsi).toContain('StartupApproved\\Run')
    expect(nativeNsi).toContain('020000000000000000000000')
    expect(nativeNsi).toContain('$PitaAutostartConfigured != 1')
    expect(nativeNsi).toContain('$PitaAutostartRegistered != ""')
    expect(nativeNsi).toContain('Section "Uninstall"')
    expect(nativeNsi).toContain(
      'DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "pita"',
    )
    expect(nativeNsi).toContain('WriteUninstaller')
  })

  it('native NSIS installer restores its icon when the Tauri icon is absent', () => {
    // src-tauri/icons/icon.ico はバイナリのためリポジトリに無く、
    // native ジョブでは生成されない。参照だけだと makensis が落ちる。
    // PowerShell 生成は CI で ParserError になったため（Run #39）、
    // base64 テキストを certutil で復元する方式に固定する。
    // ただし素の certutil は不可: makensis は 32bit のため PATH の
    // System32 が SysWOW64 へリダイレクトされ、certutil が見つから
    // ない（Run #40）。System32 明示も同じリダイレクトを受けるので、
    // Sysnative 経由を第一候補にし、Sysnative が使えない環境
    // （64bit makensis / 32bit Windows）向けに System32 明示へ
    // フォールバックする。
    // パスは相対指定: makensis はスクリプトフォルダへ CD する。
    // FILEDIR プリデファインは起動時の相対指定のまま展開され、
    // CD 後に付けると二重パスで見つからない（Run #41）。
    expect(nativeNsi).toContain('-decode "icon.ico.b64" "icon.ico"')
    expect(nativeNsi).not.toContain('__FILEDIR__')
    expect(nativeNsi).toContain('!if /FileExists "..\\..\\src-tauri\\icons\\icon.ico"')
    expect(nativeNsi).toContain(
      'call "%SystemRoot%\\Sysnative\\certutil.exe" -f -decode',
    )
    expect(nativeNsi).toContain(
      '|| call "%SystemRoot%\\System32\\certutil.exe" -f -decode',
    )
    expect(nativeNsi).not.toContain("!system 'certutil")
    expect(nativeNsi).toContain('icon.ico.b64')
    expect(nativeNsi).not.toContain('powershell')
    expect(nativeNsi).toContain('!define MUI_ICON "${PITA_ICON}"')
    expect(nativeNsi).toContain('!define MUI_UNICON "${PITA_ICON}"')
  })

  it('native settings screen has snippet CSV import/export buttons', () => {
    expect(nativeMain).toContain('CSV取り込み')
    expect(nativeMain).toContain('CSV書き出し')
    expect(nativeMain).toContain('start_csv_import')
    expect(nativeMain).toContain('start_csv_export')
    // CLIと同じcore処理を使う
    expect(nativeMain).toContain('core_templates::import_templates')
    expect(nativeMain).toContain('core_templates::templates_to_csv')
    expect(nativeMain).toContain('core_templates::decode_csv_bytes')
  })

  it('app side shares the same marker', () => {
    const lib = tauriLib
    expect(lib).toContain('Software\\\\ksshmyr\\\\pita')
    expect(lib).toContain('AutostartConfigured')
    expect(lib).toContain('ensure_autostart_default')
    const native = nativeSettings
    expect(native).toContain('Software\\\\ksshmyr\\\\pita')
    expect(native).toContain('AutostartConfigured')
    expect(native).toContain('ensure_autostart_default')
  })
})

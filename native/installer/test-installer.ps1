# pita native インストーラーのCIスモークテスト（Windowsランナー用）。
# サイレントインストール → 自動起動の既定登録を確認 →
# オフの選択が再インストールで守られることを確認 →
# サイレントアンインストール → 登録が消えることを確認する。
# ランナーは使い捨て前提で、レジストリの事前状態はここで初期化する。
param(
    [Parameter(Mandatory = $true)][string]$SetupPath
)
$ErrorActionPreference = 'Stop'

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$approvedKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$markerKey = 'HKCU:\Software\ksshmyr\pita'
$installDir = Join-Path $env:RUNNER_TEMP 'pita-native-install-test'
if (-not $env:RUNNER_TEMP) { $installDir = Join-Path $env:TEMP 'pita-native-install-test' }
$exe = Join-Path $installDir 'pita-native-win32.exe'

function Assert($condition, $message) {
    if (-not $condition) { throw "FAIL: $message" }
    Write-Host "ok: $message"
}
function Get-RegValue($key, $name) {
    if (Test-Path $key) {
        return (Get-ItemProperty -Path $key -Name $name -ErrorAction SilentlyContinue).$name
    }
    return $null
}
function Invoke-Setup {
    $p = Start-Process -FilePath $SetupPath -ArgumentList '/S', "/D=$installDir" -Wait -PassThru
    Assert ($p.ExitCode -eq 0) "setup exit code 0 (got $($p.ExitCode))"
}
function Invoke-Uninstall {
    $uninstaller = Join-Path $installDir 'uninstall.exe'
    # _?= を付けないとアンインストーラーは一時コピーへ移って即終了し、
    # 完了を待てない。
    $p = Start-Process -FilePath $uninstaller -ArgumentList '/S', "_?=$installDir" -Wait -PassThru
    Assert ($p.ExitCode -eq 0) "uninstall exit code 0 (got $($p.ExitCode))"
}

# 初期化: 既存の登録・マーカーを消して初回インストール状態にする
Remove-ItemProperty -Path $runKey -Name 'pita' -ErrorAction SilentlyContinue
Remove-ItemProperty -Path $approvedKey -Name 'pita' -ErrorAction SilentlyContinue
Remove-ItemProperty -Path $markerKey -Name 'AutostartConfigured' -ErrorAction SilentlyContinue
if (Test-Path $installDir) { Remove-Item $installDir -Recurse -Force }

# 1. 初回インストール: exe配置 + 自動起動が既定で登録される
Invoke-Setup
Assert (Test-Path $exe) 'exe installed'
$run = Get-RegValue $runKey 'pita'
Assert ($run -eq "`"$exe`" --autostart") "autostart registered by default (got: $run)"
Assert ((Get-RegValue $markerKey 'AutostartConfigured') -eq 1) 'marker written'
$approved = Get-RegValue $approvedKey 'pita'
Assert ($null -ne $approved -and $approved[0] -eq 2) 'StartupApproved enabled'

# 2. 設定でオフにした選択は再インストールでも守られる
Remove-ItemProperty -Path $runKey -Name 'pita'
Invoke-Setup
Assert ($null -eq (Get-RegValue $runKey 'pita')) 'off choice preserved on reinstall'

# 3. オンに戻して再インストールするとパスが更新される
New-ItemProperty -Path $runKey -Name 'pita' -Value '"C:\old\pita.exe" --autostart' -Force | Out-Null
Invoke-Setup
$run = Get-RegValue $runKey 'pita'
Assert ($run -eq "`"$exe`" --autostart") "autostart path updated on reinstall (got: $run)"

# 4. アンインストール: ファイルと登録が消える
Invoke-Uninstall
Assert (-not (Test-Path $exe)) 'exe removed'
Assert ($null -eq (Get-RegValue $runKey 'pita')) 'autostart removed on uninstall'
Assert ($null -eq (Get-RegValue $markerKey 'AutostartConfigured')) 'marker removed on uninstall'

Write-Host 'installer smoke test passed'

# pita Chocolatey install script — 雛形。まだ push しないこと。
# Release 後に差し替えるもの（__REPLACE_...__ を grep して全て置換）:
#   - url64bit: Release アセットの実URL（ファイル名は実アセット名に合わせる。
#     下記は README の pita_..._x64-setup.exe 表記からの推定名。要確認）
#   - checksum64: 実アセットの SHA256（Get-FileHash で算出）
# Community Repository の validator はダウンロード系ヘルパーに checksum を必須とする。
$ErrorActionPreference = 'Stop'

$packageArgs = @{
  packageName    = $env:ChocolateyPackageName
  unzipLocation  = $toolsDir = "$(Split-Path -parent $MyInvocation.MyCommand.Definition)"
  fileType       = 'EXE'
  url64bit       = 'https://github.com/ksshmyr/pita/releases/download/v0.1.0/pita_0.1.0_x64-setup.exe'
  checksum64     = '__REPLACE_SHA256_OF_NSIS_INSTALLER__'
  checksumType64 = 'sha256'
  # Tauri が生成する NSIS インストーラ。/S がサイレントインストール。
  # 既定は per-user（currentUser）インストールのため管理者権限は不要のはず。
  # 要実機確認: サイレントで完走し、ARP に "pita" が登録されること。
  silentArgs     = '/S'
  validExitCodes = @(0)
  softwareName   = 'pita*'
}

Install-ChocolateyPackage @packageArgs

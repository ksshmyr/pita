; pita native版（Win32直）インストーラー（NSIS）
;
; Tauri版インストーラー（src-tauri/windows/hooks.nsh）と仕様を揃える:
; - ユーザー単位インストール（管理者権限不要）。既定の配置先は
;   %LOCALAPPDATA%\Programs\pita-native
; - 初回インストール（AutostartConfigured マーカーが無い）では
;   HKCU\...\CurrentVersion\Run に "pita" = "\"<install>\pita-native-win32.exe\" --autostart"
;   を登録し、タスクマネージャーの無効化状態（StartupApproved）も有効へ戻す。
; - アップグレード／再インストールではユーザーの選択を守る。
;   設定でオフにした人（マーカーあり・Runなし）には再登録しない。
;   オンにしている人（マーカーあり・Runあり）はインストール先だけ更新し、
;   StartupApproved は触らない（タスクマネージャーで無効化した状態を守る）。
; - 自動更新からは `/S /UPDATE` でサイレント実行される。完了後に新版を
;   常駐起動する（--after-update）。自動起動の選択は上記のとおり守る。
; - アンインストールでは Run・StartupApproved・マーカーを消す。ただし
;   Run が別の場所（Tauri版など）を指している場合はそちらの登録を守り、
;   マーカーも残す。
;
; マーカーは HKCU\Software\ksshmyr\pita の AutostartConfigured (DWORD 1)。
; Tauri版・native版アプリ（settings.rs）と同じマーカー・同じ Run 値名 "pita"。
;
; ビルド（CI・Windows）:
;   makensis /DEXE_PATH=<pita-native-win32.exe のパス> native\installer\pita-native.nsi
; EXE_PATH 省略時は native\target\release\pita-native-win32.exe を使う。
; 出力はこのスクリプトと同じフォルダの pita-native-setup.exe。

Unicode True
RequestExecutionLevel user
SetCompressor /SOLID lzma

!ifndef VERSION
  !define VERSION "0.1.0"
!endif
!ifndef EXE_PATH
  !define EXE_PATH "..\target\release\pita-native-win32.exe"
!endif

!define PRODUCT_NAME "pita native"
!define EXE_NAME "pita-native-win32.exe"
!define PUBLISHER "ksshmyr"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\pita-native"
!define APP_KEY "Software\ksshmyr\pita-native"

Name "${PRODUCT_NAME} ${VERSION}"
OutFile "pita-native-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\pita-native"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
BrandingText "pita"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${PRODUCT_NAME}"
VIAddVersionKey "FileDescription" "pita native installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "LegalCopyright" "MIT License"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

; アイコン: src-tauri\icons\icon.ico はバイナリのためリポジトリに無く、
; Tauri ジョブが app-icon.svg から生成する。native ジョブには無いので、
; 無ければ同梱の icon.ico.b64（同じ絵柄の icon.ico を base64 化した
; テキスト）を certutil で復元して使う。PowerShell スクリプト生成は
; CI で ParserError になったため使わない（Run #39）。
; certutil は素の名前では呼ばない。makensis は 32bit のため、
; PATH の System32 が SysWOW64 へリダイレクトされ、そこに無い
; certutil が「認識されません」になる（Run #40）。System32 を
; 明示しても同じリダイレクトを受けるので、32bit プロセスから
; 実 System32 を指す Sysnative 経由で呼ぶ。Sysnative は 64bit
; プロセスと 32bit Windows では使えないため、その場合は
; System32 明示へフォールバックする（どちらか成功すればよい）。
; 先頭の call は、引用符で始まるコマンドを cmd /C が剥がす
; 問題を避けるため。
; パスは相対指定にする。makensis は既定でスクリプトのある
; フォルダへ CD するので、icon.ico.b64 はカレントで見つかる。
; FILEDIR プリデファインは起動時の相対指定（installer\...）のまま
; 展開され、CD 後に付けると installer\installer\... の
; 二重パスになって見つからない（Run #41）。
; 絵柄を変える場合は make-icon.ps1 で icon.ico を作り直し、
; certutil -encode icon.ico icon.ico.b64 で更新すること。
!if /FileExists "..\..\src-tauri\icons\icon.ico"
  !define PITA_ICON "..\..\src-tauri\icons\icon.ico"
!else
  !system 'call "%SystemRoot%\Sysnative\certutil.exe" -f -decode "icon.ico.b64" "icon.ico" || call "%SystemRoot%\System32\certutil.exe" -f -decode "icon.ico.b64" "icon.ico"' = 0
  !define PITA_ICON "icon.ico"
!endif
!define MUI_ICON "${PITA_ICON}"
!define MUI_UNICON "${PITA_ICON}"
!define MUI_ABORTWARNING
; 完了画面でそのまま起動できるようにする（常駐開始）。
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE_NAME}"
!define MUI_FINISHPAGE_RUN_TEXT "pita を起動する"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "Japanese"
!insertmacro MUI_LANGUAGE "English"

Var PitaAutostartConfigured
Var PitaAutostartRegistered
Var PitaUpdateMode

; 起動中チェック。ファイルがロックされて上書きに失敗するのを避ける。
; 対話実行では終了を促して再試行、サイレント実行では終了させる。
Function EnsureNotRunning
  ${If} ${Silent}
    nsExec::ExecToLog 'taskkill /IM ${EXE_NAME} /F'
    Pop $0
    ; 終了直後はファイルロックが残ることがあるため少し待つ
    Sleep 500
    Return
  ${EndIf}
  loop:
    nsExec::ExecToStack 'tasklist /FI "IMAGENAME eq ${EXE_NAME}" /NH'
    Pop $0
    Pop $1
    ${If} $1 S!= ""
      ; tasklist は該当なしだと "情報:" / "INFO:" を返す。exe名で始まるかで判定
      StrCpy $3 $1 4
      ${If} $3 == "pita"
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION \
          "pita が起動中です。トレイの右クリックメニューから終了してから、もう一度試してください。" \
          /SD IDCANCEL IDRETRY loop
        Abort
      ${EndIf}
    ${EndIf}
FunctionEnd

Function un.EnsureNotRunning
  ${If} ${Silent}
    nsExec::ExecToLog 'taskkill /IM ${EXE_NAME} /F'
    Pop $0
    Return
  ${EndIf}
  loop:
    nsExec::ExecToStack 'tasklist /FI "IMAGENAME eq ${EXE_NAME}" /NH'
    Pop $0
    Pop $1
    ${If} $1 S!= ""
      StrCpy $3 $1 4
      ${If} $3 == "pita"
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION \
          "pita が起動中です。トレイの右クリックメニューから終了してから、もう一度試してください。" \
          /SD IDCANCEL IDRETRY loop
        Abort
      ${EndIf}
    ${EndIf}
FunctionEnd

Function .onInit
  ; 自動更新からのサイレント実行 (/S /UPDATE) かどうか。
  ; 更新モードでは完了後に新版を常駐起動する (下の Section 末尾)。
  StrCpy $PitaUpdateMode 0
  ${GetParameters} $0
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $PitaUpdateMode 1
  ${EndIf}
  ClearErrors
  ; 既存の自動起動状態はファイル配置前に読んでおく（Tauri版 hooks と同じ）。
  StrCpy $PitaAutostartConfigured 0
  StrCpy $PitaAutostartRegistered ""
  SetRegView 64
  ReadRegDWORD $PitaAutostartConfigured HKCU "Software\ksshmyr\pita" "AutostartConfigured"
  ${If} ${Errors}
    StrCpy $PitaAutostartConfigured 0
    ClearErrors
  ${EndIf}
  ReadRegStr $PitaAutostartRegistered HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "pita"
  ClearErrors
  SetRegView 32
FunctionEnd

Section "pita native" SecMain
  SectionIn RO
  Call EnsureNotRunning
  SetOutPath "$INSTDIR"
  File /oname=${EXE_NAME} "${EXE_PATH}"
  File /oname=LICENSE.txt "..\..\LICENSE"

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; スタートメニュー（ユーザー単位）
  CreateDirectory "$SMPROGRAMS\pita"
  CreateShortcut "$SMPROGRAMS\pita\pita native.lnk" "$INSTDIR\${EXE_NAME}" "" "$INSTDIR\${EXE_NAME}" 0
  CreateShortcut "$SMPROGRAMS\pita\pita native をアンインストール.lnk" "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${APP_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${PRODUCT_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${EXE_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1

  ; 自動起動: 初回は既定で有効化、既にオンならパスだけ更新、
  ; オフの選択（マーカーあり・Runなし）は守る。
  SetRegView 64
  ${If} $PitaAutostartConfigured != 1
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "pita" '"$INSTDIR\${EXE_NAME}" --autostart'
    WriteRegBin HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "pita" 020000000000000000000000
    WriteRegDWORD HKCU "Software\ksshmyr\pita" "AutostartConfigured" 1
  ${ElseIf} $PitaAutostartRegistered != ""
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "pita" '"$INSTDIR\${EXE_NAME}" --autostart'
  ${EndIf}
  ClearErrors
  SetRegView 32

  ; 自動更新モード: 新版を常駐起動して戻る (画面は出さない)。
  ; --after-update は旧プロセス終了待ちの単一起動リトライ用。
  ${If} $PitaUpdateMode == 1
    Exec '"$INSTDIR\${EXE_NAME}" --after-update'
  ${EndIf}
SectionEnd

Section "Uninstall"
  Call un.EnsureNotRunning
  Delete "$INSTDIR\${EXE_NAME}"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\pita\pita native.lnk"
  Delete "$SMPROGRAMS\pita\pita native をアンインストール.lnk"
  RMDir "$SMPROGRAMS\pita"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegValue HKCU "${APP_KEY}" "InstallDir"

  ; 自動起動の解除。Run がこのインストール先を指している場合だけ消す。
  ; 別の場所（Tauri版など）を指している場合はそちらの登録とマーカーを守る。
  ; Run が無い（設定でオフ）場合はマーカーだけ消し、再インストールで
  ; 既定オンに戻れるようにする。
  SetRegView 64
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "pita"
  ClearErrors
  ${If} $0 == ""
    DeleteRegValue HKCU "Software\ksshmyr\pita" "AutostartConfigured"
  ${Else}
    StrLen $1 '"$INSTDIR\${EXE_NAME}"'
    StrCpy $2 $0 $1
    ${If} $2 == '"$INSTDIR\${EXE_NAME}"'
      DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "pita"
      DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "pita"
      DeleteRegValue HKCU "Software\ksshmyr\pita" "AutostartConfigured"
    ${EndIf}
  ${EndIf}
  ClearErrors
  SetRegView 32
SectionEnd

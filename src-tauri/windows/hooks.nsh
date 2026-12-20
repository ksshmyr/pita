; pita NSIS installer hooks: Windows起動時の自動起動を既定で有効にする。
;
; 仕様:
; - 初回インストール（AutostartConfigured マーカーが無い）では
;   HKCU\...\CurrentVersion\Run に "pita" = "\"<install>\pita.exe\" --autostart"
;   を登録し、タスクマネージャーの無効化状態（StartupApproved）も有効へ戻す。
; - アップグレード／再インストールではユーザーの選択を守る。
;   設定でオフにした人（マーカーあり・Runなし）には再登録しない。
;   オンにしている人（マーカーあり・Runあり）はインストール先だけ更新し、
;   StartupApproved は触らない（タスクマネージャーで無効化した状態を守る）。
; - アンインストールでは Run・StartupApproved・マーカーを消す。
;   ただしアップグレード中の旧版アンインストーラー（/UPDATE）では消さない。
;
; マーカーは HKCU\Software\ksshmyr\pita の AutostartConfigured (DWORD 1)。
; MSI版（windows/fragments/autostart.wxs）と native版（settings.rs）も
; 同じマーカー・同じ Run 値名 "pita" を使う。設定画面でトグルしたときも
; アプリ側がマーカーを書くので、ポータブル版でオフにした選択も守られる。

Var PitaAutostartConfigured
Var PitaAutostartRegistered

!macro PITA_AUTOSTART_SET_REG_VIEW
  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}
!macroend

!macro PITA_AUTOSTART_RESTORE_REG_VIEW
  ${If} ${RunningX64}
    SetRegView 32
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; POSTINSTALL の時点ではインストーラーが各種レジストリを書き終えているため、
  ; 既存の自動起動状態はファイル配置前に読んでおく。
  StrCpy $PitaAutostartConfigured 0
  StrCpy $PitaAutostartRegistered ""
  !insertmacro PITA_AUTOSTART_SET_REG_VIEW
  ReadRegDWORD $PitaAutostartConfigured HKCU "Software\ksshmyr\pita" "AutostartConfigured"
  ${If} ${Errors}
    StrCpy $PitaAutostartConfigured 0
    ClearErrors
  ${EndIf}
  ReadRegStr $PitaAutostartRegistered HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "pita"
  ClearErrors
  !insertmacro PITA_AUTOSTART_RESTORE_REG_VIEW
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro PITA_AUTOSTART_SET_REG_VIEW
  ${If} $PitaAutostartConfigured != 1
    ; 初回（またはマーカー導入前の版からの移行）: 既定で有効化する。
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "pita" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" --autostart"
    WriteRegBin HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "pita" 020000000000000000000000
    WriteRegDWORD HKCU "Software\ksshmyr\pita" "AutostartConfigured" 1
  ${ElseIf} $PitaAutostartRegistered != ""
    ; 既にオン: インストール先が変わっていても追従できるようパスだけ更新する。
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "pita" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" --autostart"
  ${EndIf}
  ; マーカーあり・Runなし（設定でオフ）は何もしない。
  ClearErrors
  !insertmacro PITA_AUTOSTART_RESTORE_REG_VIEW
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; アップグレードで旧版を消すとき（/UPDATE）は登録を残す。
  ${If} $UpdateMode <> 1
    !insertmacro PITA_AUTOSTART_SET_REG_VIEW
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "pita"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "pita"
    DeleteRegValue HKCU "Software\ksshmyr\pita" "AutostartConfigured"
    ; 管理者権限でアプリを起動してトグルした場合に HKLM へ登録されている
    ; ことがあるため、消せる範囲でそちらも消す（権限が無ければ無視）。
    DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Run" "pita"
    DeleteRegValue HKLM "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "pita"
    ClearErrors
    !insertmacro PITA_AUTOSTART_RESTORE_REG_VIEW
  ${EndIf}
!macroend

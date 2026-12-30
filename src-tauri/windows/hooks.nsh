; Removes the helper together with the app. Windows asks for permission, because the app itself is
; installed without it. An update keeps the helper, and the new app replaces it when it is needed.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    Push $0
    ReadRegStr $0 HKLM "SYSTEM\CurrentControlSet\Services\KarvonHelper" "ImagePath"
    ${If} $0 != ""
      ExecShellWait "runas" "$INSTDIR\karvon-service.exe" "uninstall" SW_HIDE
    ${EndIf}
    Pop $0
  ${EndIf}
!macroend

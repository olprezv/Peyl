; Crochets de l'installeur NSIS de Tauri (jalon 12).
;
; À la désinstallation, la case « Supprimer les données de l'application » de
; Tauri ne retire que le dossier de WebView2 (%LOCALAPPDATA%\<identifiant>).
; IndexFiles range son index, ses réglages et le cache OCR ailleurs, dans
; %LOCALAPPDATA%\IndexFiles (le même dossier que le CLI) : on le retire aussi,
; seulement si la case est cochée, et jamais pendant une mise à jour.

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    RmDir /r "$LOCALAPPDATA\IndexFiles"
  ${EndIf}
!macroend

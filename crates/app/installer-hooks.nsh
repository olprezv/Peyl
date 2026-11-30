; Crochets de l'installeur NSIS de Tauri (jalon 12).
;
; À la désinstallation, la case « Supprimer les données de l'application » de
; Tauri ne retire que le dossier de WebView2 (%LOCALAPPDATA%\<identifiant>).
; IndexFiles range son index, ses réglages et le cache OCR ailleurs, dans
; %LOCALAPPDATA%\IndexFiles (le même dossier que le CLI) : on le retire aussi,
; seulement si la case est cochée, et jamais pendant une mise à jour.
;
; Jalon 18 : l'index peut avoir été déplacé (sur D:, par exemple). Son
; emplacement est écrit dans %LOCALAPPDATA%\IndexFiles\emplacement-index.txt
; (UTF-16LE, sans BOM ni fin de ligne). Dans ce dossier choisi par
; l'utilisateur, on ne retire que les fichiers que l'index crée (MANIFEST, noms.ixn,
; LOCK, segments, cache OCR), puis le dossier s'il est vide : jamais de
; suppression récursive d'un dossier qui pourrait contenir autre chose.

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    StrCpy $0 ""
    ClearErrors
    FileOpen $1 "$LOCALAPPDATA\IndexFiles\emplacement-index.txt" r
    ${IfNot} ${Errors}
      FileReadUTF16LE $1 $0
      FileClose $1
    ${EndIf}
    ; Un chemin complet seulement (« X:\… »), et qui contient bien un index.
    StrCpy $2 $0 2 1
    ${If} $2 == ":\"
    ${AndIf} ${FileExists} "$0\MANIFEST"
      Delete "$0\MANIFEST"
      Delete "$0\MANIFEST.tmp"
      Delete "$0\LOCK"
      Delete "$0\seg_*.ixf"
      Delete "$0\seg_*.ixf.tmp"
      Delete "$0\noms.ixn"
      Delete "$0\noms.ixn.tmp"
      Delete "$0\ocr-cache\*.txt"
      RmDir "$0\ocr-cache"
      RmDir "$0"
    ${EndIf}
    RmDir /r "$LOCALAPPDATA\IndexFiles"
  ${EndIf}
!macroend

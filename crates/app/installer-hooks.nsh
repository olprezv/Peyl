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

; Jalon 24 : IndexFiles devient Peyl. Le nom du produit change, donc aussi la
; clé « Uninstall\<produit> » : l'installeur de Peyl ne voit pas l'ancien
; IndexFiles et l'installerait à côté. Avant de copier les fichiers, on lance
; donc en silence le désinstalleur d'IndexFiles s'il est inscrit. En silence, la
; case « Supprimer les données » reste décochée : l'index, les réglages
; (%LOCALAPPDATA%\IndexFiles, qui garde son nom) et le profil WebView2
; (%LOCALAPPDATA%\fr.indexfiles, l'identifiant ne change pas) restent. Il retire
; le raccourci « IndexFiles », sa clé et son lancement au démarrage (que Peyl
; réinscrit sous son nom au premier lancement s'il était coché).
!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $R7 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\IndexFiles" "UninstallString"
  ReadRegStr $R8 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\IndexFiles" "InstallLocation"
  ; InstallLocation est entre guillemets : on les retire.
  StrCpy $R9 $R8 1
  ${If} $R9 == '"'
    StrCpy $R8 $R8 -1 1
  ${EndIf}
  ${If} $R7 != ""
  ${AndIf} ${FileExists} "$R8\uninstall.exe"
    DetailPrint "Désinstallation de l'ancien IndexFiles ($R8)…"
    ; « _?= » : le désinstalleur reste en place et l'on attend sa fin.
    ExecWait '"$R8\uninstall.exe" /S _?=$R8' $0
    Delete "$R8\uninstall.exe"
    RmDir "$R8"
    DeleteRegKey HKCU "Software\IndexFiles\IndexFiles"
    DeleteRegKey /ifempty HKCU "Software\IndexFiles"
    ; Si Peyl s'installe au même endroit, le dossier vient d'être retiré.
    SetOutPath $INSTDIR
  ${EndIf}
!macroend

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

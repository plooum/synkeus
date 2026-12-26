; Service système et installateur .exe (NSIS) : le service lance
; synkeus.exe, qu'il faut donc arrêter pour le remplacer, et retirer avec
; l'application. Sans service installé, ces commandes échouent sans effet.

!macro ARRETER_SERVICE
  DetailPrint "Arrêt du service SynKeus…"
  ; `net stop` attend l'arrêt complet.
  nsExec::Exec '"$SYSDIR\net.exe" stop Synkeus /y'
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro ARRETER_SERVICE
!macroend

!macro NSIS_HOOK_POSTINSTALL
  nsExec::Exec '"$SYSDIR\sc.exe" start Synkeus'
  Pop $0
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Lancé par l'installateur d'une nouvelle version, le désinstallateur
  ; s'exécute sur place ; sinon, depuis une copie temporaire. Une mise à jour
  ; garde le service, qui redémarre ensuite.
  ${If} $UpdateMode = 1
  ${OrIf} $EXEDIR == $INSTDIR
    !insertmacro ARRETER_SERVICE
  ${Else}
    DetailPrint "Désinstallation du service SynKeus…"
    nsExec::Exec '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-system-service'
    Pop $0
  ${EndIf}
!macroend

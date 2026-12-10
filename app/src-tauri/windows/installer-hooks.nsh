; Hooks of the Windows NSIS installer (tauri.windows.conf.json, bundle.windows.nsis.installerHooks;
; issue #971). Kept to ASCII.
;
; Install folder. Per user, Tauri's template installs into "$LOCALAPPDATA\${PRODUCTNAME}", that is
; %LOCALAPPDATA%\Steno: Steno's own data folder (database, recordings, models; paths.rs). The
; programs go to %LOCALAPPDATA%\Programs\Steno instead, the Windows convention for per-user apps,
; so that an uninstall, a failed update or the uninstaller's "delete app data" option never works
; inside the data folder. The template offers no setting for the default folder and no hook in
; .onInit; this one runs at the start of the install section, before any file is written and
; before the folder is recorded in the registry (uninstaller, updates). It also applies when the
; data folder was chosen by hand on the directory page, or passed with /D=.
; An update finds the previous folder in the registry and keeps it.

!macro NSIS_HOOK_PREINSTALL
  ${If} $INSTDIR == "$LOCALAPPDATA\${PRODUCTNAME}"
  ${OrIf} $INSTDIR == "$LOCALAPPDATA\${PRODUCTNAME}\"
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${PRODUCTNAME}"
    SetOutPath $INSTDIR
  ${EndIf}
!macroend

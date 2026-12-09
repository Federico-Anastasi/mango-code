; Hooks of the Mango Code installer (included by Tauri's NSIS template).

; Claude Code keeps `mango-mcp.exe` running from `resources` for as long as it is open, and Windows does not remove the folder
; of a program that runs. The server is stopped by the path of the program and by its process id, so that no other program
; of the same name is touched; Claude Code starts it again when it needs it, and the companions are taken up again from disk.
!macro MANGO_STOP_MCP
  System::Call 'kernel32::SetEnvironmentVariable(t "MANGO_MCP_EXE", t "$INSTDIR\resources\mango-mcp.exe")'
  nsExec::Exec `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -ieq $$env:MANGO_MCP_EXE } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force }"`
  Pop $0
!macroend

; Tauri's template runs the uninstaller of the version already installed whenever the installer finds one: over the
; same version in the passive mode (`/P`), and when the page of an interactive installer says to uninstall first (the
; default over an older version). That run is not the user uninstalling the app: the installer goes on to install right
; after. While the installer window is open the installer carries a mark in its environment, which the uninstaller it
; starts inherits (`MANGO_IS_USER_UNINSTALL` reads it); the install section takes it away again, so that nothing else
; the installer starts carries it. A silent installer (`/S`) never gets here and never runs the uninstaller: the template
; starts it from a page, and NSIS runs no page in a silent installer.
; The uninstaller of an older version does not read the mark, and it is the one the installer would start. So the
; installed `uninstall.exe` is replaced by this version's own before that page (the install section writes it again
; anyway). Where the installed version is, the installer itself says in this registry key.
!ifndef MANGO_INSTALL_KEY
  !define MANGO_INSTALL_KEY "Software\Mango\Mango Code"
!endif
!define MUI_CUSTOMFUNCTION_GUIINIT MangoInstallerStarted
Function MangoInstallerStarted
  Push $0
  System::Call 'kernel32::SetEnvironmentVariable(t "MANGO_REINSTALL", t "1")'
  ReadRegStr $0 HKCU "${MANGO_INSTALL_KEY}" ""
  ${If} $0 != ""
  ${AndIf} ${FileExists} "$0\uninstall.exe"
    WriteUninstaller "$0\uninstall.exe"
  ${EndIf}
  Pop $0
FunctionEnd

!macro MANGO_FORGET_INSTALLER_MARK
  System::Call 'kernel32::SetEnvironmentVariable(t "MANGO_REINSTALL", p 0)'
!macroend

; Before copying, remove the program files of the previous version: an update that only
; overwrites them would leave deleted ones lying around (a removed skill would stay visible to the
; model). The user's data is in %LOCALAPPDATA%\MangoCode and is not touched.
; Tauri's template runs this hook before its own check that the app is not running, so the check comes first here: with
; the app open, nothing is removed until it is closed, and if the user cancels the installed app is left as it was.
!macro NSIS_HOOK_PREINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  !insertmacro MANGO_FORGET_INSTALLER_MARK
  !insertmacro MANGO_STOP_MCP
  Push "$INSTDIR\resources"
  Call MangoRemoveTree
!macroend

; "Open with Mango Code" ("Apri con Mango Code" in Italian) in the File Explorer right-click menu: on a folder and
; on the background of an open folder (`%V` is one or the other). The trailing `\.` is for drive roots: `"C:\"` would
; escape the closing quote and the path would reach the app wrong. Under SHCTX like all the installer
; entries: HKCU\Software\Classes for a per-user install, HKLM for a per-machine one. The label follows the
; language the installer runs in (Tauri's NSIS languages: Italian and English).
!macro MANGO_FOLDER_MENU_ENTRY key
  ${If} $LANGUAGE = ${LANG_ITALIAN}
    WriteRegStr SHCTX "Software\Classes\${key}\MangoCode" "" "Apri con Mango Code"
  ${Else}
    WriteRegStr SHCTX "Software\Classes\${key}\MangoCode" "" "Open with Mango Code"
  ${EndIf}
  WriteRegStr SHCTX "Software\Classes\${key}\MangoCode" "Icon" '"$INSTDIR\${MAINBINARYNAME}.exe",0'
  WriteRegStr SHCTX "Software\Classes\${key}\MangoCode\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" "%V\."'
!macroend

; Desktop shortcut always: in Tauri's template it is only a checkbox on the final page,
; and whoever unticks it by mistake would be left without an icon.
!macro NSIS_HOOK_POSTINSTALL
  Call CreateOrUpdateDesktopShortcut
  !insertmacro MANGO_FOLDER_MENU_ENTRY "Directory\shell"
  !insertmacro MANGO_FOLDER_MENU_ENTRY "Directory\Background\shell"
  ; After an update Windows would keep the old icon in the taskbar (icon cache,
  ; same executable path): SHCNE_ASSOCCHANGED makes it reread it.
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegKey SHCTX "Software\Classes\Directory\shell\MangoCode"
  DeleteRegKey SHCTX "Software\Classes\Directory\Background\shell\MangoCode"
  ; the name and icon of the app's notifications, which the app writes at its first notification (notify.rs)
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\dev.mango.code"
!macroend

; Deletes a folder tree without ever entering a link. NSIS's `RMDir /r` goes through a junction or a symbolic link and
; empties what it points to: here a link is removed as a link, a folder after what is in it, a file as a file. The path
; goes on the stack. `$0` is the path, `$1` its attributes, `$2` a work value or the search handle, `$3` the name found;
; they are saved on the stack because the function calls itself.
; The installer needs it too (`un` is empty there and `un.` in the uninstaller: NSIS keeps the two apart).
!macro MANGO_REMOVE_TREE_FUNCTION un
  Function ${un}MangoRemoveTree
    Exch $0
    Push $1
    Push $2
    Push $3
    System::Call 'kernel32::GetFileAttributesW(w r0) i .r1'
    ${If} $1 <> -1
      IntOp $2 $1 & 0x10
      ${If} $2 = 0
        Delete "$0"
      ${Else}
        IntOp $2 $1 & 0x400
        ${If} $2 <> 0
          RMDir "$0"
        ${Else}
          FindFirst $2 $3 "$0\*"
          ${While} $3 != ""
            ${If} $3 != "."
            ${AndIf} $3 != ".."
              Push "$0\$3"
              Call ${un}MangoRemoveTree
            ${EndIf}
            FindNext $2 $3
          ${EndWhile}
          FindClose $2
          RMDir "$0"
        ${EndIf}
      ${EndIf}
    ${EndIf}
    Pop $3
    Pop $2
    Pop $1
    Pop $0
  FunctionEnd
!macroend
!insertmacro MANGO_REMOVE_TREE_FUNCTION ""
!insertmacro MANGO_REMOVE_TREE_FUNCTION un.

; What uninstalling frees: what the app can make again, which is the gigabytes: the downloaded engines, the engines'
; saved conversation state and the logs. The models are the user's files and are expensive to download again: they stay,
; in whatever folder they are. The conversations (`agent\`) and the settings (the files next to the folders) stay too.
; `root` is the data folder.
!macro MANGO_FREE_SPACE root
  Push "${root}\engine"
  Call un.MangoRemoveTree
  Push "${root}\slots"
  Call un.MangoRemoveTree
  Push "${root}\memory"
  Call un.MangoRemoveTree
  Push "${root}\logs"
  Call un.MangoRemoveTree
!macroend

; Leaves 1 in `$1` when this run is the user uninstalling the app, 0 when the uninstaller runs because of a reinstall or
; an update: the installer started it (it left `MANGO_REINSTALL` in the environment), or it was told to update (`/UPDATE`)
; or to run passively (`/P`), which only an installer does.
!macro MANGO_IS_USER_UNINSTALL
  ReadEnvStr $1 MANGO_REINSTALL
  ${If} $1 == ""
  ${AndIf} $UpdateMode <> 1
  ${AndIf} $PassiveMode <> 1
    StrCpy $1 1
  ${Else}
    StrCpy $1 0
  ${EndIf}
!macroend

; When the user uninstalls, they are asked whether to free that space; keeping it by default avoids a new download for
; whoever reinstalls. The question says what goes, what stays and where. A reinstall, an update and a silent uninstall
; ask nothing and delete nothing.
!macro NSIS_HOOK_POSTUNINSTALL
  ${IfNot} ${Silent}
    !insertmacro MANGO_IS_USER_UNINSTALL
    ${If} $1 = 1
      ${If} $LANGUAGE = ${LANG_ITALIAN}
        StrCpy $0 "Vuoi liberare spazio?$\r$\n$\r$\nVengono eliminati i motori scaricati da Mango Code, la memoria che i motori salvano per ripartire più in fretta e i log: di solito diversi gigabyte, e si riscaricano o si ricreano da soli.$\r$\n$\r$\nI tuoi modelli non vengono toccati: restano in $LOCALAPPDATA\MangoCode\models, o nella cartella che hai scelto tu. Restano anche le conversazioni e le impostazioni, nella cartella $LOCALAPPDATA\MangoCode, e le ritrovi se reinstalli. Se non ti servono più, eliminali a mano."
      ${Else}
        StrCpy $0 "Free up space?$\r$\n$\r$\nThe engines Mango Code downloaded, the memory the engines save to restart faster and the logs are deleted: usually several gigabytes, and they download or build themselves again.$\r$\n$\r$\nYour models are not touched: they stay in $LOCALAPPDATA\MangoCode\models, or in the folder you chose. Your conversations and settings stay too, in the folder $LOCALAPPDATA\MangoCode, and are there if you reinstall. If you no longer need them, delete them by hand."
      ${EndIf}
      ${If} ${Cmd} `MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$0" IDYES`
        !insertmacro MANGO_FREE_SPACE "$LOCALAPPDATA\MangoCode"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

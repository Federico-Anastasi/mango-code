; Test harness of hooks.nsh (hooks.test.mjs compiles it). It stands in for Tauri's template just enough for the macros
; to expand (so a mistake in their syntax fails the build), and it is a real installer and a real uninstaller of its own:
; the installer writes the uninstaller next to itself and can run it, the uninstaller reports what the hooks decide and
; frees the space of the `data` folder next to it. Nothing of an installed app is touched.
;
; Installer options: /MARK (the installer window opened: `MangoInstallerStarted` runs), /PRE (the install section starts:
; the PREINSTALL hook runs on the folder `inst` next to it; the template's running-app check is a stand-in that writes
; `check.txt` next to the installer: 1 if `inst\resources` still existed when it ran, 0 if not), /RUN (start the uninstaller
; it wrote, as the template does when it finds an installed version). `KEY` is the registry key where the test says where
; "the installed version" is: the real key of the app is never read.
; Uninstaller options: /P and /UPDATE as in the template, /FREE (free the space).
Unicode true
RequestExecutionLevel user
SilentInstall silent
SilentUnInstall silent
OutFile "${OUT}"
LoadLanguageFile "${NSISDIR}\Contrib\Language files\Italian.nlf"
LoadLanguageFile "${NSISDIR}\Contrib\Language files\English.nlf"
!include LogicLib.nsh
!include FileFunc.nsh
!insertmacro GetOptions
!insertmacro un.GetOptions

!define MANGO_INSTALL_KEY "${KEY}"
!define SHCTX HKCU
!define MAINBINARYNAME "mango-code"
Var UpdateMode
Var PassiveMode
Function CreateOrUpdateDesktopShortcut
FunctionEnd
!macro CheckIfAppIsRunning executablePath productName
  ${If} ${FileExists} "$INSTDIR\resources"
    StrCpy $0 1
  ${Else}
    StrCpy $0 0
  ${EndIf}
  FileOpen $1 "$EXEDIR\check.txt" w
  FileWrite $1 "$0"
  FileClose $1
!macroend
!include "hooks.nsh"

; Never called: they are there for the macros to expand.
Function ExpandHooks
  !insertmacro NSIS_HOOK_PREINSTALL
  !insertmacro NSIS_HOOK_POSTINSTALL
FunctionEnd
Function un.ExpandHooks
  !insertmacro NSIS_HOOK_PREUNINSTALL
  !insertmacro NSIS_HOOK_POSTUNINSTALL
FunctionEnd

Section
  WriteUninstaller "$EXEDIR\uninstall-test.exe"
  ${GetOptions} $CMDLINE "/MARK" $0
  ${IfNot} ${Errors}
    Call MangoInstallerStarted
  ${EndIf}
  ${GetOptions} $CMDLINE "/PRE" $0
  ${IfNot} ${Errors}
    StrCpy $INSTDIR "$EXEDIR\inst"
    !insertmacro NSIS_HOOK_PREINSTALL
  ${EndIf}
  ${GetOptions} $CMDLINE "/RUN" $0
  ${IfNot} ${Errors}
    ExecWait '"$EXEDIR\uninstall-test.exe" /S _?=$EXEDIR'
  ${EndIf}
SectionEnd

Function un.onInit
  ${un.GetOptions} $CMDLINE "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  ${un.GetOptions} $CMDLINE "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}
FunctionEnd

Section Uninstall
  !insertmacro MANGO_IS_USER_UNINSTALL
  FileOpen $0 "$INSTDIR\decision.txt" w
  FileWrite $0 "$1"
  FileClose $0
  ${un.GetOptions} $CMDLINE "/FREE" $0
  ${IfNot} ${Errors}
    !insertmacro MANGO_FREE_SPACE "$INSTDIR\data"
  ${EndIf}
SectionEnd

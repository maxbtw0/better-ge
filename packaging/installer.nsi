; Installer für Better GE. Wird von build.py aufgerufen (übergibt VERSION, REVISION, STAGE, OUT, PYTAG, PYDIR).
; Installation pro Benutzer ohne Adminrechte: Der Skriptordner neben der EXE muss beschreibbar bleiben.

Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"

!define APP "Better GE"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\BetterGE"

Name "${APP}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${APP}"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
BrandingText "${APP} ${VERSION} (${REVISION})"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=0 "ProductName" "${APP}"
VIAddVersionKey /LANG=0 "FileDescription" "${APP} Setup"
VIAddVersionKey /LANG=0 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=0 "ProductVersion" "${VERSION} (${REVISION})"
VIAddVersionKey /LANG=0 "LegalCopyright" ""

!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\betterGE.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "German"

; Läuft die EXE noch, lässt sie sich nicht zum Schreiben öffnen. Still (/S): Abbruch mit Exitcode 2.
!macro CheckNotRunning
  ${If} ${FileExists} "$INSTDIR\betterGE.exe"
    ${Do}
      ClearErrors
      FileOpen $0 "$INSTDIR\betterGE.exe" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${APP} läuft noch. Bitte schließen und wiederholen." /SD IDCANCEL IDCANCEL`
        SetErrorLevel 2
        Quit
      ${EndIf}
    ${Loop}
  ${EndIf}
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "${APP} benötigt ein 64-Bit-Windows." /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section "${APP}" SecApp
  SectionIn RO
  !insertmacro CheckNotRunning
  SetOutPath "$INSTDIR"
  RMDir /r "$INSTDIR\${PYDIR}"
  File /r "${STAGE}\*.*"
  CreateDirectory "$INSTDIR\scripts"
  CreateDirectory "$INSTDIR\icons"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\betterGE.exe"

  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION} (${REVISION})"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\betterGE.exe"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
SectionEnd

Section "Desktop-Verknüpfung" SecDesktop
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\betterGE.exe"
SectionEnd

; Entfernt nur Installiertes. Eigene Skripte (scripts\), Icons (icons\) und Einstellungen (%APPDATA%\bettereditor) bleiben.
Section "Uninstall"
  !insertmacro CheckNotRunning
  Delete "$INSTDIR\betterGE.exe"
  Delete "$INSTDIR\dxcompiler.dll"
  Delete "$INSTDIR\dxil.dll"
  Delete "$INSTDIR\python3.dll"
  Delete "$INSTDIR\${PYTAG}.dll"
  Delete "$INSTDIR\${PYTAG}._pth"
  Delete "$INSTDIR\vcruntime140.dll"
  Delete "$INSTDIR\vcruntime140_1.dll"
  RMDir /r "$INSTDIR\${PYDIR}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR\scripts"
  RMDir "$INSTDIR\icons"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APP}.lnk"
  Delete "$DESKTOP\${APP}.lnk"
  DeleteRegKey HKCU "${UNINST_KEY}"
SectionEnd

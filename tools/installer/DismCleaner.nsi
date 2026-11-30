; Dism+++ installer script for NSIS 3.
;
; Build (from the project root):
;   tools\build-setup.cmd
;
; The actual install is still done by dism-installer.exe: this script only
; provides the familiar Setup wizard, the UAC request and the payload. That
; keeps checksums, access lists, the uninstall record and the upgrade logic in
; one tested place.

Unicode true
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

Var DryRun

!ifndef VERSION
  !define VERSION "1.1.2"
!endif
!ifndef DIST
  !error "DIST is not defined; run tools\build-setup.cmd"
!endif
!ifndef OUTFILE
  !error "OUTFILE is not defined; run tools\build-setup.cmd"
!endif
!ifndef ICON
  !error "ICON is not defined; run tools\build-setup.cmd"
!endif
!ifndef LICENSEFILE
  !error "LICENSEFILE is not defined; run tools\build-setup.cmd"
!endif

Name "Dism+++ ${VERSION}"
Caption "Dism+++ ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$PROGRAMFILES64\DismCleaner"
InstallDirRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DismCleaner" "InstallLocation"
!ifdef TEST
  ; The dry-run test must not ask for UAC and must not change the system.
  RequestExecutionLevel user
!else
  RequestExecutionLevel admin
!endif
BrandingText "Dism+++ ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1049 "ProductName" "Dism+++"
VIAddVersionKey /LANG=1049 "FileDescription" "Dism+++ Setup"
VIAddVersionKey /LANG=1049 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "LegalCopyright" "MIT"

!define MUI_ABORTWARNING
!define MUI_ICON "${ICON}"

!define MUI_FINISHPAGE_RUN "$INSTDIR\dism-cleaner.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(FINISH_RUN)"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${LICENSEFILE}"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "English"

LangString NEED_X64 ${LANG_RUSSIAN} "Эта версия Dism+++ предназначена для 64-разрядной Windows."
LangString NEED_X64 ${LANG_ENGLISH} "This Dism+++ build requires 64-bit Windows."
LangString INSTALL_FAILED ${LANG_RUSSIAN} "Установка не удалась. Подробности выше в окне установки."
LangString INSTALL_FAILED ${LANG_ENGLISH} "Installation failed. See the details above."
LangString FINISH_RUN ${LANG_RUSSIAN} "Запустить Dism+++"
LangString FINISH_RUN ${LANG_ENGLISH} "Run Dism+++"

Function .onInit
  SetRegView 64
  StrCpy $DryRun 0
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/DRYRUN" $R1
  ${IfNot} ${Errors}
    StrCpy $DryRun 1
  ${EndIf}
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "$(NEED_X64)"
    Abort
  ${EndIf}
FunctionEnd

Function DryRun
  nsExec::ExecToStack '"$PLUGINSDIR\payload\dism-installer.exe" install --dir "$INSTDIR" --dry-run'
  Pop $0
  Pop $1
  FileOpen $2 "$TEMP\dism-setup-test.log" w
  FileWrite $2 "exit=$0$\r$\n"
  FileClose $2
  DetailPrint "dry-run exit=$0"
  SetErrorLevel $0
  Quit
FunctionEnd

Section "Install"
  SetRegView 64
  SetOutPath "$PLUGINSDIR\payload"
  File /r "${DIST}\*"

  ${IfNot} ${FileExists} "$PLUGINSDIR\payload\dism-installer.exe"
    MessageBox MB_ICONSTOP "dism-installer.exe is missing from the payload."
    Abort
  ${EndIf}

  !ifdef TEST
    ; Build with /DTEST: only validate the payload and the install plan.
    Call DryRun
  !else
    ${If} $DryRun == 1
      Call DryRun
    ${EndIf}
    DetailPrint "Installing Dism+++..."
    nsExec::ExecToStack '"$PLUGINSDIR\payload\dism-installer.exe" install --dir "$INSTDIR"'
    Pop $0
    Pop $1

    ${If} $0 != 0
      MessageBox MB_ICONSTOP|MB_OK "$(INSTALL_FAILED)$\r$\n$\r$\n$1"
      SetErrorLevel 1
      Abort
    ${EndIf}

    ${IfNot} ${FileExists} "$INSTDIR\dism-cleaner.exe"
      MessageBox MB_ICONSTOP "$(INSTALL_FAILED)"
      SetErrorLevel 1
      Abort
    ${EndIf}
  !endif
SectionEnd

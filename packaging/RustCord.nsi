Unicode true
RequestExecutionLevel user
Name "RustCord"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Dorion"
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "RustCord"
VIAddVersionKey "FileDescription" "RustCord · Installation Windows"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "devnsanchez"
VIAddVersionKey "LegalCopyright" "SpikeHD et contributeurs · GPL-3.0"
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!define MUI_ICON "..\src-tauri\icons\icon.ico"
!define MUI_UNICON "..\src-tauri\icons\icon.ico"
!define MUI_WELCOMEPAGE_TEXT "Cet assistant installe RustCord pour votre compte Windows. Les menus français et les réglages vidéo font partie du client. Quittez le client avant de continuer. Si WebView2 manque, il sera installé depuis Microsoft."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "French"

!macro deploy MODE
  ${IfNot} ${RunningX64}
    SetErrorLevel 1
    Abort
  ${EndIf}
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File "Install.ps1"
  !if "${MODE}" == "install"
    File "NotificationIdentity.cs"
    File "${DIST}\RustCord.exe"
    File "..\src-tauri\icons\icon.ico"
    File "..\src-tauri\extension\background.js"
    File "..\src-tauri\extension\dnr-rules.json"
    File "..\src-tauri\extension\manifest.json"
    File "..\LICENSE"
    File "..\NOTICE.md"
    File "Shelter-LICENSE"
    ClearErrors
    WriteUninstaller "$PLUGINSDIR\Uninstall.exe"
    ${If} ${Errors}
      SetErrorLevel 1
      Abort
    ${EndIf}
  !endif
  ${DisableX64FSRedirection}
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\Install.ps1" -Mode ${MODE} -Version "${VERSION}"'
  ${EnableX64FSRedirection}
  Pop $0
  Pop $1
  ${If} $0 != 0
    MessageBox MB_ICONSTOP|MB_OK "Opération interrompue. $1" /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
!macroend

Section
  !insertmacro deploy install
SectionEnd

Section "Uninstall"
  !insertmacro deploy uninstall
SectionEnd

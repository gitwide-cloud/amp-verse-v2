Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include "x64.nsh"
!include "MUI2.nsh"
!define APP "AMP Verse v2 Server"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AMPVerseV2Server"
!define MUI_ICON "..\desktop\icons\icon.ico"
!define MUI_UNICON "..\desktop\icons\icon.ico"
Name "${APP}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\AMP Verse v2 Server\bin"
ShowInstDetails show
!define MUI_WELCOMEPAGE_TEXT "Install the local AMP Verse server and Start menu shortcuts for this account. Stop any running AMP Verse server with Ctrl+C before continuing. Your desktop application and profile are separate."
!define AV_SERVER
!include "..\setup.nsh"
!insertmacro MUI_PAGE_WELCOME
Page custom AvMusicPage AvMusicLeave
Page custom AvAccessPage AvAccessLeave
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "Start AMP Verse v2 Server from the Start menu, then choose Open Server UI. Keep the server window open. Press Ctrl+C there to stop it before updating or uninstalling."
!define MUI_FINISHPAGE_RUN "$INSTDIR\amp-server.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start AMP Verse v2 Server"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "This server requires 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  AllowSkipFiles off
  check_server:
    IfFileExists "$INSTDIR\amp-server.exe" 0 install_server
    ClearErrors
    FileOpen $0 "$INSTDIR\amp-server.exe" a
    IfErrors blocked
    FileClose $0
    Goto install_server
  blocked:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Setup cannot replace amp-server.exe. If AMP Verse Server is running, press Ctrl+C in its console and wait for it to close. Otherwise, check write access to $INSTDIR. Then choose Retry." /SD IDCANCEL IDRETRY check_server
    SetErrorLevel 2
    Abort
  install_server:
  SetOverwrite on
  File /oname=amp-server.exe "${BINARY}"
  StrCpy $AvExe "$INSTDIR\amp-server.exe"
  Call AvApply
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateDirectory "$SMPROGRAMS\${APP}"
  CreateShortcut "$SMPROGRAMS\${APP}\Start AMP Verse v2 Server.lnk" "$INSTDIR\amp-server.exe"
  WriteINIStr "$SMPROGRAMS\${APP}\Open Server UI.url" "InternetShortcut" "URL" "http://127.0.0.1:18790/"
  WriteRegStr HKCU "${KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\amp-server.exe"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  ClearErrors
  Delete "$INSTDIR\amp-server.exe"
  IfErrors 0 +3
    MessageBox MB_OK|MB_ICONSTOP "Stop the server with Ctrl+C and retry." /SD IDOK
    Abort
  Delete "$SMPROGRAMS\${APP}\Start AMP Verse v2 Server.lnk"
  Delete "$SMPROGRAMS\${APP}\Open Server UI.url"
  RMDir "$SMPROGRAMS\${APP}"
  DeleteRegValue HKCU "${AV_RUN_KEY}" "${AV_RUN}"
  DeleteRegKey HKCU "${KEY}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd

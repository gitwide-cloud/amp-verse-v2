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
!define MUI_WELCOMEPAGE_TEXT "Install the local AMP Verse server and Start menu shortcuts for this account. Quit any running server from its tray icon before continuing. Your desktop application and profile are separate."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "Open the launcher from the tray icon. Closing the launcher leaves the server running. Choose Quit AMP Verse server before updating or uninstalling."
!define MUI_FINISHPAGE_RUN "$INSTDIR\amp-server.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start AMP Verse v2 Server"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Start with Windows"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION RegisterStartup
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE FinishStartup
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function FinishStartup
  SendMessage $mui.FinishPage.ShowReadme ${BM_GETCHECK} 0 0 $0
  ${If} $0 != ${BST_CHECKED}
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "AMP Verse Server"
  ${EndIf}
FunctionEnd

Function RegisterStartup
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "AMP Verse Server" '"$INSTDIR\amp-server.exe" --background'
FunctionEnd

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
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Setup cannot replace amp-server.exe. If AMP Verse Server is running, choose Quit AMP Verse server in the tray and wait for it to close. Otherwise, check write access to $INSTDIR. Then choose Retry." /SD IDCANCEL IDRETRY check_server
    SetErrorLevel 2
    Abort
  install_server:
  SetOverwrite on
  File /oname=amp-server.exe "${BINARY}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  IfSilent 0 +2
  Call RegisterStartup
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
    MessageBox MB_OK|MB_ICONSTOP "Quit the server from its tray icon and retry." /SD IDOK
    Abort
  Delete "$SMPROGRAMS\${APP}\Start AMP Verse v2 Server.lnk"
  Delete "$SMPROGRAMS\${APP}\Open Server UI.url"
  RMDir "$SMPROGRAMS\${APP}"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "AMP Verse Server"
  DeleteRegKey HKCU "${KEY}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd

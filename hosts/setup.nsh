; Installer pages shared by the server and Tauri desktop bundles.
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "StrFunc.nsh"
${StrTok}
!ifdef AV_SERVER
  !define AV_PROFILE "AMP Verse v2 Server"
  !define AV_RUN "AMP Verse Server"
!else
  !define AV_PROFILE "AMP Verse v2"
  !define AV_RUN "AMP Verse Desktop"
!endif
!define AV_RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
Var AvMusic
Var AvHome
Var AvEdit
Var AvHomeEdit
!ifndef AV_LITE
Var AvPassword
Var AvConfirm
!ifndef AV_SERVER
Var AvPrivate
!endif
!endif
Var AvStartup
Var AvLan
Var AvReady
Var AvExe
Var AvSecret
Var AvLength

Function AvBrowse
  Pop $0
  nsDialogs::SelectFolderDialog "Choose a folder" ""
  Pop $1
  StrCmp $1 "error" done
  ${If} $0 == $AvHomeEdit
    ${NSD_SetText} $AvHome $1
    Return
  ${EndIf}
  ${NSD_GetText} $AvEdit $2
  ${If} $2 != ""
    StrCpy $1 "$2|$1"
  ${EndIf}
  ${NSD_SetText} $AvEdit $1
done:
FunctionEnd

Function AvMusicPage
  StrCpy $AvReady ""
!ifdef AV_SERVER
  IfFileExists "$INSTDIR\amp-server.exe" 0 +2
    Abort
!else
  Call SkipIfPassive
  IfFileExists "$INSTDIR\amp-desktop.exe" 0 +2
    Abort
!endif
  IfSilent 0 +2
    Abort
  ; Leave existing profiles and silent upgrades to the in-app setup check.
  IfFileExists "$APPDATA\${AV_PROFILE}\settings.json" 0 +2
    Abort
  ${If} $AvMusic == ""
    ReadEnvStr $0 USERPROFILE
    !macro AVGuess ext
      IfFileExists "$0\Music\*.${ext}" 0 +2
        StrCpy $AvMusic "$0\Music"
    !macroend
    !insertmacro AVGuess mp3
    !insertmacro AVGuess wav
    !insertmacro AVGuess flac
    !insertmacro AVGuess m4a
    !insertmacro AVGuess aac
    !insertmacro AVGuess ogg
    !insertmacro AVGuess opus
    !insertmacro AVGuess wma
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "Your music" "Add music folders and choose a library home."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateLabel} 0 0 100% 22u "Music folders, including network shares. Browse adds a folder. Separate paths with |."
  Pop $0
  ${NSD_CreateText} 0 24u 75% 14u "$AvMusic"
  Pop $AvEdit
  ${NSD_CreateButton} 76% 24u 24% 14u "Browse..."
  Pop $0
  ${NSD_OnClick} $0 AvBrowse
  ${NSD_CreateLabel} 0 52u 100% 22u "Library home. Leave blank to use your first music folder."
  Pop $0
  ${NSD_CreateText} 0 76u 75% 14u ""
  Pop $AvHome
  ${NSD_CreateButton} 76% 76u 24% 14u "Browse..."
  Pop $AvHomeEdit
  ${NSD_OnClick} $AvHomeEdit AvBrowse
  nsDialogs::Show
FunctionEnd
Function AvMusicLeave
  ${NSD_GetText} $AvEdit $AvMusic
  ${NSD_GetText} $AvHome $AvHome
  ${If} $AvHome == ""
    ${StrTok} $AvHome "$AvMusic" "|" "0" "0"
  ${EndIf}
  StrCpy $0 0
  loop:
    ${StrTok} $1 "$AvMusic" "|" "$0" "0"
    StrCmp $1 "" invalid
    IfFileExists "$1\*.*" 0 invalid
    IntOp $0 $0 + 1
    ${StrTok} $1 "$AvMusic" "|" "$0" "0"
    StrCmp $1 "" valid loop
    invalid:
      MessageBox MB_ICONEXCLAMATION|MB_OK "Choose at least one accessible music folder."
      Abort
  valid:
  StrCpy $AvReady "folders"
FunctionEnd
Function AvAccessPage
  StrCmp $AvReady "" 0 +2
    Abort
  !insertmacro MUI_HEADER_TEXT "Control and startup" "Choose how AMP Verse starts and connects."
  nsDialogs::Create 1018
  Pop $0
!ifndef AV_LITE
  ${NSD_CreateLabel} 0 0 100% 12u "Control password (also for server admin), at least 6 characters"
  Pop $0
  ${NSD_CreatePassword} 0 14u 100% 14u ""
  Pop $AvPassword
  ${NSD_CreateLabel} 0 32u 100% 12u "Repeat password"
  Pop $0
  ${NSD_CreatePassword} 0 46u 100% 14u ""
  Pop $AvConfirm
  SendMessage $AvPassword 0xC5 8193 0
  SendMessage $AvConfirm 0xC5 8193 0
!ifndef AV_SERVER
  ${NSD_CreateCheckbox} 0 65u 100% 12u "Keep this computer private"
  Pop $AvPrivate
!endif
  ${NSD_CreateCheckbox} 0 86u 100% 12u "Network access"
  Pop $AvLan
!else
  ${NSD_CreateLabel} 0 0 100% 24u "Lite runs privately. Remote control requires the Remote engine."
  Pop $0
!endif
  ${NSD_CreateCheckbox} 0 104u 100% 12u "Start with Windows"
  Pop $AvStartup
!ifdef AV_SERVER
  ${NSD_Check} $AvStartup
  ${NSD_Check} $AvLan
!endif
  nsDialogs::Show
FunctionEnd

Function AvErase
  ${If} $AvSecret != 0
  ${AndIf} $AvSecret != ""
    System::Call 'ntdll::RtlZeroMemory(p $AvSecret, p 16388)'
    System::Free $AvSecret
    StrCpy $AvSecret 0
  ${EndIf}
FunctionEnd
Function AvAccessLeave
  Call AvErase
  StrCpy $AvLength 0
  ${NSD_GetState} $AvStartup $6
!ifdef AV_LITE
  StrCpy $AvLan 0
!else
  ${NSD_GetState} $AvLan $1
!ifndef AV_SERVER
  ${NSD_GetState} $AvPrivate $0
  ${If} $0 == 1
    StrCpy $AvLan 0
    StrCpy $AvStartup $6
    StrCpy $AvReady "yes"
    Return
  ${EndIf}
!endif
  System::Alloc 16388
  Pop $AvSecret
  System::Alloc 16388
  Pop $2
  System::Call 'user32::GetWindowTextW(p $AvPassword,p $AvSecret,i 8194)i.r3'
  System::Call 'user32::GetWindowTextW(p $AvConfirm,p r2,i 8194)i.r4'
  System::Call 'kernel32::CompareStringOrdinal(p $AvSecret,i r3,p r2,i r4,i 0)i.r5'
  System::Call 'ntdll::RtlZeroMemory(p r2,p 16388)'
  System::Free $2
  ${If} $5 != 2
  ${OrIf} $3 < 6
  ${OrIf} $3 > 8192
    Call AvErase
    MessageBox MB_OK|MB_ICONEXCLAMATION "Enter the same password twice. Use 6 to 4,096 characters."
    Abort
  ${EndIf}
  IntOp $AvLength $3 * 2
  StrCpy $AvLan $1
!endif
  StrCpy $AvStartup $6
  StrCpy $AvReady "yes"
FunctionEnd

; NSIS is an x86 process. STARTUPINFOW is 68 bytes. Only the pipe's
; read handle is inherited. Pass a single message, then close for EOF.
!macro AvLine value
  StrCpy $6 "${value}$\n"
  StrLen $7 $6
  IntOp $7 $7 * 2
  System::Call 'kernel32::WriteFile(p r2,w r6,i r7,*i .r8,p 0)i.r9'
  StrCmp $9 0 failed
  StrCmp $7 $8 0 failed
!macroend
Function AvApply
  StrCmp $AvReady "yes" 0 done
  StrCpy $1 0
  StrCpy $2 0
  StrCpy $3 0
  System::Call 'kernel32::CreatePipe(*p .r1,*p .r2,p 0,i 32768)i.r0'
  StrCmp $0 0 failed
  System::Call 'kernel32::SetHandleInformation(p r1,i 1,i 1)i.r0'
  StrCmp $0 0 failed
  System::Call '*(i 68,p 0,p 0,p 0,i 0,i 0,i 0,i 0,i 0,i 0,i 0,i 256,i 0,p 0,p r1,p 0,p 0)p.r4'
  System::Alloc 16
  Pop $5
  StrCpy $6 '"$AvExe" --setup'
  StrCpy $7 "$AvExe"
  System::Call 'kernel32::CreateProcessW(w r7,w r6,p 0,p 0,i 1,i 0x08000000,p 0,p 0,p r4,p r5)i.r0'
  System::Free $4
  System::Call '*$5(p .r3,p .r4)'
  System::Free $5
  StrCmp $0 0 failed
  System::Call 'kernel32::CloseHandle(p r4)'
  System::Call 'kernel32::CloseHandle(p r1)'
  StrCpy $1 0
  !insertmacro AvLine "$AvMusic"
  !insertmacro AvLine "$AvHome"
  !insertmacro AvLine "$AvLan"
  ${If} $AvLength > 0
    System::Call 'kernel32::WriteFile(p r2,p $AvSecret,i $AvLength,*i .r8,p 0)i.r9'
    StrCmp $9 0 failed
    StrCmp $8 $AvLength 0 failed
  ${EndIf}
  Call AvErase
  System::Call 'kernel32::CloseHandle(p r2)'
  StrCpy $2 0
  System::Call 'kernel32::WaitForSingleObject(p r3,i 180000)i.r0'
  StrCmp $0 0 0 failed
  System::Call 'kernel32::GetExitCodeProcess(p r3,*i .r4)i.r0'
  StrCmp $0 0 failed
  StrCmp $4 0 0 failed
  System::Call 'kernel32::CloseHandle(p r3)'
  ${If} $AvStartup == 1
!ifdef AV_SERVER
    WriteRegStr HKCU "${AV_RUN_KEY}" "${AV_RUN}" '"$AvExe" --background'
!else
    WriteRegStr HKCU "${AV_RUN_KEY}" "${AV_RUN}" '"$AvExe"'
!endif
  ${Else}
    DeleteRegValue HKCU "${AV_RUN_KEY}" "${AV_RUN}"
  ${EndIf}
  Return
failed:
  Call AvErase
  System::Call 'kernel32::CloseHandle(p r1)'
  System::Call 'kernel32::CloseHandle(p r2)'
  System::Call 'kernel32::CloseHandle(p r3)'
  MessageBox MB_ICONEXCLAMATION|MB_OK "AMP Verse could not complete setup. Check your folders and finish setup on first launch." /SD IDOK
done:
FunctionEnd

!ifndef AV_SERVER
  ; Add pages immediately before MUI's install step, after Tauri's normal pages.
  !macroundef MUI_PAGE_INSTFILES
  !macro MUI_PAGE_INSTFILES
    Function AvDesktopMusic
      StrCmp $UpdateMode 1 0 +2
        Abort
      Call AvMusicPage
    FunctionEnd
    Page custom AvDesktopMusic AvMusicLeave
    Page custom AvAccessPage AvAccessLeave
    !insertmacro MUI_PAGE_INIT
    !insertmacro MUI_PAGEDECLARATION_INSTFILES
  !macroend
  !macro NSIS_HOOK_POSTINSTALL
    ${If} $UpdateMode != 1
      StrCpy $AvExe "$INSTDIR\${MAINBINARYNAME}.exe"
      Call AvApply
    ${EndIf}
  !macroend
  !macro NSIS_HOOK_POSTUNINSTALL
    ${If} $UpdateMode != 1
      DeleteRegValue HKCU "${AV_RUN_KEY}" "${AV_RUN}"
    ${EndIf}
  !macroend
!endif

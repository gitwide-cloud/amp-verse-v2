!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ReadEnvStr $R8 "AMP_ALREADY_CLEANED"
    ${If} $R8 != "1"
      StrCpy $R8 "--keep-data"
      ${If} $DeleteAppDataCheckboxState = 1
        StrCpy $R8 "--remove-data"
      ${EndIf}
      ; Never let NSIS recursively delete a folder our safety checks rejected.
      StrCpy $DeleteAppDataCheckboxState 0
      nsExec::ExecToStack '"$INSTDIR\amp-uninstall.exe" --desktop --from-nsis --quiet $R8'
      Pop $R8
      Pop $R9
      ${If} $R8 == 2
        MessageBox MB_ICONEXCLAMATION "Some items were kept. See the amp-uninstall report in your temporary folder." /SD IDOK
      ${ElseIf} $R8 != 0
        MessageBox MB_ICONSTOP "AMP Verse could not be removed safely. Close the app and check the amp-uninstall report in your temporary folder." /SD IDOK
        SetErrorLevel 3
        Abort
      ${EndIf}
    ${EndIf}
    StrCpy $DeleteAppDataCheckboxState 0
  ${EndIf}
!macroend

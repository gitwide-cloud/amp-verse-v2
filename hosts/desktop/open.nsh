!include "${__FILEDIR__}\..\setup.nsh"
!macro NSIS_HOOK_POSTINSTALL
  !insertmacro AvSetupDesktop
  WriteRegStr HKCU "Software\Classes\AMPVerse.Audio" "" "AMP Verse audio"
  WriteRegStr HKCU "Software\Classes\AMPVerse.Audio\shell" "" "player"
  WriteRegStr HKCU "Software\Classes\AMPVerse.Audio\shell\player" "" "Play in AMP Verse"
  WriteRegStr HKCU "Software\Classes\AMPVerse.Audio\shell\player\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" --player "%1"'
  WriteRegStr HKCU "Software\Classes\AMPVerse.Audio\shell\preview" "" "Preview in AMP Verse"
  WriteRegStr HKCU "Software\Classes\AMPVerse.Audio\shell\preview\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" --preview "%1"'
  WriteRegStr HKCU "Software\Classes\AMPVerse.Audio\shell\dj" "" "Load to AMP Verse DJ"
  WriteRegStr HKCU "Software\Classes\AMPVerse.Audio\shell\dj\command" "" '"$INSTDIR\${MAINBINARYNAME}.exe" --dj "%1"'
  WriteRegStr HKCU "Software\Classes\.mp3\OpenWithProgids" "AMPVerse.Audio" ""
  WriteRegStr HKCU "Software\Classes\.m4a\OpenWithProgids" "AMPVerse.Audio" ""
  WriteRegStr HKCU "Software\Classes\.flac\OpenWithProgids" "AMPVerse.Audio" ""
  WriteRegStr HKCU "Software\Classes\.wav\OpenWithProgids" "AMPVerse.Audio" ""
  WriteRegStr HKCU "Software\Classes\.ogg\OpenWithProgids" "AMPVerse.Audio" ""
  WriteRegStr HKCU "Software\Classes\.opus\OpenWithProgids" "AMPVerse.Audio" ""
  WriteRegStr HKCU "Software\Classes\.aac\OpenWithProgids" "AMPVerse.Audio" ""
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegKey HKCU "Software\Classes\AMPVerse.Audio"
  DeleteRegValue HKCU "Software\Classes\.mp3\OpenWithProgids" "AMPVerse.Audio"
  DeleteRegValue HKCU "Software\Classes\.m4a\OpenWithProgids" "AMPVerse.Audio"
  DeleteRegValue HKCU "Software\Classes\.flac\OpenWithProgids" "AMPVerse.Audio"
  DeleteRegValue HKCU "Software\Classes\.wav\OpenWithProgids" "AMPVerse.Audio"
  DeleteRegValue HKCU "Software\Classes\.ogg\OpenWithProgids" "AMPVerse.Audio"
  DeleteRegValue HKCU "Software\Classes\.opus\OpenWithProgids" "AMPVerse.Audio"
  DeleteRegValue HKCU "Software\Classes\.aac\OpenWithProgids" "AMPVerse.Audio"
!macroend

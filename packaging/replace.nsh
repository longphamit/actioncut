; Putting in and taking out programs that may be running. Windows does not let anyone overwrite or
; delete a running program, but it can be renamed, and goes on running under its new name.
!include "LogicLib.nsh"

; Sets $1 to a name that is not in use: BASE, BASE1, BASE2...
!macro FreeName BASE
  StrCpy $0 0
  StrCpy $1 "${BASE}"
  ${While} ${FileExists} "$1"
    IntOp $0 $0 + 1
    StrCpy $1 "${BASE}$0"
  ${EndWhile}
!macroend

; What cannot be deleted yet is removed by actioncut-mcp when it starts, or by the next installer.
!macro Put NAME
  Delete "$INSTDIR\${NAME}.old*"
  ${If} ${FileExists} "$INSTDIR\${NAME}"
    !insertmacro FreeName "$INSTDIR\${NAME}.old"
    Rename "$INSTDIR\${NAME}" "$1"
  ${EndIf}
  File "${BIN}\${NAME}"
  Delete "$INSTDIR\${NAME}.old*"
!macroend

; A program that still runs is moved to the folder for temporary files.
!macro TakeOut NAME
  FindFirst $2 $3 "$INSTDIR\${NAME}*"
  ${While} $3 != ""
    Delete "$INSTDIR\$3"
    ${If} ${FileExists} "$INSTDIR\$3"
      !insertmacro FreeName "$TEMP\$3.old"
      Rename "$INSTDIR\$3" "$1"
    ${EndIf}
    FindNext $2 $3
  ${EndWhile}
  FindClose $2
!macroend

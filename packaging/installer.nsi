; Windows installer, for the current user only (no administrator rights).
; makensis -DBIN=<folder with actioncut.exe, actioncut-mcp.exe, actioncut-app.exe, ffmpeg.exe, ffprobe.exe, NOTICE, README.md, FFMPEG.txt> -DOUT=<setup.exe> installer.nsi
Unicode true
!include "MUI2.nsh"
!include "replace.nsh"

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ActionCut"
Name "ActionCut"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\ActionCut"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "0.3.12.0"
VIAddVersionKey "ProductName" "ActionCut"
VIAddVersionKey "FileDescription" "ActionCut Setup"
VIAddVersionKey "FileVersion" "0.3.12"
VIAddVersionKey "LegalCopyright" "ActionCut"

!define MUI_ICON "icon.ico"
!define MUI_UNICON "icon.ico"
!define MUI_WELCOMEPAGE_TEXT "ActionCut là phần mềm edit video: bạn kéo thả trong cửa sổ, hoặc để Claude edit cùng qua MCP. FFmpeg đã có sẵn trong bộ cài.$\r$\n$\r$\nKhông cần thoát Claude hay đóng ActionCut trước khi cài."
!define MUI_FINISHPAGE_TEXT "Bây giờ không cần đóng gì. Claude dùng kết nối mới từ lần mở sau; cửa sổ ActionCut đang mở cũng vậy.$\r$\n$\r$\nMuốn thử, hãy hỏi Claude: Kiểm tra ActionCut đã sẵn sàng chưa.$\r$\n$\r$\nActionCut đọc video trong thư mục Videos và lưu project vào Videos\ActionCut."
!define MUI_FINISHPAGE_RUN "$INSTDIR\actioncut-app.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Mở ActionCut"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Vietnamese"

Section "ActionCut và FFmpeg" Main
  SectionIn RO
  SetOutPath "$INSTDIR"
  !insertmacro Put "actioncut.exe"
  !insertmacro Put "actioncut-mcp.exe"
  !insertmacro Put "actioncut-app.exe"
  !insertmacro Put "ffmpeg.exe"
  !insertmacro Put "ffprobe.exe"
  File "${BIN}\NOTICE"
  File "${BIN}\README.md"
  File "${BIN}\FFMPEG.txt"
  File /nonfatal /r "${BIN}\kho"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateDirectory "$SMPROGRAMS\ActionCut"
  CreateShortcut "$SMPROGRAMS\ActionCut\ActionCut.lnk" "$INSTDIR\actioncut-app.exe" "" "$INSTDIR\actioncut-app.exe" 0
  CreateShortcut "$SMPROGRAMS\ActionCut\Kiểm tra ActionCut.lnk" "$INSTDIR\actioncut.exe" "selftest --pause"
  CreateShortcut "$SMPROGRAMS\ActionCut\Kết nối với Claude.lnk" "$INSTDIR\actioncut.exe" "connect --pause"
  CreateShortcut "$SMPROGRAMS\ActionCut\Gỡ cài đặt ActionCut.lnk" "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "ActionCut"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\actioncut-app.exe"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "0.3.12"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

Section "Biểu tượng trên màn hình Desktop" Desktop
  CreateShortcut "$DESKTOP\ActionCut.lnk" "$INSTDIR\actioncut-app.exe" "" "$INSTDIR\actioncut-app.exe" 0
SectionEnd

Section "Kết nối với Claude" Connect
  nsExec::ExecToLog '"$INSTDIR\actioncut.exe" connect'
  Pop $0
  StrCmp $0 "0" done
    MessageBox MB_ICONEXCLAMATION "Chưa kết nối được với Claude. Hãy mở Claude một lần, rồi chạy Kết nối với Claude trong menu Start." /SD IDOK
  done:
SectionEnd

; Only the files put here are removed; projects and videos stay.
Section "Uninstall"
  nsExec::ExecToLog '"$INSTDIR\actioncut.exe" disconnect'
  Pop $0
  !insertmacro TakeOut "actioncut.exe"
  !insertmacro TakeOut "actioncut-mcp.exe"
  !insertmacro TakeOut "actioncut-app.exe"
  !insertmacro TakeOut "ffmpeg.exe"
  !insertmacro TakeOut "ffprobe.exe"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\FFMPEG.txt"
  RMDir /r "$INSTDIR\kho"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$LOCALAPPDATA\ActionCut\mcp-*.json"
  RMDir "$LOCALAPPDATA\ActionCut"
  Delete "$DESKTOP\ActionCut.lnk"
  Delete "$SMPROGRAMS\ActionCut\ActionCut.lnk"
  Delete "$SMPROGRAMS\ActionCut\Kiểm tra ActionCut.lnk"
  Delete "$SMPROGRAMS\ActionCut\Kết nối với Claude.lnk"
  Delete "$SMPROGRAMS\ActionCut\Gỡ cài đặt ActionCut.lnk"
  RMDir "$SMPROGRAMS\ActionCut"
  DeleteRegKey HKCU "${KEY}"
SectionEnd

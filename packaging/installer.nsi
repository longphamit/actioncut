; Windows installer, for the current user only (no administrator rights).
; makensis -DBIN=<folder with actioncut.exe, actioncut-app.exe, ffmpeg.exe, ffprobe.exe, NOTICE, README.md, FFMPEG.txt> -DOUT=<setup.exe> installer.nsi
Unicode true
!include "MUI2.nsh"

!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ActionCut"
Name "ActionCut"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\ActionCut"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "0.2.0.0"
VIAddVersionKey "ProductName" "ActionCut"
VIAddVersionKey "FileDescription" "ActionCut Setup"
VIAddVersionKey "FileVersion" "0.2.0"
VIAddVersionKey "LegalCopyright" "ActionCut"

!define MUI_WELCOMEPAGE_TEXT "ActionCut là phần mềm edit video: bạn kéo thả trong cửa sổ, hoặc để Claude edit cùng qua MCP. FFmpeg đã có sẵn trong bộ cài.$\r$\n$\r$\nHãy thoát hẳn Claude và đóng ActionCut trước khi tiếp tục."
!define MUI_FINISHPAGE_TEXT "Muốn Claude edit cùng, hãy mở lại Claude rồi hỏi: Kiểm tra ActionCut đã sẵn sàng chưa.$\r$\n$\r$\nActionCut đọc video trong thư mục Videos và lưu project vào Videos\ActionCut."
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
  File "${BIN}\actioncut.exe"
  File "${BIN}\actioncut-app.exe"
  File "${BIN}\ffmpeg.exe"
  File "${BIN}\ffprobe.exe"
  File "${BIN}\NOTICE"
  File "${BIN}\README.md"
  File "${BIN}\FFMPEG.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateDirectory "$SMPROGRAMS\ActionCut"
  CreateShortcut "$SMPROGRAMS\ActionCut\ActionCut.lnk" "$INSTDIR\actioncut-app.exe"
  CreateShortcut "$SMPROGRAMS\ActionCut\Kiểm tra ActionCut.lnk" "$INSTDIR\actioncut.exe" "selftest --pause"
  CreateShortcut "$SMPROGRAMS\ActionCut\Kết nối với Claude.lnk" "$INSTDIR\actioncut.exe" "connect --pause"
  CreateShortcut "$SMPROGRAMS\ActionCut\Gỡ cài đặt ActionCut.lnk" "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "ActionCut"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "0.2.0"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

Section "Biểu tượng trên màn hình Desktop" Desktop
  CreateShortcut "$DESKTOP\ActionCut.lnk" "$INSTDIR\actioncut-app.exe"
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
  Delete "$INSTDIR\actioncut.exe"
  Delete "$INSTDIR\actioncut-app.exe"
  Delete "$INSTDIR\ffmpeg.exe"
  Delete "$INSTDIR\ffprobe.exe"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\FFMPEG.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$DESKTOP\ActionCut.lnk"
  Delete "$SMPROGRAMS\ActionCut\ActionCut.lnk"
  Delete "$SMPROGRAMS\ActionCut\Kiểm tra ActionCut.lnk"
  Delete "$SMPROGRAMS\ActionCut\Kết nối với Claude.lnk"
  Delete "$SMPROGRAMS\ActionCut\Gỡ cài đặt ActionCut.lnk"
  RMDir "$SMPROGRAMS\ActionCut"
  DeleteRegKey HKCU "${KEY}"
SectionEnd

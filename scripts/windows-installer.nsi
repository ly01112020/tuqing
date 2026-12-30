; Built by package-windows.cmd --installer from the repository root.
Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 16
ManifestDPIAware true

!include MUI2.nsh
!include x64.nsh
!define APP_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Tuqing"
!define APP_DIR "$LOCALAPPDATA\Programs\Tuqing"

Name "图轻"
OutFile "${OUTPUT}"
InstallDir "${APP_DIR}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "图轻"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "图轻安装程序"
VIAddVersionKey "FileVersion" "${VERSION}.0"
VIAddVersionKey "LegalCopyright" "图轻 · GPL-3.0-or-later"

!define MUI_ICON "assets\yangmei.ico"
!define MUI_UNICON "assets\yangmei.ico"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "安装图轻 v${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "仅为当前用户安装图轻，并在开始菜单创建快捷方式。$\r$\n$\r$\n安装位置$\r$\n$INSTDIR$\r$\n$\r$\n运行需要 Microsoft Edge WebView2。更新前请先关闭图轻。"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "图轻需要 64 位 Windows。" /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  StrCpy $INSTDIR "${APP_DIR}"
  ; Never overwrite a portable copy or an unrelated directory.
  ReadRegStr $0 HKCU "${APP_KEY}" "InstallLocation"
  ${If} $0 != $INSTDIR
  ${AndIf} ${FileExists} "$INSTDIR\*.*"
    MessageBox MB_OK|MB_ICONSTOP "安装文件夹已存在，请先移走原有文件。$\r$\n$INSTDIR" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section "图轻"
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File "/oname=tuqing.exe" "${BINARY}"
  File "README.md"
  File "LICENSE"
  File "codec-NOTICES"
  File "imagequant-COPYRIGHT"
  File "libwebp-COPYING"
  File "libwebp-PATENTS"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\图轻.lnk" "$INSTDIR\tuqing.exe"
  WriteRegStr HKCU "${APP_KEY}" "DisplayName" "图轻"
  WriteRegStr HKCU "${APP_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${APP_KEY}" "DisplayIcon" "$INSTDIR\tuqing.exe"
  WriteRegStr HKCU "${APP_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${APP_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${APP_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${APP_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  ReadRegStr $0 HKCU "${APP_KEY}" "InstallLocation"
  ${If} $INSTDIR != "${APP_DIR}"
  ${OrIf} $0 != $INSTDIR
    Abort
  ${EndIf}
  ClearErrors
  Delete "$INSTDIR\tuqing.exe"
  IfErrors 0 +3
    MessageBox MB_OK|MB_ICONSTOP "请先关闭图轻，再运行卸载程序。" /SD IDOK
    Abort
  Delete "$SMPROGRAMS\图轻.lnk"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\codec-NOTICES"
  Delete "$INSTDIR\imagequant-COPYRIGHT"
  Delete "$INSTDIR\libwebp-COPYING"
  Delete "$INSTDIR\libwebp-PATENTS"
  Delete "$INSTDIR\Uninstall.exe"
  DeleteRegKey HKCU "${APP_KEY}"
  RMDir "$INSTDIR"
SectionEnd

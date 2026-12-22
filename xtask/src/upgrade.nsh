!include "nsDialogs.nsh"
LangString CloseClipForge ${LANG_SIMPCHINESE} "关闭 ClipForge 并继续安装"
LangString CloseClipForge ${LANG_ENGLISH} "Close ClipForge and continue"
LangString Waiting ${LANG_SIMPCHINESE} "正在等待 ClipForge 退出…"
LangString Waiting ${LANG_ENGLISH} "Waiting for ClipForge to exit…"
LangString StillBusy ${LANG_SIMPCHINESE} "仍无法写入。请手动退出 ClipForge 或检查目录权限，再点击“重试”。"
LangString StillBusy ${LANG_ENGLISH} "Still unable to write. Exit ClipForge or check folder permissions, then click Retry."

Var MenuLink
Var DesktopLink
Var Attempts
Var BusyPage
Var CloseButton
Var StatusLabel
Var FinishPage
Var LaunchButton
Var FinishButton
LangString LaunchApp ${LANG_SIMPCHINESE} "启动 ClipForge"
LangString LaunchApp ${LANG_ENGLISH} "Launch ClipForge"
LangString LaunchError ${LANG_SIMPCHINESE} "无法启动 ClipForge。请检查安装目录后重试。"
LangString LaunchError ${LANG_ENGLISH} "Could not launch ClipForge. Check the installation folder and try again."
LangString FinishOnly ${LANG_SIMPCHINESE} "完成"
LangString FinishOnly ${LANG_ENGLISH} "Finish"

Function .onInit
  StrCpy $MenuLink 1
  StrCpy $DesktopLink 0
FunctionEnd

!macro StylePage page kind
  StrCpy $0 ${page}
  StrCpy $1 ${kind}
  StrCpy $2 $LANGUAGE
  StrCpy $3 "v${CF_VERSION}"
  StrCpy $4 $MenuLink
  StrCpy $5 $DesktopLink
  StrCpy $6 $INSTDIR
  StrCpy $7 $CloseButton
  ClipWizard::Style /NOUNLOAD
!macroend

Function ShowDirectory
  !insertmacro StylePage $mui.DirectoryPage 0
FunctionEnd

Function LeaveDirectory
  GetDlgItem $0 $mui.DirectoryPage 3101
  SendMessage $0 ${BM_GETCHECK} 0 0 $MenuLink
  GetDlgItem $0 $mui.DirectoryPage 3102
  SendMessage $0 ${BM_GETCHECK} 0 0 $DesktopLink
FunctionEnd

; FileOpen in append mode checks access without truncating an existing file.
Function ProbeEditor
  ClearErrors
  IfFileExists "$INSTDIR\clipforge.exe" 0 ready
  FileOpen $9 "$INSTDIR\clipforge.exe" a
  IfErrors busy
  FileClose $9
  ready:
  ClearErrors
  Return
  busy:
  SetErrors
FunctionEnd

Function ShowUpgrade
  Call ProbeEditor
  IfErrors +2
  Abort
  nsDialogs::Create 1018
  Pop $BusyPage
  ${NSD_CreateButton} 0 0 100% 20u "$(CloseClipForge)"
  Pop $CloseButton
  ${NSD_OnClick} $CloseButton CloseAndContinue
  !insertmacro StylePage $BusyPage 1
  GetDlgItem $StatusLabel $BusyPage 3204
  nsDialogs::Show
  ${NSD_KillTimer} PollEditor
FunctionEnd

Function CloseAndContinue
  Pop $0
  StrCpy $6 $INSTDIR
  ClipWizard::CloseEditor /NOUNLOAD
  EnableWindow $CloseButton 0
  ${NSD_SetText} $StatusLabel "$(Waiting)"
  StrCpy $Attempts 50
  ${NSD_CreateTimer} PollEditor 150
FunctionEnd

Function PollEditor
  Call ProbeEditor
  IfErrors waitMore
  ${NSD_KillTimer} PollEditor
  System::Call 'user32::PostMessageW(p $HWNDPARENT, i 0x111, p 1, p 0)'
  Return
  waitMore:
  IntOp $Attempts $Attempts - 1
  IntCmp $Attempts 0 timeout
  Return
  timeout:
  ${NSD_KillTimer} PollEditor
  EnableWindow $CloseButton 1
  ${NSD_SetText} $StatusLabel "$(StillBusy)"
FunctionEnd

Function LeaveUpgrade
  Call ProbeEditor
  IfErrors 0 ready
  ${NSD_SetText} $StatusLabel "$(StillBusy)"
  Abort
  ready:
FunctionEnd

; Recheck before extraction, including silent installs and late launches.
Function CheckClipForgeWritable
  check:
  Call ProbeEditor
  IfErrors 0 ready
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(StillBusy)" /SD IDCANCEL IDRETRY check
  SetErrorLevel 1
  Quit
  ready:
FunctionEnd

Function ShowProgress
  SetAutoClose true
  !insertmacro StylePage $mui.InstFilesPage 2
FunctionEnd

Function .onInstFailed
  ShowWindow $mui.Button.Cancel ${SW_SHOW}
  EnableWindow $mui.Button.Cancel 1
FunctionEnd

Function ShowFinish
  nsDialogs::Create 1018
  Pop $FinishPage
  ${NSD_CreateButton} 0 0 100% 20u "$(FinishOnly)"
  Pop $FinishButton
  ${NSD_OnClick} $FinishButton FinishOnly
  ${NSD_CreateButton} 0 0 100% 20u "$(LaunchApp)"
  Pop $LaunchButton
  ${NSD_OnClick} $LaunchButton LaunchApp
  StrCpy $8 $FinishButton
  StrCpy $9 $LaunchButton
  !insertmacro StylePage $FinishPage 3
  nsDialogs::Show
FunctionEnd

Function LaunchApp
  Pop $0
  EnableWindow $LaunchButton 0
  ClearErrors
  Exec '"$INSTDIR\clipforge.exe"'
  IfErrors failed
  System::Call 'user32::PostMessageW(p $HWNDPARENT, i 0x111, p 1, p 0)'
  Return
  failed:
  EnableWindow $LaunchButton 1
  MessageBox MB_ICONEXCLAMATION|MB_OK "$(LaunchError)"
FunctionEnd

Function FinishOnly
  Pop $0
  System::Call 'user32::PostMessageW(p $HWNDPARENT, i 0x111, p 1, p 0)'
FunctionEnd

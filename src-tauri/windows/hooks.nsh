; ---------------------------------------------------------------------------
; 安装 / 卸载钩子：覆盖安装前先结束正在运行的旧版进程。
; 后台服务 wx.exe 是常驻的，不结束的话安装时会报
; "Error opening file for writing: ...\AppData\Local\wxbot\wx.exe"。
; ---------------------------------------------------------------------------
!macro NSIS_HOOK_PREINSTALL
  DetailPrint "正在关闭正在运行的 wxbot / wx 后台服务..."
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM wx.exe'
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM wxbot.exe'
  Sleep 800
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM wx.exe'
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM wxbot.exe'
  Sleep 800
!macroend

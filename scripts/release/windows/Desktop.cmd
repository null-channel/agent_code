@echo off
"%SystemRoot%\System32\wsl.exe" --cd ~ --exec /usr/bin/agentcode-desktop
if errorlevel 1 (
  echo Could not start agentcode. Run Install.cmd first and see INSTALL.md.
  pause
  exit /b 1
)

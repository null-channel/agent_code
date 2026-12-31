@echo off
setlocal
set "WSL=%SystemRoot%\System32\wsl.exe"
echo Installing agentcode in your default WSL distribution.
"%WSL%" --exec /bin/sh -c "command -v apt-get && test -d /mnt/wslg && test $(uname -m) = x86_64"
if errorlevel 1 (
  echo This package needs x64 Ubuntu 24.04 or newer in WSL 2 with Linux GUI support.
  echo See INSTALL.md for first-time setup and how to select your default distribution.
  pause
  exit /b 1
)
"%WSL%" --cd "%~dp0." --exec sudo apt-get install ./agentcode.deb
if errorlevel 1 (
  echo Installation failed. Check the apt output above and see INSTALL.md.
  pause
  exit /b 1
)
echo Installed. Open agentcode from Start or run Desktop.cmd.
pause

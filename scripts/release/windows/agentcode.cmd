@echo off
"%SystemRoot%\System32\wsl.exe" --exec /usr/bin/agentcode %*
exit /b %errorlevel%

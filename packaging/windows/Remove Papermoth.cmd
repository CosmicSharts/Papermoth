@echo off
setlocal
set "to=%LOCALAPPDATA%\Programs\Papermoth"
"%to%\papermoth.exe" --unregister
del "%APPDATA%\Microsoft\Windows\Start Menu\Programs\Papermoth.lnk" 2>nul
del "%to%\papermoth.exe" "%to%\papermoth-cli.exe" 2>nul
echo Papermoth was removed. Your settings are still in %APPDATA%\Papermoth.
pause

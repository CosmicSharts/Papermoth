@echo off
rem Puts Papermoth into your own user folder. Needs no administrator.
setlocal
set "to=%LOCALAPPDATA%\Programs\Papermoth"
mkdir "%to%" 2>nul
copy /y "%~dp0papermoth.exe" "%to%\" >nul || goto bad
copy /y "%~dp0papermoth-cli.exe" "%to%\" >nul
copy /y "%~dp0Remove Papermoth.cmd" "%to%\" >nul
powershell -NoProfile -ExecutionPolicy Bypass -Command "$s=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Programs')+'\Papermoth.lnk'); $s.TargetPath=$env:LOCALAPPDATA+'\Programs\Papermoth\papermoth.exe'; $s.Save()"
"%to%\papermoth.exe" --register
echo Papermoth is in the Start menu now.
pause
exit /b
:bad
echo Papermoth could not be copied. Is it running? Close it and try again.
pause

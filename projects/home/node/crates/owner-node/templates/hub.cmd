@echo off
setlocal
set "VERSION="
if exist "%~dp0current" set /p VERSION=<"%~dp0current"
if not defined VERSION echo hub: nothing is installed here 1>&2 & exit /b 1
"%~dp0versions\%VERSION%\bin\owner-node.exe" --folder "%~dp0." %* && exit /b 0 & if not errorlevel 77 (exit /b 1) else if errorlevel 78 (exit /b 1) else if exist "%~dp0node.json" (exit /b 1) else if exist "%~dp0state" (exit /b 1) else (goto) 2>nul & cd /d "%SystemRoot%" & rmdir /s /q "%~dp0versions" & del /q "%~dp0current" "%~f0" & rmdir "%~dp0." & if exist "%~dp0." (echo hub: delete the folder "%~dp0" by hand 1>&2 & "%ComSpec%" /d /c exit 1) else ("%ComSpec%" /d /c exit 0)

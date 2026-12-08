@echo off
setlocal EnableExtensions EnableDelayedExpansion

rem Build the program and refresh dism-cleaner\dist.
rem Usage: build.cmd [-NoBuild]
rem This wrapper keeps the build entry point in the project root; the actual
rem work is done by tools\release.ps1, which logs to analysis\logs\release-*.log.
rem After a successful build, run pack-installer.cmd to make the setup exe.

set "ROOT=%~dp0"
for %%I in ("%ROOT%") do set "ROOT=%%~fI"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"

if not exist "%ROOT%\analysis\logs" mkdir "%ROOT%\analysis\logs"
for /f "delims=" %%i in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "STAMP=%%i"
if not defined STAMP set "STAMP=fallback"
set "LOG=%ROOT%\analysis\logs\build-%STAMP%.log"
call :log INFO "start: root=%ROOT%"
call :log INFO "log=%LOG%"
call :log INFO "args=%*"

if not exist "%ROOT%\tools\release.ps1" (
    call :log ERROR "missing tools\release.ps1"
    exit /b 1
)
call :log INFO "== call tools\release.ps1 =="
powershell -NoProfile -ExecutionPolicy Bypass -File "%ROOT%\tools\release.ps1" %*
set "RC=%ERRORLEVEL%"
if not "%RC%"=="0" (
    call :log ERROR "release build failed rc=%RC%"
    exit /b %RC%
)
call :log INFO "result: OK; run pack-installer.cmd to build the setup"
endlocal & exit /b 0

:log
set "LEVEL=%~1"
set "MESSAGE=%~2"
set "LINE=[%DATE% %TIME%] %LEVEL% %MESSAGE%"
echo(!LINE!
>>"%LOG%" echo(!LINE!
exit /b 0

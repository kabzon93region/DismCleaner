@echo off
setlocal EnableExtensions EnableDelayedExpansion

rem Run the installer safely when NSIS cannot write to the temporary folder
rem (for example, if the setup file has a low integrity label). The elevated
rem helper copies the setup exe to the local temp folder first, so NSIS can
rem unpack normally.
rem Usage: install.cmd [--dry-run] [--no-pause]

set "ROOT=%~dp0"
for %%I in ("%ROOT%") do set "ROOT=%%~fI"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"

set "DO_PAUSE=1"
set "DRY="
:parse
if "%~1"=="" goto parsed
if /i "%~1"=="--no-pause" (
    set "DO_PAUSE=0"
    shift
    goto parse
)
if /i "%~1"=="--dry-run" (
    set "DRY=1"
    shift
    goto parse
)
echo Usage: install.cmd [--dry-run] [--no-pause]
if "%DO_PAUSE%"=="1" pause
exit /b 2
:parsed

if not exist "%ROOT%\analysis\logs" mkdir "%ROOT%\analysis\logs"
for /f "delims=" %%i in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "STAMP=%%i"
if not defined STAMP set "STAMP=fallback"
set "LOG=%ROOT%\analysis\logs\install-%STAMP%.log"
call :log INFO "start: safe installer launcher"
call :log INFO "log=%LOG%"

if not exist "%ROOT%\install.ps1" (
    call :log ERROR "missing install.ps1"
    goto :fail
)
set "SETUP_FOUND="
for %%S in ("%ROOT%\DismCleaner-*-setup.exe") do if exist "%%~fS" set "SETUP_FOUND=%%~fS"
if not defined SETUP_FOUND (
    call :log ERROR "setup exe not found in %ROOT%"
    goto :fail
)

call :log INFO "requesting administrator rights and copying setup to the local temp folder"
set "HELPER_ARGS=@('-NoProfile','-ExecutionPolicy','Bypass','-File','%ROOT%\install.ps1'"
if defined DRY set "HELPER_ARGS=%HELPER_ARGS%, '-DryRun'"
set "HELPER_ARGS=%HELPER_ARGS%)"
powershell -NoProfile -ExecutionPolicy Bypass -Command "$p = Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden -ArgumentList %HELPER_ARGS% -Wait -PassThru; exit $p.ExitCode"
set "RC=%ERRORLEVEL%"
if not "%RC%"=="0" (
    call :log ERROR "installer launcher failed rc=%RC%"
    goto :fail
)

call :log INFO "result: OK"
if "%DO_PAUSE%"=="1" pause
endlocal & exit /b 0

:fail
if "%DO_PAUSE%"=="1" pause
endlocal & exit /b 1

:log
set "LEVEL=%~1"
set "MESSAGE=%~2"
set "LINE=[%DATE% %TIME%] %LEVEL% %MESSAGE%"
echo(!LINE!
>>"%LOG%" echo(!LINE!
exit /b 0

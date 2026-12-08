@echo off
setlocal EnableExtensions EnableDelayedExpansion

rem One-click installer build: build the program, pack the setup and verify it.
rem Usage: make-installer.cmd [--no-build] [--no-pause]
rem Double-click this file to get DismCleaner-<version>-setup.exe in the project root.

set "ROOT=%~dp0"
for %%I in ("%ROOT%") do set "ROOT=%%~fI"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"

set "DO_BUILD=1"
set "DO_PAUSE=1"
set "NO_ARGS=0"
if "%~1"=="" set "NO_ARGS=1"

:parse
if "%~1"=="" goto parsed
if /i "%~1"=="--no-build" (
    set "DO_BUILD=0"
    shift
    goto parse
)
if /i "%~1"=="--no-pause" (
    set "DO_PAUSE=0"
    shift
    goto parse
)
echo Usage: make-installer.cmd [--no-build] [--no-pause]
if "%DO_PAUSE%"=="1" pause
exit /b 2

:parsed

if not exist "%ROOT%\analysis\logs" mkdir "%ROOT%\analysis\logs"
for /f "delims=" %%i in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "STAMP=%%i"
if not defined STAMP set "STAMP=fallback"
set "LOG=%ROOT%\analysis\logs\make-installer-%STAMP%.log"
call :log INFO "start: one-click installer build"
call :log INFO "log=%LOG%"

if "%NO_ARGS%"=="1" (
    net session >nul 2>&1
    if errorlevel 1 (
        call :log INFO "not elevated; asking for administrator rights"
        powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath '%ROOT%\make-installer.cmd' -Verb RunAs" >nul 2>&1
        exit /b 0
    )
)

if not exist "%ROOT%\build.cmd" (
    call :log ERROR "missing build.cmd"
    goto :fail
)
if not exist "%ROOT%\pack-installer.cmd" (
    call :log ERROR "missing pack-installer.cmd"
    goto :fail
)

call :log INFO "== STEP 1/2: build the program =="
if "%DO_BUILD%"=="1" (
    call "%ROOT%\build.cmd"
    set "RC=!ERRORLEVEL!"
    if not "!RC!"=="0" (
        call :log ERROR "build.cmd failed rc=!RC!"
        goto :fail
    )
) else (
    call :log INFO "build skipped (--no-build)"
)

call :log INFO "== STEP 2/2: pack and verify the setup =="
call "%ROOT%\pack-installer.cmd"
set "RC=%ERRORLEVEL%"
if not "%RC%"=="0" (
    call :log ERROR "pack-installer.cmd failed rc=%RC%"
    goto :fail
)

set "VERSION="
for /f "tokens=3" %%v in ('findstr /b /c:"version = " "%ROOT%\dism-cleaner\Cargo.toml"') do (
    if not defined VERSION set "VERSION=%%~v"
)
if not defined VERSION set "VERSION=unknown"
call :log INFO "result: OK setup=%ROOT%\DismCleaner-%VERSION%-setup.exe log=%LOG%"
echo.
echo Done: %ROOT%\DismCleaner-%VERSION%-setup.exe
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

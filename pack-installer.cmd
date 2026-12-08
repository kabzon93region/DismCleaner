@echo off
setlocal EnableExtensions EnableDelayedExpansion

rem Pack Dism+++ into the NSIS setup from dism-cleaner\dist.
rem Usage: pack-installer.cmd [--no-test] [--nsis NSIS_FOLDER]
rem The dry-run check runs automatically; --no-test skips it.
rem The script is ASCII-only and logs to analysis\logs\pack-installer-*.log.

set "ROOT=%~dp0"
for %%I in ("%ROOT%") do set "ROOT=%%~fI"
if "%ROOT:~-1%"=="\" set "ROOT=%ROOT:~0,-1%"

set "DO_TEST=1"
set "NSIS_DIR_ARG="
set "TEST_DEFINE="

:parse
if "%~1"=="" goto parsed
if /i "%~1"=="--no-test" (
    set "DO_TEST=0"
    shift
    goto parse
)
if /i "%~1"=="--test" (
    set "DO_TEST=1"
    shift
    goto parse
)
if /i "%~1"=="--nsis" (
    if "%~2"=="" goto usage
    set "NSIS_DIR_ARG=%~2"
    shift
    shift
    goto parse
)
goto usage

:usage
echo Usage: pack-installer.cmd [--no-test] [--nsis NSIS_FOLDER]
exit /b 2

:parsed
if not exist "%ROOT%\analysis\logs" mkdir "%ROOT%\analysis\logs"
for /f "delims=" %%i in ('powershell -NoProfile -Command "Get-Date -Format yyyyMMdd-HHmmss"') do set "STAMP=%%i"
if not defined STAMP set "STAMP=fallback"
set "LOG=%ROOT%\analysis\logs\pack-installer-%STAMP%.log"
call :log INFO "start: root=%ROOT%"
call :log INFO "log=%LOG%"
call :log INFO "options: test=%DO_TEST% nsis=%NSIS_DIR_ARG%"

set "DIST=%ROOT%\dism-cleaner\dist"
set "ICON=%ROOT%\dism-cleaner\assets\appicon.ico"
set "LICENSEFILE=%ROOT%\LICENSE"
set "NSI=%ROOT%\tools\installer\DismCleaner.nsi"
set "BUILD=%ROOT%\analysis\installer"

call :log INFO "== STAGE 1/6: input checks =="
call :require_file "%ROOT%\dism-cleaner\Cargo.toml"
if errorlevel 1 exit /b 1
call :require_file "%NSI%"
if errorlevel 1 exit /b 1
call :require_file "%ICON%"
if errorlevel 1 exit /b 1
call :require_file "%LICENSEFILE%"
if errorlevel 1 exit /b 1
call :require_file "%DIST%\dism-cleaner.exe"
if errorlevel 1 exit /b 1
call :require_file "%DIST%\dism-installer.exe"
if errorlevel 1 exit /b 1

set "VERSION="
for /f "tokens=3" %%v in ('findstr /b /c:"version = " "%ROOT%\dism-cleaner\Cargo.toml"') do (
    if not defined VERSION set "VERSION=%%~v"
)
if not defined VERSION (
    call :log ERROR "cannot read version from dism-cleaner\Cargo.toml"
    exit /b 1
)
call :log INFO "version=%VERSION%"

if not exist "%BUILD%" mkdir "%BUILD%"
set "OUTFILE=%ROOT%\DismCleaner-%VERSION%-setup.exe"

call :log INFO "== STAGE 2/6: stage payload =="
set "STAGE=%BUILD%\stage"
if exist "%STAGE%" rmdir /s /q "%STAGE%"
mkdir "%STAGE%"
robocopy "%DIST%" "%STAGE%" /E /XD "%DIST%\logs" "%DIST%\cache" /XF "RELEASE-NOTES.txt" /NFL /NDL /NJH /NJS /NP >nul
set "RRC=%ERRORLEVEL%"
if %RRC% GEQ 8 (
    call :log ERROR "robocopy failed rc=%RRC%"
    exit /b 1
)
set "DIST=%STAGE%"
call :require_file "%DIST%\dism-cleaner.exe"
if errorlevel 1 exit /b 1
call :require_file "%DIST%\dism-installer.exe"
if errorlevel 1 exit /b 1
call :require_file "%DIST%\SHA256SUMS.txt"
if errorlevel 1 exit /b 1
call :log INFO "staged payload: %DIST%"

call :log INFO "== STAGE 3/6: locate NSIS =="
call :find_nsis
if errorlevel 1 exit /b 1

call :log INFO "== STAGE 4/6: compile setup =="
call :compile "%OUTFILE%"
if errorlevel 1 (
    call :log ERROR "setup build failed"
    exit /b 1
)

call :log INFO "== STAGE 5/6: checksum and summary =="
call :log INFO "setting the setup file integrity label to Medium"
icacls "%OUTFILE%" /setintegritylevel Medium >nul 2>&1
if errorlevel 1 (
    call :log WARN "cannot set the integrity label; run install.cmd if direct setup fails from this drive"
) else (
    call :log INFO "integrity label: Medium"
)
set "SHA="
for /f "usebackq delims=" %%h in (`powershell -NoProfile -Command "(Get-FileHash -LiteralPath '%OUTFILE%' -Algorithm SHA256).Hash"`) do set "SHA=%%h"
for %%A in ("%OUTFILE%") do set "SIZE=%%~zA"
set /a SIZE_MB=%SIZE%/1048576
if not defined SHA (
    call :log ERROR "cannot compute sha256 for %OUTFILE%"
    exit /b 1
)
>"%OUTFILE%.sha256" echo %SHA%  DismCleaner-%VERSION%-setup.exe
call :log INFO "setup=%OUTFILE%"
call :log INFO "size=%SIZE% bytes (~%SIZE_MB% MiB) sha256=%SHA%"
call :log INFO "checksum file=%OUTFILE%.sha256"

if "%DO_TEST%"=="1" (
    call :run_test
    if errorlevel 1 (
        call :log ERROR "test failed; see %LOG%"
        exit /b 1
    )
) else (
    call :log INFO "test skipped (--no-test)"
)

call :log INFO "result: OK setup=%OUTFILE% log=%LOG%"
endlocal & exit /b 0

:require_file
if not exist "%~1" (
    call :log ERROR "missing required file: %~1"
    exit /b 1
)
call :log INFO "ok: %~1"
exit /b 0

:find_nsis
set "MAKENSIS="
if defined NSIS_DIR_ARG (
    if exist "%NSIS_DIR_ARG%\makensis.exe" set "MAKENSIS=%NSIS_DIR_ARG%\makensis.exe"
    if exist "%NSIS_DIR_ARG%\Bin\makensis.exe" set "MAKENSIS=%NSIS_DIR_ARG%\Bin\makensis.exe"
)
if not defined MAKENSIS if exist "%ROOT%\analysis\tools\nsis\Bin\makensis.exe" set "MAKENSIS=%ROOT%\analysis\tools\nsis\Bin\makensis.exe"
if not defined MAKENSIS if exist "%ProgramFiles%\NSIS\makensis.exe" set "MAKENSIS=%ProgramFiles%\NSIS\makensis.exe"
if not defined MAKENSIS if exist "%ProgramW6432%\NSIS\makensis.exe" set "MAKENSIS=%ProgramW6432%\NSIS\makensis.exe"
if not defined MAKENSIS if exist "%ROOT%\analysis\nsis-pkg\extract\Bin\makensis.exe" set "MAKENSIS=%ROOT%\analysis\nsis-pkg\extract\Bin\makensis.exe"
if not defined MAKENSIS (
    call :log ERROR "makensis.exe not found; pass --nsis NSIS_FOLDER or unpack NSIS into analysis\tools\nsis"
    exit /b 1
)
if not defined NSISDIR if exist "%ROOT%\analysis\tools\nsis\Bin\makensis.exe" set "NSISDIR=%ROOT%\analysis\tools\nsis"
call :log INFO "makensis=%MAKENSIS%"
if defined NSISDIR call :log INFO "NSISDIR=%NSISDIR%"
exit /b 0

:compile
set "TARGET=%~1"
call :log INFO "compiling %TARGET%"
if exist "%TARGET%" (
    del /f /q "%TARGET%" >nul 2>&1
    if exist "%TARGET%" (
        call :log ERROR "cannot replace the existing setup file: %TARGET%"
        exit /b 1
    )
)
"%MAKENSIS%" /V4 /INPUTCHARSET UTF8 %TEST_DEFINE% "/DVERSION=%VERSION%" "/DDIST=%DIST%" "/DOUTFILE=%TARGET%" "/DICON=%ICON%" "/DLICENSEFILE=%LICENSEFILE%" "%NSI%"
set "RC=%ERRORLEVEL%"
if not "%RC%"=="0" (
    call :log ERROR "makensis failed rc=%RC%"
    exit /b %RC%
)
if not exist "%TARGET%" (
    call :log ERROR "makensis wrote no output: %TARGET%"
    exit /b 1
)
call :log INFO "compiled: %TARGET%"
exit /b 0

:run_test
call :log INFO "== STAGE 6/6: silent dry-run test =="
set "TESTEXE=%BUILD%\DismCleaner-%VERSION%-setup-test.exe"
set "TESTFAIL="
set "TEST_DEFINE=/DTEST"
call :compile "%TESTEXE%"
if errorlevel 1 exit /b 1
set "TEST_DEFINE="

set "TESTTARGET=%TEMP%\DismCleaner-setup-dryrun"
set "TESTOWNED=1"
rem If the program is already installed, the installer refuses a different
rem folder on purpose. Point the dry-run at the existing folder instead: it
rem only builds a plan, changes nothing, and the test exercises the real path.
set "INSTALLED_DIR="
for /f "tokens=2,*" %%a in ('reg query "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\DismCleaner" /v InstallLocation 2^>nul ^| findstr /i "InstallLocation"') do set "INSTALLED_DIR=%%b"
if defined INSTALLED_DIR if exist "%INSTALLED_DIR%" (
    set "TESTTARGET=%INSTALLED_DIR%"
    set "TESTOWNED=0"
    call :log INFO "test target: existing install %INSTALLED_DIR% (left untouched)"
)
set "TESTLOCAL=%TEMP%\DismCleaner-%VERSION%-setup-test.exe"
set "TESTLOG=%TEMP%\dism-setup-test.log"
if "%TESTOWNED%"=="1" if exist "%TESTTARGET%" rmdir /s /q "%TESTTARGET%"
if exist "%TESTLOG%" del /q "%TESTLOG%"
copy /y "%TESTEXE%" "%TESTLOCAL%" >nul
if errorlevel 1 (
    call :log ERROR "cannot copy test setup to %TESTLOCAL%"
    set "TESTFAIL=1"
    goto :test_cleanup
)
call :log INFO "launching: %TESTLOCAL% /S /D=%TESTTARGET%"
"%TESTLOCAL%" /S /D=%TESTTARGET%
set "TRC=%ERRORLEVEL%"
call :log INFO "test setup exit=%TRC%"
if not "%TRC%"=="0" set "TESTFAIL=1"
if not exist "%TESTLOG%" (
    call :log ERROR "dry-run log was not written: %TESTLOG%"
    set "TESTFAIL=1"
) else (
    call :log INFO "dry-run log follows:"
    type "%TESTLOG%"
    type "%TESTLOG%" >> "%LOG%"
)
if "%TESTOWNED%"=="1" if exist "%TESTTARGET%" (
    call :log ERROR "dry-run created the target folder: %TESTTARGET%"
    set "TESTFAIL=1"
)
if not defined TESTFAIL call :log INFO "dry-run ok: payload starts and the plan is valid"

:test_cleanup
if exist "%TESTLOCAL%" del /q "%TESTLOCAL%"
if "%TESTOWNED%"=="1" if exist "%TESTTARGET%" rmdir /s /q "%TESTTARGET%"
if defined TESTFAIL (
    call :log ERROR "test artifacts kept for inspection: %TESTEXE%"
    exit /b 1
)
if exist "%TESTEXE%" del /q "%TESTEXE%"
exit /b 0

:log
set "LEVEL=%~1"
set "MESSAGE=%~2"
set "LINE=[%DATE% %TIME%] %LEVEL% %MESSAGE%"
echo(!LINE!
>>"%LOG%" echo(!LINE!
exit /b 0

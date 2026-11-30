@echo off
rem ---------------------------------------------------------------
rem  Dism+++ launcher for "Program Files".
rem
rem  Same as "Run.cmd", but installs the program into
rem  "%ProgramFiles%\DismCleaner" instead of C:\DismCleaner.
rem  Both folders are protected the same way; choose the one you
rem  prefer. Only one install at a time: the installer refuses a
rem  second folder while the record of the first one exists.
rem ---------------------------------------------------------------
setlocal
set "SRC=%~dp0"
set "TARGET=%ProgramFiles%\DismCleaner"

net session >nul 2>&1
if errorlevel 1 (
  echo Asking for administrator rights...
  powershell -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath '%~f0' -Verb RunAs" >nul 2>&1
  exit /b 0
)

if not exist "%SRC%dism-installer.exe" goto no_installer

"%SRC%dism-installer.exe" install --dir "%TARGET%"
if errorlevel 1 goto failed

start "" "%TARGET%\dism-cleaner.exe"
exit /b 0

:no_installer
echo Cannot find dism-installer.exe next to this file.
echo Copy the whole program folder, not just this file.
pause
exit /b 1

:failed
echo Installation failed: read the message above.
echo The program was not started.
pause
exit /b 1

@echo off
rem ---------------------------------------------------------------
rem  Dism+++ launcher: installs the program and starts it.
rem
rem  The actual work is done by dism-installer.exe, which sits next
rem  to this file. It creates the folder only administrators can
rem  change, gives ordinary users read and run rights, copies the
rem  program and writes the entry in "Programs and features".
rem
rem  Default folder: C:\DismCleaner.
rem  The other variant is "Program Files\DismCleaner"; it is installed
rem  by the file "Install to Program Files.cmd" next to this one.
rem ---------------------------------------------------------------
setlocal
set "SRC=%~dp0"
set "TARGET=%SystemDrive%\DismCleaner"

rem Already an administrator? If not, ask Windows to restart us elevated.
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

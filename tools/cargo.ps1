# Build helper for dism-cleaner.
#
# Windows has no MSVC environment by default, so `cargo` cannot find link.exe.
# This wrapper imports the vcvars64 environment once, points TEMP at a local
# folder (R:\Temp breaks DISM-based tests), and logs the whole run to a file.
#
# Usage:
#   powershell -File tools\cargo.ps1 test --release --workspace
#   powershell -File tools\cargo.ps1 build --release --workspace
#
# Every run writes analysis\logs\cargo-<stamp>.log and prints the log path.

param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$CargoArgs
)

$ErrorActionPreference = 'Continue'
$project = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$logDir = Join-Path $project 'analysis\logs'
# The Cargo workspace lives in dism-cleaner; the repository root is one above.
$root = if (Test-Path (Join-Path $project 'dism-cleaner\Cargo.toml')) { Join-Path $project 'dism-cleaner' } else { $project }
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$log = Join-Path $logDir "cargo-$stamp.log"

if (-not $CargoArgs -or $CargoArgs.Count -eq 0) { $CargoArgs = @('build', '--release', '--workspace') }

$mode = 'INFO'
Write-Host "== START cargo $($CargoArgs -join ' ') =="
Write-Host "   project : $root"
Write-Host "   log     : $log"

# TEMP on a local drive: DISM and the servicing stack refuse a machine without
# a usable local scratch folder, and R:\Temp made the app fail on this box.
$env:TEMP = 'C:\Temp\rea-tmp'
$env:TMP = $env:TEMP
New-Item -ItemType Directory -Force -Path $env:TEMP | Out-Null
$env:CARGO_TERM_COLOR = 'never'

# Import the MSVC environment (PATH, LIB, INCLUDE).
$vcvars = @(
    'C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat',
    'C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat'
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if ($vcvars) {
    Write-Host "   vcvars  : $vcvars"
    $envLines = cmd /c "call `"$vcvars`" >nul 2>&1 && set"
    foreach ($line in $envLines) {
        $i = $line.IndexOf('=')
        if ($i -lt 1) { continue }
        $name = $line.Substring(0, $i)
        $value = $line.Substring($i + 1)
        if ($name -ieq 'PATH') { $env:PATH = $value } else { Set-Item -Path "env:$name" -Value $value }
    }
} else {
    Write-Warning 'vcvars64.bat not found: linking may fail'
}

Push-Location $root
$started = Get-Date
cmd /c "cargo $($CargoArgs -join ' ') > `"$log`" 2>&1"
$code = $LASTEXITCODE
$ready = (Get-Date) - $started
Pop-Location

Write-Host ''
Get-Content $log -ErrorAction SilentlyContinue | Select-Object -Last 25
Write-Host ''
if ($code -eq 0) { $mode = 'OK' } else { $mode = 'FAIL' }
Write-Host "== END $mode exit=$code elapsed=$([int]$ready.TotalSeconds)s log=$log =="
exit $code

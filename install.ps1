param(
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
$project = $PSScriptRoot
$logDir = Join-Path $project 'analysis\logs'
if (-not (Test-Path $logDir)) { New-Item -ItemType Directory -Path $logDir | Out-Null }
$log = Join-Path $logDir ('install-launcher-{0}.log' -f (Get-Date -Format 'yyyyMMdd-HHmmss'))
function Log([string]$level, [string]$message) {
    $line = '[{0}] {1,-5} {2}' -f (Get-Date -Format 'HH:mm:ss'), $level, $message
    Write-Host $line
    Add-Content -LiteralPath $log -Value $line -Encoding UTF8
}
Log INFO ('start: install launcher; elevated=' + [Security.Principal.WindowsIdentity]::GetCurrent().Name)
Log INFO ('log=' + $log)

$setup = Get-ChildItem -LiteralPath $project -Filter 'DismCleaner-*-setup.exe' -File |
    Sort-Object Name -Descending | Select-Object -First 1
if (-not $setup) {
    Log ERROR ('setup exe not found in ' + $project)
    exit 2
}
Log INFO ('source setup=' + $setup.FullName + ' size=' + $setup.Length)

$tempDir = [IO.Path]::GetTempPath()
$localSetup = Join-Path $tempDir ('DismCleaner-setup-{0}.exe' -f [guid]::NewGuid().ToString('N'))
Copy-Item -LiteralPath $setup.FullName -Destination $localSetup -Force
Log INFO ('copied to local disk: ' + $localSetup)

$arguments = @()
if ($DryRun) {
    $target = Join-Path $tempDir ('DismCleaner-setup-dryrun-{0}' -f [guid]::NewGuid().ToString('N'))
    $arguments = @('/S', '/DRYRUN', ('/D=' + $target))
    Log INFO ('dry-run target: ' + $target)
}

$process = Start-Process -FilePath $localSetup -ArgumentList $arguments -Wait -PassThru
Log INFO ('setup exit=' + $process.ExitCode)

if ($DryRun) {
    if (Test-Path -LiteralPath $target) {
        Log ERROR ('dry-run created the target folder: ' + $target)
        $code = 1
    } else {
        Log INFO 'dry-run did not create the target folder'
        $code = $process.ExitCode
    }
    $key = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\DismCleaner'
    if (Test-Path $key) {
        Log ERROR 'dry-run created the uninstall key'
        $code = 1
    } else {
        Log INFO 'dry-run did not create the uninstall key'
    }
} else {
    $code = $process.ExitCode
}

Remove-Item -LiteralPath $localSetup -Force -ErrorAction SilentlyContinue
Log INFO ('result: exit=' + $code)
exit $code

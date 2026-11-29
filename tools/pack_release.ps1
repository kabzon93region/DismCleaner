# Packs the ready release folder into the zip attached to a GitHub release.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\pack_release.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\pack_release.ps1 -Version 1.1.0
#
# Reads dism-cleaner\dist (built by tools\release.ps1), writes
# analysis\artifacts\DismCleaner-<version>-win-x64.zip and a side .sha256 file.
# It never deletes or publishes anything itself.
#
# This file stays ASCII: PowerShell 5.1 reads scripts as ANSI.

[CmdletBinding()]
param(
    [string]$Version = '',
    [string]$Dist = '',
    [string]$OutDir = ''
)

$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$logDir = Join-Path $project 'analysis\logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$log = Join-Path $logDir "pack-release-$stamp.log"
$started = Get-Date

function Log([string]$level, [string]$message) {
    $line = '{0} {1} {2}' -f (Get-Date).ToString('HH:mm:ss'), $level, $message
    Write-Host $line
    Add-Content -Path $log -Value $line -Encoding UTF8
}

if (-not $Dist) { $Dist = Join-Path $project 'dism-cleaner\dist' }
if (-not $OutDir) { $OutDir = Join-Path $project 'analysis\artifacts' }
if (-not $Version) {
    $manifest = Join-Path $project 'dism-cleaner\Cargo.toml'
    $match = Select-String -Path $manifest -Pattern '^version = "([^"]+)"$' | Select-Object -First 1
    if (-not $match) { Log 'ERROR' "cannot read the workspace version from $manifest"; exit 2 }
    $Version = $match.Matches[0].Groups[1].Value
}

Log 'INFO' "==== START release packaging ===="
Log 'INFO' "project : $project"
Log 'INFO' "dist    : $Dist"
Log 'INFO' "version : $Version"
Log 'INFO' "log     : $log"

Log 'INFO' '== STAGE 1/3: check the release folder =='
if (-not (Test-Path -LiteralPath $Dist)) { Log 'ERROR' "release folder is missing: $Dist"; exit 2 }
foreach ($required in @('dism-cleaner.exe', 'dism-scan.exe', 'dism-installer.exe', 'SHA256SUMS.txt', 'RELEASE-NOTES.txt', 'locales\ru.txt', 'locales\en.txt', 'Config\Languages\ru.xml', 'Config\Languages\en.xml')) {
    $path = Join-Path $Dist $required
    if (-not (Test-Path -LiteralPath $path)) { Log 'ERROR' "required file is missing: $path"; exit 2 }
}
$files = @(Get-ChildItem -Path $Dist -Recurse -File | Where-Object {
    $_.FullName -notmatch '\\logs\\' -and $_.FullName -notmatch '\\cache\\'
})
$bytes = ($files | Measure-Object -Property Length -Sum).Sum
Log 'INFO' "files   : $($files.Count)"
Log 'INFO' "size    : $([math]::Round($bytes / 1MB, 2)) MiB"

Log 'INFO' '== STAGE 2/3: build the zip =='
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$zip = Join-Path $OutDir "DismCleaner-$Version-win-x64.zip"
if (Test-Path -LiteralPath $zip) {
    Remove-Item -LiteralPath $zip -Force
    Log 'INFO' "removed the previous archive: $zip"
}
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [System.IO.Compression.ZipFile]::Open($zip, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    $entries = @{}
    foreach ($file in ($files | Sort-Object FullName)) {
        $relative = $file.FullName.Substring($Dist.Length + 1).Replace('\', '/')
        $entry = [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName, $relative, [System.IO.Compression.CompressionLevel]::Optimal)
        $entries[$relative] = $entry.Length
    }
} finally {
    $archive.Dispose()
}
$zipItem = Get-Item -LiteralPath $zip
Log 'INFO' "archive : $zip"
Log 'INFO' "zip size: $([math]::Round($zipItem.Length / 1MB, 2)) MiB"

Log 'INFO' '== STAGE 3/3: verify the zip and write the checksum =='
$archive = [System.IO.Compression.ZipFile]::OpenRead($zip)
try {
    $names = @($archive.Entries | ForEach-Object { $_.FullName })
} finally {
    $archive.Dispose()
}
$problems = 0
foreach ($relative in $entries.Keys) {
    if ($names -notcontains $relative) { Log 'ERROR' "missing in the archive: $relative"; $problems++ }
}
if ($names.Count -ne $entries.Count) { Log 'ERROR' "entry count differs: zip $($names.Count), expected $($entries.Count)"; $problems++ }
$zipHash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
$shaFile = "$zip.sha256"
[System.IO.File]::WriteAllText($shaFile, "$zipHash  $($zipItem.Name)`n", (New-Object System.Text.UTF8Encoding($false)))
Log 'INFO' "entries : $($names.Count)"
Log 'INFO' "sha256  : $zipHash"
Log 'INFO' "sha file: $shaFile"
$elapsed = [math]::Round(((Get-Date) - $started).TotalSeconds, 1)
$logHash = (Get-FileHash -LiteralPath $log -Algorithm SHA256).Hash
if ($problems -eq 0) {
    Log 'INFO' "==== END OK elapsed=${elapsed}s log_sha256=$logHash ===="
} else {
    Log 'ERROR' "==== END PROBLEMS: $problems, elapsed=${elapsed}s log=$log ===="
    exit 1
}

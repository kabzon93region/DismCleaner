# Builds the release folder and its checksum file.
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\release.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\release.ps1 -NoBuild
#
# What it does:
#   1. builds the release binaries with tools\cargo.ps1 (unless -NoBuild);
#   2. copies them into dism-cleaner\dist;
#   3. writes dism-cleaner\dist\SHA256SUMS.txt for every file that is shipped
#      (cache, logs and the checksum file itself are not shipped);
#   4. writes dism-cleaner\dist\RELEASE-NOTES.txt from
#      tools\release-notes-template.txt, with version, commit and date filled in.
#
# This script stays ASCII: all Russian text lives in the template and in the
# program. It logs to analysis\logs\release-<stamp>.log and prints the same lines.
#
# The checksum file is integrity, not a signature: it catches a damaged or swapped
# file, but only Windows can tell who built the binary (code signing).

param(
    [switch]$NoBuild
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$dist = Join-Path $repo 'dism-cleaner\dist'
$target = Join-Path $repo 'dism-cleaner\target\release'
$template = Join-Path $PSScriptRoot 'release-notes-template.txt'
$logDir = Join-Path $repo 'analysis\logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$log = Join-Path $logDir ("release-{0}.log" -f (Get-Date -Format 'yyyyMMdd-HHmmss'))
$started = Get-Date

function Log([string]$Level, [string]$Message) {
    $line = "[{0}] {1} {2}" -f (Get-Date -Format 'HH:mm:ss'), $Level, $Message
    Write-Host $line
    Add-Content -Path $log -Value $line -Encoding UTF8
}

function Fail([string]$Message, [int]$Code) {
    Log 'ERROR' $Message
    exit $Code
}

Log 'INFO' '==== START release ===='
Log 'INFO' "repo : $repo"
Log 'INFO' "dist : $dist"
Log 'INFO' "log  : $log"

if (-not (Test-Path $dist)) {
    Fail "no dist folder: $dist" 2
}

# Stage 1: binaries.
Log 'INFO' '== STAGE 1/4: build =='
if ($NoBuild) {
    Log 'INFO' 'build skipped (-NoBuild)'
} else {
    $before = Get-Date
    & (Join-Path $PSScriptRoot 'cargo.ps1') build --release --workspace *> $null
    if ($LASTEXITCODE -ne 0) {
        Fail ("cargo build failed with code {0}; see analysis\logs\cargo-*.log" -f $LASTEXITCODE) 3
    }
    $elapsed = [int]((Get-Date) - $before).TotalSeconds
    Log 'INFO' ("build ok, {0}s" -f $elapsed)
}

$binaries = @('dism-cleaner.exe', 'dism-scan.exe', 'dism-installer.exe')
$copied = 0
foreach ($name in $binaries) {
    $from = Join-Path $target $name
    if (-not (Test-Path $from)) {
        Fail "built binary missing: $from" 4
    }
    Copy-Item -LiteralPath $from -Destination (Join-Path $dist $name) -Force
    $copied = $copied + 1
    Log 'INFO' ("copied {0}" -f $name)
}
Log 'INFO' ("binaries copied: {0}/{1}" -f $copied, $binaries.Count)

# Language files travel with the program: the interface reads them at startup.
$localesFrom = Join-Path $repo 'dism-cleaner\assets\locales'
$localesTo = Join-Path $dist 'locales'
if (Test-Path $localesFrom) {
    New-Item -ItemType Directory -Force -Path $localesTo | Out-Null
    $localeFiles = Get-ChildItem -LiteralPath $localesFrom -File -Filter '*.txt'
    foreach ($file in $localeFiles) {
        Copy-Item -LiteralPath $file.FullName -Destination (Join-Path $localesTo $file.Name) -Force
    }
    Log 'INFO' ("locales copied: {0}" -f $localeFiles.Count)
} else {
    Fail "language folder missing: $localesFrom" 6
}

# Rule names and descriptions are data translated by the language XML files.
$langFrom = Join-Path $repo 'dism-cleaner\assets'
$langTo = Join-Path $dist 'Config\Languages'
if ((Test-Path (Join-Path $langFrom 'ru.xml')) -and (Test-Path (Join-Path $langFrom 'en.xml'))) {
    New-Item -ItemType Directory -Force -Path $langTo | Out-Null
    foreach ($name in @('ru.xml', 'en.xml')) {
        Copy-Item -LiteralPath (Join-Path $langFrom $name) -Destination (Join-Path $langTo $name) -Force
    }
    Log 'INFO' 'rule language files copied: ru.xml, en.xml'
} else {
    Fail "rule language files missing in $langFrom" 7
}

# Stage 2: version and commit.
Log 'INFO' '== STAGE 2/4: version =='
$cargoToml = Get-Content -Raw (Join-Path $repo 'dism-cleaner\Cargo.toml')
if ($cargoToml -notmatch 'version\s*=\s*"([^"]+)"') {
    Fail 'cannot read version from dism-cleaner\Cargo.toml' 5
}
$version = $Matches[1]
$commit = ''
if (Get-Command git -ErrorAction SilentlyContinue) {
    $commit = (& git -C $repo rev-parse --short HEAD 2>$null)
    if (-not $commit) { $commit = 'unknown' }
} else {
    $commit = 'unknown'
}
$rustc = ''
try { $rustc = (& rustc --version 2>$null) } catch { $rustc = 'unknown' }
Log 'INFO' ("version {0}; commit {1}" -f $version, $commit)
Log 'INFO' ("toolchain: {0}" -f $rustc)

# Stage 3: checksums.
Log 'INFO' '== STAGE 3/4: checksums =='
$skipDirs = @('cache', 'logs')
$files = New-Object System.Collections.Generic.List[string]
$all = Get-ChildItem -Path $dist -Recurse -File
foreach ($file in $all) {
    $relative = $file.FullName.Substring($dist.Length + 1)
    $parts = $relative -split '\\'
    $skip = $false
    foreach ($dir in $skipDirs) {
        if ($parts.Count -gt 1 -and $parts[0] -ieq $dir) { $skip = $true }
    }
    if ($parts[-1] -ieq 'SHA256SUMS.txt') { $skip = $true }
    if ($parts[-1] -ieq 'RELEASE-NOTES.txt') { $skip = $true }
    if (-not $skip) { $files.Add($relative) }
}
$files.Sort()
$lines = New-Object System.Collections.Generic.List[string]
$lines.Add('# SHA-256 of every shipped file of Dism+++ release ' + $version)
$size = 0
foreach ($relative in $files) {
    $full = Join-Path $dist $relative
    $hash = (Get-FileHash -LiteralPath $full -Algorithm SHA256).Hash.ToLower()
    $size = $size + (Get-Item -LiteralPath $full).Length
    $lines.Add(("{0}  {1}" -f $hash, $relative))
}
$sumsPath = Join-Path $dist 'SHA256SUMS.txt'
$utf8 = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($sumsPath, ($lines -join "`n") + "`n", $utf8)
$sumsHash = (Get-FileHash -LiteralPath $sumsPath -Algorithm SHA256).Hash
Log 'INFO' ("files hashed: {0}; total {1:N1} MiB" -f $files.Count, ($size / 1MB))
Log 'INFO' ("SHA256SUMS.txt sha256: {0}" -f $sumsHash)

# Stage 4: release notes.
Log 'INFO' '== STAGE 4/4: notes =='
if (-not (Test-Path $template)) {
    Log 'WARN' "notes template missing: $template"
} else {
    $text = [System.IO.File]::ReadAllText($template, [System.Text.Encoding]::UTF8)
    $text = $text.Replace('{{VERSION}}', $version)
    $text = $text.Replace('{{COMMIT}}', $commit)
    $text = $text.Replace('{{DATE}}', (Get-Date -Format 'yyyy-MM-dd'))
    $text = $text.Replace('{{RUSTC}}', $rustc)
    $text = $text.Replace('{{FILES}}', [string]$files.Count)
    $text = $text.Replace('{{SUMS_SHA256}}', $sumsHash)
    $notesPath = Join-Path $dist 'RELEASE-NOTES.txt'
    [System.IO.File]::WriteAllText($notesPath, $text, $utf8)
    Log 'INFO' ("notes written: {0}" -f $notesPath)
}

$elapsed = [int]((Get-Date) - $started).TotalSeconds
$logHash = (Get-FileHash -LiteralPath $log -Algorithm SHA256).Hash
Log 'INFO' ("==== END OK elapsed={0}s log_sha256={1} ====" -f $elapsed, $logHash)
exit 0

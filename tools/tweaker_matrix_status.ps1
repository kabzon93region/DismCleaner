# Fill the "Our ID" and "Status" columns of the compatibility matrix.
#
# Reads the settings this program actually implements from
# dism-cleaner\crates\rules\src\tweaks.rs and marks the matching rows of
# docs\tweaker-compatibility.md. Rows without an implementation are left alone.
#
# Status words: inventory (only listed), ported (built in the program, not yet
# applied and reverted on a real Windows 10 and 11), verified (checked on both).
#
# Usage:
#   powershell -File tools\tweaker_matrix_status.ps1
#   powershell -File tools\tweaker_matrix_status.ps1 -Check
#
# -Check changes nothing and exits 1 when the file is out of date. Every run
# writes analysis\logs\tweaker-matrix-<stamp>.log.

param(
    [switch]$Check
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$catalogPaths = @(
    (Join-Path $repo 'dism-cleaner\crates\rules\src\tweaks.rs'),
    (Join-Path $repo 'dism-cleaner\crates\rules\src\services.rs')
)
$matrixPath = Join-Path $repo 'docs\tweaker-compatibility.md'
$logDir = Join-Path $repo 'analysis\logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$log = Join-Path $logDir ("tweaker-matrix-{0}.log" -f (Get-Date -Format 'yyyyMMdd-HHmmss'))
$started = Get-Date

function Write-Log {
    param([string]$Level, [string]$Message)
    $line = "[{0}] {1} {2}" -f (Get-Date -Format 'HH:mm:ss'), $Level, $Message
    Write-Host $line
    Add-Content -Path $log -Value $line -Encoding UTF8
}

Write-Log 'INFO' ("START matrix status; repo={0}; check={1}" -f $repo, $Check)
Write-Log 'INFO' ("log: {0}" -f $log)

# Stage 1: which settings exist in the program.
Write-Log 'INFO' '== STAGE 1/3: catalog =='
$found = @{}
foreach ($catalogPath in $catalogPaths) {
    if (-not (Test-Path $catalogPath)) {
        Write-Log 'ERROR' ("no catalog: {0}" -f $catalogPath)
        exit 2
    }
    $source = [System.IO.File]::ReadAllText($catalogPath, [System.Text.Encoding]::UTF8)
    foreach ($m in [regex]::Matches($source, 'id:\s*"([A-Z]+-[0-9]{2})"[\s\S]*?checked:\s*(true|false)')) {
        $found[$m.Groups[1].Value] = ($m.Groups[2].Value -eq 'true')
    }
    Write-Log 'INFO' ("read: {0}" -f $catalogPath)
}
$verifiedCount = @($found.Values | Where-Object { $_ }).Count
Write-Log 'INFO' ("catalog: {0} settings, {1} verified" -f $found.Count, $verifiedCount)
if ($found.Count -eq 0) {
    Write-Log 'ERROR' 'catalog parsed as empty; nothing to mark'
    exit 3
}

# Stage 2: rewrite the table line by line.
Write-Log 'INFO' '== STAGE 2/3: matrix =='
if (-not (Test-Path $matrixPath)) {
    Write-Log 'ERROR' ("no matrix: {0}" -f $matrixPath)
    exit 4
}
$text = [System.IO.File]::ReadAllText($matrixPath, [System.Text.Encoding]::UTF8)
$lines = $text -split "`n"
$counts = @{ inventory = 0; ported = 0; verified = 0; changed = 0 }
$seen = @{}
$out = New-Object System.Collections.Generic.List[string]
foreach ($line in $lines) {
    $id = ''
    if ($line -match '^\| ([A-Z]+-[A-Z0-9]{2,4}) \|') {
        $id = $Matches[1]
    }
    if ($id -eq '') {
        $out.Add($line)
        continue
    }
    if ($found.ContainsKey($id)) {
        $seen[$id] = $true
        $status = if ($found[$id]) { 'verified' } else { 'ported' }
    } else {
        $status = 'inventory'
    }
    $cells = $line.Split('|')
    if ($cells.Count -lt 8) {
        Write-Log 'WARN' ("row is not six cells, left as is: {0}" -f $line)
        $out.Add($line)
        continue
    }
    if ($found.ContainsKey($id)) {
        $cells[5] = " $id "
    }
    $cells[6] = " $status "
    $newLine = [string]::Join('|', $cells)
    if ($newLine -ne $line) {
        $counts['changed'] = $counts['changed'] + 1
    }
    $counts[$status] = $counts[$status] + 1
    $out.Add($newLine)
}
$newText = [string]::Join("`n", $out)

$ourIds = @($found.Keys | Sort-Object)
$absent = @($ourIds | Where-Object { -not $seen.ContainsKey($_) })
foreach ($missing in $absent) {
    Write-Log 'WARN' ("{0} is in the program but has no matrix row" -f $missing)
}
Write-Log 'INFO' ("rows: inventory={0} ported={1} verified={2}; changed={3}" -f `
        $counts['inventory'], $counts['ported'], $counts['verified'], $counts['changed'])

# Stage 3: write or check.
Write-Log 'INFO' '== STAGE 3/3: result =='
if ($Check) {
    if ($counts['changed'] -gt 0) {
        Write-Log 'FAIL' ("matrix is out of date: {0} rows need updating" -f $counts['changed'])
        exit 1
    }
    Write-Log 'OK' 'matrix is up to date; nothing written'
    exit 0
}
if ($counts['changed'] -eq 0) {
    Write-Log 'OK' 'matrix already up to date; nothing written'
} else {
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($matrixPath, $newText, $utf8)
    $hash = (Get-FileHash -Path $matrixPath -Algorithm SHA256).Hash
    Write-Log 'OK' ("matrix written: {0} rows; sha256={1}" -f $counts['changed'], $hash)
}
$elapsed = [int]((Get-Date) - $started).TotalSeconds
$logHash = (Get-FileHash -Path $log -Algorithm SHA256).Hash
Write-Log 'INFO' ("END OK elapsed={0}s log_sha256={1}" -f $elapsed, $logHash)
exit 0

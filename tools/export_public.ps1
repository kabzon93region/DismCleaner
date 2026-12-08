# Builds the public archive: only the files that may be published.
#
# The working folder also holds the original closed Dism++ binaries and the notes
# from analysing them. Those must never be published, so the archive is assembled
# from an allow list instead of copying everything.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\export_public.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\export_public.ps1 -Out D:\publish
#
# Writes a log to analysis\logs\public-export-<stamp>.log, prints counters and
# checks, and puts PUBLIC-MANIFEST.txt (relative path + sha256) into the archive.
# The archive goes to publish\export inside the project; that folder is ignored
# by the working repository. It never deletes or publishes anything itself.
#
# This file stays ASCII: all Russian text comes from the template and from the
# documents themselves, so PowerShell 5.1 (which reads scripts as ANSI) can parse it.

param(
    [string]$Out = ''
)

$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$logDir = Join-Path $project 'analysis\logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$log = Join-Path $logDir "public-export-$stamp.log"

function Log([string]$message) {
    $line = '{0} {1}' -f (Get-Date).ToString('HH:mm:ss'), $message
    Write-Host $line
    Add-Content -Path $log -Value $line -Encoding UTF8
}

Log '==== START public export ===='
if (-not $Out) { $Out = Join-Path $project 'publish\export' }
Log "project : $project"
Log "output  : $Out"

if (Test-Path $Out) {
    Log '[0/6] output folder exists, removing the old copy'
    Remove-Item -LiteralPath $Out -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $Out | Out-Null

Log '[1/6] collecting allowed files'
$trees = @(
    @{ dir = 'dism-cleaner\crates'; filters = @('*.rs', 'Cargo.toml') },
    @{ dir = 'docs'; filters = @('*.md') },
    @{ dir = 'docs\images'; filters = @('*.png') },
    @{ dir = '.github'; filters = @('*.yml') }
)
$single = @(
    'README.md',
    'LICENSE',
    'THIRD_PARTY_NOTICES.md',
    'dism-cleaner\Cargo.toml',
    'dism-cleaner\Cargo.lock',
    'dism-cleaner\assets\app.rc',
    'dism-cleaner\assets\appicon.ico',
    'dism-cleaner\assets\appicon_64.rgba',
    'dism-cleaner\assets\appicon_preview.png',
    'dism-cleaner\assets\Data.xml',
    'dism-cleaner\assets\ru.xml',
    'dism-cleaner\assets\en.xml',
    'dism-cleaner\assets\LICENSE-Dism-Multi-language.txt',
    'dism-cleaner\assets\locales\*.txt',
    'dism-cleaner\dist\locales\*.txt',
    'dism-cleaner\assets\appx_list.ps1',
    'dism-cleaner\dist\*.cmd',
    'dism-cleaner\dist\*.txt',
    'dism-cleaner\dist\LICENSE',
    'dism-cleaner\dist\THIRD_PARTY_NOTICES.md',
    'dism-cleaner\dist\Config\*.xml',
    'dism-cleaner\dist\Config\Languages\*.xml',
    'tools\cargo.ps1',
    'tools\make-icon.py',
    'tools\tweaker_inventory.ps1',
    'tools\tweaker_matrix_status.ps1',
    'tools\release.ps1',
    'tools\pack_release.ps1',
    'tools\prepare_public_repo.ps1',
    'build.cmd',
    'pack-installer.cmd',
    'make-installer.cmd',
    'install.cmd',
    'install.ps1',
    '.gitattributes',
    'tools\installer\DismCleaner.nsi',
    'tools\release-notes-template.txt',
    'tools\export_public.ps1',
    'tools\parse_data_xml2.py'
)
$denyDocs = @('^docs\\0[1-9]-', '^docs\\1[0-6]-', '^docs\\appendix-', '^docs\\code-review\\', 'DISMpp-analysis')

$files = New-Object 'System.Collections.Generic.List[string]'
function Add-File([string]$fullName) {
    $relative = $fullName.Substring($project.Length + 1)
    if ($relative -match '\\target\\' -or $relative -match '\\\.dsh\\') { return }
    # Release artefacts are rebuilt by the person publishing the archive; a stale
    # checksum file inside the archive would only confuse.
    if ($relative -match '^dism-cleaner\\dist\\(SHA256SUMS|RELEASE-NOTES)\.txt$') { return }
    foreach ($rule in $denyDocs) { if ($relative -match $rule) { return } }
    if (-not $files.Contains($relative)) { $files.Add($relative) }
}
foreach ($tree in $trees) {
    $base = Join-Path $project $tree.dir
    if (-not (Test-Path $base)) { Log "WARN: missing folder $($tree.dir)"; continue }
    $found = Get-ChildItem -Path $base -Recurse -File -Include $tree.filters -ErrorAction SilentlyContinue
    foreach ($file in $found) { Add-File $file.FullName }
}
foreach ($pattern in $single) {
    $found = Get-ChildItem -Path (Join-Path $project $pattern) -File -ErrorAction SilentlyContinue
    foreach ($file in $found) { Add-File $file.FullName }
}
$files.Sort()
Log "      allowed files: $($files.Count)"

$problemsEarly = New-Object 'System.Collections.Generic.List[string]'
Log '[2/6] copying'
$copied = 0
$bytes = 0L
foreach ($relative in $files) {
    $source = Join-Path $project $relative
    $target = Join-Path $Out $relative
    $targetDir = Split-Path -Parent $target
    if (-not (Test-Path $targetDir)) { New-Item -ItemType Directory -Force -Path $targetDir | Out-Null }
    Copy-Item -LiteralPath $source -Destination $target -Force
    $copied++
    $bytes += (Get-Item $target).Length
}
Log "      copied: $copied files, $([math]::Round($bytes / 1MB, 2)) MiB"

Log '      checking files that the sources embed at build time'
$embedded = 0
$all = Get-ChildItem -Path $Out -Recurse -File
function Get-CrateRoot([string]$filePath) {
    # include!(concat!(env!("CARGO_MANIFEST_DIR"), ...)) is relative to the crate
    # folder, not to the source file.
    $dir = Split-Path -Parent $filePath
    while ($dir) {
        if (Test-Path (Join-Path $dir 'Cargo.toml')) { return $dir }
        $parent = Split-Path -Parent $dir
        if (-not $parent -or $parent -eq $dir) { break }
        $dir = $parent
    }
    return Split-Path -Parent $filePath
}
foreach ($file in $all) {
    $relative = $file.FullName.Substring($Out.Length + 1)
    if (-not $relative.EndsWith('.rs')) { continue }
    $content = [System.IO.File]::ReadAllText($file.FullName, [System.Text.Encoding]::UTF8)
    foreach ($match in [regex]::Matches($content, 'include_(str|bytes)!\(concat!\(env!\("CARGO_MANIFEST_DIR"\),\s*"([^"]+)"\)\)')) {
        $embedded++
        $suffix = $match.Groups[2].Value.TrimStart('/', '\')
        $target = [System.IO.Path]::GetFullPath((Join-Path (Get-CrateRoot $file.FullName) $suffix))
        if (-not (Test-Path $target)) { $problemsEarly.Add("embedded file missing: $relative -> $suffix") }
    }
    foreach ($match in [regex]::Matches($content, 'include_(str|bytes)!\("([^"]+)"\)')) {
        $embedded++
        $suffix = $match.Groups[2].Value.TrimStart('/', '\')
        $target = [System.IO.Path]::GetFullPath((Join-Path $file.DirectoryName $suffix))
        if (-not (Test-Path $target)) { $problemsEarly.Add("embedded file missing: $relative -> $suffix") }
    }
}
Log "      embedded files checked: $embedded"

Log '[3/6] writing the public docs index'
# The working docs/README.md is an index of the whole research folder, including
# the parts that stay private. The archive gets a fresh index of what it contains.
$docsDir = Join-Path $Out 'docs'
$template = Join-Path $project 'docs\public-index.template.md'
if ((Test-Path $docsDir) -and (Test-Path $template)) {
    $rows = New-Object 'System.Collections.Generic.List[string]'
    foreach ($doc in (Get-ChildItem -Path $docsDir -File -Filter '*.md' | Sort-Object Name)) {
        if ($doc.Name -eq 'README.md') { continue }
        $first = Get-Content -LiteralPath $doc.FullName -TotalCount 1 -Encoding UTF8
        $title = if ($first -like '# *') { $first.Substring(2).Trim() } else { $doc.BaseName }
        $title = $title.Replace('|', '/')
        $rows.Add("| [$($doc.Name)]($($doc.Name)) | $title |")
    }
    $text = [System.IO.File]::ReadAllText($template, [System.Text.Encoding]::UTF8)
    $text = $text.Replace('{{ROWS}}', ($rows -join "`n"))
    [System.IO.File]::WriteAllText((Join-Path $docsDir 'README.md'), $text, (New-Object System.Text.UTF8Encoding($false)))
    Log "      documents in the index: $($rows.Count)"
}

Log '[4/6] checking what must not be in the archive'
$problems = New-Object 'System.Collections.Generic.List[string]'
foreach ($early in $problemsEarly) { $problems.Add($early) }
$allowedExtensions = @('', '.rs', '.toml', '.lock', '.md', '.txt', '.xml', '.py', '.ps1', '.cmd', '.nsi', '.rc', '.ico', '.rgba', '.png', '.yml', '.gitattributes')
$forbiddenSegments = @('original_dist', 'vendor', 'analysis', 'target', '.dsh', 'cache', 'logs')
$all = Get-ChildItem -Path $Out -Recurse -File
foreach ($file in $all) {
    $relative = $file.FullName.Substring($Out.Length + 1)
    $extension = $file.Extension.ToLowerInvariant()
    if (-not $allowedExtensions.Contains($extension)) {
        $problems.Add("unexpected file type: $relative")
    }
    $parts = $relative.Split('\')
    foreach ($segment in $forbiddenSegments) {
        if ($parts -contains $segment) { $problems.Add("forbidden folder: $relative") }
    }
    if ($relative -like '*.log' -or $relative -like '*.exe' -or $relative -like '*.dll') {
        $problems.Add("forbidden by name: $relative")
    }
}

Log '[5/6] scanning sources for secrets'
$suspicious = @(
    'api[_-]?key\s*=',
    'password\s*=',
    'secret\s*=',
    'Bearer\s+[A-Za-z0-9]',
    'sk-[A-Za-z0-9]{10}',
    '-----BEGIN [A-Z ]*PRIVATE KEY-----'
)
$scanned = 0
foreach ($file in $all) {
    $relative = $file.FullName.Substring($Out.Length + 1)
    $isSource = $relative.StartsWith('dism-cleaner') -or $relative.StartsWith('tools')
    if (-not $isSource) { continue }
    $extension = $file.Extension.ToLowerInvariant()
    if (-not @('.rs', '.toml', '.ps1', '.py', '.cmd', '.txt', '.xml', '.lock').Contains($extension)) { continue }
    $content = [System.IO.File]::ReadAllText($file.FullName, [System.Text.Encoding]::UTF8)
    $scanned++
    foreach ($pattern in $suspicious) {
        if ($content -match $pattern) { $problems.Add("possible secret in ${relative}: $pattern") }
    }
}
Log "      scanned files: $scanned"

Log '[6/6] writing the manifest'
$manifest = New-Object 'System.Collections.Generic.List[string]'
$manifest.Add('# Public archive manifest')
$manifest.Add('')
$manifest.Add("Files: $($all.Count + 1). Bytes: $bytes.")
$manifest.Add('')
foreach ($file in ($all | Sort-Object FullName)) {
    $relative = $file.FullName.Substring($Out.Length + 1)
    $hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
    $manifest.Add("$hash  $relative")
}
$manifestPath = Join-Path $Out 'PUBLIC-MANIFEST.txt'
[System.IO.File]::WriteAllText($manifestPath, ($manifest -join "`n"), (New-Object System.Text.UTF8Encoding($false)))

$totalBytes = (Get-ChildItem -Path $Out -Recurse -File | Measure-Object -Property Length -Sum).Sum
$manifestHash = (Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash
if ($problems.Count -eq 0) {
    Log '== END OK: archive is clean =='
} else {
    Log "== END PROBLEMS: $($problems.Count) =="
    foreach ($problem in $problems) { Log "   ! $problem" }
}
Log "      files   : $((Get-ChildItem -Path $Out -Recurse -File).Count)"
Log "      size    : $([math]::Round($totalBytes / 1MB, 2)) MiB"
Log "      manifest: $manifestPath"
Log "      sha256  : $manifestHash"
Log "      log     : $log"
if ($problems.Count -ne 0) { exit 1 }

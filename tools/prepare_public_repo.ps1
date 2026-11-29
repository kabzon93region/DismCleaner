# Build a ready-to-push public repository from the public archive.
# The working directory is never published: only the archive made by
# tools\export_public.ps1 goes out, as a single commit without history.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\prepare_public_repo.ps1
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\prepare_public_repo.ps1 -Remote <url>
#
# Parameters:
#   -ArchiveDir  archive folder (default: sibling DISM+++-public-export)
#   -RepoDir     output folder (default: sibling DISM+++-public-repo)
#   -Remote      optional remote URL; when given it is added as origin
#   -AuthorName  git author name (default: kabzon93region)

[CmdletBinding()]
param(
    [string]$ArchiveDir,
    [string]$RepoDir,
    [string]$Remote,
    [string]$AuthorName = 'kabzon93region',
    [string]$AuthorEmail = 'kabzon93region@users.noreply.github.com'
)

$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent (Split-Path -Parent $PSCommandPath)
$logDir = Join-Path $project 'analysis\logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$log = Join-Path $logDir ('prepare-public-repo-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.log')
$started = Get-Date

function Log([string]$level, [string]$message) {
    $line = '{0} {1} {2}' -f (Get-Date).ToString('HH:mm:ss'), $level, $message
    Write-Host $line
    Add-Content -Path $log -Value $line -Encoding UTF8
}

if (-not $ArchiveDir) { $ArchiveDir = Join-Path (Split-Path -Parent $project) 'DISM+++-public-export' }
if (-not $RepoDir) { $RepoDir = Join-Path (Split-Path -Parent $project) 'DISM+++-public-repo' }

Log 'INFO' '==== START public repository preparation ===='
Log 'INFO' "archive : $ArchiveDir"
Log 'INFO' "repo    : $RepoDir"
Log 'INFO' "author  : $AuthorName <$AuthorEmail>"
if ($Remote) { Log 'INFO' "remote  : $Remote" } else { Log 'INFO' 'remote  : not set (owner will add it)' }

# -- stage 1/4: check the archive -------------------------------------------------
Log 'INFO' '== STAGE 1/4: check the archive =='
$manifestPath = Join-Path $ArchiveDir 'PUBLIC-MANIFEST.txt'
if (-not (Test-Path -LiteralPath $ArchiveDir)) { Log 'ERROR' "archive folder is missing: $ArchiveDir"; exit 2 }
if (-not (Test-Path -LiteralPath $manifestPath)) { Log 'ERROR' "manifest is missing: $manifestPath"; exit 2 }

$archiveFiles = @(Get-ChildItem -LiteralPath $ArchiveDir -Recurse -File -Force |
    Where-Object { $_.FullName -notmatch '\\\.git\\' })
$manifestFiles = @(Select-String -Path $manifestPath -Pattern '^[0-9a-f]{64}  (.+)$' |
    ForEach-Object { $_.Matches[0].Groups[1].Value })
Log 'INFO' "files in archive : $($archiveFiles.Count)"
Log 'INFO' "files in manifest: $($manifestFiles.Count)"
if ($manifestFiles.Count -lt 100) { Log 'ERROR' 'manifest looks wrong: fewer than 100 files'; exit 2 }
if ($Remote -and $Remote -notmatch '^(https://|git@)') { Log 'ERROR' "remote URL does not look like a git URL: $Remote"; exit 2 }
Log 'INFO' 'archive check OK'

# -- stage 2/4: copy the archive into a fresh folder ------------------------------
Log 'INFO' '== STAGE 2/4: copy the archive =='
$projectRoot = [System.IO.Path]::GetFullPath($project)
$repoFull = [System.IO.Path]::GetFullPath($RepoDir)
if ($repoFull -eq $projectRoot) { Log 'ERROR' 'refusing to build the repository over the working directory'; exit 2 }
if ($repoFull.StartsWith($projectRoot + '\')) { Log 'ERROR' "repository folder must stay outside the working directory: $repoFull"; exit 2 }
if (Test-Path -LiteralPath $RepoDir) {
    Log 'INFO' 'removing the previous repository folder'
    Remove-Item -LiteralPath $RepoDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $RepoDir | Out-Null
$copied = 0
$bytes = 0L
foreach ($file in $archiveFiles) {
    $relative = $file.FullName.Substring($ArchiveDir.Length + 1)
    $target = Join-Path $RepoDir $relative
    $targetDir = Split-Path -Parent $target
    if (-not (Test-Path -LiteralPath $targetDir)) { New-Item -ItemType Directory -Force -Path $targetDir | Out-Null }
    Copy-Item -LiteralPath $file.FullName -Destination $target -Force
    $copied++
    $bytes += $file.Length
}
Log 'INFO' "copied $copied files, $([math]::Round($bytes / 1MB, 2)) MiB"

# -- stage 3/4: single commit -----------------------------------------------------
Log 'INFO' '== STAGE 3/4: create a single commit =='
$git = 'git'
& $git -C $RepoDir init -b main 2>&1 | ForEach-Object { Log 'INFO' ('git: ' + $_) }
& $git -C $RepoDir config user.name $AuthorName
& $git -C $RepoDir config user.email $AuthorEmail
& $git -C $RepoDir config core.autocrlf false
& $git -C $RepoDir add --all 2>&1 | ForEach-Object { Log 'INFO' ('git: ' + $_) }
$message = 'Dism+++ 1.0: source, licenses and release files'
& $git -C $RepoDir commit -m $message 2>&1 | ForEach-Object { Log 'INFO' ('git: ' + $_) }
if ($LASTEXITCODE -ne 0) { Log 'ERROR' "git commit failed with code $LASTEXITCODE"; exit 3 }

$commits = (& $git -C $RepoDir rev-list --count HEAD).Trim()
$short = (& $git -C $RepoDir rev-parse --short HEAD).Trim()
$status = (& $git -C $RepoDir status --porcelain)
Log 'INFO' "commits: $commits, HEAD: $short"
if ($commits -ne '1') { Log 'ERROR' "expected exactly one commit, got $commits"; exit 3 }
if ($status) { Log 'ERROR' 'working tree is not clean after the commit'; exit 3 }

$tracked = @(& $git -C $RepoDir ls-files)
Log 'INFO' "tracked files: $($tracked.Count)"
if ($tracked.Count -ne $archiveFiles.Count) {
    Log 'WARN' "tracked files ($($tracked.Count)) differ from archive files ($($archiveFiles.Count))"
}

# -- stage 4/4: result and next steps ---------------------------------------------
Log 'INFO' '== STAGE 4/4: result =='
$manifestSha = (Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash
Log 'INFO' "manifest sha256: $manifestSha"
if ($Remote) {
    $existing = (& $git -C $RepoDir remote) 2>$null
    if ($existing -contains 'origin') { & $git -C $RepoDir remote set-url origin $Remote }
    else { & $git -C $RepoDir remote add origin $Remote }
    Log 'INFO' "remote origin: $Remote"
    Log 'INFO' 'next step: git push -u origin main'
} else {
    Log 'INFO' 'next steps:'
    Log 'INFO' '  1. create an empty repository on the hosting'
    Log 'INFO' "  2. git -C `"$RepoDir`" remote add origin <url>"
    Log 'INFO' "  3. git -C `"$RepoDir`" push -u origin main"
}
Log 'INFO' "repository is ready: $RepoDir"
Log 'INFO' ('==== END OK, {0:N1}s, log sha256 {1} ====' -f ((Get-Date) - $started).TotalSeconds, (Get-FileHash -LiteralPath $log -Algorithm SHA256).Hash)

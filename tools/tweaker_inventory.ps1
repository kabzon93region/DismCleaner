# Generates docs\tweaker-compatibility.md from the Win-10-Tweaker catalogue.
#
# The source project keeps its tweaks as JSON: id, section, titleKey, risk,
# requiresReboot. The Russian titles live in its i18n file. This script reads both,
# keeps the catalogue order, and writes the inventory table.
#
# This file stays ASCII on purpose: all Russian words come from the data files
# (i18n JSON) and from the markdown template.
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File tools\tweaker_inventory.ps1
#
# Logs every run to analysis\logs\tweaker-inventory-<stamp>.log and prints the
# path at the end.

param(
    [string]$Source = '',
    [string]$Template = '',
    [string]$Out = ''
)

$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$logDir = Join-Path $project 'analysis\logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$log = Join-Path $logDir "tweaker-inventory-$stamp.log"

function Log([string]$message) {
    $line = '{0} {1}' -f (Get-Date).ToString('HH:mm:ss'), $message
    Write-Host $line
    Add-Content -Path $log -Value $line -Encoding UTF8
}

Log '==== START tweaker inventory ===='
if (-not $Source) { $Source = Join-Path (Split-Path -Parent $project) 'Win-10-Tweaker' }
if (-not $Template) { $Template = Join-Path $project 'docs\tweaker-compatibility.template.md' }
if (-not $Out) { $Out = Join-Path $project 'docs\tweaker-compatibility.md' }
Log "source   : $Source"
Log "template : $Template"
Log "output   : $Out"

$catalogue = Join-Path $Source 'crates\tweaker-core\data\tweaks'
$i18nPath = Join-Path $Source 'crates\tweaker-app\i18n\ru.json'
if (-not (Test-Path $catalogue)) { Log "ERROR: catalogue not found: $catalogue"; exit 2 }
if (-not (Test-Path $i18nPath)) { Log "ERROR: i18n not found: $i18nPath"; exit 2 }

Log '[1/4] reading translations'
$i18n = [System.IO.File]::ReadAllText($i18nPath, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
$titles = @{}
foreach ($property in $i18n.PSObject.Properties) { $titles[$property.Name] = [string]$property.Value }
Log "      keys: $($titles.Count)"

Log '[2/4] reading the catalogue in catalogue order'
$order = @('privacy', 'services', 'ui', 'system', 'context', 'apps', 'cleaner', 'optimization', 'maintenance', 'backup')
$groups = New-Object 'System.Collections.Generic.List[object]'
$total = 0
foreach ($slug in $order) {
    $path = Join-Path $catalogue "$slug.json"
    if (-not (Test-Path $path)) { Log "WARN: missing $slug.json"; continue }
    $items = [System.IO.File]::ReadAllText($path, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
    $heading = if ($titles.ContainsKey("section.$slug")) { $titles["section.$slug"] } else { $slug }
    $rows = New-Object 'System.Collections.Generic.List[string]'
    foreach ($item in @($items)) {
        $id = [string]$item.id
        $titleKey = [string]$item.titleKey
        $title = if ($titleKey -and $titles.ContainsKey($titleKey)) { $titles[$titleKey] } else { $id }
        $title = $title.Replace('|', '/')
        $risk = [string]$item.risk
        $reboot = if ($item.requiresReboot) { 'yes' } else { '' }
        $rows.Add("| $id | $title | $risk | $reboot |  | inventory |")
        $total++
    }
    $groups.Add(@{ title = $heading; rows = $rows })
    Log "      ${slug}: $($rows.Count) records"
}
Log "      total: $total"

Log '[3/4] building the document'
$summary = New-Object 'System.Collections.Generic.List[string]'
$summary.Add('| Section | Records |')
$summary.Add('|---|---|')
foreach ($group in $groups) { $summary.Add("| $($group.title) | $($group.rows.Count) |") }
$summary.Add("| **Total** | **$total** |")

$table = New-Object 'System.Collections.Generic.List[string]'
foreach ($group in $groups) {
    $table.Add("### $($group.title)")
    $table.Add('')
    $table.Add('| ID | Title | Risk | Reboot | Our ID | Status |')
    $table.Add('|---|---|---|---|---|---|')
    foreach ($row in $group.rows) { $table.Add($row) }
    $table.Add('')
}

$text = [System.IO.File]::ReadAllText($Template, [System.Text.Encoding]::UTF8)
$text = $text.Replace('{{SUMMARY}}', ($summary -join "`n"))
$text = $text.Replace('{{TABLE}}', ($table -join "`n"))
[System.IO.File]::WriteAllText($Out, $text, (New-Object System.Text.UTF8Encoding($false)))

Log '[4/4] done'
$hash = (Get-FileHash $Out).Hash
Log "      records: $total"
Log "      bytes  : $((Get-Item $Out).Length)"
Log "      sha256 : $hash"
Log "== END OK log=$log =="

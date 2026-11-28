$ErrorActionPreference = 'Stop'
$allUsers = ($args.Count -gt 0 -and $args[0] -eq 'all')
try {
    if ($allUsers) { $packages = Get-AppxPackage -AllUsers } else { $packages = Get-AppxPackage }
    foreach ($p in $packages) {
        ($p.Name + '|' + $p.PackageFullName + '|' + $p.Version.ToString() + '|' + $p.Architecture.ToString() + '|' + [string]$p.IsFramework + '|' + $p.PublisherId + '|' + $p.InstallLocation)
    }
} catch {
    $msg = $_.Exception.Message -replace '\|', '/'
    $type = $_.Exception.GetType().FullName -replace '\|', '/'
    $fqid = $_.FullyQualifiedErrorId -replace '\|', '/'
    $cat = [string]$_.CategoryInfo.Category
    Write-Output ("ERRDIAG|$msg|$type|$fqid|$cat|ps|diag")
}

param([switch]$IncludeDesktop)
$ErrorActionPreference = 'Stop'
$projectRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
Push-Location -LiteralPath $projectRoot
try {
    $cargoPath = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    $testArgs = @('test','--workspace','--offline','--locked','--jobs','2','--target-dir','target/integration')
    if (-not $IncludeDesktop) { $testArgs += @('--exclude','burstpeer-desktop','--exclude','burstpeer-launcher') }
    & $cargoPath @testArgs
    if ($LASTEXITCODE -ne 0) { throw 'Tests failed. Passing primitive tests does not qualify torrent transfers.' }
} finally { Pop-Location }

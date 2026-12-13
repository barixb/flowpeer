param(
    [string]$Binary,
    [string]$Output = "$PSScriptRoot\..\research\v1-acceptance\run-$(Get-Date -Format yyyyMMdd-HHmmss)"
)
$ErrorActionPreference = 'Stop'
$root = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
if (-not $Binary) {
    $portableBinary = Join-Path $root 'burstpeer-cli.exe'
    if (Test-Path -LiteralPath $portableBinary -PathType Leaf) { $Binary = $portableBinary }
    else { $Binary = Join-Path $root 'target\integration\x86_64-pc-windows-gnullvm\debug\burstpeer-cli.exe' }
}
$binaryPath = [System.IO.Path]::GetFullPath($Binary)
if (-not (Test-Path -LiteralPath $binaryPath -PathType Leaf)) { throw "CLI binary unavailable: $binaryPath" }
python (Join-Path $root 'tests\acceptance-v1\run_acceptance.py') --binary $binaryPath --output ([System.IO.Path]::GetFullPath($Output))
exit $LASTEXITCODE

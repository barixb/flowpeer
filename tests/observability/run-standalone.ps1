param(
    [string]$WorkspaceRoot = (Split-Path -Parent (Split-Path -Parent $PSScriptRoot))
)

$ErrorActionPreference = 'Stop'
$rustCompiler = Join-Path $env:USERPROFILE '.cargo\bin\rustc.exe'
if (-not (Test-Path -LiteralPath $rustCompiler)) {
    $rustCompiler = (Get-Command rustc -ErrorAction Stop).Source
}
$outputDirectory = Join-Path $WorkspaceRoot 'target\a07\standalone'
New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null

function Invoke-RustCompiler {
    param([string[]]$CompilerArguments)
    & $rustCompiler @CompilerArguments
    if ($LASTEXITCODE -ne 0) { throw "rustc failed with exit code $LASTEXITCODE" }
}

$contractsLibrary = Join-Path $outputDirectory 'libburstpeer_contracts.rlib'
$geoLibrary = Join-Path $outputDirectory 'libburstpeer_geolocation.rlib'
$telemetryLibrary = Join-Path $outputDirectory 'libburstpeer_observability.rlib'

Invoke-RustCompiler @('--edition=2024', '--crate-name', 'burstpeer_contracts', '--crate-type', 'rlib',
    (Join-Path $WorkspaceRoot 'crates\contracts\src\lib.rs'), '--out-dir', $outputDirectory)
Invoke-RustCompiler @('--edition=2024', '--crate-name', 'burstpeer_geolocation', '--crate-type', 'rlib',
    (Join-Path $WorkspaceRoot 'crates\geolocation\src\lib.rs'), '--extern', "burstpeer_contracts=$contractsLibrary",
    '-L', "dependency=$outputDirectory", '--out-dir', $outputDirectory)
Invoke-RustCompiler @('--edition=2024', '--crate-name', 'burstpeer_observability', '--crate-type', 'rlib',
    (Join-Path $WorkspaceRoot 'crates\observability\src\lib.rs'), '--extern', "burstpeer_contracts=$contractsLibrary",
    '-L', "dependency=$outputDirectory", '--out-dir', $outputDirectory)

foreach ($testCase in @(
    @{ Name = 'geolocation'; Library = $geoLibrary; CrateName = 'burstpeer_geolocation' },
    @{ Name = 'observability'; Library = $telemetryLibrary; CrateName = 'burstpeer_observability' }
)) {
    $testExecutable = Join-Path $outputDirectory "$($testCase.Name)_tests.exe"
    $testSource = Join-Path $WorkspaceRoot "crates\$($testCase.Name)\tests\$($testCase.Name).rs"
    Invoke-RustCompiler @('--edition=2024', '--test', '--crate-name', "$($testCase.Name)_tests", $testSource,
        '--extern', "burstpeer_contracts=$contractsLibrary", '--extern', "$($testCase.CrateName)=$($testCase.Library)",
        '-L', "dependency=$outputDirectory", '-o', $testExecutable)
    & $testExecutable --nocapture | Tee-Object -FilePath (Join-Path $outputDirectory "$($testCase.Name)-test-results.txt")
    if ($LASTEXITCODE -ne 0) { throw "Tests failed with exit code $LASTEXITCODE" }
}


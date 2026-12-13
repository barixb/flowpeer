param([switch]$CoreOnly,[switch]$Release,[string]$ToolchainDirectory,[string]$TargetDirectory = 'target/integration')
$ErrorActionPreference = 'Stop'
$projectRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$toolchainVariables = @('PATH','CARGO_BUILD_TARGET','CC_x86_64_pc_windows_gnullvm','AR_x86_64_pc_windows_gnullvm','CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER','CARGO_ENCODED_RUSTFLAGS')
$originalEnvironment = @{}
foreach ($key in $toolchainVariables) { $originalEnvironment[$key] = [Environment]::GetEnvironmentVariable($key, 'Process') }
Push-Location -LiteralPath $projectRoot
try {
    $cargoPath = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (-not (Test-Path -LiteralPath $cargoPath)) { throw 'Cargo is not installed at the expected user toolchain path.' }
    . (Join-Path $PSScriptRoot 'windows-toolchain.ps1')
    $toolchain = Set-BurstPeerWindowsToolchain -ToolchainDirectory $ToolchainDirectory
    Write-Output "Windows C/link/import toolchain: $($toolchain.Directory)"
    Write-Output "Rust target: $($toolchain.Target)"
    $buildArgs = @('build','--offline','--locked','--jobs','2','--target-dir',$TargetDirectory,'-p','burstpeer-cli')
    if (-not $CoreOnly) {
        $buildArgs += @('-p','burstpeer-launcher')
    }
    if ($Release) { $buildArgs += '--release' }
    & $cargoPath @buildArgs
    if ($LASTEXITCODE -ne 0) { throw 'Build failed; see compiler diagnostics.' }
    Write-Output 'Windows build created. No program window was launched. Consult the current verification report for tested capabilities.'
} finally {
    foreach ($key in $toolchainVariables) { [Environment]::SetEnvironmentVariable($key, $originalEnvironment[$key], 'Process') }
    Pop-Location
}

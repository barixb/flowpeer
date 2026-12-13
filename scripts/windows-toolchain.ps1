# Process-local GNU LLVM target support. Sourcing this file never opens a window or
# installs/changes a global toolchain. Callers restore the environment on exit.
function Set-BurstPeerWindowsToolchain {
    param([string]$ToolchainDirectory)
    $projectRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
    if (-not $ToolchainDirectory) { $ToolchainDirectory = $env:BURSTPEER_LLVM_MINGW }
    if (-not $ToolchainDirectory) {
        $localToolchains = Join-Path $projectRoot 'target\toolchains'
        if (Test-Path -LiteralPath $localToolchains) {
            $candidate = Get-ChildItem -LiteralPath $localToolchains -Directory -Filter 'llvm-mingw-*-ucrt-x86_64' |
                Sort-Object Name -Descending | Select-Object -First 1
            if ($candidate) { $ToolchainDirectory = $candidate.FullName }
        }
    }
    if (-not $ToolchainDirectory) {
        throw 'A complete LLVM-MinGW C toolchain is required. Set BURSTPEER_LLVM_MINGW to a verified LLVM-MinGW UCRT x64 directory (or pass -ToolchainDirectory).'
    }
    $bin = Join-Path ([System.IO.Path]::GetFullPath($ToolchainDirectory)) 'bin'
    $compiler = Join-Path $bin 'x86_64-w64-mingw32-clang.exe'
    $archiver = Join-Path $bin 'llvm-ar.exe'
    $dlltool = Join-Path $bin 'llvm-dlltool.exe'
    foreach ($required in @($compiler, $archiver, $dlltool)) {
        if (-not (Test-Path -LiteralPath $required -PathType Leaf)) {
            throw "Incomplete Windows toolchain: missing $required"
        }
    }
    # Rust's GNU LLVM target uses compiler-rt/libunwind, matching LLVM-MinGW.
    # The GCC target instead expects libgcc and must not silently borrow or
    # replace its unwind runtime with LLVM's libraries.
    $target = 'x86_64-pc-windows-gnullvm'
    $rustc = Join-Path $env:USERPROFILE '.cargo\bin\rustc.exe'
    if (-not (Test-Path -LiteralPath $rustc -PathType Leaf)) { throw 'Rust compiler is not installed at the expected user toolchain path.' }
    $sysroot = & $rustc --print sysroot
    if ($LASTEXITCODE -ne 0) { throw 'Could not determine the Rust sysroot.' }
    $targetLibraries = Join-Path $sysroot "lib\rustlib\$target\lib"
    if (-not (Test-Path -LiteralPath $targetLibraries -PathType Container)) {
        throw "The Rust target $target is required. Install it with rustup target add $target before building."
    }
    # Preserve host linker discovery: Cargo builds proc macros/build scripts for the GNU
    # host, whose compiler detects and uses its bundled self-contained linker.
    # Adding LLVM's gcc-named wrappers to PATH would disable that detection.
    # Target tools use absolute paths.
    # Host dependencies may also use raw-dylib imports, for which rustc needs
    # dlltool on PATH. Expose LLVM's actual dlltool with its DLL dependencies
    # in isolation. Rust's bundled GNU dlltool needs an unavailable assembler;
    # LLVM dlltool creates COFF import libraries directly.
    $hostTools = Join-Path $projectRoot 'target\toolchains\llvm-host-tools'
    $null = New-Item -ItemType Directory -Force -Path $hostTools
    $llvmLibraries = @(Get-ChildItem -LiteralPath $bin -Filter 'libLLVM-*.dll' -File | ForEach-Object Name)
    if ($llvmLibraries.Count -eq 0) { throw "Incomplete Windows toolchain: missing libLLVM DLL in $bin" }
    foreach ($toolFile in (@('llvm-dlltool.exe','libc++.dll','libunwind.dll') + $llvmLibraries)) {
        $source = Join-Path $bin $toolFile
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "Incomplete Windows toolchain: missing $source" }
        $destinationName = if ($toolFile -eq 'llvm-dlltool.exe') { 'dlltool.exe' } else { $toolFile }
        $destination = Join-Path $hostTools $destinationName
        if (-not (Test-Path -LiteralPath $destination) -or
            (Get-FileHash -LiteralPath $destination).Hash -ne (Get-FileHash -LiteralPath $source).Hash) {
            Copy-Item -LiteralPath $source -Destination $destination -Force
        }
    }
    $env:PATH = $hostTools + [System.IO.Path]::PathSeparator + $env:PATH
    $env:CARGO_BUILD_TARGET = $target
    $env:CC_x86_64_pc_windows_gnullvm = $compiler
    $env:AR_x86_64_pc_windows_gnullvm = $archiver
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER = $compiler
    # Encoded flags preserve paths containing spaces. LLVM import libraries must
    # be linked with LLD: mixing them with bundled GNU ld caused a pre-main AV.
    $env:CARGO_ENCODED_RUSTFLAGS = @('-C', "linker=$compiler", '-C', "dlltool=$dlltool") -join [char]31
    return [PSCustomObject]@{ Directory = [System.IO.Path]::GetFullPath($ToolchainDirectory); Target = $target; Compiler = $compiler; Dlltool = $dlltool }
}

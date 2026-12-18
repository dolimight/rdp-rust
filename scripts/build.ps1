param(
    [switch]$Dev,
    [switch]$Test
)

$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
$paths = @($env:USERPROFILE, $env:CARGO_HOME, $env:RUSTUP_HOME, $env:TEMP, $PWD.Path) |
    Where-Object { $_ } | Sort-Object Length -Unique:$false
$flags = foreach ($path in $paths) {
    "--remap-path-prefix=$path=/build"
    "--remap-path-prefix=$($path.Replace('\','/'))=/build"
}
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
# Opus uses CMake and embeds __FILE__ independently of rustc.
$homePrefix = $env:USERPROFILE.Replace('\','/')
$env:CFLAGS_x86_64_pc_windows_gnullvm = "-ffile-prefix-map=$homePrefix=/build"
$cargoArgs = @('build', '--locked', '--release', '-p', 'rdp-rust')
if ($env:CARGO_BUILD_JOBS) {
    $cargoArgs += @('-j', $env:CARGO_BUILD_JOBS)
}
if ($Dev) {
    $cargoArgs += @('--features', 'dev')
}
& cargo @cargoArgs
if ($LASTEXITCODE) { exit $LASTEXITCODE }
if ($Test) {
    $testArgs = @('test', '--workspace', '--locked', '--release')
    if ($env:CARGO_BUILD_JOBS) {
        $testArgs += @('-j', $env:CARGO_BUILD_JOBS)
    }
    & cargo @testArgs
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
}
$binary = Join-Path $PWD 'target/release/rdp-rust.exe'
$bytes = [IO.File]::ReadAllBytes($binary)
foreach ($encoding in @([Text.Encoding]::UTF8,[Text.Encoding]::Unicode)) {
    $text = $encoding.GetString($bytes)
    if ($text -match '(?i)[A-Z]:[/\\]Users[/\\]' -or $text.Contains($PWD.Path)) {
        throw 'Found a local build path in the release executable'
    }
}

$sysroot = rustc --print sysroot
if ($Dev) {
    $devDir = Join-Path $PWD 'target/dev'
    New-Item -ItemType Directory -Force -Path $devDir | Out-Null
    Copy-Item $binary (Join-Path $devDir 'rdp-rust-dev.exe') -Force
    Copy-Item "$sysroot/share/doc/rust/COPYRIGHT-library.html" (Join-Path $devDir 'COPYRIGHT-library.html') -Force
} else {
    Copy-Item "$sysroot/share/doc/rust/COPYRIGHT-library.html" 'target/release/COPYRIGHT-library.html' -Force
}

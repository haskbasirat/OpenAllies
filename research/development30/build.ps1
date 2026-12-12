# Run in a new PowerShell process. Compile the Windows client using the
# installed toolchain while keeping developer paths out of panic messages.
param([switch]$Offline, [switch]$Tests)
$ErrorActionPreference = "Stop"
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot "../..")).Path
Set-Location -LiteralPath $root
$target = Join-Path $root "target/dev30-public"
$env:TEMP = (New-Item -ItemType Directory -Force -Path (Join-Path $target "tmp")).FullName
$env:TMP = $env:TEMP
$env:CARGO_PROFILE_RELEASE_LTO = "false"
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "16"
$env:CARGO_PROFILE_RELEASE_STRIP = "symbols"
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "--remap-path-prefix=$env:USERPROFILE=developer",
    "--remap-path-prefix=$root=OpenAllies"
) -join [char]31
$command = if ($Tests) { "test" } else { "build" }
$options = @($command, "--release", "--locked", "--manifest-path", "crates/aa-bevy/Cargo.toml",
             "--features", "eos", "--target-dir", $target, "-j", "12")
if ($Offline) { $options += "--offline" }
if ($Tests) {
    $env:AA_GAME_ROOT = (Split-Path -Parent $root)
    $options += @("--", "--include-ignored")
}
cargo @options
exit $LASTEXITCODE

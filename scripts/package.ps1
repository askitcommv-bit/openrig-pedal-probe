# Builds OpenRig Pedal Probe for release into dist\ (versioned exe + .sha256), with no local paths
# inside: the probe firmware is rebuilt first, Rust paths are remapped, and the result is scanned.
# Usage:  powershell -ExecutionPolicy Bypass -File scripts\package.ps1            (release into dist\)
#         powershell -ExecutionPolicy Bypass -File scripts\package.ps1 -Preview   (same build, no dist\ copy)
param([switch]$Preview)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$version = (Select-String -Path "Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches.Groups[1].Value
if (-not $version) { throw "No package version in Cargo.toml" }
$out = "dist\OpenRig-Pedal-Probe-v$version.exe"
if (-not $Preview -and (Test-Path $out)) { throw "Refusing to overwrite existing $out - bump the version in Cargo.toml first." }

python fw\build.py
if ($LASTEXITCODE -ne 0) { throw "probe firmware build failed" }

# Map the workspace (this repo and its sibling openrig-core) and the cargo home to neutral names.
$workspace = (Resolve-Path "..").Path
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$env:RUSTFLAGS = "--remap-path-prefix=$workspace=openrig --remap-path-prefix=$cargoHome=cargo --remap-path-prefix=$env:USERPROFILE=home"
$env:CARGO_TARGET_DIR = Join-Path $root "target\package"
cargo build --release --locked --bin openrig-pedal-probe
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
$built = Join-Path $env:CARGO_TARGET_DIR "release\openrig-pedal-probe.exe"

python scripts\scan_paths.py $built fw\build\probe.bin
if ($LASTEXITCODE -ne 0) { throw "local paths found in the build" }
if ($Preview) { Write-Host "Preview build: $built"; exit 0 }

New-Item -ItemType Directory -Force "dist" | Out-Null
Copy-Item $built $out -Force
$hash = (Get-FileHash -Path $out -Algorithm SHA256).Hash.ToLower()
$leaf = Split-Path -Leaf $out
Set-Content -Path "$out.sha256" -Value "$hash  $leaf" -Encoding Ascii
Write-Host "Built $out"
Write-Host "SHA256 $out.sha256 ($hash)"

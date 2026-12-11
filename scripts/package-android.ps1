# Builds the Android arm64 APK for OpenRig Pedal Probe via core's shared Android APK builder:
#   dist\android\OpenRig-Pedal-Probe-v<version>-android.<N>.apk (+ .sha256)
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\package-android.ps1 [-Release] [-Install] [-Device <serial>]
param(
    [switch]$Release,
    [switch]$Install,
    [string]$Device = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$builder = Join-Path (Split-Path -Parent $root) "core\packaging\android\build-apk.ps1"
if (-not (Test-Path $builder)) { throw "Missing shared core Android APK builder at $builder" }
& $builder -App $root -Release:$Release -Install:$Install -Device $Device
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

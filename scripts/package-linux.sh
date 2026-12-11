#!/bin/sh
# Builds the Linux x86_64 release tarball for OpenRig Pedal Probe:
#   dist/OpenRig-Pedal-Probe-v<version>-linux-x86_64.tar.gz
#   dist/OpenRig-Pedal-Probe-v<version>-linux-x86_64.tar.gz.sha256
#
# Usage: sh scripts/package-linux.sh

set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
workspace=$(cd "$root/.." && pwd)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | tr -d '\r' | head -n 1)
[ -n "$version" ] || { echo "No package version in Cargo.toml" >&2; exit 1; }

stem="OpenRig-Pedal-Probe-v$version-linux-x86_64"
exe=openrig-pedal-probe
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
# Ordered broad -> specific (rustc applies the last matching --remap-path-prefix).
export RUSTFLAGS="--remap-path-prefix=$HOME=home --remap-path-prefix=$cargo_home=cargo --remap-path-prefix=$workspace=openrig"

cargo build --release --bin "$exe"
bin="target/release/$exe"
strip "$bin" || true
python3 scripts/scan_paths.py "$bin" fw/build/probe.bin

stage="target/linux-package/$stem"
rm -rf "target/linux-package"
mkdir -p "$stage"
cp "$bin" "$stage/$exe"
chmod +x "$stage/$exe"
cp README.md LICENSE "$stage/"
cat > "$stage/99-openrig-pedal-probe.rules" <<'EOF'
# Allow non-root access to NXP i.MX RT boot ROM (HID SDP) for OpenRig Pedal Probe.
# Install with:
#   sudo cp 99-openrig-pedal-probe.rules /etc/udev/rules.d/
#   sudo udevadm control --reload-rules && sudo udevadm trigger
SUBSYSTEM=="hidraw", ATTRS{idVendor}=="1fc9", ATTRS{idProduct}=="0135", MODE="0666"
EOF

mkdir -p dist
out="dist/$stem.tar.gz"
rm -f "$out" "$out.sha256"
tar -C target/linux-package -czf "$out" "$stem"
(cd dist && sha256sum "$(basename "$out")" > "$(basename "$out").sha256")
echo "Built $out ($(cut -c1-12 < "$out.sha256")...)"

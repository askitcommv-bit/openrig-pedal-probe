# OpenRig Pedal Probe

Helps bring [OpenRig](https://askit.fun) to new pedals built on NXP i.MX RT chips - starting with the full-size **TONEX Pedal** ([issue #32](https://github.com/askitcommv-bit/openrig-tonex-one/issues/32)), **TONEX One+** ([issue #36](https://github.com/askitcommv-bit/openrig-tonex-one/issues/36), 3.5 mm TRS MIDI + Bluetooth), and **TONEX Plug** (pocket headphone amp with Bluetooth).

The app runs a small listen-only program from the pedal's RAM, classifies external pull-ups, weak vs strong pull-downs, passive pin couplings, and open-drain I2C devices (codecs/EEPROMs), decodes 8N1 UART/MIDI bursts, guides you through pressing each footswitch and turning each knob, and saves a report of where every control is wired and how the flash and SDRAM (via DCD `SEMC_BR0`) are laid out. You attach the report to the GitHub issue; that is what OpenRig needs to support the pedal.

## Safe by design

- **RAM only.** The probe is loaded by the chip's own boot ROM into RAM. It never writes the pedal's flash or settings. Unplug the power at any time and the pedal starts normally again.
- **Listens, never drives.** Pins are only read (using strictly open-drain read-only pings on externally pulled-up I2C pairs and weak 47k internal pull-ups on floating pads during button steps). Only the ToneX One reference mode switches on the knobs' power pin, exactly as OpenRig's own firmware does on that pedal.
- **Layout facts only.** The flash scan keeps the chip ID, size, where boot images sit, which blocks are in use, and the DCD `SEMC_BR0` SDRAM size word. Firmware and DCD contents are never copied to the computer.
- **No driver needed.** The boot ROM shows up as a standard USB HID device.

## Using it (Windows, macOS, Linux & Android)

1. Download the build for your platform from the Releases page:
   - **Windows:** `OpenRig-Pedal-Probe-vX.Y.Z.exe`
   - **macOS (Apple Silicon & Intel, macOS 11+):** `OpenRig-Pedal-Probe-vX.Y.Z-macOS.dmg` *(first launch needs System Settings > Privacy & Security > Open Anyway since test builds are ad-hoc signed)*
   - **Linux (`x86_64`):** `OpenRig-Pedal-Probe-vX.Y.Z-linux-x86_64.tar.gz` *(includes `99-openrig-pedal-probe.rules` for non-root `/dev/hidraw*` access)*
   - **Android (arm64, Android 8+ over USB OTG):** `OpenRig-Pedal-Probe-vX.Y.Z.apk` *(tap OK / Always on Android's USB permission dialog when the pedal enters boot mode)*
2. Put the pedal in boot mode as the app shows (TONEX Pedal: hold footswitch B while plugging in power; TONEX One+: hold the stomp switch while plugging in USB-C; TONEX Plug: power off, hold Volume+ + Preset Up + Power, then plug in USB-C).
3. Follow the steps (or save the USB discovery report straight from Step 1 if a non-RT106x chip or IK DFU device is detected). A full run takes about five minutes.
4. Save the report and attach both files (`.md` and `.json`) to issue #32 (or a new issue for TONEX One+ / TONEX Plug).

## Building

- App: Rust (stable). `cargo build --release`, `scripts\package.ps1` (Windows), `sh scripts/package-macos.sh` (macOS), `sh scripts/package-linux.sh` (Linux), or `scripts\package-android.ps1` (Android arm64 APK via `core/packaging/android/build-apk.ps1`).
- Probe firmware (`fw/`): C, built with the ARM GCC from PlatformIO: `python fw/build.py`. The built `fw/build/probe.bin` is committed, so building the app alone needs no ARM toolchain.
- Tests: `cargo test`. `OPENRIG_PROBE_DEMO=1` runs the app against a pretend pedal (it says DEMO on screen); a scene name (`connect`, `quiet`, `sanity`, `controls`, `flash`, `report`) opens it part-way through, for screenshots.

## How it works

The app talks to the boot ROM's serial downloader (SDP) over USB HID: it writes the probe and a small control block into RAM and jumps to it. The probe listens for a few seconds (every pin read about 20 million times a second, ADC inputs sampled in turn) or scans the flash, writes its results to RAM, then hands control back to the boot ROM through its API, so the app can read the results back over the same USB link. A watchdog restarts the chip if anything hangs.

Independent MIT open-source software by [askit.fun](https://askit.fun), not affiliated with IK Multimedia.

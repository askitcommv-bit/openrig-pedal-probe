# Changelog

## v0.2.10 (2026-12-31)

- **Pull-down 47k pull-ups for normally-closed-to-GND buttons on TONEX Plug (`fw 0.3.7`, same ABI `6`, `#148`):** `@MickyP73`'s hold-during-Step-2 reports solved why the TONEX Plug's side buttons never triggered under floating-pin pull-ups: **`Preset Up` (`GPIO_AD_B0_02`)** and **`Volume -` (`GPIO_B0_07`)** are normally shorted to GND at rest (`strong_pull_down`, `contention = True` in `v0.2.6`) and open to floating when pressed. Because `PROBE_FLAG_FLOAT_PULLUP` only pulled up floating pads, pull-down pads never received 47k pull-ups. Added `PROBE_FLAG_PULL_LO_PULLUP` (`1 << 6`) in `fw 0.3.7` and `FloatPullupMode::PullDowns` (`"Pull-downs (NC buttons, safe)"`, default on `TONEX_PLUG`), which applies 47k internal pull-ups ONLY to `pull_lo` pads (zero floating pads touched -> zero `GPIO2 B0` shutdown risk, ADC skipped on knobless `TONEX_PLUG`, cleanly discharged via 100k PD before ROM return) so normally-closed-to-GND buttons register cleanly alongside `Power` (`GPIO_B1_02`).
- **Updated TONEX Plug profile (`#148`):** Recorded `Preset Up` (`GPIO_AD_B0_02`), `Volume -` (`GPIO_B0_07`), `Power` (`GPIO_B1_02`), `Dialog DA7218` silicon ID (`0x23/0x39/0x04`), and `GPIO2 B0` as the 5-pin floating shutdown slice.

## v0.2.9 (2026-12-31)

- **`GPIO2` sub-slices for TONEX Plug button & shutdown isolation (`#148`, same fw `0.3.6`, ABI `6`):** `@MickyP73`'s `v0.2.8` tests proved `GPIO1`, `GPIO3`, and `GPIO4` never shut down and hold zero buttons, narrowing both the floating shutdown pin and the remaining 14 floating candidates strictly to `GPIO2`. Added `GPIO2 B0 (00..15)` (5 floating pins), `GPIO2 B1 lo (00..07)` (5 floating pins), and `GPIO2 B1 hi (08..15)` (4 floating pins) to Step 3 and Step 4's floating-pin pull-up selector (`FloatPullupMode::PortMask`).

## v0.2.8 (2026-12-31)

- **Eliminate false `ADC1_IN11 (GPIO_AD_B1_06)` RC-drift hits on TONEX Plug (`#148`, same fw `0.3.6`, ABI `6`):** When `All floating` or `GPIO1` 47k pull-ups are enabled on knobless `!float_pullup` profiles (`TONEX_PLUG`), `listen_ctrl()` now sets `adc_mask = 0` on Step 3 and Step 4 so slow RC charging drift on pulled-up floating ADC pins (such as `LPUART3_TX` on `GPIO_AD_B1_06` drifting `3902-4077`) cannot emit false ADC detections, while all 32 `GPIO1` pins remain monitored digitally at 6.7 MHz.
- **TONEX Plug control list cleanup (`#148`):** Removed `"Input plug (insert / remove)"` (teardown photos confirmed the swivel 1/4" plug is hard-wired on a 2-pin JST cable with no insert-detect switch).

## v0.2.7 (2026-12-31)

- **Selective opt-in floating-pin 47k pull-ups for Step 3 / Step 4 (`fw 0.3.6`, same ABI `6`, `#148`):** Two TONEX Plug units (`@MickyP73` and `@mpeskett88`) confirmed `GPIO_AD_B0_00` (`ADC1_IN8 ~1.32 V`) is a sense rail rather than a button ladder, meaning the side buttons are active-LOW on floating pads. `MODE_LISTEN` with `PROBE_FLAG_FLOAT_PULLUP` now honors `Ctrl.rail_mask[4]` as an optional per-pin float-pullup mask (`[0; 4]` keeps the exact legacy non-ADC behavior on ToneX One / TONEX Pedal / TONEX One+; non-zero selects specific floating pads including floating `GPIO1` ADC pads on knobless boards) and explicitly tracks and discharges (`PAD_PD_100K` for 1.5 ms) every pulled-up pad before restoring `SW_PAD_CTL` (`0x10B0` bus keeper). Step 3 and Step 4 on `TONEX_PLUG` now offer `Off (safe)`, `All floating`, and per-port `GPIO1..4` pull-up choices.
- **Updated TONEX Plug profile (`#148`):** Recorded `Dialog DA7218` (`0x1A` on `LPI2C2_ALT`), the 8-pin `CYBT-343026-01` Bluetooth cluster (`AD_B0_14/15`, `AD_B1_07`, `B0_10/14/15`, `B1_14/15`), and updated the control list to the 5 physical side switches (per `@mpeskett88`, Bluetooth pairing is `Volume +` and `Volume -` held together).

## v0.2.6 (2026-12-30)

- **Fixed `scan_pad_pulls()` bus-keeper latch shutdown on TONEX Plug (`fw 0.3.5`, same ABI `6`, `#148`):** Root-caused why every `MODE_RAIL` run on TONEX Plug (even the `v0.2.5` 0-pin dry run!) physically powered off the unit while `Step 2 Quiet listen` succeeded: `scan_pad_pulls()` previously tested `PAD_PD_100K` first and `PAD_PU_47K` second, then immediately restored i.MX RT1061's default `0x10B0` bus keeper while all ~80 floating pads were still charged to 3.3 V (permanently latching the Plug's floating shutdown pin HIGH across `runBootloader()`). `Step 2 Quiet listen` only survived because `scan_net_coupling()` immediately discharged floating pads back to 0 V, whereas `MODE_RAIL` never calls `scan_net_coupling()`. `scan_pad_pulls()` now captures pre-scan levels, tests `PAD_PU_47K` first, discharges all floating pads with `PAD_PD_100K` (1.5 ms) second, and restores each floating pad's exact pre-scan state before re-enabling bus keepers. Applied the same pre-discharge before `float_saved` restore in `listen()` and made `back_to_rom()`'s second 150 ms dwell unconditional.
- **Complete TONEX Plug BOM & I2C hints (`#148`):** Updated `i2c_addr_hint()` to identify `0x1A` (`Renesas/Dialog DA7218` audio codec) and `0x55` (`TI BQ27220` battery fuel gauge) and updated `TONEX_PLUG` hardware notes with the full `IK202-202-1-04` teardown BOM (`MIMXRT1061DVL6B`, `DA7218`, `OPA1679`, `CYBT-343026-01`, `BQ27220`, `BQ25185`, `PAM2306DAA`).

## v0.2.5 (2026-12-30)

- **Clean USB detach before ROM re-entry (`fw 0.3.4`, same ABI `6`, `#148`):** Fixed why fast (`< 1 s`) `MODE_RAIL` runs on TONEX Plug (single-pin tests finishing in 60-370 ms, or half-splits hitting 20 us contention) timed out with "The probe didn't come back" even while the unit remained powered on. `back_to_rom()` now waits 150 ms so the host always closes its prior SDP HID handle (`jump_and_run` sleeps 80 ms), then clears `USB1_USBCMD_RS` (guarded by `CCM_CCGR6` USBOH3 clock gate) for 150 ms before calling `tree->runBootloader(&arg)` so Windows, macOS, Linux, and Android always see a clean USB disconnect and fresh re-enumeration.
- **Aligned `rail_find()` ADC init order with `listen()` (`fw 0.3.4`):** Initializes `ADC1`/`ADC2` after `scan_i2c_buses()` and `scan_pad_pulls()`, matching `listen()`'s proven setup order on TONEX Plug.
- **TONEX Plug Step 2 dry-run & safe-pin quick buttons + USB PID `1963:00D5` (`#148`):** Added a `Dry run (0 pins - check USB)` button (to verify clean `MODE_RAIL` USB return with zero pins driven) and `Test GPIO_AD_B0_00 (safe)` button (replacing `Test GPIO_AD_B0_05 only`), defaulted single-pin selection to `GPIO_AD_B0_00`, bumped `rail_no_reset` initial wait floor to `750 ms`, registered `1963:00D5` (`IK Multimedia TONEX Plug`), and recorded `@MickyP73`'s `1.0.10` findings (`GPIO_B1_02` Power button, `CYBT-343026-01` BT module).

## v0.2.4 (2026-12-28)

- **TONEX Plug targeted pull-down & bisection Rail Finder (`#148`, same fw `0.3.3`, ABI `6`):** Because sweeping all 24 strong pull-downs HIGH still powers the TONEX Plug off in `v0.2.3` (even with `FLAG_RAIL_NO_RESET`), Step 2 on `rail_reset_scan = false` profiles now offers safe subset and single-pin `MODE_RAIL` runs using ABI 6's existing `rail_mask`: quick **`Test GPIO_AD_B0_05 only`**, **`First half` / `Second half` (untested)** bisection buttons, a **`Single pin`** dropdown (marking already-tested/reacted pins), and scaled wait/timeout durations for small pull-down subsets (`busy_for` scales with candidate count; `20 s` fail-fast margin when `<= 14` pins). Results merge into `rail_findings` across runs, and Step 2 notes you can skip straight to Step 3 with `GPIO_AD_B0_00` enabled.
- **Updated TONEX Plug profile (`#148`):** Recorded `@jacob-haslam`'s `v0.2.3` confirmation that enabling `GPIO_AD_B0_00` is safe and raises `ADC1_IN8 (GPIO_AD_B1_03)` from `~0.00 V` (`5`) to `~1.30 V` (`1615`), and that one of the remaining 24 strong pull-downs acts as an active-HIGH shutdown line.

## v0.2.3 (2026-12-26)

- **TONEX Plug pull-downs-only Rail Finder & candidate aux-rail toggle (`#148`, fw `0.3.3`, same ABI `6`):** Added `PROBE_FLAG_RAIL_NO_RESET` (`1 << 5`) and `Profile::rail_reset_scan` (`false` on `TONEX_PLUG`, `true` on the other 3 profiles) so `MODE_RAIL` skips both `scan_extra_i2c_pairs()` (DSE=6 open-drain pulls on pulled-HIGH pins) and Phase 2 active-LOW pulls on externally pulled-HIGH pins (avoiding tripping battery-powered power-hold lines), and respects `rail_skip` in `scan_extra_i2c_pairs()` on all profiles. Added an opt-in, OFF-by-default Step 1 toggle for `GPIO_AD_B0_00` (the sole weak external pull-down on TONEX Plug and verified aux rail on TONEX One+).

## v0.2.2 (2026-12-26)

- **TONEX Plug Step 3/4 shutdown fix (`pedal-probe#3`, fw `0.3.2`, same ABI `6`):** Added `Profile::float_pullup` (set to `false` on `TONEX_PLUG`, kept `true` on `TONEX_PEDAL`, `TONEX_ONE`, and `TONEX_ONE_PLUS`) so `Step::Sanity` and `Step::Controls` omit `FLAG_FLOAT_PULLUP` on battery-powered TONEX Plug instead of holding all floating pads HIGH with 47k internal pull-ups for 4 seconds.
- **Restore `SW_PAD_CTL` after listen windows (`fw/probe.c`):** When `FLAG_FLOAT_PULLUP` is active, `listen()` now saves every watched pad's original `SW_PAD_CTL` register before `scan_pad_pulls()` and restores them cleanly after the listen loop ends (before `peek_i2c_post()` and ROM handoff) so 47k pull-ups never persist across steps.
- **Updated TONEX Plug profile (`#148`):** Recorded `@jacob-haslam`'s confirmed hardware findings (HAB-open i.MX RT106x 528 MHz, 32 MB SDRAM, 16 MB Winbond W25Q128JV-IM flash, `LPI2C2_ALT` `0x53`/`0x55`, `LPI2C4` pulled high, `GPIO_B0_01 <-> GPIO_B0_13` coupled net, and `GPIO_AD_B0_00` weak external pull-down) and pointed `TONEX_PLUG.issue_url` to `#148`.

## v0.2.1 (2026-12-13)

- **Active-LOW Reset Finder + 500 ms post-reset boot-burst capture & UART decode (ABI v6, fw `0.3.1`):** Phase 2 of the opt-in Rail & Reset Finder now also tests externally pulled-HIGH non-I2C pins by pulling each one LOW at minimum drive strength (`DSE = 1`) with a 20 us `SION` contention abort (flagging actively driven HIGH companion-MCU outputs like TONEX Pedal `GPIO_B0_07` as `hard-HIGH / driven output`). For resistor pull-ups (`RESET_B` candidates), it holds LOW for 20 ms to catch any companion-MCU pins that tri-state/flip during hardware reset, then releases HIGH and monitors all pins for 500 ms with full edge logging and automatic 8N1 UART decoding to catch any boot/handshake packet (for TONEX Pedal `MIMXRT1011` and TONEX One+ Bluetooth `B0_07`/`EMC_41`).
- **Fixed both `v0.2.0` `MODE_RAIL` scan artifacts (`#32`):** Refreshes pre-candidate pin levels right before each candidate (eliminating repeated `FELL: SD_B1_04, SD_B1_05, EMC_*` lines) and skips any `LPI2C` bus containing the active candidate pin (eliminating false `NEW I2C LPI2C1 0x08` on `GPIO_AD_B1_01`).
- **Expanded `PROBE_MAX_RAILS` (`24 -> 40`):** Ensures both pull-down and pulled-HIGH phases test every candidate without truncation, and added Footswitch B (`AD_B1_05`), MIDI In (`SD_B0_05`), output mute (`AD_B0_03`), and ALT Blue LED (`AD_B1_03`) to profile `rail_skip` masks.

## v0.2.0 (2026-12-13)

- **Opt-in contention-guarded Rail / Reset Finder (`MODE_RAIL`, ABI v5, fw `0.3.0`):** Added an explicit opt-in button on Step 2 (Quiet listen) designed to find which `RT1061` pin powers or releases `RESET` on silent companion MCUs like full-size TONEX Pedal's front-panel `MIMXRT1011` (`125-204-1-04`).
  - Strictly excludes flash, SDRAM, USB, and profile-protected pins (`TONEX_PEDAL` skips coupled `SAI1` clocks `AD_B0_04/05`, `B0_01/13/14/15`, and `SD_B0_04`).
  - Tests each remaining external pull-down one by one at **minimum drive strength (`DSE = 1`, ~150-260 Ohm)** with a **20 us `SION` contention check**: if the pin fails to reach HIGH (hard-LOW / bus contention), it aborts immediately in 20 us (~1 uJ).
  - For clean resistor pull-downs (`PSR == 1`), holds HIGH at `DSE = 1` for 250 ms while monitoring every other watched pin (steady state changes + edge/burst counters for UART/SPI/clock wakes), all 20 ADC channels (`>= 200` count jumps), and newly ACKing `LPI2C1..4` devices (e.g. `GPIO_B0_00` waking `PCM1789 @ 0x4C`).
- **All-pairs open-drain I2C scan (`MODE_RAIL`):** Automatically checks every non-shorted pair of externally pulled-HIGH pins (beyond the 8 standard `LPI2C1..4` pairs) in strictly open-drain read-only mode to catch any non-standard or bit-banged I2C link.
- **Chunked SDP result reads (`RES_SIZE = 4468`):** `UsbBackend::try_collect` now uses `read_all()` so larger ABI v5 result blocks chunk cleanly over USB HID SDP.

## v0.1.9 (2026-12-13)

- **TONEX One+ dual verified rails (`GPIO_AD_B0_05` + `GPIO_AD_B0_00`):** Following `v0.1.8`'s discovery that nudging `GPIO_AD_B0_00` drives `GPIO_SD_B1_01` (`LPUART4_RX`) HIGH, the TONEX One+ Step 1 toggle now enables both `GPIO_AD_B0_05` and `GPIO_AD_B0_00` (both already proven safe by OpenRig running live on TONEX One+) so Bluetooth and/or 3.5 mm Type-A TRS MIDI hardware on the `GPIO_AD_B0_00` rail wakes up during Quiet listen and Controls and gets captured by the 8N1 UART/MIDI decoder.
- **Scan-order fix (`fw 0.2.3`, same `ABI 4`):** Runs the open-drain I2C scan **before** the pull/net-coupling sweep (while keeping the 3 ms recharge settle before sampling `init[]`), so floating codec power-down pins like `AK4619VN PDN` (`GPIO_B1_04`) are not transiently pulled low before the I2C ACK scan.
- **Updated `#32` & `#36` profiles:** Recorded `v0.1.8` confirmations (`GPIO_B0_00` as sole weak pull-down on TONEX Pedal, `B0_01 <-> B0_13` passively coupled, `GPIO_B1_09` raising `ADC1_IN9` to `3.29 V`, and `AD_B0_00 -> SD_B1_01` on TONEX One+).

## v0.1.8 (2026-12-13)

- **Input-only passive net-coupling matrix & 22k pull-down strength split (ABI v4, fw `0.2.2`):** Staying 100% in input mode (`GDIR = 0`, max ~150 uA internal pull resistors), Quiet listen now splits external pull-downs into **weak pull-downs** (flips HIGH against 22k PU, ~22k-68k - prime `EN`/`RESET`/strap input candidates) vs **strong pull-downs / driven LOW** (stays LOW even against 22k PU). It then steps each floating pad to 22k PU while holding the rest at 100k PD to detect passively coupled pin pairs (such as TONEX Pedal's coupled `SAI1` clocks) and nudges weak pull-down pads to see if any other watched pin reacts (e.g., companion MCU or Bluetooth module wake/status lines).
- **Automatic 8N1 UART & MIDI byte soft-decoder:** For any `SerialBurst` or `Serial` pin captured in Quiet listen, First press, or Controls, Pedal Probe now decodes 8N1 UART frames directly from the high-resolution edge timeline (testing normal and inverted polarity, verifying stop bits) and prints both hex bytes and human-readable MIDI (`Note On`, `Note Off`, `CC`, `PC`, `Clock`, `SysEx`) or ASCII summaries.
- **Fixed `GPIO_SD_B1_04`/`SD_B1_05` 1 us startup ghost edge (TONEX Pedal `#32`):** Added a 3 ms recharge settle after `scan_i2c_buses()` restores pull-ups (before sampling `init[p]`), and moved the rail settle (`80 ms` when an optional rail is enabled, `20 ms` otherwise) ahead of the pull scan so RC rails like TONEX One+ `GPIO_AD_B1_03` finish settling cleanly.
- **Filtered `AK4619VN` cyclic I2C auto-increment noise (TONEX One+ `#36`):** Read-only 16-byte I2C snapshots now detect cyclic register-pointer wraparounds (such as `AK4619VN`'s 21-register map where `pre[0..11] == post[5..16]`), labeling them `(auto-incrementing register pointer)` in Quiet listen instead of flagging false `CHANGED` diffs on every Controls step.
- **Updated profiles & USB IDs:** Recorded confirmed TONEX One+ `v0.1.7` controls (`Volume`, `Bass`, `Mid`, `Treble`, `ALT`, `Stomp`, BT pairing = `ALT + Stomp`), updated TONEX Pedal `LPI2C3 0x2C` and `EXT. CONTROL` notes, and added `1963:0068` (`IK Multimedia TONEX Pedal`) to USB discovery labels.

## v0.1.7 (2026-12-11)

- **Strictly read-only 16-byte raw I2C snapshots & change detection (ABI v3, fw `0.2.1`):** For every non-EEPROM I2C address that ACKs on an externally pulled-up `LPI2C1..4` bus (such as `0x2C` on `LPI2C3` on full-size TONEX Pedal, or `0x10` `AK4619VN` on TONEX One+), Pedal Probe now sends a pure open-drain read (`START -> (addr<<1 | 1) -> 16 bytes -> NACK -> STOP`, zero write bytes, bounded clock-stretch wait for MCU slaves) both before and after every Quiet/Controls window. Any byte change during a Controls step is flagged automatically as detected control activity.
- **Opt-in verified power-rail toggle on Step 1:** Added an explicit, logged checkbox on Step 1 for verified rail enables only:
  - **TONEX One+ (`#36` / `probe#1`):** `Power 3.3 V UI / knob / MIDI rail (GPIO_AD_B0_05)` (verified safe by `v0.1.6` confirming `AK4619VN` I2S Slave + ToneX One pull-down map), waking up the 4 knobs, `ALT` button, and 3.5 mm TRS MIDI optocoupler.
  - **TONEX Pedal (`#32`):** `Power EXT. CONTROL jack (GPIO_B1_09)` (OFF by default; `GPIO_AD_B0_05` remains strictly forbidden on TONEX Pedal).
- **Updated `#32` & `#36` profiles:** Recorded confirmed TONEX Pedal `MIDI DIN In = GPIO_SD_B0_05 (LPUART8_RX)`, `LPI2C3 0x2C`, and `32 MB` SDRAM; recorded confirmed TONEX One+ `AK4619VN @ 0x10` + `24Cxx @ 0x53` on `LPI2C2_ALT` and `32 MB` SDRAM.
- **Clean `.apk` Android release filename:** Ships as `OpenRig-Pedal-Probe-v0.1.7.apk` (dropping the `-android.<N>` suffix).

## v0.1.6 (2026-12-11)

- **Input-only external pull-up / pull-down classifier (ABI v2, fw `0.2.0`):** Quiet listen now briefly switches watched pads between the RT106x's weak 100k internal pull-down and 47k internal pull-up (strictly input mode, restoring every pad afterward) to separate real external pull-ups, external pull-downs, and floating pads. Helps spot active-LOW reset lines (such as a companion MCU reset) and unpowered rail enables.
- **Strictly read-only, open-drain I2C bus scan:** Automatically checks the 8 standard RT106x `LPI2C1..4` (primary & alt) pin pairs ONLY when both SCL and SDA stay high against a 100k internal pull-down, sending 7-bit read-only address pings (`0x08..0x77`, zero writes) to identify audio codecs (`AK4619VN`, `PCM1863`, `PCM1789`, `TLV320AIC3204`, `CS4272`, `WM8731`, etc.) and `24Cxx` EEPROMs.
- **Weak 47k internal pull-ups on floating pads during button steps:** During First Press and Controls windows, floating non-ADC pads are given a weak 47k internal pull-up so momentary buttons without external pull-up resistors (such as `ALT` or `Bluetooth` buttons on TONEX One+) register cleanly without ever driving any pin as an output.
- **Read-only DCD / SDRAM size detection in Flash Layout:** Walks the NXP ROM DCD header (if present in the first IVT) strictly in read-only mode to report DCD size and `SEMC_BR0` SDRAM size (e.g. 16 MB vs 32 MB) without ever returning raw firmware or DCD bytes.
- **Step 1 SDP stability fix:** Stopped reading `IOMUXC_GPR17` (`0x400AC044`) over SDP during Step 1, because the i.MX RT106x boot ROM leaves `IOMUXC_GPR` clock-gated in SDP mode and reading it triggered a bus fault / reset on pedals not held in forced boot mode.
- **Updated TONEX Pedal (#32) and TONEX One+ (#36) profiles:** Incorporated confirmed `PCM1863`/`PCM1789`/`24Cxx`, coupled `SAI1` pin notes (`AD_B0_05` safety note), and TONEX One+ HAB-open / stomp switch confirmations.

## v0.1.5 (2026-12-11)

- **Linux release packaging fix:** stopped embedding `CARGO_MANIFEST_DIR` in Linux prebuilt release binaries (`source_build() -> None`) and ordered `RUSTFLAGS` `--remap-path-prefix` broad → specific so `scan_paths.py` passes cleanly and Linux `x86_64` tarballs attach automatically to releases.

## v0.1.4 (2026-12-11)

- **Android support (arm64 APK over USB OTG):** native USB host SDP HID transport via `openrig-usb` (`OpenRigUsb`) with USB-OTG permission prompts, zero-permission USB VID:PID discovery (for TONEX Plug / non-RT106x devices), post-JUMP ROM report drain so the probe hands off cleanly on Android, Android native text dialogs (`TextField`), native Share Sheet export (`Share report`), DocumentsProvider access in Android's Files app, and responsive narrow-screen layout for phones & portrait tablets.
- **Linux release packaging & CI (`linux.yml`):** automated `OpenRig-Pedal-Probe-vX.Y.Z-linux-x86_64.tar.gz` + `.sha256` builds with bundled `99-openrig-pedal-probe.rules` udev rule.

## v0.1.3 (2026-12-11)

- **TONEX Plug discovery profile**: strictly listen-only profile (`drive_hi = 0`) for the battery-powered TONEX Plug (IK000202), with Plug-specific recovery/boot instructions and control presets (`Preset Up/Down`, `Volume +/-`, `Power`, headphone/input jack detect, Bluetooth).
- **Broader USB VID:PID discovery on Step 1** (Windows, macOS, Linux): when no i.MX RT106x SDP loader (`1FC9:0135`) is found, Pedal Probe now identifies other NXP boot ROMs (`1FC9:XXXX`), IK Multimedia devices (`1963:XXXX` normal firmware or IK DFU), and common non-NXP MCU bootloaders (STM32 DFU, Espressif, Nordic, GigaDevice, RP2040/2350) with product strings, and lets you save/share a discovery report right from Step 1 (also when secure boot is closed).
- **Read-only chip identity & boot-strap registers over SDP**: when connected to an open i.MX RT106x, reads public `USB_ANALOG_DIGPROG` (silicon rev), `OCOTP_CFG3` (speed grade & feature fuses, never unique chip IDs), `SRC_SBMR1`/`SRC_SBMR2` (boot straps & mode), and `IOMUXC_GPR17` (FlexRAM layout) before running any code.
- **Resting ADC levels in the report**: Quiet listen now saves deduplicated resting ADC readings (~3.3 V reference) so battery voltage dividers, resistor-ladder buttons, and jack-sense lines show up automatically.

## v0.1.2 (2026-12-11)

- **macOS support (universal Apple Silicon + Intel, macOS 11+):** native IOKit (`IOHIDDevice`) SDP HID transport (matching vendor-page `1FC9`, no Input Monitoring prompt needed) + automated universal `.dmg` and `.zip` GitHub Actions release builds (`macos.yml` + `macos-guard.yml`).
- **Linux support:** native `/dev/hidraw*` SDP HID transport with non-RT106x NXP PID detection.

## v0.1.1 (2026-12-10)

- **TONEX One+ discovery profile**: strictly listen-only profile (`drive_hi = 0`) for the TONEX One+ (USB-C, 3.5 mm TRS MIDI Type A, Bluetooth), with guided prompts to map the stomp switch, ALT button, TRS MIDI In, knobs, and any quiet-listen Bluetooth UART/SPI lines.
- **Non-RT106x NXP boot ROM detector**: if a pedal enters boot mode with a different NXP USB PID (`1FC9:XXXX` other than `0135`), Pedal Probe refuses to run incompatible code and displays the detected USB ID to share on GitHub.
- **Per-profile GitHub links**: TONEX Pedal points to issue #32, TONEX One+ points to OpenRig issues.

## v0.1.0 (2026-12-10)

First version: maps an i.MX RT pedal from RAM, read only.

- **Boot mode check**: finds the pedal in the boot ROM's serial downloader and checks that secure boot is open.
- **Quiet listen**: records what the pedal does on its own (pin levels at rest, signals from other chips), so later steps show only what you change. A stray touch is flagged and never hides a control.
- **The screen**: asks what the screen shows while the pedal's own software is off, a first clue to how it is driven.
- **First press**: one footswitch press checks the whole chain, against where it was reported.
- **Every control**: press or turn one control at a time; the app shows what moved ("was that you? which control?") with the pad, the GPIO bit or ADC input, and whether it looks like a clean switch, a bouncing contact, a knob, a short serial burst (such as 31,250 baud MIDI DIN or a companion-MCU packet), continuous serial data, or a clock. Keeps up to 256 edge timestamps per pin in the JSON report so serial/bus bursts can be inspected directly.
- **TONEX Pedal baseline (issue #32)**: pre-filled with the confirmed board, codec, flash (`W25Q128JV`), Footswitch B (`GPIO_AD_B1_05`), and `EXT. CONTROL` (`GPIO_B1_09` + `ADC1_IN09`) findings, plus guided tips for mapping MIDI DIN In (`H11L1`) and checking front-panel `MIMXRT1011` activity.
- **Flash layout**: chip ID, size, status registers, boot header, boot images and their sizes, and which 64 KB blocks are in use. The contents are never copied to the computer.
- **Report**: Markdown and JSON with findings only (and one-click "Show in folder" selecting the saved file), to attach to the GitHub issue.
- **ToneX One reference mode**: runs the same steps on a pedal OpenRig already knows and checks the probe finds every control where OpenRig's firmware reads it.

//! The pedals the probe knows how to guide: how to reach boot mode, what to listen on, and what
//! is already known about their controls.

use crate::pads::{ADC_ALL, WATCH_ALL};

/// Where a control shows up: a GPIO bit (pin index port * 32 + bit) or an ADC channel index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Signal {
    Pin(usize),
    Adc(usize),
}

/// A control whose wiring is already known (reference pedal) or was reported by someone.
#[derive(Clone, Copy, Debug)]
pub struct Known {
    pub name: &'static str,
    /// Every signal listed must show up for the control to count as matched.
    pub signals: &'static [Signal],
}

/// Flash chips seen on a pedal, as (JEDEC ID as the probe reports it, chip name).
pub type FlashSeen = (u32, &'static str);

#[derive(Debug)]
pub struct Profile {
    pub id: &'static str,
    pub name: &'static str,
    /// Steps to power up in the boot ROM's serial downloader.
    pub boot_steps: &'static [&'static str],
    /// The one control to press first, to check the whole chain works.
    pub sanity: &'static str,
    /// The sanity control's name.
    pub sanity_name: &'static str,
    /// What is known about the sanity control (empty if nothing).
    pub sanity_known: &'static [Signal],
    /// Where `sanity_known` comes from, shown next to the result.
    pub sanity_source: &'static str,
    pub has_screen: bool,
    /// Apply weak 47k internal pull-ups to floating non-ADC pads during button steps.
    /// Disabled on battery-powered devices where floating pads can trigger power-off lines.
    pub float_pullup: bool,
    /// Names offered when labelling a control (free text is always possible too).
    pub control_names: &'static [&'static str],
    /// Controls OpenRig already knows: a reference run checks the probe finds each of them.
    pub known: &'static [Known],
    /// Heading for `reported_hardware` (e.g. "Known so far (issue #32)" or "Hardware notes").
    pub hardware_title: &'static str,
    /// Hardware facts already reported by the community (shown in the app & report; never drives pins).
    pub reported_hardware: &'static [&'static str],
    /// Controls already reported by the community (checked against findings without making this a reference profile).
    pub reported_controls: &'static [Known],
    /// Optional profile-specific tip shown on the Controls step.
    pub controls_hint: &'static str,
    /// Where to attach or post the saved report for this pedal.
    pub issue_url: &'static str,
    pub issue_label: &'static str,
    pub watch: [u32; 4],
    pub adc_mask: u32,
    /// Pads driven high before listening: only on a reference pedal, where OpenRig's own firmware
    /// does the same (a knob power rail).
    pub drive_hi: [u32; 4],
    pub drive_note: &'static str,
    /// Optional verified rail enable pad(s) the user can toggle on Step 1 (never set for unknown pins).
    pub optional_drive_hi: [u32; 4],
    pub optional_drive_default: bool,
    pub optional_drive_label: &'static str,
    pub optional_drive_note: &'static str,
    /// Pins that MUST NEVER be tested even in the opt-in `MODE_RAIL` contention-guarded sweep
    /// (e.g. coupled SAI1 clocks, MIDI TX, boot straps).
    pub rail_skip: [u32; 4],
    /// Run Phase 2 active-LOW pulls on externally pulled-HIGH pins in `MODE_RAIL`.
    /// Disabled on battery-powered devices where pulled-HIGH power-hold lines would turn the unit off.
    pub rail_reset_scan: bool,
    pub flash_seen: &'static [FlashSeen],
}

impl Profile {
    pub fn is_reference(&self) -> bool {
        !self.known.is_empty()
    }
}

pub const TONEX_PEDAL: Profile = Profile {
    id: "tonex-pedal",
    name: "TONEX Pedal (full size)",
    boot_steps: &[
        "Unplug the pedal's power supply. Leave everything else as it is.",
        "Connect the pedal's USB port to this computer.",
        "Hold footswitch B down and plug the power supply back in.",
        "Keep holding B for two seconds, then let go. The pedal stays dark: that's expected, it's waiting for this app.",
    ],
    sanity: "Press footswitch B once and let go.",
    sanity_name: "Footswitch B",
    sanity_known: &[Signal::Pin(21)],
    sanity_source: "reported in issue #32",
    has_screen: true,
    float_pullup: true,
    control_names: &[
        "Footswitch B",
        "EXT. CONTROL (expression / switch)",
        "MIDI DIN In (send MIDI)",
        "Footswitch A",
        "Footswitch C",
        "Gain", "Bass", "Mid", "Treble", "Volume",
        "Model / Preset encoder", "Parameter encoder", "Alt / Parameter encoder (push)",
        "Front-panel button",
    ],
    known: &[],
    hardware_title: "Known so far (issue #32)",
    reported_hardware: &[
        "Main PCB 125-202-1-12: MIMXRT1061 @ 600 MHz, 32 MB SDRAM (SEMC_BR0 0x8000001B), 16 MB QSPI Flash (W25Q128JV-IM), USB PID 1963:0068",
        "Audio & I2C: LPI2C2 (B0_04/05) hosts TI PCM1863 ADC (0x4A), TI PCM1789 DAC (0x4C, RST B0_00 - sole weak 22k-68k pull-down), 24Cxx EEPROM (0x53); LPI2C3 (AD_B1_07/06) hosts 0x2C (steady [00 80 00 80 ...])",
        "MIDI DIN In confirmed: GPIO_SD_B0_05 (LPUART8_RX); paired with GPIO_SD_B0_04 (LPUART8_TX)",
        "Coupled SAI1 pins: B0_13 <-> B0_01 (MCLK, passively confirmed), B0_14 <-> AD_B0_04 (WCLK / Footswitch B), B0_15 <-> AD_B0_05 (BCLK - never drive AD_B0_05 as output)",
        "Front-panel PCB 125-204-1-04: NXP MIMXRT1011DAE5A + 2 MB W25Q16JV flash + 12x 74HC595 drivers over 20-pin FFC; GPIO_B1_09 raises EXT. CONTROL ADC1_IN9 (AD_B1_04) to 3.29 V",
    ],
    reported_controls: &[
        Known { name: "Footswitch B", signals: &[Signal::Pin(21)] },
        Known { name: "MIDI DIN In", signals: &[Signal::Pin(64 + 17)] },
        Known { name: "EXT. CONTROL", signals: &[Signal::Pin(32 + 25), Signal::Adc(9)] },
    ],
    controls_hint: "TONEX Pedal v0.1.9: Quiet listen keeps I2C scanning clean before the input-only net-coupling pass, and Controls automatically decode 8N1 UART / MIDI DIN bytes (try sending a MIDI note into MIDI DIN In or sweeping a TRS expression pedal on EXT. CONTROL).",
    issue_url: "https://github.com/askitcommv-bit/openrig-tonex-one/issues/32",
    issue_label: "issue #32 on GitHub",
    watch: WATCH_ALL,
    adc_mask: ADC_ALL,
    drive_hi: [0; 4],
    drive_note: "",
    optional_drive_hi: [0, 1 << 25, 0, 0], // GPIO_B1_09 (EXT. CONTROL power, verified in #32; NEVER AD_B0_05!)
    optional_drive_default: false,
    optional_drive_label: "Power EXT. CONTROL jack (GPIO_B1_09 - verified in #32)",
    optional_drive_note: "Leave OFF for normal runs; enable only when testing an expression pedal plugged into EXT. CONTROL.",
    // Strictly skip coupled SAI1 pins (B0_01/13/14/15, AD_B0_04/05), Footswitch B (AD_B1_05), and MIDI DIN (SD_B0_04/05).
    rail_skip: [(1 << 4) | (1 << 5) | (1 << 21), (1 << 1) | (1 << 13) | (1 << 14) | (1 << 15), (1 << 16) | (1 << 17), 0],
    rail_reset_scan: true,
    flash_seen: &[
        (0x0018_40EF, "Winbond W25Q128JV-IQ (16 MB)"),
        (0x0018_70EF, "Winbond W25Q128JV-IM (16 MB)"),
    ],
};

/// The ToneX One, whose wiring OpenRig's firmware already uses: running the probe on it checks
/// the probe finds what is known to be there.
pub const TONEX_ONE: Profile = Profile {
    id: "tonex-one",
    name: "ToneX One (reference)",
    boot_steps: &[
        "Unplug the pedal's USB-C cable.",
        "Hold the stomp switch down and plug the USB-C cable back in.",
        "Let go after two seconds. The lights stay off: that's expected, it's waiting for this app.",
    ],
    sanity: "Press the stomp switch once and let go.",
    sanity_name: "Stomp switch",
    sanity_known: &[Signal::Pin(32 + 24), Signal::Pin(4)],
    sanity_source: "what OpenRig's firmware reads",
    has_screen: false,
    float_pullup: true,
    control_names: &["Stomp switch", "ALT button", "Bass", "Mid", "Treble", "Volume"],
    known: &[
        Known { name: "Stomp switch", signals: &[Signal::Pin(32 + 24), Signal::Pin(4)] },
        Known { name: "ALT button", signals: &[Signal::Pin(64 + 4)] },
        Known { name: "Bass", signals: &[Signal::Adc(10)] },
        Known { name: "Mid", signals: &[Signal::Adc(9)] },
        Known { name: "Treble", signals: &[Signal::Adc(3)] },
        Known { name: "Volume", signals: &[Signal::Adc(4)] },
    ],
    hardware_title: "",
    reported_hardware: &[],
    reported_controls: &[],
    controls_hint: "",
    issue_url: "https://github.com/askitcommv-bit/openrig-tonex-one/issues/32",
    issue_label: "issue #32 on GitHub",
    watch: WATCH_ALL,
    adc_mask: ADC_ALL,
    drive_hi: [1 << 5, 0, 0, 0],
    drive_note: "Switches the knobs' power on (GPIO_AD_B0_05), as OpenRig's firmware does.",
    optional_drive_hi: [0; 4],
    optional_drive_default: false,
    optional_drive_label: "",
    optional_drive_note: "",
    rail_skip: [(1 << 4) | (1 << 5), (1 << 1) | (1 << 13) | (1 << 24), 1 << 4, 0],
    rail_reset_scan: true,
    flash_seen: &[(0x0018_70EF, "Winbond W25Q128JV-IM (16 MB)")],
};

/// The TONEX One+ (with 3.5 mm TRS MIDI and Bluetooth): strictly listen-only discovery mode.
pub const TONEX_ONE_PLUS: Profile = Profile {
    id: "tonex-one-plus",
    name: "TONEX One+",
    boot_steps: &[
        "Unplug both the USB-C cable and the 9V power supply from the pedal.",
        "Hold the stomp switch down and plug the USB-C cable (or 9V power + USB-C) back in.",
        "Keep holding the stomp switch for two seconds, then let go. The lights stay off (or ALT glows blue): waiting for this app.",
    ],
    sanity: "Press the stomp switch once and let go.",
    sanity_name: "Stomp switch",
    sanity_known: &[Signal::Pin(32 + 24), Signal::Pin(4)],
    sanity_source: "confirmed in issue #36",
    has_screen: false,
    float_pullup: true,
    control_names: &[
        "Stomp switch",
        "ALT button",
        "TRS MIDI In (send MIDI)",
        "Bass",
        "Mid",
        "Treble",
        "Volume",
        "Bluetooth / extra button",
    ],
    known: &[],
    hardware_title: "Known so far (issue #36)",
    reported_hardware: &[
        "MIMXRT1061 (HAB open), 32 MB SDRAM (SEMC_BR0 0x8000001B), 16 MB Winbond W25Q128JV-IM flash",
        "Audio & I2C confirmed: LPI2C2_ALT (SD_B1_11/10) hosts AK4619VN audio codec (0x10) + 24Cxx EEPROM (0x53) - same as original ToneX One",
        "Core controls confirmed 1-to-1 with ToneX One: Stomp (B1_08 + AD_B0_04), ALT (SD_B1_04), Volume (ADC1_IN4), Bass (ADC1_IN10), Mid (ADC1_IN9), Treble (ADC1_IN3), BT pair (ALT + Stomp)",
        "v0.1.8 breakthrough: nudging GPIO_AD_B0_00 (aux/analog rail enable) drove GPIO_SD_B1_01 (LPUART4_RX) HIGH! v0.1.9 enables both AD_B0_05 and AD_B0_00 to wake the Bluetooth / Type-A TRS MIDI hardware",
    ],
    reported_controls: &[
        Known { name: "Stomp switch", signals: &[Signal::Pin(32 + 24), Signal::Pin(4)] },
        Known { name: "ALT button", signals: &[Signal::Pin(64 + 4)] },
        Known { name: "Volume", signals: &[Signal::Adc(4)] },
        Known { name: "Bass", signals: &[Signal::Adc(10)] },
        Known { name: "Mid", signals: &[Signal::Adc(9)] },
        Known { name: "Treble", signals: &[Signal::Adc(3)] },
    ],
    controls_hint: "TONEX One+ v0.1.9: Step 1 now enables both verified rails (GPIO_AD_B0_05 + GPIO_AD_B0_00) so LPUART4 (SD_B1_00/01) Bluetooth or 3.5 mm Type-A TRS MIDI hardware wakes up. Run Quiet listen (to catch any Bluetooth boot UART) and send MIDI notes/CC into the Type-A TRS MIDI In jack!",
    issue_url: "https://github.com/askitcommv-bit/openrig-tonex-one/issues/36",
    issue_label: "issue #36 on GitHub",
    watch: WATCH_ALL,
    adc_mask: ADC_ALL,
    drive_hi: [0; 4],
    drive_note: "",
    optional_drive_hi: [(1 << 5) | (1 << 0), 0, 0, 0], // GPIO_AD_B0_05 (3.3V UI/Pot) + GPIO_AD_B0_00 (aux/analog rail, verified safe on One+)
    optional_drive_default: true,
    optional_drive_label: "Power 3.3 V UI + aux rails (GPIO_AD_B0_05 + GPIO_AD_B0_00)",
    optional_drive_note: "Both rails are already driven by OpenRig on TONEX One+. Wakes the 4 knobs, ALT button, and the LPUART4 (SD_B1_01) Bluetooth / TRS MIDI rail discovered in v0.1.8.",
    // Skip mute (AD_B0_03), boot/stomp (AD_B0_04/05, B1_08), ALT (SD_B1_04), ALT Blue LED (AD_B1_03), and SAI MCLK (B0_01/13).
    rail_skip: [(1 << 3) | (1 << 4) | (1 << 5) | (1 << 19), (1 << 1) | (1 << 13) | (1 << 24), 1 << 4, 0],
    rail_reset_scan: true,
    flash_seen: &[
        (0x0018_40EF, "Winbond W25Q128JV-IQ (16 MB)"),
        (0x0018_70EF, "Winbond W25Q128JV-IM (16 MB)"),
    ],
};

/// The TONEX Plug (pocket battery-powered headphone amp with Bluetooth): strictly listen-only discovery mode.
pub const TONEX_PLUG: Profile = Profile {
    id: "tonex-plug",
    name: "TONEX Plug",
    boot_steps: &[
        "Unplug the USB-C cable and power the TONEX Plug completely off (hold Power until the LEDs go dark, then wait 10 seconds).",
        "Hold Volume+, Preset Up, and Power together for at least 5 seconds until the center LED glows solid blue (or stays dark), then plug the USB-C cable into this computer.",
        "If this app detects an IK Multimedia USB device instead of the NXP boot loader, unplug USB, power off, and try holding Preset Up (or Volume+) while plugging in USB-C.",
    ],
    sanity: "Press Preset Up once and let go.",
    sanity_name: "Preset Up",
    sanity_known: &[Signal::Pin(2)],
    sanity_source: "reported in issue #148",
    has_screen: false,
    float_pullup: false,
    control_names: &[
        "Preset Up",
        "Preset Down",
        "Volume +",
        "Volume -",
        "Power",
        "Headphone jack (plug / unplug)",
    ],
    known: &[],
    hardware_title: "Known so far (issue #148)",
    reported_hardware: &[
        "PCB IK202-202-1-04: MIMXRT1061DVL6B @ 528 MHz (HAB open), 32 MB ESMT SDRAM (SEMC_BR0 0x8000001B), 16 MB Winbond W25Q128JVSM flash, USB PID 1963:00D5",
        "I2C LPI2C2_ALT (SD_B1_11/10) confirmed: Dialog DA7218 codec + Class-G HP amp (0x1A, CHIP_ID 0x23/0x39/0x04), 24C128 EEPROM (0x53), TI BQ27220 fuel gauge (0x55)",
        "Power, BT & UI: TI BQ25185 charger (GPIO_EMC_26 STAT), PAM2306DAA dual buck, TI OPA1679 op-amp, CYBT-343026-01 BT (8-pin cluster AD_B0_14/15, AD_B1_07, B0_10/14/15, B1_14/15), 5 side buttons (BT pairing = Vol+ & Vol-), fixed 2-wire 1/4\" plug",
        "Buttons (v0.2.11, fw 0.3.8): Preset Up = GPIO_AD_B0_02, Volume + = GPIO_B0_07, Power = GPIO_B1_08 (all NC-to-GND, open when pressed -> active-HIGH with 47k PU on pull-downs); GPIO2 B0 (00..15) holds the floating shutdown pin; v0.2.11 adds 180 ms RC settle (silencing CYBT/analog false edges) + read-only GPIO5/SNVS watching + Pull-downs + safe float (skip B0) mode",
    ],
    reported_controls: &[
        Known { name: "Preset Up", signals: &[Signal::Pin(2)] },
        Known { name: "Volume +", signals: &[Signal::Pin(39)] },
        Known { name: "Power", signals: &[Signal::Pin(56)] },
    ],
    controls_hint: "TONEX Plug tip: Preset Up (GPIO_AD_B0_02), Volume + (GPIO_B0_07), and Power (GPIO_B1_08) are confirmed NC-to-GND buttons. Use 'Pull-downs (NC buttons, safe)' or 'Pull-downs + safe float (skip B0)' (180 ms RC settle silences CYBT startup noise; read-only GPIO5/SNVS WAKEUP & ONOFF are watched automatically).",
    issue_url: "https://github.com/askitcommv-bit/openrig-tonex-one/issues/148",
    issue_label: "issue #148 on GitHub",
    watch: WATCH_ALL,
    adc_mask: ADC_ALL,
    drive_hi: [0; 4],
    drive_note: "",
    optional_drive_hi: [1 << 0, 0, 0, 0], // GPIO_AD_B0_00 (sole weak pull-down; same aux rail pin as TONEX One+)
    optional_drive_default: false,
    optional_drive_label: "Try candidate aux rail (GPIO_AD_B0_00 - sole weak pull-down)",
    optional_drive_note: "OFF by default. Confirmed safe in v0.2.3: raises ADC1_IN8 (GPIO_AD_B1_03) from ~0.00 V to ~1.30 V. Try Step 3 with this checked to see if buttons or audio wake.",
    rail_skip: [0; 4],
    rail_reset_scan: false,
    flash_seen: &[
        (0x0018_40EF, "Winbond W25Q128JV-IQ (16 MB)"),
        (0x0018_70EF, "Winbond W25Q128JV-IM (16 MB)"),
    ],
};

pub const ALL: [&Profile; 4] = [&TONEX_PEDAL, &TONEX_ONE_PLUS, &TONEX_PLUG, &TONEX_ONE];

pub fn by_id(id: &str) -> &'static Profile {
    ALL.into_iter().find(|p| p.id == id).unwrap_or(&TONEX_PEDAL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_listen_on_every_known_signal_and_never_on_a_driven_pad() {
        for p in ALL {
            for k in p
                .known
                .iter()
                .chain(p.reported_controls.iter())
                .flat_map(|k| k.signals)
                .chain(p.sanity_known)
            {
                match *k {
                    Signal::Pin(i) => assert!(p.watch[i / 32] & (1 << (i % 32)) != 0, "{} pin {i}", p.id),
                    Signal::Adc(c) => assert!(p.adc_mask & (1 << c) != 0, "{} adc {c}", p.id),
                }
            }
            assert!(p.drive_hi.iter().all(|d| *d == 0) || p.is_reference(), "only reference pedals drive pads");
            assert_eq!(by_id(p.id).id, p.id);
        }
        assert_eq!(by_id("nope").id, TONEX_PEDAL.id);
        assert_eq!(by_id("tonex-one-plus").id, TONEX_ONE_PLUS.id);
        assert!(!TONEX_ONE_PLUS.is_reference());
        assert_eq!(TONEX_ONE_PLUS.drive_hi, [0; 4]);
        assert!(!TONEX_ONE_PLUS.has_screen);
        // Critical safety guard: AD_B0_05 is coupled to SAI1_BCLK on full-size TONEX Pedal.
        assert_eq!(TONEX_PEDAL.drive_hi[0] & (1 << 5), 0);
        assert_eq!(TONEX_PEDAL.optional_drive_hi[0] & (1 << 5), 0);
        assert_ne!(TONEX_PEDAL.rail_skip[0] & (1 << 5), 0);
        assert_ne!(TONEX_PEDAL.rail_skip[0] & (1 << 4), 0);
        assert_ne!(TONEX_PEDAL.rail_skip[1] & (1 << 15), 0);
        assert_ne!(TONEX_PEDAL.rail_skip[1] & (1 << 14), 0);
        assert_ne!(TONEX_PEDAL.rail_skip[2] & (1 << 16), 0);
        assert!(!TONEX_PEDAL.optional_drive_default);
        assert_eq!(TONEX_PLUG.optional_drive_hi, [1 << 0, 0, 0, 0]);
        assert!(!TONEX_PLUG.optional_drive_default);
        assert!(!TONEX_PLUG.rail_reset_scan);
        assert!(TONEX_PEDAL.rail_reset_scan);
        assert!(TONEX_ONE.rail_reset_scan);
        assert!(TONEX_ONE_PLUS.rail_reset_scan);
        assert_eq!(by_id("tonex-plug").id, TONEX_PLUG.id);
        assert!(!TONEX_PLUG.is_reference());
        assert_eq!(TONEX_PLUG.drive_hi, [0; 4]);
        assert!(!TONEX_PLUG.has_screen);
        assert!(!TONEX_PLUG.float_pullup);
        assert!(TONEX_PEDAL.float_pullup);
        assert!(TONEX_ONE.float_pullup);
        assert!(TONEX_ONE_PLUS.float_pullup);
    }
}

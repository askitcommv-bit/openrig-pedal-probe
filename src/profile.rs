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
    /// Names offered when labelling a control (free text is always possible too).
    pub control_names: &'static [&'static str],
    /// Controls OpenRig already knows: a reference run checks the probe finds each of them.
    pub known: &'static [Known],
    pub watch: [u32; 4],
    pub adc_mask: u32,
    /// Pads driven high before listening: only on a reference pedal, where OpenRig's own firmware
    /// does the same (a knob power rail).
    pub drive_hi: [u32; 4],
    pub drive_note: &'static str,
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
    control_names: &[
        "Footswitch A", "Footswitch B", "Footswitch C",
        "Gain", "Volume", "Bass", "Mid", "Treble", "Presence", "Depth",
        "Main knob", "Main knob (push)", "Button", "Expression pedal", "Ext switch",
    ],
    known: &[],
    watch: WATCH_ALL,
    adc_mask: ADC_ALL,
    drive_hi: [0; 4],
    drive_note: "",
    flash_seen: &[],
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
    control_names: &["Stomp switch", "ALT button", "Bass", "Mid", "Treble", "Volume"],
    known: &[
        Known { name: "Stomp switch", signals: &[Signal::Pin(32 + 24), Signal::Pin(4)] },
        Known { name: "ALT button", signals: &[Signal::Pin(64 + 4)] },
        Known { name: "Bass", signals: &[Signal::Adc(10)] },
        Known { name: "Mid", signals: &[Signal::Adc(9)] },
        Known { name: "Treble", signals: &[Signal::Adc(3)] },
        Known { name: "Volume", signals: &[Signal::Adc(4)] },
    ],
    watch: WATCH_ALL,
    adc_mask: ADC_ALL,
    drive_hi: [1 << 5, 0, 0, 0],
    drive_note: "Switches the knobs' power on (GPIO_AD_B0_05), as OpenRig's firmware does.",
    flash_seen: &[(0x0018_70EF, "Winbond W25Q128JV-IM (16 MB)")],
};

pub const ALL: [&Profile; 2] = [&TONEX_PEDAL, &TONEX_ONE];

pub fn by_id(id: &str) -> &'static Profile {
    ALL.into_iter().find(|p| p.id == id).unwrap_or(&TONEX_PEDAL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_listen_on_every_known_signal_and_never_on_a_driven_pad() {
        for p in ALL {
            for k in p.known.iter().flat_map(|k| k.signals).chain(p.sanity_known) {
                match *k {
                    Signal::Pin(i) => assert!(p.watch[i / 32] & (1 << (i % 32)) != 0, "{} pin {i}", p.id),
                    Signal::Adc(c) => assert!(p.adc_mask & (1 << c) != 0, "{} adc {c}", p.id),
                }
            }
            assert!(p.drive_hi.iter().all(|d| *d == 0) || p.is_reference(), "only reference pedals drive pads");
            assert_eq!(by_id(p.id).id, p.id);
        }
        assert_eq!(by_id("nope").id, TONEX_PEDAL.id);
    }
}

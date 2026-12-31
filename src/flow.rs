//! The guided session: which step comes next, what each probe run found, and what the user said
//! about it. No drawing and no USB here, so all of it is testable.

use crate::abi::{self, Ctrl};
use crate::analysis::{self, Activity, Baseline, ExtraI2cFinding, I2cBusFinding, I2cPeekFinding, NetCoupling, PullMap, RailFinding};
use crate::flash::FlashLayout;
use crate::profile::Profile;
use crate::sdp::{ChipInfo, UsbHint};
use crate::worker::RunOut;

pub const QUIET_MS: u32 = 3000;
pub const SANITY_MS: u32 = 4000;
pub const CONTROL_MS: u32 = 5000;
/// Level changes kept per pin and step in the report (enough to inspect MIDI or MCU packet edges).
const TIMELINE_MAX: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Connect,
    Quiet,
    Screen,
    Sanity,
    Controls,
    Flash,
    Report,
}

impl Step {
    pub fn title(self) -> &'static str {
        match self {
            Step::Connect => "Boot mode",
            Step::Quiet => "Quiet listen",
            Step::Screen => "The screen",
            Step::Sanity => "First press",
            Step::Controls => "Every control",
            Step::Flash => "Flash layout",
            Step::Report => "Report",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScreenAnswer {
    Dark,
    LitBlank,
    ShowsImage,
    Other(String),
}

impl ScreenAnswer {
    pub fn label(&self) -> String {
        match self {
            ScreenAnswer::Dark => "Dark, no light at all".into(),
            ScreenAnswer::LitBlank => "Lit (backlight on) but blank".into(),
            ScreenAnswer::ShowsImage => "Still shows an image or text".into(),
            ScreenAnswer::Other(s) => format!("Other: {s}"),
        }
    }
}

/// A control the user named, with what the probe saw when they used it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Finding {
    pub name: String,
    /// False when nothing showed up for it (the control may need power the pedal's firmware
    /// switches on).
    pub detected: bool,
    pub activity: Activity,
    /// Level changes of each pin: (pin index, [(ms, high)]).
    pub timelines: Vec<(usize, Vec<(f64, bool)>)>,
}

/// A capture waiting for "was that you?".
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub activity: Activity,
    pub timelines: Vec<(usize, Vec<(f64, bool)>)>,
}

/// The state of a known control in a reference run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    NotYet,
    Found,
    /// Named, but on other signals than expected.
    Different,
}

/// Which pads receive internal 47k pull-ups during Step 3 / Step 4 button capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatPullupMode {
    /// Apply internal 47k pull-ups ONLY to external pull-down / NC-to-GND pads (zero floating pads
    /// touched; safe on battery boards and catches normally-closed-to-GND buttons that open when pressed).
    PullDowns,
    /// Apply 47k pull-ups to all external pull-down / NC-to-GND pads PLUS floating pads on GPIO1,
    /// GPIO2 B1 (16..31), GPIO3, and GPIO4 (skips ONLY floating GPIO2 B0 00..15, which holds the
    /// TONEX Plug battery shutdown line).
    PullDownsAndSafeFloat,
    /// Do not enable internal pull-ups on floating or pull-down pins (listen-only).
    Off,
    /// Enable internal 47k pull-ups on all floating pins (excluding GPIO1 ADC pads on knobbed pedals).
    All,
    /// Enable internal 47k pull-ups only on floating pins belonging to GPIO port `0..4` (GPIO1..4).
    Port(usize),
    /// Enable internal 47k pull-ups only on floating pins matching a specific bitmask on `port`.
    PortMask { port: usize, mask: u32 },
}

impl FloatPullupMode {
    pub const GPIO2_B0: FloatPullupMode = FloatPullupMode::PortMask { port: 1, mask: 0x0000_FFFF };
    pub const GPIO2_B0_06: FloatPullupMode = FloatPullupMode::PortMask { port: 1, mask: 1 << 6 };
    pub const GPIO2_B0_08: FloatPullupMode = FloatPullupMode::PortMask { port: 1, mask: 1 << 8 };
    pub const GPIO2_B0_12: FloatPullupMode = FloatPullupMode::PortMask { port: 1, mask: 1 << 12 };
    pub const GPIO2_B0_01_13: FloatPullupMode = FloatPullupMode::PortMask { port: 1, mask: (1 << 1) | (1 << 13) };
    pub const GPIO2_B1_LO: FloatPullupMode = FloatPullupMode::PortMask { port: 1, mask: 0x00FF_0000 };
    pub const GPIO2_B1_HI: FloatPullupMode = FloatPullupMode::PortMask { port: 1, mask: 0xFF00_0000 };

    pub const ALL_CHOICES: [FloatPullupMode; 15] = [
        FloatPullupMode::PullDowns,
        FloatPullupMode::PullDownsAndSafeFloat,
        FloatPullupMode::GPIO2_B0_06,
        FloatPullupMode::GPIO2_B0_08,
        FloatPullupMode::GPIO2_B0_12,
        FloatPullupMode::GPIO2_B0_01_13,
        FloatPullupMode::Off,
        FloatPullupMode::GPIO2_B0,
        FloatPullupMode::GPIO2_B1_LO,
        FloatPullupMode::GPIO2_B1_HI,
        FloatPullupMode::Port(0),
        FloatPullupMode::Port(1),
        FloatPullupMode::Port(2),
        FloatPullupMode::Port(3),
        FloatPullupMode::All,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FloatPullupMode::PullDowns => "Pull-downs (NC buttons, safe)",
            FloatPullupMode::PullDownsAndSafeFloat => "Pull-downs + safe float (skip B0)",
            FloatPullupMode::PortMask { port: 1, mask: 0x0000_0040 } => "B0_06 only",
            FloatPullupMode::PortMask { port: 1, mask: 0x0000_0100 } => "B0_08 only",
            FloatPullupMode::PortMask { port: 1, mask: 0x0000_1000 } => "B0_12 only",
            FloatPullupMode::PortMask { port: 1, mask: 0x0000_2002 } => "B0_01+13 only",
            FloatPullupMode::Off => "Off (listen only)",
            FloatPullupMode::All => "All floating",
            FloatPullupMode::Port(0) => "GPIO1 (AD_B0/B1)",
            FloatPullupMode::Port(1) => "GPIO2 (all B0/B1)",
            FloatPullupMode::Port(2) => "GPIO3 (SD_B/EMC)",
            FloatPullupMode::Port(3) => "GPIO4 (EMC00..31)",
            FloatPullupMode::PortMask { port: 1, mask: 0x0000_FFFF } => "GPIO2 B0 (00..15)",
            FloatPullupMode::PortMask { port: 1, mask: 0x00FF_0000 } => "GPIO2 B1 lo (00..07)",
            FloatPullupMode::PortMask { port: 1, mask: 0xFF00_0000 } => "GPIO2 B1 hi (08..15)",
            FloatPullupMode::Port(_) | FloatPullupMode::PortMask { .. } => "Port slice",
        }
    }
}

pub struct Session {
    pub profile: &'static Profile,
    pub step: Step,
    pub hab: Option<u32>,
    /// Public i.MX RT106x identification and boot-strap registers (read over SDP when HAB is open).
    pub chip: Option<ChipInfo>,
    /// Non-RT106x relevant USB device seen on Step 1 (other NXP, IK Multimedia, or another MCU bootloader).
    pub usb_hint: Option<UsbHint>,
    pub cpu_hz: Option<u32>,
    pub probe_fw: Option<u32>,
    pub sample_rate: Option<f64>,
    pub baseline: Option<Baseline>,
    pub pull_map: Option<PullMap>,
    pub net_couplings: Vec<NetCoupling>,
    pub i2c_buses: Vec<I2cBusFinding>,
    pub i2c_peeks: Vec<I2cPeekFinding>,
    pub extra_i2c: Vec<ExtraI2cFinding>,
    pub rail_findings: Vec<RailFinding>,
    /// True once a 0-pin `MODE_RAIL` dry run returned cleanly over USB.
    pub rail_dry_run_ok: bool,
    /// Whether the profile's optional verified rail enable (`optional_drive_hi`) is active.
    pub optional_drive: bool,
    /// Selected floating-pin pull-up mode for Step 3 / Step 4 button capture.
    pub float_pullup_mode: FloatPullupMode,
    /// What moved on its own during the quiet listen.
    pub quiet: Option<Activity>,
    pub screen: Option<ScreenAnswer>,
    pub sanity: Option<Activity>,
    pub candidate: Option<Candidate>,
    pub findings: Vec<Finding>,
    /// Captures the user said weren't them.
    pub not_me: Vec<Activity>,
    pub flash: Option<FlashLayout>,
    pub notes: String,
    /// A run found the watchdog locked, so a hang would have needed a power cycle.
    pub no_watchdog: bool,
    seq: u32,
}

impl Session {
    pub fn new(profile: &'static Profile, seq_start: u32) -> Session {
        Session {
            profile,
            step: Step::Connect,
            hab: None,
            chip: None,
            usb_hint: None,
            cpu_hz: None,
            probe_fw: None,
            sample_rate: None,
            baseline: None,
            pull_map: None,
            net_couplings: Vec::new(),
            i2c_buses: Vec::new(),
            i2c_peeks: Vec::new(),
            extra_i2c: Vec::new(),
            rail_findings: Vec::new(),
            rail_dry_run_ok: false,
            optional_drive: profile.optional_drive_default,
            float_pullup_mode: if profile.float_pullup { FloatPullupMode::All } else { FloatPullupMode::PullDowns },
            quiet: None,
            screen: None,
            sanity: None,
            candidate: None,
            findings: Vec::new(),
            not_me: Vec::new(),
            flash: None,
            notes: String::new(),
            no_watchdog: false,
            seq: seq_start,
        }
    }

    pub fn steps(&self) -> Vec<Step> {
        let mut s = vec![Step::Connect, Step::Quiet];
        if self.profile.has_screen {
            s.push(Step::Screen);
        }
        s.extend([Step::Sanity, Step::Controls, Step::Flash, Step::Report]);
        s
    }

    pub fn done(&self, step: Step) -> bool {
        match step {
            Step::Connect => self.hab == Some(crate::sdp::HAB_OPEN),
            Step::Quiet => self.baseline.is_some(),
            Step::Screen => self.screen.is_some(),
            Step::Sanity => self.sanity.as_ref().is_some_and(|a| !a.is_empty()),
            Step::Controls => !self.findings.is_empty(),
            Step::Flash => self.flash.is_some(),
            Step::Report => false,
        }
    }

    /// A step can be opened once the pedal is ready and, for anything that compares against it,
    /// the quiet listen is done. Report is also open if Step 1 already identified a non-RT106x USB
    /// device or a closed-HAB chip, so that discovery can be saved and shared immediately.
    pub fn can_open(&self, step: Step) -> bool {
        match step {
            Step::Connect => true,
            Step::Quiet | Step::Flash => self.done(Step::Connect),
            Step::Report => {
                self.done(Step::Quiet)
                    || self.done(Step::Flash)
                    || self.hab.is_some()
                    || self.usb_hint.is_some()
            }
            _ => self.done(Step::Connect) && self.done(Step::Quiet),
        }
    }

    /// The step after `step` in this profile.
    pub fn next_after(&self, step: Step) -> Step {
        let s = self.steps();
        let i = s.iter().position(|x| *x == step).unwrap_or(0);
        s[(i + 1).min(s.len() - 1)]
    }

    pub fn advance(&mut self) {
        self.step = self.next_after(self.step);
    }

    fn next_seq(&mut self) -> u32 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    pub fn active_drive_hi(&self) -> [u32; 4] {
        let mut d = self.profile.drive_hi;
        if self.optional_drive {
            for (dst, src) in d.iter_mut().zip(self.profile.optional_drive_hi) {
                *dst |= src;
            }
        }
        d
    }

    pub fn listen_ctrl(&mut self, window_ms: u32) -> Ctrl {
        let mut rail_mask = [0u32; 4];
        let mut adc_mask = self.profile.adc_mask;
        let flags = match self.step {
            Step::Quiet => abi::FLAG_PULL_SCAN | abi::FLAG_I2C_SCAN | abi::FLAG_I2C_PEEK | abi::FLAG_NET_SCAN,
            Step::Sanity | Step::Controls => {
                let mut f = abi::FLAG_I2C_PEEK;
                match self.float_pullup_mode {
                    FloatPullupMode::PullDowns => {
                        f |= abi::FLAG_PULL_LO_PULLUP;
                        if !self.profile.float_pullup {
                            rail_mask = self.profile.watch;
                            adc_mask = 0;
                        }
                    }
                    FloatPullupMode::PullDownsAndSafeFloat => {
                        f |= abi::FLAG_PULL_LO_PULLUP | abi::FLAG_FLOAT_PULLUP;
                        rail_mask = [
                            self.profile.watch[0],
                            self.profile.watch[1] & 0xFFFF_0000,
                            self.profile.watch[2] & 0x0FFF_FFFF,
                            self.profile.watch[3],
                        ];
                        if !self.profile.float_pullup {
                            adc_mask = 0;
                        }
                    }
                    FloatPullupMode::Off => {}
                    FloatPullupMode::All => {
                        f |= abi::FLAG_FLOAT_PULLUP;
                        // Profiles with `float_pullup == false` (knobless TONEX Plug) pass an
                        // explicit full watch mask so floating GPIO1 pads are watched digitally,
                        // and skip ADC sampling so RC charging drift on pulled-up floating ADC
                        // pins (e.g. LPUART3_TX on GPIO_AD_B1_06) cannot emit false ADC hits.
                        if !self.profile.float_pullup {
                            rail_mask = self.profile.watch;
                            adc_mask = 0;
                        }
                    }
                    FloatPullupMode::Port(p) if p < 4 => {
                        f |= abi::FLAG_FLOAT_PULLUP;
                        rail_mask[p] = self.profile.watch[p];
                        if !self.profile.float_pullup && p == 0 {
                            adc_mask = 0;
                        }
                    }
                    FloatPullupMode::PortMask { port, mask } if port < 4 && (mask & self.profile.watch[port]) != 0 => {
                        f |= abi::FLAG_FLOAT_PULLUP;
                        rail_mask[port] = self.profile.watch[port] & mask;
                        if !self.profile.float_pullup && port == 0 {
                            adc_mask = 0;
                        }
                    }
                    FloatPullupMode::Port(_) | FloatPullupMode::PortMask { .. } => {}
                }
                f
            }
            _ => 0,
        };
        Ctrl {
            mode: abi::MODE_LISTEN,
            window_ms,
            watch: self.profile.watch,
            adc_mask,
            drive_hi: self.active_drive_hi(),
            seq: self.next_seq(),
            flags,
            rail_mask,
        }
    }

    pub fn rail_ctrl_for(&mut self, override_mask: Option<[u32; 4]>) -> Ctrl {
        let drive_hi = self.active_drive_hi();
        let mut rail_mask = [0u32; 4];
        for p in 0..4 {
            let watch_p = if p == 2 { self.profile.watch[p] & 0x0FFF_FFFF } else { self.profile.watch[p] };
            let req = override_mask.map_or(watch_p, |m| m[p]);
            rail_mask[p] = req & watch_p & !self.profile.rail_skip[p] & !drive_hi[p];
        }
        Ctrl {
            mode: abi::MODE_RAIL,
            window_ms: 0,
            watch: self.profile.watch,
            adc_mask: self.profile.adc_mask,
            drive_hi,
            seq: self.next_seq(),
            flags: if self.profile.rail_reset_scan { 0 } else { abi::FLAG_RAIL_NO_RESET },
            rail_mask,
        }
    }

    /// Builds a 4-word GPIO bitmask for the given pin indices (`0..128`).
    pub fn pin_mask(pins: &[usize]) -> [u32; 4] {
        let mut m = [0u32; 4];
        for &pin in pins {
            if pin < crate::abi::PINS {
                m[pin / 32] |= 1u32 << (pin % 32);
            }
        }
        m
    }

    /// Sorted external pull-down candidate pin indices from the last Quiet listen,
    /// filtered by `watch`, `!rail_skip`, `!active_drive_hi`, and `!pull_hi`.
    pub fn pull_lo_pins(&self) -> Vec<usize> {
        let Some(pm) = self.pull_map.as_ref() else {
            return Vec::new();
        };
        let drive_hi = self.active_drive_hi();
        let mut out = Vec::new();
        for (p, &dh) in drive_hi.iter().enumerate() {
            let cand = pm.pull_lo[p] & !pm.pull_hi[p] & self.profile.watch[p] & !self.profile.rail_skip[p] & !dh;
            for b in 0..32u32 {
                if cand & (1u32 << b) != 0 && crate::pads::pad_name(p, b).is_some() {
                    out.push(p * 32 + b as usize);
                }
            }
        }
        out
    }

    /// External pull-down candidate pin indices not yet present in `rail_findings` (`!active_low`).
    pub fn untested_pull_lo_pins(&self) -> Vec<usize> {
        self.pull_lo_pins()
            .into_iter()
            .filter(|&pin| !self.rail_findings.iter().any(|r| r.pin == pin && !r.active_low))
            .collect()
    }

    pub fn flash_ctrl(&mut self) -> Ctrl {
        Ctrl { mode: abi::MODE_FLASH, seq: self.next_seq(), ..Ctrl::default() }
    }

    fn note_run(&mut self, out: &RunOut) {
        self.cpu_hz = Some(out.res.cpu_hz);
        self.probe_fw = Some(out.res.fw_version);
        self.no_watchdog |= out.res.status & abi::ST_NO_WATCHDOG != 0;
        if out.res.mode == abi::MODE_LISTEN {
            self.sample_rate = Some(out.res.sample_rate());
        }
    }

    fn timelines(out: &RunOut, act: &Activity) -> Vec<(usize, Vec<(f64, bool)>)> {
        act.pins
            .iter()
            .map(|p| (p.pin, analysis::pin_timeline(&out.log, &out.res, p.pin, TIMELINE_MAX)))
            .collect()
    }

    pub fn on_quiet(&mut self, out: &RunOut) {
        self.note_run(out);
        let base = Baseline::from_res(&out.res, self.profile.watch);
        let empty = Baseline { watch: self.profile.watch, ..Baseline::default() };
        let mut quiet = Activity::diff(&out.res, &empty);
        quiet.adcs.clear(); // knob levels at rest aren't activity
        let quiet_tl = Self::timelines(out, &quiet);
        quiet.attach_uart(&quiet_tl);
        self.quiet = Some(quiet);
        self.pull_map = Some(PullMap::from_res(&out.res, self.profile.watch));
        self.net_couplings = NetCoupling::from_res(&out.res);
        self.i2c_buses = I2cBusFinding::from_res(&out.res);
        self.i2c_peeks = I2cPeekFinding::from_res(&out.res);
        self.baseline = Some(base);
    }

    fn diff(&self, out: &RunOut) -> Activity {
        let base = self.baseline.clone().unwrap_or_else(|| Baseline { watch: self.profile.watch, ..Baseline::default() });
        Activity::diff(&out.res, &base)
    }

    pub fn on_sanity(&mut self, out: &RunOut) {
        self.note_run(out);
        let mut act = self.diff(out);
        let timelines = Self::timelines(out, &act);
        act.attach_uart(&timelines);
        // A sanity press that worked is also the first named control.
        if !act.is_empty() {
            let name = self.profile.sanity_name;
            self.findings.retain(|f| f.name != name);
            self.findings.push(Finding { name: name.into(), detected: true, activity: act.clone(), timelines });
        }
        self.sanity = Some(act);
    }

    /// Switch-like changes during the quiet listen: someone probably touched the pedal.
    pub fn quiet_touched(&self) -> bool {
        self.quiet.as_ref().is_some_and(|q| q.pins.iter().any(|p| p.is_switch_like()))
    }

    /// Did the first press show up where it was expected (`None` if nothing was expected)?
    pub fn sanity_matches(&self) -> Option<bool> {
        let act = self.sanity.as_ref()?;
        if self.profile.sanity_known.is_empty() {
            return None;
        }
        Some(analysis::found_all(&act.signals(), self.profile.sanity_known))
    }

    pub fn on_control(&mut self, out: &RunOut) {
        self.note_run(out);
        let mut activity = self.diff(out);
        let timelines = Self::timelines(out, &activity);
        activity.attach_uart(&timelines);
        self.candidate = Some(Candidate { activity, timelines });
    }

    /// "Yes, that was `name`".
    pub fn confirm(&mut self, name: &str) {
        let name = name.trim();
        if let Some(c) = self.candidate.take() {
            self.findings.retain(|f| !(f.name == name && !f.detected));
            self.findings.push(Finding { name: name.into(), detected: !c.activity.is_empty(), activity: c.activity, timelines: c.timelines });
        }
    }

    /// "No, that wasn't me".
    pub fn reject(&mut self) {
        if let Some(c) = self.candidate.take() {
            if !c.activity.is_empty() {
                self.not_me.push(c.activity);
            }
        }
    }

    /// Nothing showed up for `name`: note it so the report says so.
    pub fn not_detected(&mut self, name: &str) {
        self.candidate = None;
        let name = name.trim();
        if !self.findings.iter().any(|f| f.name == name) {
            self.findings.push(Finding { name: name.into(), detected: false, activity: Activity::default(), timelines: Vec::new() });
        }
    }

    pub fn remove_finding(&mut self, i: usize) {
        if i < self.findings.len() {
            self.findings.remove(i);
        }
    }

    pub fn on_rail(&mut self, out: &RunOut) {
        self.note_run(out);
        let extra = ExtraI2cFinding::from_res(&out.res);
        let found = RailFinding::from_res_with_log(&out.res, &out.log);
        if found.is_empty() {
            self.rail_dry_run_ok = true;
        }
        if self.profile.rail_reset_scan {
            self.extra_i2c = extra;
            self.rail_findings = found;
        } else {
            if !extra.is_empty() {
                self.extra_i2c = extra;
            }
            for rf in found {
                if let Some(slot) = self
                    .rail_findings
                    .iter_mut()
                    .find(|x| x.pin == rf.pin && x.active_low == rf.active_low)
                {
                    *slot = rf;
                } else {
                    self.rail_findings.push(rf);
                }
            }
            self.rail_findings.sort_by_key(|x| (x.active_low, x.pin));
        }
    }

    pub fn on_flash(&mut self, out: &RunOut) {
        self.note_run(out);
        self.flash = Some(FlashLayout::from_res(&out.res));
    }

    /// For a reference pedal: each known control and whether the probe found it.
    pub fn reference_checks(&self) -> Vec<(&'static str, Check)> {
        self.check_list(self.profile.known)
    }

    /// For a target pedal with community-reported controls (e.g. issue #32): check which ones were confirmed.
    pub fn reported_checks(&self) -> Vec<(&'static str, Check)> {
        self.check_list(self.profile.reported_controls)
    }

    fn check_list(&self, list: &[crate::profile::Known]) -> Vec<(&'static str, Check)> {
        list.iter()
            .map(|k| {
                let named = self.findings.iter().filter(|f| f.name.eq_ignore_ascii_case(k.name)).collect::<Vec<_>>();
                let any = self.findings.iter().any(|f| analysis::found_all(&f.activity.signals(), k.signals));
                let check = if any {
                    Check::Found
                } else if named.iter().any(|f| f.detected) {
                    Check::Different
                } else {
                    Check::NotYet
                };
                (k.name, check)
            })
            .collect()
    }

    /// Names not yet used, for the labelling box.
    pub fn unused_names(&self) -> Vec<&'static str> {
        self.profile
            .control_names
            .iter()
            .copied()
            .filter(|n| !self.findings.iter().any(|f| f.name.eq_ignore_ascii_case(n)))
            .collect()
    }

    /// Does the flash match a chip already seen on this kind of pedal (or the ToneX One)?
    pub fn flash_seen_before(&self) -> Option<(&'static str, &'static str)> {
        let f = self.flash.as_ref()?;
        crate::profile::ALL
            .iter()
            .flat_map(|p| p.flash_seen.iter().map(move |(j, n)| (p, *j, *n)))
            .find(|(_, j, _)| *j == f.jedec)
            .map(|(p, _, n)| (p.name, n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tests::quiet_res;
    use crate::profile::{TONEX_ONE, TONEX_PEDAL};

    fn run(res: crate::abi::Res) -> RunOut {
        RunOut { res, log: Vec::new() }
    }

    fn ready(profile: &'static Profile) -> Session {
        let mut s = Session::new(profile, 100);
        s.hab = Some(crate::sdp::HAB_OPEN);
        s.on_quiet(&run(quiet_res()));
        s
    }

    #[test]
    fn steps_follow_the_profile() {
        let s = Session::new(&TONEX_PEDAL, 0);
        assert!(s.steps().contains(&Step::Screen));
        let one = Session::new(&TONEX_ONE, 0);
        assert!(!one.steps().contains(&Step::Screen));
        assert_eq!(one.next_after(Step::Quiet), Step::Sanity);
        assert_eq!(s.next_after(Step::Quiet), Step::Screen);
        assert_eq!(s.next_after(Step::Report), Step::Report);
    }

    #[test]
    fn a_touch_during_the_quiet_listen_is_flagged_but_never_hides_the_control() {
        let mut s = Session::new(&TONEX_PEDAL, 0);
        let mut q = quiet_res();
        q.edges[21] = 2;
        q.min_gap[21] = 300_000_000;
        s.on_quiet(&run(q));
        assert!(s.quiet_touched());
        let mut r = quiet_res();
        r.edges[21] = 2;
        r.min_gap[21] = 300_000_000;
        s.on_sanity(&run(r));
        assert_eq!(s.sanity_matches(), Some(true));
    }

    #[test]
    fn steps_open_in_order() {
        let mut s = Session::new(&TONEX_PEDAL, 0);
        assert!(!s.can_open(Step::Quiet) && !s.can_open(Step::Controls) && !s.can_open(Step::Report));
        s.hab = Some(crate::sdp::HAB_OPEN);
        assert!(s.can_open(Step::Quiet) && s.can_open(Step::Flash) && !s.can_open(Step::Controls));
        assert!(s.can_open(Step::Report), "report opens once boot mode / USB ID is known");
        s.on_quiet(&run(quiet_res()));
        assert!(s.can_open(Step::Controls) && s.can_open(Step::Report));
    }

    #[test]
    fn every_run_gets_its_own_number() {
        let mut s = Session::new(&TONEX_ONE, 7);
        let a = s.listen_ctrl(QUIET_MS);
        let b = s.flash_ctrl();
        assert_eq!((a.seq, b.seq), (8, 9));
        assert_eq!(a.drive_hi, TONEX_ONE.drive_hi);
        assert_eq!(b.mode, abi::MODE_FLASH);
    }

    #[test]
    fn the_first_press_checks_the_expected_pins_and_names_the_control() {
        let mut s = ready(&TONEX_ONE);
        let mut r = quiet_res();
        r.edges[32 + 24] = 2;
        r.edges[4] = 2;
        s.on_sanity(&run(r));
        assert_eq!(s.sanity_matches(), Some(true));
        assert_eq!(s.findings.len(), 1);
        assert_eq!(s.findings[0].name, "Stomp switch");
        assert_eq!(s.reference_checks()[0], ("Stomp switch", Check::Found));

        let mut p = ready(&TONEX_PEDAL);
        let mut r = quiet_res();
        r.edges[33] = 2;
        p.on_sanity(&run(r));
        assert_eq!(p.sanity_matches(), Some(false), "pressed, but not where #32 said");
        assert_eq!(p.findings[0].name, "Footswitch B");
    }

    #[test]
    fn was_that_you_yes_no_and_nothing() {
        let mut s = ready(&TONEX_ONE);
        let mut r = quiet_res();
        r.adc_min[10] = 50;
        r.adc_max[10] = 4000;
        s.on_control(&run(r.clone()));
        assert!(s.candidate.is_some());
        s.confirm(" Bass ");
        assert_eq!((s.findings[0].name.as_str(), s.findings[0].detected), ("Bass", true));
        assert!(s.unused_names().iter().all(|n| *n != "Bass"));

        s.on_control(&run(r));
        s.reject();
        assert_eq!(s.not_me.len(), 1);

        s.not_detected("Treble");
        assert!(!s.findings[1].detected);
        let checks = s.reference_checks();
        assert_eq!(checks[2], ("Bass", Check::Found));
        assert_eq!(checks[4], ("Treble", Check::NotYet));

        s.remove_finding(0);
        assert_eq!(s.findings.len(), 1);
    }

    #[test]
    fn a_control_named_but_found_elsewhere_is_flagged() {
        let mut s = ready(&TONEX_ONE);
        let mut r = quiet_res();
        r.adc_min[7] = 50;
        r.adc_max[7] = 4000;
        s.on_control(&run(r));
        s.confirm("Mid");
        assert_eq!(s.reference_checks()[3], ("Mid", Check::Different));
    }

    #[test]
    fn the_flash_is_compared_with_chips_seen_before() {
        let mut s = ready(&TONEX_PEDAL);
        let mut r = quiet_res();
        r.mode = abi::MODE_FLASH;
        r.fl_jedec = 0x0018_70EF;
        r.fl_size = 16 << 20;
        s.on_flash(&run(r));
        assert_eq!(s.flash_seen_before().map(|x| x.0), Some(TONEX_PEDAL.name));

        let mut r2 = quiet_res();
        r2.mode = abi::MODE_FLASH;
        r2.fl_jedec = 0x0018_40EF;
        r2.fl_size = 16 << 20;
        s.on_flash(&run(r2));
        assert_eq!(s.flash_seen_before().map(|x| x.1), Some("Winbond W25Q128JV-IQ (16 MB)"));
    }

    #[test]
    fn reported_controls_and_serial_burst_timelines_are_tracked() {
        let mut s = ready(&TONEX_PEDAL);
        let mut r = quiet_res();
        // EXT. CONTROL: GPIO_B1_09 (pin 57) + ADC1_IN09 (ch 9)
        r.edges[32 + 25] = 2;
        r.min_gap[32 + 25] = 300_000_000;
        r.adc_min[9] = 40;
        r.adc_max[9] = 3900;
        s.on_control(&run(r));
        s.confirm("EXT. CONTROL (expression / switch)");
        let checks = s.reported_checks();
        assert_eq!(checks[2], ("EXT. CONTROL", Check::Found));

        // MIDI DIN In: short 31,250 baud burst on GPIO_SD_B0_05 (pin 81) keeps its edge timeline
        let mut midi = quiet_res();
        midi.edges[64 + 17] = 16;
        midi.min_gap[64 + 17] = 600_000_000 / 31_250;
        let log = vec![
            crate::abi::Rec { cycles: 1000, port: 2, value: 0 },
            crate::abi::Rec { cycles: 20_200, port: 2, value: 1 << 17 },
        ];
        s.on_control(&RunOut { res: midi, log });
        s.confirm("MIDI DIN In (send MIDI)");
        let midi_finding = s.findings.last().unwrap();
        assert_eq!(midi_finding.timelines.len(), 1);
        assert_eq!(midi_finding.timelines[0].0, 64 + 17);
        assert!(!midi_finding.timelines[0].1.is_empty());
        assert_eq!(s.reported_checks()[1], ("MIDI DIN In", Check::Found));
    }

    #[test]
    fn tonex_plug_skips_rail_reset_scan() {
        use crate::profile::{TONEX_ONE_PLUS, TONEX_PLUG};
        for p in [&TONEX_PLUG, &TONEX_PEDAL, &TONEX_ONE, &TONEX_ONE_PLUS] {
            let mut s = ready(p);
            let ctrl = s.rail_ctrl_for(None);
            let no_reset = (ctrl.flags & abi::FLAG_RAIL_NO_RESET) != 0;
            assert_eq!(no_reset, !p.rail_reset_scan, "{}", p.id);
        }
    }

    #[test]
    fn rail_ctrl_for_masks_candidates_and_merges_subset_findings() {
        use crate::profile::TONEX_PLUG;
        let mut s = ready(&TONEX_PLUG);
        s.optional_drive = true; // GPIO_AD_B0_00 (pin 0)
        let mut q = quiet_res();
        q.pull_lo[0] = (1 << 0) | (1 << 2) | (1 << 5);
        q.pull_lo[1] = 1 << 0; // pin 32
        s.on_quiet(&run(q));
        assert_eq!(s.pull_lo_pins(), vec![2, 5, 32]);
        assert_eq!(s.untested_pull_lo_pins(), vec![2, 5, 32]);

        let sub = Session::pin_mask(&[0, 5, 32]);
        let ctrl = s.rail_ctrl_for(Some(sub));
        assert_ne!(ctrl.flags & abi::FLAG_RAIL_NO_RESET, 0);
        // pin 0 is active_drive_hi so it must be cleared from rail_mask
        assert_eq!(ctrl.rail_mask[0], 1 << 5);
        assert_eq!(ctrl.rail_mask[1], 1 << 0);
        assert_eq!(ctrl.rail_mask[2], 0);
        assert_eq!(ctrl.rail_mask[3], 0);

        let mut r1 = quiet_res();
        r1.mode = abi::MODE_RAIL;
        r1.rails.push(crate::abi::RailProbe {
            pin: 5,
            flags: 1,
            adc_ch: 0xFF,
            i2c_new_bus: 0xFF,
            i2c_new_addr: 0,
            i2c_new_cnt: 0,
            burst_pin: 0xFF,
            adc_before: 0,
            adc_after: 0,
            burst_edges: 0,
            burst_min_gap: u32::MAX,
            rose: [0; 4],
            fell: [0; 4],
        });
        s.on_rail(&run(r1));
        assert_eq!(s.rail_findings.len(), 1);
        assert_eq!(s.rail_findings[0].pin, 5);
        assert_eq!(s.untested_pull_lo_pins(), vec![2, 32]);

        let mut r2 = quiet_res();
        r2.mode = abi::MODE_RAIL;
        r2.rails.push(crate::abi::RailProbe {
            pin: 2,
            flags: 2,
            adc_ch: 0xFF,
            i2c_new_bus: 0xFF,
            i2c_new_addr: 0,
            i2c_new_cnt: 0,
            burst_pin: 0xFF,
            adc_before: 0,
            adc_after: 0,
            burst_edges: 0,
            burst_min_gap: u32::MAX,
            rose: [0; 4],
            fell: [0; 4],
        });
        r2.rails.push(crate::abi::RailProbe {
            pin: 5,
            flags: 1 | 4,
            adc_ch: 8,
            i2c_new_bus: 0xFF,
            i2c_new_addr: 0,
            i2c_new_cnt: 0,
            burst_pin: 0xFF,
            adc_before: 5,
            adc_after: 1615,
            burst_edges: 0,
            burst_min_gap: u32::MAX,
            rose: [0; 4],
            fell: [0; 4],
        });
        s.on_rail(&run(r2));
        // Merged and sorted by (active_low, pin); pin 5 updated to reacted.
        assert_eq!(s.rail_findings.len(), 2);
        assert_eq!(s.rail_findings[0].pin, 2);
        assert!(s.rail_findings[0].contention);
        assert_eq!(s.rail_findings[1].pin, 5);
        assert!(s.rail_findings[1].reacted);
        assert_eq!(s.untested_pull_lo_pins(), vec![32]);

        let mut r0 = quiet_res();
        r0.mode = abi::MODE_RAIL;
        assert!(!s.rail_dry_run_ok);
        s.on_rail(&run(r0));
        assert!(s.rail_dry_run_ok);
        assert_eq!(s.rail_findings.len(), 2);
    }

    #[test]
    fn tonex_plug_uses_safe_pull_lo_pullup_on_button_steps() {
        use crate::profile::{TONEX_ONE_PLUS, TONEX_PLUG};
        for p in [&TONEX_PLUG, &TONEX_PEDAL, &TONEX_ONE, &TONEX_ONE_PLUS] {
            let mut s = ready(p);
            for step in [Step::Sanity, Step::Controls] {
                s.step = step;
                let ctrl = s.listen_ctrl(4000);
                assert_ne!(ctrl.flags & abi::FLAG_I2C_PEEK, 0, "{} {:?}", p.id, step);
                let has_fp = (ctrl.flags & abi::FLAG_FLOAT_PULLUP) != 0;
                let has_pl = (ctrl.flags & abi::FLAG_PULL_LO_PULLUP) != 0;
                assert_eq!(has_fp, p.float_pullup, "{} {:?}", p.id, step);
                assert_eq!(has_pl, !p.float_pullup, "{} {:?}", p.id, step);
                if p.float_pullup {
                    assert_eq!(ctrl.rail_mask, [0; 4], "default rail_mask for {}", p.id);
                    assert_eq!(ctrl.adc_mask, p.adc_mask);
                } else {
                    assert_eq!(ctrl.rail_mask, p.watch, "pull-lo mask for {}", p.id);
                    assert_eq!(ctrl.adc_mask, 0, "skip ADC drift on knobless pull-lo PU");
                }
            }
        }

        // Opt-in selective float-pullup modes on TONEX Plug.
        let mut s = ready(&TONEX_PLUG);
        s.step = Step::Controls;
        s.float_pullup_mode = FloatPullupMode::All;
        let c_all = s.listen_ctrl(5000);
        assert_ne!(c_all.flags & abi::FLAG_FLOAT_PULLUP, 0);
        assert_eq!(c_all.flags & abi::FLAG_PULL_LO_PULLUP, 0);
        assert_eq!(c_all.rail_mask, TONEX_PLUG.watch);
        assert_eq!(c_all.adc_mask, 0, "skip ADC drift on pulled-up floating GPIO1 pads");

        for p in 0..4 {
            s.float_pullup_mode = FloatPullupMode::Port(p);
            let cp = s.listen_ctrl(5000);
            assert_ne!(cp.flags & abi::FLAG_FLOAT_PULLUP, 0);
            assert_eq!(cp.flags & abi::FLAG_PULL_LO_PULLUP, 0);
            let mut exp = [0u32; 4];
            exp[p] = TONEX_PLUG.watch[p];
            assert_eq!(cp.rail_mask, exp);
            assert_eq!(cp.adc_mask, if p == 0 { 0 } else { TONEX_PLUG.adc_mask });
        }

        for (mode, exp_mask) in [
            (FloatPullupMode::GPIO2_B0, [0, TONEX_PLUG.watch[1] & 0x0000_FFFF, 0, 0]),
            (FloatPullupMode::GPIO2_B0_06, [0, 1 << 6, 0, 0]),
            (FloatPullupMode::GPIO2_B0_08, [0, 1 << 8, 0, 0]),
            (FloatPullupMode::GPIO2_B0_12, [0, 1 << 12, 0, 0]),
            (FloatPullupMode::GPIO2_B0_01_13, [0, (1 << 1) | (1 << 13), 0, 0]),
            (FloatPullupMode::GPIO2_B1_LO, [0, TONEX_PLUG.watch[1] & 0x00FF_0000, 0, 0]),
            (FloatPullupMode::GPIO2_B1_HI, [0, TONEX_PLUG.watch[1] & 0xFF00_0000, 0, 0]),
        ] {
            s.float_pullup_mode = mode;
            let cm = s.listen_ctrl(5000);
            assert_ne!(cm.flags & abi::FLAG_FLOAT_PULLUP, 0);
            assert_eq!(cm.flags & abi::FLAG_PULL_LO_PULLUP, 0);
            assert_eq!(cm.rail_mask, exp_mask);
            assert_eq!(cm.adc_mask, TONEX_PLUG.adc_mask);
        }

        s.float_pullup_mode = FloatPullupMode::PullDownsAndSafeFloat;
        let c_safe = s.listen_ctrl(5000);
        assert_ne!(c_safe.flags & abi::FLAG_FLOAT_PULLUP, 0);
        assert_ne!(c_safe.flags & abi::FLAG_PULL_LO_PULLUP, 0);
        assert_eq!(
            c_safe.rail_mask,
            [
                TONEX_PLUG.watch[0],
                TONEX_PLUG.watch[1] & 0xFFFF_0000,
                TONEX_PLUG.watch[2] & 0x0FFF_FFFF,
                TONEX_PLUG.watch[3],
            ]
        );
        assert_eq!(c_safe.adc_mask, 0);

        s.float_pullup_mode = FloatPullupMode::Off;
        let c_off = s.listen_ctrl(5000);
        assert_eq!(c_off.flags & abi::FLAG_FLOAT_PULLUP, 0);
        assert_eq!(c_off.flags & abi::FLAG_PULL_LO_PULLUP, 0);
        assert_eq!(c_off.rail_mask, [0; 4]);
        assert_eq!(c_off.adc_mask, TONEX_PLUG.adc_mask);
    }
}

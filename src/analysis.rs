//! Turns raw probe results into findings: what moved in a step that was quiet while nobody touched
//! the pedal, and what kind of signal it looks like.

use crate::abi::{Rec, Res, ADC_CH, PINS};
use crate::pads;
use crate::profile::Signal;

/// What the pedal does on its own: measured while nobody touches it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Baseline {
    pub watch: [u32; 4],
    /// Pins that changed on their own like a chip does (other chips talking, clocks): ignored in
    /// later steps. Slow, switch-like changes don't count, so a stray touch can't hide a button.
    pub busy: [u32; 4],
    /// Pin levels at rest (watched bits only).
    pub levels: [u32; 4],
    pub adc_lo: Vec<u16>,
    pub adc_hi: Vec<u16>,
    pub adc_mean: Vec<u16>,
    /// ADC channels that returned samples.
    pub adc_seen: u32,
}

impl Baseline {
    pub fn from_res(res: &Res, watch: [u32; 4]) -> Baseline {
        let mut busy = [0u32; 4];
        let hz = res.cpu_hz.max(1) as f64;
        for (i, e) in res.edges.iter().enumerate() {
            let gap = (res.min_gap[i] != u32::MAX).then(|| res.min_gap[i] as f64 / hz);
            if *e > 0 && matches!(classify(*e, gap, res.window_s()), PinKind::Fast { .. } | PinKind::Serial { .. }) {
                busy[i / 32] |= 1 << (i % 32);
            }
        }
        let mut adc_seen = 0u32;
        let mut adc_mean = vec![0u16; ADC_CH];
        for (c, mean) in adc_mean.iter_mut().enumerate() {
            if let Some(m) = res.adc_sum[c].checked_div(res.adc_n[c]) {
                adc_seen |= 1 << c;
                *mean = m as u16;
            }
        }
        Baseline { watch, busy, levels: res.fin, adc_lo: res.adc_min.clone(), adc_hi: res.adc_max.clone(), adc_mean, adc_seen }
    }

    /// Watched pins that rest high (most likely pulled up on the board) and low.
    pub fn rest_counts(&self) -> (u32, u32) {
        let hi: u32 = (0..4).map(|p| (self.levels[p] & self.watch[p] & !self.busy[p]).count_ones()).sum();
        let all: u32 = (0..4).map(|p| (self.watch[p] & !self.busy[p]).count_ones()).sum();
        (hi, all - hi)
    }

    /// Resting ADC readings per unique pad (deduplicating ADC1/ADC2 shared pads): useful on
    /// battery-powered pedals (battery voltage divider, resistor-ladder buttons, jack sense).
    pub fn rest_adcs(&self) -> Vec<RestAdc> {
        let mut out = Vec::new();
        let mut seen_pads: Vec<&'static str> = Vec::new();
        for c in 0..ADC_CH {
            if self.adc_seen & (1 << c) == 0 {
                continue;
            }
            let pad = pads::adc_pad(c);
            if pad.is_empty() || seen_pads.contains(&pad) {
                continue;
            }
            seen_pads.push(pad);
            out.push(RestAdc {
                ch: c,
                name: pads::adc_name(c),
                pad: pad.into(),
                mean: self.adc_mean[c],
                lo: self.adc_lo[c],
                hi: self.adc_hi[c],
            });
        }
        out
    }
}

/// One ADC pad's resting level measured during the quiet listen.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RestAdc {
    pub ch: usize,
    pub name: String,
    pub pad: String,
    pub mean: u16,
    pub lo: u16,
    pub hi: u16,
}

impl RestAdc {
    pub fn describe(&self) -> String {
        let approx_v = self.mean as f64 / 4095.0 * 3.3;
        format!("{} ({}): {} ({}-{}, ~{approx_v:.2} V)", self.name, self.pad, self.mean, self.lo, self.hi)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PinKind {
    /// A few clean changes: a switch or a button.
    Switch,
    /// A switch whose contact bounces (changes under 2 ms apart).
    BouncySwitch,
    /// A short burst of serial data (e.g. a few MIDI bytes or a companion-MCU status packet).
    SerialBurst { baud: u32 },
    /// Hundreds of changes a second with a bit time near a standard serial rate.
    Serial { baud: u32 },
    /// Hundreds of changes a second: a chip talking or a clock, not a person.
    Fast { hz: f64 },
}

const BAUDS: [u32; 11] = [9600, 19200, 31250, 38400, 57600, 115_200, 230_400, 250_000, 460_800, 921_600, 1_000_000];

fn match_baud(min_gap_s: Option<f64>) -> Option<u32> {
    let g = min_gap_s.filter(|g| *g > 0.0)?;
    let f = 1.0 / g;
    BAUDS.iter().copied().find(|b| (f / *b as f64 - 1.0).abs() < 0.05)
}

/// What a pin's changes look like, from how many there were and the shortest gap between two.
pub fn classify(edges: u32, min_gap_s: Option<f64>, window_s: f64) -> PinKind {
    let rate = if window_s > 0.0 { edges as f64 / window_s } else { 0.0 };
    if rate > 500.0 {
        if let Some(baud) = match_baud(min_gap_s) {
            return PinKind::Serial { baud };
        }
        return PinKind::Fast { hz: rate / 2.0 };
    }
    if edges >= 8 {
        if let Some(baud) = match_baud(min_gap_s) {
            return PinKind::SerialBurst { baud };
        }
    }
    match min_gap_s {
        Some(g) if g < 0.002 => PinKind::BouncySwitch,
        _ => PinKind::Switch,
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PinHit {
    pub pin: usize,
    pub pad: String,
    pub gpio: String,
    pub edges: u32,
    pub first_ms: f64,
    pub min_gap_us: Option<f64>,
    pub start_high: bool,
    pub end_high: bool,
    pub kind: PinKind,
}

impl PinHit {
    pub fn describe(&self) -> String {
        let lvl = |h: bool| if h { "high" } else { "low" };
        let what = match self.kind {
            PinKind::SerialBurst { baud } => format!("serial burst, about {baud} baud ({} changes)", self.edges),
            PinKind::Serial { baud } => format!("serial data, about {baud} baud"),
            PinKind::Fast { hz } if hz >= 1000.0 => format!("fast signal, about {:.0} kHz", hz / 1000.0),
            PinKind::Fast { hz } => format!("fast signal, about {hz:.0} Hz"),
            PinKind::Switch | PinKind::BouncySwitch => {
                let moves = if self.edges == 1 {
                    format!("went {} once", lvl(self.end_high))
                } else {
                    format!("{} changes, rests {}", self.edges, lvl(self.end_high))
                };
                if self.kind == PinKind::BouncySwitch {
                    format!("{moves}, contact bounce")
                } else {
                    moves
                }
            }
        };
        format!("{} ({}): {what}", self.pad, self.gpio)
    }

    pub fn is_switch_like(&self) -> bool {
        matches!(self.kind, PinKind::Switch | PinKind::BouncySwitch)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AdcHit {
    pub ch: usize,
    pub name: String,
    pub pad: String,
    pub lo: u16,
    pub hi: u16,
    pub base_lo: u16,
    pub base_hi: u16,
}

impl AdcHit {
    pub fn describe(&self) -> String {
        format!("{} ({}): moved {}-{} of 4095 (at rest {}-{})", self.name, self.pad, self.lo, self.hi, self.base_lo, self.base_hi)
    }
}

/// What changed in one step, compared with the baseline.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Activity {
    pub pins: Vec<PinHit>,
    pub adcs: Vec<AdcHit>,
    /// Pins that were already busy at rest and moved again (not reported).
    pub busy_moved: u32,
}

/// The smallest swing that counts as a knob turn, in ADC counts (12 bit).
const ADC_MIN_SPAN: u16 = 150;

impl Activity {
    pub fn is_empty(&self) -> bool {
        self.pins.is_empty() && self.adcs.is_empty()
    }

    pub fn signals(&self) -> Vec<Signal> {
        self.pins.iter().map(|p| Signal::Pin(p.pin)).chain(self.adcs.iter().map(|a| Signal::Adc(a.ch))).collect()
    }

    /// Readable lines, knobs first; a pin on the same pad as a moving knob is folded into it.
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self.adcs.iter().map(AdcHit::describe).collect();
        for p in &self.pins {
            if self.adcs.iter().any(|a| a.pad == p.pad) && p.is_switch_like() {
                continue;
            }
            out.push(p.describe());
        }
        out
    }

    pub fn diff(res: &Res, base: &Baseline) -> Activity {
        let window_s = res.window_s();
        let hz = res.cpu_hz.max(1) as f64;
        let mut act = Activity::default();
        for i in 0..PINS {
            let (port, bit) = pads::split(i);
            let mask = 1u32 << bit;
            if base.watch[port] & mask == 0 || res.edges[i] == 0 {
                continue;
            }
            if base.busy[port] & mask != 0 {
                act.busy_moved += 1;
                continue;
            }
            let min_gap = (res.min_gap[i] != u32::MAX).then(|| res.min_gap[i] as f64 / hz);
            act.pins.push(PinHit {
                pin: i,
                pad: pads::pad_name(port, bit).unwrap_or_default(),
                gpio: pads::gpio_name(port, bit),
                edges: res.edges[i],
                first_ms: if res.first_edge[i] == u32::MAX { 0.0 } else { res.first_edge[i] as f64 / hz * 1000.0 },
                min_gap_us: min_gap.map(|g| g * 1e6),
                start_high: res.init[port] & mask != 0,
                end_high: res.fin[port] & mask != 0,
                kind: classify(res.edges[i], min_gap, window_s),
            });
        }
        act.pins.sort_by(|a, b| a.first_ms.total_cmp(&b.first_ms));
        for c in 0..ADC_CH {
            if res.adc_n[c] == 0 || res.adc_max[c] < res.adc_min[c] {
                continue;
            }
            let span = res.adc_max[c] - res.adc_min[c];
            let seen = base.adc_seen & (1 << c) != 0;
            let (blo, bhi) = if seen { (base.adc_lo[c], base.adc_hi[c]) } else { (res.adc_min[c], res.adc_min[c]) };
            let base_span = bhi.saturating_sub(blo);
            if span >= ADC_MIN_SPAN.max(base_span.saturating_mul(3).saturating_add(40)) {
                act.adcs.push(AdcHit {
                    ch: c,
                    name: pads::adc_name(c),
                    pad: pads::adc_pad(c).into(),
                    lo: res.adc_min[c],
                    hi: res.adc_max[c],
                    base_lo: blo,
                    base_hi: bhi,
                });
            }
        }
        // ADC1 and ADC2 share pads AD_B1_00..11: keep one entry per pad, the wider swing.
        act.adcs.sort_by_key(|a| std::cmp::Reverse(a.hi - a.lo));
        let mut seen_pads: Vec<String> = Vec::new();
        act.adcs.retain(|a| {
            let dup = seen_pads.contains(&a.pad);
            seen_pads.push(a.pad.clone());
            !dup
        });
        act
    }
}

/// One pin's level over a step, from the edge log: (ms since the start, high after the change).
pub fn pin_timeline(log: &[Rec], res: &Res, pin: usize, max: usize) -> Vec<(f64, bool)> {
    let (port, bit) = pads::split(pin);
    let mask = 1u32 << bit;
    let hz = res.cpu_hz.max(1) as f64;
    let mut prev = res.init[port] & mask;
    let mut out = Vec::new();
    for r in log.iter().filter(|r| r.port as usize == port) {
        let v = r.value & mask;
        if v != prev {
            out.push((r.cycles as f64 / hz * 1000.0, v != 0));
            prev = v;
            if out.len() >= max {
                break;
            }
        }
    }
    out
}

/// Did a step find every signal a known control uses?
pub fn found_all(found: &[Signal], want: &[Signal]) -> bool {
    !want.is_empty() && want.iter().all(|w| found.contains(w))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::abi::{Ivt, Rec};

    pub(crate) fn quiet_res() -> Res {
        Res {
            fw_version: 0x100,
            mode: 1,
            seq: 1,
            status: 0,
            cpu_hz: 600_000_000,
            window_cycles: 1_800_000_000,
            polls: 60_000_000,
            n_log: 0,
            log_dropped: 0,
            adc_rounds: 1000,
            init: [0xFFFF_0000, 0, 0, 0],
            fin: [0xFFFF_0000, 0, 0, 0],
            edges: vec![0; PINS],
            min_gap: vec![u32::MAX; PINS],
            first_edge: vec![u32::MAX; PINS],
            adc_min: vec![2000; ADC_CH],
            adc_max: vec![2010; ADC_CH],
            adc_sum: vec![2005 * 100; ADC_CH],
            adc_n: vec![100; ADC_CH],
            fl_jedec: 0,
            fl_sr: 0,
            fl_size: 0,
            fl_mode: 0,
            fl_tag0: 0,
            fl_tag400: 0,
            fl_read: 0,
            ivt: Vec::<Ivt>::new(),
            used: [0; 16],
        }
    }

    #[test]
    fn classify_tells_people_from_chips() {
        assert_eq!(classify(2, Some(0.3), 3.0), PinKind::Switch);
        assert_eq!(classify(9, Some(0.000_2), 3.0), PinKind::BouncySwitch);
        assert_eq!(classify(16, Some(1.0 / 31_250.0), 5.0), PinKind::SerialBurst { baud: 31_250 });
        assert_eq!(classify(24, Some(1.0 / 115_200.0), 5.0), PinKind::SerialBurst { baud: 115_200 });
        assert_eq!(classify(20_000, Some(1.0 / 31_250.0), 3.0), PinKind::Serial { baud: 31_250 });
        assert_eq!(classify(20_000, Some(1.0 / 115_000.0), 3.0), PinKind::Serial { baud: 115_200 });
        assert_eq!(classify(6_000_000, Some(1e-6 / 3.3), 3.0), PinKind::Fast { hz: 1_000_000.0 });
    }

    #[test]
    fn a_step_reports_only_what_was_quiet_at_rest() {
        let mut quiet = quiet_res();
        quiet.edges[40] = 50_000; // GPIO2_IO08 talks on its own
        quiet.min_gap[40] = 600;
        quiet.edges[33] = 2; // and someone brushed a switch: not busy, still reported later
        quiet.min_gap[33] = 300_000_000;
        let base = Baseline::from_res(&quiet, crate::pads::WATCH_ALL);
        assert_eq!(base.busy.iter().map(|b| b.count_ones()).sum::<u32>(), 1);

        let mut step = quiet_res();
        step.edges[40] = 49_000; // still busy: ignored
        step.edges[33] = 0;
        step.edges[21] = 2; // GPIO1_IO21 = GPIO_AD_B1_05 pressed once
        step.min_gap[21] = 600_000_000 / 4;
        step.first_edge[21] = 600_000_000;
        step.init[0] |= 1 << 21;
        step.fin[0] |= 1 << 21;
        step.adc_min[14] = 120; // ADC1_IN14 turned
        step.adc_max[14] = 3900;
        step.adc_min[16 + 14] = 125; // the same pad on ADC2
        step.adc_max[16 + 14] = 3800;
        step.adc_min[3] = 1990; // noise
        step.adc_max[3] = 2030;
        let act = Activity::diff(&step, &base);
        assert_eq!(act.busy_moved, 1);
        assert_eq!(act.pins.len(), 1);
        let p = &act.pins[0];
        assert_eq!((p.pad.as_str(), p.kind, p.start_high, p.end_high), ("GPIO_AD_B1_05", PinKind::Switch, true, true));
        assert!((p.first_ms - 1000.0).abs() < 1e-6);
        assert_eq!(act.adcs.len(), 1, "one entry per pad");
        assert_eq!((act.adcs[0].ch, act.adcs[0].lo, act.adcs[0].hi), (14, 120, 3900));
        assert_eq!(act.signals(), vec![Signal::Pin(21), Signal::Adc(14)]);
        assert_eq!(act.lines()[1], "GPIO_AD_B1_05 (GPIO1_IO21): 2 changes, rests high");
    }

    #[test]
    fn a_knob_crossing_the_logic_threshold_reads_as_the_knob() {
        let base = Baseline::from_res(&quiet_res(), crate::pads::WATCH_ALL);
        let mut step = quiet_res();
        step.adc_min[10] = 0;
        step.adc_max[10] = 4095;
        step.edges[21] = 3; // GPIO_AD_B1_05 is also ADC1_IN10
        step.min_gap[21] = 300_000_000;
        let act = Activity::diff(&step, &base);
        assert_eq!(act.lines().len(), 1);
        assert!(act.lines()[0].starts_with("ADC1_IN10 (GPIO_AD_B1_05)"));
    }

    #[test]
    fn the_timeline_follows_one_pin_through_the_log() {
        let mut res = quiet_res();
        res.init[1] = 1 << 24;
        let log = vec![
            Rec { cycles: 600_000, port: 1, value: 0 },
            Rec { cycles: 700_000, port: 1, value: 1 << 3 }, // another pin on the same port
            Rec { cycles: 6_000_000, port: 1, value: (1 << 24) | (1 << 3) },
            Rec { cycles: 7_000_000, port: 0, value: 0 },
        ];
        assert_eq!(pin_timeline(&log, &res, 32 + 24, 10), vec![(1.0, false), (10.0, true)]);
    }

    #[test]
    fn a_known_control_needs_all_its_signals() {
        let found = [Signal::Pin(56), Signal::Adc(3)];
        assert!(found_all(&found, &[Signal::Pin(56)]));
        assert!(!found_all(&found, &[Signal::Pin(56), Signal::Pin(4)]));
        assert!(!found_all(&found, &[]));
    }
}

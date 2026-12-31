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

/// Pad pull-up / pull-down classification (pure input mode: 100k PD, 47k PU, and 22k PU).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PullMap {
    /// Pads that stay HIGH even against 100k internal pull-down (real external pull-up resistor).
    pub ext_pull_up: Vec<String>,
    /// Pads that stay LOW even against 47k internal pull-up (all external pull-downs / driven LOW).
    pub ext_pull_down: Vec<String>,
    /// Subset of `ext_pull_down` that flips HIGH against 22k internal pull-up (weak ~22k-68k external pull-down; prime EN/RESET/strap candidates).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weak_pull_down: Vec<String>,
    /// Subset of `ext_pull_down` that stays LOW even against 22k internal pull-up (<=10k pull-down or actively driven LOW).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strong_pull_down: Vec<String>,
    pub floating_count: u32,
    pub pull_hi: [u32; 4],
    pub pull_lo: [u32; 4],
    #[serde(default)]
    pub pull_lo_22k: [u32; 4],
}

impl PullMap {
    pub fn from_res(res: &Res, watch: [u32; 4]) -> PullMap {
        let mut ext_pull_up = Vec::new();
        let mut ext_pull_down = Vec::new();
        let mut weak_pull_down = Vec::new();
        let mut strong_pull_down = Vec::new();
        let mut floating_count = 0u32;
        let has_22k = res.fw_version >= 0x0000_0202 || res.pull_lo_22k.iter().any(|&w| w != 0);
        for p in 0..4usize {
            // Exclude the 4 read-only SNVS / GPIO5 status bits packed in GPIO3 bits 28..31
            // from GPIO1..4 pull-bias classification so floating_count stays exact.
            let m = if p == 2 { watch[p] & 0x0FFF_FFFF } else { watch[p] };
            for b in 0..32usize {
                if m & (1u32 << b) == 0 {
                    continue;
                }
                let Some(pad) = pads::pad_name(p, b as u32) else {
                    continue;
                };
                let label = format!("{pad} ({})", pads::gpio_name(p, b as u32));
                let hi = res.pull_hi[p] & (1u32 << b) != 0;
                let lo = res.pull_lo[p] & (1u32 << b) != 0;
                if hi && !lo {
                    ext_pull_up.push(label);
                } else if lo && !hi {
                    if has_22k {
                        if res.pull_lo_22k[p] & (1u32 << b) != 0 {
                            strong_pull_down.push(label.clone());
                        } else {
                            weak_pull_down.push(label.clone());
                        }
                    }
                    ext_pull_down.push(label);
                } else {
                    floating_count += 1;
                }
            }
        }
        PullMap {
            ext_pull_up,
            ext_pull_down,
            weak_pull_down,
            strong_pull_down,
            floating_count,
            pull_hi: res.pull_hi,
            pull_lo: res.pull_lo,
            pull_lo_22k: res.pull_lo_22k,
        }
    }
}

/// Input-only passive net-coupling or weak pull-up cross-reaction discovered during Quiet listen.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NetCoupling {
    pub pin_a: usize,
    pub pad_a: String,
    pub gpio_a: String,
    pub pin_b: usize,
    pub pad_b: String,
    pub gpio_b: String,
    /// 1 = floating pads passively coupled, 2 = weak pull-down pad nudged `b`
    pub kind: u8,
    /// True if `pin_b` went HIGH (else went LOW).
    pub rose_high: bool,
}

impl NetCoupling {
    pub fn from_res(res: &Res) -> Vec<NetCoupling> {
        res.pairs
            .iter()
            .filter_map(|p| {
                let a = p.a as usize;
                let b = p.b as usize;
                if a >= PINS || b >= PINS {
                    return None;
                }
                let (pa, ba) = pads::split(a);
                let (pb, bb) = pads::split(b);
                let pad_a = pads::pad_name(pa, ba)?;
                let pad_b = pads::pad_name(pb, bb)?;
                Some(NetCoupling {
                    pin_a: a,
                    pad_a,
                    gpio_a: pads::gpio_name(pa, ba),
                    pin_b: b,
                    pad_b,
                    gpio_b: pads::gpio_name(pb, bb),
                    kind: p.kind,
                    rose_high: p.flags & 1 != 0,
                })
            })
            .collect()
    }

    pub fn describe(&self) -> String {
        match self.kind {
            1 => format!(
                "{} ({}) <-> {} ({}): passively coupled floating net",
                self.pad_a, self.gpio_a, self.pad_b, self.gpio_b
            ),
            2 => format!(
                "22k PU on {} ({}) -> {} ({}) went {}",
                self.pad_a,
                self.gpio_a,
                self.pad_b,
                self.gpio_b,
                if self.rose_high { "HIGH" } else { "LOW" }
            ),
            _ => format!(
                "{} ({}) -> {} ({}) (kind {})",
                self.pad_a, self.gpio_a, self.pad_b, self.gpio_b, self.kind
            ),
        }
    }
}

/// Non-standard open-drain I2C hit found during the all-pairs pulled-high scan (`MODE_RAIL`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExtraI2cFinding {
    pub scl: String,
    pub sda: String,
    pub addr: u8,
}

impl ExtraI2cFinding {
    pub fn from_res(res: &Res) -> Vec<ExtraI2cFinding> {
        res.extra_i2c
            .iter()
            .filter_map(|e| {
                let (sp, sb) = pads::split(e.scl as usize);
                let (dp, db) = pads::split(e.sda as usize);
                let scl = format!("{} ({})", pads::pad_name(sp, sb)?, pads::gpio_name(sp, sb));
                let sda = format!("{} ({})", pads::pad_name(dp, db)?, pads::gpio_name(dp, db));
                Some(ExtraI2cFinding { scl, sda, addr: e.addr })
            })
            .collect()
    }

    pub fn describe(&self) -> String {
        let h = i2c_addr_hint(self.addr);
        if h.is_empty() {
            format!("SCL {} / SDA {}: 0x{:02X}", self.scl, self.sda, self.addr)
        } else {
            format!("SCL {} / SDA {}: 0x{:02X} ({h})", self.scl, self.sda, self.addr)
        }
    }
}

/// One candidate pin's result from the opt-in contention-guarded `DSE=1` Rail & Active-LOW Reset Finder.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RailFinding {
    pub pin: usize,
    pub pad: String,
    pub gpio: String,
    /// False = pull-down pulsed HIGH (250 ms); True = pulled-HIGH pulsed LOW (20 ms reset + 500 ms boot listen).
    #[serde(default)]
    pub active_low: bool,
    /// Reached target level cleanly at DSE=1 (~150-260 Ohm) without contention.
    pub ok: bool,
    /// Failed contention check after 20 us at DSE=1 (actively driven opposite level; aborted immediately).
    pub contention: bool,
    pub reacted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rose: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fell: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adc_jump: Option<(String, u16, u16)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub i2c_new: Option<(String, u8, u8)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burst: Option<(String, u32, PinKind)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burst_uart: Option<UartDecode>,
}

fn mask_to_pad_labels(mask: &[u32; 4]) -> Vec<String> {
    let mut out = Vec::new();
    for (p, &m) in mask.iter().enumerate() {
        for b in 0..32u32 {
            if m & (1u32 << b) != 0 {
                if let Some(pad) = pads::pad_name(p, b) {
                    out.push(pad);
                }
            }
        }
    }
    out
}

impl RailFinding {
    #[cfg(test)]
    pub fn from_res(res: &Res) -> Vec<RailFinding> {
        Self::from_res_with_log(res, &[])
    }

    pub fn from_res_with_log(res: &Res, log: &[Rec]) -> Vec<RailFinding> {
        let hz = res.cpu_hz.max(1) as f64;
        let mut used_log = false;
        res.rails
            .iter()
            .filter_map(|rp| {
                let pin = rp.pin as usize;
                if pin >= PINS {
                    return None;
                }
                let (p, b) = pads::split(pin);
                let pad = pads::pad_name(p, b)?;
                let gpio = pads::gpio_name(p, b);
                let ok = rp.flags & 1 != 0;
                let contention = rp.flags & 2 != 0;
                let reacted = rp.flags & 4 != 0;
                let active_low = rp.flags & 8 != 0;
                let win_s = if active_low { 0.50 } else { 0.25 };
                let rose = mask_to_pad_labels(&rp.rose);
                let fell = mask_to_pad_labels(&rp.fell);
                let adc_jump = (rp.adc_ch < ADC_CH as u8).then(|| {
                    let c = rp.adc_ch as usize;
                    (format!("{} ({})", pads::adc_name(c), pads::adc_pad(c)), rp.adc_before, rp.adc_after)
                });
                let i2c_new = (rp.i2c_new_cnt > 0 && (rp.i2c_new_bus as usize) < I2C_BUS_META.len()).then(|| {
                    let bus = I2C_BUS_META[rp.i2c_new_bus as usize].0.to_string();
                    (bus, rp.i2c_new_addr, rp.i2c_new_cnt)
                });
                let burst = (rp.burst_pin < PINS as u8 && rp.burst_edges >= 2).then(|| {
                    let (bp, bb) = pads::split(rp.burst_pin as usize);
                    let bpad = pads::pad_name(bp, bb).unwrap_or_else(|| pads::gpio_name(bp, bb));
                    let gap = (rp.burst_min_gap != u32::MAX).then(|| rp.burst_min_gap as f64 / hz);
                    (bpad, rp.burst_edges, classify(rp.burst_edges, gap, win_s))
                });
                let burst_uart = if active_low && !used_log && !log.is_empty() && rp.burst_edges >= 6 && rp.burst_pin < PINS as u8 {
                    used_log = true;
                    match &burst {
                        Some((_, _, PinKind::SerialBurst { baud } | PinKind::Serial { baud })) => {
                            let tl = pin_timeline(log, res, rp.burst_pin as usize, 256);
                            decode_uart_8n1(&tl, *baud)
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                Some(RailFinding {
                    pin, pad, gpio, active_low, ok, contention, reacted, rose, fell, adc_jump, i2c_new, burst, burst_uart,
                })
            })
            .collect()
    }

    pub fn describe(&self) -> String {
        let head = if self.active_low {
            format!("[RESET_B low-pulse] {} ({})", self.pad, self.gpio)
        } else {
            format!("{} ({})", self.pad, self.gpio)
        };
        if self.contention {
            return if self.active_low {
                format!("{head}: hard-HIGH / driven output (aborted at 20 us)")
            } else {
                format!("{head}: hard-LOW / contention (aborted at 20 us)")
            };
        }
        if !self.reacted {
            return if self.active_low {
                format!("{head}: resistor pull-up (clean 20 ms low pulse, no other pin reacted)")
            } else {
                format!("{head}: resistor pull-down (clean HIGH, no other pin reacted)")
            };
        }
        let mut parts = Vec::new();
        if let Some((bus, addr, cnt)) = &self.i2c_new {
            let h = i2c_addr_hint(*addr);
            let extra = if *cnt > 1 { format!(" (+{} more)", cnt - 1) } else { String::new() };
            if h.is_empty() {
                parts.push(format!("NEW I2C {bus} 0x{addr:02X}{extra}"));
            } else {
                parts.push(format!("NEW I2C {bus} 0x{addr:02X} ({h}){extra}"));
            }
        }
        if let Some((bpad, edges, kind)) = &self.burst {
            let k = match kind {
                PinKind::SerialBurst { baud } | PinKind::Serial { baud } => format!("~{baud} baud UART"),
                PinKind::Fast { hz } if *hz >= 1000.0 => format!("~{:.0} kHz clock/bus", hz / 1000.0),
                PinKind::Fast { hz } => format!("~{hz:.0} Hz"),
                _ => "toggled".into(),
            };
            let label = if self.active_low { "POST-RESET BURST" } else { "BURST" };
            parts.push(format!("{label} on {bpad} ({edges} edges, {k})"));
        }
        if let Some(u) = &self.burst_uart {
            parts.push(u.describe());
        }
        if let Some((adc, before, after)) = &self.adc_jump {
            parts.push(format!("ADC {adc} {before}->{after}"));
        }
        if !self.rose.is_empty() {
            parts.push(format!("ROSE: {}", self.rose.join(", ")));
        }
        if !self.fell.is_empty() {
            parts.push(format!("FELL: {}", self.fell.join(", ")));
        }
        format!("{head}: REACTED -> {}", parts.join(" | "))
    }
}

/// Known audio codecs and common pedal I2C slaves (7-bit address hints).
pub fn i2c_addr_hint(addr: u8) -> &'static str {
    match addr {
        0x10 => "AK4619VN audio codec (as on ToneX One) or compatible",
        0x11..=0x13 => "AKM audio codec (alt addr)",
        0x18 => "TI TLV320AIC audio codec",
        0x1A => "Renesas/Dialog DA7218 (TONEX Plug) or Wolfson/Cirrus audio codec",
        0x1B => "Wolfson/Cirrus audio codec (WM8731 / CS42xx)",
        0x2C => "digital pot / front-panel I2C slave (seen on TONEX Pedal LPI2C3)",
        0x3C | 0x3D => "SSD1306 / SH1106 OLED display",
        0x4A => "TI PCM1863 ADC (as on full-size TONEX Pedal)",
        0x4B => "TI PCM186x ADC (alt addr)",
        0x4C => "TI PCM1789 DAC (as on full-size TONEX Pedal)",
        0x4D => "TI PCM1789 DAC (alt addr)",
        0x55 => "TI BQ27220 battery fuel gauge (TONEX Plug) or 24Cxx I2C EEPROM",
        0x50..=0x54 | 0x56..=0x57 => "24Cxx I2C EEPROM",
        _ => "",
    }
}

const I2C_BUS_META: [(&str, &str); crate::abi::I2C_BUSES] = [
    ("LPI2C1", "GPIO_AD_B1_00 (SCL) / GPIO_AD_B1_01 (SDA)"),
    ("LPI2C2", "GPIO_B0_04 (SCL) / GPIO_B0_05 (SDA)"),
    ("LPI2C2_ALT", "GPIO_SD_B1_11 (SCL) / GPIO_SD_B1_10 (SDA)"),
    ("LPI2C3", "GPIO_AD_B1_07 (SCL) / GPIO_AD_B1_06 (SDA)"),
    ("LPI2C3_ALT", "GPIO_EMC_22 (SCL) / GPIO_EMC_21 (SDA)"),
    ("LPI2C4", "GPIO_AD_B0_12 (SCL) / GPIO_AD_B0_13 (SDA)"),
    ("LPI2C4_ALT", "GPIO_EMC_12 (SCL) / GPIO_EMC_11 (SDA)"),
    ("LPI2C1_ALT", "GPIO_SD_B1_04 (SCL) / GPIO_SD_B1_05 (SDA)"),
];

/// Result of scanning one candidate RT106x LPI2C pin pair whose lines had external pull-ups.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct I2cBusFinding {
    pub bus: String,
    pub pins: String,
    pub addrs: Vec<u8>,
}

impl I2cBusFinding {
    pub fn from_res(res: &Res) -> Vec<I2cBusFinding> {
        let mut out = Vec::new();
        for (i, (bus, pins)) in I2C_BUS_META.iter().enumerate() {
            if res.i2c_tested & (1u32 << i) == 0 {
                continue;
            }
            let mut addrs = Vec::new();
            for addr in 0x08u8..=0x77u8 {
                if res.i2c_ack[i][(addr >> 5) as usize] & (1u32 << (addr & 31)) != 0 {
                    addrs.push(addr);
                }
            }
            out.push(I2cBusFinding {
                bus: (*bus).to_string(),
                pins: (*pins).to_string(),
                addrs,
            });
        }
        out
    }

    pub fn describe(&self) -> String {
        if self.addrs.is_empty() {
            return format!("{} [{}]: pulled high, no I2C ACKs", self.bus, self.pins);
        }
        let list: Vec<String> = self
            .addrs
            .iter()
            .map(|&a| {
                let h = i2c_addr_hint(a);
                if h.is_empty() {
                    format!("0x{a:02X}")
                } else {
                    format!("0x{a:02X} ({h})")
                }
            })
            .collect();
        format!("{} [{}]: {}", self.bus, self.pins, list.join(", "))
    }
}

/// Detects a read-pointer auto-increment wrap across two back-to-back raw I2C reads
/// (e.g. AK4619VN's 21-register map where `pre[0..11] == post[5..16]`).
pub fn is_cyclic_i2c_shift(pre: &[u8], post: &[u8]) -> bool {
    let n = pre.len();
    if n < 12 || post.len() != n || pre == post {
        return false;
    }
    if pre.iter().all(|&b| b == pre[0]) {
        return false;
    }
    for shift in 1..=(n - 8) {
        let len = n - shift;
        if pre[..len] == post[shift..] || post[..len] == pre[shift..] {
            return true;
        }
    }
    false
}

/// Strictly read-only 16-byte raw I2C snapshot taken before and after a listen window.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct I2cPeekFinding {
    pub bus: String,
    pub pins: String,
    pub addr: u8,
    pub pre_ok: bool,
    pub post_ok: bool,
    pub changed: bool,
    #[serde(default)]
    pub auto_inc: bool,
    pub pre: Vec<u8>,
    pub post: Vec<u8>,
}

fn hex_bytes(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

impl I2cPeekFinding {
    pub fn from_res(res: &Res) -> Vec<I2cPeekFinding> {
        res.i2c_peeks
            .iter()
            .filter_map(|pk| {
                let &(bus, pins) = I2C_BUS_META.get(pk.bus as usize)?;
                let changed = pk.flags & 4 != 0;
                let auto_inc = changed && is_cyclic_i2c_shift(&pk.pre, &pk.post);
                Some(I2cPeekFinding {
                    bus: bus.to_string(),
                    pins: pins.to_string(),
                    addr: pk.addr,
                    pre_ok: pk.flags & 1 != 0,
                    post_ok: pk.flags & 2 != 0,
                    changed,
                    auto_inc,
                    pre: pk.pre.to_vec(),
                    post: pk.post.to_vec(),
                })
            })
            .collect()
    }

    pub fn describe(&self) -> String {
        let hint = i2c_addr_hint(self.addr);
        let label = if hint.is_empty() {
            format!("{} 0x{:02X}", self.bus, self.addr)
        } else {
            format!("{} 0x{:02X} ({hint})", self.bus, self.addr)
        };
        if self.auto_inc {
            format!("{label}: raw read [{}] (auto-incrementing register pointer)", hex_bytes(&self.pre))
        } else if self.changed {
            format!(
                "{label}: CHANGED [{}] -> [{}]",
                hex_bytes(&self.pre),
                hex_bytes(&self.post)
            )
        } else if self.pre_ok {
            format!("{label}: raw read [{}] (steady)", hex_bytes(&self.pre))
        } else {
            format!("{label}: raw read NACKed")
        }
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
    if edges >= 6 {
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

/// Decoded 8N1 UART frames recovered from a pin's edge timeline.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UartDecode {
    pub baud: u32,
    pub inverted: bool,
    pub bytes: Vec<u8>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
}

impl UartDecode {
    pub fn describe(&self) -> String {
        let inv = if self.inverted { ", inverted" } else { "" };
        let hex = hex_bytes(&self.bytes);
        let count = if self.bytes.len() == 1 { "1 byte".to_string() } else { format!("{} bytes", self.bytes.len()) };
        if self.summary.is_empty() {
            format!("UART {} 8N1 ({count}{inv}): {hex}", self.baud)
        } else {
            format!("UART {} 8N1 ({count}{inv}): {hex} [{}]", self.baud, self.summary)
        }
    }
}

/// Decoded UART payload attached to a specific pin in an `Activity`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PinUart {
    pub pin: usize,
    pub pad: String,
    pub gpio: String,
    pub decode: UartDecode,
}

impl PinUart {
    pub fn describe(&self) -> String {
        format!("{} ({}): {}", self.pad, self.gpio, self.decode.describe())
    }
}

fn timeline_level_at(timeline: &[(f64, bool)], init_high: bool, t_ms: f64) -> bool {
    let idx = timeline.partition_point(|&(ts, _)| ts <= t_ms);
    if idx == 0 { init_high } else { timeline[idx - 1].1 }
}

fn try_decode_uart_8n1(timeline: &[(f64, bool)], baud: u32, inverted: bool) -> Option<(Vec<u8>, usize, usize)> {
    if timeline.len() < 2 || baud == 0 {
        return None;
    }
    let bit_ms = 1000.0 / baud as f64;
    let init_high = !timeline[0].1;
    let idle = !inverted;
    let mut bytes = Vec::new();
    let mut valid = 0usize;
    let mut bad = 0usize;
    let mut cursor = -1.0f64;
    for &(t, lvl) in timeline {
        if t < cursor || lvl == idle {
            continue;
        }
        // Reject glitches narrower than half a bit.
        if timeline_level_at(timeline, init_high, t + 0.5 * bit_ms) == idle {
            continue;
        }
        let mut byte = 0u8;
        for bit in 0..8usize {
            let mut s = timeline_level_at(timeline, init_high, t + (1.5 + bit as f64) * bit_ms);
            if inverted {
                s = !s;
            }
            if s {
                byte |= 1 << bit;
            }
        }
        let stop = timeline_level_at(timeline, init_high, t + 9.5 * bit_ms);
        if stop == idle {
            valid += 1;
            if bytes.len() < 32 {
                bytes.push(byte);
            }
            cursor = t + 9.2 * bit_ms;
        } else {
            bad += 1;
            cursor = t + bit_ms;
        }
    }
    if valid > 0 && bad * 4 <= valid {
        Some((bytes, valid, bad))
    } else {
        None
    }
}

fn summarize_midi(bytes: &[u8]) -> Option<String> {
    let mut msgs = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() && msgs.len() < 3 {
        let st = bytes[i];
        if st < 0x80 {
            i += 1;
            continue;
        }
        let hi = st & 0xF0;
        let ch = (st & 0x0F) + 1;
        match hi {
            0x80 if i + 2 < bytes.len() && bytes[i + 1] < 0x80 && bytes[i + 2] < 0x80 => {
                msgs.push(format!("Note Off ch{ch} note={}", bytes[i + 1]));
                i += 3;
            }
            0x90 if i + 2 < bytes.len() && bytes[i + 1] < 0x80 && bytes[i + 2] < 0x80 => {
                if bytes[i + 2] == 0 {
                    msgs.push(format!("Note Off ch{ch} note={}", bytes[i + 1]));
                } else {
                    msgs.push(format!("Note On ch{ch} note={} vel={}", bytes[i + 1], bytes[i + 2]));
                }
                i += 3;
            }
            0xB0 if i + 2 < bytes.len() && bytes[i + 1] < 0x80 && bytes[i + 2] < 0x80 => {
                msgs.push(format!("CC ch{ch} #{}={}", bytes[i + 1], bytes[i + 2]));
                i += 3;
            }
            0xC0 if i + 1 < bytes.len() && bytes[i + 1] < 0x80 => {
                msgs.push(format!("PC ch{ch} #{}", bytes[i + 1]));
                i += 2;
            }
            0xF0 => {
                if st == 0xF8 {
                    msgs.push("Clock".into());
                } else if st == 0xFE {
                    msgs.push("Active Sensing".into());
                } else if st == 0xF0 {
                    msgs.push("SysEx".into());
                    break;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    (!msgs.is_empty()).then(|| format!("MIDI: {}", msgs.join(", ")))
}

fn summarize_ascii(bytes: &[u8]) -> Option<String> {
    let printable = bytes
        .iter()
        .filter(|&&b| (0x20..=0x7E).contains(&b) || matches!(b, b'\r' | b'\n' | b'\t'))
        .count();
    if printable < 3 || printable * 4 < bytes.len() * 3 {
        return None;
    }
    let mut s = String::new();
    for &b in bytes {
        match b {
            b'\r' => s.push_str("\\r"),
            b'\n' => s.push_str("\\n"),
            b'\t' => s.push_str("\\t"),
            0x20..=0x7E => s.push(b as char),
            _ => s.push('.'),
        }
    }
    Some(format!("ASCII: \"{s}\""))
}

/// Decodes 8N1 UART bytes from a pin edge timeline, trying normal (idle HIGH) and inverted polarities.
pub fn decode_uart_8n1(timeline: &[(f64, bool)], baud: u32) -> Option<UartDecode> {
    let norm = try_decode_uart_8n1(timeline, baud, false);
    let inv = try_decode_uart_8n1(timeline, baud, true);
    let (bytes, inverted) = match (norm, inv) {
        (Some((nb, nv, nbad)), Some((ib, iv, ibad))) => {
            if nv > iv || (nv == iv && nbad <= ibad) {
                (nb, false)
            } else {
                (ib, true)
            }
        }
        (Some((nb, _, _)), None) => (nb, false),
        (None, Some((ib, _, _))) => (ib, true),
        (None, None) => return None,
    };
    let summary = if baud == 31_250 {
        summarize_midi(&bytes).or_else(|| summarize_ascii(&bytes)).unwrap_or_default()
    } else {
        summarize_ascii(&bytes).or_else(|| summarize_midi(&bytes)).unwrap_or_default()
    };
    Some(UartDecode { baud, inverted, bytes, summary })
}

/// What changed in one step, compared with the baseline.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Activity {
    pub pins: Vec<PinHit>,
    pub adcs: Vec<AdcHit>,
    /// Non-EEPROM I2C devices whose read-only raw bytes changed across the listen window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub i2c_changes: Vec<I2cPeekFinding>,
    /// Decoded 8N1 UART frames for any serial / serial-burst pin captured in this step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uart: Vec<PinUart>,
    /// Pins that were already busy at rest and moved again (not reported).
    pub busy_moved: u32,
}

/// The smallest swing that counts as a knob turn, in ADC counts (12 bit).
const ADC_MIN_SPAN: u16 = 150;

impl Activity {
    pub fn is_empty(&self) -> bool {
        self.pins.is_empty() && self.adcs.is_empty() && self.i2c_changes.is_empty()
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
        for pk in &self.i2c_changes {
            out.push(format!("I2C {}", pk.describe()));
        }
        for u in &self.uart {
            out.push(u.describe());
        }
        out
    }

    /// Runs the 8N1 soft-decoder on any serial / serial-burst pin using its captured edge timeline.
    pub fn attach_uart(&mut self, timelines: &[(usize, Vec<(f64, bool)>)]) {
        self.uart.clear();
        for p in &self.pins {
            let baud = match p.kind {
                PinKind::SerialBurst { baud } | PinKind::Serial { baud } => baud,
                _ => continue,
            };
            let Some((_, tl)) = timelines.iter().find(|(pin, _)| *pin == p.pin) else {
                continue;
            };
            if let Some(decode) = decode_uart_8n1(tl, baud) {
                self.uart.push(PinUart {
                    pin: p.pin,
                    pad: p.pad.clone(),
                    gpio: p.gpio.clone(),
                    decode,
                });
            }
        }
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
        act.i2c_changes = I2cPeekFinding::from_res(res)
            .into_iter()
            .filter(|pk| pk.changed && !pk.auto_inc)
            .collect();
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
            pull_hi: [0; 4],
            pull_lo: [0; 4],
            i2c_tested: 0,
            i2c_ack: [[0; 4]; crate::abi::I2C_BUSES],
            fl_dcd_len: 0,
            fl_sdram_br0: 0,
            i2c_peeks: Vec::new(),
            pull_lo_22k: [0; 4],
            pairs: Vec::new(),
            extra_i2c: Vec::new(),
            rails: Vec::new(),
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

    #[test]
    fn pull_map_and_i2c_bus_findings_decode_cleanly() {
        let mut r = quiet_res();
        r.pull_hi[1] = 1 << 24; // GPIO_B1_08 (Stomp)
        r.pull_lo[0] = 1 << 4; // GPIO_AD_B0_04 (BOOT_MODE0)
        let pm = PullMap::from_res(&r, crate::pads::WATCH_ALL);
        assert_eq!(pm.ext_pull_up, vec!["GPIO_B1_08 (GPIO2_IO24)".to_string()]);
        assert_eq!(pm.ext_pull_down, vec!["GPIO_AD_B0_04 (GPIO1_IO04)".to_string()]);
        assert!(pm.floating_count > 50);

        r.i2c_tested = (1 << 1) | (1 << 2);
        r.i2c_ack[1][0x4A >> 5] |= 1 << (0x4A & 31);
        r.i2c_ack[1][0x4C >> 5] |= 1 << (0x4C & 31);
        r.i2c_ack[2][0x10 >> 5] |= 1 << (0x10 & 31);
        r.i2c_ack[2][0x53 >> 5] |= 1 << (0x53 & 31);
        let buses = I2cBusFinding::from_res(&r);
        assert_eq!(buses.len(), 2);
        assert_eq!(buses[0].bus, "LPI2C2");
        assert_eq!(buses[0].addrs, vec![0x4A, 0x4C]);
        assert!(buses[0].describe().contains("PCM1863"));
        assert!(buses[0].describe().contains("PCM1789"));
        assert_eq!(buses[1].bus, "LPI2C2_ALT");
        assert_eq!(buses[1].addrs, vec![0x10, 0x53]);
        assert!(buses[1].describe().contains("AK4619VN"));
        assert!(buses[1].describe().contains("24Cxx"));

        r.i2c_peeks.push(crate::abi::I2cPeek {
            bus: 3, // LPI2C3
            addr: 0x2C,
            flags: 0b111, // pre_ok | post_ok | changed
            pre: [0x80; 16],
            post: [0x42; 16],
        });
        let base = Baseline::from_res(&quiet_res(), crate::pads::WATCH_ALL);
        let act = Activity::diff(&r, &base);
        assert!(!act.is_empty());
        assert_eq!(act.i2c_changes.len(), 1);
        assert!(act.lines()[0].contains("LPI2C3 0x2C"));
        assert!(act.lines()[0].contains("CHANGED"));
    }

    #[test]
    fn cyclic_i2c_auto_increment_is_suppressed_from_changes() {
        // Exact AK4619VN 16-byte snapshots from TONEX One+ v0.1.7 report (21-register wraparound).
        let pre = [0x0C, 0x0C, 0x00, 0x22, 0x22, 0x30, 0x30, 0x30, 0x30, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x18];
        let post = [0x18, 0x04, 0x05, 0x0A, 0x00, 0x0C, 0x0C, 0x00, 0x22, 0x22, 0x30, 0x30, 0x30, 0x30, 0x00, 0x00];
        assert!(is_cyclic_i2c_shift(&pre, &post));
        assert!(!is_cyclic_i2c_shift(&[0x80; 16], &[0x42; 16]));

        let mut r = quiet_res();
        r.i2c_peeks.push(crate::abi::I2cPeek { bus: 2, addr: 0x10, flags: 0b111, pre, post });
        let peeks = I2cPeekFinding::from_res(&r);
        assert!(peeks[0].auto_inc);
        assert!(peeks[0].describe().contains("auto-incrementing"));

        let base = Baseline::from_res(&quiet_res(), crate::pads::WATCH_ALL);
        let act = Activity::diff(&r, &base);
        assert!(act.i2c_changes.is_empty(), "auto-increment wrap should not spam controls");
    }

    #[test]
    fn uart_8n1_decodes_midi_ascii_and_inverted_timelines() {
        fn synth_uart(bytes: &[u8], baud: u32, inverted: bool) -> Vec<(f64, bool)> {
            let bit_ms = 1000.0 / baud as f64;
            let idle = !inverted;
            let mut cur = idle;
            let mut t = 10.0;
            let mut tl = Vec::new();
            let mut emit = |ts: f64, lvl: bool| {
                if lvl != cur {
                    tl.push((ts, lvl));
                    cur = lvl;
                }
            };
            for &b in bytes {
                emit(t, !idle); // start bit
                t += bit_ms;
                for i in 0..8 {
                    let bit = (b >> i) & 1 != 0;
                    emit(t, if inverted { !bit } else { bit });
                    t += bit_ms;
                }
                emit(t, idle); // stop bit
                t += bit_ms * 1.5;
            }
            tl
        }

        let midi_tl = synth_uart(&[0x90, 0x3C, 0x64], 31_250, false);
        let dec = decode_uart_8n1(&midi_tl, 31_250).unwrap();
        assert!(!dec.inverted);
        assert_eq!(dec.bytes, vec![0x90, 0x3C, 0x64]);
        assert!(dec.summary.contains("Note On ch1 note=60 vel=100"), "{}", dec.summary);

        let inv_tl = synth_uart(&[0xB0, 0x07, 0x7F], 31_250, true);
        let dec_inv = decode_uart_8n1(&inv_tl, 31_250).unwrap();
        assert!(dec_inv.inverted);
        assert_eq!(dec_inv.bytes, vec![0xB0, 0x07, 0x7F]);
        assert!(dec_inv.summary.contains("CC ch1 #7=127"), "{}", dec_inv.summary);

        let ascii_tl = synth_uart(b"OK\r\n", 115_200, false);
        let dec_ascii = decode_uart_8n1(&ascii_tl, 115_200).unwrap();
        assert_eq!(dec_ascii.bytes, b"OK\r\n");
        assert!(dec_ascii.summary.contains("ASCII: \"OK\\r\\n\""), "{}", dec_ascii.summary);
    }

    #[test]
    fn pull_down_strength_split_and_net_couplings_decode() {
        let mut r = quiet_res();
        r.fw_version = crate::abi::FW_VERSION;
        r.pull_lo[0] = (1 << 4) | (1 << 8); // AD_B0_04 (strong), AD_B0_08 (weak)
        r.pull_lo_22k[0] = 1 << 4;
        let pm = PullMap::from_res(&r, crate::pads::WATCH_ALL);
        assert_eq!(pm.strong_pull_down, vec!["GPIO_AD_B0_04 (GPIO1_IO04)".to_string()]);
        assert_eq!(pm.weak_pull_down, vec!["GPIO_AD_B0_08 (GPIO1_IO08)".to_string()]);

        r.pairs.push(crate::abi::PinPair { a: 5, b: 32 + 15, kind: 1, flags: 1 });
        r.pairs.push(crate::abi::PinPair { a: 32 + 28, b: 64 + 17, kind: 2, flags: 1 });
        let nc = NetCoupling::from_res(&r);
        assert_eq!(nc.len(), 2);
        assert!(nc[0].describe().contains("GPIO_AD_B0_05 (GPIO1_IO05) <-> GPIO_B0_15 (GPIO2_IO15)"));
        assert!(nc[1].describe().contains("22k PU on GPIO_B1_12 (GPIO2_IO28) -> GPIO_SD_B0_05 (GPIO3_IO17) went HIGH"));
    }

    #[test]
    fn rail_findings_and_extra_i2c_describe_cleanly() {
        let mut r = quiet_res();
        r.extra_i2c.push(crate::abi::ExtraI2c { scl: 34, sda: 38, addr: 0x3C });
        let ex = ExtraI2cFinding::from_res(&r);
        assert_eq!(ex.len(), 1);
        assert!(ex[0].describe().contains("0x3C") && ex[0].describe().contains("OLED"));

        r.rails.push(crate::abi::RailProbe {
            pin: 32, // GPIO_B0_00 (PCM1789 RST)
            flags: 0b101, // ok + reacted
            adc_ch: 0xFF,
            i2c_new_bus: 1, // LPI2C2
            i2c_new_addr: 0x4C,
            i2c_new_cnt: 1,
            burst_pin: 0xFF,
            adc_before: 0,
            adc_after: 0,
            burst_edges: 0,
            burst_min_gap: u32::MAX,
            rose: [0; 4],
            fell: [0; 4],
        });
        r.rails.push(crate::abi::RailProbe {
            pin: 8, // GPIO_AD_B0_08
            flags: 0b010, // contention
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
        let rf = RailFinding::from_res(&r);
        assert_eq!(rf.len(), 2);
        assert!(rf[0].describe().contains("NEW I2C LPI2C2 0x4C") && rf[0].describe().contains("PCM1789"));
        assert!(rf[1].describe().contains("hard-LOW / contention"));

        r.rails.push(crate::abi::RailProbe {
            pin: 39, // GPIO_B0_07 driven HIGH by companion MCU
            flags: 0b1010, // active_low | contention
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
        let rf2 = RailFinding::from_res(&r);
        assert!(rf2[2].active_low && rf2[2].describe().contains("[RESET_B low-pulse]") && rf2[2].describe().contains("hard-HIGH / driven output"));
    }
}

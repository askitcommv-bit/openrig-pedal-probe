//! What the app and the probe program exchange in the pedal's RAM: the Rust side of
//! `fw/probe_abi.h`. The tests pin every offset to the C layout.

pub const ABI: u32 = 6;
/// The probe firmware this app carries (`PROBE_FW_VERSION` in `fw/probe_abi.h`).
pub const FW_VERSION: u32 = 0x0000_0308;
pub const IMAGE_ADDR: u32 = 0x2000_0000;
pub const CTRL_ADDR: u32 = 0x2023_0000;
pub const RES_ADDR: u32 = 0x2023_1000;
pub const LOG_ADDR: u32 = 0x2024_0000;
pub const LOG_MAX: usize = 32768;
pub const CTRL_MAGIC: u32 = 0x4342_5250;
pub const RES_MAGIC: u32 = 0x5242_5250;
pub const MODE_LISTEN: u32 = 1;
pub const MODE_FLASH: u32 = 2;
pub const MODE_RAIL: u32 = 3;
pub const FLAG_PULL_SCAN: u32 = 1 << 0;
pub const FLAG_FLOAT_PULLUP: u32 = 1 << 1;
pub const FLAG_I2C_SCAN: u32 = 1 << 2;
pub const FLAG_I2C_PEEK: u32 = 1 << 3;
pub const FLAG_NET_SCAN: u32 = 1 << 4;
pub const FLAG_RAIL_NO_RESET: u32 = 1 << 5;
pub const FLAG_PULL_LO_PULLUP: u32 = 1 << 6;
pub const PINS: usize = 128;
pub const ADC_CH: usize = 32;
pub const MAX_IVT: usize = 16;
pub const I2C_BUSES: usize = 8;
pub const I2C_MAX_PEEKS: usize = 6;
pub const I2C_PEEK_LEN: usize = 16;
pub const MAX_PAIRS: usize = 32;
pub const MAX_EXTRA_I2C: usize = 16;
pub const MAX_RAILS: usize = 40;
pub const RES_SIZE: usize = 5300;

pub const ST_BAD_CTRL: u32 = 1 << 0;
pub const ST_FLASH_INIT: u32 = 1 << 1;
pub const ST_FLASH_READ: u32 = 1 << 2;
pub const ST_NO_WATCHDOG: u32 = 1 << 3;
pub const ST_FLASH_UNSURE: u32 = 1 << 4;

/// The probe program, built by `fw/build.py`.
pub const PROBE_BIN: &[u8] = include_bytes!("../fw/build/probe.bin");

/// The probe image as the boot ROM wants it: an image vector table at `IMAGE_ADDR`, boot data
/// right after it, and the code at `IMAGE_ADDR + 0x40` (where `fw/link.ld` links it).
pub fn image() -> Vec<u8> {
    let size = (0x40 + PROBE_BIN.len()).div_ceil(0x100) * 0x100;
    let mut img = vec![0u8; size];
    let words = [0x4020_00D1, IMAGE_ADDR + 0x41, 0, 0, IMAGE_ADDR + 0x20, IMAGE_ADDR, 0, 0];
    for (i, w) in words.iter().enumerate() {
        img[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    img[0x20..0x24].copy_from_slice(&IMAGE_ADDR.to_le_bytes());
    img[0x24..0x28].copy_from_slice(&(size as u32).to_le_bytes());
    img[0x40..0x40 + PROBE_BIN.len()].copy_from_slice(PROBE_BIN);
    img
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ctrl {
    pub mode: u32,
    pub window_ms: u32,
    pub watch: [u32; 4],
    pub adc_mask: u32,
    pub drive_hi: [u32; 4],
    pub seq: u32,
    pub flags: u32,
    pub rail_mask: [u32; 4],
}

impl Ctrl {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = vec![CTRL_MAGIC, ABI, self.mode, self.window_ms];
        w.extend(self.watch);
        w.push(self.adc_mask);
        w.extend(self.drive_hi);
        w.push(self.seq);
        w.push(self.flags);
        w.extend(self.rail_mask);
        w.extend([0u32; 3]);
        w.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Ivt {
    pub off: u32,
    pub entry: u32,
    pub self_addr: u32,
    pub boot_data: u32,
    pub start: u32,
    pub size: u32,
    pub csf: u32,
    pub dcd: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct I2cPeek {
    pub bus: u8,
    pub addr: u8,
    /// bit 0: pre_ok, bit 1: post_ok, bit 2: changed (pre != post)
    pub flags: u8,
    pub pre: [u8; I2C_PEEK_LEN],
    pub post: [u8; I2C_PEEK_LEN],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PinPair {
    pub a: u8,
    pub b: u8,
    /// 1 = floating pads passively coupled, 2 = weak pull-down pad nudged `b`
    pub kind: u8,
    /// bit 0: `b` went HIGH (else went LOW)
    pub flags: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExtraI2c {
    pub scl: u8,
    pub sda: u8,
    pub addr: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RailProbe {
    pub pin: u8,
    /// bit 0: ok (reached HIGH at DSE=1), bit 1: contention (aborted at 20 us), bit 2: reacted
    pub flags: u8,
    pub adc_ch: u8,
    pub i2c_new_bus: u8,
    pub i2c_new_addr: u8,
    pub i2c_new_cnt: u8,
    pub burst_pin: u8,
    pub adc_before: u16,
    pub adc_after: u16,
    pub burst_edges: u32,
    pub burst_min_gap: u32,
    pub rose: [u32; 4],
    pub fell: [u32; 4],
}

/// What one probe run sends back.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Res {
    pub fw_version: u32,
    pub mode: u32,
    pub seq: u32,
    pub status: u32,
    pub cpu_hz: u32,
    pub window_cycles: u32,
    pub polls: u32,
    pub n_log: u32,
    pub log_dropped: u32,
    pub adc_rounds: u32,
    pub init: [u32; 4],
    pub fin: [u32; 4],
    pub edges: Vec<u32>,
    pub min_gap: Vec<u32>,
    pub first_edge: Vec<u32>,
    pub adc_min: Vec<u16>,
    pub adc_max: Vec<u16>,
    pub adc_sum: Vec<u32>,
    pub adc_n: Vec<u32>,
    pub fl_jedec: u32,
    pub fl_sr: u32,
    pub fl_size: u32,
    pub fl_mode: u32,
    pub fl_tag0: u32,
    pub fl_tag400: u32,
    pub fl_read: u32,
    pub ivt: Vec<Ivt>,
    pub used: [u32; 16],
    #[serde(default)]
    pub pull_hi: [u32; 4],
    #[serde(default)]
    pub pull_lo: [u32; 4],
    #[serde(default)]
    pub i2c_tested: u32,
    #[serde(default)]
    pub i2c_ack: [[u32; 4]; I2C_BUSES],
    #[serde(default)]
    pub fl_dcd_len: u32,
    #[serde(default)]
    pub fl_sdram_br0: u32,
    #[serde(default)]
    pub i2c_peeks: Vec<I2cPeek>,
    #[serde(default)]
    pub pull_lo_22k: [u32; 4],
    #[serde(default)]
    pub pairs: Vec<PinPair>,
    #[serde(default)]
    pub extra_i2c: Vec<ExtraI2c>,
    #[serde(default)]
    pub rails: Vec<RailProbe>,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u32(&mut self) -> u32 {
        let v = u32::from_le_bytes(self.b[self.at..self.at + 4].try_into().unwrap());
        self.at += 4;
        v
    }
    fn u16(&mut self) -> u16 {
        let v = u16::from_le_bytes(self.b[self.at..self.at + 2].try_into().unwrap());
        self.at += 2;
        v
    }
    fn u32s<const N: usize>(&mut self) -> [u32; N] {
        std::array::from_fn(|_| self.u32())
    }
    fn vec32(&mut self, n: usize) -> Vec<u32> {
        (0..n).map(|_| self.u32()).collect()
    }
}

impl Res {
    /// Parses the result block; `None` unless the probe finished and wrote its magic last.
    pub fn parse(b: &[u8]) -> Option<Res> {
        if b.len() < RES_SIZE {
            return None;
        }
        let mut r = Reader { b, at: 0 };
        if r.u32() != RES_MAGIC || r.u32() != ABI {
            return None;
        }
        let fw_version = r.u32();
        let mode = r.u32();
        let seq = r.u32();
        let status = r.u32();
        let cpu_hz = r.u32();
        let window_cycles = r.u32();
        let polls = r.u32();
        let n_log = r.u32().min(LOG_MAX as u32);
        let log_dropped = r.u32();
        let adc_rounds = r.u32();
        let init = r.u32s::<4>();
        let fin = r.u32s::<4>();
        let edges = r.vec32(PINS);
        let min_gap = r.vec32(PINS);
        let first_edge = r.vec32(PINS);
        let adc_min = (0..ADC_CH).map(|_| r.u16()).collect();
        let adc_max = (0..ADC_CH).map(|_| r.u16()).collect();
        let adc_sum = r.vec32(ADC_CH);
        let adc_n = r.vec32(ADC_CH);
        debug_assert_eq!(r.at, 2000);
        let fl_jedec = r.u32();
        let fl_sr = r.u32();
        let fl_size = r.u32();
        let fl_mode = r.u32();
        let fl_tag0 = r.u32();
        let fl_tag400 = r.u32();
        let fl_read = r.u32();
        let n_ivt = (r.u32() as usize).min(MAX_IVT);
        let all: Vec<Ivt> = (0..MAX_IVT)
            .map(|_| {
                let [off, entry, self_addr, boot_data, start, size, csf, dcd] = r.u32s::<8>();
                Ivt { off, entry, self_addr, boot_data, start, size, csf, dcd }
            })
            .collect();
        let used = r.u32s::<16>();
        debug_assert_eq!(r.at, 2608);
        let pull_hi = r.u32s::<4>();
        let pull_lo = r.u32s::<4>();
        let i2c_tested = r.u32();
        let i2c_ack = std::array::from_fn(|_| r.u32s::<4>());
        let fl_dcd_len = r.u32();
        let fl_sdram_br0 = r.u32();
        debug_assert_eq!(r.at, 2780);
        let n_peeks = (r.u32() as usize).min(I2C_MAX_PEEKS);
        let mut all_peeks = Vec::with_capacity(I2C_MAX_PEEKS);
        for _ in 0..I2C_MAX_PEEKS {
            let bus = r.b[r.at];
            let addr = r.b[r.at + 1];
            let flags = r.b[r.at + 2];
            r.at += 4;
            let mut pre = [0u8; I2C_PEEK_LEN];
            pre.copy_from_slice(&r.b[r.at..r.at + I2C_PEEK_LEN]);
            r.at += I2C_PEEK_LEN;
            let mut post = [0u8; I2C_PEEK_LEN];
            post.copy_from_slice(&r.b[r.at..r.at + I2C_PEEK_LEN]);
            r.at += I2C_PEEK_LEN;
            all_peeks.push(I2cPeek { bus, addr, flags, pre, post });
        }
        debug_assert_eq!(r.at, 3000);
        let pull_lo_22k = r.u32s::<4>();
        let n_pairs = (r.u32() as usize).min(MAX_PAIRS);
        let mut all_pairs = Vec::with_capacity(MAX_PAIRS);
        for _ in 0..MAX_PAIRS {
            let a = r.b[r.at];
            let b = r.b[r.at + 1];
            let kind = r.b[r.at + 2];
            let flags = r.b[r.at + 3];
            r.at += 4;
            all_pairs.push(PinPair { a, b, kind, flags });
        }
        debug_assert_eq!(r.at, 3148);
        let n_extra_i2c = (r.u32() as usize).min(MAX_EXTRA_I2C);
        let mut all_extra_i2c = Vec::with_capacity(MAX_EXTRA_I2C);
        for _ in 0..MAX_EXTRA_I2C {
            let scl = r.b[r.at];
            let sda = r.b[r.at + 1];
            let addr = r.b[r.at + 2];
            r.at += 4;
            all_extra_i2c.push(ExtraI2c { scl, sda, addr });
        }
        debug_assert_eq!(r.at, 3216);
        let n_rails = (r.u32() as usize).min(MAX_RAILS);
        let mut all_rails = Vec::with_capacity(MAX_RAILS);
        for _ in 0..MAX_RAILS {
            let pin = r.b[r.at];
            let flags = r.b[r.at + 1];
            let adc_ch = r.b[r.at + 2];
            let i2c_new_bus = r.b[r.at + 3];
            let i2c_new_addr = r.b[r.at + 4];
            let i2c_new_cnt = r.b[r.at + 5];
            let burst_pin = r.b[r.at + 6];
            r.at += 8;
            let adc_before = r.u16();
            let adc_after = r.u16();
            let burst_edges = r.u32();
            let burst_min_gap = r.u32();
            let rose = r.u32s::<4>();
            let fell = r.u32s::<4>();
            all_rails.push(RailProbe {
                pin, flags, adc_ch, i2c_new_bus, i2c_new_addr, i2c_new_cnt, burst_pin,
                adc_before, adc_after, burst_edges, burst_min_gap, rose, fell,
            });
        }
        debug_assert_eq!(r.at, RES_SIZE);
        Some(Res {
            fw_version, mode, seq, status, cpu_hz, window_cycles, polls, n_log, log_dropped, adc_rounds,
            init, fin, edges, min_gap, first_edge, adc_min, adc_max, adc_sum, adc_n,
            fl_jedec, fl_sr, fl_size, fl_mode, fl_tag0, fl_tag400, fl_read,
            ivt: all[..n_ivt].to_vec(),
            used,
            pull_hi,
            pull_lo,
            i2c_tested,
            i2c_ack,
            fl_dcd_len,
            fl_sdram_br0,
            i2c_peeks: all_peeks[..n_peeks].to_vec(),
            pull_lo_22k,
            pairs: all_pairs[..n_pairs].to_vec(),
            extra_i2c: all_extra_i2c[..n_extra_i2c].to_vec(),
            rails: all_rails[..n_rails].to_vec(),
        })
    }

    /// Seconds the window lasted.
    pub fn window_s(&self) -> f64 {
        if self.cpu_hz == 0 { 0.0 } else { self.window_cycles as f64 / self.cpu_hz as f64 }
    }

    /// Pin reads per second during the window.
    pub fn sample_rate(&self) -> f64 {
        let s = self.window_s();
        if s > 0.0 { self.polls as f64 / s } else { 0.0 }
    }
}

/// One pin change from the log: when, which GPIO port, the port's watched bits after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rec {
    pub cycles: u64,
    pub port: u8,
    pub value: u32,
}

pub fn parse_log(b: &[u8]) -> Vec<Rec> {
    b.as_chunks::<8>()
        .0
        .iter()
        .map(|c| {
            let meta = u32::from_le_bytes(c[0..4].try_into().unwrap());
            Rec { cycles: ((meta >> 2) as u64) << 4, port: (meta & 3) as u8, value: u32::from_le_bytes(c[4..8].try_into().unwrap()) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fw_version_and_abi_match_c_header() {
        let h = include_str!("../fw/probe_abi.h");
        let parse_define = |name: &str| -> u32 {
            let line = h
                .lines()
                .find(|l| l.starts_with("#define ") && l.split_whitespace().nth(1) == Some(name))
                .unwrap_or_else(|| panic!("missing #define {name} in fw/probe_abi.h"));
            let tok = line.split_whitespace().nth(2).unwrap().trim_end_matches('u');
            if let Some(hex) = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")) {
                u32::from_str_radix(hex, 16).unwrap()
            } else {
                tok.parse().unwrap()
            }
        };
        assert_eq!(ABI, parse_define("PROBE_ABI"));
        assert_eq!(FW_VERSION, parse_define("PROBE_FW_VERSION"));
    }

    #[test]
    fn the_control_block_matches_the_c_layout() {
        let c = Ctrl { mode: MODE_LISTEN, window_ms: 3000, watch: [1, 2, 3, 4], adc_mask: 0x8000_0001, drive_hi: [0, 0x20, 0, 0], seq: 7, flags: FLAG_PULL_SCAN | FLAG_I2C_SCAN, rail_mask: [0xA, 0xB, 0xC, 0xD] };
        let b = c.to_bytes();
        assert_eq!(b.len(), 88);
        let w = |i: usize| u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!((w(0), w(1), w(2), w(3)), (CTRL_MAGIC, ABI, MODE_LISTEN, 3000));
        assert_eq!((w(4), w(7), w(8), w(10), w(13), w(14), w(15), w(18)), (1, 4, 0x8000_0001, 0x20, 7, FLAG_PULL_SCAN | FLAG_I2C_SCAN, 0xA, 0xD));
    }

    fn res_bytes() -> Vec<u8> {
        let mut b = vec![0u8; RES_SIZE];
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, RES_MAGIC);
        put(4, ABI);
        put(8, 0x100);
        put(24, 600_000_000);
        put(28, 1_800_000_000);
        put(32, 90_000_000);
        put(80 + 4 * 37, 12); // edges of GPIO2 bit 5
        put(2000, 0x0018_40EF); // JEDEC
        put(2028, 2); // two IVTs
        put(2032, 0x1000);
        put(2032 + 32, 0x20_0000);
        put(2032 + 32 * 16 + 4, 0x8000_0001); // used[1]
        put(3000, 0x0000_0010); // pull_lo_22k[0]
        put(3016, 1); // pair_count = 1
        put(3148, 1); // extra_i2c_count = 1
        put(3216, 1); // rail_count = 1
        b[3020..3024].copy_from_slice(&[5, 47, 1, 1]); // AD_B0_05 <-> B0_15, kind 1, HIGH
        b[3152..3156].copy_from_slice(&[34, 38, 0x3C, 0]);
        b[3220..3228].copy_from_slice(&[32, 0b101, 0xFF, 1, 0x4C, 1, 0xFF, 0]);
        b
    }

    #[test]
    fn results_parse_at_the_c_offsets() {
        let r = Res::parse(&res_bytes()).unwrap();
        assert_eq!((r.fw_version, r.cpu_hz), (0x100, 600_000_000));
        assert_eq!(r.edges[37], 12);
        assert!((r.window_s() - 3.0).abs() < 1e-9);
        assert!((r.sample_rate() - 30e6).abs() < 1.0);
        assert_eq!(r.fl_jedec, 0x0018_40EF);
        assert_eq!(r.ivt.iter().map(|i| i.off).collect::<Vec<_>>(), vec![0x1000, 0x20_0000]);
        assert_eq!(r.used[1], 0x8000_0001);
        assert_eq!(r.pull_lo_22k[0], 0x0000_0010);
        assert_eq!(r.pairs, vec![PinPair { a: 5, b: 47, kind: 1, flags: 1 }]);
        assert_eq!(r.extra_i2c, vec![ExtraI2c { scl: 34, sda: 38, addr: 0x3C }]);
        assert_eq!(r.rails.len(), 1);
        assert_eq!((r.rails[0].pin, r.rails[0].flags, r.rails[0].i2c_new_bus, r.rails[0].i2c_new_addr), (32, 0b101, 1, 0x4C));
    }

    #[test]
    fn a_result_without_the_magic_is_ignored() {
        let mut b = res_bytes();
        b[0] = 0;
        assert!(Res::parse(&b).is_none());
        assert!(Res::parse(&b[..100]).is_none());
    }

    #[test]
    fn log_records_unpack_time_and_port() {
        let mut b = Vec::new();
        b.extend((((1000u32 >> 4) << 2) | 2).to_le_bytes());
        b.extend(0xABCDu32.to_le_bytes());
        let l = parse_log(&b);
        assert_eq!(l, vec![Rec { cycles: 992, port: 2, value: 0xABCD }]);
    }

    #[test]
    fn the_image_starts_with_a_vector_table_pointing_at_the_code() {
        let img = image();
        assert_eq!(img.len() % 0x100, 0);
        assert_eq!(&img[0..4], &0x4020_00D1u32.to_le_bytes());
        assert_eq!(&img[4..8], &(IMAGE_ADDR + 0x41).to_le_bytes());
        assert_eq!(&img[0x24..0x28], &(img.len() as u32).to_le_bytes());
        assert_eq!(&img[0x40..0x40 + PROBE_BIN.len()], PROBE_BIN);
        assert!(img.len() <= 0x8000, "fits the DTCM window the probe is linked for");
    }
}

//! A pretend pedal for screenshots and for trying the app without hardware
//! (`OPENRIG_PROBE_DEMO=1`, or a scene name to open the app part-way through). Everything it
//! returns is made up, and the app says DEMO while it runs.

use crate::abi::{self, Ctrl, Ivt, Res, ADC_CH, PINS};
use crate::flow::{ScreenAnswer, Session, Step, CONTROL_MS, QUIET_MS, SANITY_MS};
use crate::sdp::ChipInfo;
use crate::worker::{Backend, BootInfo, RunOut};
use anyhow::Result;
use std::time::Duration;

const HZ: u32 = 528_000_000;

fn base(seq: u32, mode: u32, window_ms: u32) -> Res {
    let cycles = HZ / 1000 * window_ms;
    let mut r = Res {
        fw_version: abi::FW_VERSION,
        mode,
        seq,
        status: 0,
        cpu_hz: HZ,
        window_cycles: cycles,
        polls: (window_ms as f64 / 1000.0 * 21.4e6) as u32,
        n_log: 0,
        log_dropped: 0,
        adc_rounds: window_ms,
        init: [0x8F7F_C3F0, 0xFF0F_00FF, 0x0003_F03F, 0x0000_0000],
        fin: [0x8F7F_C3F0, 0xFF0F_00FF, 0x0003_F03F, 0x0000_0000],
        edges: vec![0; PINS],
        min_gap: vec![u32::MAX; PINS],
        first_edge: vec![u32::MAX; PINS],
        adc_min: vec![0; ADC_CH],
        adc_max: vec![0; ADC_CH],
        adc_sum: vec![0; ADC_CH],
        adc_n: vec![0; ADC_CH],
        fl_jedec: 0,
        fl_sr: 0,
        fl_size: 0,
        fl_mode: 0,
        fl_tag0: 0,
        fl_tag400: 0,
        fl_read: 0,
        ivt: Vec::new(),
        used: [0; 16],
        pull_hi: [0x0000_3000, 0x0000_0030, 0, 0],
        pull_lo: [0, 0, 0, 0],
        i2c_tested: 1 << 1,
        i2c_ack: {
            let mut a = [[0u32; 4]; abi::I2C_BUSES];
            a[1][0x4A >> 5] |= 1 << (0x4A & 31);
            a[1][0x53 >> 5] |= 1 << (0x53 & 31);
            a
        },
        fl_dcd_len: 184,
        fl_sdram_br0: 0x8000_001B,
        i2c_peeks: Vec::new(),
        pull_lo_22k: [0; 4],
        pairs: Vec::new(),
        extra_i2c: Vec::new(),
        rails: Vec::new(),
    };
    for c in 0..21usize {
        let level: u16 = [1830, 40, 4090, 2210, 980, 12, 3010, 2048, 3300, 640, 4080, 25, 1500, 2600, 3500, 210][c % 16];
        r.adc_min[c] = level.saturating_sub(6);
        r.adc_max[c] = level.saturating_add(6).min(4095);
        r.adc_n[c] = 120;
        r.adc_sum[c] = level as u32 * 120;
    }
    // A codec's word clock keeps running while the main chip waits: 48 kHz on GPIO_B1_14.
    r.edges[32 + 30] = 96_000 * window_ms / 1000;
    r.min_gap[32 + 30] = HZ / 96_000;
    r.first_edge[32 + 30] = 4_000;
    r
}

fn press(r: &mut Res, pin: usize, times: u32, bounce: bool) {
    r.edges[pin] = times * 2 + if bounce { 6 } else { 0 };
    r.min_gap[pin] = if bounce { HZ / 6000 } else { HZ / 5 };
    r.first_edge[pin] = HZ;
}

fn turn(r: &mut Res, ch: usize, lo: u16, hi: u16) {
    r.adc_min[ch] = lo;
    r.adc_max[ch] = hi;
}

/// What the pretend pedal does in its `n`th listen after the quiet one.
fn listen(seq: u32, window_ms: u32, n: u32) -> Res {
    let mut r = base(seq, abi::MODE_LISTEN, window_ms);
    match n {
        0 => {}
        1 => press(&mut r, 21, 1, false),           // footswitch B on GPIO_AD_B1_05
        2 => press(&mut r, 32 + 2, 2, true),        // GPIO_B0_02, bouncy
        3 => turn(&mut r, 14, 30, 4011),            // ADC1_IN14 (GPIO_AD_B1_09)
        4 => press(&mut r, 32 + 3, 1, false),       // GPIO_B0_03
        5 => {}                                     // nothing
        _ => turn(&mut r, 12, 600, 2900),
    }
    r
}

fn flash(seq: u32) -> Res {
    let mut r = base(seq, abi::MODE_FLASH, 0);
    r.fl_jedec = 0x0018_70EF;
    r.fl_sr = 0x00_0200;
    r.fl_size = 16 << 20;
    r.fl_read = 16 << 20;
    r.fl_mode = 1;
    r.fl_tag0 = crate::flash::FCFB;
    for b in (0..40).chain(64..104).chain(200..206) {
        r.used[b / 32] |= 1 << (b % 32);
    }
    let img = |off: u32| Ivt {
        off,
        entry: 0x6000_2000 + off + 0x411,
        self_addr: 0x6000_0000 + off,
        boot_data: 0x6000_0020 + off,
        start: 0x6000_0000 + off - 0x1000,
        size: 0x24_0000,
        csf: 0,
        dcd: 0,
    };
    r.ivt = vec![img(0x1000), img(0x40_1000)];
    r
}

#[derive(Default)]
pub struct DemoBackend {
    listens: u32,
    fast: bool,
}

impl DemoBackend {
    pub fn new(fast: bool) -> DemoBackend {
        DemoBackend { listens: 0, fast }
    }

    fn make(&mut self, ctrl: &Ctrl) -> RunOut {
        let res = if ctrl.mode == abi::MODE_FLASH {
            flash(ctrl.seq)
        } else if ctrl.mode == abi::MODE_RAIL {
            let mut r = base(ctrl.seq, abi::MODE_RAIL, 0);
            r.rails.push(abi::RailProbe {
                pin: 32,
                flags: 0b101,
                adc_ch: 0xFF,
                i2c_new_bus: 1,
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
            r
        } else if ctrl.window_ms == QUIET_MS {
            listen(ctrl.seq, ctrl.window_ms, 0)
        } else {
            self.listens += 1;
            listen(ctrl.seq, ctrl.window_ms, self.listens)
        };
        RunOut { res, log: Vec::new() }
    }
}

impl Backend for DemoBackend {
    fn present(&mut self) -> bool {
        true
    }

    fn hab(&mut self) -> Result<BootInfo> {
        Ok(BootInfo {
            hab: crate::sdp::HAB_OPEN,
            chip: Some(ChipInfo {
                digprog: Some(0x006C_0001),
                sbmr1: Some(0x0000_0000),
                sbmr2: Some(0x0200_0011),
                ocotp_cfg3: Some(0x0003_0000),
                gpr17: Some(0xAAAA_5555),
            }),
        })
    }

    fn run(&mut self, ctrl: &Ctrl, progress: &mut dyn FnMut(String, Option<f32>)) -> Result<RunOut> {
        let steps = if self.fast { 1 } else { 20 };
        let ms = if ctrl.mode == abi::MODE_LISTEN { ctrl.window_ms / 2 } else { 3000 };
        for i in 0..steps {
            progress(
                if ctrl.mode == abi::MODE_LISTEN { "Listening".into() } else { "Reading the flash layout (read only)".into() },
                Some(i as f32 / steps as f32),
            );
            std::thread::sleep(Duration::from_millis((ms / steps) as u64));
        }
        Ok(self.make(ctrl))
    }
}

/// Plays the session forward to a named point, for screenshots.
pub fn scene(name: &str, s: &mut Session, backend: &mut DemoBackend) {
    let boot = backend.hab().unwrap();
    s.hab = Some(boot.hab);
    s.chip = boot.chip;
    if name == "connect" {
        return;
    }
    let c = s.listen_ctrl(QUIET_MS);
    let out = backend.make(&c);
    s.on_quiet(&out);
    s.step = Step::Quiet;
    if name == "quiet" {
        return;
    }
    s.screen = Some(ScreenAnswer::LitBlank);
    let c = s.listen_ctrl(SANITY_MS);
    let out = backend.make(&c);
    s.on_sanity(&out);
    s.step = Step::Sanity;
    if name == "sanity" {
        return;
    }
    s.step = Step::Controls;
    let c = s.listen_ctrl(CONTROL_MS);
    let out = backend.make(&c);
    s.on_control(&out);
    s.confirm("Footswitch A");
    let c = s.listen_ctrl(CONTROL_MS);
    let out = backend.make(&c);
    s.on_control(&out);
    if name == "controls" {
        return;
    }
    s.confirm("Gain");
    s.not_detected("Expression pedal");
    let c = s.flash_ctrl();
    let out = backend.make(&c);
    s.on_flash(&out);
    s.step = if name == "report" { Step::Report } else { Step::Flash };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::TONEX_PEDAL;

    #[test]
    fn every_scene_plays_through() {
        for name in ["connect", "quiet", "sanity", "controls", "flash", "report"] {
            let mut s = Session::new(&TONEX_PEDAL, 0);
            scene(name, &mut s, &mut DemoBackend::new(true));
            assert!(s.done(crate::flow::Step::Connect), "{name}");
        }
        let mut s = Session::new(&TONEX_PEDAL, 0);
        scene("report", &mut s, &mut DemoBackend::new(true));
        assert_eq!(s.sanity_matches(), Some(true));
        assert_eq!(s.quiet.as_ref().unwrap().lines(), vec!["GPIO_B1_14 (GPIO2_IO30): fast signal, about 48 kHz".to_string()]);
        let names: Vec<_> = s.findings.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Footswitch B", "Footswitch A", "Gain", "Expression pedal"]);
        assert!(s.flash.as_ref().unwrap().complete);
    }
}

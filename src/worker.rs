//! Talks to the pedal on a background thread, so a slow or stuck USB driver never freezes the
//! window: checks the boot loader is there, loads and starts the probe, waits for it to hand back
//! to the boot ROM, and reads the results.

use crate::abi::{self, Ctrl, Rec, Res};
use crate::sdp::{self, ChipInfo, UsbHint};
use anyhow::{anyhow, bail, Result};
use eframe::egui;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// Result of checking the boot ROM on Step 1: secure-boot (HAB) status + optional public chip registers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootInfo {
    pub hab: u32,
    pub chip: Option<ChipInfo>,
}

/// One probe run's results.
#[derive(Clone, Debug)]
pub struct RunOut {
    pub res: Res,
    pub log: Vec<Rec>,
}

pub trait Backend: Send + 'static {
    /// Is a supported i.MX RT106x chip in serial-downloader mode plugged in? Called about twice a second while idle.
    fn present(&mut self) -> bool;
    /// If no i.MX RT106x SDP loader is attached, returns another relevant USB device (other NXP,
    /// IK Multimedia, or another common MCU bootloader).
    fn usb_hint(&mut self) -> Option<UsbHint> {
        None
    }
    /// Secure-boot (HAB) status word and (when open) public i.MX RT106x chip/boot registers.
    fn hab(&mut self) -> Result<BootInfo>;
    /// Runs the probe once and returns what it found. `progress` gets a line and, when known, how
    /// far along it is (0..1).
    fn run(&mut self, ctrl: &Ctrl, progress: &mut dyn FnMut(String, Option<f32>)) -> Result<RunOut>;
}

pub enum Job {
    Hab,
    Run(Ctrl),
}

#[derive(Debug)]
pub enum Event {
    Present(bool),
    UsbHint(Option<UsbHint>),
    Progress(String, Option<f32>),
    Hab(Result<BootInfo, String>),
    Ran(Result<Box<RunOut>, String>),
}

pub struct Worker {
    tx: Sender<Job>,
    rx: Receiver<Event>,
}

impl Worker {
    pub fn spawn(mut backend: Box<dyn Backend>, ctx: egui::Context) -> Worker {
        let (tx, jobs) = mpsc::channel::<Job>();
        let (out, rx) = mpsc::channel::<Event>();
        std::thread::Builder::new()
            .name("pedal-usb".into())
            .spawn(move || {
                let send = |e: Event| {
                    let _ = out.send(e);
                    ctx.request_repaint();
                };
                let mut last_present = None;
                let mut last_hint: Option<Option<UsbHint>> = None;
                loop {
                    match jobs.recv_timeout(Duration::from_millis(450)) {
                        Ok(Job::Hab) => send(Event::Hab(backend.hab().map_err(|e| e.to_string()))),
                        Ok(Job::Run(ctrl)) => {
                            let r = backend.run(&ctrl, &mut |line, frac| send(Event::Progress(line, frac)));
                            send(Event::Ran(r.map(Box::new).map_err(|e| format!("{e:#}"))));
                            last_present = None;
                            last_hint = None;
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            let p = backend.present();
                            if last_present != Some(p) {
                                last_present = Some(p);
                                send(Event::Present(p));
                            }
                            let hint = if p { None } else { backend.usb_hint() };
                            if last_hint.as_ref() != Some(&hint) {
                                last_hint = Some(hint.clone());
                                send(Event::UsbHint(hint));
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .expect("starting the USB thread");
        Worker { tx, rx }
    }

    pub fn send(&self, job: Job) {
        let _ = self.tx.send(job);
    }

    pub fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }
}

/// The real pedal, over USB.
pub struct UsbBackend;

/// Bytes per READ_REGISTER command when reading results back.
const READ_STEP: usize = 4096;

fn read_all(s: &mut sdp::Sdp<sdp::HidSdp>, addr: u32, len: usize, mut each: impl FnMut(usize)) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        let n = (len - out.len()).min(READ_STEP);
        out.extend(s.read_memory(addr + out.len() as u32, n, |_| {})?);
        each(out.len());
    }
    Ok(out)
}

impl UsbBackend {
    /// Reads the results back if the probe has finished run `seq`.
    fn try_collect(seq: u32, progress: &mut dyn FnMut(String, Option<f32>)) -> Result<Option<RunOut>> {
        let mut s = sdp::connect(Duration::from_millis(600))?;
        let b = read_all(&mut s, abi::RES_ADDR, abi::RES_SIZE, |_| {})?;
        let Some(res) = Res::parse(&b) else { return Ok(None) };
        if res.seq != seq {
            return Ok(None);
        }
        if res.status & abi::ST_BAD_CTRL != 0 {
            bail!("The probe didn't understand the request (app and probe versions differ).");
        }
        let len = res.n_log as usize * 8;
        let log = if len > 0 {
            let bytes = read_all(&mut s, abi::LOG_ADDR, len, |done| {
                progress("Reading what the probe recorded".into(), Some(done as f32 / len as f32));
            })?;
            abi::parse_log(&bytes)
        } else {
            Vec::new()
        };
        Ok(Some(RunOut { res, log }))
    }
}

impl Backend for UsbBackend {
    fn present(&mut self) -> bool {
        sdp::is_present()
    }

    fn usb_hint(&mut self) -> Option<UsbHint> {
        sdp::usb_hint()
    }

    fn hab(&mut self) -> Result<BootInfo> {
        let wait = if cfg!(target_os = "android") {
            Duration::from_secs(20)
        } else {
            Duration::from_secs(2)
        };
        let mut s = sdp::connect(wait)?;
        let hab = s.read_status()?;
        let chip = if hab == sdp::HAB_OPEN { ChipInfo::read_over_sdp(&mut s) } else { None };
        Ok(BootInfo { hab, chip })
    }

    fn run(&mut self, ctrl: &Ctrl, progress: &mut dyn FnMut(String, Option<f32>)) -> Result<RunOut> {
        progress("Loading the probe into the pedal's RAM".into(), None);
        {
            let wait = if cfg!(target_os = "android") {
                Duration::from_secs(15)
            } else {
                Duration::from_secs(3)
            };
            let mut s = sdp::connect(wait)?;
            let hab = s.read_status()?;
            if hab != sdp::HAB_OPEN {
                bail!(
                    "The pedal only runs software signed by its maker (secure boot status {hab:08X}), so the probe can't run on it. That is a useful finding too: please mention it in issue #32."
                );
            }
            s.write_file(abi::RES_ADDR, &[0u8; 16], |_| {})?;
            s.write_file(abi::CTRL_ADDR, &ctrl.to_bytes(), |_| {})?;
            s.write_file(abi::IMAGE_ADDR, &abi::image(), |_| {})?;
            s.jump_and_run(abi::IMAGE_ADDR)?;
        }
        let listen = ctrl.mode == abi::MODE_LISTEN;
        let rail = ctrl.mode == abi::MODE_RAIL;
        let rail_no_reset = rail && (ctrl.flags & abi::FLAG_RAIL_NO_RESET != 0);
        let rail_cands: u32 = ctrl.rail_mask.iter().map(|w| w.count_ones()).sum();
        let start = Instant::now();
        // The probe measures its clock (10 ms), settles rails (20-80 ms), optionally runs
        // pull/net/I2C scans, and waits 180 ms when pull-ups are active so capacitive pads settle.
        let mut extra_ms = if ctrl.flags & (abi::FLAG_NET_SCAN | abi::FLAG_I2C_SCAN) != 0 { 220 } else { 90 };
        if ctrl.flags & (abi::FLAG_FLOAT_PULLUP | abi::FLAG_PULL_LO_PULLUP) != 0 {
            extra_ms += 180;
        }
        let busy_for = if listen {
            Duration::from_millis(ctrl.window_ms as u64 + extra_ms)
        } else if rail_no_reset {
            Duration::from_millis((750 + u64::from(rail_cands) * 320).min(9000))
        } else if rail {
            Duration::from_secs(9)
        } else {
            Duration::from_secs(2)
        };
        let give_up = busy_for
            + if listen || (rail_no_reset && rail_cands <= 14) {
                Duration::from_secs(20)
            } else if rail {
                Duration::from_secs(55)
            } else {
                Duration::from_secs(120)
            };
        let rail_msg = if rail_no_reset {
            "Running Pull-Down Rail Finder (watch LEDs)"
        } else {
            "Running Rail / Reset Finder (watch screen/LEDs)"
        };
        loop {
            let t = start.elapsed();
            if t < busy_for {
                if listen {
                    let left = busy_for.saturating_sub(t).as_secs_f32();
                    progress(format!("Listening: {left:.1} s left"), Some(t.as_secs_f32() / busy_for.as_secs_f32()));
                } else if rail {
                    progress(format!("{rail_msg}: {:.0} s", t.as_secs_f32()), None);
                }
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            if rail {
                progress(format!("{rail_msg}: {:.0} s", t.as_secs_f32()), None);
            } else if !listen {
                progress(format!("Reading the flash layout (read only): {:.0} s", t.as_secs_f32()), None);
            } else {
                progress("Waiting for the probe to hand back".into(), None);
            }
            match Self::try_collect(ctrl.seq, progress) {
                Ok(Some(out)) => return Ok(out),
                Ok(None) | Err(_) if t < give_up => std::thread::sleep(Duration::from_millis(400)),
                Ok(None) => return Err(anyhow!("The probe didn't finish.")),
                Err(e) => {
                    return Err(e.context(
                        "The probe didn't come back. Unplug the pedal's power (it starts normally again), then put it in boot mode once more",
                    ))
                }
            }
        }
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use crate::analysis::{I2cBusFinding, I2cPeekFinding, NetCoupling, PullMap};
    use crate::flash::FlashLayout;
    use crate::pads;

    #[test]
    #[ignore = "requires a live i.MX RT106x pedal in SDP loader mode (1FC9:0135)"]
    fn live_v020_pull_i2c_and_flash_probe() {
        let mut usb = UsbBackend;
        assert!(usb.present(), "No pedal detected in SDP mode (1FC9:0135)");

        let boot = usb.hab().expect("HAB check failed");
        println!("HAB: 0x{:08X}", boot.hab);
        if let Some(c) = &boot.chip {
            for l in c.summary_lines() {
                println!("  CHIP: {l}");
            }
        }

        let ctrl_listen = abi::Ctrl {
            mode: abi::MODE_LISTEN,
            window_ms: 1500,
            watch: pads::WATCH_ALL,
            adc_mask: pads::ADC_ALL,
            drive_hi: [0; 4],
            seq: 1,
            flags: abi::FLAG_PULL_SCAN | abi::FLAG_I2C_SCAN | abi::FLAG_I2C_PEEK | abi::FLAG_NET_SCAN,
            rail_mask: [0; 4],
        };
        let out = usb
            .run(&ctrl_listen, &mut |msg, _| println!("  [listen] {msg}"))
            .expect("MODE_LISTEN failed");
        println!(
            "Listen OK: fw=0x{:08X}, cpu={} MHz, polls={}",
            out.res.fw_version,
            out.res.cpu_hz / 1_000_000,
            out.res.polls
        );

        let pm = PullMap::from_res(&out.res, pads::WATCH_ALL);
        println!(
            "PullMap: {} ext_pull_up, {} ext_pull_down, {} floating",
            pm.ext_pull_up.len(),
            pm.ext_pull_down.len(),
            pm.floating_count
        );
        for p in &pm.ext_pull_up {
            println!("  PULL_UP:   {p}");
        }
        for p in &pm.ext_pull_down {
            println!("  PULL_DOWN: {p}");
        }
        let couplings = NetCoupling::from_res(&out.res);
        println!("Net couplings: {}", couplings.len());
        for nc in &couplings {
            println!("  NET: {}", nc.describe());
        }

        let buses = I2cBusFinding::from_res(&out.res);
        println!("I2C scanned buses: {}", buses.len());
        for b in &buses {
            println!("  I2C: {}", b.describe());
        }
        let peeks = I2cPeekFinding::from_res(&out.res);
        println!("I2C peeks: {}", peeks.len());
        for pk in &peeks {
            println!("  PEEK: {}", pk.describe());
        }

        let ctrl_flash = abi::Ctrl {
            mode: abi::MODE_FLASH,
            seq: 2,
            ..abi::Ctrl::default()
        };
        let fout = usb
            .run(&ctrl_flash, &mut |msg, _| println!("  [flash] {msg}"))
            .expect("MODE_FLASH failed");
        let fl = FlashLayout::from_res(&fout.res);
        println!("Flash summary:");
        for l in fl.summary() {
            println!("  {l}");
        }

        let ctrl_pu = abi::Ctrl {
            mode: abi::MODE_LISTEN,
            window_ms: 800,
            watch: pads::WATCH_ALL,
            adc_mask: pads::ADC_ALL,
            drive_hi: [0; 4],
            seq: 3,
            flags: abi::FLAG_FLOAT_PULLUP,
            rail_mask: [0; 4],
        };
        let pout = usb
            .run(&ctrl_pu, &mut |msg, _| println!("  [float-pu] {msg}"))
            .expect("MODE_LISTEN with FLAG_FLOAT_PULLUP failed");
        println!(
            "Float-PU OK: fw=0x{:08X}, polls={}, init=[0x{:08X}, 0x{:08X}, 0x{:08X}, 0x{:08X}]",
            pout.res.fw_version,
            pout.res.polls,
            pout.res.init[0],
            pout.res.init[1],
            pout.res.init[2],
            pout.res.init[3]
        );
    }
}

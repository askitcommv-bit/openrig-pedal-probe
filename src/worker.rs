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
        let b = s.read_memory(abi::RES_ADDR, abi::RES_SIZE, |_| {})?;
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
        let start = Instant::now();
        // The probe measures its clock (10 ms) and lets pads settle (20 ms) before the window.
        let busy_for = if listen { Duration::from_millis(ctrl.window_ms as u64 + 60) } else { Duration::from_secs(2) };
        let give_up = busy_for + if listen { Duration::from_secs(20) } else { Duration::from_secs(120) };
        loop {
            let t = start.elapsed();
            if t < busy_for {
                if listen {
                    let left = busy_for.saturating_sub(t).as_secs_f32();
                    progress(format!("Listening: {left:.1} s left"), Some(t.as_secs_f32() / busy_for.as_secs_f32()));
                }
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            if !listen {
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

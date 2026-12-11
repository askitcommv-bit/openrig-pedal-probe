//! Android HID transport for the NXP SDP loader over USB OTG (core `openrig-usb`).
//!
//! Android gives apps no `/dev/hidraw*`, so `openrig-usb` claims the loader's HID interface
//! (detaching `usbhid`) and transfers HID reports over the USB host API.
//!
//! Device discovery (`is_present` and `usb_hint`) needs no USB permission. Opening the loader
//! waits briefly (`ATTACH_GRACE`) for Android's manifest-triggered plug-in dialog, then asks
//! explicitly via `UsbManager.requestPermission` once per attached device key.

use super::{classify_usb_hint, merge_hint, HidReports, UsbHint};
use crate::sdp::{SDP_PID, SDP_VID};
use anyhow::{anyhow, Result};
use openrig_usb::hid::HidDevice;
use openrig_usb::UsbError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Time to let Android's plug-in dialog grant permission before calling `requestPermission`.
const ATTACH_GRACE: Duration = Duration::from_millis(2500);
/// Drain the ROM's post-JUMP HAB report so it actually jumps (Android does not auto-poll).
const AFTER_JUMP_READ_MS: u32 = 250;
const WRITE_TIMEOUT_MS: u32 = 2000;

static WAITING: AtomicBool = AtomicBool::new(false);
static PENDING: Mutex<Option<(String, Instant, bool)>> = Mutex::new(None);

pub struct HidSdp {
    hid: HidDevice,
}

impl HidReports for HidSdp {
    fn write_report(&mut self, payload: &[u8]) -> Result<()> {
        self.hid.write_report(payload, WRITE_TIMEOUT_MS).map_err(|e| match e {
            UsbError::Timeout => anyhow!("SDP HID write timeout"),
            e => anyhow!("SDP HID write failed: {e}"),
        })
    }

    fn read_report(&mut self, timeout_ms: u32) -> Result<Vec<u8>> {
        self.hid.read_report(timeout_ms).map_err(|e| match e {
            UsbError::Timeout => anyhow!("SDP HID read timeout"),
            e => anyhow!("SDP HID read failed: {e}"),
        })
    }

    fn after_jump(&mut self) {
        // Android polls nothing on a claimed interface: without this read the ROM keeps waiting
        // to hand over its HAB report and never jumps to the RAM image.
        let _ = self.hid.read_report(AFTER_JUMP_READ_MS);
    }
}

/// Whether a supported i.MX RT106x chip in SDP loader mode is plugged in (no permission needed).
pub fn is_present() -> bool {
    openrig_usb::find(SDP_VID, SDP_PID).is_some()
}

/// Whether Android is waiting for the user to approve USB access for the attached loader.
pub fn waiting_for_permission() -> bool {
    WAITING.load(Ordering::Relaxed)
}

/// Scans attached USB devices (no permission needed) for non-RT106x NXP loaders, IK Multimedia
/// devices, or common non-NXP MCU bootloaders.
pub fn usb_hint() -> Option<UsbHint> {
    if is_present() {
        return None;
    }
    let mut best: Option<UsbHint> = None;
    for dev in openrig_usb::devices().unwrap_or_default() {
        if let Some(h) = classify_usb_hint(dev.vendor_id, dev.product_id, dev.product) {
            merge_hint(&mut best, h);
        }
    }
    best
}

/// `None` while no loader is plugged in; otherwise the result of opening it. While waiting for
/// Android's USB permission dialog, sets `waiting_for_permission()` and returns an error so
/// `sdp::connect` retries cleanly until the user taps OK.
pub fn open() -> Option<Result<HidSdp>> {
    let Some(dev) = openrig_usb::find(SDP_VID, SDP_PID) else {
        WAITING.store(false, Ordering::Relaxed);
        return None;
    };
    if !openrig_usb::has_permission(&dev) {
        WAITING.store(true, Ordering::Relaxed);
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        if pending.as_ref().is_none_or(|(key, _, _)| *key != dev.key) {
            *pending = Some((dev.key.clone(), Instant::now(), false));
        }
        if let Some((_, seen, asked)) = pending.as_mut() {
            if !*asked && seen.elapsed() >= ATTACH_GRACE {
                *asked = true;
                if let Err(e) = openrig_usb::request_permission(&dev) {
                    return Some(Err(anyhow!("Couldn't ask Android for USB permission: {e}")));
                }
            }
        }
        return Some(Err(anyhow!(
            "Waiting for Android USB permission for the boot loader ({})",
            dev.id_label()
        )));
    }
    WAITING.store(false, Ordering::Relaxed);
    Some(
        HidDevice::open(&dev, None)
            .map(|hid| HidSdp { hid })
            .map_err(|e| anyhow!("Failed to open SDP loader over Android USB: {e}")),
    )
}

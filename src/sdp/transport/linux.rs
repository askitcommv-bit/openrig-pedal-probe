//! Linux HID transport for the SDP loader over `/dev/hidraw*` (found through sysfs `HID_ID`).

use super::{classify_usb_hint, merge_hint, HidReports, UsbHint};
use crate::sdp::{SDP_PID, SDP_VID};
use anyhow::{anyhow, bail, Result};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

fn scan_hidraw() -> (Option<PathBuf>, Option<u16>) {
    let Ok(entries) = std::fs::read_dir("/sys/class/hidraw") else {
        return (None, None);
    };
    let vid_hex = format!("{:08X}", SDP_VID as u32);
    let mut found = None;
    let mut other_pid = None;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let uevent_path = entry.path().join("device").join("uevent");
        let Ok(text) = std::fs::read_to_string(uevent_path) else {
            continue;
        };
        for line in text.lines() {
            let Some(val) = line.strip_prefix("HID_ID=") else {
                continue;
            };
            let parts: Vec<&str> = val.split(':').collect();
            if parts.len() == 3 && parts[1].eq_ignore_ascii_case(&vid_hex) {
                if let Ok(pid) = u32::from_str_radix(parts[2], 16) {
                    let pid16 = pid as u16;
                    if pid16 == SDP_PID {
                        found = Some(PathBuf::from("/dev").join(&name));
                        return (found, None);
                    } else if other_pid.is_none() {
                        other_pid = Some(pid16);
                    }
                }
            }
        }
    }
    (found, other_pid)
}

pub struct HidSdp {
    file: File,
}

impl HidSdp {
    fn open(path: &Path) -> Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path).map_err(|e| {
            if e.kind() == ErrorKind::PermissionDenied {
                anyhow!(
                    "Permission denied opening {} for NXP SDP loader.\n\
                     Add a udev rule for VID 1fc9 / PID 0135 (MODE=\"0666\"), \
                     reload udev, and reconnect USB.",
                    path.display()
                )
            } else {
                anyhow!("Failed to open SDP HID device {}: {e}", path.display())
            }
        })?;
        Ok(Self { file })
    }
}

impl HidReports for HidSdp {
    fn write_report(&mut self, payload: &[u8]) -> Result<()> {
        self.file
            .write_all(payload)
            .map_err(|e| anyhow!("SDP hidraw write failed: {e}"))
    }

    fn read_report(&mut self, timeout_ms: u32) -> Result<Vec<u8>> {
        let mut pfd = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: valid pollfd pointer referencing our open hidraw descriptor.
        let ready = unsafe { libc::poll(&mut pfd, 1, timeout_ms as libc::c_int) };
        if ready < 0 {
            bail!("SDP hidraw poll failed: {}", std::io::Error::last_os_error());
        }
        if ready == 0 {
            bail!("SDP hidraw read timeout");
        }
        let mut buf = vec![0u8; 65];
        let n = self
            .file
            .read(&mut buf)
            .map_err(|e| anyhow!("SDP hidraw read failed: {e}"))?;
        buf.truncate(n);
        Ok(buf)
    }
}

fn scan_sysfs_usb() -> Option<UsbHint> {
    let Ok(entries) = std::fs::read_dir("/sys/bus/usb/devices") else {
        return None;
    };
    let mut best: Option<UsbHint> = None;
    for entry in entries.flatten() {
        let dir = entry.path();
        let Ok(v_txt) = std::fs::read_to_string(dir.join("idVendor")) else {
            continue;
        };
        let Ok(p_txt) = std::fs::read_to_string(dir.join("idProduct")) else {
            continue;
        };
        let (Ok(vid), Ok(pid)) = (u16::from_str_radix(v_txt.trim(), 16), u16::from_str_radix(p_txt.trim(), 16)) else {
            continue;
        };
        if classify_usb_hint(vid, pid, String::new()).is_some() {
            let product = std::fs::read_to_string(dir.join("product")).unwrap_or_default();
            if let Some(h) = classify_usb_hint(vid, pid, product) {
                merge_hint(&mut best, h);
            }
        }
    }
    best
}

/// Whether a supported i.MX RT106x chip in SDP loader mode is plugged in.
pub fn is_present() -> bool {
    scan_hidraw().0.is_some()
}

/// Returns another relevant USB device (non-RT106x NXP boot ROM, IK Multimedia device, or
/// non-NXP MCU bootloader) when no i.MX RT106x SDP loader is attached.
pub fn usb_hint() -> Option<UsbHint> {
    let (rt106x, other_nxp) = scan_hidraw();
    if rt106x.is_some() {
        return None;
    }
    let mut best = scan_sysfs_usb();
    if let Some(pid) = other_nxp {
        if let Some(h) = classify_usb_hint(SDP_VID, pid, String::new()) {
            merge_hint(&mut best, h);
        }
    }
    best
}

/// `None` while no loader is plugged in; otherwise the result of opening it.
pub fn open() -> Option<Result<HidSdp>> {
    scan_hidraw().0.map(|path| HidSdp::open(&path))
}

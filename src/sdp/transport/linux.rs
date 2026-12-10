//! Linux HID transport for the SDP loader over `/dev/hidraw*` (found through sysfs `HID_ID`).

use super::HidReports;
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

/// Whether a supported i.MX RT106x chip in SDP loader mode is plugged in.
pub fn is_present() -> bool {
    scan_hidraw().0.is_some()
}

/// Returns the PID of another NXP HID boot ROM device (`VID 1FC9`, `PID != 0135`) if attached.
pub fn other_nxp_pid() -> Option<u16> {
    scan_hidraw().1
}

/// `None` while no loader is plugged in; otherwise the result of opening it.
pub fn open() -> Option<Result<HidSdp>> {
    scan_hidraw().0.map(|path| HidSdp::open(&path))
}

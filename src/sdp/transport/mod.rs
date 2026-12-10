//! USB HID transport to the NXP boot ROM's serial downloader (VID 1FC9 / PID 0135).
//! Native transports for Windows (`hid.dll`), macOS (`IOKit`), and Linux (`/dev/hidraw*`).

use anyhow::Result;

/// Raw HID report I/O; reports start with their report ID byte in both directions.
pub trait HidReports {
    fn write_report(&mut self, payload: &[u8]) -> Result<()>;
    fn read_report(&mut self, timeout_ms: u32) -> Result<Vec<u8>>;
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{is_present, open, other_nxp_pid, HidSdp};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{is_present, open, other_nxp_pid, HidSdp};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{is_present, open, other_nxp_pid, HidSdp};

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod unsupported {
    use super::HidReports;
    use anyhow::{anyhow, Result};

    pub enum HidSdp {}

    impl HidReports for HidSdp {
        fn write_report(&mut self, _: &[u8]) -> Result<()> {
            match *self {}
        }
        fn read_report(&mut self, _: u32) -> Result<Vec<u8>> {
            match *self {}
        }
    }

    pub fn is_present() -> bool {
        false
    }

    pub fn other_nxp_pid() -> Option<u16> {
        None
    }

    pub fn open() -> Option<Result<HidSdp>> {
        Some(Err(anyhow!("OpenRig Pedal Probe SDP HID is not supported on this platform")))
    }
}
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub use unsupported::{is_present, open, other_nxp_pid, HidSdp};

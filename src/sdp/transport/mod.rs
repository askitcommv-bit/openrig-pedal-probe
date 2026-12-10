//! USB HID transport to the NXP boot ROM's serial downloader (VID 1FC9 / PID 0135).
//! v0.1 ships for Windows (hid.dll, overlapped I/O); other systems report it isn't available.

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

#[cfg(not(windows))]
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
        Some(Err(anyhow!("OpenRig Pedal Probe v0.1 runs on Windows only")))
    }
}
#[cfg(not(windows))]
pub use unsupported::{is_present, open, other_nxp_pid, HidSdp};

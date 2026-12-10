//! The NXP boot ROM's serial downloader (SDP) over USB HID: find it, open it, and the commands the
//! probe needs (write, read, jump). Only RAM is ever written.

mod protocol;
mod transport;

pub use protocol::Sdp;
pub use transport::HidSdp;

use anyhow::{anyhow, Result};
use std::time::{Duration, Instant};

pub const SDP_VID: u16 = 0x1FC9;
pub const SDP_PID: u16 = 0x0135;
/// ERROR_STATUS answer of a chip with secure boot (HAB) open.
pub const HAB_OPEN: u32 = 0x5678_7856;

/// Is a supported i.MX RT106x chip in serial-downloader mode plugged in?
pub fn is_present() -> bool {
    transport::is_present()
}

/// If a different NXP boot ROM (`VID 1FC9`, `PID != 0135`) is attached, returns its PID.
pub fn other_nxp_pid() -> Option<u16> {
    transport::other_nxp_pid()
}

/// Waits up to `timeout` for the serial downloader and opens it.
pub fn connect(timeout: Duration) -> Result<Sdp<HidSdp>> {
    let until = Instant::now() + timeout;
    loop {
        if transport::is_present() {
            match transport::open() {
                Some(Ok(hid)) => return Ok(Sdp::new(hid)),
                Some(Err(e)) if Instant::now() >= until => return Err(e),
                _ => {}
            }
        }
        if Instant::now() >= until {
            return Err(anyhow!("The pedal's boot loader didn't appear on USB"));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

//! The NXP boot ROM's serial downloader (SDP) over USB HID: find it, open it, and the commands the
//! probe needs (write, read, jump). Only RAM is ever written.

mod protocol;
mod transport;

pub use protocol::Sdp;
pub use transport::{HidSdp, UsbHint, UsbHintKind};

use anyhow::{anyhow, Result};
use std::time::{Duration, Instant};

pub const SDP_VID: u16 = 0x1FC9;
pub const SDP_PID: u16 = 0x0135;
/// ERROR_STATUS answer of a chip with secure boot (HAB) open.
pub const HAB_OPEN: u32 = 0x5678_7856;

/// Public, non-secret i.MX RT106x identification and boot-strap registers read over SDP.
/// Intentionally omits unique chip IDs (`OCOTP_CFG0/1/2`) and secret keys.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChipInfo {
    /// `USB_ANALOG_DIGPROG` (`0x400D_8260`): silicon family and revision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digprog: Option<u32>,
    /// `SRC_SBMR1` (`0x400F_8004`): boot configuration straps / fuses (`BOOT_CFG`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sbmr1: Option<u32>,
    /// `SRC_SBMR2` (`0x400F_801C`): boot mode (`BMOD`), `BT_FUSE_SEL`, `SEC_CONFIG`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sbmr2: Option<u32>,
    /// `OCOTP_CFG3` (`0x401F_4440`): public speed grade and feature disable fuses (not a unique ID).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocotp_cfg3: Option<u32>,
    /// `IOMUXC_GPR17` (`0x400A_C044`): FlexRAM bank allocation at boot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpr17: Option<u32>,
}

impl ChipInfo {
    pub fn is_empty(&self) -> bool {
        self.digprog.is_none()
            && self.sbmr1.is_none()
            && self.sbmr2.is_none()
            && self.ocotp_cfg3.is_none()
            && self.gpr17.is_none()
    }

    /// Reads the four public always-clocked registers over an open SDP session (best-effort; never
    /// fails the step). `IOMUXC_GPR17` is intentionally skipped over SDP because the ROM leaves
    /// `IOMUXC_GPR` clock-gated in SDP mode and reading it triggers a bus fault / reset.
    pub fn read_over_sdp<T: transport::HidReports>(sdp: &mut Sdp<T>) -> Option<ChipInfo> {
        let info = ChipInfo {
            digprog: sdp.read_u32(0x400D_8260).ok(),
            sbmr1: sdp.read_u32(0x400F_8004).ok(),
            sbmr2: sdp.read_u32(0x400F_801C).ok(),
            ocotp_cfg3: sdp.read_u32(0x401F_4440).ok(),
            gpr17: None,
        };
        if info.is_empty() { None } else { Some(info) }
    }

    /// Human-readable summary lines for the UI and report.
    pub fn summary_lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(d) = self.digprog {
            let fam = (d >> 16) & 0xFF;
            let rev = d & 0xFFFF;
            let fam_name = match fam {
                0x6C => "i.MX RT106x",
                0x6A => "i.MX RT105x",
                0x6B => "i.MX RT102x",
                _ => "unknown family",
            };
            out.push(format!("Silicon (DIGPROG): 0x{d:08X} ({fam_name}, rev 0x{rev:04X})"));
        }
        if let Some(c) = self.ocotp_cfg3 {
            let speed = (c >> 16) & 0x3;
            let speed_str = match speed {
                3 => "600 MHz",
                2 => "528 MHz",
                _ => "other speed grade",
            };
            out.push(format!(
                "Part fuses (OCOTP_CFG3): 0x{c:08X} (speed grade {speed}: {speed_str}, features 0x{:04X})",
                c & 0xFFFF
            ));
        }
        if let Some(s2) = self.sbmr2 {
            let bmod = (s2 >> 24) & 0x3;
            let bmod_str = match bmod {
                0 => "Boot From Fuses",
                1 => "Serial Downloader",
                2 => "Internal Boot",
                _ => "Reserved",
            };
            let fuse_sel = (s2 >> 4) & 1;
            let sec = s2 & 0x3;
            out.push(format!(
                "Boot mode (SRC_SBMR2): 0x{s2:08X} (BMOD={bmod} {bmod_str}, BT_FUSE_SEL={fuse_sel}, SEC_CONFIG={sec})"
            ));
        }
        if let Some(s1) = self.sbmr1 {
            out.push(format!("Boot straps (SRC_SBMR1): 0x{s1:08X}"));
        }
        if let Some(g17) = self.gpr17 {
            let (mut oc, mut dt, mut it) = (0u32, 0u32, 0u32);
            for b in 0..16 {
                match (g17 >> (b * 2)) & 0x3 {
                    1 => oc += 32,
                    2 => dt += 32,
                    3 => it += 32,
                    _ => {}
                }
            }
            out.push(format!(
                "FlexRAM (IOMUXC_GPR17): 0x{g17:08X} (ITCM {it} KB, DTCM {dt} KB, FlexRAM OCRAM {oc} KB)"
            ));
        }
        out
    }
}

/// Is a supported i.MX RT106x chip in serial-downloader mode plugged in?
pub fn is_present() -> bool {
    transport::is_present()
}

/// On Android, true while the USB permission prompt is waiting for the user to approve the loader.
pub fn waiting_for_permission() -> bool {
    transport::waiting_for_permission()
}

/// If no RT106x SDP loader is attached, returns another relevant USB device (other NXP boot ROM,
/// IK Multimedia normal/DFU device, or another common MCU bootloader).
pub fn usb_hint() -> Option<UsbHint> {
    transport::usb_hint()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chip_info_decodes_rt106x_registers() {
        let info = ChipInfo {
            digprog: Some(0x006C_0001),
            sbmr1: Some(0x0000_0000),
            sbmr2: Some(0x0200_0011),
            ocotp_cfg3: Some(0x0003_0123),
            gpr17: Some(0xAAAA_5555),
        };
        let lines = info.summary_lines().join("\n");
        assert!(lines.contains("i.MX RT106x"), "{lines}");
        assert!(lines.contains("600 MHz"), "{lines}");
        assert!(lines.contains("BMOD=2 Internal Boot"), "{lines}");
        assert!(lines.contains("BT_FUSE_SEL=1"), "{lines}");
        assert!(lines.contains("DTCM 256 KB, FlexRAM OCRAM 256 KB"), "{lines}");
    }
}

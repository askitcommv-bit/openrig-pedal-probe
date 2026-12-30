//! USB HID transport to the NXP boot ROM's serial downloader (VID 1FC9 / PID 0135), plus
//! read-only USB VID:PID discovery so non-RT106x pedals (other NXP chips, IK Multimedia normal/DFU
//! mode, or STM32/Espressif/Nordic bootloaders) are identified instead of spinning silently.
//! Native transports for Windows (`hid.dll` + SetupDi), macOS (`IOKit`), and Linux (`/dev/hidraw*` + sysfs).

use anyhow::Result;

/// Raw HID report I/O; reports start with their report ID byte in both directions.
pub trait HidReports {
    fn write_report(&mut self, payload: &[u8]) -> Result<()>;
    fn read_report(&mut self, timeout_ms: u32) -> Result<Vec<u8>>;
    /// Optional post-JUMP hook (on Android, drains the ROM's HAB report so it actually jumps).
    fn after_jump(&mut self) {}
}

/// Another relevant USB device seen while waiting for an i.MX RT106x SDP loader (`1FC9:0135`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UsbHint {
    pub vid: u16,
    pub pid: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub product: String,
    pub kind: UsbHintKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UsbHintKind {
    /// Another NXP boot ROM (`VID 1FC9`, `PID != 0135`).
    OtherNxp,
    /// IK Multimedia USB device (`VID 1963`): normal firmware or IK's software DFU mode.
    IkMultimedia,
    /// Known non-NXP MCU bootloader / DFU mode (STM32, Espressif, Nordic, GigaDevice, RP2040/2350).
    OtherBootloader,
}

impl UsbHint {
    pub fn vid_pid(&self) -> String {
        format!("{:04X}:{:04X}", self.vid, self.pid)
    }

    pub fn summary(&self) -> String {
        let mut parts = vec![format!("USB {}", self.vid_pid())];
        if !self.product.is_empty() {
            parts.push(format!("\"{}\"", self.product));
        }
        if let Some(chip) = known_device_label(self.vid, self.pid) {
            parts.push(format!("({chip})"));
        }
        parts.join(" ")
    }
}

pub const IK_VID: u16 = 0x1963;

/// Classifies a USB `vid:pid` into a relevant discovery hint, ignoring unrelated desktop peripherals.
pub fn classify_usb_hint(vid: u16, pid: u16, product: String) -> Option<UsbHint> {
    let product = product.trim().to_string();
    if vid == crate::sdp::SDP_VID && pid != crate::sdp::SDP_PID {
        return Some(UsbHint { vid, pid, product, kind: UsbHintKind::OtherNxp });
    }
    if vid == IK_VID {
        return Some(UsbHint { vid, pid, product, kind: UsbHintKind::IkMultimedia });
    }
    let other_boot = matches!(
        (vid, pid),
        (0x0483, 0xDF11) // STMicroelectronics STM32 DFU
            | (0x303A, 0x0002 | 0x0009 | 0x1001) // Espressif ESP32-S2/S3/C3/C6 DFU / USB JTAG-Serial
            | (0x28E9, 0x0189) // GigaDevice GD32 DFU
            | (0x1915, 0x521F) // Nordic nRF52 Open DFU Bootloader
            | (0x2E8A, 0x0003 | 0x000F) // Raspberry Pi RP2040 / RP2350 BOOTSEL
    );
    if other_boot {
        return Some(UsbHint { vid, pid, product, kind: UsbHintKind::OtherBootloader });
    }
    None
}

/// Priority when multiple relevant USB devices are attached (lower = higher priority).
pub fn hint_rank(kind: UsbHintKind) -> u8 {
    match kind {
        UsbHintKind::OtherNxp => 0,
        UsbHintKind::IkMultimedia => 1,
        UsbHintKind::OtherBootloader => 2,
    }
}

/// Keeps the higher-priority hint (or enriches an existing same VID:PID hint with a product name).
pub fn merge_hint(slot: &mut Option<UsbHint>, cand: UsbHint) {
    match slot {
        None => *slot = Some(cand),
        Some(cur) => {
            if cur.vid == cand.vid && cur.pid == cand.pid {
                if cur.product.is_empty() && !cand.product.is_empty() {
                    cur.product = cand.product;
                }
            } else if hint_rank(cand.kind) < hint_rank(cur.kind) {
                *cur = cand;
            }
        }
    }
}

/// Optional human label for well-known VID:PID pairs.
pub fn known_device_label(vid: u16, pid: u16) -> Option<&'static str> {
    match (vid, pid) {
        (0x1FC9, 0x0130) => Some("NXP i.MX RT105x / ROM loader"),
        (0x1FC9, 0x0135) => Some("NXP i.MX RT106x SDP"),
        (0x1FC9, 0x0145) => Some("NXP i.MX RT101x ROM loader"),
        (0x1FC9, 0x0146) => Some("NXP ROM loader"),
        (0x1963, 0x0068) => Some("IK Multimedia TONEX Pedal"),
        (0x1963, 0x00D1) => Some("IK Multimedia TONEX One"),
        (0x1963, 0x00D5) => Some("IK Multimedia TONEX Plug"),
        (0x0483, 0xDF11) => Some("STMicroelectronics STM32 DFU"),
        (0x303A, 0x0002) => Some("Espressif ESP32-S2 DFU"),
        (0x303A, 0x0009) => Some("Espressif ESP32-S3 DFU"),
        (0x303A, 0x1001) => Some("Espressif ESP32 USB JTAG/Serial"),
        (0x28E9, 0x0189) => Some("GigaDevice GD32 DFU"),
        (0x1915, 0x521F) => Some("Nordic nRF52 DFU"),
        (0x2E8A, 0x0003) => Some("Raspberry Pi RP2040 BOOTSEL"),
        (0x2E8A, 0x000F) => Some("Raspberry Pi RP2350 BOOTSEL"),
        _ => None,
    }
}

/// Extracts `(vid, pid)` from a Windows USB device interface path like
/// `\\?\usb#vid_1963&pid_00d1#...#{...}` (case-insensitive).
#[allow(dead_code)]
pub fn parse_vid_pid_from_path(path: &str) -> Option<(u16, u16)> {
    let lower = path.to_ascii_lowercase();
    let v_idx = lower.find("vid_")?;
    let p_idx = lower.find("pid_")?;
    let vid = u16::from_str_radix(lower.get(v_idx + 4..v_idx + 8)?, 16).ok()?;
    let pid = u16::from_str_radix(lower.get(p_idx + 4..p_idx + 8)?, 16).ok()?;
    Some((vid, pid))
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{is_present, open, usb_hint, HidSdp};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{is_present, open, usb_hint, HidSdp};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{is_present, open, usb_hint, HidSdp};

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
pub use android::{is_present, open, usb_hint, waiting_for_permission, HidSdp};

#[cfg(not(target_os = "android"))]
pub fn waiting_for_permission() -> bool {
    false
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux", target_os = "android")))]
mod unsupported {
    use super::{HidReports, UsbHint};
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

    pub fn usb_hint() -> Option<UsbHint> {
        None
    }

    pub fn open() -> Option<Result<HidSdp>> {
        Some(Err(anyhow!("OpenRig Pedal Probe SDP HID is not supported on this platform")))
    }
}
#[cfg(not(any(windows, target_os = "macos", target_os = "linux", target_os = "android")))]
pub use unsupported::{is_present, open, usb_hint, HidSdp};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_hint_classifies_only_relevant_devices_and_ranks_nxp_first() {
        assert_eq!(classify_usb_hint(0x1FC9, 0x0135, "SE Blank".into()), None);
        assert_eq!(classify_usb_hint(0x046D, 0xC52B, "Logitech Receiver".into()), None);
        assert_eq!(known_device_label(0x1963, 0x00D5), Some("IK Multimedia TONEX Plug"));
        let ik = classify_usb_hint(0x1963, 0x00E2, " TONEX Plug ".into()).unwrap();
        assert_eq!(ik.kind, UsbHintKind::IkMultimedia);
        assert_eq!(ik.product, "TONEX Plug");
        assert_eq!(ik.summary(), "USB 1963:00E2 \"TONEX Plug\"");

        let stm = classify_usb_hint(0x0483, 0xDF11, "STM32 BOOTLOADER".into()).unwrap();
        assert_eq!(stm.kind, UsbHintKind::OtherBootloader);
        assert!(stm.summary().contains("STM32 DFU"));

        let nxp = classify_usb_hint(0x1FC9, 0x0130, String::new()).unwrap();
        assert_eq!(nxp.kind, UsbHintKind::OtherNxp);

        let mut best = Some(stm);
        merge_hint(&mut best, ik);
        assert_eq!(best.as_ref().unwrap().kind, UsbHintKind::IkMultimedia);
        merge_hint(&mut best, nxp);
        assert_eq!(best.as_ref().unwrap().kind, UsbHintKind::OtherNxp);
    }

    #[test]
    fn parses_windows_usb_device_paths() {
        assert_eq!(
            parse_vid_pid_from_path(r"\\?\usb#vid_1963&pid_00d1#0001#{a5dcbf10-6530-11d2-901f-00c04fb951ed}"),
            Some((0x1963, 0x00D1))
        );
        assert_eq!(
            parse_vid_pid_from_path(r"\\?\USB#VID_0483&PID_DF11#1234"),
            Some((0x0483, 0xDF11))
        );
        assert_eq!(parse_vid_pid_from_path(r"\\?\usb#root_hub30"), None);
    }
}

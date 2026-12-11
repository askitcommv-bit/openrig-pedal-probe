//! The boot flash's layout, from a flash-mode probe run: which chip, how big, where the boot
//! images sit and how much is in use. Contents are never read back to the computer.

use crate::abi::{Ivt, Res, ST_FLASH_INIT, ST_FLASH_READ, ST_FLASH_UNSURE};

pub const FCFB: u32 = 0x4246_4346;
const BLOCK: u32 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FlashLayout {
    pub jedec: u32,
    pub chip: String,
    pub size: u32,
    pub status_regs: [u8; 3],
    pub read_mode: String,
    pub boot_header_at_0: bool,
    pub boot_header_at_400: bool,
    pub images: Vec<Ivt>,
    pub used_blocks: u32,
    pub total_blocks: u32,
    pub used: [u32; 16],
    pub complete: bool,
    #[serde(default)]
    pub dcd_len: u32,
    #[serde(default)]
    pub sdram_br0: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdram_size_bytes: Option<u64>,
    pub problems: Vec<String>,
}

/// The maker's name from a JEDEC manufacturer byte.
pub fn maker(mfg: u8) -> &'static str {
    match mfg {
        0xEF => "Winbond",
        0xC2 => "Macronix",
        0x9D => "ISSI",
        0x20 => "Micron",
        0xC8 => "GigaDevice",
        0x1F => "Adesto",
        0x01 => "Infineon (Cypress)",
        0xBF => "SST (Microchip)",
        0x85 => "Puya",
        0x0B => "XTX",
        0x68 => "Boya",
        0x5E => "Zbit",
        0x9F => "ESMT",
        _ => "unknown maker",
    }
}

pub fn chip_label(jedec: u32) -> String {
    let [mfg, ty, cap, _] = jedec.to_le_bytes();
    let size = if (0x13..=0x20).contains(&cap) { format!(", {}", human_size(1u64 << cap)) } else { String::new() };
    format!("{} {mfg:02X} {ty:02X} {cap:02X}{size}", maker(mfg))
}

pub fn human_size(bytes: u64) -> String {
    if bytes >= 1 << 20 && bytes.is_multiple_of(1 << 20) {
        format!("{} MB", bytes >> 20)
    } else if bytes >= 1 << 10 {
        format!("{} KB", bytes >> 10)
    } else {
        format!("{bytes} B")
    }
}

impl FlashLayout {
    pub fn from_res(res: &Res) -> FlashLayout {
        let mut problems = Vec::new();
        if res.status & ST_FLASH_INIT != 0 {
            problems.push("The boot ROM couldn't set up the flash in read-only mode.".into());
        }
        if res.status & ST_FLASH_READ != 0 {
            problems.push(format!("A read failed after {}: the scan stopped there.", human_size(res.fl_read as u64)));
        }
        if res.status & ST_FLASH_UNSURE != 0 {
            problems.push("No boot header found at the start of the flash: the layout below may be unreliable.".into());
        }
        let size = res.fl_size;
        let total_blocks = size.div_ceil(BLOCK).min(512);
        let used_blocks = (0..total_blocks).filter(|b| res.used[(b / 32) as usize] & (1 << (b % 32)) != 0).count() as u32;
        FlashLayout {
            jedec: res.fl_jedec,
            chip: chip_label(res.fl_jedec),
            size,
            status_regs: [res.fl_sr as u8, (res.fl_sr >> 8) as u8, (res.fl_sr >> 16) as u8],
            read_mode: match res.fl_mode {
                1 => "1-bit fast read".into(),
                2 => "1-bit read, internal sampling".into(),
                _ => "none".into(),
            },
            boot_header_at_0: res.fl_tag0 == FCFB,
            boot_header_at_400: res.fl_tag400 == FCFB,
            images: res.ivt.clone(),
            used_blocks,
            total_blocks,
            used: res.used,
            complete: res.status & (ST_FLASH_INIT | ST_FLASH_READ) == 0 && size > 0 && res.fl_read >= size,
            dcd_len: res.fl_dcd_len,
            sdram_br0: res.fl_sdram_br0,
            sdram_size_bytes: decode_semc_br0_size(res.fl_sdram_br0),
            problems,
        }
    }

    pub fn block_used(&self, b: u32) -> bool {
        b < self.total_blocks && self.used[(b / 32) as usize] & (1 << (b % 32)) != 0
    }

    /// Image vector tables that look like real boot images (an entry inside the image).
    pub fn boot_images(&self) -> Vec<&Ivt> {
        self.images.iter().filter(|i| i.size > 0 && i.entry >= i.start && i.entry < i.start.saturating_add(i.size)).collect()
    }

    /// One line per finding, for the screen and the report.
    pub fn summary(&self) -> Vec<String> {
        let mut out = vec![
            format!("Chip: {}", self.chip),
            format!("Size: {}", human_size(self.size as u64)),
            format!(
                "Status registers: {:02X} {:02X} {:02X}",
                self.status_regs[0], self.status_regs[1], self.status_regs[2]
            ),
            format!(
                "Boot header (FCB): {}",
                match (self.boot_header_at_0, self.boot_header_at_400) {
                    (true, _) => "at 0x0000, as on the ToneX One",
                    (false, true) => "at 0x0400",
                    _ => "not found",
                }
            ),
            format!(
                "In use: {} of {} ({} of {} 64 KB blocks)",
                human_size(self.used_blocks as u64 * BLOCK as u64),
                human_size(self.size as u64),
                self.used_blocks,
                self.total_blocks
            ),
        ];
        let boot = self.boot_images();
        out.push(match boot.len() {
            0 => "Boot images: none found".into(),
            1 => "Boot images: one (no second copy for updates)".into(),
            n => format!("Boot images: {n} (a second copy exists, for updates or recovery)"),
        });
        for (n, i) in boot.iter().enumerate() {
            out.push(format!(
                "  Image {}: table at 0x{:06X}, {} from 0x{:08X}, entry point 0x{:08X}{}{}",
                n + 1,
                i.off,
                human_size(i.size as u64),
                i.start,
                i.entry,
                if i.dcd != 0 { format!(", DCD at 0x{:08X}", i.dcd) } else { String::new() },
                if i.csf != 0 { ", signed" } else { "" }
            ));
        }
        if self.dcd_len > 0 {
            match self.sdram_size_bytes {
                Some(sz) => out.push(format!(
                    "SDRAM (from DCD SEMC_BR0 0x{:08X}): {} at 0x{:08X} (DCD {} bytes)",
                    self.sdram_br0,
                    human_size(sz),
                    self.sdram_br0 & !0xFFFu32,
                    self.dcd_len
                )),
                None => out.push(format!(
                    "DCD header: {} bytes (no SEMC_BR0 SDRAM entry found)",
                    self.dcd_len
                )),
            }
        }
        out.extend(self.problems.iter().cloned());
        out
    }
}

/// Decodes i.MX RT106x SEMC_BR0 (0x402F_0010): bit 0 = VLD, bits 5:1 = MS (size = 4 KB << MS).
pub fn decode_semc_br0_size(br0: u32) -> Option<u64> {
    if br0 & 1 == 0 {
        return None;
    }
    let ms = (br0 >> 1) & 0x1F;
    if ms > 24 {
        return None;
    }
    Some(4096u64 << ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tests::quiet_res;

    #[test]
    fn chips_are_named_from_their_id() {
        assert_eq!(chip_label(0x0018_70EF), "Winbond EF 70 18, 16 MB");
        assert_eq!(chip_label(0x0019_609D), "ISSI 9D 60 19, 32 MB");
        assert_eq!(chip_label(0x00FF_FFFF), "unknown maker FF FF FF");
    }

    #[test]
    fn a_layout_reads_size_use_and_images() {
        let mut r = quiet_res();
        r.mode = 2;
        r.fl_jedec = 0x0018_70EF;
        r.fl_size = 16 << 20;
        r.fl_read = 16 << 20;
        r.fl_mode = 1;
        r.fl_tag0 = FCFB;
        r.used[0] = 0b1111; // 4 blocks
        r.used[7] = 1 << 31; // block 255, the last one
        r.ivt = vec![
            Ivt { off: 0x1000, entry: 0x6000_2411, self_addr: 0x6000_1000, boot_data: 0x6000_1020, start: 0x6000_0000, size: 0x20_0000, csf: 0, dcd: 0 },
            Ivt { off: 0x40_1000, entry: 0x6040_2411, self_addr: 0x6040_1000, boot_data: 0x6040_1020, start: 0x6040_0000, size: 0x20_0000, csf: 0, dcd: 0 },
            Ivt { off: 0x80_0000, entry: 0, self_addr: 0, boot_data: 0, start: 0, size: 0, csf: 0, dcd: 0 }, // a lookalike
        ];
        let f = FlashLayout::from_res(&r);
        assert!(f.complete && f.boot_header_at_0 && f.problems.is_empty());
        assert_eq!((f.used_blocks, f.total_blocks), (5, 256));
        assert!(f.block_used(255) && !f.block_used(256));
        assert_eq!(f.boot_images().len(), 2);
        let s = f.summary();
        assert!(s.contains(&"In use: 320 KB of 16 MB (5 of 256 64 KB blocks)".to_string()), "{s:?}");
        assert!(s.iter().any(|l| l.starts_with("Boot images: 2")));
    }

    #[test]
    fn a_failed_scan_says_so() {
        let mut r = quiet_res();
        r.status = crate::abi::ST_FLASH_READ;
        r.fl_size = 16 << 20;
        r.fl_read = 3 << 20;
        let f = FlashLayout::from_res(&r);
        assert!(!f.complete);
        assert_eq!(f.problems, vec!["A read failed after 3 MB: the scan stopped there.".to_string()]);
    }

    #[test]
    fn semc_br0_decodes_sdram_size_and_dcd_summary() {
        assert_eq!(decode_semc_br0_size(0x8000_0019), Some(16 << 20)); // MS=12 -> 4 KB << 12 = 16 MB
        assert_eq!(decode_semc_br0_size(0x8000_001B), Some(32 << 20)); // MS=13 -> 4 KB << 13 = 32 MB
        assert_eq!(decode_semc_br0_size(0x8000_001D), Some(64 << 20)); // MS=14 -> 4 KB << 14 = 64 MB
        assert_eq!(decode_semc_br0_size(0x8000_001A), None); // VLD=0
        assert_eq!(decode_semc_br0_size(0), None);

        let mut r = quiet_res();
        r.mode = 2;
        r.fl_jedec = 0x0018_70EF;
        r.fl_size = 16 << 20;
        r.fl_read = 16 << 20;
        r.fl_mode = 1;
        r.fl_tag0 = FCFB;
        r.fl_dcd_len = 0x16C;
        r.fl_sdram_br0 = 0x8000_001B;
        let f = FlashLayout::from_res(&r);
        assert_eq!(f.sdram_size_bytes, Some(32 << 20));
        let s = f.summary();
        assert!(
            s.iter().any(|l| l.contains("32 MB at 0x80000000") && l.contains("DCD 364 bytes")),
            "{s:?}"
        );
    }
}

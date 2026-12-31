//! i.MX RT1061 pad names: which pad sits behind each GPIO bit and each ADC input (i.MX RT1060
//! Reference Manual, IOMUXC and ADC chapters).

/// GPIO1..4 bits the probe listens on: every pad except the boot flash (GPIO_SD_B1_06..11),
/// plus 4 strictly read-only SNVS / GPIO5 status bits packed into unused GPIO3 bits 28..31
/// (`WAKEUP`, `PMIC_ON_REQ`, `PMIC_STBY_REQ`, `SNVS_ONOFF`).
pub const WATCH_ALL: [u32; 4] = [0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_F03F, 0xFFFF_FFFF];

/// ADC inputs the probe samples: ADC1 IN0..15 and ADC2 IN0..4 (ADC2 IN5..15 are the same pads
/// as ADC1 IN5..15).
pub const ADC_ALL: u32 = 0x001F_FFFF;

/// The pad behind GPIO`port + 1` bit `bit`, e.g. `GPIO_AD_B1_05`.
pub fn pad_name(port: usize, bit: u32) -> Option<String> {
    let s = match (port, bit) {
        (0, 0..=15) => format!("GPIO_AD_B0_{bit:02}"),
        (0, 16..=31) => format!("GPIO_AD_B1_{:02}", bit - 16),
        (1, 0..=15) => format!("GPIO_B0_{bit:02}"),
        (1, 16..=31) => format!("GPIO_B1_{:02}", bit - 16),
        (2, 0..=11) => format!("GPIO_SD_B1_{bit:02}"),
        (2, 12..=17) => format!("GPIO_SD_B0_{:02}", bit - 12),
        (2, 18..=27) => format!("GPIO_EMC_{:02}", bit + 14),
        (2, 28) => "WAKEUP".to_string(),
        (2, 29) => "PMIC_ON_REQ".to_string(),
        (2, 30) => "PMIC_STBY_REQ".to_string(),
        (2, 31) => "SNVS_ONOFF".to_string(),
        (3, 0..=31) => format!("GPIO_EMC_{bit:02}"),
        _ => return None,
    };
    Some(s)
}

/// The GPIO name of a bit, e.g. `GPIO1_IO21` (or `GPIO5_IO00..02` / `SNVS_BTN` for read-only SNVS bits).
pub fn gpio_name(port: usize, bit: u32) -> String {
    match (port, bit) {
        (2, 28) => "GPIO5_IO00".to_string(),
        (2, 29) => "GPIO5_IO01".to_string(),
        (2, 30) => "GPIO5_IO02".to_string(),
        (2, 31) => "SNVS_BTN".to_string(),
        _ => format!("GPIO{}_IO{bit:02}", port + 1),
    }
}

/// Pin index 0..128 (port * 32 + bit) to (port, bit).
pub fn split(i: usize) -> (usize, u32) {
    (i / 32, (i % 32) as u32)
}

const ADC1_PADS: [&str; 16] = [
    "GPIO_AD_B1_11", "GPIO_AD_B0_12", "GPIO_AD_B0_13", "GPIO_AD_B0_14", "GPIO_AD_B0_15",
    "GPIO_AD_B1_00", "GPIO_AD_B1_01", "GPIO_AD_B1_02", "GPIO_AD_B1_03", "GPIO_AD_B1_04",
    "GPIO_AD_B1_05", "GPIO_AD_B1_06", "GPIO_AD_B1_07", "GPIO_AD_B1_08", "GPIO_AD_B1_09",
    "GPIO_AD_B1_10",
];
const ADC2_PADS: [&str; 16] = [
    "GPIO_AD_B1_11", "GPIO_AD_B1_12", "GPIO_AD_B1_13", "GPIO_AD_B1_14", "GPIO_AD_B1_15",
    "GPIO_AD_B1_00", "GPIO_AD_B1_01", "GPIO_AD_B1_02", "GPIO_AD_B1_03", "GPIO_AD_B1_04",
    "GPIO_AD_B1_05", "GPIO_AD_B1_06", "GPIO_AD_B1_07", "GPIO_AD_B1_08", "GPIO_AD_B1_09",
    "GPIO_AD_B1_10",
];

/// ADC channel index 0..32 (ADC1 IN0..15, then ADC2 IN0..15) to its name, e.g. `ADC1_IN10`.
pub fn adc_name(ch: usize) -> String {
    format!("ADC{}_IN{}", ch / 16 + 1, ch % 16)
}

/// The pad behind an ADC channel index.
pub fn adc_pad(ch: usize) -> &'static str {
    if ch < 16 { ADC1_PADS[ch] } else { ADC2_PADS[ch % 16] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpio_bits_name_their_pads() {
        assert_eq!(pad_name(0, 5).unwrap(), "GPIO_AD_B0_05");
        assert_eq!(pad_name(0, 21).unwrap(), "GPIO_AD_B1_05");
        assert_eq!(pad_name(1, 24).unwrap(), "GPIO_B1_08");
        assert_eq!(pad_name(2, 4).unwrap(), "GPIO_SD_B1_04");
        assert_eq!(pad_name(2, 12).unwrap(), "GPIO_SD_B0_00");
        assert_eq!(pad_name(2, 18).unwrap(), "GPIO_EMC_32");
        assert_eq!(pad_name(2, 27).unwrap(), "GPIO_EMC_41");
        assert_eq!(pad_name(2, 28).unwrap(), "WAKEUP");
        assert_eq!(pad_name(2, 31).unwrap(), "SNVS_ONOFF");
        assert_eq!(gpio_name(2, 28), "GPIO5_IO00");
        assert_eq!(gpio_name(2, 31), "SNVS_BTN");
        assert_eq!(pad_name(3, 31).unwrap(), "GPIO_EMC_31");
        assert_eq!(gpio_name(1, 3), "GPIO2_IO03");
    }

    #[test]
    fn the_boot_flash_is_never_watched() {
        for bit in 6..=11 {
            assert_eq!(WATCH_ALL[2] & (1 << bit), 0, "GPIO_SD_B1_{bit:02}");
        }
        for bit in 28..32 {
            assert_ne!(WATCH_ALL[2] & (1 << bit), 0, "SNVS/GPIO5 read-only bit {bit}");
        }
    }

    #[test]
    fn adc_channels_name_their_pads() {
        // The ToneX One's knobs, as OpenRig's firmware reads them.
        assert_eq!((adc_name(10), adc_pad(10)), ("ADC1_IN10".into(), "GPIO_AD_B1_05"));
        assert_eq!(adc_pad(9), "GPIO_AD_B1_04");
        assert_eq!(adc_pad(3), "GPIO_AD_B0_14");
        assert_eq!(adc_pad(4), "GPIO_AD_B0_15");
        assert_eq!((adc_name(16 + 3), adc_pad(16 + 3)), ("ADC2_IN3".into(), "GPIO_AD_B1_14"));
        assert_eq!(ADC_ALL.count_ones(), 21);
    }
}

//! The report the user attaches to the GitHub issue: findings only (pads, levels, timings, flash
//! layout), never any of the pedal's memory contents.

use crate::analysis::{Activity, ExtraI2cFinding, I2cBusFinding, I2cPeekFinding, NetCoupling, PullMap, RailFinding, RestAdc};
use crate::flash::FlashLayout;
use crate::flow::{Check, Finding, Session};
use crate::sdp::{ChipInfo, UsbHint};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, serde::Serialize)]
pub struct Report {
    pub tool: String,
    pub probe_firmware: Option<String>,
    pub created_utc: String,
    pub pedal: String,
    pub profile: String,
    pub secure_boot: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usb_device_seen: Option<UsbHint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chip: Option<ChipInfo>,
    pub cpu_mhz: Option<f64>,
    pub samples_per_s: Option<f64>,
    pub busy_at_rest: Vec<String>,
    /// Watched pins resting (high, low), and the raw levels of GPIO1..4.
    pub rest: Option<(u32, u32, [u32; 4])>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rest_adcs: Vec<RestAdc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_map: Option<PullMap>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net_couplings: Vec<NetCoupling>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub i2c_buses: Vec<I2cBusFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub i2c_peeks: Vec<I2cPeekFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_i2c: Vec<ExtraI2cFinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rail_findings: Vec<RailFinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optional_drive_enabled: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub float_pullup_mode: Option<String>,
    pub screen: Option<String>,
    pub first_press: Option<FirstPress>,
    pub controls: Vec<Finding>,
    pub not_me: Vec<Activity>,
    pub reference: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hardware_title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reported_hardware: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reported_checks: Vec<(String, String)>,
    pub flash: Option<FlashLayout>,
    pub flash_seen_before: Option<String>,
    pub notes: String,
    pub watchdog: bool,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct FirstPress {
    pub what: String,
    pub found: Vec<String>,
    pub matches_expected: Option<bool>,
    pub expected_from: String,
}

pub fn fw_version_label(v: u32) -> String {
    format!("{}.{}.{}", v >> 16, (v >> 8) & 0xFF, v & 0xFF)
}

impl Report {
    pub fn build(s: &Session, tool: &str, now_utc: String) -> Report {
        Report {
            tool: tool.into(),
            probe_firmware: s.probe_fw.map(fw_version_label),
            created_utc: now_utc,
            pedal: s.profile.name.into(),
            profile: s.profile.id.into(),
            secure_boot: match s.hab {
                Some(crate::sdp::HAB_OPEN) => "open (unsigned code runs from RAM)".into(),
                Some(h) => format!("closed (status {h:08X})"),
                None => "not checked".into(),
            },
            usb_device_seen: s.usb_hint.clone(),
            chip: s.chip.clone(),
            cpu_mhz: s.cpu_hz.map(|h| h as f64 / 1e6),
            samples_per_s: s.sample_rate,
            busy_at_rest: s.quiet.as_ref().map(|q| q.lines()).unwrap_or_default(),
            rest: s.baseline.as_ref().map(|b| {
                let (hi, lo) = b.rest_counts();
                (hi, lo, b.levels)
            }),
            rest_adcs: s.baseline.as_ref().map(|b| b.rest_adcs()).unwrap_or_default(),
            pull_map: s.pull_map.clone(),
            net_couplings: s.net_couplings.clone(),
            i2c_buses: s.i2c_buses.clone(),
            i2c_peeks: s.i2c_peeks.clone(),
            extra_i2c: s.extra_i2c.clone(),
            rail_findings: s.rail_findings.clone(),
            optional_drive_enabled: (s.optional_drive && !s.profile.optional_drive_label.is_empty())
                .then(|| s.profile.optional_drive_label.to_string()),
            float_pullup_mode: (!s.profile.float_pullup)
                .then(|| s.float_pullup_mode.label().to_string()),
            screen: s.screen.as_ref().map(|a| a.label()),
            first_press: s.sanity.as_ref().map(|a| FirstPress {
                what: s.profile.sanity.into(),
                found: a.lines(),
                matches_expected: s.sanity_matches(),
                expected_from: s.profile.sanity_source.into(),
            }),
            controls: s.findings.clone(),
            not_me: s.not_me.clone(),
            reference: s
                .reference_checks()
                .into_iter()
                .map(|(n, c)| {
                    let state = match c {
                        Check::Found => "found where OpenRig expects it",
                        Check::Different => "found somewhere else",
                        Check::NotYet => "not tried",
                    };
                    (n.to_string(), state.to_string())
                })
                .collect(),
            hardware_title: s.profile.hardware_title.into(),
            reported_hardware: s.profile.reported_hardware.iter().map(|h| (*h).to_string()).collect(),
            reported_checks: s
                .reported_checks()
                .into_iter()
                .map(|(n, c)| {
                    let src = if s.profile.issue_label.contains("#32") {
                        "issue #32"
                    } else if s.profile.issue_label.contains("#36") {
                        "issue #36"
                    } else {
                        "earlier reports"
                    };
                    let state = match c {
                        Check::Found => format!("confirmed where {src} reported it"),
                        Check::Different => "found on different pins/ADC than reported".to_string(),
                        Check::NotYet => "not tried".to_string(),
                    };
                    (n.to_string(), state)
                })
                .collect(),
            flash: s.flash.clone(),
            flash_seen_before: s.flash_seen_before().map(|(p, chip)| format!("{chip}, as on the {p}")),
            notes: s.notes.trim().to_string(),
            watchdog: !s.no_watchdog,
        }
    }

    pub fn markdown(&self) -> String {
        let mut m = String::new();
        let _ = writeln!(m, "# OpenRig Pedal Probe report: {}\n", self.pedal);
        let _ = writeln!(m, "- Tool: {}", self.tool);
        if let Some(fw) = &self.probe_firmware {
            let _ = writeln!(m, "- Probe firmware: {fw}");
        }
        let _ = writeln!(m, "- Created: {} UTC", self.created_utc);
        let _ = writeln!(m, "- Secure boot: {}", self.secure_boot);
        if let Some(u) = &self.usb_device_seen {
            let _ = writeln!(m, "- USB device detected (non-RT106x SDP): {}", u.summary());
        }
        if let Some(opt) = &self.optional_drive_enabled {
            let _ = writeln!(m, "- Optional rail enabled: {opt}");
        }
        if let Some(fp) = &self.float_pullup_mode {
            let _ = writeln!(m, "- Floating-pin pull-ups (Steps 3-4): {fp}");
        }
        if let Some(mhz) = self.cpu_mhz {
            let _ = writeln!(m, "- CPU clock in boot mode: {mhz:.0} MHz");
        }
        if !self.watchdog {
            let _ = writeln!(m, "- Safety watchdog: locked by the boot ROM, so the probe ran without one");
        }
        if let Some(r) = self.samples_per_s {
            let _ = writeln!(m, "- Pin reads per second: {:.1} million", r / 1e6);
        }
        if let Some(chip) = &self.chip {
            let lines = chip.summary_lines();
            if !lines.is_empty() {
                let _ = writeln!(m, "\n## Chip registers (read only over SDP)\n");
                for l in lines {
                    let _ = writeln!(m, "- {l}");
                }
            }
        }
        if let Some((hi, lo, lv)) = self.rest {
            let _ = writeln!(m, "\n## At rest\n\n{hi} pins rest high, {lo} low. GPIO1-4 levels: {:08X} {:08X} {:08X} {:08X}", lv[0], lv[1], lv[2], lv[3]);
            if self.busy_at_rest.is_empty() {
                let _ = writeln!(m, "\nNothing moved on its own.");
            } else {
                let _ = writeln!(m, "\nMoving on its own (other chips, clocks):");
                for l in &self.busy_at_rest {
                    let _ = writeln!(m, "- {l}");
                }
            }
            if !self.rest_adcs.is_empty() {
                let _ = writeln!(m, "\nResting ADC levels (12-bit, ~3.3 V reference):");
                for a in &self.rest_adcs {
                    let _ = writeln!(m, "- {}", a.describe());
                }
            }
        }
        if let Some(pm) = &self.pull_map {
            let _ = writeln!(
                m,
                "\n## Pin pull-ups and pull-downs (input-only check)\n\n{} external pull-up, {} external pull-down / driven low, {} floating. Masks (HI / LO): {:08X} {:08X} {:08X} {:08X} / {:08X} {:08X} {:08X} {:08X}",
                pm.ext_pull_up.len(),
                pm.ext_pull_down.len(),
                pm.floating_count,
                pm.pull_hi[0], pm.pull_hi[1], pm.pull_hi[2], pm.pull_hi[3],
                pm.pull_lo[0], pm.pull_lo[1], pm.pull_lo[2], pm.pull_lo[3],
            );
            if !pm.ext_pull_up.is_empty() {
                let _ = writeln!(m, "\nExternally pulled HIGH (stays high against 100k pull-down):");
                for p in &pm.ext_pull_up {
                    let _ = writeln!(m, "- {p}");
                }
            }
            if !pm.weak_pull_down.is_empty() || !pm.strong_pull_down.is_empty() {
                if !pm.weak_pull_down.is_empty() {
                    let _ = writeln!(m, "\nWeak external pull-downs (low vs 47k PU, flips high vs 22k PU - ~22k-68k EN/RESET/strap candidates):");
                    for p in &pm.weak_pull_down {
                        let _ = writeln!(m, "- {p}");
                    }
                }
                if !pm.strong_pull_down.is_empty() {
                    let _ = writeln!(m, "\nStrong pull-downs / driven LOW (stays low even against 22k PU):");
                    for p in &pm.strong_pull_down {
                        let _ = writeln!(m, "- {p}");
                    }
                }
            } else if !pm.ext_pull_down.is_empty() {
                let _ = writeln!(m, "\nExternally pulled LOW / driven low (stays low against 47k pull-up):");
                for p in &pm.ext_pull_down {
                    let _ = writeln!(m, "- {p}");
                }
            }
        }
        if !self.net_couplings.is_empty() {
            let _ = writeln!(m, "\n## Passive net-coupling and weak pull-up reactions (input-only, GDIR=0)\n");
            for nc in &self.net_couplings {
                let _ = writeln!(m, "- {}", nc.describe());
            }
        }
        if !self.i2c_buses.is_empty() {
            let _ = writeln!(m, "\n## I2C bus scan (read-only, open-drain)\n");
            for b in &self.i2c_buses {
                let _ = writeln!(m, "- {}", b.describe());
            }
            if !self.i2c_peeks.is_empty() {
                let _ = writeln!(m, "\nRead-only 16-byte raw I2C snapshots (zero writes, non-EEPROM):");
                for pk in &self.i2c_peeks {
                    let _ = writeln!(m, "- {}", pk.describe());
                }
            }
        }
        if !self.extra_i2c.is_empty() {
            let _ = writeln!(m, "\n## All-pairs open-drain I2C scan (non-standard pulled-high pairs)\n");
            for ex in &self.extra_i2c {
                let _ = writeln!(m, "- {}", ex.describe());
            }
        }
        if !self.rail_findings.is_empty() {
            let _ = writeln!(m, "\n## Rail / Reset Finder (opt-in, DSE=1 contention-guarded)\n");
            for rf in &self.rail_findings {
                let _ = writeln!(m, "- {}", rf.describe());
            }
        }
        if let Some(s) = &self.screen {
            let _ = writeln!(m, "\n## Screen while the pedal waits in boot mode\n\n{s}");
        }
        if let Some(fp) = &self.first_press {
            let _ = writeln!(m, "\n## First press\n\n{}", fp.what);
            for l in &fp.found {
                let _ = writeln!(m, "- {l}");
            }
            if fp.found.is_empty() {
                let _ = writeln!(m, "- nothing detected");
            }
            match fp.matches_expected {
                Some(true) => {
                    let _ = writeln!(m, "\nMatches what was expected ({}).", fp.expected_from);
                }
                Some(false) => {
                    let _ = writeln!(m, "\nNot where it was expected ({}).", fp.expected_from);
                }
                None => {}
            }
        }
        if !self.controls.is_empty() {
            let _ = writeln!(m, "\n## Controls\n");
            for f in &self.controls {
                if !f.detected {
                    let _ = writeln!(m, "- **{}**: nothing detected", f.name);
                    continue;
                }
                let _ = writeln!(m, "- **{}**", f.name);
                for l in f.activity.lines() {
                    let _ = writeln!(m, "  - {l}");
                }
            }
        }
        if !self.not_me.is_empty() {
            let _ = writeln!(m, "\n## Moved without anyone touching the pedal\n");
            for a in &self.not_me {
                for l in a.lines() {
                    let _ = writeln!(m, "- {l}");
                }
            }
        }
        if !self.reference.is_empty() {
            let _ = writeln!(m, "\n## Reference check\n");
            for (n, st) in &self.reference {
                let _ = writeln!(m, "- {n}: {st}");
            }
        }
        if !self.reported_checks.is_empty() {
            let heading = if self.hardware_title.contains("issue #32") {
                "Cross-check against issue #32 findings"
            } else if self.hardware_title.contains("issue #36") {
                "Cross-check against issue #36 findings"
            } else {
                "Cross-check against reported findings"
            };
            let _ = writeln!(m, "\n## {heading}\n");
            for (n, st) in &self.reported_checks {
                let _ = writeln!(m, "- {n}: {st}");
            }
        }
        if !self.reported_hardware.is_empty() {
            let heading = if self.hardware_title.contains("issue #32") {
                "Known hardware baseline (issue #32)"
            } else if !self.hardware_title.is_empty() {
                self.hardware_title.as_str()
            } else {
                "Hardware notes"
            };
            let _ = writeln!(m, "\n## {heading}\n");
            for h in &self.reported_hardware {
                let _ = writeln!(m, "- {h}");
            }
        }
        if let Some(f) = &self.flash {
            let _ = writeln!(m, "\n## Flash layout (read only, contents never copied)\n");
            for l in f.summary() {
                let _ = writeln!(m, "- {}", l.trim_start());
            }
            if let Some(seen) = &self.flash_seen_before {
                let _ = writeln!(m, "- Same chip as seen before: {seen}");
            }
        }
        if !self.notes.is_empty() {
            let _ = writeln!(m, "\n## Notes\n\n{}", self.notes);
        }
        m
    }

    /// Writes `<stem>.md` and `<stem>.json` into `dir`, returns the Markdown file's path.
    pub fn save(&self, dir: &Path, stem: &str) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let md = dir.join(format!("{stem}.md"));
        std::fs::write(&md, self.markdown())?;
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(dir.join(format!("{stem}.json")), json)?;
        Ok(md)
    }
}

/// UTC calendar date and time from Unix seconds: (year, month, day, hour, minute, second).
pub fn utc_parts(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (rem / 3600) as u32, (rem / 60 % 60) as u32, (rem % 60) as u32)
}

/// (`2026-12-10 07:58:03`, `20261210-075803`) for now.
pub fn now_stamps() -> (String, String) {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (y, mo, d, h, mi, s) = utc_parts(secs);
    (format!("{y}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}"), format!("{y}{mo:02}{d:02}-{h:02}{mi:02}{s:02}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::tests::quiet_res;
    use crate::flow::{ScreenAnswer, Session};
    use crate::profile::TONEX_PEDAL;
    use crate::worker::RunOut;

    #[test]
    fn utc_dates_are_right() {
        assert_eq!(utc_parts(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(utc_parts(951_782_400), (2000, 2, 29, 0, 0, 0));
        assert_eq!(utc_parts(1_796_888_283), (2026, 12, 10, 7, 38, 3));
    }

    #[test]
    fn the_report_carries_findings_and_never_memory_contents() {
        let mut s = Session::new(&TONEX_PEDAL, 0);
        s.hab = Some(crate::sdp::HAB_OPEN);
        let mut q = quiet_res();
        q.edges[40] = 30_000;
        s.on_quiet(&RunOut { res: q, log: Vec::new() });
        s.screen = Some(ScreenAnswer::LitBlank);
        let mut r = quiet_res();
        r.edges[21] = 2;
        r.min_gap[21] = 300_000_000;
        s.on_sanity(&RunOut { res: r, log: Vec::new() });
        s.not_detected("Expression pedal");
        s.notes = "  Pedal on firmware 1.8  ".into();
        let rep = Report::build(&s, "OpenRig Pedal Probe v0.1.0", "2026-12-10 08:00:00".into());
        let md = rep.markdown();
        for want in [
            "Secure boot: open",
            "GPIO_B0_08 (GPIO2_IO08): fast signal",
            "Lit (backlight on) but blank",
            "GPIO_AD_B1_05 (GPIO1_IO21): 2 changes",
            "Matches what was expected (reported in issue #32).",
            "**Expression pedal**: nothing detected",
            "## Cross-check against issue #32 findings",
            "- Footswitch B: confirmed where issue #32 reported it",
            "## Known hardware baseline (issue #32)",
            "MIMXRT1011DAE5A",
            "## Notes\n\nPedal on firmware 1.8",
        ] {
            assert!(md.contains(want), "missing {want:?} in\n{md}");
        }
        let json = serde_json::to_string(&rep).unwrap();
        assert!(json.contains("\"Footswitch B\""));

        let dir = std::env::temp_dir().join(format!("pedal-probe-test-{}", std::process::id()));
        let path = rep.save(&dir, "r").unwrap();
        assert!(path.ends_with("r.md") && dir.join("r.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tonex_plug_discovery_report_carries_usb_hint_chip_and_rest_adcs() {
        let mut s = Session::new(&crate::profile::TONEX_PLUG, 0);
        s.usb_hint = Some(UsbHint {
            vid: 0x1963,
            pid: 0x00E2,
            product: "TONEX Plug".into(),
            kind: crate::sdp::UsbHintKind::IkMultimedia,
        });
        assert!(s.can_open(crate::flow::Step::Report));
        s.chip = Some(ChipInfo {
            digprog: Some(0x006C_0001),
            sbmr1: Some(0),
            sbmr2: Some(0x0200_0011),
            ocotp_cfg3: Some(0x0003_0000),
            gpr17: Some(0xAAAA_5555),
        });
        s.on_quiet(&RunOut { res: quiet_res(), log: Vec::new() });
        let rep = Report::build(&s, "OpenRig Pedal Probe v0.1.3", "2026-12-11 00:35:00".into());
        let md = rep.markdown();
        for want in [
            "# OpenRig Pedal Probe report: TONEX Plug",
            "USB device detected (non-RT106x SDP): USB 1963:00E2 \"TONEX Plug\"",
            "## Chip registers (read only over SDP)",
            "Silicon (DIGPROG): 0x006C0001 (i.MX RT106x",
            "Resting ADC levels (12-bit, ~3.3 V reference):",
            "## Known so far (issue #148)",
        ] {
            assert!(md.contains(want), "missing {want:?} in\n{md}");
        }
        assert!(!md.contains("issue #32"));
    }
}

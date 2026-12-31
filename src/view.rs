//! What each step shows, and the "found so far" panel.

use crate::app::{panel, primary, secondary, ProbeApp};
use crate::flash::FlashLayout;
use crate::flow::{Check, ScreenAnswer, Step};
use crate::profile;
use crate::sdp::UsbHintKind;
use eframe::egui::{self, CornerRadius, RichText};
use openrig_core::{text_field::TextField, theme, widgets};

fn title(ui: &mut egui::Ui, n: usize, text: &str) {
    ui.label(RichText::new(format!("STEP {n}")).size(11.0).strong().color(theme::CYAN));
    ui.label(RichText::new(text).size(22.0).strong().color(theme::TEXT));
    ui.add_space(2.0);
}

fn para(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(14.0).color(theme::TEXT));
}

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(theme::MUTED));
}

fn line(ui: &mut egui::Ui, mark: &str, color: egui::Color32, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(mark).size(14.0).strong().color(color));
        ui.label(RichText::new(text).size(13.5).color(theme::TEXT));
    });
}

fn numbered(ui: &mut egui::Ui, items: &[&str]) {
    for (i, s) in items.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{}.", i + 1)).size(14.0).strong().color(theme::CYAN));
            ui.label(RichText::new(*s).size(14.0));
        });
    }
}

/// The listening bar while a run is going, or the error from the last one.
fn run_state(app: &ProbeApp, ui: &mut egui::Ui, step: Step) {
    if let Some(b) = app.busy.as_ref().filter(|b| b.step == step) {
        ui.add_space(6.0);
        match b.frac {
            Some(f) => {
                ui.add(egui::ProgressBar::new(f).text(RichText::new(&b.line).size(13.0)).desired_height(26.0).corner_radius(CornerRadius::same(6)));
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(&b.line).size(13.5).color(theme::CYAN));
                });
            }
        }
    }
    if let Some(e) = &app.error {
        ui.add_space(6.0);
        panel(ui, theme::ERR.gamma_multiply(0.12), |ui| {
            ui.label(RichText::new(e).size(13.5).color(theme::TEXT));
        });
    }
}

fn next_row(app: &mut ProbeApp, ui: &mut egui::Ui, ready: bool, label: &str) {
    ui.add_space(14.0);
    let next = app.session.next_after(app.session.step);
    if primary(ui, ready && app.busy.is_none(), &format!("{label}: {}", next.title())) {
        app.session.advance();
    }
}

pub fn current_step(app: &mut ProbeApp, ui: &mut egui::Ui) {
    let step = app.session.step;
    let n = app.session.steps().iter().position(|s| *s == step).unwrap_or(0) + 1;
    match step {
        Step::Connect => connect(app, ui, n),
        Step::Quiet => quiet(app, ui, n),
        Step::Screen => screen(app, ui, n),
        Step::Sanity => sanity(app, ui, n),
        Step::Controls => controls(app, ui, n),
        Step::Flash => flash(app, ui, n),
        Step::Report => report(app, ui, n),
    }
}

fn connect(app: &mut ProbeApp, ui: &mut egui::Ui, n: usize) {
    title(ui, n, "Put the pedal in boot mode");
    para(ui, "Its own software stays off; the pedal waits for this app instead. Nothing is installed on it.");
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Pedal").size(13.0).color(theme::MUTED));
        for p in profile::ALL {
            let on = app.session.profile.id == p.id;
            let r = ui.add_enabled(!app.ran || on, egui::SelectableLabel::new(on, RichText::new(p.name).size(13.0)));
            if r.clicked() {
                app.choose_profile(p);
            }
        }
    });
    if app.session.profile.is_reference() {
        muted(ui, "Reference mode: OpenRig already knows how this pedal is wired, so this run checks that the probe finds it all.");
        if !app.session.profile.drive_note.is_empty() {
            muted(ui, app.session.profile.drive_note);
        }
    } else if !app.session.profile.reported_hardware.is_empty() {
        ui.add_space(4.0);
        panel(ui, theme::PANEL, |ui| {
            let heading = if app.session.profile.hardware_title.is_empty() {
                "Hardware notes"
            } else {
                app.session.profile.hardware_title
            };
            ui.label(RichText::new(heading).size(12.5).strong().color(theme::CYAN));
            for h in app.session.profile.reported_hardware {
                ui.label(RichText::new(format!("• {h}")).size(12.0).color(theme::MUTED));
            }
            if !app.session.profile.optional_drive_label.is_empty() {
                ui.add_space(6.0);
                ui.add_enabled(
                    !app.ran,
                    egui::Checkbox::new(
                        &mut app.session.optional_drive,
                        RichText::new(app.session.profile.optional_drive_label).size(12.5),
                    ),
                );
                if !app.session.profile.optional_drive_note.is_empty() {
                    muted(ui, app.session.profile.optional_drive_note);
                }
            }
        });
    }
    ui.add_space(8.0);
    panel(ui, theme::CARD, |ui| numbered(ui, app.session.profile.boot_steps));
    ui.add_space(12.0);
    let hab = app.session.hab;
    if !app.present {
        if let Some(hint) = app.usb_hint.clone() {
            panel(ui, theme::WARN.gamma_multiply(0.12), |ui| {
                let (headline, detail) = match hint.kind {
                    UsbHintKind::OtherNxp => (
                        format!("Found an NXP chip in boot mode ({}), which is not an i.MX RT106x (1FC9:0135).", hint.summary()),
                        "For safety, the probe will not run on a different chip family. Save the report below and share this USB ID on GitHub so we can add support for it.",
                    ),
                    UsbHintKind::IkMultimedia => (
                        format!("Found an IK Multimedia USB device ({}) - not the NXP ROM boot loader.", hint.summary()),
                        "It looks like the device booted into normal firmware or IK's software DFU mode. If you want to test whether raw NXP boot mode exists, try the alternate button step above, or save this USB ID report right now and share it on GitHub.",
                    ),
                    UsbHintKind::OtherBootloader => (
                        format!("Found a non-NXP bootloader ({}).", hint.summary()),
                        "This device appears to use a different microcontroller family rather than NXP i.MX RT106x. Save the report below and share it on GitHub; knowing the exact chip family is the first step.",
                    ),
                };
                line(ui, "●", theme::WARN, &headline);
                muted(ui, detail);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if secondary(ui, true, "Save / share USB findings") {
                        app.open(Step::Report);
                    }
                    ui.hyperlink_to(
                        RichText::new(app.session.profile.issue_label).size(13.0),
                        app.session.profile.issue_url,
                    );
                });
            });
            ui.add_space(6.0);
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Waiting for the pedal in boot mode").size(14.0).color(theme::CYAN));
            });
            muted(ui, "Nothing after ten seconds? Unplug the power and try again, holding the button a little longer. No driver is needed.");
        }
    } else {
        line(ui, "✓", theme::OK, "Found an i.MX RT106x chip waiting in boot mode (USB 1FC9:0135).");
        match hab {
            Some(crate::sdp::HAB_OPEN) => {
                line(ui, "✓", theme::OK, "Secure boot is open: the probe can run from RAM.");
                if let Some(chip) = &app.session.chip {
                    let lines = chip.summary_lines();
                    if !lines.is_empty() {
                        ui.add_space(4.0);
                        panel(ui, theme::PANEL, |ui| {
                            ui.label(RichText::new("Chip registers (read only)").size(12.0).strong().color(theme::CYAN));
                            for l in lines {
                                ui.label(RichText::new(l).size(11.5).monospace().color(theme::MUTED));
                            }
                        });
                    }
                }
            }
            Some(h) => {
                line(ui, "✗", theme::ERR, &format!("Secure boot is closed (status {h:08X}): the pedal only runs software signed by its maker, so the probe can't run. Please share this on {} - it matters.", app.session.profile.issue_label));
                ui.add_space(6.0);
                if secondary(ui, true, "Save closed-boot report") {
                    app.open(Step::Report);
                }
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    let msg = if crate::sdp::waiting_for_permission() {
                        "Waiting for Android USB permission: tap OK (and Always to avoid re-asking)"
                    } else {
                        "Checking secure boot and chip ID"
                    };
                    ui.label(RichText::new(msg).size(13.5));
                });
            }
        }
    }
    run_state(app, ui, Step::Connect);
    if app.error.is_some() && app.present && secondary(ui, true, "Check again") {
        app.ask_hab();
    }
    next_row(app, ui, app.session.done(Step::Connect), "Next");
}

fn quiet(app: &mut ProbeApp, ui: &mut egui::Ui, n: usize) {
    title(ui, n, "Leave the pedal alone");
    para(ui, "For three seconds, the probe records what the pedal does on its own. Later steps then show only what you change.");
    ui.add_space(12.0);
    let busy = app.busy.is_some();
    let label = if app.session.baseline.is_some() { "Listen again" } else { "Start listening (3 s)" };
    if primary(ui, !busy, label) {
        app.start(Step::Quiet);
    }
    run_state(app, ui, Step::Quiet);
    if let (Some(base), Some(q)) = (&app.session.baseline, &app.session.quiet) {
        ui.add_space(10.0);
        panel(ui, theme::CARD, |ui| {
            let (hi, lo) = base.rest_counts();
            let rest_adcs = base.rest_adcs().len();
            line(ui, "✓", theme::OK, &format!("Recorded {hi} pins resting high, {lo} resting low, and {rest_adcs} resting ADC inputs."));
            if let Some(pm) = &app.session.pull_map {
                let pd_detail = if !pm.weak_pull_down.is_empty() || !pm.strong_pull_down.is_empty() {
                    format!("{} weak / {} strong pull-downs", pm.weak_pull_down.len(), pm.strong_pull_down.len())
                } else {
                    format!("{} external pull-downs", pm.ext_pull_down.len())
                };
                line(
                    ui,
                    "✓",
                    theme::OK,
                    &format!(
                        "Pad bias scan: {} external pull-ups, {pd_detail}, {} floating.",
                        pm.ext_pull_up.len(),
                        pm.floating_count
                    ),
                );
            }
            if !app.session.net_couplings.is_empty() {
                line(
                    ui,
                    "✓",
                    theme::OK,
                    &format!(
                        "Input-only net scan found {}:",
                        plural(app.session.net_couplings.len(), "coupled / reactive pair")
                    ),
                );
                for nc in &app.session.net_couplings {
                    ui.label(RichText::new(format!("    {}", nc.describe())).size(11.5).color(theme::MUTED).monospace());
                }
            }
            if !app.session.i2c_buses.is_empty() {
                let acked: Vec<_> = app.session.i2c_buses.iter().filter(|b| !b.addrs.is_empty()).collect();
                if acked.is_empty() {
                    line(
                        ui,
                        "✓",
                        theme::OK,
                        &format!(
                            "Open-drain I2C scan: checked {}, no devices ACKed in boot mode.",
                            plural(app.session.i2c_buses.len(), "pulled-up bus")
                        ),
                    );
                } else {
                    line(ui, "✓", theme::OK, "Open-drain I2C scan found:");
                    for b in acked {
                        ui.label(RichText::new(format!("    {}", b.describe())).size(12.5).color(theme::MUTED).monospace());
                    }
                }
            }
            if !app.session.i2c_peeks.is_empty() {
                line(ui, "✓", theme::OK, "Read-only I2C raw snapshots:");
                for pk in &app.session.i2c_peeks {
                    ui.label(RichText::new(format!("    {}", pk.describe())).size(11.5).color(theme::MUTED).monospace());
                }
            }
            if q.pins.is_empty() {
                line(ui, "✓", theme::OK, "Nothing moved on its own.");
            } else {
                line(ui, "●", theme::WARN, &format!("{} moved on its own (another chip or a clock): later steps ignore {}.", plural(q.pins.len(), "pin"), if q.pins.len() == 1 { "it" } else { "them" }));
                for l in q.lines() {
                    ui.label(RichText::new(format!("    {l}")).size(12.5).color(theme::MUTED).monospace());
                }
            }
            if app.session.quiet_touched() {
                line(ui, "●", theme::WARN, "Something switched like a button. If you touched the pedal, listen again.");
            }
            if let (Some(hz), Some(sr)) = (app.session.cpu_hz, app.session.sample_rate) {
                muted(ui, &format!("CPU at {:.0} MHz in boot mode, pins read {:.1} million times a second.", hz as f64 / 1e6, sr / 1e6));
            }
        });
        ui.add_space(10.0);
        panel(ui, theme::PANEL, |ui| {
            let (rail_title, rail_desc) = if app.session.profile.rail_reset_scan {
                (
                    "Optional: Rail & Active-LOW Reset Finder (for companion MCUs)",
                    "Safely tests pull-downs HIGH (250 ms) AND non-I2C pull-ups LOW (20 ms reset pulse + 500 ms boot-burst capture & UART decode) at minimum drive strength (DSE=1, aborts in 20 us on contention), plus all-pairs open-drain I2C. Watch if the screen or LEDs flash!",
                )
            } else {
                (
                    "Optional: Targeted Pull-Down Rail Finder (pull-downs only)",
                    "Tests external pull-down pins at DSE=1 (aborts in 20 us on contention) with bus-keeper discharge + clean USB detach (fw 0.3.5). Start with Dry run (0 pins) or GPIO_AD_B0_00 (safe), then First half / Second half or any single pin. Results combine across runs.",
                )
            };
            ui.label(RichText::new(rail_title).size(13.5).strong().color(theme::CYAN));
            muted(ui, rail_desc);
            ui.add_space(6.0);
            if app.session.profile.rail_reset_scan {
                let rail_label = if app.session.rail_findings.is_empty() {
                    "Run Rail & Reset Finder (~10 s)"
                } else {
                    "Run Rail & Reset Finder again"
                };
                if secondary(ui, !busy, rail_label) {
                    app.start_rail_finder();
                }
            } else {
                let cands = app.session.pull_lo_pins();
                let untested = app.session.untested_pull_lo_pins();
                let mut pending_rail: Option<([u32; 4], String)> = None;
                let short_pin = |pin: usize| -> String {
                    let (p, b) = crate::pads::split(pin);
                    crate::pads::pad_name(p, b).unwrap_or_else(|| crate::pads::gpio_name(p, b))
                };
                let pin_label = |pin: usize| -> String {
                    let (p, b) = crate::pads::split(pin);
                    let pad = crate::pads::pad_name(p, b).unwrap_or_else(|| "?".into());
                    let gpio = crate::pads::gpio_name(p, b);
                    match app.session.rail_findings.iter().find(|r| r.pin == pin && !r.active_low) {
                        Some(r) if r.reacted => format!("{pad} ({gpio}) [REACTED]"),
                        Some(r) if r.contention => format!("{pad} ({gpio}) [driven LOW]"),
                        Some(_) => format!("{pad} ({gpio}) [tested]"),
                        None => format!("{pad} ({gpio})"),
                    }
                };
                if !cands.is_empty() {
                    let status_line = if untested.is_empty() {
                        format!("All {} pull-downs tested.", cands.len())
                    } else if untested.len() == 1 {
                        let pin = untested[0];
                        let (p, b) = crate::pads::split(pin);
                        let pad = crate::pads::pad_name(p, b).unwrap_or_else(|| "?".into());
                        let gpio = crate::pads::gpio_name(p, b);
                        format!("1 pull-down left untested: {pad} ({gpio}) - likely the power-off pin if earlier halves shut down.")
                    } else {
                        format!("{} of {} pull-downs still untested.", untested.len(), cands.len())
                    };
                    muted(ui, &status_line);
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if secondary(ui, !busy, "Dry run (0 pins - check USB)") {
                            pending_rail = Some((
                                [0; 4],
                                "Testing Rail Finder USB return (0 pins)".into(),
                            ));
                        }
                        if cands.contains(&0) && secondary(ui, !busy, "Test GPIO_AD_B0_00 (safe)") {
                            pending_rail = Some((
                                crate::flow::Session::pin_mask(&[0]),
                                "Testing GPIO_AD_B0_00".into(),
                            ));
                        }
                        if untested.len() >= 2 {
                            let mid = untested.len() / 2;
                            let first = &untested[..mid];
                            let second = &untested[mid..];
                            if secondary(ui, !busy, &format!("First half ({} untested)", first.len())) {
                                pending_rail = Some((
                                    crate::flow::Session::pin_mask(first),
                                    format!("Testing first half ({} pins)", first.len()),
                                ));
                            }
                            if secondary(ui, !busy, &format!("Second half ({} untested)", second.len())) {
                                pending_rail = Some((
                                    crate::flow::Session::pin_mask(second),
                                    format!("Testing second half ({} pins)", second.len()),
                                ));
                            }
                        } else if untested.len() == 1 {
                            let pin = untested[0];
                            let pad = short_pin(pin);
                            if secondary(ui, !busy, &format!("Test last pin ({pad})")) {
                                pending_rail = Some((
                                    crate::flow::Session::pin_mask(&[pin]),
                                    format!("Testing {pad}"),
                                ));
                            }
                        }
                    });
                    if !cands.contains(&app.rail_pin_sel) {
                        app.rail_pin_sel = untested.first().copied().unwrap_or(cands[0]);
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        let sel_text = pin_label(app.rail_pin_sel);
                        egui::ComboBox::from_id_salt("rail_single_pin")
                            .selected_text(sel_text)
                            .width(ui.available_width().min(300.0))
                            .show_ui(ui, |ui| {
                                for &pin in &cands {
                                    ui.selectable_value(&mut app.rail_pin_sel, pin, pin_label(pin));
                                }
                            });
                        if secondary(ui, !busy, "Test selected pin") {
                            let pin = app.rail_pin_sel;
                            let pad = short_pin(pin);
                            pending_rail = Some((
                                crate::flow::Session::pin_mask(&[pin]),
                                format!("Testing {pad}"),
                            ));
                        }
                    });
                    if untested.len() >= 2 {
                        ui.add_space(4.0);
                        let (lbl, status) = if untested.len() < cands.len() {
                            (
                                format!("Test all {} untested", untested.len()),
                                format!("Testing {} untested pull-downs", untested.len()),
                            )
                        } else {
                            (
                                format!("All {} pull-downs (powered off in v0.2.3)", cands.len()),
                                format!("Testing all {} pull-downs", cands.len()),
                            )
                        };
                        if secondary(ui, !busy, &lbl) {
                            pending_rail = Some((crate::flow::Session::pin_mask(&untested), status));
                        }
                    }
                } else {
                    muted(ui, "No external pull-down pins were found in Quiet listen.");
                }
                if let Some((mask, label)) = pending_rail {
                    app.start_rail_finder_mask(mask, &label);
                }
            }
            if !app.session.extra_i2c.is_empty() {
                ui.add_space(6.0);
                line(ui, "✓", theme::OK, "All-pairs open-drain I2C hits:");
                for ex in &app.session.extra_i2c {
                    ui.label(RichText::new(format!("    {}", ex.describe())).size(11.5).color(theme::MUTED).monospace());
                }
            }
            if app.session.rail_dry_run_ok && app.session.rail_findings.is_empty() {
                ui.add_space(6.0);
                line(ui, "✓", theme::OK, "Rail Finder USB dry run returned cleanly (0 pins driven).");
            }
            if !app.session.rail_findings.is_empty() {
                ui.add_space(6.0);
                let reacted = app.session.rail_findings.iter().filter(|r| r.reacted).count();
                let contention = app.session.rail_findings.iter().filter(|r| r.contention).count();
                line(
                    ui,
                    "✓",
                    theme::OK,
                    &format!(
                        "Tested {} candidates: {} reacted, {} driven/contention (aborted 20 us).",
                        app.session.rail_findings.len(),
                        reacted,
                        contention
                    ),
                );
                for rf in &app.session.rail_findings {
                    let col = if rf.reacted {
                        theme::CYAN
                    } else if rf.contention {
                        theme::WARN
                    } else {
                        theme::MUTED
                    };
                    ui.label(RichText::new(format!("    {}", rf.describe())).size(11.5).color(col).monospace());
                }
            }
        });
    }
    next_row(app, ui, app.session.done(Step::Quiet), "Next");
}

fn plural(n: usize, what: &str) -> String {
    if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") }
}

fn screen(app: &mut ProbeApp, ui: &mut egui::Ui, n: usize) {
    title(ui, n, "What does the screen show?");
    para(ui, "The pedal's own software isn't running now, so whatever is on the screen tells us how it is driven.");
    ui.add_space(6.0);
    muted(ui, "A screen that keeps its picture has its own memory (a controller chip, fed over a few wires). One that goes blank is usually refreshed all the time by the main chip.");
    ui.add_space(10.0);
    let cur = app.session.screen.clone();
    for a in [ScreenAnswer::ShowsImage, ScreenAnswer::LitBlank, ScreenAnswer::Dark] {
        let on = cur.as_ref() == Some(&a);
        if ui.add(egui::SelectableLabel::new(on, RichText::new(a.label()).size(14.0))).clicked() {
            app.session.screen = Some(a);
        }
    }
    ui.horizontal(|ui| {
        let on = matches!(cur, Some(ScreenAnswer::Other(_)));
        if ui.add(egui::SelectableLabel::new(on, RichText::new("Something else:").size(14.0))).clicked() {
            app.session.screen = Some(ScreenAnswer::Other(app.screen_other.clone()));
        }
        let out = TextField::singleline(&mut app.screen_other)
            .title("What the screen shows")
            .hint("what you see")
            .with(|te| te.background_color(theme::CARD).desired_width(300.0))
            .show(ui);
        if out.response.changed() || out.submitted {
            app.session.screen = Some(ScreenAnswer::Other(app.screen_other.clone()));
        }
    });
    next_row(app, ui, app.session.done(Step::Screen), "Next");
}

fn float_pullup_picker(app: &mut ProbeApp, ui: &mut egui::Ui) {
    if app.session.profile.float_pullup {
        return;
    }
    ui.add_space(6.0);
    panel(ui, theme::PANEL, |ui| {
        ui.label(
            RichText::new("Input 47k pull-ups (NC-to-GND & active-LOW buttons)")
                .size(12.5)
                .strong()
                .color(theme::CYAN),
        );
        muted(
            ui,
            "'Pull-downs (NC buttons, safe)' puts 47k pull-ups ONLY on external pull-down pins (zero floating pins touched -> zero shutdowns). 'Pull-downs + safe float (skip B0)' also pulls up safe floating ports (GPIO1, GPIO2 B1, GPIO3, GPIO4) while skipping floating GPIO2 B0. All pull-up modes wait 180 ms for capacitive settle, and read-only GPIO5/SNVS (WAKEUP, ONOFF) are always watched (fw 0.3.8).",
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let enabled = app.busy.is_none();
            for mode in crate::flow::FloatPullupMode::ALL_CHOICES {
                let on = app.session.float_pullup_mode == mode;
                if ui
                    .add_enabled(enabled, egui::SelectableLabel::new(on, RichText::new(mode.label()).size(12.5)))
                    .clicked()
                {
                    app.session.float_pullup_mode = mode;
                }
            }
        });
    });
}

fn sanity(app: &mut ProbeApp, ui: &mut egui::Ui, n: usize) {
    title(ui, n, "First press");
    para(ui, &format!("{} Click Start first: the probe listens for four seconds.", app.session.profile.sanity));
    float_pullup_picker(app, ui);
    ui.add_space(12.0);
    let label = if app.session.sanity.is_some() { "Try again" } else { "Start (4 s)" };
    if primary(ui, app.busy.is_none(), label) {
        app.start(Step::Sanity);
    }
    run_state(app, ui, Step::Sanity);
    if let Some(act) = app.session.sanity.clone() {
        ui.add_space(10.0);
        panel(ui, theme::CARD, |ui| {
            if act.is_empty() {
                line(ui, "○", theme::WARN, "Nothing detected. Try once more and press firmly. If it still shows nothing, carry on: the report will say so.");
                return;
            }
            line(ui, "✓", theme::OK, "Detected:");
            for l in act.lines() {
                ui.label(RichText::new(format!("    {l}")).size(12.5).monospace());
            }
            let src = app.session.profile.sanity_source;
            match app.session.sanity_matches() {
                Some(true) => line(ui, "✓", theme::OK, &format!("Right where expected ({src}). The whole chain works.")),
                Some(false) => line(ui, "●", theme::WARN, &format!("Not where expected ({src}). That's a finding too: the report shows where it is.")),
                None => {}
            }
        });
    }
    next_row(app, ui, app.session.sanity.is_some(), "Next");
}

fn controls(app: &mut ProbeApp, ui: &mut egui::Ui, n: usize) {
    title(ui, n, "Every control, one at a time");
    para(ui, "Click Start, then press, step on or turn one control during the five seconds. Turn knobs from one end to the other.");
    if !app.session.profile.controls_hint.is_empty() {
        ui.add_space(4.0);
        muted(ui, app.session.profile.controls_hint);
    }
    float_pullup_picker(app, ui);
    ui.add_space(12.0);
    let pending = app.session.candidate.is_some();
    if primary(ui, app.busy.is_none() && !pending, "Start (5 s)") {
        app.start(Step::Controls);
    }
    run_state(app, ui, Step::Controls);
    if let Some(c) = app.session.candidate.clone() {
        ui.add_space(10.0);
        panel(ui, theme::CARD, |ui| {
            let empty = c.activity.is_empty();
            if empty {
                line(ui, "○", theme::WARN, "Nothing changed.");
                muted(ui, "Some controls only work once the pedal's own software powers them. Name it below to note it as not detected, or try again.");
            } else {
                ui.label(RichText::new("Activity detected").size(15.0).strong().color(theme::CYAN));
                for l in c.activity.lines() {
                    ui.label(RichText::new(format!("    {l}")).size(12.5).monospace());
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Was that you? Which control?").size(14.0).strong());
            }
            ui.add_space(4.0);
            name_picker(app, ui);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let name = app.name_input.trim().to_string();
                if empty {
                    if primary(ui, !name.is_empty(), "Note it as not detected") {
                        app.session.not_detected(&name);
                        app.name_input.clear();
                    }
                } else if primary(ui, !name.is_empty(), &if name.is_empty() { "Yes, that was me".to_string() } else { format!("Yes, that was {name}") }) {
                    app.session.confirm(&name);
                    app.name_input.clear();
                }
                if !empty && secondary(ui, true, "No, I didn't touch anything") {
                    app.session.reject();
                }
                if secondary(ui, app.busy.is_none(), "Try again") {
                    app.session.candidate = None;
                    app.start(Step::Controls);
                }
            });
        });
    }
    let checks = app.session.reference_checks();
    if !checks.is_empty() {
        ui.add_space(12.0);
        widgets::section(ui, "Reference check");
        for (name, c) in checks {
            let (mark, col, txt) = match c {
                Check::Found => ("✓", theme::OK, "found where OpenRig expects it"),
                Check::Different => ("✗", theme::ERR, "found somewhere else"),
                Check::NotYet => ("○", theme::MUTED, "not tried yet"),
            };
            line(ui, mark, col, &format!("{name}: {txt}"));
        }
    }
    let rep_checks = app.session.reported_checks();
    if !rep_checks.is_empty() {
        ui.add_space(12.0);
        let section_title = if app.session.profile.hardware_title.contains("issue #32") {
            "Reported in issue #32"
        } else if app.session.profile.hardware_title.contains("issue #36") {
            "Confirmed in issue #36"
        } else {
            "Reported controls"
        };
        widgets::section(ui, section_title);
        for (name, c) in rep_checks {
            let (mark, col, txt) = match c {
                Check::Found => ("✓", theme::OK, "confirmed where reported"),
                Check::Different => ("●", theme::WARN, "found on different pins/ADC"),
                Check::NotYet => ("○", theme::MUTED, "not tested yet"),
            };
            line(ui, mark, col, &format!("{name}: {txt}"));
        }
    }
    next_row(app, ui, !pending && !app.session.findings.is_empty(), "Done with every control");
}

fn name_picker(app: &mut ProbeApp, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        for name in app.session.unused_names() {
            let on = app.name_input.eq_ignore_ascii_case(name);
            if ui.add(egui::SelectableLabel::new(on, RichText::new(name).size(12.5))).clicked() {
                app.name_input = name.into();
            }
        }
    });
    TextField::singleline(&mut app.name_input)
        .title("Control name")
        .hint("or type its name")
        .with(|te| te.background_color(theme::BG).desired_width(260.0))
        .show(ui);
}

fn flash(app: &mut ProbeApp, ui: &mut egui::Ui, n: usize) {
    title(ui, n, "Flash layout");
    para(ui, "Reads the layout of the pedal's flash: which chip, how big, where the boot images start and which parts are in use.");
    muted(ui, "Read only, and the contents are never copied to this computer. Takes about 10 to 30 seconds.");
    ui.add_space(12.0);
    let label = if app.session.flash.is_some() { "Read it again" } else { "Read the flash layout" };
    if primary(ui, app.busy.is_none(), label) {
        app.start(Step::Flash);
    }
    run_state(app, ui, Step::Flash);
    if let Some(f) = app.session.flash.clone() {
        ui.add_space(10.0);
        panel(ui, theme::CARD, |ui| {
            for l in f.summary() {
                let (mark, col) = if f.problems.contains(&l) { ("●", theme::WARN) } else { ("", theme::TEXT) };
                if mark.is_empty() {
                    ui.label(RichText::new(l).size(13.5).color(col));
                } else {
                    line(ui, mark, col, &l);
                }
            }
            if let Some((pedal, chip)) = app.session.flash_seen_before() {
                line(ui, "✓", theme::OK, &format!("Same chip as the {pedal}: {chip}."));
            }
            ui.add_space(8.0);
            used_map(ui, &f);
        });
    }
    next_row(app, ui, app.session.flash.is_some(), "Next");
}

/// One square per 64 KB block: lit where something is stored.
fn used_map(ui: &mut egui::Ui, f: &FlashLayout) {
    if f.total_blocks == 0 {
        return;
    }
    widgets::section(ui, "Blocks in use (64 KB each)");
    let per_row = 64u32;
    let cell = ((ui.available_width() / per_row as f32).floor()).clamp(4.0, 10.0);
    let rows = f.total_blocks.div_ceil(per_row);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(cell * per_row as f32, cell * rows as f32), egui::Sense::hover());
    let p = ui.painter();
    for b in 0..f.total_blocks {
        let x = rect.left() + (b % per_row) as f32 * cell;
        let y = rect.top() + (b / per_row) as f32 * cell;
        let r = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(cell - 1.0, cell - 1.0));
        p.rect_filled(r, 1.0, if f.block_used(b) { theme::CYAN } else { theme::LINE });
    }
}

fn report(app: &mut ProbeApp, ui: &mut egui::Ui, n: usize) {
    title(ui, n, "Report");
    para(ui, "Everything found, ready to share. It holds pad names, levels, timings and the flash layout: none of the pedal's memory contents.");
    ui.add_space(8.0);
    ui.label(RichText::new("Anything else worth knowing?").size(13.0).color(theme::MUTED));
    TextField::multiline(&mut app.session.notes)
        .title("Notes")
        .hint("The pedal's firmware version, something odd you noticed…")
        .with(|te| te.desired_rows(3).background_color(theme::CARD).desired_width(f32::INFINITY))
        .show(ui);
    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        if primary(ui, true, "Save report") {
            app.save_report();
        }
        if secondary(ui, true, "Copy as text") {
            ui.ctx().copy_text(app.build_report().markdown());
            app.copied_at = Some(std::time::Instant::now());
        }
        #[cfg(target_os = "android")]
        if secondary(ui, true, "Share report") {
            let _ = openrig_core::platform::share_text("OpenRig Pedal Probe report", &app.build_report().markdown());
        }
        if app.copied_at.is_some_and(|t| t.elapsed().as_secs() < 3) {
            ui.label(RichText::new("Copied").color(theme::OK));
        }
    });
    if let Some(p) = app.saved.clone() {
        ui.add_space(6.0);
        panel(ui, theme::OK.gamma_multiply(0.10), |ui| {
            line(ui, "✓", theme::OK, &format!("Saved {} and the matching .json.", p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()));
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Attach both files to").size(13.5));
                ui.hyperlink_to(RichText::new(app.session.profile.issue_label).size(13.5), app.session.profile.issue_url);
                #[cfg(not(target_os = "android"))]
                if ui.button("Show in folder").clicked() {
                    let _ = openrig_core::store::show_in_folder(&p);
                }
                #[cfg(target_os = "android")]
                if ui.button("Open reports folder").clicked() {
                    if let Some(dir) = p.parent() {
                        let _ = openrig_core::platform::open_folder(dir);
                    }
                }
            });
        });
    }
    run_state(app, ui, Step::Report);
    ui.add_space(12.0);
    widgets::section(ui, "Preview");
    let md = app.build_report().markdown();
    panel(ui, theme::PANEL, |ui| {
        ui.label(RichText::new(md).size(12.0).monospace().color(theme::TEXT));
    });
}

pub fn found_so_far(app: &mut ProbeApp, ui: &mut egui::Ui) {
    widgets::section(ui, "Found so far");
    ui.add_space(2.0);
    let s = &app.session;
    if s.findings.is_empty() && s.flash.is_none() && s.quiet.is_none() && s.chip.is_none() && s.usb_hint.is_none() {
        muted(ui, "Controls, chip info, the screen and the flash layout show up here as you go.");
        return;
    }
    if let Some(u) = &s.usb_hint {
        widgets::section(ui, "USB device");
        ui.label(RichText::new(u.summary()).size(12.0).color(theme::WARN));
        ui.add_space(6.0);
    }
    if let Some(chip) = &s.chip {
        let lines = chip.summary_lines();
        if !lines.is_empty() {
            widgets::section(ui, "Chip");
            for l in lines.into_iter().take(2) {
                ui.label(RichText::new(l).size(11.5).color(theme::MUTED));
            }
            ui.add_space(6.0);
        }
    }
    let mut remove = None;
    for (i, f) in s.findings.iter().enumerate() {
        egui::Frame::NONE.fill(theme::CARD).corner_radius(CornerRadius::same(7)).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&f.name).size(13.5).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("✕").size(11.0).color(theme::MUTED)).frame(false)).on_hover_text("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            });
            if !f.detected {
                ui.label(RichText::new("nothing detected").size(11.5).color(theme::WARN));
            }
            for l in f.activity.lines() {
                ui.label(RichText::new(l).size(11.0).color(theme::MUTED));
            }
        });
        ui.add_space(4.0);
    }
    if let Some(i) = remove {
        app.session.remove_finding(i);
    }
    let s = &app.session;
    if let Some(sc) = &s.screen {
        ui.add_space(6.0);
        widgets::section(ui, "Screen");
        ui.label(RichText::new(sc.label()).size(12.5));
    }
    if let Some(q) = &s.quiet {
        ui.add_space(6.0);
        widgets::section(ui, "At rest");
        ui.label(RichText::new(if q.pins.is_empty() { "nothing moves on its own".to_string() } else { format!("{} moving on its own", plural(q.pins.len(), "pin")) }).size(12.5));
        if !s.net_couplings.is_empty() {
            ui.label(RichText::new(format!("{} coupled / reactive", plural(s.net_couplings.len(), "pin pair"))).size(11.5).color(theme::MUTED));
        }
    }
    if let Some(f) = &s.flash {
        ui.add_space(6.0);
        widgets::section(ui, "Flash");
        ui.label(RichText::new(&f.chip).size(12.5));
        ui.label(RichText::new(format!("{} boot image(s), {} of {} blocks in use", f.boot_images().len(), f.used_blocks, f.total_blocks)).size(11.5).color(theme::MUTED));
    }
}

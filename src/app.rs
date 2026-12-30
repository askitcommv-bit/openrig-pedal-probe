//! The probe's window inside the shared OpenRig shell: top bar, the steps on the left, the current
//! step in the middle, what was found so far on the right, and the status bar.

use crate::demo::{self, DemoBackend};
use crate::flow::{Session, Step};
use crate::profile;
use crate::report::{self, Report};
use crate::sdp::UsbHint;
use crate::worker::{Event, Job, UsbBackend, Worker};
use eframe::egui::{self, Align, Color32, CornerRadius, Layout, Margin, RichText, Stroke};
use openrig_core::{theme, AppMeta, CoreShell, CreditEntry, RigModule};
use std::path::PathBuf;
use std::time::Instant;

pub const COMMIT: &str = env!("PROBE_COMMIT");

/// A probe run in progress.
pub struct Busy {
    pub step: Step,
    pub line: String,
    pub frac: Option<f32>,
}

pub struct ProbeApp {
    pub session: Session,
    worker: Worker,
    pub demo: bool,
    pub present: bool,
    pub usb_hint: Option<UsbHint>,
    hab_asked: bool,
    pub busy: Option<Busy>,
    pub error: Option<String>,
    pub name_input: String,
    pub screen_other: String,
    pub saved: Option<PathBuf>,
    pub copied_at: Option<Instant>,
    pub reports_dir: PathBuf,
    /// Selected candidate pin index for single-pin `MODE_RAIL` tests.
    pub rail_pin_sel: usize,
    /// Any probe run since the pedal was chosen (the choice is locked after that).
    pub ran: bool,
}

fn seq_start() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(1)
}

impl ProbeApp {
    pub fn tool_label(&self) -> String {
        format!("OpenRig Pedal Probe v{} (build {COMMIT})", env!("CARGO_PKG_VERSION"))
    }

    /// Starts a probe run for `step`.
    pub fn start(&mut self, step: Step) {
        if self.busy.is_some() {
            return;
        }
        let ctrl = match step {
            Step::Quiet => self.session.listen_ctrl(crate::flow::QUIET_MS),
            Step::Sanity => self.session.listen_ctrl(crate::flow::SANITY_MS),
            Step::Controls => {
                self.session.candidate = None;
                self.session.listen_ctrl(crate::flow::CONTROL_MS)
            }
            Step::Flash => self.session.flash_ctrl(),
            _ => return,
        };
        self.error = None;
        self.ran = true;
        self.busy = Some(Busy { step, line: "Starting".into(), frac: None });
        self.worker.send(Job::Run(ctrl));
    }

    /// Starts the opt-in contention-guarded `MODE_RAIL` Rail / Reset Finder sweep on Step 2.
    pub fn start_rail_finder(&mut self) {
        self.start_rail_finder_for(None, "Starting Rail / Reset Finder");
    }

    /// Starts a targeted `MODE_RAIL` test for the given pin mask (still clipped to safe profile masks).
    pub fn start_rail_finder_mask(&mut self, mask: [u32; 4], label: &str) {
        self.start_rail_finder_for(Some(mask), label);
    }

    fn start_rail_finder_for(&mut self, mask: Option<[u32; 4]>, label: &str) {
        if self.busy.is_some() {
            return;
        }
        let ctrl = self.session.rail_ctrl_for(mask);
        self.error = None;
        self.ran = true;
        self.busy = Some(Busy { step: Step::Quiet, line: label.into(), frac: None });
        self.worker.send(Job::Run(ctrl));
    }

    pub fn ask_hab(&mut self) {
        self.hab_asked = true;
        self.error = None;
        self.worker.send(Job::Hab);
    }

    pub fn choose_profile(&mut self, p: &'static profile::Profile) {
        if self.ran || self.session.profile.id == p.id {
            return;
        }
        let hab = self.session.hab;
        let chip = self.session.chip.clone();
        let usb_hint = self.session.usb_hint.clone();
        self.session = Session::new(p, seq_start());
        self.session.hab = hab;
        self.session.chip = chip;
        self.session.usb_hint = usb_hint;
        self.name_input.clear();
    }

    pub fn open(&mut self, step: Step) {
        if self.session.can_open(step) {
            self.session.step = step;
        }
    }

    pub fn build_report(&self) -> Report {
        Report::build(&self.session, &self.tool_label(), report::now_stamps().0)
    }

    pub fn save_report(&mut self) {
        let rep = self.build_report();
        let stem = format!("pedal-probe-{}-{}", self.session.profile.id, report::now_stamps().1);
        match rep.save(&self.reports_dir, &stem) {
            Ok(p) => self.saved = Some(p),
            Err(e) => self.error = Some(format!("Couldn't save the report: {e}")),
        }
    }

    fn handle(&mut self, ev: Event) {
        match ev {
            Event::Present(p) => {
                self.present = p;
                if p {
                    self.usb_hint = None;
                } else {
                    self.hab_asked = false;
                }
            }
            Event::UsbHint(hint) => {
                self.usb_hint = hint.clone();
                if hint.is_some() {
                    self.session.usb_hint = hint;
                }
            }
            Event::Hab(Ok(boot)) => {
                self.session.hab = Some(boot.hab);
                self.session.chip = boot.chip;
            }
            Event::Hab(Err(e)) => self.error = Some(format!("The pedal didn't answer: {e}")),
            Event::Progress(line, frac) => {
                if let Some(b) = &mut self.busy {
                    b.line = line;
                    b.frac = frac;
                }
            }
            Event::Ran(r) => {
                let Some(b) = self.busy.take() else { return };
                match r {
                    Ok(out) => {
                        if out.res.mode == crate::abi::MODE_RAIL {
                            self.session.on_rail(&out);
                        } else {
                            match b.step {
                                Step::Quiet => self.session.on_quiet(&out),
                                Step::Sanity => self.session.on_sanity(&out),
                                Step::Controls => self.session.on_control(&out),
                                Step::Flash => self.session.on_flash(&out),
                                _ => {}
                            }
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context, shell: &mut CoreShell) {
        egui::TopBottomPanel::top("top").exact_height(44.0).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                let present = self.present;
                let demo = self.demo;
                let pedal = self.session.profile.name;
                shell.show_brand_badge(ui, ctx, present, |ui| {
                    ui.add_space(14.0);
                    ui.label(RichText::new(pedal).size(13.0).color(theme::TEXT));
                    if demo {
                        openrig_core::widgets::status_badge(ui, "DEMO: MADE-UP DATA", theme::WARN);
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| shell.show_update_button(ui, ctx));
            });
        });
    }

    fn status_bar(&mut self, ctx: &egui::Context, shell: &mut CoreShell) {
        egui::TopBottomPanel::bottom("status").exact_height(28.0).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                let (txt, col) = match (&self.busy, self.present) {
                    (Some(b), _) => (b.line.clone(), theme::CYAN),
                    (None, true) => ("Pedal waiting in boot mode".to_string(), theme::OK),
                    (None, false) => ("No pedal in boot mode".to_string(), theme::MUTED),
                };
                ui.label(RichText::new(txt).size(12.0).color(col));
                ui.separator();
                ui.label(
                    RichText::new(format!("v{} · probe {} · build {COMMIT}", env!("CARGO_PKG_VERSION"), report::fw_version_label(crate::abi::FW_VERSION)))
                        .size(11.0)
                        .color(theme::MUTED),
                );
                shell.show_footer_right(ui, ctx, "");
            });
        });
    }

    fn steps_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("steps").exact_width(210.0).resizable(false).show(ctx, |ui| {
            ui.add_space(14.0);
            openrig_core::widgets::section(ui, "Steps");
            ui.add_space(4.0);
            let steps = self.session.steps();
            for (n, step) in steps.iter().enumerate() {
                let current = self.session.step == *step;
                let done = self.session.done(*step);
                let open = self.session.can_open(*step) && self.busy.is_none();
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.0), egui::Sense::click());
                let resp = resp.on_hover_cursor(if open { egui::CursorIcon::PointingHand } else { egui::CursorIcon::NotAllowed });
                let p = ui.painter();
                if current {
                    p.rect_filled(rect, CornerRadius::same(7), theme::CARD_HOVER);
                } else if resp.hovered() && open {
                    p.rect_filled(rect, CornerRadius::same(7), theme::CARD);
                }
                let c = egui::pos2(rect.left() + 20.0, rect.center().y);
                let (fill, fg) = if done {
                    (theme::OK, theme::BG)
                } else if current {
                    (theme::CYAN, theme::BG)
                } else {
                    (theme::CARD, if open { theme::TEXT } else { theme::MUTED })
                };
                p.circle(c, 11.0, fill, Stroke::new(1.0_f32, if done || current { fill } else { theme::LINE }));
                let mark = if done { "✓".to_string() } else { (n + 1).to_string() };
                p.text(c, egui::Align2::CENTER_CENTER, mark, egui::FontId::proportional(12.0), fg);
                let col = if current || open { theme::TEXT } else { theme::MUTED };
                p.text(
                    egui::pos2(rect.left() + 42.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    step.title(),
                    egui::FontId::proportional(14.0),
                    col,
                );
                if resp.clicked() && open {
                    self.open(*step);
                }
            }
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.add_space(10.0);
                ui.label(
                    RichText::new("Read only: the probe runs from the pedal's RAM and never writes its memory. Unplug the power at any time and the pedal starts normally again.")
                        .size(11.0)
                        .color(theme::MUTED),
                );
                openrig_core::widgets::section(ui, "Safety");
            });
        });
    }

    fn compact_steps_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("steps_compact").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let steps = self.session.steps();
                for (n, step) in steps.iter().enumerate() {
                    let current = self.session.step == *step;
                    let done = self.session.done(*step);
                    let open = self.session.can_open(*step) && self.busy.is_none();
                    let label = if done {
                        format!("✓ {}", step.title())
                    } else {
                        format!("{}. {}", n + 1, step.title())
                    };
                    let r = ui.add_enabled(
                        open || current,
                        egui::SelectableLabel::new(current, RichText::new(label).size(12.5)),
                    );
                    if r.clicked() && open {
                        self.open(*step);
                    }
                }
            });
            ui.add_space(4.0);
        });
    }

    fn found_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("found").exact_width(300.0).resizable(false).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                ui.add_space(14.0);
                crate::view::found_so_far(self, ui);
            });
        });
    }
}

/// Fill for the main action button.
pub const ACCENT: Color32 = Color32::from_rgb(0x3a, 0x6f, 0xd8);

pub fn primary(ui: &mut egui::Ui, enabled: bool, text: &str) -> bool {
    let b = egui::Button::new(RichText::new(text).size(14.0).strong().color(Color32::WHITE))
        .fill(if enabled { ACCENT } else { theme::CARD })
        .min_size(egui::vec2(0.0, 34.0))
        .corner_radius(CornerRadius::same(7));
    ui.add_enabled(enabled, b).clicked()
}

pub fn secondary(ui: &mut egui::Ui, enabled: bool, text: &str) -> bool {
    let b = egui::Button::new(RichText::new(text).size(13.0)).min_size(egui::vec2(0.0, 34.0)).corner_radius(CornerRadius::same(7));
    ui.add_enabled(enabled, b).clicked()
}

/// A rounded block with a tinted background.
pub fn panel(ui: &mut egui::Ui, fill: Color32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, theme::LINE))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

impl RigModule for ProbeApp {
    fn meta() -> AppMeta {
        let ver = env!("CARGO_PKG_VERSION");
        AppMeta {
            product_name: "OpenRig Pedal Probe".into(),
            target_subtitle: "Pedal Probe".into(),
            version: ver.into(),
            github_repo: "askitcommv-bit/openrig-pedal-probe".into(),
            exe_prefix: "OpenRig-Pedal-Probe-v".into(),
            user_agent: format!("OpenRig-Pedal-Probe/{ver}"),
            single_instance_mutex: "Local\\OpenRigPedalProbe_SingleInstance_v1".into(),
            window_title_match: "OpenRig Pedal Probe".into(),
            data_dir_name: "openrig/pedal-probe".into(),
            window_state_file: "window_state.json".into(),
            min_window_size: [980.0, 600.0],
            default_window_size: [1180.0, 760.0],
            credits: vec![CreditEntry::new(
                "NXP i.MX RT boot ROM",
                "https://www.nxp.com/products/i.MX-RT1060",
                "the serial downloader and flash driver built into every i.MX RT chip, which the probe uses to run from RAM and read the flash layout",
            )],
            welcome_credits: Vec::new(),
            credits_footer: "Built on openrig-core (pure Rust). Independent MIT open-source software by askit.fun, not affiliated with IK Multimedia.".into(),
        }
    }

    fn icon() -> Option<egui::IconData> {
        Some(egui::IconData { rgba: include_bytes!("../assets/logo/icon-128.rgba").to_vec(), width: 128, height: 128 })
    }

    fn source_build() -> Option<openrig_core::updater::SourceBuild> {
        // Shipped as prebuilt Linux release tarballs: never embed CARGO_MANIFEST_DIR in the binary.
        None
    }

    fn init(cc: &eframe::CreationContext<'_>, shell: &mut CoreShell) -> Self {
        let demo_env = std::env::var("OPENRIG_PROBE_DEMO").ok().filter(|v| !v.is_empty());
        let profile = std::env::var("OPENRIG_PROBE_PROFILE").map(|p| profile::by_id(&p)).unwrap_or(&profile::TONEX_PEDAL);
        let mut session = Session::new(profile, seq_start());
        let scene = demo_env.as_deref().filter(|v| *v != "1");
        if scene.is_some() {
            shell.demo_mode = true;
        }
        let backend: Box<dyn crate::worker::Backend> = match &demo_env {
            Some(_) => {
                let mut b = DemoBackend::new(false);
                if let Some(name) = scene {
                    demo::scene(name, &mut session, &mut b);
                }
                Box::new(b)
            }
            None => Box::new(UsbBackend),
        };
        let mut app = ProbeApp {
            ran: scene.is_some_and(|s| s != "connect"),
            session,
            worker: Worker::spawn(backend, cc.egui_ctx.clone()),
            demo: demo_env.is_some(),
            present: false,
            usb_hint: None,
            hab_asked: scene.is_some(),
            busy: None,
            error: None,
            name_input: String::new(),
            screen_other: String::new(),
            saved: None,
            copied_at: None,
            reports_dir: shell.meta.data_dir().join("reports"),
            rail_pin_sel: 0, // GPIO_AD_B0_00 (safe aux rail candidate on TONEX Plug / One+)
        };
        if app.session.step == Step::Controls {
            app.name_input = "Gain".into();
        }
        app
    }

    fn update(&mut self, ctx: &egui::Context, shell: &mut CoreShell) {
        for ev in self.worker.poll() {
            self.handle(ev);
        }
        if self.present && !self.hab_asked && self.session.hab.is_none() && self.busy.is_none() {
            self.ask_hab();
        }
        if self.busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.top_bar(ctx, shell);
        self.status_bar(ctx, shell);
        let narrow = ctx.screen_rect().width() < 780.0;
        if narrow {
            self.compact_steps_bar(ctx);
        } else {
            self.steps_panel(ctx);
            self.found_panel(ctx);
        }
        let pad_x = if narrow { 14 } else { 28 };
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(theme::BG).inner_margin(Margin { left: pad_x, right: 0, top: 16, bottom: 0 }))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                    // The scroll area spans to the panel's right edge: keep a gutter there.
                    let w = (ui.available_width() - pad_x as f32).min(760.0);
                    ui.set_max_width(w);
                    ui.add_space(0.0);
                    crate::view::current_step(self, ui);
                    ui.add_space(20.0);
                });
            });
    }
}

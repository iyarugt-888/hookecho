//! The output window (ROADMAP_2 §6.1): a clean picture of the active pane in a window of its own,
//! apart from the operator's controls, for OBS or a second screen. It carries the same broadcast
//! dressing as streaming mode (clock, caption, warning crawl, logo), plus an optional title strap,
//! and none of the operator chrome. Its title stays "HookEcho Output" so a capture source finds it
//! again after a restart.
//!
//! Sized in physical pixels (1080p, 1440p, 4K), so what OBS captures is the size asked for
//! whatever the display scaling, or left free to size by hand; fullscreen fills the monitor the
//! window is on. Native only: a browser tab has one window.

use super::*;

#[path = "scene_take.rs"]
pub(crate) mod take;

#[path = "program_overlays.rs"]
pub(crate) mod overlays;

/// What size the output is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum OutputSize {
    #[default]
    Hd1080,
    Qhd1440,
    Uhd2160,
    /// Whatever the window is dragged to.
    Free,
}

impl OutputSize {
    const ALL: [OutputSize; 4] = [Self::Hd1080, Self::Qhd1440, Self::Uhd2160, Self::Free];

    /// The word settings keep it under.
    fn key(self) -> &'static str {
        match self {
            Self::Hd1080 => "1080",
            Self::Qhd1440 => "1440",
            Self::Uhd2160 => "2160",
            Self::Free => "free",
        }
    }

    fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|s| s.key() == key)
            .unwrap_or_default()
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Hd1080 => "1920 × 1080",
            Self::Qhd1440 => "2560 × 1440",
            Self::Uhd2160 => "3840 × 2160",
            Self::Free => "Free size",
        }
    }

    /// Physical pixels, for the fixed sizes.
    pub(crate) fn pixels(self) -> Option<[f32; 2]> {
        match self {
            Self::Hd1080 => Some([1920.0, 1080.0]),
            Self::Qhd1440 => Some([2560.0, 1440.0]),
            Self::Uhd2160 => Some([3840.0, 2160.0]),
            Self::Free => None,
        }
    }
}

/// Which pane the program output shows (ROADMAP_PARITY M6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ProgramSource {
    /// Not chosen yet: the pane active when the window opens is pinned.
    #[default]
    Unset,
    /// Whichever pane the operator is working in, as before M6.1 — chosen explicitly.
    FollowActive,
    /// This pane (0-based), whatever the operator does in the others.
    Pane(usize),
}

/// The pane program output shows, or why there is none: a pinned pane that has been closed is
/// not quietly replaced by another.
pub(crate) fn program_pane(
    source: ProgramSource,
    active: usize,
    panes: usize,
) -> Result<usize, String> {
    match source {
        ProgramSource::Unset | ProgramSource::FollowActive => {
            Ok(active.min(panes.saturating_sub(1)))
        }
        ProgramSource::Pane(i) if i < panes => Ok(i),
        ProgramSource::Pane(i) => Err(format!("pane {} is not open", i + 1)),
    }
}

/// The window's state; session-only.
#[derive(Default)]
pub(crate) struct OutputWindow {
    pub open: bool,
    /// The pane program shows.
    pub source: ProgramSource,
    /// The scene cued in preview, waiting for Take.
    pub cued: Option<crate::broadcast::Scene>,
    /// Program keeps its own camera: the operator panning or zooming the program pane does not
    /// move the output, and Take sets it.
    pub hold: bool,
    /// The held camera, once taken.
    pub held: Option<crate::render::mercator::Camera>,
    pub size: OutputSize,
    pub fullscreen: bool,
    /// A title strap (a lower third, bottom left above the crawl), when not empty.
    pub strap: String,
    /// Program's pane, while it is being drawn into this window, so the map is dressed as
    /// streaming mode dresses it (the scale's switch and side).
    pub painting: Option<usize>,
    /// Its own warnings and other dated overlays, while it is at another time.
    pub overlays: overlays::ProgramOverlays,
    /// Scene thumbnails decoded for the scene list, by a hash of their stored PNG.
    pub thumbs: std::collections::HashMap<u64, egui::TextureHandle>,
    /// The size the window was last asked to be, so a change is sent once.
    sent: Option<(OutputSize, bool)>,
    /// The scene taken but not on air yet: program stays as it is until its scan is here.
    pub taking: Option<take::PendingTake>,
    /// The size of the picture as it was last drawn, physical pixels, and of its monitor.
    pub drawn: Option<[u32; 2]>,
    monitor: Option<[i32; 2]>,
    /// Where to move the window to, once.
    bring: Option<[i32; 2]>,
    /// How many more times to ask for the size after its monitor changed.
    retries: u8,
    /// Its own label placer. With the operator's, a label in one window took the same spot from
    /// the other, so what the operator looked at decided which warning tags were on air.
    labels: crate::labelplace::Placer,
    /// Where the clock, caption, crawl and strap were last written: labels stay out of there.
    dressed: Vec<egui::Rect>,
    /// Where the window's outer top-left was last seen on the desktop, in points.
    pub position: Option<[i32; 2]>,
    /// Where it was asked to be when it opened, while it is open. egui moves a window whenever
    /// what it is built with changes, and a frame round it means the place reported is not quite
    /// the place asked for: following [`Self::position`] had it jump between two places for ever.
    opened_at: Option<Option<[i32; 2]>>,
}

impl OutputWindow {
    /// The window as settings remember it.
    pub(crate) fn restored(p: &crate::settings::OutputPrefs) -> Self {
        Self {
            // A desktop window: settings synced to a phone or a browser never open one there.
            open: p.open && !cfg!(any(target_os = "android", target_arch = "wasm32")),
            size: OutputSize::from_key(&p.size),
            fullscreen: p.fullscreen,
            strap: p.strap.clone(),
            position: p.position,
            ..Default::default()
        }
    }

    /// What settings should remember of it now.
    pub(crate) fn prefs(&self) -> crate::settings::OutputPrefs {
        crate::settings::OutputPrefs {
            open: self.open,
            size: self.size.key().to_string(),
            fullscreen: self.fullscreen,
            strap: self.strap.clone(),
            position: self.position,
        }
    }
}

/// Points to ask for so the window is `px` physical pixels at `ppp` pixels per point.
pub(crate) fn points_for(px: [f32; 2], ppp: f32) -> [f32; 2] {
    let ppp = if ppp.is_finite() && ppp > 0.0 {
        ppp
    } else {
        1.0
    };
    [px[0] / ppp, px[1] / ppp]
}

/// How many times the size is asked for again after the window's monitor changed. A window manager
/// that cannot fit it keeps saying no, and is not argued with for ever.
const SIZE_RETRIES: u8 = 3;

/// Whether the picture is not the size asked for: a smaller monitor, or a window manager that
/// would not make it. Fullscreen is the monitor's size, whatever that is, and free is any.
pub(crate) fn wrong_size(
    size: OutputSize,
    fullscreen: bool,
    drawn: Option<[u32; 2]>,
) -> Option<String> {
    let asked = size.pixels()?.map(|v| v as u32);
    let drawn = drawn.filter(|d| *d != asked)?;
    let why = if fullscreen {
        "fullscreen takes the monitor's size"
    } else {
        "this monitor or window manager gave it another size"
    };
    Some(format!(
        "The output is {} \u{d7} {}, not {} \u{d7} {}: {why}",
        drawn[0], drawn[1], asked[0], asked[1]
    ))
}

impl HookEchoApp {
    /// Draw the output window, while it is open.
    pub(crate) fn output_window(&mut self, ctx: &egui::Context) {
        self.scene_hotkeys(ctx);
        self.drive_pending_take(ctx);
        // Kept in settings as it changes, so a restart reopens it as it was.
        let prefs = self.output.prefs();
        if prefs != self.settings.output_window {
            self.settings.output_window = prefs;
        }
        if !self.output.open || cfg!(target_arch = "wasm32") {
            self.output.opened_at = None;
            return;
        }
        // Program is pinned to the pane active when the window opened, unless chosen otherwise:
        // the operator moving to another pane does not move the picture on air.
        if self.output.source == ProgramSource::Unset {
            self.output.source = ProgramSource::Pane(self.active);
        }
        let ppp = ctx.pixels_per_point();
        let mut builder = egui::ViewportBuilder::default()
            .with_title("HookEcho Output")
            .with_fullscreen(self.output.fullscreen);
        if let Some(px) = self.output.size.pixels() {
            builder = builder.with_inner_size(points_for(px, ppp));
        }
        // Where it was: the same place on the same monitor, which is the one fullscreen fills
        // (1008.md F3, monitor selection by where the window is put).
        let place = self.output.position;
        if let Some([x, y]) = *self.output.opened_at.get_or_insert(place) {
            builder = builder.with_position([x as f32, y as f32]);
        }
        let want = (self.output.size, self.output.fullscreen);
        let resend = self.output.sent != Some(want);
        let program = program_pane(self.output.source, self.active, self.views.len());
        let mut close = false;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("hookecho-output"),
            builder,
            |vctx, _class| {
                if let Some([x, y]) = self.output.bring.take() {
                    vctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(
                        x as f32, y as f32,
                    )));
                }
                if resend {
                    // A size or fullscreen change after the window exists.
                    vctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(want.1));
                    if let (Some(px), false) = (want.0.pixels(), want.1) {
                        vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                            points_for(px, vctx.pixels_per_point()).into(),
                        ));
                    }
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(egui::Color32::BLACK))
                    .show(vctx, |ui| {
                        let rect = ui.max_rect();
                        let octx = ui.ctx().clone();
                        let idx = match &program {
                            Ok(idx) => *idx,
                            Err(why) => {
                                // Said on the output, not swapped for another pane's picture.
                                ui.painter().text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    format!("No program: {why}"),
                                    egui::FontId::proportional(24.0),
                                    egui::Color32::from_gray(160),
                                );
                                return;
                            }
                        };
                        // A passenger like the mini-loop: the main window's own pane loop owns
                        // the tile caches. A held program view swaps its camera in around the
                        // render, exactly as the mini-loop does, and the pane gets its own back.
                        let held = self.output.hold.then(|| {
                            let cam = *self.output.held.get_or_insert(self.views[idx].camera);
                            std::mem::replace(&mut self.views[idx].camera, cam)
                        });
                        let active = self.active;
                        self.output.painting = Some(idx);
                        let apart = self.begin_program_overlays(&octx, idx);
                        std::mem::swap(&mut self.labels, &mut self.output.labels);
                        self.labels.begin();
                        for spot in &self.output.dressed {
                            self.labels.keep_clear(*spot);
                        }
                        self.render_pane(ui, &octx, idx, rect, false, false, false, false, &[]);
                        std::mem::swap(&mut self.labels, &mut self.output.labels);
                        // A click on the output is not the operator choosing a pane.
                        self.active = active;
                        let painter = octx.layer_painter(egui::LayerId::new(
                            egui::Order::Foreground,
                            egui::Id::new("output_dressing"),
                        ));
                        self.output.dressed = self.paint_broadcast(&octx, &painter, rect, idx);
                        if apart {
                            self.end_program_overlays();
                        }
                        self.output.painting = None;
                        if let Some(pane_cam) = held {
                            self.output.held =
                                Some(std::mem::replace(&mut self.views[idx].camera, pane_cam));
                        }
                        let strap = &self.output.strap;
                        let strap = paint_strap(&painter, rect, strap, &self.settings.broadcast);
                        self.output.dressed.extend(strap);
                    });
                let (px, monitor) = vctx.input(|i| {
                    let px = i.content_rect().size() * i.pixels_per_point();
                    let monitor = i.viewport().monitor_size;
                    let monitor = monitor.map(|m| [m.x.round() as i32, m.y.round() as i32]);
                    (px, monitor)
                });
                self.output.drawn = Some([px.x.round() as u32, px.y.round() as u32]);
                if monitor.is_some() && monitor != self.output.monitor {
                    // Its monitor went, came back or changed mode, and the system may have
                    // resized the window on the way.
                    self.output.monitor = monitor;
                    self.output.retries = SIZE_RETRIES;
                }
                if vctx.input(|i| i.key_pressed(egui::Key::Escape)) && want.1 {
                    self.output.fullscreen = false;
                }
                if vctx.input(|i| i.viewport().close_requested()) {
                    close = true;
                }
                // Remember where it is, but not a fullscreen window's origin: that is the
                // monitor's corner, and the windowed place is what to come back to.
                if !want.1 {
                    if let Some(r) = vctx.input(|i| i.viewport().outer_rect) {
                        self.output.position =
                            Some([r.min.x.round() as i32, r.min.y.round() as i32]);
                    }
                }
            },
        );
        self.output.sent = Some(want);
        if self.output.retries > 0 {
            self.output.retries -= 1;
            if wrong_size(want.0, want.1, self.output.drawn).is_some() && !want.1 {
                self.output.sent = None;
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        if close {
            self.output.open = false;
            self.output.sent = None;
            self.output.drawn = None;
        }
    }

    /// The streaming overlay's settings and the output window's, where streaming mode is set.
    pub(crate) fn streaming_rows(&mut self, ui: &mut egui::Ui) {
        let toggle = |ui: &mut egui::Ui, v: &mut bool, label: &str| ui.checkbox(v, label);
        ui.collapsing("Streaming overlay", |ui| {
            let b = &mut self.settings.broadcast;
            crate::theme::slider(
                ui,
                egui::Slider::new(&mut b.safe_margin_pct, 0.0..=15.0)
                    .suffix(" %")
                    .text("Safe margin"),
            )
            .on_hover_text(
                "Keep the clock, caption, crawl and logo this far in from the edge — \
                 5 % is the broadcast convention",
            );
            toggle(ui, &mut b.clock, "Clock");
            toggle(ui, &mut b.caption, "Source caption");
            toggle(ui, &mut b.crawl, "Warning crawl");
            toggle(ui, &mut b.legend, "Colour scale");
            ui.add_enabled_ui(b.legend, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Scale at the");
                    for side in [
                        crate::broadcast::LegendSide::Left,
                        crate::broadcast::LegendSide::Right,
                    ] {
                        ui.selectable_value(&mut b.legend_side, side, side.label());
                    }
                    ui.label("edge");
                });
            });
            let mut logo = b.logo.clone().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label("Logo");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut logo)
                            .hint_text("path to a PNG")
                            .desired_width(160.0),
                    )
                    .changed()
                {
                    b.logo = (!logo.trim().is_empty()).then(|| logo.trim().to_string());
                }
            });
            if b.logo
                .as_deref()
                .is_some_and(|p| !std::path::Path::new(p).is_file())
            {
                ui.weak("No image at that path");
            }
        });
        // Scenes drive streaming mode on the main map too, so they are on every target.
        self.scene_rows(ui);
        if cfg!(target_arch = "wasm32") {
            return;
        }
        ui.collapsing("Output window", |ui| {
            let o = &mut self.output;
            toggle(ui, &mut o.open, "Open the output window").on_hover_text(
                "A pane, clean, in a window of its own for OBS or a second screen; capture the \
                 window titled \u{201c}HookEcho Output\u{201d}",
            );
            let panes = self.views.len();
            let shown = match o.source {
                ProgramSource::Unset => "The pane active when it opens".to_string(),
                ProgramSource::FollowActive => "Follow the active pane".to_string(),
                ProgramSource::Pane(i) if i < panes => format!("Pane {}", i + 1),
                ProgramSource::Pane(i) => format!("Pane {} (not open)", i + 1),
            };
            egui::ComboBox::from_label("Program shows")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for i in 0..panes {
                        ui.selectable_value(
                            &mut o.source,
                            ProgramSource::Pane(i),
                            format!("Pane {}", i + 1),
                        );
                    }
                    ui.selectable_value(
                        &mut o.source,
                        ProgramSource::FollowActive,
                        "Follow the active pane",
                    );
                })
                .response
                .on_hover_text(
                    "Pin program to one pane so working in the others never changes what is on \
                     air; scenes are taken into this pane",
                );
            if toggle(ui, &mut o.hold, "Hold the program view")
                .on_hover_text(
                    "Program keeps its own camera: panning or zooming that pane no longer moves \
                     the output, and Take sets it",
                )
                .changed()
            {
                // Held from where the pane is looking now; released, the output follows it again.
                o.held = None;
            }
            egui::ComboBox::from_label("Size")
                .selected_text(o.size.label())
                .show_ui(ui, |ui| {
                    for s in OutputSize::ALL {
                        ui.selectable_value(&mut o.size, s, s.label());
                    }
                })
                .response
                .on_hover_text("Physical pixels, whatever the display scaling");
            toggle(ui, &mut o.fullscreen, "Fullscreen")
                .on_hover_text("On the monitor the window is on; Esc there leaves it");
            let warn = ui.visuals().warn_fg_color;
            if o.open {
                if let Some(why) = wrong_size(o.size, o.fullscreen, o.drawn) {
                    ui.colored_label(warn, why);
                }
                if ui
                    .button("Bring the output here")
                    .on_hover_text(
                        "Move the output window to where this window is, windowed: for one left \
                         on a monitor that is no longer there",
                    )
                    .clicked()
                {
                    let here = ui.ctx().input(|i| i.viewport().outer_rect);
                    o.fullscreen = false;
                    o.bring =
                        Some(here.map_or([40, 40], |r| [r.min.x as i32 + 40, r.min.y as i32 + 40]));
                }
            }
            ui.horizontal(|ui| {
                ui.label("Title strap");
                ui.add(
                    egui::TextEdit::singleline(&mut o.strap)
                        .hint_text("e.g. Severe weather coverage")
                        .desired_width(180.0),
                );
            });
        });
    }
}

/// A title strap along the top of the picture, inside the safe margin: a dark band with the text.
fn paint_strap(
    painter: &egui::Painter,
    rect: egui::Rect,
    text: &str,
    style: &crate::broadcast::Broadcast,
) -> Option<egui::Rect> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let inner = rect.shrink(style.margin_px(rect.width(), rect.height()).max(12.0));
    let size = (rect.height() * 0.035).clamp(16.0, 64.0);
    let galley = painter.layout_no_wrap(
        text.to_string(),
        egui::FontId::proportional(size),
        egui::Color32::WHITE,
    );
    let pad = egui::vec2(size * 0.6, size * 0.3);
    let band = egui::Rect::from_min_size(
        egui::pos2(
            inner.left(),
            inner.bottom() - galley.size().y - pad.y * 2.0 - size * 3.0,
        ),
        galley.size() + pad * 2.0,
    );
    painter.rect_filled(band, 3.0, egui::Color32::from_black_alpha(200));
    painter.rect_filled(
        egui::Rect::from_min_size(band.min, egui::vec2(size * 0.18, band.height())),
        0.0,
        egui::Color32::from_rgb(220, 40, 40),
    );
    painter.galley(
        band.min + pad + egui::vec2(size * 0.2, 0.0),
        galley,
        egui::Color32::WHITE,
    );
    Some(band)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_output_window_reopens_as_it_was_left() {
        let mut w = OutputWindow {
            open: true,
            size: OutputSize::Qhd1440,
            fullscreen: true,
            strap: "Severe weather coverage".into(),
            ..Default::default()
        };
        let p = w.prefs();
        assert_eq!(p.size, "1440");
        let back = OutputWindow::restored(&p);
        assert_eq!(
            (back.open, back.size, back.fullscreen, back.strap.as_str()),
            (true, OutputSize::Qhd1440, true, "Severe weather coverage")
        );
        w.size = OutputSize::Free;
        assert_eq!(OutputWindow::restored(&w.prefs()).size, OutputSize::Free);
        // Where it was comes back, and settings written before there was a place still read.
        w.position = Some([1930, 40]);
        assert_eq!(
            OutputWindow::restored(&w.prefs()).position,
            Some([1930, 40])
        );
        let old: crate::settings::OutputPrefs =
            serde_json::from_str(r#"{"open":true,"size":"1080","fullscreen":false,"strap":""}"#)
                .unwrap();
        assert_eq!(OutputWindow::restored(&old).position, None);
        let odd = crate::settings::OutputPrefs {
            size: "8k".into(),
            ..Default::default()
        };
        let r = OutputWindow::restored(&odd);
        assert_eq!((r.open, r.size), (false, OutputSize::Hd1080));
    }

    #[test]
    fn program_stays_on_its_pane_and_a_closed_one_is_not_replaced() {
        use ProgramSource::*;
        // The operator moves to pane 3: a pinned program stays on pane 1.
        assert_eq!(program_pane(Pane(0), 2, 4), Ok(0));
        assert_eq!(program_pane(FollowActive, 2, 4), Ok(2));
        assert_eq!(program_pane(Unset, 2, 4), Ok(2));
        // Pane 3 closed: no program, said, rather than whichever pane is now third or active.
        assert_eq!(
            program_pane(Pane(2), 0, 2),
            Err("pane 3 is not open".into())
        );
        assert_eq!(program_pane(FollowActive, 5, 2), Ok(1));
    }

    #[test]
    fn the_output_is_the_asked_for_pixels_at_any_scaling() {
        assert_eq!(points_for([1920.0, 1080.0], 1.0), [1920.0, 1080.0]);
        assert_eq!(points_for([1920.0, 1080.0], 1.5), [1280.0, 720.0]);
        assert_eq!(points_for([3840.0, 2160.0], 2.0), [1920.0, 1080.0]);
        assert_eq!(
            points_for([1920.0, 1080.0], 0.0),
            [1920.0, 1080.0],
            "a bad scale is 1"
        );
        assert_eq!(OutputSize::Free.pixels(), None);
    }

    #[test]
    fn a_picture_of_another_size_is_said() {
        use OutputSize::*;
        assert_eq!(wrong_size(Hd1080, false, Some([1920, 1080])), None);
        assert_eq!(wrong_size(Hd1080, false, None), None, "not drawn yet");
        assert_eq!(wrong_size(Free, false, Some([800, 611])), None);
        let small = wrong_size(Uhd2160, false, Some([1920, 1040])).unwrap();
        assert!(
            small.contains("1920 \u{d7} 1040, not 3840 \u{d7} 2160"),
            "{small}"
        );
        let full = wrong_size(Hd1080, true, Some([2560, 1440])).unwrap();
        assert!(full.contains("monitor's size"), "{full}");
    }
}

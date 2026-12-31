//! The cross-section page: the section along a line with its cursor, and beside it the
//! time-height history of a watched storm or place, a column a scan. Both draw only what a beam
//! measured; `section_tool` holds where the line is and what goes with it.

use super::section_tool::{on_column, HeightRef, CURSOR};
use super::storm_inspector::{Act, Page};
use super::*;
use crate::storm_scans::{Link, Watch};
use crate::ui::a11y::Named as _;
use crate::ui::workstation as ws;
use crate::ui::xsection_window::{self as panel, RulerEnd, XsControls};
use wxdata::columns::{self, Beam, Gate, GateId, Place, Support};
use xsection_edit::SectionLine;

const MI: f64 = 1.609_344;
const KFT: f64 = 0.3048;
/// Most a column of the history stands for, s either side of its scan.
const HALF_COLUMN_S: f64 = 210.0;
/// A beam this long before its scan began was left from the scan before; this long after, it is
/// not that scan's either.
const STALE_S: (i64, i64) = (60, 900);
const NOTHING: egui::Color32 = egui::Color32::from_gray(18);

/// What the readings are said in.
#[derive(Clone, Copy)]
pub(super) struct Say {
    pub moment: Moment,
    pub factor: f32,
    pub unit: &'static str,
    pub metric: bool,
    pub tz: Option<wxdata::tz::Tz>,
}

impl Say {
    fn value(&self, v: f32) -> String {
        let digits = match self.moment {
            Moment::CorrelationCoefficient | Moment::SpecificDifferentialPhase => 2,
            _ => 1,
        };
        // Adding a plain zero keeps one just under it from reading "-0.0".
        let ten = 10f32.powi(digits as i32);
        let v = (v * self.factor * ten).round() / ten + 0.0;
        format!("{v:.digits$} {}", self.unit).trim_end().to_owned()
    }

    fn gate(&self, g: Gate) -> String {
        match g {
            Gate::Value(v) => self.value(v),
            Gate::NoEcho => "no echo".into(),
            Gate::Folded => "range folded".into(),
        }
    }

    fn height(&self, km: f64) -> String {
        if self.metric {
            format!("{km:.1} km")
        } else {
            format!("{:.1} kft", km / KFT)
        }
    }

    fn along(&self, km: f64) -> String {
        if self.metric {
            format!("{km:.1} km")
        } else {
            format!("{:.1} mi", km / MI)
        }
    }

    pub(super) fn clock(&self, ms: i64) -> String {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|t| crate::timefmt::fmt_clock(t, self.tz, true))
            .unwrap_or_default()
    }

    /// Which gate it is.
    fn which(&self, g: GateId) -> String {
        let out = f64::from(g.range_m) / 1000.0;
        format!(
            "Gate {}, {} out on the {:.1}\u{b0} radial",
            u32::from(g.gate) + 1,
            self.along(out),
            g.azimuth_deg()
        )
    }

    /// What was measured `height` km above the radar over a place: the value, then the beam, its
    /// gate and when it was there. Where no beam passed, why not, and what the nearest found;
    /// with `filled`, also what the display was filled in with there.
    pub(super) fn reading(&self, place: &Place, height: f32, filled: bool) -> (String, String) {
        let when = |b: &Beam| {
            b.time_ms.map_or("scan time unknown".into(), |t| {
                format!("scanned {}", self.clock(t))
            })
        };
        let support = place.support(height);
        let (value, mut detail) = match support {
            Support::In(b) => {
                let mut value = self.gate(b.gate);
                value[..1].make_ascii_uppercase();
                let nothing = if b.gate == Gate::NoEcho {
                    "Scanned, nothing above the radar's threshold\n"
                } else {
                    ""
                };
                return (
                    value,
                    format!(
                        "{nothing}{:.1}\u{b0} beam, centre {}, {} wide \u{b7} {}\n{}",
                        b.elevation_deg,
                        self.height(f64::from(b.height_km)),
                        self.height(f64::from(b.half_km) * 2.0),
                        when(&b),
                        self.which(b.at)
                    ),
                );
            }
            Support::Outside => {
                return (
                    "Not scanned".into(),
                    "No beam passes over this place".into(),
                )
            }
            Support::NoRadial(b) => (
                "Not measured: missing from the scan",
                format!(
                    "The {:.1}\u{b0} tilt has nothing in this direction\n",
                    b.elevation_deg
                ),
            ),
            Support::Between { km } => (
                "Not measured: no beam here",
                format!("In {} of air between beams\n", self.height(f64::from(km))),
            ),
            Support::Under => ("Not measured: under the lowest beam", String::new()),
            Support::Over => (
                "Not measured: over the highest beam",
                "The cone of silence\n".into(),
            ),
        };
        if let Some(b) = columns::nearest(&place.beams, height) {
            let off = f64::from(b.height_km - height);
            let way = if off > 0.0 { "higher" } else { "lower" };
            detail.push_str(&format!(
                "Nearest {:.1}\u{b0} beam, {} {way}: {} \u{b7} {}",
                b.elevation_deg,
                self.height(off.abs()),
                self.gate(b.gate),
                when(b)
            ));
        }
        if let Some(v) = place.estimate(height).filter(|_| filled) {
            detail.push_str(&format!(
                "\nDrawn as about {}: an estimate from the beams around it",
                self.value(v)
            ));
        }
        (value.into(), detail)
    }
}

/// Round steps for about `want` marks up to `top`.
fn step(top: f64, want: f64) -> f64 {
    let raw = top / want;
    let ten = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .map(|k| k * ten)
        .into_iter()
        .find(|s| *s >= raw)
        .unwrap_or(raw)
}

/// Slanted lines over a part nothing is known of.
fn hatch(painter: &egui::Painter, rect: egui::Rect) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(38, 40, 46));
    let line = egui::Stroke::new(1.0, egui::Color32::from_rgb(66, 70, 80));
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        painter.line_segment(
            [
                egui::pos2(x, rect.bottom()),
                egui::pos2(x + rect.height(), rect.top()),
            ],
            line,
        );
        x += 9.0;
    }
}

/// Text on a dark backing, so it reads over any echo.
fn plate(p: &egui::Painter, at: egui::Pos2, a: egui::Align2, words: String, c: egui::Color32) {
    let galley = p.layout_no_wrap(words, egui::FontId::proportional(10.5), c);
    let rect = a.anchor_size(at, galley.size());
    p.rect_filled(rect.expand(1.5), 2.0, egui::Color32::from_black_alpha(170));
    p.galley(rect.min, galley, c);
}

/// The height scale at the left of a panel `top_km` high.
fn heights(painter: &egui::Painter, rect: egui::Rect, top_km: f64, metric: bool) {
    let (per, unit) = if metric { (1.0, "km") } else { (KFT, "kft") };
    let by = step(top_km / per, 5.0);
    let faint = egui::Stroke::new(1.0, egui::Color32::from_white_alpha(26));
    let mut h = by;
    while h * per <= top_km * 0.97 {
        let y = rect.bottom() - (h * per / top_km) as f32 * rect.height();
        painter.hline(rect.x_range(), y, faint);
        plate(
            painter,
            egui::pos2(rect.left() + 3.0, y),
            egui::Align2::LEFT_CENTER,
            format!("{h:.0} {unit}"),
            egui::Color32::from_gray(215),
        );
        h += by;
    }
}

/// One scan of the history.
struct Column {
    time: i64,
    ll: [f64; 2],
    link: Link,
    /// `None` until the scan is read.
    beams: Option<Vec<Beam>>,
    /// The panel's zero there, km above the radar.
    base: f32,
}

/// How far each column reaches either side of its own time, s: to the middle between scans, and no
/// farther than a scan lasts.
fn reaches(times: &[i64]) -> Vec<(f64, f64)> {
    let half = |a: i64, b: i64| ((b - a) as f64 / 2.0).clamp(30.0, HALF_COLUMN_S);
    (0..times.len())
        .map(|i| {
            let before = (i > 0).then(|| half(times[i - 1], times[i]));
            let after = times.get(i + 1).map(|n| half(times[i], *n));
            let one = before.or(after).unwrap_or(HALF_COLUMN_S);
            (before.unwrap_or(one), after.unwrap_or(one))
        })
        .collect()
}

fn stale(b: &Beam, scan: i64) -> bool {
    b.time_ms
        .is_some_and(|t| t / 1000 < scan - STALE_S.0 || t / 1000 > scan + STALE_S.1)
}

impl HookEchoApp {
    fn say(&self) -> Say {
        let (factor, unit) = display_units(self.xsection_moment, &self.settings);
        let site = self.views[self.section_pane()].site.clone();
        Say {
            moment: self.xsection_moment,
            factor,
            unit,
            metric: self.metric_in(self.section_pane()),
            tz: site.map_or_else(|| self.active_tz(), |s| self.replay_tz(&s)),
        }
    }

    /// The ground along the line (ROADMAP_PARITY M3.6): its tiles asked for, and what is here
    /// sampled where the section samples its columns.
    fn section_ground(&mut self, ctx: &egui::Context) {
        const N: usize = 101;
        let Some(line) = self.xsection_line() else {
            return;
        };
        let at = |i: usize| {
            let t = i as f64 / (N - 1) as f64;
            [0, 1].map(|k| line.a[k] + (line.b[k] - line.a[k]) * t)
        };
        let mut profile = panel::GroundProfile::default();
        for i in 0..N {
            let p = at(i);
            if i % 10 == 0 {
                self.request_ground(p[0], p[1], ctx);
            }
            profile.msl_m.push(match self.terrain.ground(p[0], p[1]) {
                terrain_cache::Ground::Known {
                    msl_m,
                    resolution_m,
                } => {
                    profile.resolution_m = Some(resolution_m);
                    Some(msl_m as f32)
                }
                terrain_cache::Ground::Loading => {
                    profile.loading = true;
                    None
                }
                terrain_cache::Ground::Unknown => None,
            });
        }
        self.section.ground = profile;
    }

    /// The page, once a frame.
    pub(crate) fn section_page(&mut self, ctx: &egui::Context) {
        if !self.section.open {
            if self.xsection_source.is_some() {
                self.close_section();
            }
            self.keep_section(ctx);
            return;
        }
        self.section_ground(ctx);
        self.poll_xs_fusion(ctx);
        self.draw_section_panel(ctx);
        self.section_link_cut(self.section_pane(), ctx);
        let mut open = true;
        let title = "Cross-section";
        let window = self.drawer.page_sized(
            ctx,
            title,
            &mut open,
            false,
            560.0,
            egui::Window::new(title).default_width(560.0).vscroll(true),
        );
        if let Some(window) = window {
            let t = self.ws_tokens();
            window.show(ctx, |ui| {
                if crate::platform::phone_layout() {
                    ui.spacing_mut().interact_size.y = 44.0;
                    ui.spacing_mut().button_padding.y = 8.0;
                }
                self.section_head(ui);
                if self.section.kept.history {
                    self.history(ui, &t);
                } else {
                    self.section_body(ui, &t);
                }
            });
        }
        if !open {
            self.close_section();
        }
        self.keep_section(ctx);
    }

    /// Which page, which product, and the storms to cut through.
    fn section_head(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut through = None;
        ui.horizontal_wrapped(|ui| {
            let history = &mut self.section.kept.history;
            ui.selectable_value(history, false, "Section");
            ui.selectable_value(history, true, "Time-height")
                .on_hover_text("One place or storm, a column a scan");
            let mut moment = self.xsection_moment;
            egui::ComboBox::from_id_salt("section_moment")
                .width(64.0)
                .selected_text(crate::products::info(moment).short)
                .show_ui(ui, |ui| {
                    for m in Moment::ALL {
                        let info = crate::products::info(m);
                        ui.selectable_value(&mut moment, m, info.name);
                    }
                })
                .response
                .on_hover_text("Product");
            if moment != self.xsection_moment {
                self.xsection_moment = moment;
                if self.xsection_line().is_some() {
                    self.build_xsection(self.section_pane(), &ctx);
                }
            }
            ui.menu_button("Through a storm", |ui| {
                let site = self.views[self.section_pane()].site.clone();
                for w in &self.settings.watchlist.storms {
                    if Some(&w.site) != site.as_ref() {
                        continue;
                    }
                    ui.label(&w.name);
                    ui.horizontal(|ui| {
                        let ways: &[_] = if w.motion().is_some() {
                            &[("Along", Through::Along), ("Across", Through::Across)]
                        } else {
                            &[("West to east", Through::WestEast)]
                        };
                        for (name, way) in ways {
                            if ui.button(*name).clicked() {
                                through = Some((Some(w.id), *way));
                            }
                        }
                    });
                }
                if ui.button("Pick on map\u{2026}").clicked() {
                    through = Some((None, Through::Along));
                }
            });
        });
        match through {
            Some((Some(id), way)) => self.section_through(id, way, &ctx),
            Some((None, _)) => {
                self.open_storm_inspector();
                self.storm_inspector.picking = false;
                self.storm_act(Act::Pick, None, &ctx);
            }
            None => {}
        }
    }

    fn section_body(&mut self, ui: &mut egui::Ui, t: &ws::Tokens) {
        let ctx = ui.ctx().clone();
        let pane = self.section_pane();
        let Some(line) = self.xsection_line() else {
            ui.label("Tap two points on the map, or cut through a storm.");
            let armed = self.tool == MapTool::CrossSection;
            if ui.selectable_label(armed, "Draw on map").clicked() {
                self.tool = if armed {
                    MapTool::Interrogate
                } else {
                    MapTool::CrossSection
                };
            }
            return;
        };
        let say = self.say();
        let ruler = self.section_panel(ui, &line, &say);
        if let Some(why) = self.section.stayed {
            ui.add(egui::Label::new(ws::text(why, 12.0, t.warn)).wrap());
        }
        self.section_reading(ui, t, &line, &say);
        if let Some(time) = self.xsection_source.as_ref().map(|s| s.time) {
            let site = self.views[pane].site.clone().unwrap_or_default();
            let mut words = format!("{site} {}", crate::archive_events::stamp(time, say.tz));
            if let Some(w) = self.section_storm() {
                words.push_str(&format!(" \u{b7} goes with {}", w.name));
            }
            ws::note(ui, t, words);
        }
        if let Some(why) = self.section_mismatch() {
            ui.add(egui::Label::new(ws::text(why, 12.0, t.warn)).wrap());
        }
        if let Some(ends) = ruler {
            if let Some(xs) = &self.xsection {
                let zero = ends.map(|e| {
                    let share = e.along_km / xs.length_km.max(1e-9);
                    f64::from(self.section_zero(share).unwrap_or(0.0))
                });
                let antenna = self.section_antenna_km();
                let r = panel::ruler_reading(xs, ends, zero, antenna, &self.section.ground);
                for l in panel::ruler_text(&r, self.xsection_moment) {
                    ui.label(egui::RichText::new(l).monospace().size(11.0));
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            let armed = self.tool == MapTool::CrossSection;
            if ui
                .selectable_label(armed, "Move on map")
                .on_hover_text(
                    "Drag A, B, the middle, the \u{21bb} handle or the cursor's mark on the map \
                     (Shift snaps to 15\u{b0}, Esc puts it back); tap elsewhere to start another",
                )
                .clicked()
            {
                self.tool = if armed {
                    MapTool::Interrogate
                } else {
                    MapTool::CrossSection
                };
            }
            if let Some(ll) = self.section_cursor_ll() {
                if ui
                    .button("Time-height here")
                    .on_hover_text("The beams over the cursor's place, scan after scan")
                    .clicked()
                {
                    self.section_history_here(ll);
                }
            }
            let pin = self.views[pane].map_3d.pin;
            if let (Some(ll), Some(c)) = (self.section_cursor_ll(), self.section.kept.cursor) {
                if ui
                    .button("Pin")
                    .on_hover_text("Keep this place and height while the line and the scan change")
                    .clicked()
                {
                    self.pin_at(pane, ll, c[1] as f32);
                }
            }
            if let Some(pin) = pin {
                if ui
                    .button("Through the pin")
                    .on_hover_text("Move the line's middle, and the cursor, to the pinned place")
                    .clicked()
                {
                    let through = line.moved_to(pin.ll);
                    self.set_xsection_line(pane, through, &ctx);
                    let up = f64::from(self.pin_height(pane, &pin));
                    self.section.kept.cursor = Some([through.length_km() / 2.0, up]);
                }
                if ui.button("Unpin").clicked() {
                    self.views[pane].map_3d.pin = None;
                }
            }
            if ui
                .button("Reset")
                .on_hover_text("The line as it was placed, the whole height, no cursor")
                .clicked()
            {
                self.section_reset(&ctx);
            }
        });
        if let Some(w) = self.section_storm().map(|w| w.name.clone()) {
            let mut on = true;
            ui.checkbox(&mut on, format!("Goes with {w} from scan to scan"));
            if !on {
                self.section.kept.anchor = None;
                self.section.stayed = None;
            }
        }
        egui::CollapsingHeader::new("Ends, bearing and cursor").show(ui, |ui| {
            self.section_numbers(ui, pane, &line, &say, &ctx);
        });
        egui::CollapsingHeader::new("Heights and drawing").show(ui, |ui| {
            self.section_options(ui, t, pane, &say, &ctx);
        });
        if let Some(xs) = &self.xsection {
            ws::note(ui, t, self.xsection_info(xs));
        }
        if let Some(s) = &self.xs_fusion.status {
            ws::note(ui, t, s.clone());
        }
    }

    /// The panel, its scales and its cursor. The ruler's ends, when it is on.
    fn section_panel(
        &mut self,
        ui: &mut egui::Ui,
        line: &SectionLine,
        say: &Say,
    ) -> Option<[RulerEnd; 2]> {
        let w = ui.available_width().max(200.0);
        let size = egui::vec2(w, (w * 0.42).clamp(130.0, 270.0));
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        let resp = resp.named("Cross-section, A at the left. Arrow keys move the cursor");
        let painter = ui.painter_at(rect);
        hatch(&painter, rect);
        let (Some(xs), Some(tex)) = (&self.xsection, &self.xsection_tex) else {
            let waiting = self.views[self.section_pane()].volume.is_none();
            let words = match self.section.why {
                _ if waiting => "Waiting for the radar scan\u{2026}",
                Some(why) => why,
                None => "Reading the scan\u{2026}",
            };
            plate(
                &painter,
                rect.center(),
                egui::Align2::CENTER_CENTER,
                words.into(),
                egui::Color32::WHITE,
            );
            return None;
        };
        let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        painter.image(tex.id(), rect, uv, egui::Color32::WHITE);
        let length = line.length_km();
        let top = f64::from(xs.max_height_km);
        let known = self.section_zero_known();
        let zero = |share: f64| {
            let z = self.section_zero(share).filter(|_| known).unwrap_or(0.0);
            f64::from(z)
        };
        let place = |along: f64, height: f64| {
            let share = along / length.max(1e-9);
            egui::pos2(
                rect.left() + share as f32 * rect.width(),
                rect.bottom() - ((height - zero(share)) / top) as f32 * rect.height(),
            )
        };
        if self.xsection_beam_rise {
            panel::draw_beam_rise(ui, rect, xs);
        }
        let antenna = self.section_antenna_km();
        // The ground: filled, so a beam that runs into it is seen to.
        if let Some(antenna) = antenna {
            let ground = &self.section.ground.msl_m;
            let n = ground.len().max(2) - 1;
            let brown = egui::Color32::from_rgb(120, 84, 48);
            for (i, pair) in ground.windows(2).enumerate() {
                let [Some(a), Some(b)] = *pair else {
                    continue;
                };
                let at = |i: usize, m: f32| {
                    place(
                        length * i as f64 / n as f64,
                        f64::from(m) / 1000.0 - antenna,
                    )
                };
                let (p, q) = (at(i, a), at(i + 1, b));
                if p.y < rect.bottom() || q.y < rect.bottom() {
                    let foot = |p: egui::Pos2| egui::pos2(p.x, rect.bottom().max(p.y));
                    painter.add(egui::Shape::convex_polygon(
                        vec![p, q, foot(q), foot(p)],
                        brown,
                        egui::Stroke::NONE,
                    ));
                }
            }
        }
        if self.section.kept.height == HeightRef::Radar || !known {
            if let Some(l) = self.column_height_line(self.section_pane(), line) {
                panel::draw_column_height(ui, rect, xs, &l);
            }
        }
        heights(&painter, rect, top, say.metric);
        let (per, unit) = if say.metric { (1.0, "km") } else { (MI, "mi") };
        let by = step(length / per, 5.0);
        let grey = egui::Color32::from_gray(215);
        let mut d = by;
        while d * per < length * 0.93 {
            let x = rect.left() + (d * per / length) as f32 * rect.width();
            painter.vline(
                x,
                rect.bottom() - 5.0..=rect.bottom(),
                egui::Stroke::new(1.0, grey),
            );
            let at = egui::pos2(x, rect.bottom() - 6.0);
            plate(
                &painter,
                at,
                egui::Align2::CENTER_BOTTOM,
                format!("{d:.0} {unit}"),
                grey,
            );
            d += by;
        }
        let blue = egui::Color32::from_rgb(90, 220, 255);
        let foot = egui::vec2(3.0, -3.0);
        plate(
            &painter,
            rect.left_bottom() + foot,
            egui::Align2::LEFT_BOTTOM,
            "A".into(),
            blue,
        );
        plate(
            &painter,
            rect.right_bottom() - egui::vec2(3.0, 3.0),
            egui::Align2::RIGHT_BOTTOM,
            "B".into(),
            blue,
        );

        let read = |p: egui::Pos2| {
            let share = on_column(f64::from((p.x - rect.left()) / rect.width()));
            let up = f64::from(((rect.bottom() - p.y) / rect.height()).clamp(0.0, 1.0));
            [share * length, zero(share) + up * top]
        };
        let on = egui::Id::new("xs_ruler_on");
        let ends = egui::Id::new("xs_ruler");
        let ruler_on = ui.data(|d| d.get_temp::<bool>(on).unwrap_or(false));
        if ruler_on {
            type Kept = (f64, [RulerEnd; 2]);
            let mut r = ui
                .data(|d| d.get_temp::<Kept>(ends))
                .filter(|(l, _)| (l - length).abs() < 1e-6)
                .map(|(_, e)| e);
            if let Some(p) = resp.interact_pointer_pos() {
                let [along_km, above_antenna_km] = read(p);
                let e = RulerEnd {
                    along_km,
                    above_antenna_km,
                };
                match &mut r {
                    Some(r) if resp.dragged() && !resp.drag_started() => r[1] = e,
                    _ if resp.drag_started() || resp.clicked() => r = Some([e, e]),
                    _ => {}
                }
            }
            if let Some(e) = r {
                ui.data_mut(|d| d.insert_temp(ends, (length, e)));
                let [p, q] = e.map(|e| place(e.along_km, e.above_antenna_km));
                painter.line_segment([p, q], egui::Stroke::new(3.0, egui::Color32::BLACK));
                painter.line_segment([p, q], egui::Stroke::new(1.5, egui::Color32::WHITE));
                for (p, n) in [(p, "1"), (q, "2")] {
                    painter.circle_filled(p, 4.0, egui::Color32::WHITE);
                    let at = p + egui::vec2(6.0, -6.0);
                    plate(&painter, at, egui::Align2::LEFT_BOTTOM, n.into(), grey);
                }
            }
            return r;
        }
        if let Some(pin) = self.views[self.section_pane()].map_3d.pin {
            let (km, toward) = crate::geo::great_circle(line.a, pin.ll);
            let (out, along) = (toward - line.bearing()).to_radians().sin_cos();
            if (km * out).abs() < 1.0 && (0.0..=length).contains(&(km * along)) {
                let up = self.pin_height(self.section_pane(), &pin);
                probe::pin_mark(&painter, place(km * along, f64::from(up)));
            }
        }
        let mut cursor = self.section.kept.cursor;
        let floor = zero(0.5);
        if let Some(p) = resp.interact_pointer_pos() {
            cursor = Some(read(p));
            resp.request_focus();
        } else if resp.has_focus() {
            let step = arrows(ui, resp.id);
            if step != egui::Vec2::ZERO {
                let c = cursor.get_or_insert([length / 2.0, floor + top / 4.0]);
                c[0] = on_column(c[0] / length.max(1e-9) + f64::from(step.x) / 90.0) * length;
                let z = zero(c[0] / length.max(1e-9));
                c[1] = (c[1] + f64::from(step.y) * top / 100.0).clamp(z, z + top);
            }
        }
        if let Some([along, height]) = cursor {
            crosshair(&painter, rect, place(along, height));
        }
        if self.section.kept.cursor != cursor {
            self.section.kept.cursor = cursor;
            // The map drew before the panel: its mark is one frame behind without this.
            ui.ctx().request_repaint();
        }
        None
    }

    /// What is under the cursor.
    fn section_reading(
        &mut self,
        ui: &mut egui::Ui,
        t: &ws::Tokens,
        line: &SectionLine,
        say: &Say,
    ) {
        let Some(c) = &self.section.columns else {
            return;
        };
        let Some([along, height]) = self.section.kept.cursor else {
            ws::note(ui, t, "Press or drag on the section to read it");
            return;
        };
        let k = &self.section.kept;
        let motion = (k.storm_relative && say.moment == Moment::Velocity)
            .then(|| self.section_motion())
            .flatten();
        let relative = motion.as_ref().map(|m| c.storm_relative(m.0));
        let c = relative.as_ref().unwrap_or(c);
        let i = c.index(along);
        let Some(beams) = c.columns.get(i).cloned() else {
            return;
        };
        let lost = c.lost.get(i).cloned().unwrap_or_default();
        let place = Place { beams, lost };
        let (fill, ll) = (k.fill, self.section_cursor_ll().unwrap_or(line.a));
        let (pane, ctx) = (self.section_pane(), ui.ctx().clone());
        let at = (ll, height as f32);
        let (mut value, beam) = self.say_reading(pane, say, &place, at, fill, &ctx);
        if let Some((_, m)) = motion {
            value.push_str(&format!(" relative to a storm going {m}"));
        }
        ui.label(ws::text(value, 15.0, t.text).strong());
        ws::note(ui, t, beam);
        let antenna = self.section_antenna_km();
        let ground = self.section.ground.at(along, line.length_km());
        ws::note(
            ui,
            t,
            format!(
                "{} from A \u{b7} {}",
                say.along(along),
                altitudes(say, height, antenna, ground)
            ),
        );
    }

    /// The line and the cursor in numbers.
    fn section_numbers(
        &mut self,
        ui: &mut egui::Ui,
        pane: usize,
        line: &SectionLine,
        say: &Say,
        ctx: &egui::Context,
    ) {
        let mut next = *line;
        for (end, name) in [(&mut next.a, "A"), (&mut next.b, "B")] {
            ui.horizontal(|ui| {
                ui.strong(name);
                for (k, what, limit) in [(1, "latitude", 89.0), (0, "longitude", 180.0)] {
                    ui.add(
                        egui::DragValue::new(&mut end[k])
                            .range(-limit..=limit)
                            .speed(0.002)
                            .fixed_decimals(3)
                            .suffix("\u{b0}"),
                    )
                    .named(&format!("{name}, {what}"));
                }
            });
        }
        if next != *line {
            if next.length_km() > 1.0 {
                self.set_xsection_line(pane, next, ctx);
            }
            return;
        }
        let before = XsControls {
            bearing_deg: line.bearing(),
            length_km: line.length_km(),
            ..Default::default()
        };
        let mut ctl = before.clone();
        ui.horizontal_wrapped(|ui| {
            ui.label("Bearing");
            ui.add(
                egui::DragValue::new(&mut ctl.bearing_deg)
                    .range(0.0..=359.9)
                    .speed(0.5)
                    .max_decimals(1)
                    .suffix("\u{b0}"),
            )
            .named("Bearing from A to B; the line swings about its middle");
            ui.label("Length");
            let (per, unit) = if say.metric {
                (1.0, " km")
            } else {
                (MI, " mi")
            };
            let mut l = ctl.length_km / per;
            let drag = egui::DragValue::new(&mut l)
                .range(5.0 / per..=460.0 / per)
                .speed(0.5)
                .max_decimals(1)
                .suffix(unit);
            if ui
                .add(drag)
                .named("Length; the middle stays where it is")
                .changed()
            {
                ctl.length_km = l * per;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Slide");
            for (label, km) in [
                ("\u{2190}5", -5.0f64),
                ("\u{2190}1", -1.0),
                ("1\u{2192}", 1.0),
                ("5\u{2192}", 5.0),
            ] {
                let way = if km < 0.0 { "left" } else { "right" };
                let name = format!("Slide the line {:.0} km to the {way} of A to B", km.abs());
                if ui.button(label).named(&name).clicked() {
                    ctl.slide_km += km;
                }
            }
            if ui
                .button("Radial")
                .on_hover_text(
                    "Swing it about its middle onto the radar's beam, so velocity along it reads \
                     straight",
                )
                .clicked()
            {
                ctl.radial = true;
            }
            if ui.button("A\u{21c4}B").named("Swap the ends").clicked() {
                ctl.swap = true;
            }
        });
        if ctl != before {
            self.apply_xsection_controls(pane, *line, &before, &ctl, ctx);
        }
        if let Some([along, height]) = &mut self.section.kept.cursor {
            ui.horizontal(|ui| {
                ui.label("Cursor");
                ui.add(
                    egui::DragValue::new(along)
                        .range(0.0..=line.length_km())
                        .speed(0.1)
                        .fixed_decimals(1)
                        .suffix(" km"),
                )
                .named("Cursor, km from A");
                ui.add(
                    egui::DragValue::new(height)
                        .range(-3.0..=25.0)
                        .speed(0.05)
                        .fixed_decimals(2)
                        .suffix(" km up"),
                )
                .named("Cursor, km above the radar");
            });
        }
    }

    fn height_choice(&mut self, ui: &mut egui::Ui, t: &ws::Tokens) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Heights");
            for h in HeightRef::ALL {
                ui.selectable_value(&mut self.section.kept.height, h, h.words());
            }
        });
        ui.horizontal(|ui| {
            ui.label("Up to");
            ui.add(
                egui::DragValue::new(&mut self.section.kept.top_km)
                    .range(3.0..=20.0)
                    .speed(0.1)
                    .max_decimals(1)
                    .suffix(" km"),
            )
            .named("Top of the panel, km");
        });
        if self.section.kept.height == HeightRef::Ground && !self.section_zero_known() {
            let words = if self.section.ground.loading {
                "Loading the terrain; measured from the radar until then"
            } else {
                "No terrain for all of this line; measured from the radar"
            };
            ui.add(egui::Label::new(ws::text(words, 12.0, t.warn)).wrap());
        }
    }

    fn section_options(
        &mut self,
        ui: &mut egui::Ui,
        t: &ws::Tokens,
        pane: usize,
        say: &Say,
        ctx: &egui::Context,
    ) {
        ui.add_enabled_ui(!self.xs_fusion.on, |ui| self.height_choice(ui, t));
        let fill = &mut self.section.kept.fill;
        let changed = ui.checkbox(fill, "Fill between beams").on_hover_text(
            "Work out values between beams that are near each other. They were not measured, \
                 and the reading still says so",
        );
        if changed.changed() && self.xsection_cut_3d {
            self.views[pane].map_3d.measured = !self.section.kept.fill;
        }
        ui.checkbox(&mut self.xsection_beam_rise, "Beam lines")
            .on_hover_text("Each tilt's middle, as it climbs away from the radar");
        if say.moment == Moment::Velocity {
            let motion = self.section_motion();
            let words = motion.as_ref().map_or("Storm-relative".into(), |m| {
                format!("Storm-relative (taking off {})", m.1)
            });
            ui.add_enabled(
                motion.is_some(),
                egui::Checkbox::new(&mut self.section.kept.storm_relative, words),
            )
            .on_disabled_hover_text("Needs a storm seen in three scans");
        }
        let mut cut = self.xsection_cut_3d;
        if ui
            .add_enabled(
                self.volume3d_supported,
                egui::Checkbox::new(&mut cut, "Cut the 3D view here"),
            )
            .on_hover_text("A 4 km slab of the 3D volume along this line; either moves the other")
            .on_disabled_hover_text("This device has no 3D textures to draw a volume with")
            .changed()
        {
            self.xsection_cut_3d = cut;
            let m = &self.views[pane].map_3d;
            if cut && !(m.enabled && m.representation.smooth_moment().is_some()) {
                self.set_volume_inspect(pane, true);
                self.views[pane].map_3d.measured = !self.section.kept.fill;
            }
            if cut {
                self.sync_xsection_3d(pane);
            }
        }
        if say.moment == Moment::Reflectivity {
            let mut on = self.xs_fusion.on;
            if ui
                .checkbox(&mut on, "Add nearby radars")
                .on_hover_text(
                    "Up to three other radars within 230 km, at volumes within five minutes of \
                     this one, each weighted by its beam's thickness there (research-grade)",
                )
                .changed()
            {
                self.xs_fusion.on = on;
                self.build_xsection(pane, ctx);
            }
        }
        let id = egui::Id::new("xs_ruler_on");
        let mut ruler = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
        if ui
            .checkbox(&mut ruler, "Ruler")
            .on_hover_text("Drag on the panel to measure between two points")
            .changed()
        {
            ui.data_mut(|d| d.insert_temp(id, ruler));
        }
        if let Some(xs) = &self.xsection {
            ui.horizontal(|ui| {
                crate::ui::csv_buttons(ui, "xsection.csv", "The panel, top row first", || {
                    xs.to_csv()
                });
            });
        }
    }

    /// The scans of `w` as columns, oldest first.
    fn history_columns(&mut self, w: &Watch, ctx: &egui::Context) -> Vec<Column> {
        let height = self.section.kept.height;
        let antenna = wxdata::sites::site_by_id(&w.site)
            .map(|s| (f64::from(s.elevation_meters) + wxdata::towers::tower_m(s.id)) / 1000.0);
        let strongest = self.section.kept.strongest;
        let mut out = Vec::with_capacity(w.rows.len());
        for r in &w.rows {
            let base = match height {
                HeightRef::Radar => 0.0,
                HeightRef::Sea => antenna.map_or(0.0, |a| -a),
                HeightRef::Ground => {
                    self.request_ground(r.ll[0], r.ll[1], ctx);
                    match (self.terrain.ground(r.ll[0], r.ll[1]), antenna) {
                        (terrain_cache::Ground::Known { msl_m, .. }, Some(a)) => msl_m / 1000.0 - a,
                        _ => f64::NAN,
                    }
                }
            };
            let record = self.storm_inspector.record(&r.volume);
            let beams = record.and_then(|x| x.column(r.ll)).map(|over| {
                let mut beams: Vec<Beam> = over
                    .iter()
                    .filter(|o| o.moment == self.xsection_moment)
                    .map(|o| Beam {
                        gate: match o.strongest {
                            Some(v) if strongest => Gate::Value(v),
                            None if strongest => Gate::NoEcho,
                            _ => o.beam.gate,
                        },
                        ..o.beam
                    })
                    .collect();
                beams.sort_by(|a, b| a.height_km.total_cmp(&b.height_km));
                beams
            });
            out.push(Column {
                time: r.time,
                ll: r.ll,
                link: r.link,
                beams,
                base: base as f32,
            });
        }
        // One zero for all, or the radar's.
        if out.iter().any(|c| !c.base.is_finite()) {
            out.iter_mut().for_each(|c| c.base = 0.0);
        }
        out
    }

    fn history(&mut self, ui: &mut egui::Ui, t: &ws::Tokens) {
        let ctx = ui.ctx().clone();
        let id = self.storm_inspector.selected;
        let watch = id.and_then(|id| self.settings.watchlist.get(id)).cloned();
        let Some(w) = watch else {
            ui.label("A storm or a place, with a column for each scan of it.");
            if ui.button("Pick on map").clicked() {
                self.open_storm_inspector();
                self.storm_inspector.picking = false;
                self.storm_act(Act::Pick, None, &ctx);
            }
            return;
        };
        let pane = self.inspector_pane(&w.site);
        let shown = pane.and_then(|p| self.shown_time(p));
        let say = Say {
            tz: self.replay_tz(&w.site),
            ..self.say()
        };
        let mut act = None;
        let page = Page {
            t,
            tz: say.tz,
            shown,
            live: !self.replaying()
                && self.views[self.active].timeline.following
                && !self.storm_inspector.away_from_home(),
            progress: self.storm_inspector.progress,
            metric: say.metric,
        };
        let columns = self.history_columns(&w, &ctx);
        if columns.is_empty() {
            ws::note(ui, t, "No scan of it has been read yet");
        } else if let Some((time, ll)) = self.history_panel(ui, t, &columns, &say, shown) {
            act = Some(Act::Goto(time, ll));
        }
        ui.horizontal_wrapped(|ui| {
            for s in &self.settings.watchlist.storms {
                if ui.selectable_label(s.id == w.id, &s.name).clicked() {
                    act = Some(Act::Select(s.id));
                }
            }
            if !page.live && ui.button("Back to live").clicked() {
                act = Some(Act::Live);
            }
        });
        page.reading(ui, &self.storm_inspector, &mut act);
        ui.horizontal_wrapped(|ui| {
            let near = &mut self.section.kept.strongest;
            ui.selectable_value(near, false, "Right over it");
            ui.selectable_value(near, true, "Strongest within 8 km")
                .on_hover_text(
                    "On each tilt, the strongest within 8 km of its centre: a storm leans, so its \
                     core is seldom right over the lowest beam's. CC takes the lowest, where the \
                     echo is 40 dBZ or more",
                );
        });
        page.sections(ui, &w, &mut act);
        self.height_choice(ui, t);
        if let Some(act) = act {
            self.storm_act(act, Some(w.site.clone()), &ctx);
        }
    }

    /// The columns against time. A press or the end of a drag gives the scan to go to.
    fn history_panel(
        &mut self,
        ui: &mut egui::Ui,
        t: &ws::Tokens,
        columns: &[Column],
        say: &Say,
        shown: Option<i64>,
    ) -> Option<(i64, [f64; 2])> {
        let w = ui.available_width().max(200.0);
        let size = egui::vec2(w, (w * 0.45).clamp(140.0, 270.0));
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        let resp = resp.named(
            "Time and height, oldest scan at the left. Left and right arrows change the scan",
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::from_gray(8));
        let top = self.section.kept.top_km;
        let times: Vec<i64> = columns.iter().map(|c| c.time).collect();
        let reach = reaches(&times);
        let from = times[0] as f64 - reach[0].0;
        let last = times.len() - 1;
        let to = times[last] as f64 + reach[last].1;
        let x = |at: f64| rect.left() + ((at - from) / (to - from)) as f32 * rect.width();
        let y = |c: &Column, km: f32| rect.bottom() - (km - c.base) / top * rect.height();
        let table = crate::colormap::effective_table(
            &self.palettes,
            self.xsection_moment,
            self.settings.theme,
        );
        for (i, (c, r)) in columns.iter().zip(&reach).enumerate() {
            let span = x(c.time as f64 - r.0)..=x(c.time as f64 + r.1);
            let area = egui::Rect::from_x_y_ranges(span, rect.y_range()).shrink2([0.5, 0.0].into());
            if i > 0 {
                let before = x(times[i - 1] as f64 + reach[i - 1].1);
                if area.left() - before > 3.0 {
                    let gap = egui::Rect::from_x_y_ranges(before..=area.left(), rect.y_range());
                    hatch(&painter, gap);
                    if gap.width() > 44.0 {
                        plate(
                            &painter,
                            gap.center(),
                            egui::Align2::CENTER_CENTER,
                            "no scan".into(),
                            t.warn,
                        );
                    }
                }
            }
            hatch(&painter, area);
            let word = match (&c.beams, c.link) {
                (_, Link::Missing) => Some(("not\nfound", t.warn)),
                (None, _) => Some(("not\nread", t.text_dim)),
                (Some(b), _) if b.is_empty() => Some(("none", t.warn)),
                _ => None,
            };
            if let Some((word, color)) = word {
                painter.text(
                    area.center(),
                    egui::Align2::CENTER_CENTER,
                    word,
                    egui::FontId::proportional(10.0),
                    color,
                );
            }
            let beams = c.beams.as_deref().unwrap_or_default();
            for (k, b) in beams.iter().enumerate() {
                if c.link == Link::Missing {
                    break;
                }
                // Beams that overlap meet halfway.
                let (mut lo, mut hi) = (b.height_km - b.half_km, b.height_km + b.half_km);
                if let Some(a) = k.checked_sub(1).map(|k| beams[k]) {
                    lo = lo.max((a.height_km + b.height_km) / 2.0);
                }
                if let Some(a) = beams.get(k + 1) {
                    hi = hi.min((a.height_km + b.height_km) / 2.0);
                }
                let cell = egui::Rect::from_x_y_ranges(area.x_range(), y(c, hi)..=y(c, lo));
                let [r, g, b8, _] = match b.gate {
                    Gate::Value(v) => table.sample(v).filter(|c| c[3] > 0),
                    Gate::NoEcho => None,
                    Gate::Folded => Some([120, 70, 150, 255]),
                }
                .unwrap_or(NOTHING.to_array());
                painter.rect_filled(cell, 0.0, egui::Color32::from_rgb(r, g, b8));
                if stale(b, c.time) {
                    painter.rect_stroke(
                        cell.shrink(1.0),
                        0.0,
                        egui::Stroke::new(1.5, t.warn),
                        egui::StrokeKind::Inside,
                    );
                }
            }
            if c.link == Link::Unsure {
                // The track is broken here: what follows may be another storm.
                let bar = [area.left_top(), area.left_bottom()];
                let line = egui::Stroke::new(2.5, t.warn);
                painter.extend(egui::Shape::dashed_line(&bar, line, 6.0, 4.0));
                let at = area.left_top() + egui::vec2(4.0, 3.0);
                plate(&painter, at, egui::Align2::LEFT_TOP, "?".into(), t.warn);
            }
        }
        heights(&painter, rect, f64::from(top), say.metric);
        let grey = egui::Color32::from_gray(215);
        let mut free = rect.left() + 34.0;
        for c in columns {
            let at = x(c.time as f64);
            if at > free + 24.0 && at < rect.right() - 24.0 {
                let clock = chrono::DateTime::from_timestamp(c.time, 0)
                    .map(|d| crate::timefmt::fmt_clock(d, say.tz, false))
                    .unwrap_or_default();
                let foot = egui::pos2(at, rect.bottom() - 2.0);
                plate(&painter, foot, egui::Align2::CENTER_BOTTOM, clock, grey);
                free = at + 34.0;
            }
        }

        let nearest = |at: f64| {
            let off = |i: &usize| (times[*i] as f64 - at).abs();
            (0..times.len()).min_by(|a, b| off(a).total_cmp(&off(b)))
        };
        let mut goto = None;
        let here = shown.and_then(|s| times.iter().position(|t| (t - s).abs() <= 60));
        let over = self.section.over.take();
        let mut at = over
            .and_then(|o| times.iter().position(|t| *t == o))
            .or(here);
        if let Some(p) = resp.interact_pointer_pos() {
            let share = f64::from(((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0));
            at = nearest(from + share * (to - from));
            let up = ((rect.bottom() - p.y) / rect.height()).clamp(0.0, 1.0) * top;
            self.section.at_km = at.map(|i| columns[i].base + up);
            self.section.over = at.map(|i| times[i]).filter(|_| resp.dragged());
            resp.request_focus();
            if resp.clicked() || resp.drag_stopped() {
                goto = at;
                self.section.over = None;
            }
        } else if resp.has_focus() {
            let step = arrows(ui, resp.id);
            if step.x != 0.0 {
                let i = at.unwrap_or(last) as i64 + step.x as i64;
                at = Some(i.clamp(0, last as i64) as usize);
                goto = at;
            }
            if step.y != 0.0 {
                let km = self.section.at_km.unwrap_or(top / 4.0) + step.y * top / 100.0;
                self.section.at_km = Some(km.clamp(-3.0, top + 3.0));
            }
        }
        if let Some(i) = here {
            let span = x(times[i] as f64 - reach[i].0)..=x(times[i] as f64 + reach[i].1);
            painter.rect_stroke(
                egui::Rect::from_x_y_ranges(span, rect.y_range()),
                0.0,
                egui::Stroke::new(2.0, t.accent),
                egui::StrokeKind::Inside,
            );
        }
        let Some(i) = at else {
            ws::note(ui, t, "Press a column to go to its scan");
            return None;
        };
        let c = &columns[i];
        let km = self
            .section
            .at_km
            .or_else(|| Some(c.beams.as_ref()?.first()?.height_km));
        if let Some(km) = km {
            crosshair(&painter, rect, egui::pos2(x(c.time as f64), y(c, km)));
        }
        let scan = chrono::DateTime::from_timestamp(c.time, 0)
            .map(|d| crate::archive_events::stamp(d, say.tz))
            .unwrap_or_default();
        let (value, beam) = match (&c.beams, km) {
            (_, _) if c.link == Link::Missing => (
                "Not found in this scan".into(),
                "Nothing is drawn where the storm was last seen".into(),
            ),
            (Some(beams), Some(km)) => {
                let place = Place {
                    beams: beams.clone(),
                    ..Place::default()
                };
                let (value, mut beam) = say.reading(&place, km, false);
                let old = columns::through(beams, km).is_some_and(|b| stale(b, c.time));
                if old {
                    beam.push_str("\nStale: that beam is from another scan than this column's");
                }
                (value, beam)
            }
            _ => ("Not read yet".into(), String::new()),
        };
        ui.label(ws::text(format!("{scan} \u{b7} {value}"), 14.0, t.text).strong());
        if !beam.is_empty() {
            ws::note(ui, t, beam);
        }
        if let Some(km) = km {
            let antenna = self.section_antenna_km();
            ws::note(ui, t, altitudes(say, f64::from(km), antenna, None));
        }
        if c.link == Link::Unsure {
            let words = "From here on it may be another storm: one was nearly as near, or scans \
                         before it are missing.";
            ui.add(egui::Label::new(ws::text(words, 12.0, t.warn)).wrap());
        }
        goto.map(|i| (times[i], columns[i].ll))
    }
}

/// How far the arrow keys were pressed on a focused panel, kept from moving the focus.
fn arrows(ui: &egui::Ui, id: egui::Id) -> egui::Vec2 {
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        );
    });
    ui.input(|i| {
        let n = |k| i.num_presses(k) as f32;
        egui::vec2(
            n(egui::Key::ArrowRight) - n(egui::Key::ArrowLeft),
            n(egui::Key::ArrowUp) - n(egui::Key::ArrowDown),
        )
    })
}

fn crosshair(painter: &egui::Painter, rect: egui::Rect, at: egui::Pos2) {
    for (w, c) in [(3.0, egui::Color32::from_black_alpha(150)), (1.0, CURSOR)] {
        painter.hline(rect.x_range(), at.y, egui::Stroke::new(w, c));
        painter.vline(at.x, rect.y_range(), egui::Stroke::new(w, c));
    }
    painter.circle_stroke(at, 5.0, egui::Stroke::new(2.0, CURSOR));
}

/// A height above the radar, said from everything it can be measured from.
pub(super) fn altitudes(
    say: &Say,
    km: f64,
    antenna_km: Option<f64>,
    ground_m: Option<f64>,
) -> String {
    let mut words = format!("{} above the radar", say.height(km));
    if let Some(a) = antenna_km {
        words.push_str(&format!(" \u{b7} {} sea level", say.height(km + a)));
        if let Some(g) = ground_m {
            let over = km + a - g / 1000.0;
            words.push_str(&format!(" \u{b7} {} above the ground", say.height(over)));
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beam(height_km: f32, gate: Gate, s: i64) -> Beam {
        Beam {
            elevation_deg: 0.5,
            height_km,
            half_km: 0.4,
            time_ms: Some(s * 1000),
            gate,
            at: GateId {
                row: 142,
                rows: 720,
                gate: 230,
                range_m: 57_625,
            },
        }
    }

    #[test]
    fn a_reading_between_beams_is_never_a_value() {
        let say = Say {
            moment: Moment::Reflectivity,
            factor: 1.0,
            unit: "dBZ",
            metric: true,
            tz: None,
        };
        let place = Place {
            beams: vec![
                beam(1.0, Gate::Value(47.5), 60),
                beam(3.0, Gate::Value(-0.02), 120),
                beam(6.0, Gate::NoEcho, 180),
            ],
            lost: vec![beam(9.0, Gate::NoEcho, 0)],
        };
        let read = |h| say.reading(&place, h, false);
        let (value, detail) = read(1.2);
        assert_eq!(value, "47.5 dBZ");
        assert!(detail.contains("centre 1.0 km, 0.8 km wide"), "{detail}");
        assert!(
            detail.contains("Gate 231, 57.6 km out on the 71.2"),
            "{detail}"
        );
        assert_eq!(read(3.1).0, "0.0 dBZ", "a measured zero is a value");
        assert_eq!(read(6.1).0, "No echo");
        let (value, detail) = read(1.8);
        assert_eq!(value, "Not measured: no beam here");
        assert!(detail.contains("0.8 km lower: 47.5 dBZ"), "{detail}");
        assert!(!detail.contains("estimate"), "{detail}");
        let (value, detail) = say.reading(&place, 2.0, true);
        assert_eq!(value, "Not measured: no beam here", "filled or not");
        assert!(
            detail.contains("Drawn as about 23.7 dBZ: an estimate"),
            "{detail}"
        );
        assert_eq!(read(0.2).0, "Not measured: under the lowest beam");
        assert_eq!(read(7.0).0, "Not measured: over the highest beam");
        assert_eq!(read(9.0).0, "Not measured: missing from the scan");
        assert_eq!(say.reading(&Place::default(), 1.0, true).0, "Not scanned");
    }

    #[test]
    fn a_column_reaches_halfway_and_not_over_missing_scans() {
        let r = reaches(&[0, 300, 600, 3000]);
        assert_eq!(r[1], (150.0, 150.0));
        assert_eq!(r[2], (150.0, HALF_COLUMN_S), "40 minutes without a scan");
        assert_eq!(r[3], (HALF_COLUMN_S, HALF_COLUMN_S));
        assert_eq!(reaches(&[5]), [(HALF_COLUMN_S, HALF_COLUMN_S)]);
        // Left from the scan before; a whole scan later; and its own.
        let b = |s| beam(1.0, Gate::NoEcho, s);
        assert!(stale(&b(700), 1000) && stale(&b(2000), 1000) && !stale(&b(1290), 1000));
    }

    #[test]
    fn scales_have_round_steps() {
        assert_eq!(step(18.0, 5.0), 5.0);
        assert_eq!(step(59.0, 5.0), 20.0);
        assert_eq!(step(6.0, 5.0), 2.0);
    }
}

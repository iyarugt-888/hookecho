//! The Tornado ID history explorer's window: the tornadoes found across the loaded scans, and for
//! the one picked, its numbers, a verdict strip, linked time charts, its path, and every scan.
//!
//! Everything shares one time cursor: hovering a scan in any chart, the strip, the path or the
//! table marks the same scan in all of them, and a click takes the map to that scan. The charts
//! are drawn on the painter, like the app's other sparklines, to keep the web bundle free of a
//! plotting library.

use super::detector_markers::tier_colour;
use crate::tornado_history::{Point, Track};
use chrono::{DateTime, Utc};
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use wxdata::tornado_id::Tier;

/// How many scans the explorer reads, ending at the playhead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Span {
    Last6,
    #[default]
    Last12,
    Last24,
    /// Every frame in the pane's loop.
    Loop,
}

impl Span {
    pub(crate) fn scans(self) -> Option<usize> {
        match self {
            Span::Last6 => Some(6),
            Span::Last12 => Some(12),
            Span::Last24 => Some(24),
            Span::Loop => None,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Span::Last6 => "6 scans",
            Span::Last12 => "12 scans",
            Span::Last24 => "24 scans",
            Span::Loop => "Whole loop",
        }
    }
}

/// A series the charts can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Metric {
    Score,
    Shear,
    Vrot,
    Depth,
    Debris,
    Speed,
}

impl Metric {
    const ALL: [Metric; 6] = [
        Metric::Score,
        Metric::Shear,
        Metric::Vrot,
        Metric::Depth,
        Metric::Debris,
        Metric::Speed,
    ];
    fn label(self) -> &'static str {
        match self {
            Metric::Score => "Evidence score",
            Metric::Shear => "Rotation (az. shear)",
            Metric::Vrot => "Rotational velocity",
            Metric::Depth => "Rotation depth",
            Metric::Debris => "Debris (mean CC)",
            Metric::Speed => "Forward speed",
        }
    }
    fn short(self) -> &'static str {
        match self {
            Metric::Score => "Score",
            Metric::Shear => "Shear",
            Metric::Vrot => "Vrot",
            Metric::Depth => "Depth",
            Metric::Debris => "Debris mean CC",
            Metric::Speed => "Speed",
        }
    }
    /// The value at a point in display units, and how it is written.
    fn value(self, p: &Point, metric_units: bool) -> Option<f32> {
        match self {
            Metric::Score => Some(p.score),
            Metric::Shear => Some(p.max_shear * 1000.0),
            Metric::Vrot => p.vrot_ms.map(|v| if metric_units { v } else { v * KT }),
            Metric::Depth => Some(p.depth_km),
            Metric::Debris => p.mean_cc,
            Metric::Speed => p
                .heading_speed()
                .map(|(_, s)| if metric_units { s * 3.6 } else { s * KT }),
        }
    }
    fn unit(self, metric_units: bool) -> &'static str {
        match self {
            Metric::Score => "",
            Metric::Shear => "×10⁻³ s⁻¹",
            Metric::Vrot => {
                if metric_units {
                    "m/s"
                } else {
                    "kt"
                }
            }
            Metric::Depth => "km",
            Metric::Debris => "CC",
            Metric::Speed => {
                if metric_units {
                    "km/h"
                } else {
                    "kt"
                }
            }
        }
    }
    fn decimals(self) -> usize {
        match self {
            Metric::Score | Metric::Debris => 2,
            Metric::Shear | Metric::Depth => 1,
            Metric::Vrot | Metric::Speed => 0,
        }
    }
    /// Fixed y ranges where the scale means something; `None` fits the data.
    fn range(self) -> Option<(f32, f32)> {
        match self {
            Metric::Score => Some((0.0, 1.0)),
            Metric::Debris => Some((0.5, 1.0)),
            _ => None,
        }
    }
    /// Reference lines drawn across the chart.
    fn guides(self) -> &'static [(f32, &'static str)] {
        match self {
            Metric::Score => &[(wxdata::tornado_id::LIKELY_SCORE, "Likely")],
            Metric::Debris => &[(0.8, "debris below")],
            _ => &[],
        }
    }
}

const KT: f32 = 1.943_844;
const NONE_INK: Color32 = Color32::from_rgb(120, 130, 140);

/// What the window keeps between frames.
pub(crate) struct UiState {
    pub selected: Option<u32>,
    pub span: Span,
    /// The scan hovered anywhere in the window this frame, shared by every chart.
    pub hover: Option<DateTime<Utc>>,
    shown: Vec<Metric>,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            selected: None,
            span: Span::default(),
            hover: None,
            shown: vec![Metric::Score, Metric::Shear, Metric::Vrot, Metric::Depth],
        }
    }
}

/// What the window hands back for the app to do.
pub(crate) enum Action {
    /// Take the pane to this scan.
    Seek(DateTime<Utc>),
    /// Take the pane to this scan and centre the map here.
    Center(DateTime<Utc>, f64, f64),
    SetSpan,
    Reload,
    Copy(String),
}

/// What the window shows.
pub(crate) struct View<'a> {
    pub site: &'a str,
    pub tracks: &'a [Track],
    pub loaded: usize,
    pub wanted: usize,
    pub failed: usize,
    pub busy: bool,
    pub playhead: Option<DateTime<Utc>>,
    pub tz: Option<wxdata::tz::Tz>,
    pub metric_units: bool,
}

fn ink(tier: Option<Tier>) -> Color32 {
    tier.map_or(NONE_INK, tier_colour)
}

/// The tier without "Tornado", for tight spaces.
fn tier_short(tier: Option<Tier>) -> &'static str {
    match tier {
        None => "No verdict",
        Some(Tier::Possible) => "Possible",
        Some(Tier::Likely) => "Likely",
        Some(Tier::Debris) => "Debris",
        Some(Tier::Confirmed) => "Confirmed",
    }
}

fn tier_text(tier: Option<Tier>) -> &'static str {
    tier.map_or("No verdict", |t| t.label())
}

fn duration(a: DateTime<Utc>, b: DateTime<Utc>) -> String {
    let m = (b - a).num_minutes();
    if m >= 60 {
        format!("{} h {} min", m / 60, m % 60)
    } else {
        format!("{m} min")
    }
}

/// Draw the window. Returns `false` when it was closed.
pub(crate) fn show(
    ctx: &egui::Context,
    view: &View<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) -> bool {
    let mut open = true;
    // Last frame's hover is what this frame draws; this frame's is gathered fresh.
    let hover = state.hover.take();
    egui::Window::new(format!("Tornado ID history \u{b7} {}", view.site))
        .id(egui::Id::new("tornado_history"))
        .open(&mut open)
        .default_size([760.0, 720.0])
        .resizable(true)
        .show(ctx, |ui| {
            header(ui, view, state, actions);
            ui.separator();
            if view.tracks.is_empty() {
                ui.add_space(8.0);
                if view.busy || view.loaded < view.wanted {
                    ui.weak("Looking for tornadoes in the scans as they load\u{2026}");
                } else {
                    ui.weak(
                        "No Tornado ID verdict in the loaded scans. Read more of the loop, or \
                         move to a radar near the storm.",
                    );
                }
                return;
            }
            track_chips(ui, view, state);
            let Some(track) = state
                .selected
                .and_then(|id| view.tracks.iter().find(|t| t.id == id))
                .or(view.tracks.first())
            else {
                return;
            };
            // A pick missing for now (its scans being re-read) is kept, to come back to.
            state.selected.get_or_insert(track.id);
            ui.separator();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    detail(ui, view, state, track, hover, actions);
                });
        });
    open
}

fn header(ui: &mut egui::Ui, view: &View<'_>, state: &mut UiState, actions: &mut Vec<Action>) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Read");
        for span in [Span::Last6, Span::Last12, Span::Last24, Span::Loop] {
            if ui
                .selectable_label(state.span == span, span.label())
                .clicked()
                && state.span != span
            {
                state.span = span;
                actions.push(Action::SetSpan);
            }
        }
        ui.label("ending at the playhead");
        if ui
            .small_button("\u{27f3} Re-read")
            .on_hover_text("Forget the read scans and read them again")
            .clicked()
        {
            actions.push(Action::Reload);
        }
    });
    let frac = if view.wanted == 0 {
        1.0
    } else {
        view.loaded as f32 / view.wanted as f32
    };
    ui.horizontal(|ui| {
        if view.busy {
            ui.spinner();
        }
        ui.add(
            egui::ProgressBar::new(frac)
                .desired_width(260.0)
                .text(format!("{} of {} scans read", view.loaded, view.wanted)),
        );
        let n = view.tracks.len();
        ui.label(format!(
            "{n} tornado{} identified",
            if n == 1 { "" } else { "es" }
        ));
        if view.failed > 0 {
            ui.weak(format!("{} could not be loaded", view.failed));
        }
    });
}

fn track_chips(ui: &mut egui::Ui, view: &View<'_>, state: &mut UiState) {
    ui.horizontal_wrapped(|ui| {
        for t in view.tracks {
            let s = t.stats();
            let selected = state.selected == Some(t.id);
            let mut text = egui::text::LayoutJob::default();
            let font = egui::FontId::proportional(13.0);
            let plain = egui::TextFormat::simple(
                font.clone(),
                if selected {
                    ui.visuals().strong_text_color()
                } else {
                    ui.visuals().text_color()
                },
            );
            text.append(
                "\u{25cf} ",
                0.0,
                egui::TextFormat::simple(font, ink(s.peak_tier)),
            );
            text.append(
                &format!(
                    "#{}  {}  \u{b7}  {}  \u{b7}  {} scan{}",
                    t.id,
                    tier_short(s.peak_tier),
                    duration(s.first, s.last),
                    s.scans,
                    if s.scans == 1 { "" } else { "s" }
                ),
                0.0,
                plain,
            );
            let r = ui
                .add(
                    egui::Button::new(text)
                        .selected(selected)
                        .stroke(Stroke::new(1.5, ink(s.peak_tier))),
                )
                .on_hover_text(format!(
                    "Tornado #{}: first seen {}, last seen {}, peak score {:.2}",
                    t.id,
                    crate::timefmt::fmt_clock(s.first, view.tz, false),
                    crate::timefmt::fmt_clock(s.last, view.tz, false),
                    s.peak_score
                ));
            if r.clicked() {
                state.selected = Some(t.id);
            }
        }
    });
}

fn detail(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut UiState,
    track: &Track,
    hover: Option<DateTime<Utc>>,
    actions: &mut Vec<Action>,
) {
    let s = track.stats();
    let tz = view.tz;
    ui.horizontal(|ui| {
        ui.heading(
            egui::RichText::new(format!("Tornado #{}", track.id))
                .color(ink(s.peak_tier))
                .strong(),
        );
        ui.label(tier_text(s.peak_tier));
        if track.sense == wxdata::rotation::Sense::Anticyclonic {
            ui.weak("(anticyclonic)");
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Copy CSV").clicked() {
                actions.push(Action::Copy(track.csv()));
            }
            if let Some(p) = track.points.last() {
                if ui
                    .button("Latest on map")
                    .on_hover_text("Go to its newest scan and centre the map on it")
                    .clicked()
                {
                    actions.push(Action::Center(p.time, p.lon, p.lat));
                }
            }
            if let Some(p) = track.at(s.peak_score_at) {
                if ui.button("Go to peak").clicked() {
                    actions.push(Action::Center(p.time, p.lon, p.lat));
                }
            }
        });
    });

    // The numbers.
    let clock = |t: DateTime<Utc>| crate::timefmt::fmt_clock(t, tz, false);
    let speed = |ms: f32| {
        if view.metric_units {
            format!("{:.0} km/h", ms * 3.6)
        } else {
            format!("{:.0} kt", ms * KT)
        }
    };
    let mut cards: Vec<(&str, String)> = vec![
        ("First seen", clock(s.first)),
        ("Last seen", clock(s.last)),
        ("Followed for", duration(s.first, s.last)),
        (
            "Scans with a verdict",
            format!("{} of {}", s.verdict_scans, s.scans),
        ),
        ("Peak verdict", tier_text(s.peak_tier).into()),
        (
            "Peak score",
            format!("{:.2} at {}", s.peak_score, clock(s.peak_score_at)),
        ),
        (
            "Peak rotation",
            format!(
                "{:.1} \u{d7}10\u{207b}\u{b3} s\u{207b}\u{b9}",
                s.peak_shear * 1000.0
            ),
        ),
        ("Peak Vrot", s.peak_vrot_ms.map_or("\u{2014}".into(), speed)),
        ("Deepest rotation", format!("{:.1} km", s.max_depth_km)),
        (
            "Path length",
            crate::geo::fmt_distance(s.path_km, view.metric_units, 1),
        ),
        (
            "Mean motion",
            s.mean_motion.map_or("\u{2014}".into(), |(h, v)| {
                format!("toward {} at {}", crate::geo::compass(h), speed(v))
            }),
        ),
        (
            "Debris",
            if s.debris_scans == 0 {
                "none found".into()
            } else {
                format!(
                    "{} scans, lowest CC {:.2}",
                    s.debris_scans,
                    s.min_cc.unwrap_or(1.0)
                )
            },
        ),
    ];
    if let (Some(a), Some(b)) = (s.first_verdict, s.last_verdict) {
        cards.insert(
            3,
            ("Verdicts", format!("{} \u{2013} {}", clock(a), clock(b))),
        );
    }
    egui::Grid::new(("tornado_stats", track.id))
        .num_columns(4)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            for (i, (label, value)) in cards.iter().enumerate() {
                egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(4)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_min_width(150.0);
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(*label).small().weak());
                            ui.label(egui::RichText::new(value).strong());
                        });
                    });
                if i % 4 == 3 {
                    ui.end_row();
                }
            }
        });

    // Every chart shares this time axis: the track's scans, padded half a scan each side.
    let t0 = track
        .points
        .first()
        .map(|p| p.time)
        .unwrap_or_else(Utc::now);
    let t1 = track.points.last().map(|p| p.time).unwrap_or(t0);
    let pad = ((t1 - t0).num_seconds() / (2 * track.points.len().max(2) as i64)).max(60);
    let axis = (
        t0 - chrono::Duration::seconds(pad),
        t1 + chrono::Duration::seconds(pad),
    );
    let mut hovered = None;
    let mut clicked = None;

    ui.add_space(8.0);
    ui.label(
        egui::RichText::new("VERDICT IN EACH SCAN")
            .small()
            .strong()
            .weak(),
    );
    tier_strip(
        ui,
        track,
        axis,
        hover,
        view.playhead,
        &mut hovered,
        &mut clicked,
    );

    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("CHARTS").small().strong().weak());
        for m in Metric::ALL {
            let on = state.shown.contains(&m);
            if ui.selectable_label(on, m.short()).clicked() {
                if on {
                    state.shown.retain(|x| *x != m);
                } else {
                    state.shown.push(m);
                    state
                        .shown
                        .sort_by_key(|x| Metric::ALL.iter().position(|y| y == x));
                }
            }
        }
    });
    for m in state.shown.clone() {
        chart(ui, track, m, view, axis, hover, &mut hovered, &mut clicked);
    }

    ui.add_space(8.0);
    ui.label(egui::RichText::new("PATH").small().strong().weak());
    path_plot(ui, track, view, hover, &mut hovered, &mut clicked);

    ui.add_space(8.0);
    egui::CollapsingHeader::new(format!("Every scan ({})", track.points.len()))
        .id_salt(("tornado_scans", track.id))
        .default_open(false)
        .show(ui, |ui| {
            scan_table(ui, track, view, hover, &mut hovered, &mut clicked)
        });

    state.hover = hovered;
    if let Some(t) = clicked {
        actions.push(Action::Seek(t));
    }
}

/// The x position of `t` on `axis` across `rect`.
fn x_of(t: DateTime<Utc>, axis: (DateTime<Utc>, DateTime<Utc>), rect: Rect) -> f32 {
    let span = (axis.1 - axis.0).num_seconds().max(1) as f32;
    rect.left() + rect.width() * (t - axis.0).num_seconds() as f32 / span
}

/// The point whose time is nearest the pointer's x, within `reach` px.
fn nearest_in_x(
    track: &Track,
    axis: (DateTime<Utc>, DateTime<Utc>),
    rect: Rect,
    x: f32,
    reach: f32,
) -> Option<&Point> {
    track
        .points
        .iter()
        .map(|p| (p, (x_of(p.time, axis, rect) - x).abs()))
        .filter(|(_, d)| *d <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(p, _)| p)
}

/// Mark the hovered scan and the playhead on a time-axis plot.
fn cursors(
    painter: &egui::Painter,
    rect: Rect,
    axis: (DateTime<Utc>, DateTime<Utc>),
    hover: Option<DateTime<Utc>>,
    playhead: Option<DateTime<Utc>>,
    visuals: &egui::Visuals,
) {
    if let Some(t) = playhead.filter(|t| *t >= axis.0 && *t <= axis.1) {
        let x = x_of(t, axis, rect);
        painter.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.5, visuals.selection.stroke.color),
        );
    }
    if let Some(t) = hover {
        let x = x_of(t, axis, rect);
        painter.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0, visuals.strong_text_color().gamma_multiply(0.6)),
        );
    }
}

/// A box of text beside `at`, kept inside `bounds`.
fn tooltip(
    painter: &egui::Painter,
    bounds: Rect,
    at: Pos2,
    lines: &[String],
    visuals: &egui::Visuals,
) {
    let font = egui::FontId::proportional(11.5);
    let galleys: Vec<_> = lines
        .iter()
        .map(|l| painter.layout_no_wrap(l.clone(), font.clone(), visuals.strong_text_color()))
        .collect();
    let w = galleys.iter().map(|g| g.size().x).fold(0.0, f32::max) + 12.0;
    let h = galleys.iter().map(|g| g.size().y).sum::<f32>() + 8.0;
    let mut min = at + Vec2::new(12.0, -h - 6.0);
    if min.x + w > bounds.right() {
        min.x = at.x - w - 12.0;
    }
    min.y = min.y.clamp(bounds.top() - h, bounds.bottom());
    let r = Rect::from_min_size(min, Vec2::new(w, h));
    let painter = painter.clone().with_layer_id(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("tornado_history_tip"),
    ));
    painter.rect_filled(r, 4.0, visuals.extreme_bg_color);
    painter.rect_stroke(r, 4.0, visuals.window_stroke, egui::StrokeKind::Inside);
    let mut y = r.top() + 4.0;
    for g in galleys {
        let gh = g.size().y;
        painter.galley(Pos2::new(r.left() + 6.0, y), g, visuals.strong_text_color());
        y += gh;
    }
}

fn point_lines(p: &Point, view: &View<'_>) -> Vec<String> {
    let mut lines = vec![
        format!(
            "{}  \u{b7}  {}",
            crate::timefmt::fmt_clock(p.time, view.tz, true),
            tier_text(p.tier)
        ),
        format!(
            "score {:.2}  \u{b7}  shear {:.1}\u{d7}10\u{207b}\u{b3}  \u{b7}  depth {:.1} km",
            p.score,
            p.max_shear * 1000.0,
            p.depth_km
        ),
    ];
    if let Some(v) = p.vrot_ms {
        lines.push(if view.metric_units {
            format!("Vrot {v:.0} m/s")
        } else {
            format!("Vrot {:.0} kt", v * KT)
        });
    }
    if let (Some(mean), Some(min)) = (p.mean_cc, p.min_cc) {
        lines.push(format!(
            "debris: {} signature(s), CC mean {mean:.2}, lowest {min:.2}",
            p.debris
        ));
    }
    lines.push("click to go to this scan".into());
    lines
}

#[allow(clippy::too_many_arguments)]
fn tier_strip(
    ui: &mut egui::Ui,
    track: &Track,
    axis: (DateTime<Utc>, DateTime<Utc>),
    hover: Option<DateTime<Utc>>,
    playhead: Option<DateTime<Utc>>,
    hovered: &mut Option<DateTime<Utc>>,
    clicked: &mut Option<DateTime<Utc>>,
) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::click());
    let painter = ui.painter_at(rect.expand(2.0));
    let v = ui.visuals().clone();
    painter.rect_filled(rect, 3.0, v.extreme_bg_color);
    let pts = &track.points;
    for (i, p) in pts.iter().enumerate() {
        // Each scan's block runs halfway to its neighbours.
        let x = x_of(p.time, axis, rect);
        let left = if i == 0 {
            x - 6.0
        } else {
            (x + x_of(pts[i - 1].time, axis, rect)) / 2.0
        };
        let right = if i + 1 == pts.len() {
            x + 6.0
        } else {
            (x + x_of(pts[i + 1].time, axis, rect)) / 2.0
        };
        let block = Rect::from_x_y_ranges(left + 0.5..=right - 0.5, rect.y_range());
        painter.rect_filled(
            block,
            2.0,
            ink(p.tier).gamma_multiply(if p.tier.is_some() { 1.0 } else { 0.4 }),
        );
        if let Some(t) = p.tier {
            painter.text(
                block.center(),
                egui::Align2::CENTER_CENTER,
                t.glyph(),
                egui::FontId::monospace(11.0),
                Color32::BLACK,
            );
        }
    }
    cursors(&painter, rect, axis, hover, playhead, &v);
    if let Some(pos) = resp.hover_pos() {
        if let Some(p) = nearest_in_x(track, axis, rect, pos.x, 40.0) {
            *hovered = Some(p.time);
            if resp.clicked() {
                *clicked = Some(p.time);
            }
        }
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Verdict in each scan")
    });
}

#[allow(clippy::too_many_arguments)]
fn chart(
    ui: &mut egui::Ui,
    track: &Track,
    metric: Metric,
    view: &View<'_>,
    axis: (DateTime<Utc>, DateTime<Utc>),
    hover: Option<DateTime<Utc>>,
    hovered: &mut Option<DateTime<Utc>>,
    clicked: &mut Option<DateTime<Utc>>,
) {
    let v = ui.visuals().clone();
    let unit = metric.unit(view.metric_units);
    let values: Vec<(&Point, Option<f32>)> = track
        .points
        .iter()
        .map(|p| (p, metric.value(p, view.metric_units)))
        .collect();
    let known: Vec<f32> = values.iter().filter_map(|(_, v)| *v).collect();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(metric.label()).strong());
        if !unit.is_empty() {
            ui.weak(unit);
        }
        if let (Some(lo), Some(hi)) = (
            known.iter().copied().reduce(f32::min),
            known.iter().copied().reduce(f32::max),
        ) {
            ui.weak(format!(
                "range {lo:.d$} \u{2013} {hi:.d$}",
                d = metric.decimals()
            ));
        }
    });
    let (outer, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 110.0), Sense::click());
    let painter = ui.painter_at(outer);
    painter.rect_filled(outer, 4.0, v.extreme_bg_color);
    if known.is_empty() {
        painter.text(
            outer.center(),
            egui::Align2::CENTER_CENTER,
            match metric {
                Metric::Debris => "No debris signature beside it in these scans",
                Metric::Vrot => "No Vrot: no scan made a verdict with a couplet",
                _ => "No values",
            },
            egui::FontId::proportional(12.0),
            v.weak_text_color(),
        );
        return;
    }
    // Plot area, leaving room for the y labels on the left and the times underneath.
    let rect = Rect::from_min_max(
        outer.left_top() + Vec2::new(42.0, 8.0),
        outer.right_bottom() - Vec2::new(10.0, 18.0),
    );
    let (mut lo, mut hi) = metric.range().unwrap_or_else(|| {
        let lo = known.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = known.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let pad = ((hi - lo) * 0.15).max(hi.abs() * 0.05).max(0.01);
        ((lo - pad).max(0.0), hi + pad)
    });
    // A fixed range still stretches to fit an outlier.
    lo = lo.min(known.iter().copied().fold(lo, f32::min));
    hi = hi.max(known.iter().copied().fold(hi, f32::max));
    let y_of = |val: f32| rect.bottom() - rect.height() * (val - lo) / (hi - lo).max(1e-6);
    let grid = Stroke::new(
        1.0,
        v.widgets.noninteractive.bg_stroke.color.gamma_multiply(0.6),
    );
    let small = egui::FontId::proportional(10.0);
    for k in 0..=3 {
        let val = lo + (hi - lo) * k as f32 / 3.0;
        let y = y_of(val);
        painter.line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
            grid,
        );
        painter.text(
            Pos2::new(rect.left() - 4.0, y),
            egui::Align2::RIGHT_CENTER,
            format!("{val:.d$}", d = metric.decimals()),
            small.clone(),
            v.weak_text_color(),
        );
    }
    for (val, label) in metric.guides() {
        if *val > lo && *val < hi {
            let y = y_of(*val);
            painter.add(egui::Shape::dashed_line(
                &[Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                Stroke::new(1.0, tier_colour(Tier::Likely).gamma_multiply(0.7)),
                5.0,
                4.0,
            ));
            painter.text(
                Pos2::new(rect.right() - 2.0, y - 2.0),
                egui::Align2::RIGHT_BOTTOM,
                *label,
                small.clone(),
                v.weak_text_color(),
            );
        }
    }
    // Time ticks: the first, last and a couple between.
    let n = track.points.len();
    let ticks: Vec<usize> = if n <= 4 {
        (0..n).collect()
    } else {
        vec![0, n / 3, 2 * n / 3, n - 1]
    };
    for i in ticks {
        let p = &track.points[i];
        painter.text(
            Pos2::new(x_of(p.time, axis, rect), outer.bottom() - 2.0),
            egui::Align2::CENTER_BOTTOM,
            crate::timefmt::fmt_clock(p.time, view.tz, false),
            small.clone(),
            v.weak_text_color(),
        );
    }
    // The line, broken where a scan has no value, and a dot per scan in its verdict's colour.
    let line = Stroke::new(2.0, v.strong_text_color().gamma_multiply(0.55));
    let mut run: Vec<Pos2> = Vec::new();
    for (p, val) in &values {
        match val {
            Some(val) => run.push(Pos2::new(x_of(p.time, axis, rect), y_of(*val))),
            None => {
                if run.len() > 1 {
                    painter.add(egui::Shape::line(std::mem::take(&mut run), line));
                }
                run.clear();
            }
        }
    }
    if run.len() > 1 {
        painter.add(egui::Shape::line(run, line));
    }
    cursors(&painter, rect, axis, hover, view.playhead, &v);
    for (p, val) in &values {
        if let Some(val) = val {
            let at = Pos2::new(x_of(p.time, axis, rect), y_of(*val));
            let r = if hover == Some(p.time) { 5.5 } else { 3.5 };
            painter.circle_filled(at, r, ink(p.tier));
            if view.playhead == Some(p.time) {
                painter.circle_stroke(at, r + 2.5, Stroke::new(1.5, v.selection.stroke.color));
            }
        }
    }
    if let Some(pos) = resp.hover_pos() {
        if let Some(p) = nearest_in_x(track, axis, rect, pos.x, 40.0) {
            *hovered = Some(p.time);
            if resp.clicked() {
                *clicked = Some(p.time);
            }
            let val = metric.value(p, view.metric_units);
            let at = Pos2::new(x_of(p.time, axis, rect), val.map_or(rect.center().y, y_of));
            let mut lines = point_lines(p, view);
            lines.insert(
                1,
                match val {
                    Some(x) => format!("{}: {x:.d$} {unit}", metric.short(), d = metric.decimals()),
                    None => format!("{}: \u{2014}", metric.short()),
                },
            );
            tooltip(&painter, outer, at, &lines, &v);
        }
    }
    let label = format!("{} chart, {} scans", metric.label(), track.points.len());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, &label));
}

/// The track drawn in kilometres east and north of its first position, north up, equal scale.
fn path_plot(
    ui: &mut egui::Ui,
    track: &Track,
    view: &View<'_>,
    hover: Option<DateTime<Utc>>,
    hovered: &mut Option<DateTime<Utc>>,
    clicked: &mut Option<DateTime<Utc>>,
) {
    let v = ui.visuals().clone();
    let (outer, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 200.0), Sense::click());
    let painter = ui.painter_at(outer);
    painter.rect_filled(outer, 4.0, v.extreme_bg_color);
    let Some(first) = track.points.first() else {
        return;
    };
    let kx = 111.32 * first.lat.to_radians().cos();
    let km: Vec<(f64, f64)> = track
        .points
        .iter()
        .map(|p| ((p.lon - first.lon) * kx, (p.lat - first.lat) * 111.32))
        .collect();
    let (mut x0, mut x1, mut y0, mut y1) = km.iter().fold(
        (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ),
        |(a, b, c, d), (x, y)| (a.min(*x), b.max(*x), c.min(*y), d.max(*y)),
    );
    // Equal scale both ways, fitted to whichever extent fills the box first, and at least 4 km
    // across, so a near-stationary tornado is not blown up into noise.
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let rect = outer.shrink(16.0);
    let aspect = (rect.width() / rect.height()) as f64;
    let hx = ((x1 - x0) / 2.0).max((y1 - y0) / 2.0 * aspect).max(2.0) * 1.15;
    let hy = hx / aspect;
    (x0, x1, y0, y1) = (cx - hx, cx + hx, cy - hy, cy + hy);
    let to_screen = |(x, y): (f64, f64)| {
        Pos2::new(
            rect.left() + rect.width() * ((x - x0) / (x1 - x0)) as f32,
            rect.bottom() - rect.height() * ((y - y0) / (y1 - y0)) as f32,
        )
    };
    // A scale bar, a round length in the units distances are read in, and a north arrow.
    let unit_km = if view.metric_units {
        1.0
    } else {
        crate::geo::KM_PER_MILE
    };
    let bar = [0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0]
        .into_iter()
        .find(|b| b * unit_km >= (x1 - x0) / 8.0)
        .unwrap_or(50.0);
    let bar_px = rect.width() * (bar * unit_km / (x1 - x0)) as f32;
    let base = Pos2::new(outer.left() + 10.0, outer.bottom() - 10.0);
    painter.line_segment(
        [base, base + Vec2::new(bar_px, 0.0)],
        Stroke::new(2.0, v.weak_text_color()),
    );
    painter.text(
        base + Vec2::new(bar_px + 4.0, 0.0),
        egui::Align2::LEFT_CENTER,
        format!("{bar} {}", if view.metric_units { "km" } else { "mi" }),
        egui::FontId::proportional(10.0),
        v.weak_text_color(),
    );
    painter.text(
        Pos2::new(outer.right() - 10.0, outer.top() + 6.0),
        egui::Align2::RIGHT_TOP,
        "N \u{2191}",
        egui::FontId::proportional(11.0),
        v.weak_text_color(),
    );
    let pts: Vec<Pos2> = km.iter().copied().map(to_screen).collect();
    for (i, w) in pts.windows(2).enumerate() {
        let tier = track.points[i + 1].tier;
        painter.line_segment(
            [w[0], w[1]],
            Stroke::new(if tier.is_some() { 3.0 } else { 1.5 }, ink(tier)),
        );
    }
    // Which way it went: an arrowhead on the last leg.
    if let [.., a, b] = pts.as_slice() {
        let d = (*b - *a).normalized();
        if d.is_finite() && d != Vec2::ZERO {
            let n = Vec2::new(-d.y, d.x);
            let tip = *b + d * 9.0;
            painter.add(egui::Shape::convex_polygon(
                vec![tip, *b + n * 5.0, *b - n * 5.0],
                v.strong_text_color(),
                Stroke::NONE,
            ));
        }
    }
    for (p, at) in track.points.iter().zip(&pts) {
        let r = if hover == Some(p.time) { 6.0 } else { 4.0 };
        painter.circle_filled(*at, r, ink(p.tier));
        if view.playhead == Some(p.time) {
            painter.circle_stroke(*at, r + 3.0, Stroke::new(1.5, v.selection.stroke.color));
        }
    }
    if let (Some(a), Some(b)) = (track.points.first(), track.points.last()) {
        for (p, at, align) in [
            (a, pts[0], egui::Align2::RIGHT_BOTTOM),
            (b, pts[pts.len() - 1], egui::Align2::LEFT_TOP),
        ] {
            painter.text(
                at + if align == egui::Align2::LEFT_TOP {
                    Vec2::new(8.0, 6.0)
                } else {
                    Vec2::new(-8.0, -6.0)
                },
                align,
                crate::timefmt::fmt_clock(p.time, view.tz, false),
                egui::FontId::proportional(10.5),
                v.text_color(),
            );
        }
    }
    if let Some(pos) = resp.hover_pos() {
        let near = track
            .points
            .iter()
            .zip(&pts)
            .map(|(p, at)| (p, *at, at.distance(pos)))
            .filter(|(_, _, d)| *d <= 18.0)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((p, at, _)) = near {
            *hovered = Some(p.time);
            if resp.clicked() {
                *clicked = Some(p.time);
            }
            tooltip(&painter, outer, at, &point_lines(p, view), &v);
        }
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Tornado path"));
}

fn scan_table(
    ui: &mut egui::Ui,
    track: &Track,
    view: &View<'_>,
    hover: Option<DateTime<Utc>>,
    hovered: &mut Option<DateTime<Utc>>,
    clicked: &mut Option<DateTime<Utc>>,
) {
    let speed_unit = if view.metric_units { "m/s" } else { "kt" };
    egui::Grid::new(("tornado_scan_table", track.id))
        .striped(true)
        .num_columns(8)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            for h in [
                "Scan",
                "Verdict",
                "Score",
                "Shear ×10⁻³",
                &format!("Vrot {speed_unit}"),
                "Depth km",
                "Tilts",
                "Debris CC",
            ] {
                ui.label(egui::RichText::new(h).small().strong());
            }
            ui.end_row();
            for p in &track.points {
                let here = view.playhead == Some(p.time);
                let time = egui::RichText::new(crate::timefmt::fmt_clock(p.time, view.tz, true))
                    .monospace();
                let r = ui.add(
                    egui::Button::new(if here { time.strong() } else { time })
                        .frame(hover == Some(p.time) || here)
                        .small(),
                );
                if r.hovered() {
                    *hovered = Some(p.time);
                }
                if r.clicked() {
                    *clicked = Some(p.time);
                }
                ui.colored_label(ink(p.tier), tier_short(p.tier));
                ui.monospace(format!("{:.2}", p.score));
                ui.monospace(format!("{:.1}", p.max_shear * 1000.0));
                ui.monospace(p.vrot_ms.map_or("\u{2014}".into(), |v| {
                    format!("{:.0}", if view.metric_units { v } else { v * KT })
                }));
                ui.monospace(format!("{:.1}", p.depth_km));
                ui.monospace(format!(
                    "{}{}",
                    p.tilts,
                    if p.rooted { "" } else { " (aloft)" }
                ));
                ui.monospace(p.mean_cc.map_or("\u{2014}".into(), |c| format!("{c:.2}")));
                ui.end_row();
            }
        });
}

#[cfg(test)]
mod review {
    use super::*;

    /// The window and its whole detail section on the real Moore scans (`HOOKECHO_MOORE_DIR`),
    /// rendered for visual review into `target/ui-review`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "gpu + archived KTLX volumes: writes the Tornado ID history window for review"]
    fn gpu_tornado_history_window() {
        use crate::tornado_history::{build, moore_evidence, StableIds};
        let read = moore_evidence();
        let refs: Vec<_> = read.iter().collect();
        let tracks = StableIds::default().assign(build(
            &refs,
            |_, _, _| wxdata::confirm::Confirmation::default(),
            None,
        ));
        let playhead = "2013-05-20T20:16:43Z".parse().ok();
        let view = View {
            site: "KTLX",
            tracks: &tracks,
            loaded: read.len(),
            wanted: read.len(),
            failed: 0,
            busy: false,
            playhead,
            tz: None,
            metric_units: false,
        };
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-review");
        std::fs::create_dir_all(&root).unwrap();
        let gpu = crate::headless::ui::Snapshot::new().expect("GPU adapter for UI review");
        let mut state = UiState::default();
        gpu.save(&root.join("tornado-history-window.png"), 820, 820, |ui| {
            let mut actions = Vec::new();
            show(ui.ctx(), &view, &mut state, &mut actions);
        })
        .unwrap();
        let mut state = UiState {
            shown: Metric::ALL.to_vec(),
            ..Default::default()
        };
        let track = tracks.first().unwrap();
        state.selected = Some(track.id);
        let hover = "2013-05-20T20:08:11Z".parse().ok();
        gpu.save(&root.join("tornado-history-detail.png"), 780, 1900, |ui| {
            let mut actions = Vec::new();
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.set_width(760.0);
                detail(ui, &view, &mut state, track, hover, &mut actions);
            });
        })
        .unwrap();
    }
}

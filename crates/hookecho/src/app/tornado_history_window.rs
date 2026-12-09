//! The Tornado ID history explorer's window: the tornadoes found across the loaded scans, and for
//! the one picked, its numbers, a verdict strip, linked time charts, its path, and every scan.
//!
//! Everything shares one time cursor: hovering a scan in any chart, the strip, the path or the
//! table marks the same scan in all of them, and a click takes the map to that scan. The charts
//! are drawn on the painter, like the app's other sparklines, to keep the web bundle free of a
//! plotting library.

pub(super) use super::detector_markers::tier_colour;
use crate::tornado_history::{Point, Track};
use chrono::{DateTime, Utc};
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use wxdata::tornado_id::Tier;

/// A loop longer than this many scans is a big read ("Whole loop" says so on hover).
const BIG_LOOP: usize = 60;

/// How many scans the explorer reads, ending at the playhead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Span {
    Last6,
    #[default]
    Last12,
    Last24,
    /// A count the user chose.
    Custom(usize),
    /// Every frame in the pane's loop.
    Loop,
}

/// The custom span's first count, and its bounds.
const CUSTOM_FIRST: usize = 36;
const CUSTOM_MIN: usize = 2;

impl Span {
    pub(crate) fn scans(self) -> Option<usize> {
        match self {
            Span::Last6 => Some(6),
            Span::Last12 => Some(12),
            Span::Last24 => Some(24),
            Span::Custom(n) => Some(n.max(CUSTOM_MIN)),
            Span::Loop => None,
        }
    }
    pub(crate) fn label(self) -> String {
        match self {
            Span::Last6 => "6 scans".into(),
            Span::Last12 => "12 scans".into(),
            Span::Last24 => "24 scans".into(),
            Span::Custom(n) => format!("{n} scans"),
            Span::Loop => "Whole loop".into(),
        }
    }
    fn is_custom(self) -> bool {
        matches!(self, Span::Custom(_))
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
    Width,
}

impl Metric {
    const ALL: [Metric; 7] = [
        Metric::Score,
        Metric::Shear,
        Metric::Vrot,
        Metric::Depth,
        Metric::Debris,
        Metric::Speed,
        Metric::Width,
    ];
    fn label(self) -> &'static str {
        match self {
            Metric::Score => "Evidence score",
            Metric::Shear => "Rotation (az. shear)",
            Metric::Vrot => "Rotational velocity",
            Metric::Depth => "Rotation depth",
            Metric::Debris => "Debris (mean CC)",
            Metric::Speed => "Forward speed",
            Metric::Width => "Width (radar estimate)",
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
            Metric::Width => "Width (est.)",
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
            Metric::Width => p.width.map(|w| {
                let m = w.mid_m();
                if metric_units {
                    m
                } else {
                    m * 1.093_613
                }
            }),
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
            Metric::Width => {
                if metric_units {
                    "m (est.)"
                } else {
                    "yd (est.)"
                }
            }
        }
    }
    fn decimals(self) -> usize {
        match self {
            Metric::Score | Metric::Debris => 2,
            Metric::Shear | Metric::Depth => 1,
            Metric::Vrot | Metric::Speed | Metric::Width => 0,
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
    /// Whether a rise means the tornado is getting stronger (`Some(true)`), weaker
    /// (`Some(false)`: CC falls as debris is lofted), or neither (its speed).
    fn rising_is_stronger(self) -> Option<bool> {
        match self {
            Metric::Score | Metric::Shear | Metric::Vrot | Metric::Depth => Some(true),
            Metric::Debris => Some(false),
            Metric::Speed | Metric::Width => None,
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

pub(super) const KT: f32 = 1.943_844;
const NONE_INK: Color32 = Color32::from_rgb(120, 130, 140);

/// What the window keeps between frames.
pub(crate) struct UiState {
    pub selected: Option<u32>,
    pub span: Span,
    /// The custom span's count, kept while another span is picked.
    pub custom_scans: usize,
    /// The scan hovered anywhere in the window this frame, shared by every chart.
    pub hover: Option<DateTime<Utc>>,
    shown: Vec<Metric>,
    /// The projected path's lead time (minutes), and whether the map shows it.
    pub horizon: u32,
    pub project_on_map: bool,
    /// The time span the charts are zoomed to, and where a drag to zoom started.
    pub(super) zoom: Option<(DateTime<Utc>, DateTime<Utc>)>,
    pub(super) drag_from: Option<DateTime<Utc>>,
    /// Draw the other tornadoes on the charts too, and each series' recent trend.
    compare: bool,
    trends: bool,
    /// The relationship plot's axes.
    scatter: (Metric, Metric),
    /// Playing the tornado's scans on the map: which tornado, the next scan, and when the last
    /// step was (seconds of egui time).
    play: Option<(u32, usize, f64)>,
    sort: (Column, bool),
    /// On a phone's sheet the scan table has room for one measure beyond the score: this one.
    measure: Column,
    /// A scan picked in the table to go to and centre on.
    pending_center: Option<(DateTime<Utc>, f64, f64)>,
    pub(super) path: super::tornado_history_projection::PathView,
    /// Which part of the picked tornado is shown.
    tab: DetailTab,
}

#[cfg(test)]
impl UiState {
    /// Show the picked tornado's projected path, or its charts, for review images.
    pub(crate) fn review_tab(&mut self, path: bool) {
        self.tab = if path {
            DetailTab::Path
        } else {
            DetailTab::Charts
        };
    }
}

/// The picked tornado's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DetailTab {
    #[default]
    Overview,
    Events,
    Path,
    Charts,
    Scans,
}

impl DetailTab {
    const ALL: [DetailTab; 5] = [
        DetailTab::Overview,
        DetailTab::Events,
        DetailTab::Path,
        DetailTab::Charts,
        DetailTab::Scans,
    ];

    fn label(self) -> &'static str {
        match self {
            DetailTab::Overview => "Overview",
            DetailTab::Events => "Events",
            DetailTab::Path => "Projected path",
            DetailTab::Charts => "Charts",
            DetailTab::Scans => "Every scan",
        }
    }
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            selected: None,
            span: Span::default(),
            custom_scans: CUSTOM_FIRST,
            hover: None,
            shown: vec![Metric::Score, Metric::Shear, Metric::Vrot, Metric::Depth],
            horizon: 30,
            project_on_map: true,
            zoom: None,
            drag_from: None,
            compare: false,
            trends: true,
            scatter: (Metric::Shear, Metric::Vrot),
            play: None,
            sort: (Column::Time, false),
            measure: Column::Vrot,
            pending_center: None,
            path: Default::default(),
            tab: DetailTab::default(),
        }
    }
}

/// A column the scan table can be sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Time,
    Verdict,
    Score,
    Shear,
    Vrot,
    Depth,
    Tilts,
    Cc,
}

/// What the window hands back for the app to do.
pub(crate) enum Action {
    /// Take the pane to this scan.
    Seek(DateTime<Utc>),
    /// Take the pane to this scan and centre the map here.
    Center(DateTime<Utc>, f64, f64),
    /// Centre the map here, leaving the scan as it is.
    Pan(f64, f64),
    SetSpan,
    Reload,
    Copy(String),
    /// Save a file: its default name, extension and contents.
    Save(String, &'static str, String),
    /// Share a text summary through the platform's share sheet, or copy it where there is none.
    Share(String),
    /// Look up the towns in the picked tornado's projected path (leaves the machine).
    FindTowns,
    /// Open the Tornado ID log at this radar.
    OpenLog,
}

/// The towns lookup for the picked tornado's current projection.
pub(crate) enum Towns<'a> {
    /// Not asked for this tornado.
    Off,
    Pending,
    Ready(&'a [wxdata::census::Place]),
    Failed(&'a str),
}

/// What the window shows.
pub(crate) struct View<'a> {
    pub site: &'a str,
    pub tracks: &'a [Track],
    pub loaded: usize,
    pub wanted: usize,
    /// Scans in the pane's whole loop, what "Whole loop" would read.
    pub loop_len: usize,
    pub failed: usize,
    pub busy: bool,
    pub playhead: Option<DateTime<Utc>>,
    /// The newest scan read: how current a tornado's last detection is.
    pub newest: Option<DateTime<Utc>>,
    pub tz: Option<wxdata::tz::Tz>,
    pub metric_units: bool,
    /// The saved markers, for arrival times.
    pub markers: &'a [(String, [f64; 2])],
    pub towns: Towns<'a>,
    /// The basemap's loaded tiles, for the roads and towns under the path plot.
    pub tiles: Option<&'a crate::vector_tiles::VectorTileManager>,
}

pub(super) fn ink(tier: Option<Tier>) -> Color32 {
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

pub(super) fn tier_text(tier: Option<Tier>) -> &'static str {
    tier.map_or("No verdict", |t| t.label())
}

pub(super) fn duration(a: DateTime<Utc>, b: DateTime<Utc>) -> String {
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
    egui::Window::new(format!("Tornado ID history \u{b7} {}", view.site))
        .id(egui::Id::new("tornado_history"))
        .open(&mut open)
        .default_size([760.0, 720.0])
        .resizable(true)
        .show(ctx, |ui| body(ui, view, state, actions));
    open
}

/// The explorer's contents, in a floating window ([`show`]) or a dock (`chrome::dock::tornado`).
pub(crate) fn body(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut UiState,
    actions: &mut Vec<Action>,
) {
    // Last frame's hover is what this frame draws; this frame's is gathered fresh.
    let hover = state.hover.take();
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
    // Short, as on a phone's half-height sheet, the chips and detail scroll as one: a scroll
    // of its own under them would be left a sliver.
    if ui.available_height() < SHORT_H {
        egui::ScrollArea::vertical()
            .id_salt("tornado_history_body")
            .auto_shrink([false, false])
            .show(ui, |ui| picked(ui, view, state, hover, actions, false));
    } else {
        picked(ui, view, state, hover, actions, true);
    }
}

/// Below this height the explorer's body scrolls as a whole.
const SHORT_H: f32 = 640.0;

/// The tornado chips and the picked one's detail; `scroll_detail` gives the detail a scroll of
/// its own, under chips that stay put.
fn picked(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut UiState,
    hover: Option<DateTime<Utc>>,
    actions: &mut Vec<Action>,
    scroll_detail: bool,
) {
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
    if scroll_detail {
        egui::ScrollArea::vertical()
            .id_salt("tornado_history_detail")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                detail(ui, view, state, track, hover, actions);
            });
    } else {
        detail(ui, view, state, track, hover, actions);
    }
}

fn header(ui: &mut egui::Ui, view: &View<'_>, state: &mut UiState, actions: &mut Vec<Action>) {
    // The custom entry keeps the count last chosen, so picking it again comes back to it.
    let custom = match state.span {
        Span::Custom(n) => Span::Custom(n),
        _ => Span::Custom(state.custom_scans.max(CUSTOM_MIN)),
    };
    let spans = [Span::Last6, Span::Last12, Span::Last24, custom, Span::Loop];
    // Narrow, the spans are a menu, so the row stays one line of a phone's sheet.
    let narrow = ui.available_width() < 460.0;
    ui.horizontal_wrapped(|ui| {
        ui.label("Read");
        let before = state.span;
        // The whole loop says how many scans that is: an archived day's can be a couple of
        // hundred, each a download, which on a phone's data plan is worth knowing first.
        let current = state.span;
        let label = |span: Span| match span {
            Span::Loop if view.loop_len > 0 => format!("Whole loop ({})", view.loop_len),
            Span::Custom(_) if span != current => "Custom\u{2026}".to_owned(),
            Span::Custom(_) => "Custom".to_owned(),
            _ => span.label(),
        };
        let loop_hover = if view.loop_len > BIG_LOOP {
            format!(
                "Every scan in the loop: {} volumes to download and read, which takes a while \
                 and much data",
                view.loop_len
            )
        } else {
            "Every scan in the loop".to_owned()
        };
        if narrow {
            egui::ComboBox::from_id_salt("tornado_history_span")
                .selected_text(label(state.span))
                .show_ui(ui, |ui| {
                    for span in spans {
                        let r = ui.selectable_value(&mut state.span, span, label(span));
                        if span == Span::Loop {
                            r.on_hover_text(&loop_hover);
                        }
                    }
                })
                .response
                .on_hover_text("Ending at the playhead, unless the whole loop");
        } else {
            for span in spans {
                let r = ui.selectable_label(state.span == span, label(span));
                let r = if span == Span::Loop {
                    r.on_hover_text(&loop_hover)
                } else {
                    r
                };
                if r.clicked() {
                    state.span = span;
                }
            }
        }
        // The count, beside the choice: up to the loop's length (a scan before the loop's first
        // is not on the timeline to read).
        if let Span::Custom(n) = state.span {
            let most = view.loop_len.max(CUSTOM_MIN);
            let mut k = n.clamp(CUSTOM_MIN, most);
            ui.add(
                egui::DragValue::new(&mut k)
                    .range(CUSTOM_MIN..=most)
                    .speed(0.25)
                    .suffix(" scans"),
            )
            .on_hover_text("How many scans to read, ending at the playhead");
            state.span = Span::Custom(k);
            state.custom_scans = k;
        }
        if !narrow && state.span != Span::Loop {
            ui.label("ending at the playhead");
        }
        if state.span != before {
            actions.push(Action::SetSpan);
        }
        if ui
            .small_button("\u{27f3} Re-read")
            .on_hover_text("Forget the read scans and read them again")
            .clicked()
        {
            actions.push(Action::Reload);
        }
        if ui
            .small_button("Log\u{2026}")
            .on_hover_text(
                "Every Tornado ID verdict logged at this radar, kept across sessions: \
                 earlier tornadoes, every verdict and activity over time",
            )
            .clicked()
        {
            actions.push(Action::OpenLog);
        }
    });
    let frac = if view.wanted == 0 {
        1.0
    } else {
        view.loaded as f32 / view.wanted as f32
    };
    ui.horizontal_wrapped(|ui| {
        if view.busy {
            ui.spinner();
        }
        ui.scope(|ui| {
            // The unread part drawn as a field is, not in the panel's own black: there it
            // vanished, and a part-read bar read as a short pill with its words spilling off it.
            let track = ui.visuals().widgets.inactive.bg_fill;
            ui.visuals_mut().extreme_bg_color = track;
            ui.add(
                egui::ProgressBar::new(frac)
                    .desired_width((ui.available_width() * 0.55).min(260.0))
                    .text(format!("{} of {} scans read", view.loaded, view.wanted)),
            );
        });
        let n = view.tracks.len();
        // Whole: beside the bar where it fits, under it where not.
        ui.add(
            egui::Label::new(format!(
                "{n} tornado{} identified",
                if n == 1 { "" } else { "es" }
            ))
            .extend(),
        );
        if view.failed > 0 {
            ui.weak(format!("{} could not be loaded", view.failed));
        }
    });
    // Said here as well as in the option's hover, which a touchscreen never shows: a long loop
    // is a long read, and a tap goes back to a short one (no more scans are fetched for it).
    if big_read(view, state.span) {
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!(
                "Each scan is a full volume to download; {} to go.",
                view.wanted - view.loaded
            ));
            if ui.small_button("Read 12 instead").clicked() {
                state.span = Span::Last12;
            }
        });
    }
}

/// Whether the explorer is partway through reading a loop long enough to say so.
fn big_read(view: &View<'_>, span: Span) -> bool {
    (span == Span::Loop || span.is_custom()) && view.wanted > BIG_LOOP && view.loaded < view.wanted
}

fn track_chips(ui: &mut egui::Ui, view: &View<'_>, state: &mut UiState) {
    // Narrow, the scan count goes to the hover so two chips share a row; and past two tornadoes
    // they are a menu, so a phone's sheet keeps its room for the one picked.
    let narrow = ui.available_width() < 460.0;
    if narrow && view.tracks.len() > 2 {
        let picked = state
            .selected
            .and_then(|id| view.tracks.iter().find(|t| t.id == id))
            .or(view.tracks.first());
        ui.horizontal(|ui| {
            ui.label("Showing");
            egui::ComboBox::from_id_salt("tornado_history_pick")
                .selected_text(
                    picked.map_or_else(Default::default, |t| chip_text(ui, t, true, true)),
                )
                .show_ui(ui, |ui| {
                    for t in view.tracks {
                        let on = picked.is_some_and(|p| p.id == t.id);
                        if ui
                            .selectable_label(on, chip_text(ui, t, on, false))
                            .clicked()
                        {
                            state.selected = Some(t.id);
                        }
                    }
                });
        });
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for t in view.tracks {
            let s = t.stats();
            let selected = state.selected == Some(t.id);
            let scans = format!("{} scan{}", s.scans, if s.scans == 1 { "" } else { "s" });
            let r = ui
                .add(
                    egui::Button::new(chip_text(ui, t, selected, narrow))
                        .selected(selected)
                        .stroke(Stroke::new(1.5, ink(s.peak_tier))),
                )
                .on_hover_text(format!(
                    "Tornado #{}: first seen {}, last seen {}, {scans}, peak score {:.2}",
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

/// "● #2  Debris · 51 min · 13 scans", the dot in its peak tier's colour; `short` without the
/// scan count.
fn chip_text(ui: &egui::Ui, t: &Track, selected: bool, short: bool) -> egui::text::LayoutJob {
    let s = t.stats();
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
    let words = if short {
        format!(
            "#{} {} \u{b7} {}",
            t.id,
            tier_short(s.peak_tier),
            duration(s.first, s.last)
        )
    } else {
        format!(
            "#{}  {}  \u{b7}  {}  \u{b7}  {} scan{}",
            t.id,
            tier_short(s.peak_tier),
            duration(s.first, s.last),
            s.scans,
            if s.scans == 1 { "" } else { "s" }
        )
    };
    text.append(&words, 0.0, plain);
    text
}

/// A painted plot's words for a screen reader (TalkBack on Android, the desktop's own), which
/// otherwise finds only an unlabelled shape.
pub(super) fn describe(resp: &egui::Response, text: String) {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, &text));
}

/// On a touch screen: a finger dragging over a plot scrolls the window, as it does everywhere
/// else on the sheet, rather than zooming or panning the plot.
pub(super) fn touch(ui: &egui::Ui) -> bool {
    ui.input(|i| i.has_touch_screen())
}

/// "Tap" on a touchscreen, "Click" elsewhere, for the instructions a phone shows.
pub(super) fn tap(ui: &egui::Ui) -> &'static str {
    if touch(ui) {
        "Tap"
    } else {
        "Click"
    }
}

/// What a plot senses: taps alone on a touch screen (see [`touch`]), drags too with a mouse.
pub(super) fn plot_sense(ui: &egui::Ui) -> Sense {
    if touch(ui) {
        Sense::click()
    } else {
        Sense::click_and_drag()
    }
}

/// How long each play step shows a scan, seconds.
const PLAY_STEP_S: f64 = 1.2;

/// The shared time axis, the tracks drawn on it, and what is hovered: what every time plot needs.
pub(super) struct Plot<'a> {
    pub view: &'a View<'a>,
    pub track: &'a Track,
    /// The other tornadoes, drawn faintly, when comparing.
    pub others: Vec<&'a Track>,
    pub axis: (DateTime<Utc>, DateTime<Utc>),
    pub hover: Option<DateTime<Utc>>,
}

/// What the plots gather this frame: the scan hovered and the scan clicked.
#[derive(Default)]
pub(super) struct Picks {
    pub hovered: Option<DateTime<Utc>>,
    pub clicked: Option<DateTime<Utc>>,
}

/// "↗ strengthening" and its colour, from a score trend per 10 minutes.
fn trend_words(trend: Option<f32>, strong: f32) -> (&'static str, Color32) {
    match trend {
        Some(t) if t >= strong => ("\u{2197} strengthening", Color32::from_rgb(235, 120, 90)),
        Some(t) if t <= -strong => ("\u{2198} weakening", Color32::from_rgb(110, 170, 235)),
        Some(_) => ("\u{2192} steady", Color32::from_rgb(180, 185, 190)),
        None => ("\u{2014}", NONE_INK),
    }
}

/// The scans before and after the playhead among the track's.
fn neighbours(track: &Track, playhead: Option<DateTime<Utc>>) -> (Option<&Point>, Option<&Point>) {
    let Some(now) = playhead else {
        return (track.points.last(), None);
    };
    (
        track.points.iter().rev().find(|p| p.time < now),
        track.points.iter().find(|p| p.time > now),
    )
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
    let clock = |t: DateTime<Utc>| crate::timefmt::fmt_clock(t, tz, false);
    let speed = |ms: f32| {
        if view.metric_units {
            format!("{:.0} km/h", ms * 3.6)
        } else {
            format!("{:.0} kt", ms * KT)
        }
    };
    let mut picks = Picks::default();
    // Wrapped throughout: on a phone's sheet the rows break rather than widen the window.
    // Narrow, the buttons' words are short enough to stay on the title's line.
    let narrow = ui.available_width() < 460.0;
    ui.horizontal_wrapped(|ui| {
        ui.heading(
            egui::RichText::new(format!("Tornado #{}", track.id))
                .color(ink(s.peak_tier))
                .strong(),
        );
        ui.label(tier_text(s.peak_tier));
        if track.sense == wxdata::rotation::Sense::Anticyclonic {
            ui.weak("(anticyclonic)");
        }
        if let Some(p) = track.points.last() {
            if ui
                .button(if narrow { "Latest" } else { "Latest on map" })
                .on_hover_text("Go to its newest scan and centre the map on it")
                .clicked()
            {
                actions.push(Action::Center(p.time, p.lon, p.lat));
            }
        }
        if ui
            .button(if narrow { "CSV" } else { "Copy CSV" })
            .on_hover_text("Copy every scan of it, for a spreadsheet")
            .clicked()
        {
            actions.push(Action::Copy(track.csv()));
        }
        if let Some((entries, t)) = crate::tornado_log::track::from_history(view.site, track) {
            use crate::tornado_log::track as tt;
            let pts: Vec<&crate::tornado_log::Entry> = entries.iter().collect();
            ui.menu_button(if narrow { "Export" } else { "Export track" }, |ui| {
                let stem = tt::file_stem(&t);
                if ui
                    .button("GeoJSON")
                    .on_hover_text("Its path and verdicts, for GIS")
                    .clicked()
                {
                    actions.push(Action::Save(
                        format!("{stem}.geojson"),
                        "geojson",
                        tt::geojson(&t, &pts),
                    ));
                    ui.close();
                }
                if ui
                    .button("KML")
                    .on_hover_text("Its path and verdicts, for Google Earth and mapping apps")
                    .clicked()
                {
                    actions.push(Action::Save(
                        format!("{stem}.kml"),
                        "kml",
                        tt::kml(&t, &pts),
                    ));
                    ui.close();
                }
            });
            if ui
                .button("Share")
                .on_hover_text("Send a summary of it to another app")
                .clicked()
            {
                actions.push(Action::Share(tt::summary(&t, &pts, view.tz)));
            }
        }
    });

    // Playback: step through its scans, or play them on the map.
    ui.horizontal_wrapped(|ui| {
        let (before, after) = neighbours(track, view.playhead);
        let playing = state.play.is_some_and(|(id, _, _)| id == track.id);
        if ui
            .add_enabled(!track.points.is_empty(), egui::Button::new("\u{23ee}"))
            .on_hover_text("Its first scan")
            .clicked()
        {
            picks.clicked = track.points.first().map(|p| p.time);
        }
        if ui
            .add_enabled(before.is_some(), egui::Button::new("\u{25c0} Previous"))
            .on_hover_text("Its scan before the one on the map")
            .clicked()
        {
            picks.clicked = before.map(|p| p.time);
        }
        let label = if playing {
            "\u{23f8} Pause"
        } else {
            "\u{25b6} Play its scans"
        };
        if ui
            .button(label)
            .on_hover_text("Step the map through every scan it was seen in")
            .clicked()
        {
            state.play = if playing {
                None
            } else {
                Some((track.id, 0, f64::NEG_INFINITY))
            };
        }
        if ui
            .add_enabled(after.is_some(), egui::Button::new("Next \u{25b6}"))
            .on_hover_text("Its scan after the one on the map")
            .clicked()
        {
            picks.clicked = after.map(|p| p.time);
        }
        if ui
            .add_enabled(track.points.last().is_some(), egui::Button::new("\u{23ed}"))
            .on_hover_text("Its newest scan")
            .clicked()
        {
            picks.clicked = track.points.last().map(|p| p.time);
        }
        if let Some(i) = view
            .playhead
            .and_then(|t| track.points.iter().position(|p| p.time == t))
        {
            // Whole, moving to the next line rather than breaking inside it.
            let text = format!("scan {} of {}", i + 1, track.points.len());
            ui.add(egui::Label::new(egui::RichText::new(text).weak()).extend());
        } else if view.playhead.is_some() {
            ui.add(
                egui::Label::new(egui::RichText::new("not seen in the scan on the map").weak())
                    .extend(),
            );
        }
    });
    if let Some((id, next, at)) = state.play {
        if id != track.id || next >= track.points.len() {
            state.play = None;
        } else {
            let now = ui.input(|i| i.time);
            if now - at >= PLAY_STEP_S {
                actions.push(Action::Seek(track.points[next].time));
                state.play = Some((id, next + 1, now));
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    // What it is doing, in a sentence.
    let (trend, trend_ink) = trend_words(s.score_trend, 0.05);
    let current = view.newest.is_none_or(|n| (n - s.last).num_minutes() < 10);
    // Each phrase kept whole (non-breaking spaces), so a phone wraps between them, not inside.
    let whole = |s: String| s.replace(' ', "\u{a0}");
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(trend_ink, egui::RichText::new(trend).strong());
        ui.label(whole(format!(
            "\u{b7} followed for {}",
            duration(s.first, s.last)
        )));
        if let Some(p) = track.points.last().and_then(|p| p.heading_speed()) {
            ui.label(whole(format!(
                "\u{b7} moving toward {} at {}",
                crate::geo::compass(p.0),
                speed(p.1)
            )));
        }
        if current {
            ui.label(whole(format!(
                "\u{b7} in the newest scan ({})",
                clock(s.last)
            )));
        } else {
            ui.colored_label(
                Color32::from_rgb(230, 170, 80),
                whole(format!("\u{b7} not detected since {}", clock(s.last))),
            );
        }
    });

    // Every time plot shares one axis: the zoom, else the track's scans (all the tornadoes' when
    // comparing), padded half a scan each side.
    let others: Vec<&Track> = if state.compare {
        view.tracks.iter().filter(|t| t.id != track.id).collect()
    } else {
        Vec::new()
    };
    let axis = state.zoom.unwrap_or_else(|| {
        let times = track
            .points
            .iter()
            .chain(others.iter().flat_map(|t| t.points.iter()))
            .map(|p| p.time);
        let t0 = times.clone().min().unwrap_or_else(Utc::now);
        let t1 = times.max().unwrap_or(t0);
        let pad = ((t1 - t0).num_seconds() / (2 * track.points.len().max(2) as i64)).max(60);
        (
            t0 - chrono::Duration::seconds(pad),
            t1 + chrono::Duration::seconds(pad),
        )
    });
    let plot = Plot {
        view,
        track,
        others,
        axis,
        hover,
    };

    let events = crate::tornado_events::events(track);
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        for tab in DetailTab::ALL {
            let label = match tab {
                DetailTab::Events => format!("{} ({})", tab.label(), events.len()),
                DetailTab::Scans => format!("{} ({})", tab.label(), track.points.len()),
                _ => tab.label().to_owned(),
            };
            if ui.selectable_label(state.tab == tab, label).clicked() {
                state.tab = tab;
            }
        }
    });
    ui.separator();
    match state.tab {
        DetailTab::Overview => {
            stat_cards(ui, view, track, &s, &mut picks);
            ui.add_space(6.0);
            verdict_time(ui, track, &s, &mut picks);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("LATEST EVENTS").small().strong().weak());
                if ui.small_button("All events \u{2192}").clicked() {
                    state.tab = DetailTab::Events;
                }
            });
            let from = events.len().saturating_sub(4);
            event_list(ui, view, &events[from..], &mut picks, actions);
        }
        DetailTab::Events => {
            ui.horizontal_wrapped(|ui| {
                ui.weak(format!(
                    "What changed, scan by scan. {} one to go to that scan; Centre also moves \
                     the map.",
                    tap(ui)
                ));
                if ui
                    .small_button("Copy")
                    .on_hover_text("The events as text")
                    .clicked()
                {
                    let tz = view.tz;
                    let text = crate::tornado_events::text(
                        track,
                        &events,
                        |t| crate::timefmt::fmt_date_clock(t, tz),
                        speed,
                    );
                    actions.push(Action::Copy(text));
                }
            });
            event_list(ui, view, &events, &mut picks, actions);
        }
        DetailTab::Path => {
            // The projected path, its arrivals and how good its projections have been.
            super::tornado_history_projection::section(
                ui, view, state, track, hover, &mut picks, actions,
            );
        }
        DetailTab::Charts => charts_tab(ui, &plot, state, &mut picks),
        DetailTab::Scans => scan_table(ui, &plot, state, &mut picks),
    }

    state.hover = picks.hovered;
    if let Some((t, lon, lat)) = state.pending_center.take() {
        actions.push(Action::Center(t, lon, lat));
    } else if let Some(t) = picks.clicked {
        actions.push(Action::Seek(t));
    }
}

/// The time charts, the tier strip and the relationship plot.
fn charts_tab(ui: &mut egui::Ui, plot: &Plot<'_>, state: &mut UiState, picks: &mut Picks) {
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("OVER TIME").small().strong().weak());
        ui.checkbox(&mut state.compare, "Compare all tornadoes")
            .on_hover_text("Draw the other tornadoes found on the charts too");
        ui.checkbox(&mut state.trends, "Recent trend")
            .on_hover_text("Fit a line through each series' last four scans");
        // A finger's drag scrolls (`plot_sense`), so on a touch screen zooming is a button.
        let touch = touch(ui);
        if touch
            && ui
                .small_button("Zoom in")
                .on_hover_text("Half the span, around the scan on the map")
                .clicked()
        {
            state.zoom = Some(zoom_in(plot.axis, plot.view.playhead));
        }
        if state.zoom.is_some() && ui.small_button("Zoom out").clicked() {
            state.zoom = None;
        }
    });
    // The hint on a line of its own, so a narrow window wraps it as a sentence rather than
    // breaking it off after the checkboxes.
    if touch(ui) {
        ui.weak("Tap a chart to go to that scan.");
    } else if state.zoom.is_none() {
        ui.weak("Drag across a chart to zoom in; double-click to zoom out.");
    }
    tier_strip(ui, plot, state, picks);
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
        chart(ui, plot, m, state, picks);
    }

    ui.add_space(8.0);
    scatter(ui, plot, state, picks);
}

/// Events, one row each: a click goes to that scan, hovering marks it on every chart.
fn event_list(
    ui: &mut egui::Ui,
    view: &View<'_>,
    events: &[crate::tornado_events::Event],
    picks: &mut Picks,
    actions: &mut Vec<Action>,
) {
    if events.is_empty() {
        ui.weak("Nothing yet.");
        return;
    }
    let speed = |ms: f32| {
        if view.metric_units {
            format!("{:.0} km/h", ms * 3.6)
        } else {
            format!("{:.0} kt", ms * KT)
        }
    };
    // Narrow, the Centre button shrinks to a mark and the text wraps within what is left.
    let narrow = ui.available_width() < 460.0;
    let text_w = (ui.available_width() - if narrow { 120.0 } else { 170.0 }).max(120.0);
    egui::Grid::new(("tornado_events", events.len(), events[0].time))
        .striped(true)
        .num_columns(4)
        .spacing([10.0, 3.0])
        .show(ui, |ui| {
            for e in events {
                let on_map = view.playhead == Some(e.time);
                let when = crate::timefmt::fmt_clock(e.time, view.tz, false);
                let r = ui.selectable_label(on_map, when);
                if r.clicked() {
                    picks.clicked = Some(e.time);
                }
                let mark = match e.kind.direction() {
                    1 => "\u{25b2}",
                    -1 => "\u{25bc}",
                    _ => "\u{25cf}",
                };
                let colour = match e.kind {
                    crate::tornado_events::Kind::Gap(_) => Color32::from_rgb(230, 170, 80),
                    k => k
                        .tier()
                        .map_or(ui.visuals().weak_text_color(), |t| ink(Some(t))),
                };
                ui.colored_label(colour, mark);
                let text = ui
                    .scope(|ui| {
                        ui.set_max_width(text_w);
                        ui.add(egui::Label::new(e.kind.text(speed)).wrap())
                    })
                    .inner;
                if r.hovered() || text.hovered() {
                    picks.hovered = Some(e.time);
                }
                if ui
                    .small_button(if narrow { "\u{2316}" } else { "Centre" })
                    .on_hover_text("Go to this scan and centre the map where it was")
                    .clicked()
                {
                    actions.push(Action::Center(e.time, e.lon, e.lat));
                }
                ui.end_row();
            }
        });
}

/// The numbers, as cards. A card about a moment takes the map to that scan when clicked.
fn stat_cards(
    ui: &mut egui::Ui,
    view: &View<'_>,
    track: &Track,
    s: &crate::tornado_history::Stats,
    picks: &mut Picks,
) {
    let clock = |t: DateTime<Utc>| crate::timefmt::fmt_clock(t, view.tz, false);
    let speed = |ms: f32| {
        if view.metric_units {
            format!("{:.0} km/h", ms * 3.6)
        } else {
            format!("{:.0} kt", ms * KT)
        }
    };
    let vrot_rate = |ms: f32| {
        if view.metric_units {
            format!("{ms:+.1} m/s")
        } else {
            format!("{:+.0} kt", ms * KT)
        }
    };
    struct Card {
        label: &'static str,
        value: String,
        help: &'static str,
        jump: Option<DateTime<Utc>>,
        ink: Option<Color32>,
    }
    let card = |label, value: String, help| Card {
        label,
        value,
        help,
        jump: None,
        ink: None,
    };
    let (trend, trend_ink) = trend_words(s.score_trend, 0.05);
    let mut cards = vec![
        Card {
            jump: Some(s.first),
            ..card(
                "First seen",
                clock(s.first),
                "Its first scan, with or without a verdict. Click to go there.",
            )
        },
        Card {
            jump: Some(s.last),
            ..card(
                "Last seen",
                clock(s.last),
                "Its newest scan. Click to go there.",
            )
        },
        card(
            "Followed for",
            duration(s.first, s.last),
            "From its first scan to its last",
        ),
        Card {
            jump: s.first_verdict,
            ..card(
                "Verdicts",
                match (s.first_verdict, s.last_verdict) {
                    (Some(a), Some(b)) => format!("{} \u{2013} {}", clock(a), clock(b)),
                    _ => "none".into(),
                },
                "Its first and last scan with a Tornado ID verdict. Click for the first.",
            )
        },
        card(
            "Scans with a verdict",
            format!("{} of {}", s.verdict_scans, s.scans),
            "Scans it made a verdict in, of the scans it was followed through",
        ),
        card(
            "Longest run",
            format!(
                "{} scan{} in a row",
                s.longest_streak,
                if s.longest_streak == 1 { "" } else { "s" }
            ),
            "The most scans in a row with a verdict: how steadily it held together",
        ),
        Card {
            jump: track
                .points
                .iter()
                .find(|p| p.tier == s.peak_tier)
                .map(|p| p.time),
            ink: Some(ink(s.peak_tier)),
            ..card(
                "Peak verdict",
                tier_text(s.peak_tier).into(),
                "Its strongest verdict. Click for the first scan with it.",
            )
        },
        Card {
            jump: Some(s.peak_score_at),
            ..card(
                "Peak score",
                format!("{:.2} at {}", s.peak_score, clock(s.peak_score_at)),
                "The strongest fused evidence. Click to go there.",
            )
        },
        card(
            "Mean score",
            format!("{:.2}", s.mean_score),
            "The fused evidence score averaged over its scans",
        ),
        Card {
            ink: Some(trend_ink),
            ..card(
                "Trend",
                match s.score_trend {
                    Some(t) => format!("{trend} ({t:+.2}/10\u{a0}min)"),
                    None => trend.into(),
                },
                "The score's slope over its last four scans, per 10 minutes",
            )
        },
        card(
            "Peak rotation",
            format!(
                "{:.1} \u{d7}10\u{207b}\u{b3} s\u{207b}\u{b9}",
                s.peak_shear * 1000.0
            ),
            "The strongest azimuthal shear in its column",
        ),
        Card {
            jump: s.peak_vrot_at,
            ..card(
                "Peak Vrot",
                match (s.peak_vrot_ms, s.peak_vrot_at) {
                    (Some(v), Some(t)) => format!("{} at {}", speed(v), clock(t)),
                    _ => "\u{2014}".into(),
                },
                "The strongest rotational velocity in a verdict. Click to go there.",
            )
        },
        card(
            "Vrot trend",
            s.vrot_trend
                .map_or("\u{2014}".into(), |t| format!("{}/10 min", vrot_rate(t))),
            "Rotational velocity's slope over its last four scans with one",
        ),
        card(
            "Deepest rotation",
            format!("{:.1} km over {} tilts", s.max_depth_km, s.max_tilts),
            "The deepest its rotation column reached, and the most tilts it spanned",
        ),
        card(
            "Near the ground",
            format!("{} of {} scans", s.rooted_scans, s.scans),
            "Scans whose rotation reached the radar's lowest tilt",
        ),
        card(
            "Path length",
            crate::geo::fmt_distance(s.path_km, view.metric_units, 1),
            "Along its detections, scan to scan",
        ),
        Card {
            jump: s.widest.map(|(_, t)| t),
            ..card(
                "Width (radar estimate)",
                s.widest.map_or("\u{2014}".into(), |(w, _)| {
                    format!("{}, from its {}", w.text(view.metric_units), w.basis.label())
                }),
                "The widest it may have been in a scan with a verdict: an estimate from the size of \
                 its debris signature, or of its rotation where it had none, not a measured damage \
                 path. \"Under\" means the beam was too wide to see more. Click to go there.",
            )
        },
        card(
            "Mean motion",
            s.mean_motion.map_or("\u{2014}".into(), |(h, v)| {
                format!("toward {} at {}", crate::geo::compass(h), speed(v))
            }),
            "From its first position to its last",
        ),
        card(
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
            "Scans with a debris signature beside it, and the lowest correlation coefficient in one",
        ),
    ];
    if s.debris_scans > 0 {
        cards.last_mut().unwrap().jump = track.points.iter().find(|p| p.debris > 0).map(|p| p.time);
    }
    let cols = ((ui.available_width() + 10.0) / 172.0)
        .floor()
        .clamp(2.0, 6.0) as usize;
    // Every card one width, what the row leaves each (less its margin): a long value ("↘
    // weakening (-0.41/10 min)") wraps inside its card instead of widening its column alone.
    let inner = ((ui.available_width() - 10.0 * (cols - 1) as f32) / cols as f32 - 16.0).max(146.0);
    egui::Grid::new(("tornado_stats", track.id))
        .num_columns(cols)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            for (i, c) in cards.iter().enumerate() {
                let r = egui::Frame::new()
                    .fill(ui.visuals().faint_bg_color)
                    .corner_radius(4)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_min_width(inner);
                        ui.set_max_width(inner);
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(c.label).small().weak());
                            let mut value = egui::RichText::new(&c.value).strong();
                            if let Some(ink) = c.ink {
                                value = value.color(ink);
                            }
                            ui.add(egui::Label::new(value).wrap());
                        });
                    })
                    .response;
                let sense = if c.jump.is_some() {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let r = ui
                    .interact(r.rect, egui::Id::new(("tornado_card", i)), sense)
                    .on_hover_text(c.help);
                if let Some(t) = c.jump {
                    if r.hovered() {
                        ui.painter().rect_stroke(
                            r.rect,
                            4.0,
                            ui.visuals().widgets.hovered.bg_stroke,
                            egui::StrokeKind::Inside,
                        );
                        picks.hovered = Some(t);
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if r.clicked() {
                        picks.clicked = Some(t);
                    }
                }
                if i % cols == cols - 1 {
                    ui.end_row();
                }
            }
        });
}

/// Time spent at each verdict, as one bar. A click goes to the first scan at that verdict.
fn verdict_time(
    ui: &mut egui::Ui,
    track: &Track,
    s: &crate::tornado_history::Stats,
    picks: &mut Picks,
) {
    let total: f64 = s.tier_minutes.iter().map(|(_, m)| m).sum();
    if total <= 0.0 {
        return;
    }
    ui.label(
        egui::RichText::new("TIME AT EACH VERDICT")
            .small()
            .strong()
            .weak(),
    );
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::click());
    describe(&resp, "Time at each verdict, as a bar".to_owned());
    let painter = ui.painter_at(rect);
    let mut x = rect.left();
    let hover = resp.hover_pos();
    let mut tip = None;
    for (tier, m) in &s.tier_minutes {
        let w = rect.width() * (*m / total) as f32;
        let seg = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(w, rect.height()));
        painter.rect_filled(seg.shrink2(Vec2::new(0.5, 0.0)), 2.0, ink(*tier));
        let text = format!("{} {:.0} min", tier_short(*tier), m);
        let g = painter.layout_no_wrap(
            text.clone(),
            egui::FontId::proportional(11.0),
            Color32::BLACK,
        );
        if g.size().x + 6.0 < w {
            painter.galley(seg.center() - g.size() / 2.0, g, Color32::BLACK);
        }
        if hover.is_some_and(|p| seg.contains(p)) {
            painter.rect_stroke(
                seg,
                2.0,
                Stroke::new(2.0, Color32::WHITE),
                egui::StrokeKind::Inside,
            );
            let first = track.points.iter().find(|p| p.tier == *tier);
            picks.hovered = first.map(|p| p.time).or(picks.hovered);
            tip = Some(format!(
                "{}: {:.0} min, {:.0}% of the time it was followed\nclick to go to its first scan at this verdict",
                tier_text(*tier),
                m,
                100.0 * m / total
            ));
            if resp.clicked() {
                picks.clicked = first.map(|p| p.time);
            }
        }
        x += w;
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Time at each verdict")
    });
    if let Some(tip) = tip {
        resp.on_hover_text_at_pointer(tip);
    }
}

/// The time under `x` on `axis` across `rect`.
pub(super) fn t_of(x: f32, axis: (DateTime<Utc>, DateTime<Utc>), rect: Rect) -> DateTime<Utc> {
    let span = (axis.1 - axis.0).num_seconds().max(1) as f32;
    let f = ((x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
    axis.0 + chrono::Duration::seconds((span * f).round() as i64)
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

/// `axis` at half its span, around `at` where it is within it (else the middle), kept inside
/// `axis` and at least four minutes long.
fn zoom_in(
    axis: (DateTime<Utc>, DateTime<Utc>),
    at: Option<DateTime<Utc>>,
) -> (DateTime<Utc>, DateTime<Utc>) {
    let (a, b) = axis;
    let half = ((b - a) / 4).max(chrono::Duration::minutes(2));
    if b - a <= half * 2 {
        return axis;
    }
    let mid = a + (b - a) / 2;
    let c = at.filter(|t| (a..=b).contains(t)).unwrap_or(mid);
    let c = c.clamp(a + half, b - half);
    (c - half, c + half)
}

/// Drag across a time plot to zoom the shared axis to that stretch; double-click to zoom out.
/// Draws the stretch being picked.
fn drag_zoom(
    resp: &egui::Response,
    painter: &egui::Painter,
    rect: Rect,
    axis: (DateTime<Utc>, DateTime<Utc>),
    state: &mut UiState,
) {
    if resp.double_clicked() {
        state.zoom = None;
        state.drag_from = None;
        return;
    }
    if resp.drag_started() {
        state.drag_from = resp.interact_pointer_pos().map(|p| t_of(p.x, axis, rect));
    }
    let Some(from) = state.drag_from else { return };
    if resp.dragged() {
        if let Some(p) = resp.interact_pointer_pos() {
            let (a, b) = (x_of(from, axis, rect), p.x.clamp(rect.left(), rect.right()));
            let sel = Rect::from_x_y_ranges(a.min(b)..=a.max(b), rect.y_range());
            painter.rect_filled(sel, 0.0, Color32::from_white_alpha(28));
        }
    }
    if resp.drag_stopped() {
        state.drag_from = None;
        if let Some(p) = resp.interact_pointer_pos() {
            if (x_of(from, axis, rect) - p.x).abs() > 8.0 {
                let to = t_of(p.x, axis, rect);
                let (a, b) = (from.min(to), from.max(to));
                // At least four minutes, so one scan does not fill the width.
                let short = (chrono::Duration::minutes(4) - (b - a)).max(chrono::Duration::zero());
                state.zoom = Some((a - short / 2, b + short / 2));
            }
        }
    }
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

fn tier_strip(ui: &mut egui::Ui, plot: &Plot<'_>, state: &mut UiState, picks: &mut Picks) {
    let (track, axis) = (plot.track, plot.axis);
    ui.label(
        egui::RichText::new("VERDICT IN EACH SCAN")
            .small()
            .strong()
            .weak(),
    );
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), plot_sense(ui));
    describe(
        &resp,
        format!(
            "Verdict in each scan: {} of {} scans with a verdict",
            track.points.iter().filter(|p| p.tier.is_some()).count(),
            track.points.len()
        ),
    );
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
        if right < rect.left() || left > rect.right() {
            continue;
        }
        let block = Rect::from_x_y_ranges(left + 0.5..=right - 0.5, rect.y_range());
        painter.rect_filled(
            block,
            2.0,
            ink(p.tier).gamma_multiply(if p.tier.is_some() { 1.0 } else { 0.4 }),
        );
        if let Some(t) = p.tier {
            if block.width() > 10.0 {
                painter.text(
                    block.center(),
                    egui::Align2::CENTER_CENTER,
                    t.glyph(),
                    egui::FontId::monospace(11.0),
                    Color32::BLACK,
                );
            }
        }
    }
    cursors(&painter, rect, axis, plot.hover, plot.view.playhead, &v);
    drag_zoom(&resp, &painter, rect, axis, state);
    if let Some(pos) = resp.hover_pos() {
        if let Some(p) = nearest_in_x(track, axis, rect, pos.x, 40.0) {
            picks.hovered = Some(p.time);
            if resp.clicked() {
                picks.clicked = Some(p.time);
            }
            tooltip(&painter, rect, pos, &point_lines(p, plot.view), &v);
        }
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Verdict in each scan")
    });
}

/// A value at a scan.
type Sample = (DateTime<Utc>, f32);

/// Least-squares line through the last four `(time, value)` points: its ends, and its slope per
/// 10 minutes.
fn recent_fit(pts: &[(DateTime<Utc>, f32)]) -> Option<(Sample, Sample, f32)> {
    let pts = &pts[pts.len().saturating_sub(4)..];
    if pts.len() < 3 {
        return None;
    }
    let t0 = pts[0].0;
    let xs: Vec<f64> = pts
        .iter()
        .map(|(t, _)| (*t - t0).num_seconds() as f64 / 600.0)
        .collect();
    let n = xs.len() as f64;
    let xbar = xs.iter().sum::<f64>() / n;
    let ybar = pts.iter().map(|p| p.1 as f64).sum::<f64>() / n;
    let sxx: f64 = xs.iter().map(|x| (x - xbar).powi(2)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let slope = xs
        .iter()
        .zip(pts)
        .map(|(x, p)| (x - xbar) * (p.1 as f64 - ybar))
        .sum::<f64>()
        / sxx;
    let y = |x: f64| (ybar + slope * (x - xbar)) as f32;
    Some((
        (pts[0].0, y(xs[0])),
        (pts[pts.len() - 1].0, y(xs[xs.len() - 1])),
        slope as f32,
    ))
}

fn chart(
    ui: &mut egui::Ui,
    plot: &Plot<'_>,
    metric: Metric,
    state: &mut UiState,
    picks: &mut Picks,
) {
    let (track, view, axis, hover) = (plot.track, plot.view, plot.axis, plot.hover);
    let v = ui.visuals().clone();
    let unit = metric.unit(view.metric_units);
    let series = |t: &Track| -> Vec<(DateTime<Utc>, f32)> {
        t.points
            .iter()
            .filter_map(|p| metric.value(p, view.metric_units).map(|v| (p.time, v)))
            .collect()
    };
    let values: Vec<(&Point, Option<f32>)> = track
        .points
        .iter()
        .map(|p| (p, metric.value(p, view.metric_units)))
        .collect();
    let mine = series(track);
    let others: Vec<(&Track, Vec<Sample>)> = plot.others.iter().map(|t| (*t, series(t))).collect();
    let fit = if state.trends {
        recent_fit(&mine)
    } else {
        None
    };
    ui.add_space(4.0);
    // Wrapped, so a long trend reading never widens the column the charts fill.
    let narrow = ui.available_width() < 460.0;
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(metric.label()).strong());
        // Each item kept whole (non-breaking spaces): a narrow window wraps between them, not
        // inside a unit ("×10⁻³ s⁻¹ /10 min" alone on a line of its own).
        let whole = |s: String| s.replace(' ', "\u{a0}");
        if !unit.is_empty() {
            ui.weak(whole(unit.to_string()));
        }
        if let (Some(lo), Some(hi)) = (
            mine.iter().map(|x| x.1).reduce(f32::min),
            mine.iter().map(|x| x.1).reduce(f32::max),
        ) {
            ui.weak(whole(format!(
                "range {lo:.d$} \u{2013} {hi:.d$}",
                d = metric.decimals()
            )));
        }
        if let Some((_, _, slope)) = fit {
            let arrow = if slope.abs() < 1e-6 {
                "\u{2192}"
            } else if slope > 0.0 {
                "\u{2197}"
            } else {
                "\u{2198}"
            };
            // Warm when it means stronger, cool when weaker.
            let ink = match metric.rising_is_stronger() {
                _ if slope.abs() < 1e-6 => NONE_INK,
                Some(up) if up == (slope > 0.0) => Color32::from_rgb(235, 120, 90),
                Some(_) => Color32::from_rgb(110, 170, 235),
                None => ui.visuals().text_color(),
            };
            ui.colored_label(
                ink,
                // "−22.2 kt/10 min", "−0.409/10 min" on a phone; "per 10 min lately" when wide.
                whole(format!(
                    "{arrow} {slope:+.d$}{}{unit}{}",
                    if unit.is_empty() { "" } else { " " },
                    if narrow {
                        "/10 min"
                    } else {
                        " per 10 min lately"
                    },
                    d = metric.decimals() + 1
                )),
            )
            .on_hover_text("Least-squares slope over its last four scans with a value");
        }
    });
    let (outer, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 120.0), plot_sense(ui));
    describe(
        &resp,
        format!("{} chart over {} scans", metric.label(), mine.len()),
    );
    let painter = ui.painter_at(outer);
    painter.rect_filled(outer, 4.0, v.extreme_bg_color);
    if mine.is_empty() && others.iter().all(|(_, s)| s.is_empty()) {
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
    // Only what is on the time axis sets the y range.
    let shown = |t: &DateTime<Utc>| *t >= axis.0 && *t <= axis.1;
    let known: Vec<f32> = mine
        .iter()
        .chain(others.iter().flat_map(|(_, s)| s.iter()))
        .filter(|(t, _)| shown(t))
        .map(|x| x.1)
        .collect();
    let known = if known.is_empty() {
        mine.iter().map(|x| x.1).collect()
    } else {
        known
    };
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
    // Time ticks: four across the axis.
    for k in 0..4 {
        let x = rect.left() + rect.width() * (k as f32 + 0.5) / 4.0;
        painter.text(
            Pos2::new(x, outer.bottom() - 2.0),
            egui::Align2::CENTER_BOTTOM,
            crate::timefmt::fmt_clock(t_of(x, axis, rect), view.tz, false),
            small.clone(),
            v.weak_text_color(),
        );
    }
    let inner = ui.painter_at(rect.expand(7.0));
    // The other tornadoes, faint, each labelled at its end.
    for (t, s) in &others {
        let col = ink(t.stats().peak_tier).gamma_multiply(0.55);
        let pts: Vec<Pos2> = s
            .iter()
            .map(|(time, val)| Pos2::new(x_of(*time, axis, rect), y_of(*val)))
            .collect();
        if pts.len() > 1 {
            inner.add(egui::Shape::line(pts.clone(), Stroke::new(1.2, col)));
        }
        for p in &pts {
            inner.circle_filled(*p, 2.0, col);
        }
        if let Some(end) = pts.last() {
            inner.text(
                *end + Vec2::new(4.0, -2.0),
                egui::Align2::LEFT_BOTTOM,
                format!("#{}", t.id),
                small.clone(),
                col,
            );
        }
    }
    // The line, broken where a scan has no value, and a dot per scan in its verdict's colour.
    let line = Stroke::new(2.0, v.strong_text_color().gamma_multiply(0.55));
    let mut run: Vec<Pos2> = Vec::new();
    for (p, val) in &values {
        match val {
            Some(val) => run.push(Pos2::new(x_of(p.time, axis, rect), y_of(*val))),
            None => {
                if run.len() > 1 {
                    inner.add(egui::Shape::line(std::mem::take(&mut run), line));
                }
                run.clear();
            }
        }
    }
    if run.len() > 1 {
        inner.add(egui::Shape::line(run, line));
    }
    if let Some(((t0, y0), (t1, y1), _)) = fit {
        inner.add(egui::Shape::dashed_line(
            &[
                Pos2::new(x_of(t0, axis, rect), y_of(y0)),
                Pos2::new(x_of(t1, axis, rect), y_of(y1)),
            ],
            Stroke::new(1.5, Color32::from_rgb(240, 200, 90)),
            4.0,
            3.0,
        ));
    }
    cursors(&inner, rect, axis, hover, view.playhead, &v);
    for (p, val) in &values {
        if let Some(val) = val {
            let at = Pos2::new(x_of(p.time, axis, rect), y_of(*val));
            let r = if hover == Some(p.time) { 5.5 } else { 3.5 };
            inner.circle_filled(at, r, ink(p.tier));
            if view.playhead == Some(p.time) {
                inner.circle_stroke(at, r + 2.5, Stroke::new(1.5, v.selection.stroke.color));
            }
        }
    }
    drag_zoom(&resp, &painter, rect, axis, state);
    if let Some(pos) = resp.hover_pos().filter(|_| state.drag_from.is_none()) {
        if let Some(p) = nearest_in_x(track, axis, rect, pos.x, 40.0) {
            picks.hovered = Some(p.time);
            if resp.clicked() {
                picks.clicked = Some(p.time);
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
            // The others at that scan, when comparing.
            for (t, s) in &others {
                if let Some((_, x)) = s.iter().find(|(time, _)| *time == p.time) {
                    lines.insert(
                        2,
                        format!("  #{}: {x:.d$} {unit}", t.id, d = metric.decimals()),
                    );
                }
            }
            tooltip(&painter, outer, at, &lines, &v);
        }
    }
    let label = format!("{} chart, {} scans", metric.label(), track.points.len());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, &label));
}

/// Pearson's correlation of two series.
fn correlation(xy: &[(f32, f32)]) -> Option<f32> {
    if xy.len() < 3 {
        return None;
    }
    let n = xy.len() as f32;
    let (mx, my) = (
        xy.iter().map(|p| p.0).sum::<f32>() / n,
        xy.iter().map(|p| p.1).sum::<f32>() / n,
    );
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (x, y) in xy {
        sxy += (x - mx) * (y - my);
        sxx += (x - mx).powi(2);
        syy += (y - my).powi(2);
    }
    (sxx > 0.0 && syy > 0.0).then(|| sxy / (sxx * syy).sqrt())
}

/// One measure against another, scan by scan, joined in time order: how they move together.
fn scatter(ui: &mut egui::Ui, plot: &Plot<'_>, state: &mut UiState, picks: &mut Picks) {
    let (track, view) = (plot.track, plot.view);
    let v = ui.visuals().clone();
    let (mx, my) = state.scatter;
    let pts: Vec<(&Point, f32, f32)> = track
        .points
        .iter()
        .filter_map(|p| {
            Some((
                p,
                mx.value(p, view.metric_units)?,
                my.value(p, view.metric_units)?,
            ))
        })
        .collect();
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("RELATIONSHIP").small().strong().weak());
        for (axis_name, m) in [("x", &mut state.scatter.0), ("y", &mut state.scatter.1)] {
            egui::ComboBox::from_id_salt(("tornado_scatter", axis_name))
                .selected_text(format!("{axis_name}: {}", m.short()))
                .show_ui(ui, |ui| {
                    for choice in Metric::ALL {
                        ui.selectable_value(m, choice, choice.label());
                    }
                });
        }
        if let Some(r) = correlation(&pts.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>()) {
            ui.weak(format!("r = {r:+.2}"))
                .on_hover_text("Pearson correlation over its scans with both");
        }
    });
    let (outer, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 200.0), Sense::click());
    describe(
        &resp,
        format!(
            "{} against {}, over {} scans",
            my.label(),
            mx.label(),
            pts.len()
        ),
    );
    let painter = ui.painter_at(outer);
    painter.rect_filled(outer, 4.0, v.extreme_bg_color);
    if pts.len() < 2 {
        painter.text(
            outer.center(),
            egui::Align2::CENTER_CENTER,
            "Fewer than two scans have both values",
            egui::FontId::proportional(12.0),
            v.weak_text_color(),
        );
        return;
    }
    let rect = Rect::from_min_max(
        outer.left_top() + Vec2::new(46.0, 10.0),
        outer.right_bottom() - Vec2::new(12.0, 26.0),
    );
    let range = |m: Metric, vals: Vec<f32>| {
        let lo = vals.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = vals.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let (flo, fhi) = m.range().unwrap_or((lo, hi));
        let (lo, hi) = (lo.min(flo), hi.max(fhi));
        let pad = ((hi - lo) * 0.08).max(0.01);
        (lo - pad, hi + pad)
    };
    let (x0, x1) = range(mx, pts.iter().map(|p| p.1).collect());
    let (y0, y1) = range(my, pts.iter().map(|p| p.2).collect());
    let at = |x: f32, y: f32| {
        Pos2::new(
            rect.left() + rect.width() * (x - x0) / (x1 - x0),
            rect.bottom() - rect.height() * (y - y0) / (y1 - y0),
        )
    };
    let small = egui::FontId::proportional(10.0);
    let grid = Stroke::new(
        1.0,
        v.widgets.noninteractive.bg_stroke.color.gamma_multiply(0.6),
    );
    for k in 0..=3 {
        let f = k as f32 / 3.0;
        let (x, y) = (x0 + (x1 - x0) * f, y0 + (y1 - y0) * f);
        let px = rect.left() + rect.width() * f;
        let py = rect.bottom() - rect.height() * f;
        painter.line_segment(
            [Pos2::new(px, rect.top()), Pos2::new(px, rect.bottom())],
            grid,
        );
        painter.line_segment(
            [Pos2::new(rect.left(), py), Pos2::new(rect.right(), py)],
            grid,
        );
        painter.text(
            Pos2::new(px, rect.bottom() + 3.0),
            egui::Align2::CENTER_TOP,
            format!("{x:.d$}", d = mx.decimals()),
            small.clone(),
            v.weak_text_color(),
        );
        painter.text(
            Pos2::new(rect.left() - 4.0, py),
            egui::Align2::RIGHT_CENTER,
            format!("{y:.d$}", d = my.decimals()),
            small.clone(),
            v.weak_text_color(),
        );
    }
    // Each axis's name inside the plot's corner, clear of the tick labels outside it.
    painter.text(
        Pos2::new(rect.right() - 4.0, rect.bottom() - 2.0),
        egui::Align2::RIGHT_BOTTOM,
        format!("{} {}", mx.short(), mx.unit(view.metric_units)),
        small.clone(),
        v.text_color(),
    );
    painter.text(
        Pos2::new(rect.left() + 4.0, rect.top()),
        egui::Align2::LEFT_TOP,
        format!("{} {}", my.short(), my.unit(view.metric_units)),
        small.clone(),
        v.text_color(),
    );
    let screen: Vec<Pos2> = pts.iter().map(|p| at(p.1, p.2)).collect();
    // Joined in time order, fading in toward the newest.
    for (i, w) in screen.windows(2).enumerate() {
        let f = (i + 1) as f32 / screen.len() as f32;
        painter.line_segment(
            [w[0], w[1]],
            Stroke::new(1.5, v.strong_text_color().gamma_multiply(0.15 + 0.5 * f)),
        );
    }
    if let [.., a, b] = screen.as_slice() {
        let d = (*b - *a).normalized();
        if d.is_finite() && d != Vec2::ZERO {
            let n = Vec2::new(-d.y, d.x);
            let mid = *a + (*b - *a) * 0.6;
            painter.add(egui::Shape::convex_polygon(
                vec![mid + d * 6.0, mid + n * 4.0, mid - n * 4.0],
                v.strong_text_color().gamma_multiply(0.7),
                Stroke::NONE,
            ));
        }
    }
    for ((p, _, _), s) in pts.iter().zip(&screen) {
        let r = if plot.hover == Some(p.time) { 6.0 } else { 4.0 };
        painter.circle_filled(*s, r, ink(p.tier));
        if view.playhead == Some(p.time) {
            painter.circle_stroke(*s, r + 3.0, Stroke::new(1.5, v.selection.stroke.color));
        }
    }
    if let Some(pos) = resp.hover_pos() {
        let near = pts
            .iter()
            .zip(&screen)
            .map(|(p, s)| (p, *s, s.distance(pos)))
            .filter(|x| x.2 <= 16.0)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some(((p, x, y), s, _)) = near {
            picks.hovered = Some(p.time);
            if resp.clicked() {
                picks.clicked = Some(p.time);
            }
            let mut lines = point_lines(p, view);
            lines.insert(
                1,
                format!(
                    "{} {x:.dx$} {}  \u{b7}  {} {y:.dy$} {}",
                    mx.short(),
                    mx.unit(view.metric_units),
                    my.short(),
                    my.unit(view.metric_units),
                    dx = mx.decimals(),
                    dy = my.decimals()
                ),
            );
            tooltip(&painter, outer, s, &lines, &v);
        }
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Relationship plot")
    });
}

fn scan_table(ui: &mut egui::Ui, plot: &Plot<'_>, state: &mut UiState, picks: &mut Picks) {
    let (track, view, hover) = (plot.track, plot.view, plot.hover);
    let speed_unit = if view.metric_units { "m/s" } else { "kt" };
    let mut order: Vec<&Point> = track.points.iter().collect();
    let key = |p: &Point, c: Column| -> f32 {
        match c {
            Column::Time => p.time.timestamp() as f32,
            Column::Verdict => p.tier.map_or(-1.0, |t| t as u8 as f32),
            Column::Score => p.score,
            Column::Shear => p.max_shear,
            Column::Vrot => p.vrot_ms.unwrap_or(-1.0),
            Column::Depth => p.depth_km,
            Column::Tilts => p.tilts as f32,
            Column::Cc => p.mean_cc.unwrap_or(2.0),
        }
    };
    let (col, desc) = state.sort;
    order.sort_by(|a, b| {
        let o = key(a, col).total_cmp(&key(b, col));
        if desc {
            o.reverse()
        } else {
            o
        }
    });
    let narrow = ui.available_width() < 460.0;
    // At a dock's width every column fits with times to the minute and tighter gaps.
    let tight = ui.available_width() < 620.0;
    let vrot = format!("Vrot {speed_unit}");
    let heading = |c: Column| -> &str {
        match c {
            Column::Time => "Scan",
            Column::Verdict => "Verdict",
            Column::Score => "Score",
            Column::Shear => "Shear ×10⁻³",
            Column::Vrot => vrot.as_str(),
            Column::Depth => "Depth km",
            Column::Tilts => "Tilts",
            Column::Cc => "Debris CC",
        }
    };
    const MEASURES: [Column; 5] = [
        Column::Shear,
        Column::Vrot,
        Column::Depth,
        Column::Tilts,
        Column::Cc,
    ];
    // Narrow, one measure beside the score, picked here, rather than a table to scroll sideways.
    let cols: Vec<Column> = if narrow {
        vec![Column::Time, Column::Verdict, Column::Score, state.measure]
    } else {
        [Column::Time, Column::Verdict, Column::Score]
            .into_iter()
            .chain(MEASURES)
            .collect()
    };
    ui.horizontal_wrapped(|ui| {
        if narrow {
            ui.weak("Showing");
            let before = state.measure;
            egui::ComboBox::from_id_salt("tornado_scan_measure")
                .selected_text(heading(state.measure))
                .show_ui(ui, |ui| {
                    for m in MEASURES {
                        ui.selectable_value(&mut state.measure, m, heading(m));
                    }
                });
            // Sorted by a measure no longer shown, it sorts by the one that is.
            if state.measure != before && state.sort.0 == before {
                state.sort.0 = state.measure;
            }
        }
        let tap = tap(ui);
        ui.weak(format!(
            "{tap} a heading to sort by it; {} a time to go to that scan.",
            tap.to_lowercase()
        ));
    });
    if narrow && MEASURES.contains(&state.sort.0) && state.sort.0 != state.measure {
        state.measure = state.sort.0;
    }
    // At a dock's width the table scrolls sideways rather than running past the column.
    egui::ScrollArea::horizontal()
        .id_salt(("tornado_scan_table_scroll", track.id))
        .show(ui, |ui| {
            egui::Grid::new(("tornado_scan_table", track.id))
                .striped(true)
                .num_columns(cols.len() + 1)
                .spacing([if tight { 9.0 } else { 12.0 }, 4.0])
                .show(ui, |ui| {
                    for &c in &cols {
                        let arrow = if state.sort.0 == c {
                            if state.sort.1 {
                                " \u{25bc}"
                            } else {
                                " \u{25b2}"
                            }
                        } else {
                            ""
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(format!("{}{arrow}", heading(c)))
                                        .small()
                                        .strong(),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            state.sort = if state.sort.0 == c {
                                (c, !state.sort.1)
                            } else {
                                // Biggest first for the measures, earliest first for time.
                                (c, c != Column::Time)
                            };
                        }
                    }
                    ui.label("");
                    ui.end_row();
                    for p in order {
                        for &c in &cols {
                            match c {
                                Column::Time => {
                                    let here = view.playhead == Some(p.time);
                                    let time = egui::RichText::new(crate::timefmt::fmt_clock(
                                        p.time, view.tz, !tight,
                                    ))
                                    .monospace();
                                    let r = ui.add(
                                        egui::Button::new(if here { time.strong() } else { time })
                                            .frame(hover == Some(p.time) || here)
                                            .small(),
                                    );
                                    if r.hovered() {
                                        picks.hovered = Some(p.time);
                                    }
                                    if r.clicked() {
                                        picks.clicked = Some(p.time);
                                    }
                                }
                                Column::Verdict => {
                                    ui.colored_label(ink(p.tier), tier_short(p.tier));
                                }
                                Column::Score => {
                                    ui.monospace(format!("{:.2}", p.score));
                                }
                                Column::Shear => {
                                    ui.monospace(format!("{:.1}", p.max_shear * 1000.0));
                                }
                                Column::Vrot => {
                                    ui.monospace(p.vrot_ms.map_or("\u{2014}".into(), |v| {
                                        format!("{:.0}", if view.metric_units { v } else { v * KT })
                                    }));
                                }
                                Column::Depth => {
                                    ui.monospace(format!("{:.1}", p.depth_km));
                                }
                                Column::Tilts => {
                                    ui.monospace(format!(
                                        "{}{}",
                                        p.tilts,
                                        if p.rooted { "" } else { " (aloft)" }
                                    ));
                                }
                                Column::Cc => {
                                    ui.monospace(
                                        p.mean_cc.map_or("\u{2014}".into(), |c| format!("{c:.2}")),
                                    );
                                }
                            }
                        }
                        if ui
                            .small_button("\u{2316}")
                            .on_hover_text("Go to this scan and centre the map on it")
                            .clicked()
                        {
                            picks.clicked = None;
                            picks.hovered = Some(p.time);
                            state.pending_center = Some((p.time, p.lon, p.lat));
                        }
                        ui.end_row();
                    }
                });
        });
}

/// The x position of `t` on `axis` across `rect`.
pub(super) fn x_of(t: DateTime<Utc>, axis: (DateTime<Utc>, DateTime<Utc>), rect: Rect) -> f32 {
    let span = (axis.1 - axis.0).num_seconds().max(1) as f32;
    rect.left() + rect.width() * (t - axis.0).num_seconds() as f32 / span
}

/// A box of text beside `at`, kept inside `bounds`.
pub(super) fn tooltip(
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

pub(super) fn point_lines(p: &Point, view: &View<'_>) -> Vec<String> {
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

#[cfg(test)]
mod review {
    use super::*;

    #[test]
    fn a_long_loop_says_so_while_it_reads() {
        let view = |loaded, wanted| View {
            site: "KTLX",
            tracks: &[],
            loaded,
            wanted,
            loop_len: wanted,
            failed: 0,
            busy: true,
            playhead: None,
            newest: None,
            tz: None,
            metric_units: false,
            markers: &[],
            towns: Towns::Ready(&[]),
            tiles: None,
        };
        assert!(big_read(&view(10, 248), Span::Loop));
        assert!(!big_read(&view(248, 248), Span::Loop), "done reading");
        assert!(!big_read(&view(10, 40), Span::Loop), "a short loop");
        assert!(!big_read(&view(3, 12), Span::Last12));
    }

    #[test]
    fn zoom_in_halves_the_span_around_the_scan_on_the_map() {
        let t = |m: i64| DateTime::from_timestamp(1_369_000_000 + m * 60, 0).unwrap();
        // Around the playhead.
        assert_eq!(zoom_in((t(0), t(40)), Some(t(20))), (t(10), t(30)));
        // Kept inside the axis near an end.
        assert_eq!(zoom_in((t(0), t(40)), Some(t(2))), (t(0), t(20)));
        // No playhead, or one outside: the middle.
        assert_eq!(zoom_in((t(0), t(40)), None), (t(10), t(30)));
        assert_eq!(zoom_in((t(0), t(40)), Some(t(90))), (t(10), t(30)));
        // Never under four minutes.
        assert_eq!(zoom_in((t(0), t(6)), Some(t(3))), (t(1), t(5)));
        assert_eq!(zoom_in((t(0), t(4)), Some(t(1))), (t(0), t(4)));
    }

    #[test]
    fn a_plot_tells_a_screen_reader_what_it_is() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let (_, resp) = ui.allocate_exact_size(Vec2::new(200.0, 80.0), Sense::click());
            describe(&resp, "Evidence score chart over 13 scans".to_owned());
        });
        let update = out
            .platform_output
            .accesskit_update
            .expect("an accessibility tree");
        assert!(
            update
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Evidence score chart over 13 scans")),
            "{:?}",
            update.nodes
        );
    }

    #[test]
    fn plots_leave_a_fingers_drag_to_the_scroll() {
        let ctx = egui::Context::default();
        let sense = |events: Vec<egui::Event>| {
            let mut got = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| got = Some(plot_sense(ui)),
            );
            got.unwrap()
        };
        assert_eq!(sense(Vec::new()), Sense::click_and_drag());
        let finger = egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase: egui::TouchPhase::Start,
            pos: Pos2::new(10.0, 10.0),
            force: None,
        };
        assert_eq!(sense(vec![finger]), Sense::click());
    }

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
        // A saved marker and a town ahead of Moore's projection from that scan, one beside it.
        let p =
            super::super::tornado_history_projection::projection(&tracks[0], playhead, 30).unwrap();
        let ahead = |km: f64, side: f64| {
            let q = crate::geo::destination_point(p.at(0.0), p.heading_deg, km);
            crate::geo::destination_point(q, p.heading_deg + 90.0, side)
        };
        let markers = vec![
            ("Home".to_string(), ahead(6.0, 0.5)),
            ("Shelter".to_string(), ahead(12.0, -9.0)),
        ];
        let c = ahead(10.0, 1.5);
        let tiles = super::super::tornado_log_window::tests::moore_tiles();
        let towns = vec![wxdata::census::Place {
            geoid: "0".into(),
            name: "Exampleton city".into(),
            population: 12_345,
            lon: c[0],
            lat: c[1],
            boundary: Vec::new(),
        }];
        let view = View {
            site: "KTLX",
            tracks: &tracks,
            loaded: read.len(),
            wanted: read.len(),
            loop_len: 248,
            failed: 0,
            busy: false,
            playhead,
            newest: tracks[0].points.last().map(|p| p.time),
            tz: None,
            metric_units: false,
            markers: &markers,
            towns: Towns::Ready(&towns),
            tiles: Some(&tiles),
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
        for (tab, h) in [
            (DetailTab::Overview, 1100),
            (DetailTab::Events, 900),
            (DetailTab::Path, 1300),
            (DetailTab::Charts, 2300),
            (DetailTab::Scans, 900),
        ] {
            state.tab = tab;
            let name = format!("tornado-history-{}.png", format!("{tab:?}").to_lowercase());
            gpu.save(&root.join(name), 780, h, |ui| {
                let mut actions = Vec::new();
                egui::Frame::window(ui.style()).show(ui, |ui| {
                    ui.set_width(760.0);
                    detail(ui, &view, &mut state, track, hover, &mut actions);
                });
            })
            .unwrap();
        }
        // At a dock's width, and a phone's sheet: the whole body, header and chips too.
        for (w, kind) in [(540, "narrow"), (380, "phone")] {
            for (tab, h) in [
                (DetailTab::Overview, 1500),
                (DetailTab::Events, 1000),
                (DetailTab::Path, 1500),
                (DetailTab::Charts, 2500),
                (DetailTab::Scans, 900),
            ] {
                state.tab = tab;
                let name = format!(
                    "tornado-history-{kind}-{}.png",
                    format!("{tab:?}").to_lowercase()
                );
                gpu.save(&root.join(name), w, h, |ui| {
                    let mut actions = Vec::new();
                    egui::Frame::window(ui.style()).show(ui, |ui| {
                        ui.set_width(w as f32 - 20.0);
                        ui.set_height(h as f32 - 30.0);
                        body(ui, &view, &mut state, &mut actions);
                    });
                })
                .unwrap();
            }
        }
        // A phone's half-height sheet: the body clipped to it, as the sheet draws it.
        for (tab, name) in [
            (DetailTab::Overview, "tornado-history-phone-sheet.png"),
            (DetailTab::Charts, "tornado-history-phone-sheet-charts.png"),
        ] {
            state.tab = tab;
            gpu.save(&root.join(name), 380, 440, |ui| {
                let mut actions = Vec::new();
                let body_rect = ui.max_rect();
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(body_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(body_rect);
                body(&mut child, &view, &mut state, &mut actions);
            })
            .unwrap();
        }
        // Partway through a long whole-loop read, which says so where a phone sees it.
        let reading = View {
            loaded: 37,
            wanted: 248,
            busy: true,
            ..view
        };
        state.tab = DetailTab::Overview;
        state.span = Span::Loop;
        gpu.save(
            &root.join("tornado-history-phone-long-read.png"),
            380,
            440,
            |ui| {
                let mut actions = Vec::new();
                body(ui, &reading, &mut state, &mut actions);
            },
        )
        .unwrap();
        // A custom count, on a phone and on the desktop.
        state.span = Span::Custom(80);
        let custom = View {
            loaded: 20,
            wanted: 80,
            ..reading
        };
        for (name, w) in [
            ("tornado-history-phone-custom.png", 380.0),
            ("tornado-history-custom.png", 760.0),
        ] {
            gpu.save(&root.join(name), w as u32, 200, |ui| {
                let mut actions = Vec::new();
                header(ui, &custom, &mut state, &mut actions);
            })
            .unwrap();
        }
    }

    /// Random taps, drags and scrolls through every tab at phone sizes: nothing may panic.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "archived KTLX volumes: a monkey test of the explorer on a phone"]
    fn monkey_on_a_phone() {
        use crate::tornado_history::{build, moore_evidence, StableIds};
        let read = moore_evidence();
        let refs: Vec<_> = read.iter().collect();
        let tracks = StableIds::default().assign(build(
            &refs,
            |_, _, _| wxdata::confirm::Confirmation::default(),
            None,
        ));
        let times: Vec<_> = tracks
            .iter()
            .flat_map(|t| t.points.iter().map(|p| p.time))
            .collect();
        let markers = vec![("Home".to_string(), [-97.5, 35.3])];
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for (w, h) in [
            (360.0, 640.0),
            (380.0, 440.0),
            (320.0, 260.0),
            (412.0, 180.0),
            (280.0, 120.0),
            (240.0, 400.0),
        ] {
            for tab in DetailTab::ALL {
                for k in 0..3 {
                    let ctx = egui::Context::default();
                    let mut state = UiState {
                        tab,
                        ..Default::default()
                    };
                    let mut down: Option<egui::Pos2> = None;
                    let mut pinch: Option<(egui::Pos2, f32)> = None;
                    for frame in 0..120 {
                        let r = rnd();
                        let pos = egui::pos2((r % w as u64) as f32, ((r >> 16) % h as u64) as f32);
                        let mut events = Vec::new();
                        let touch = |phase, p| egui::Event::Touch {
                            device_id: egui::TouchDeviceId(1),
                            id: egui::TouchId(1),
                            phase,
                            pos: p,
                            force: None,
                        };
                        // Two fingers: a pinch under way spreads or closes, and now and then ends.
                        let finger = |id: u64, phase, p| egui::Event::Touch {
                            device_id: egui::TouchDeviceId(1),
                            id: egui::TouchId(id),
                            phase,
                            pos: p,
                            force: None,
                        };
                        if let Some((c, d)) = pinch {
                            let d2: f32 = if r & 2 == 0 {
                                d * 1.25
                            } else {
                                (d * 0.8).max(2.0)
                            };
                            let phase = if (r >> 30) % 6 == 0 {
                                pinch = None;
                                egui::TouchPhase::End
                            } else {
                                pinch = Some((c, d2));
                                egui::TouchPhase::Move
                            };
                            events.push(finger(1, phase, c - egui::vec2(d2, 0.0)));
                            events.push(finger(2, phase, c + egui::vec2(d2, 0.0)));
                            events.push(egui::Event::Zoom(d2 / d));
                        } else if (r >> 44) % 6 == 0 {
                            pinch = Some((pos, 20.0));
                            events.push(finger(
                                1,
                                egui::TouchPhase::Start,
                                pos - egui::vec2(20.0, 0.0),
                            ));
                            events.push(finger(
                                2,
                                egui::TouchPhase::Start,
                                pos + egui::vec2(20.0, 0.0),
                            ));
                        } else {
                            match (r >> 40) % 5 {
                                0 | 1 => {
                                    events.push(touch(egui::TouchPhase::Start, pos));
                                    events.push(egui::Event::PointerMoved(pos));
                                    events.push(egui::Event::PointerButton {
                                        pos,
                                        button: egui::PointerButton::Primary,
                                        pressed: true,
                                        modifiers: Default::default(),
                                    });
                                    down = Some(pos);
                                }
                                2 => {
                                    if down.take().is_some() {
                                        events.push(touch(egui::TouchPhase::End, pos));
                                        events.push(egui::Event::PointerMoved(pos));
                                        events.push(egui::Event::PointerButton {
                                            pos,
                                            button: egui::PointerButton::Primary,
                                            pressed: false,
                                            modifiers: Default::default(),
                                        });
                                        events.push(egui::Event::PointerGone);
                                    }
                                }
                                3 => {
                                    events.push(touch(egui::TouchPhase::Move, pos));
                                    events.push(egui::Event::PointerMoved(pos));
                                }
                                _ => {
                                    events.push(egui::Event::MouseWheel {
                                        unit: egui::MouseWheelUnit::Point,
                                        delta: egui::vec2(
                                            0.0,
                                            if r & 1 == 0 { 80.0 } else { -80.0 },
                                        ),
                                        modifiers: Default::default(),
                                        phase: egui::TouchPhase::Move,
                                    });
                                }
                            }
                        }
                        let view = View {
                            site: "KTLX",
                            tracks: if k == 2 && frame % 30 < 10 {
                                &[]
                            } else {
                                &tracks
                            },
                            loaded: read.len(),
                            wanted: read.len() + k,
                            loop_len: 248,
                            failed: k,
                            busy: k == 1,
                            playhead: times.get((r as usize >> 3) % times.len().max(1)).copied(),
                            newest: times.last().copied(),
                            tz: if k == 1 {
                                Some(wxdata::tz::Tz::America__Chicago)
                            } else {
                                None
                            },
                            metric_units: k == 1,
                            markers: &markers,
                            towns: Towns::Ready(&[]),
                            tiles: None,
                        };
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(w, h),
                            )),
                            events,
                            time: Some(frame as f64 / 30.0),
                            ..Default::default()
                        };
                        let _ = ctx.run_ui(input, |ui| {
                            let mut actions = Vec::new();
                            body(ui, &view, &mut state, &mut actions);
                        });
                        if (r >> 50) % 40 == 0 {
                            state.tab = DetailTab::ALL[(r as usize >> 20) % DetailTab::ALL.len()];
                        }
                    }
                }
            }
        }
    }
}

//! The explorer's projected path: where the picked tornado is heading from the scan on the map,
//! drawn on its own path plot (which pans and zooms), the places it reaches and when, the towns
//! in its cone on request, and how close the projections its earlier scans would have made came
//! to where it went.

use super::tornado_history_window::{
    duration, ink, point_lines, tooltip, Action, Picks, Towns, UiState, View, KT,
};
use crate::tornado_history::Track;
pub(crate) mod map_context;

use crate::tornado_projection::{self as proj, Ahead, Projection};
use chrono::{DateTime, Utc};
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};

/// The path plot's own view: which tornado it is fitted to, and how far it is zoomed and panned
/// (km) from that fit.
#[derive(Debug, Clone, Default)]
pub(crate) struct PathView {
    track: u32,
    zoom: f32,
    pan: (f64, f64),
    /// The place hovered in the arrivals list last frame, ringed on the plot.
    hot: Option<String>,
}

/// After this long without a detection (minutes before the scan on the map), the projection is
/// called out as old.
const STALE_MIN: i64 = 10;
/// Lead-time bands the projection check is summed over (minutes).
const BANDS: [(f64, f64); 5] = [
    (0.0, 10.0),
    (10.0, 20.0),
    (20.0, 30.0),
    (30.0, 45.0),
    (45.0, 61.0),
];
const CONE_INK: Color32 = Color32::from_rgb(255, 196, 64);
const IN_PATH_INK: Color32 = Color32::from_rgb(240, 96, 80);

/// The picked tornado's projection from the scan on the map (its last scan with no playhead).
pub(crate) fn projection(
    track: &Track,
    playhead: Option<DateTime<Utc>>,
    horizon: u32,
) -> Option<Projection> {
    let base = playhead.or(track.points.last().map(|p| p.time))?;
    proj::project(track, base, horizon as f64)
}

fn speed(ms: f64, metric: bool) -> String {
    if metric {
        format!("{:.0} km/h", ms * 3.6)
    } else {
        format!("{:.0} kt", ms as f32 * KT)
    }
}

/// "in the path", or "3.2 mi NNW of the path".
fn passes(a: &proj::Arrival, p: &Projection, metric: bool) -> String {
    if a.in_cone {
        return "in the path".into();
    }
    let side = if a.cross_km > 0.0 {
        p.heading_deg + 90.0
    } else {
        p.heading_deg - 90.0
    };
    format!(
        "{} {} of the path",
        crate::geo::fmt_distance(a.cross_km.abs(), metric, 1),
        crate::geo::compass(side as f32)
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn section(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut UiState,
    track: &Track,
    hover: Option<DateTime<Utc>>,
    picks: &mut Picks,
    actions: &mut Vec<Action>,
) {
    let clock = |t: DateTime<Utc>| crate::timefmt::fmt_clock(t, view.tz, false);
    let p = projection(track, view.playhead, state.horizon);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            egui::RichText::new("PROJECTED PATH")
                .small()
                .strong()
                .weak(),
        );
        for h in proj::HORIZONS {
            if ui
                .selectable_label(state.horizon == h, format!("{h} min"))
                .clicked()
            {
                state.horizon = h;
            }
        }
        ui.checkbox(&mut state.project_on_map, "Show on map")
            .on_hover_text("Draw the cone, its times and the places it reaches on the radar map");
        if let Some(p) = &p {
            if ui
                .small_button("Centre map on it")
                .on_hover_text("Centre the map halfway along the projection")
                .clicked()
            {
                let mid = p.at(p.minutes / 2.0);
                actions.push(Action::Pan(mid[0], mid[1]));
            }
        }
    });
    let Some(p) = p else {
        ui.weak(
            "Needs two detections at least two minutes apart, up to the scan on the map, to \
             project its path.",
        );
        path_plot(ui, view, state, track, None, &[], hover, picks, actions);
        return;
    };
    // Phrases kept whole (non-breaking spaces): a phone wraps between them, never at "cone | ±28°".
    let whole = |s: String| s.replace(' ', "\u{a0}");
    ui.horizontal_wrapped(|ui| {
        ui.label(whole(format!("From the {} scan:", clock(p.from))));
        if p.stationary() {
            ui.label(egui::RichText::new("nearly stationary").strong());
        } else {
            ui.label(
                egui::RichText::new(whole(format!(
                    "toward {} ({:.0}\u{b0}) at {}",
                    crate::geo::compass(p.heading_deg as f32),
                    p.heading_deg,
                    speed(p.speed_ms, view.metric_units)
                )))
                .strong(),
            );
        }
        ui.weak(format!(
            "{}, {}",
            whole(format!("\u{b7} cone \u{b1}{:.0}\u{b0}", p.heading_sd_deg)),
            whole(format!(
                "{} wide at {} min",
                crate::geo::fmt_distance(2.0 * p.half_width_km(p.minutes), view.metric_units, 1),
                p.minutes
            ))
        ))
        .on_hover_text(format!(
            "A persistence projection: its motion fitted to its last {} detections, the newest \
             counting most, carried forward. The cone opens with how much those detections' \
             headings and speeds varied. It knows nothing of the storm's environment: a turn or \
             a new circulation will not be in it.",
            p.basis
        ));
    });
    if let Some(now) = view.playhead {
        let since = (now - p.from).num_minutes();
        if since >= STALE_MIN {
            ui.colored_label(
                Color32::from_rgb(230, 170, 80),
                format!(
                    "Not detected for {} before the scan on the map: this is where it was \
                     heading at {}, and it may have ended.",
                    duration(p.from, now),
                    clock(p.from)
                ),
            );
        }
    }
    let towns: &[wxdata::census::Place] = match view.towns {
        Towns::Ready(t) => t,
        _ => &[],
    };
    let ahead = proj::ahead(&p, view.markers, towns);
    path_plot(
        ui,
        view,
        state,
        track,
        Some(&p),
        &ahead,
        hover,
        picks,
        actions,
    );
    arrivals(ui, view, state, &p, &ahead, actions);
    ui.add_space(4.0);
    check(ui, view, state, track, &p, hover, picks);
}

/// The places ahead, soonest in the path first, and the towns lookup.
fn arrivals(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut UiState,
    p: &Projection,
    ahead: &[Ahead],
    actions: &mut Vec<Action>,
) {
    let clock = |t: DateTime<Utc>| crate::timefmt::fmt_clock(t, view.tz, false);
    state.path.hot = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("AHEAD OF IT").small().strong().weak());
        match view.towns {
            Towns::Off => {
                if ui
                    .small_button("Find towns in the path")
                    .on_hover_text(
                        "Look up the 2020 Census towns the cone touches, with their populations. \
                         This sends the cone's outline to the Census Bureau's map service, and \
                         keeps doing so for this tornado as new scans move the cone.",
                    )
                    .clicked()
                {
                    actions.push(Action::FindTowns);
                }
            }
            Towns::Pending => {
                ui.spinner();
                ui.weak("Looking up the towns in the cone\u{2026}");
            }
            Towns::Failed(e) => {
                ui.colored_label(Color32::from_rgb(230, 120, 100), "Town lookup failed")
                    .on_hover_text(e);
                if ui.small_button("Retry").clicked() {
                    actions.push(Action::FindTowns);
                }
            }
            Towns::Ready([]) => {
                ui.weak("No Census town in the cone.");
            }
            Towns::Ready(_) => {}
        }
    });
    if p.stationary() {
        ui.weak("Nearly stationary: no arrival times.");
        return;
    }
    if ahead.is_empty() {
        ui.weak(if view.markers.is_empty() {
            "Nothing ahead: save map markers, or find towns, for arrival times."
        } else {
            "No saved marker or town ahead of it within the lead time."
        });
        return;
    }
    // On a phone's sheet the earliest-to-latest window goes into the arrival's hover.
    let narrow = ui.available_width() < 460.0;
    egui::Grid::new("tornado_ahead")
        .striped(true)
        .num_columns(if narrow { 4 } else { 5 })
        .spacing([if narrow { 8.0 } else { 14.0 }, 4.0])
        .show(ui, |ui| {
            for h in ["Place", "Reaches it", "Window", "Passes", ""] {
                if narrow && h == "Window" {
                    continue;
                }
                ui.label(egui::RichText::new(h).small().strong());
            }
            ui.end_row();
            for a in ahead.iter().take(14) {
                let name = match a.population {
                    Some(pop) => format!("{} (pop. {})", a.name, super::impact::thousands(pop)),
                    None => format!("\u{2666} {}", a.name),
                };
                let r = ui.label(if a.arrival.in_cone {
                    egui::RichText::new(name).strong()
                } else {
                    egui::RichText::new(name)
                });
                let when = r.hovered();
                let window = format!(
                    "{} \u{2013} {}",
                    clock(p.time_at(a.arrival.early)),
                    clock(p.time_at(a.arrival.late.min(p.minutes * 1.5)))
                );
                let r2 = ui.label(format!(
                    "~{}  (+{:.0} min)",
                    clock(p.time_at(a.arrival.minutes)),
                    a.arrival.minutes
                ));
                let r2 = if narrow {
                    r2.on_hover_text(format!(
                        "Between {window}, from how much its speed has varied"
                    ))
                } else {
                    ui.weak(window)
                        .on_hover_text("Earliest and latest, from how much its speed has varied");
                    r2
                };
                if a.arrival.in_cone {
                    ui.colored_label(IN_PATH_INK, passes(&a.arrival, p, view.metric_units));
                } else {
                    ui.label(passes(&a.arrival, p, view.metric_units));
                }
                let b = ui
                    .small_button("\u{2316}")
                    .on_hover_text("Centre the map here");
                if b.clicked() {
                    actions.push(Action::Pan(a.at[0], a.at[1]));
                }
                if when || r2.hovered() || b.hovered() {
                    state.path.hot = Some(a.name.clone());
                }
                ui.end_row();
            }
        });
    if ahead.len() > 14 {
        ui.weak(format!("and {} more", ahead.len() - 14));
    }
}

/// The path, the projection's cone and the places ahead, north up at one scale, in km from the
/// tornado's first position. Drag to pan; ctrl+scroll or pinch to zoom; double-click to fit.
#[allow(clippy::too_many_arguments)]
fn path_plot(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut UiState,
    track: &Track,
    p: Option<&Projection>,
    ahead: &[Ahead],
    hover: Option<DateTime<Utc>>,
    picks: &mut Picks,
    actions: &mut Vec<Action>,
) {
    let clock = |t: DateTime<Utc>| crate::timefmt::fmt_clock(t, view.tz, false);
    let pv = &mut state.path;
    if pv.track != track.id || pv.zoom <= 0.0 {
        *pv = PathView {
            track: track.id,
            zoom: 1.0,
            ..Default::default()
        };
    }
    // Wrapped: at a dock's width the hint goes under the buttons.
    ui.horizontal_wrapped(|ui| {
        if ui.small_button("\u{2212}").on_hover_text("Zoom out").clicked() {
            pv.zoom = (pv.zoom / 1.5).max(0.2);
        }
        if ui.small_button("+").on_hover_text("Zoom in").clicked() {
            pv.zoom = (pv.zoom * 1.5).min(40.0);
        }
        if ui
            .small_button("Fit")
            .on_hover_text("Fit the path and the cone")
            .clicked()
        {
            pv.zoom = 1.0;
            pv.pan = (0.0, 0.0);
        }
        if super::tornado_history_window::touch(ui) {
            // A tap goes to that scan, which projects from it: what a hover shows with a mouse.
            ui.weak("tap a scan to project from it \u{b7} pinch or \u{2212} + to zoom");
        } else {
            ui.weak("drag to pan \u{b7} ctrl+scroll to zoom \u{b7} hover a past scan to see what it projected");
        }
    });
    let v = ui.visuals().clone();
    let (outer, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 280.0),
        super::tornado_history_window::plot_sense(ui),
    );
    super::tornado_history_window::describe(
        &resp,
        format!(
            "Map of signature track #{}'s path over {} scans and its projected cone",
            track.id,
            track.points.len()
        ),
    );
    let painter = ui.painter_at(outer);
    painter.rect_filled(outer, 4.0, v.extreme_bg_color);
    let Some(first) = track.points.first() else {
        return;
    };
    let kx = 111.32 * first.lat.to_radians().cos();
    let km = |q: [f64; 2]| ((q[0] - first.lon) * kx, (q[1] - first.lat) * 111.32);
    let cone: Vec<(f64, f64)> = p
        .map(|p| p.cone().into_iter().map(km).collect())
        .unwrap_or_default();
    let path: Vec<(f64, f64)> = track.points.iter().map(|q| km([q.lon, q.lat])).collect();
    let (x0, x1, y0, y1) = path.iter().chain(&cone).fold(
        (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ),
        |(a, b, c, d), (x, y)| (a.min(*x), b.max(*x), c.min(*y), d.max(*y)),
    );
    // Equal scale both ways, fitted to whichever extent fills the box first, at least 4 km
    // across, then the view's own zoom and pan.
    let rect = outer.shrink(16.0);
    let aspect = (rect.width() / rect.height()) as f64;
    let hx0 = ((x1 - x0) / 2.0).max((y1 - y0) / 2.0 * aspect).max(2.0) * 1.12;
    if resp.dragged() {
        let d = resp.drag_delta();
        let per_px = 2.0 * hx0 / pv.zoom as f64 / rect.width() as f64;
        pv.pan.0 -= d.x as f64 * per_px;
        pv.pan.1 += d.y as f64 * per_px;
    }
    if resp.hovered() {
        let z = ui.input(|i| i.zoom_delta());
        if z != 1.0 {
            pv.zoom = (pv.zoom * z).clamp(0.2, 40.0);
        }
    }
    if resp.double_clicked() {
        pv.zoom = 1.0;
        pv.pan = (0.0, 0.0);
    }
    let hx = hx0 / pv.zoom as f64;
    let hy = hx / aspect;
    let (cx, cy) = ((x0 + x1) / 2.0 + pv.pan.0, (y0 + y1) / 2.0 + pv.pan.1);
    let (x0, x1, y0, y1) = (cx - hx, cx + hx, cy - hy, cy + hy);
    let to_screen = |(x, y): (f64, f64)| {
        Pos2::new(
            rect.left() + rect.width() * ((x - x0) / (x1 - x0)) as f32,
            rect.bottom() - rect.height() * ((y - y0) / (y1 - y0)) as f32,
        )
    };
    let small = egui::FontId::proportional(10.0);
    // A scale bar in the units distances are read in, and a north arrow.
    let unit_km = if view.metric_units {
        1.0
    } else {
        crate::geo::KM_PER_MILE
    };
    let bar = [0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0]
        .into_iter()
        .find(|b| b * unit_km >= (x1 - x0) / 8.0)
        .unwrap_or(100.0);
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
        small.clone(),
        v.weak_text_color(),
    );
    painter.text(
        Pos2::new(outer.right() - 10.0, outer.top() + 6.0),
        egui::Align2::RIGHT_TOP,
        "N \u{2191}",
        egui::FontId::proportional(11.0),
        v.weak_text_color(),
    );

    // Roads and towns under it all, for where it is (see `map_context`); clear of the scale bar
    // and the north arrow.
    if let Some(tiles) = view.tiles {
        let ll = |x: f64, y: f64| (first.lon + x / kx, first.lat + y / 111.32);
        let (w, s) = ll(x0, y0);
        let (e, n) = ll(x1, y1);
        let context = map_context::gather(tiles, [w, s, e, n]);
        // Clear of the path and its time labels, the saved markers' names, the scale bar and the
        // north arrow.
        let on_screen: Vec<Pos2> = path.iter().map(|q| to_screen(*q)).collect();
        let mut keep = map_context::along(&on_screen);
        keep.extend(
            on_screen
                .iter()
                .map(|p| Rect::from_min_size(*p + Vec2::new(-40.0, -16.0), Vec2::new(80.0, 14.0))),
        );
        keep.extend(view.markers.iter().map(|(_, at)| {
            Rect::from_min_size(
                to_screen(km(*at)) + Vec2::new(-6.0, -8.0),
                Vec2::new(110.0, 16.0),
            )
        }));
        keep.push(Rect::from_min_max(
            Pos2::new(outer.left(), outer.bottom() - 20.0),
            Pos2::new(outer.left() + bar_px + 50.0, outer.bottom()),
        ));
        keep.push(Rect::from_min_max(
            Pos2::new(outer.right() - 30.0, outer.top()),
            Pos2::new(outer.right(), outer.top() + 20.0),
        ));
        map_context::paint(
            &painter,
            outer,
            &context,
            |lon, lat| to_screen(km([lon, lat])),
            &keep,
            v.text_color(),
        );
    }

    // The projection made at a hovered earlier scan, faint, to compare with where it went.
    if let Some(t) = hover.filter(|t| Some(*t) != p.map(|p| p.from)) {
        if let Some(g) = track
            .at(t)
            .and_then(|_| proj::project(track, t, state.horizon as f64))
        {
            let ring: Vec<Pos2> = g.cone().into_iter().map(|q| to_screen(km(q))).collect();
            painter.add(egui::Shape::closed_line(
                ring,
                Stroke::new(1.0, v.strong_text_color().gamma_multiply(0.35)),
            ));
            let a = to_screen(km(g.origin));
            let b = to_screen(km(g.at(g.minutes)));
            painter.add(egui::Shape::dashed_line(
                &[a, b],
                Stroke::new(1.2, v.strong_text_color().gamma_multiply(0.5)),
                4.0,
                3.0,
            ));
            painter.text(
                b + Vec2::new(4.0, 0.0),
                egui::Align2::LEFT_CENTER,
                format!("projected at {}", clock(g.from)),
                small.clone(),
                v.weak_text_color(),
            );
        }
    }

    // The cone, its centreline and its times.
    if let Some(p) = p {
        let ring: Vec<Pos2> = cone.iter().copied().map(to_screen).collect();
        painter.add(egui::Shape::convex_polygon(
            ring.clone(),
            CONE_INK.gamma_multiply(0.14),
            Stroke::NONE,
        ));
        painter.add(egui::Shape::closed_line(
            ring,
            Stroke::new(1.2, CONE_INK.gamma_multiply(0.7)),
        ));
        if !p.stationary() {
            let a = to_screen(km(p.origin));
            let b = to_screen(km(p.at(p.minutes)));
            painter.add(egui::Shape::dashed_line(
                &[a, b],
                Stroke::new(2.0, CONE_INK),
                6.0,
                4.0,
            ));
            let mut m = 5.0;
            while m <= p.minutes + 0.01 {
                let at = to_screen(km(p.at(m)));
                let labelled = (m as u32).is_multiple_of(15)
                    || (p.minutes <= 15.0 && (m as u32).is_multiple_of(5));
                painter.circle_filled(at, if labelled { 3.5 } else { 2.0 }, CONE_INK);
                if labelled {
                    text_within(
                        &painter,
                        outer,
                        at,
                        at + Vec2::new(5.0, -4.0),
                        egui::Align2::LEFT_BOTTOM,
                        clock(p.time_at(m)),
                        small.clone(),
                        CONE_INK,
                    );
                }
                m += 5.0;
            }
        }
    }

    // Places: saved markers as diamonds, towns as dots sized by population. Those in the path
    // are labelled with when.
    let mut places: Vec<(Pos2, String, Option<&Ahead>)> = Vec::new();
    for (name, at) in view.markers {
        places.push((
            to_screen(km(*at)),
            name.clone(),
            ahead
                .iter()
                .find(|a| a.population.is_none() && &a.name == name),
        ));
    }
    if let Towns::Ready(towns) = view.towns {
        for t in towns {
            let name = proj::town_name(&t.name).to_string();
            places.push((
                to_screen(km([t.lon, t.lat])),
                name.clone(),
                ahead
                    .iter()
                    .find(|a| a.population.is_some() && a.name == name),
            ));
        }
    }
    let mut drawn: Vec<Rect> = Vec::new();
    for (at, name, a) in &places {
        if !outer.contains(*at) {
            continue;
        }
        let in_path = a.is_some_and(|a| a.arrival.in_cone);
        let col = if in_path {
            IN_PATH_INK
        } else {
            v.text_color().gamma_multiply(0.75)
        };
        let is_town = a.map_or_else(
            || !view.markers.iter().any(|(n, _)| n == name),
            |a| a.population.is_some(),
        );
        if is_town {
            painter.circle_filled(*at, 3.5, col);
        } else {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    *at + Vec2::new(0.0, -5.0),
                    *at + Vec2::new(5.0, 0.0),
                    *at + Vec2::new(0.0, 5.0),
                    *at + Vec2::new(-5.0, 0.0),
                ],
                col,
                Stroke::NONE,
            ));
        }
        if state.path.hot.as_deref() == Some(name.as_str()) {
            painter.circle_stroke(*at, 9.0, Stroke::new(2.0, Color32::WHITE));
        }
        let label = match (a, p) {
            (Some(a), Some(p)) if a.arrival.in_cone => {
                format!("{name} ~{}", clock(p.time_at(a.arrival.minutes)))
            }
            _ => name.clone(),
        };
        // A label that would overlap one already drawn is left off (the hover still names it).
        let g = painter.layout_no_wrap(label, small.clone(), col);
        let r = Rect::from_min_size(*at + Vec2::new(6.0, 2.0), g.size());
        if !drawn.iter().any(|d: &Rect| d.intersects(r)) {
            drawn.push(r);
            painter.galley(r.min, g, col);
        }
    }

    // The path so far, coloured by verdict, with an arrowhead on its last leg.
    let pts: Vec<Pos2> = path.iter().copied().map(to_screen).collect();
    for (i, w) in pts.windows(2).enumerate() {
        let tier = track.points[i + 1].tier;
        painter.line_segment(
            [w[0], w[1]],
            Stroke::new(if tier.is_some() { 3.0 } else { 1.5 }, ink(tier)),
        );
    }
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
    for (q, at) in track.points.iter().zip(&pts) {
        let r = if hover == Some(q.time) { 6.0 } else { 4.0 };
        painter.circle_filled(*at, r, ink(q.tier));
        if view.playhead == Some(q.time) {
            painter.circle_stroke(*at, r + 3.0, Stroke::new(1.5, v.selection.stroke.color));
        }
    }
    if let (Some(a), Some(b)) = (track.points.first(), track.points.last()) {
        for (q, at, align) in [
            (a, pts[0], egui::Align2::RIGHT_BOTTOM),
            (b, pts[pts.len() - 1], egui::Align2::LEFT_TOP),
        ] {
            text_within(
                &painter,
                outer,
                at,
                at + if align == egui::Align2::LEFT_TOP {
                    Vec2::new(8.0, 6.0)
                } else {
                    Vec2::new(-8.0, -6.0)
                },
                align,
                clock(q.time),
                egui::FontId::proportional(10.5),
                v.text_color(),
            );
        }
    }

    // Hover: a scan first, else a place.
    if let Some(pos) = resp.hover_pos().filter(|_| !resp.dragged()) {
        let near = track
            .points
            .iter()
            .zip(&pts)
            .map(|(q, at)| (q, *at, at.distance(pos)))
            .filter(|(_, _, d)| *d <= 16.0)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((q, at, _)) = near {
            picks.hovered = Some(q.time);
            if resp.clicked() {
                picks.clicked = Some(q.time);
            }
            let mut lines = point_lines(q, view);
            if Some(q.time) != p.map(|p| p.from) {
                lines.push("the faint cone: what this scan projected".into());
            }
            tooltip(&painter, outer, at, &lines, &v);
        } else if let Some((at, name, a)) = places
            .iter()
            .filter(|(at, _, _)| at.distance(pos) <= 12.0)
            .min_by(|a, b| a.0.distance(pos).total_cmp(&b.0.distance(pos)))
        {
            let mut lines = vec![name.clone()];
            if let Some(pop) = a.and_then(|a| a.population) {
                lines.push(format!("population {}", super::impact::thousands(pop)));
            }
            match (a, p) {
                (Some(a), Some(p)) => {
                    lines.push(format!(
                        "reached ~{} ({} \u{2013} {}), {}",
                        clock(p.time_at(a.arrival.minutes)),
                        clock(p.time_at(a.arrival.early)),
                        clock(p.time_at(a.arrival.late)),
                        passes(&a.arrival, p, view.metric_units)
                    ));
                }
                _ => lines.push("not ahead of it within the lead time".into()),
            }
            lines.push("click to centre the map here".into());
            tooltip(&painter, outer, *at, &lines, &v);
            if resp.clicked() {
                let at = view
                    .markers
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, at)| *at)
                    .or_else(|| a.map(|a| a.at));
                if let Some(at) = at {
                    actions.push(Action::Pan(at[0], at[1]));
                }
            }
        }
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Tornado path and projection")
    });
}

/// How close the projections its earlier scans would have made came to where it went: a line per
/// band of lead time, and every check plotted by lead time against the miss, with the current
/// cone's edge for scale.
/// A label for the point `at`, placed at `pos` by `align` but kept inside `bounds` while the
/// point itself is in them: a narrow plot otherwise cuts the time off a scan at its edge.
#[allow(clippy::too_many_arguments)]
fn text_within(
    painter: &egui::Painter,
    bounds: Rect,
    at: Pos2,
    pos: Pos2,
    align: egui::Align2,
    text: String,
    font: egui::FontId,
    color: egui::Color32,
) {
    let galley = painter.layout_no_wrap(text, font, color);
    let mut r = align.anchor_size(pos, galley.size());
    if bounds.contains(at) {
        let inner = bounds.shrink(2.0);
        r = r.translate(Vec2::new(
            (inner.left() - r.left()).max(0.0) + (inner.right() - r.right()).min(0.0),
            (inner.top() - r.top()).max(0.0) + (inner.bottom() - r.bottom()).min(0.0),
        ));
    }
    painter.galley(r.min, galley, color);
}

fn check(
    ui: &mut egui::Ui,
    view: &View<'_>,
    state: &mut UiState,
    track: &Track,
    p: &Projection,
    hover: Option<DateTime<Utc>>,
    picks: &mut Picks,
) {
    let clock = |t: DateTime<Utc>| crate::timefmt::fmt_clock(t, view.tz, false);
    let horizon = state.horizon as f64;
    let checks = proj::hindcast(track, horizon);
    let dist = |km: f64| crate::geo::fmt_distance(km, view.metric_units, 1);
    let headline = proj::skill(&checks, 10.0..20.0).or_else(|| proj::skill(&checks, 0.0..10.0));
    let narrow = ui.available_width() < 460.0;
    let title = match headline {
        Some((_, mean, hit)) if narrow => format!(
            "Projection check: {} off, {:.0}% in the cone",
            dist(mean),
            hit * 100.0
        ),
        Some((n, mean, hit)) => format!(
            "Projection check: {} off at 10\u{2013}20 min, {:.0}% in the cone ({n})",
            dist(mean),
            hit * 100.0
        ),
        None => "Projection check: not enough of its scans yet".into(),
    };
    egui::CollapsingHeader::new(title)
        .id_salt(("tornado_projection_check", track.id))
        .default_open(false)
        .show(ui, |ui| {
            if checks.is_empty() {
                ui.weak(
                    "Once it has been projected from one scan and seen again in a later one, \
                     each projection is checked against where it went.",
                );
                return;
            }
            ui.weak(
                "Each of its scans' projections, checked against where it was in each later \
                 scan. Hover a dot to see that projection on the path plot; click to go to the \
                 scan it was made from.",
            );
            egui::Grid::new("tornado_check_bands")
                .num_columns(4)
                .spacing([14.0, 2.0])
                .show(ui, |ui| {
                    for h in ["Ahead", "Mean miss", "In the cone", "Checks"] {
                        ui.label(egui::RichText::new(h).small().strong());
                    }
                    ui.end_row();
                    for (a, b) in BANDS.iter().filter(|(a, _)| *a < horizon) {
                        if let Some((n, mean, hit)) = proj::skill(&checks, *a..*b) {
                            ui.label(format!("{a:.0}\u{2013}{:.0} min", b.min(horizon)));
                            ui.monospace(dist(mean));
                            ui.monospace(format!("{:.0}%", hit * 100.0));
                            ui.monospace(n.to_string());
                            ui.end_row();
                        }
                    }
                });
            let v = ui.visuals().clone();
            let (outer, resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 150.0), Sense::click());
            super::tornado_history_window::describe(
                &resp,
                "How far its earlier projections were from where it went".to_owned(),
            );
            let painter = ui.painter_at(outer);
            painter.rect_filled(outer, 4.0, v.extreme_bg_color);
            let rect = Rect::from_min_max(
                outer.left_top() + Vec2::new(42.0, 10.0),
                outer.right_bottom() - Vec2::new(10.0, 20.0),
            );
            let unit = if view.metric_units {
                1.0
            } else {
                crate::geo::KM_PER_MILE
            };
            let top = checks
                .iter()
                .map(|c| c.error_km)
                .chain([p.half_width_km(horizon)])
                .fold(1.0, f64::max)
                * 1.1;
            let at = |lead: f64, km: f64| {
                Pos2::new(
                    rect.left() + rect.width() * (lead / horizon) as f32,
                    rect.bottom() - rect.height() * (km / top) as f32,
                )
            };
            let small = egui::FontId::proportional(10.0);
            for k in 0..=3 {
                let km = top * k as f64 / 3.0;
                let y = at(0.0, km).y;
                painter.line_segment(
                    [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                    Stroke::new(
                        1.0,
                        v.widgets.noninteractive.bg_stroke.color.gamma_multiply(0.6),
                    ),
                );
                painter.text(
                    Pos2::new(rect.left() - 4.0, y),
                    egui::Align2::RIGHT_CENTER,
                    format!("{:.1}", km / unit),
                    small.clone(),
                    v.weak_text_color(),
                );
            }
            for k in 0..=4 {
                let lead = horizon * k as f64 / 4.0;
                painter.text(
                    Pos2::new(at(lead, 0.0).x, outer.bottom() - 2.0),
                    egui::Align2::CENTER_BOTTOM,
                    format!("{lead:.0} min"),
                    small.clone(),
                    v.weak_text_color(),
                );
            }
            painter.text(
                rect.left_top() + Vec2::new(4.0, 0.0),
                egui::Align2::LEFT_TOP,
                format!("miss, {}", if view.metric_units { "km" } else { "mi" }),
                small.clone(),
                v.text_color(),
            );
            // The current cone's edge: a miss under it landed inside.
            let edge: Vec<Pos2> = (0..=20)
                .map(|k| {
                    let lead = horizon * k as f64 / 20.0;
                    at(lead, p.half_width_km(lead))
                })
                .collect();
            painter.add(egui::Shape::dashed_line(
                &edge,
                Stroke::new(1.2, CONE_INK),
                5.0,
                4.0,
            ));
            painter.text(
                *edge.last().unwrap() + Vec2::new(-2.0, -3.0),
                egui::Align2::RIGHT_BOTTOM,
                "cone edge now",
                small.clone(),
                CONE_INK,
            );
            let dots: Vec<Pos2> = checks.iter().map(|c| at(c.lead_min, c.error_km)).collect();
            for (c, d) in checks.iter().zip(&dots) {
                let col = if c.in_cone {
                    Color32::from_rgb(110, 200, 130)
                } else {
                    Color32::from_rgb(235, 140, 80)
                };
                let r = if hover == Some(c.made_at) { 5.0 } else { 3.0 };
                painter.circle_filled(*d, r, col);
            }
            if let Some(pos) = resp.hover_pos() {
                if let Some((c, d)) = checks
                    .iter()
                    .zip(&dots)
                    .filter(|(_, d)| d.distance(pos) <= 10.0)
                    .min_by(|a, b| a.1.distance(pos).total_cmp(&b.1.distance(pos)))
                {
                    picks.hovered = Some(c.made_at);
                    if resp.clicked() {
                        picks.clicked = Some(c.made_at);
                    }
                    tooltip(
                        &painter,
                        outer,
                        *d,
                        &[
                            format!(
                                "projected at {}, checked at {} ({:.0} min ahead)",
                                clock(c.made_at),
                                clock(c.at),
                                c.lead_min
                            ),
                            format!(
                                "missed by {}, {} its cone",
                                dist(c.error_km),
                                if c.in_cone { "inside" } else { "outside" }
                            ),
                        ],
                        &v,
                    );
                }
            }
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Projection check")
            });
        });
}

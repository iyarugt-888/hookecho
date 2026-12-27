//! Phase B4's radar metadata inspector: every geometry/value fact about one clicked gate.
//!
//! The math lives in `wxdata::level2` (`BinnedSweep::inspect`, `sweep_time_range`) — this module
//! is presentation only, following `cell_window.rs`'s grouped-columns layout.

use wxdata::level2::{GateInspection, Moment};

/// Everything a click with the Gate inspector tool needs to show.
#[derive(Debug, Clone)]
pub struct GateInspectorPopup {
    pub site: Option<String>,
    /// Human-readable VCP label, e.g. "VCP 212 (Precipitation, SZ-2)" — `Volume::vcp` verbatim.
    pub vcp: String,
    pub moment: Moment,
    /// The wall-clock span this tilt's radials were actually collected over
    /// (`wxdata::level2::sweep_time_range`); `None` when the source carries no per-radial
    /// timestamps.
    pub time_range: Option<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>,
    pub inspection: GateInspection,
    /// Phase C1: every moment/geometry input a user-defined product can read, sampled at this
    /// same point — kept separate from `inspection` so the products shown here update if the
    /// saved list changes without needing another click.
    pub gate_inputs: wxdata::udp::GateInputs,
    /// Every tilt's own `gate_inputs` at this same point, low to high — what a vertical/layer
    /// user-defined-product formula (`max_vertical`, `max_layer`, …; ROADMAP_NEW C1) reduces
    /// over. A tilt this point falls outside of is simply absent, not a placeholder entry.
    pub column_inputs: Vec<wxdata::udp::GateInputs>,
    /// Where the environmental heights a formula reads came from at this site and time
    /// (`app::env_levels::EnvLevels::describe`); `None` when no matched reading exists, in which
    /// case those inputs are missing rather than substituted.
    pub environment: Option<String>,
    /// `moment` at this point in every volume the pane holds, oldest first — the loop being
    /// played, at the nearest tilt in each (see `MapView::point_series`).
    pub series: Vec<(chrono::DateTime<chrono::Utc>, Option<f32>)>,
    /// How the map draws this gate, so the inspector can say what the colour on screen is.
    pub display: MapDisplay,
}

/// How the map draws a radar gate (ROADMAP_PARITY M3.1): which value it reads and what it does
/// to it before colouring.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MapDisplay {
    /// The map reads the dealiased velocity (velocity with dealiasing on; not a TDWR).
    pub dealiased: bool,
    /// The storm motion SRV subtracts, as set: toward degrees and knots.
    pub storm_motion: Option<(f32, f32)>,
}

/// What the map shows at this gate, for velocity: which value it is, how it was derived, and the
/// value itself (m/s), or `None` when the input it needs is missing here — never another value in
/// its place. `None` for any other moment, which the map draws as the raw value.
pub(crate) fn map_shows(popup: &GateInspectorPopup) -> Option<(String, Option<f32>)> {
    if popup.moment != Moment::Velocity {
        return None;
    }
    let i = &popup.inspection;
    let (base_name, base) = if popup.display.dealiased {
        ("dealiased", i.dealiased_value)
    } else {
        ("raw", i.sample.value)
    };
    let base = base.filter(|v| v.is_finite());
    Some(match popup.display.storm_motion {
        Some((dir, kt)) => {
            // The same radial projection the radar shader subtracts.
            let ms = kt / 1.943_844;
            let (east, north) = (ms * dir.to_radians().sin(), ms * dir.to_radians().cos());
            let az = i.sample.azimuth_deg.to_radians();
            let toward = east * az.sin() + north * az.cos();
            (
                format!(
                    "SRV: {base_name} velocity − storm motion {dir:03.0}° at {kt:.0} kt \
                     (−{toward:.1} m/s along this radial)"
                ),
                base.map(|v| v - toward),
            )
        }
        None => (format!("{base_name} velocity"), base),
    })
}

pub fn show(
    ctx: &egui::Context,
    popup: &GateInspectorPopup,
    tz: Option<wxdata::tz::Tz>,
    udp_products: &[wxdata::udp::ProductDef],
    drawer: &mut crate::ui::drawer::Drawer,
) -> (bool, Option<wxdata::feature_track::FeatureKind>, bool) {
    let mut open = true;
    let mut follow = None;
    let mut inspect = false;
    // What a click here can be followed as through the loop (ROADMAP_NEW R4).
    let followable: &[(wxdata::feature_track::FeatureKind, &str, &str)] = match popup.moment {
        Moment::Velocity => &[(
            wxdata::feature_track::FeatureKind::Rotation,
            "Follow this rotation through the loop",
            "Finds the strongest cyclonic shear here on the lowest tilt and follows it forward \
             and back through the volumes the pane has decoded.",
        )],
        Moment::Reflectivity => &[
            (
                wxdata::feature_track::FeatureKind::Core,
                "Follow this core through the loop",
                "Finds the strongest reflectivity here on the lowest tilt and follows it forward \
                 and back through the volumes the pane has decoded.",
            ),
            (
                wxdata::feature_track::FeatureKind::Hail,
                "Follow this hail core",
                "Finds the largest expected hail size (MEHS, from every tilt and the day's \
                 melting level) here and follows it through the volumes the pane has decoded.",
            ),
            (
                wxdata::feature_track::FeatureKind::Bwer,
                "Follow this BWER candidate",
                "Finds a weak echo at mid levels walled in by strong echo and capped by it (a \
                 bounded weak echo region candidate) here and follows it through the volumes \
                 the pane has decoded. A candidate: check it on a cross-section.",
            ),
            (
                wxdata::feature_track::FeatureKind::Contour,
                "Follow this echo's contour",
                "Takes the contour at this gate's reflectivity (rounded down to 5 dBZ) and \
                 follows the echo inside it, by its centre and area, through the volumes the \
                 pane has decoded.",
            ),
        ],
        _ => &[],
    };
    if let Some(window) = drawer.page_sized(
        ctx,
        "Gate inspector",
        &mut open,
        false,
        440.0,
        egui::Window::new("Gate inspector")
            .id(egui::Id::new("gate_inspector"))
            .default_width((ctx.content_rect().width() - 48.0).clamp(320.0, 560.0))
            .max_height((ctx.content_rect().height() - 160.0).max(260.0))
            .vscroll(true)
            .resizable(false)
            .collapsible(false)
            .frame(
                egui::Frame::window(&ctx.style_of(ctx.theme()))
                    .fill(egui::Color32::from_rgb(17, 23, 31))
                    .corner_radius(16)
                    .inner_margin(18),
            ),
    ) {
        window.show(ctx, |ui| {
            inspect = ui
                .button("Inspect this storm")
                .on_hover_text("Measures it in each scan and keeps it on your list")
                .clicked();
            if !followable.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for (kind, what, why) in followable {
                        if ui
                            .button(*what)
                            .on_hover_text(format!(
                                "{why} Each volume's fix has a confidence, and any fix can be put \
                                 right by hand."
                            ))
                            .clicked()
                        {
                            follow = Some(*kind);
                        }
                    }
                });
                ui.add_space(4.0);
            }
            attributes(ui, popup, tz, udp_products)
        });
    }
    (open, follow, inspect)
}

/// The gate's value. Where the radar sent a value past the colour scale's end, the 8-bit display
/// binning holds the scale's end, so the transmitted value is given and the clamp said (clear-air
/// ZDR past 7.9 dB is common).
fn raw_value_text(popup: &GateInspectorPopup) -> String {
    let i = &popup.inspection;
    if i.sample.folded {
        return "Range folded".to_string();
    }
    let units = popup.moment.units();
    let (lo, hi) = popup.moment.value_range();
    if let Some(wxdata::level2::GateEncoding {
        code: wxdata::level2::GateCode::Value(v),
        ..
    }) = i.encoding
    {
        if v < lo || v > hi {
            let end = if v > hi { hi } else { lo };
            return format!("{v:.1} {units} (drawn as {end:.1}, the end of the colour scale)");
        }
    }
    opt(i.sample.value, &format!(" {units}"), 1)
}

fn opt(v: Option<f32>, unit: &str, decimals: usize) -> String {
    v.map(|x| format!("{x:.*}{unit}", decimals))
        .unwrap_or_else(|| "—".into())
}

fn value(ui: &mut egui::Ui, label: &str, value: String) {
    ui.label(egui::RichText::new(label).size(11.0).weak());
    ui.label(egui::RichText::new(value).size(15.0).strong());
    ui.add_space(5.0);
}

/// Shared with the tests below so layout changes cannot silently drop a field.
pub(crate) fn attributes(
    ui: &mut egui::Ui,
    popup: &GateInspectorPopup,
    tz: Option<wxdata::tz::Tz>,
    udp_products: &[wxdata::udp::ProductDef],
) {
    let i = &popup.inspection;
    let raw_value = raw_value_text(popup);
    let sweep_time = popup.time_range.map_or_else(
        || "—".to_string(),
        |(start, end)| {
            if (end - start).num_seconds().abs() < 30 {
                crate::timefmt::fmt_clock(start, tz, true)
            } else {
                format!(
                    "{}–{}",
                    crate::timefmt::fmt_clock(start, tz, false),
                    crate::timefmt::fmt_clock(end, tz, false)
                )
            }
        },
    );
    // The gate's *own* acquisition time, which on a live partially-swept volume is not the
    // volume's time: the wedge the antenna has not come back to yet is carrying radials from the
    // previous rotation. "Sweep time" above spans the whole tilt and so hides that; this row is
    // the per-gate half of suggestions.md §21's requirement that retained data never read as
    // newly scanned. The lag is measured against the newest radial in the tilt, because that is
    // what the user is implicitly comparing it to when they read the sweep time.
    let gate_time = i.sample.collected_ms.map_or_else(
        || "—".to_string(),
        |ms| {
            let t = chrono::DateTime::from_timestamp_millis(ms);
            let clock = t.map_or_else(|| "—".into(), |t| crate::timefmt::fmt_clock(t, tz, true));
            match (t, popup.time_range) {
                // 30 s is under one rotation in any VCP, so a lag that clears it is a real
                // generation boundary rather than the seconds a single pass takes to sweep by.
                (Some(t), Some((_, end))) if (end - t).num_seconds() >= 30 => {
                    format!("{clock} ({} s older)", (end - t).num_seconds())
                }
                _ => clock,
            }
        },
    );
    // Phase C1: each saved formula, re-evaluated fresh against this same gate every frame — so
    // editing a product in the manager updates this without needing another click.
    let udp_rows: Vec<(&str, String)> = udp_products
        .iter()
        .flat_map(|def| {
            // A column formula reads the whole column under the point with the map's rules (its
            // base is the lowest sampled level, not this tilt), so the two cannot disagree; a gate
            // formula reads this gate.
            let (value, advice) = match def.compile() {
                Ok(expr) => {
                    let v = if expr.uses_column() {
                        wxdata::udp_column::evaluate_column(&expr, &popup.column_inputs)
                    } else {
                        wxdata::udp::evaluate(&expr, &popup.gate_inputs)
                    };
                    let advice = wxdata::udp::unit_advice(&expr, &def.units);
                    let value = match v {
                        Some(v) => format!("{v:.2} {}", def.units).trim_end().to_string(),
                        None => "—".to_string(),
                    };
                    // The editor's unit and datum advice travels with the value it qualifies.
                    let value = if advice.is_empty() {
                        value
                    } else {
                        format!("{value} \u{26a0}")
                    };
                    (value, advice)
                }
                Err(e) => (format!("Error: {e}"), Vec::new()),
            };
            std::iter::once((def.name.as_str(), value))
                .chain((!advice.is_empty()).then(|| ("\u{26a0} unit advice", advice.join("; "))))
        })
        .collect();
    let mut groups: Vec<(&str, Vec<(&str, String)>)> = vec![
        (
            "POSITION",
            vec![
                (
                    "Radar site",
                    popup.site.clone().unwrap_or_else(|| "—".into()),
                ),
                ("VCP", popup.vcp.clone()),
                ("Elevation angle", format!("{:.2}°", i.elevation_deg)),
                ("Azimuth", format!("{:.1}°", i.sample.azimuth_deg)),
                ("Sweep time", sweep_time),
                ("Gate collected", gate_time),
            ],
        ),
        (
            "GEOMETRY",
            vec![
                (
                    "Unambiguous range",
                    i.unambiguous_range_km.map_or_else(
                        || "not in this data".into(),
                        |km| format!("{km:.1} km (decoded)"),
                    ),
                ),
                ("Slant range", format!("{:.2} km", i.sample.range_km)),
                ("Ground range", format!("{:.2} km", i.ground_range_km)),
                ("Beam height", format!("{:.0} ft", i.beam_height_ft)),
                (
                    "Beam top/bottom",
                    format!(
                        "{:.0} / {:.0} ft",
                        i.beam_top_bottom_ft.0, i.beam_top_bottom_ft.1
                    ),
                ),
                ("Beam width", format!("{:.2} km", i.beam_width_km)),
                ("Gate spacing", format!("{:.3} km", i.gate_interval_km)),
                ("Gate index", i.sample.gate.to_string()),
            ],
        ),
        (popup.moment.short_name(), {
            let mut rows = vec![("Raw value", raw_value)];
            // As transmitted (1008.md C3): the gate's own code, word size and decoding.
            rows.push((
                "As transmitted",
                encoding_text(i.encoding.as_ref(), popup.moment),
            ));
            if popup.moment == Moment::Velocity {
                rows.push(("Dealiased value", opt(i.dealiased_value, " m/s", 1)));
                // Decoded from the radial that wrote this row, else an estimate read off the
                // values — each under its own label, never one for the other.
                rows.push((
                    "Nyquist velocity (decoded)",
                    i.nyquist_decoded_mps
                        .map_or_else(|| "not in this data".into(), |n| format!("{n:.2} m/s")),
                ));
                if i.nyquist_decoded_mps.is_none() {
                    rows.push(("Nyquist velocity (est.)", opt(i.nyquist_mps, " m/s", 1)));
                }
                if let Some((how, v)) = map_shows(popup) {
                    rows.push((
                        "Map shows",
                        match v {
                            Some(v) => format!("{v:.1} m/s — {how}"),
                            None => format!("no value here — {how} needs a value this gate lacks"),
                        },
                    ));
                }
            }
            rows
        }),
    ];
    if !udp_rows.is_empty() {
        let mut rows = udp_rows;
        rows.push(("Column levels", popup.column_inputs.len().to_string()));
        rows.push((
            "Environment",
            popup
                .environment
                .clone()
                .unwrap_or_else(|| "none for this radar and time".into()),
        ));
        groups.push(("USER-DEFINED", rows));
    }
    let columns = if ui.available_width() >= 480.0 { 3 } else { 1 };
    for chunk in groups.chunks(columns) {
        ui.columns(columns, |cols| {
            for (col, (title, fields)) in cols.iter_mut().zip(chunk) {
                col.label(egui::RichText::new(*title).size(11.0).strong());
                col.separator();
                for (label, v) in fields {
                    value(col, label, v.clone());
                }
            }
        });
    }
    vertical_profile(ui, popup);
    time_series(ui, popup, tz);
}

/// The point's series as CSV: one row per volume, oldest first, blank where it had no value.
pub(crate) fn series_csv(
    moment: Moment,
    series: &[(chrono::DateTime<chrono::Utc>, Option<f32>)],
) -> String {
    let mut out = format!("time_utc,{}\n", moment.short_name());
    for (t, v) in series {
        out.push_str(&t.format("%Y-%m-%dT%H:%M:%SZ").to_string());
        out.push(',');
        if let Some(v) = v {
            out.push_str(&format!("{v:.3}"));
        }
        out.push('\n');
    }
    out
}

/// The displayed moment at this point across the loop the pane holds (ROADMAP_NEW C4's "time
/// series at fixed lat/lon"): a sparkline, its span and range, and the series as CSV. Only the
/// volumes this pane has loaded are in it, so a single frame shows nothing and a played loop
/// shows the loop.
fn time_series(ui: &mut egui::Ui, popup: &GateInspectorPopup, tz: Option<wxdata::tz::Tz>) {
    let s = &popup.series;
    let values: Vec<f32> = s.iter().filter_map(|(_, v)| *v).collect();
    if s.len() < 2 || values.is_empty() {
        return;
    }
    let m = popup.moment;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("TIME SERIES").size(11.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            crate::ui::csv_buttons(
                ui,
                "point-series.csv",
                "This point in every loaded volume, oldest first",
                || series_csv(m, s),
            );
        });
    });
    ui.separator();
    let (lo, hi) = values
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let (first, last) = (s[0].0, s[s.len() - 1].0);
    ui.label(format!(
        "{} over {} volumes, {}–{}: {:.1} to {:.1} {}",
        m.short_name(),
        s.len(),
        crate::timefmt::fmt_clock(first, tz, false),
        crate::timefmt::fmt_clock(last, tz, false),
        lo,
        hi,
        m.units()
    ));
    crate::theme::sparkline(ui, &values, ui.visuals().selection.bg_fill);
    let gaps = s.len() - values.len();
    if gaps > 0 {
        ui.weak(format!("{gaps} volume(s) had nothing here"));
    }
}

/// One moment's value out of a tilt's inputs, for the moments the profile shows.
fn moment_value(g: &wxdata::udp::GateInputs, m: Moment) -> Option<f32> {
    match m {
        Moment::Reflectivity => g.reflectivity,
        Moment::Velocity => g.velocity,
        Moment::SpectrumWidth => g.spectrum_width,
        Moment::DifferentialReflectivity => g.differential_reflectivity,
        Moment::SpecificDifferentialPhase => g.specific_diff_phase,
        Moment::CorrelationCoefficient => g.correlation_coefficient,
        Moment::DifferentialPhase => None,
    }
}

/// The moments the profile table shows, in column order.
const PROFILE_MOMENTS: [Moment; 6] = [
    Moment::Reflectivity,
    Moment::Velocity,
    Moment::SpectrumWidth,
    Moment::DifferentialReflectivity,
    Moment::CorrelationCoefficient,
    Moment::SpecificDifferentialPhase,
];

/// The column at this point as CSV: one row per tilt, low to high — elevation, beam height and
/// altitude, then each moment (blank where that tilt has no value here).
pub(crate) fn profile_csv(column: &[wxdata::udp::GateInputs]) -> String {
    let mut out = String::from("elevation_deg,beam_height_m,beam_altitude_m,range_km");
    for m in PROFILE_MOMENTS {
        out.push(',');
        out.push_str(m.short_name());
    }
    out.push('\n');
    let cell = |v: Option<f32>, d: usize| v.map_or(String::new(), |x| format!("{x:.d$}"));
    for g in column {
        out.push_str(&format!(
            "{},{},{},{}",
            cell(g.elevation_deg, 2),
            cell(g.beam_height_m, 0),
            cell(g.beam_altitude_m, 0),
            cell(g.range_km, 2)
        ));
        for m in PROFILE_MOMENTS {
            out.push(',');
            out.push_str(&cell(moment_value(g, m), 3));
        }
        out.push('\n');
    }
    out
}

/// Every tilt at the clicked point, low to high (ROADMAP_NEW C4's "vertical profile at point"):
/// a table of each moment against beam height, and the displayed moment drawn up the column with
/// the melting level across it when one is known. The samples were already taken for
/// user-defined products (`column_inputs`); this is where they become visible.
fn vertical_profile(ui: &mut egui::Ui, popup: &GateInspectorPopup) {
    let column = &popup.column_inputs;
    if column.len() < 2 {
        return;
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("VERTICAL PROFILE").size(11.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            crate::ui::csv_buttons(
                ui,
                "profile.csv",
                "Every tilt at this point, low to high",
                || profile_csv(column),
            );
        });
    });
    ui.separator();
    egui::Grid::new("gate_profile")
        .striped(true)
        .num_columns(2 + PROFILE_MOMENTS.len())
        .show(ui, |ui| {
            ui.strong("Tilt");
            ui.strong("Height");
            for m in PROFILE_MOMENTS {
                ui.strong(m.short_name());
            }
            ui.end_row();
            // Top of the column first, the way a sounding reads.
            for g in column.iter().rev() {
                ui.label(opt(g.elevation_deg, "°", 1));
                ui.label(opt(g.beam_height_m.map(|h| h * 3.280_84), " ft", 0));
                for m in PROFILE_MOMENTS {
                    let d = if m == Moment::CorrelationCoefficient {
                        3
                    } else {
                        1
                    };
                    ui.label(opt(moment_value(g, m), "", d));
                }
                ui.end_row();
            }
        });
    // The displayed moment up the column; reflectivity when the displayed one is not tabled.
    let m = if column
        .iter()
        .any(|g| moment_value(g, popup.moment).is_some())
    {
        popup.moment
    } else {
        Moment::Reflectivity
    };
    let pts: Vec<(f32, f32)> = column
        .iter()
        .filter_map(|g| Some((moment_value(g, m)?, g.beam_altitude_m?)))
        .collect();
    if pts.len() < 2 {
        return;
    }
    let melt = column.iter().find_map(|g| g.freezing_level_m);
    let (vlo, vhi) = pts.iter().fold((f32::MAX, f32::MIN), |(lo, hi), (v, _)| {
        (lo.min(*v), hi.max(*v))
    });
    let (vlo, vhi) = if vhi > vlo {
        (vlo, vhi)
    } else {
        (vlo - 1.0, vhi + 1.0)
    };
    let top = pts
        .iter()
        .map(|(_, h)| *h)
        .chain(melt)
        .fold(0.0f32, f32::max)
        * 1.05;
    let bottom = pts
        .iter()
        .map(|(_, h)| *h)
        .fold(f32::MAX, f32::min)
        .min(melt.unwrap_or(f32::MAX));
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 150.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    let plot = egui::Rect::from_min_max(
        rect.left_top() + egui::vec2(46.0, 6.0),
        rect.right_bottom() - egui::vec2(6.0, 16.0),
    );
    let at = |v: f32, h: f32| {
        egui::pos2(
            plot.left() + plot.width() * (v - vlo) / (vhi - vlo),
            plot.bottom() - plot.height() * (h - bottom) / (top - bottom).max(1.0),
        )
    };
    let text = ui.visuals().weak_text_color();
    let font = egui::FontId::proportional(10.0);
    if let Some(h0) = melt {
        let y = at(vlo, h0).y;
        painter.line_segment(
            [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
            egui::Stroke::new(1.0, egui::Color32::from_rgb(90, 170, 255)),
        );
        painter.text(
            egui::pos2(plot.right(), y),
            egui::Align2::RIGHT_BOTTOM,
            "0 °C",
            font.clone(),
            egui::Color32::from_rgb(90, 170, 255),
        );
    }
    let line: Vec<egui::Pos2> = pts.iter().map(|(v, h)| at(*v, *h)).collect();
    let col = ui.visuals().selection.bg_fill;
    painter.add(egui::Shape::line(line.clone(), egui::Stroke::new(1.5, col)));
    for p in line {
        painter.circle_filled(p, 2.5, col);
    }
    painter.text(
        egui::pos2(rect.left(), plot.top()),
        egui::Align2::LEFT_TOP,
        format!("{:.1} km", top / 1000.0),
        font.clone(),
        text,
    );
    painter.text(
        egui::pos2(rect.left(), plot.bottom()),
        egui::Align2::LEFT_BOTTOM,
        format!("{:.1} km", bottom / 1000.0),
        font.clone(),
        text,
    );
    painter.text(
        egui::pos2(plot.left(), rect.bottom()),
        egui::Align2::LEFT_BOTTOM,
        format!("{vlo:.1}"),
        font.clone(),
        text,
    );
    painter.text(
        egui::pos2(plot.right(), rect.bottom()),
        egui::Align2::RIGHT_BOTTOM,
        format!("{vhi:.1} {} {} (altitude MSL)", m.short_name(), m.units()),
        font,
        text,
    );
}

/// The "As transmitted" row: the source code and how it decodes, or why there is none.
fn encoding_text(e: Option<&wxdata::level2::GateEncoding>, moment: Moment) -> String {
    use wxdata::level2::GateCode;
    let Some(e) = e else {
        return if moment == Moment::SpecificDifferentialPhase {
            "derived from \u{3a6}DP, not transmitted".into()
        } else {
            "not found in the source radial".into()
        };
    };
    let what = match e.code {
        GateCode::BelowThreshold => "below threshold".to_string(),
        GateCode::RangeFolded => "range folded".to_string(),
        GateCode::Value(v) => format!("{v:.3} {}", moment.units()),
    };
    format!(
        "code {} ({}-bit, gate {}) \u{b7} scale {}, offset {} \u{2192} {what}",
        e.raw, e.word_bits, e.source_gate, e.scale, e.offset
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxdata::level2::GateSample;

    fn sample_popup(moment: Moment, folded: bool, value: Option<f32>) -> GateInspectorPopup {
        GateInspectorPopup {
            site: Some("KTLX".into()),
            vcp: "VCP 212 (Precipitation, SZ-2)".into(),
            moment,
            time_range: Some((
                chrono::DateTime::from_timestamp(1_000, 0).unwrap(),
                chrono::DateTime::from_timestamp(1_060, 0).unwrap(),
            )),
            inspection: GateInspection {
                sample: GateSample {
                    value,
                    folded,
                    azimuth_deg: 123.4,
                    range_km: 45.6,
                    gate: 182,
                    collected_ms: Some(1_050_000),
                    source_radial: None,
                },
                dealiased_value: (moment == Moment::Velocity).then_some(28.0),
                ground_range_km: 45.0,
                beam_height_ft: 6200.0,
                beam_top_bottom_ft: (7100.0, 5300.0),
                beam_width_km: 0.73,
                gate_interval_km: 0.25,
                elevation_deg: 0.5,
                nyquist_mps: (moment == Moment::Velocity).then_some(32.0),
                nyquist_decoded_mps: None,
                unambiguous_range_km: None,
                encoding: Some(wxdata::level2::GateEncoding {
                    raw: 142,
                    word_bits: 8,
                    scale: 2.0,
                    offset: 66.0,
                    code: wxdata::level2::GateCode::Value(38.0),
                    source_gate: 120,
                }),
            },
            gate_inputs: wxdata::udp::GateInputs::default(),
            column_inputs: Vec::new(),
            environment: None,
            series: Vec::new(),
            display: MapDisplay::default(),
        }
    }

    /// A value the radar sent past the colour scale is given as sent, with the clamp said; one
    /// within it is the shown value, as before.
    #[test]
    fn a_value_past_the_colour_scale_is_given_as_sent() {
        let mut p = sample_popup(Moment::DifferentialReflectivity, false, Some(7.9));
        p.inspection.encoding = Some(wxdata::level2::GateEncoding {
            raw: 702,
            word_bits: 16,
            scale: 32.0,
            offset: 418.0,
            code: wxdata::level2::GateCode::Value(8.875),
            source_gate: 120,
        });
        assert_eq!(
            raw_value_text(&p),
            "8.9 dB (drawn as 7.9, the end of the colour scale)"
        );
        p.inspection.encoding = Some(wxdata::level2::GateEncoding {
            code: wxdata::level2::GateCode::Value(-9.5),
            ..p.inspection.encoding.unwrap()
        });
        assert_eq!(
            raw_value_text(&p),
            "-9.5 dB (drawn as -7.9, the end of the colour scale)"
        );
        let within = sample_popup(Moment::Reflectivity, false, Some(38.0));
        assert_eq!(raw_value_text(&within), "38.0 dBZ");
        let folded = sample_popup(Moment::Velocity, true, None);
        assert_eq!(raw_value_text(&folded), "Range folded");
    }

    /// The inspector says what colour the map put on this gate and how it was made: the raw or
    /// dealiased velocity, or SRV from either with the storm motion along this radial taken off;
    /// a missing input leaves the map value missing, not the other value in its place.
    #[test]
    fn the_map_value_names_its_derivation() {
        let mut p = sample_popup(Moment::Velocity, true, Some(-4.0));
        p.inspection.sample.azimuth_deg = 90.0;
        let (how, v) = map_shows(&p).unwrap();
        assert_eq!((how.as_str(), v), ("raw velocity", Some(-4.0)));
        p.display.dealiased = true;
        assert_eq!(map_shows(&p).unwrap().1, Some(28.0));
        // 10 m/s toward the east, on a radial pointing east: all of it comes off.
        p.display.storm_motion = Some((90.0, 19.438_44));
        let (how, v) = map_shows(&p).unwrap();
        assert!((v.unwrap() - 18.0).abs() < 1e-3, "{v:?}");
        assert!(
            how.starts_with("SRV: dealiased velocity − storm motion 090° at 19 kt"),
            "{how}"
        );
        assert!(how.contains("−10.0 m/s along this radial"), "{how}");
        // At right angles to the motion, none of it does.
        p.inspection.sample.azimuth_deg = 0.0;
        assert!((map_shows(&p).unwrap().1.unwrap() - 28.0).abs() < 1e-3);
        // No dealiased value at this gate: SRV has nothing to start from, and says so.
        p.inspection.dealiased_value = None;
        assert_eq!(map_shows(&p).unwrap().1, None);
        // Reflectivity is drawn as it is.
        assert!(map_shows(&sample_popup(Moment::Reflectivity, false, Some(40.0))).is_none());
    }

    #[test]
    fn the_time_series_shows_the_loop_and_exports_it() {
        let t = |m: i64| chrono::DateTime::from_timestamp(1_700_000_000 + m * 60, 0).unwrap();
        let series = vec![(t(0), Some(40.0)), (t(5), None), (t(10), Some(55.0))];
        let csv = series_csv(Moment::Reflectivity, &series);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "time_utc,REF");
        assert_eq!(lines.len(), 4);
        assert!(lines[2].ends_with(','), "a gap is blank: {}", lines[2]);
        assert!(lines[3].ends_with(",55.000"));

        let ctx = egui::Context::default();
        let mut popup = sample_popup(Moment::Reflectivity, false, Some(55.0));
        popup.series = series;
        let mut labels = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 1400.0),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| attributes(ui, &popup, None, &[]));
            labels = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                    _ => None,
                })
                .collect();
        }
        assert!(labels.iter().any(|s| s == "TIME SERIES"), "{labels:?}");
        assert!(labels
            .iter()
            .any(|s| s.contains("over 3 volumes") && s.contains("40.0 to 55.0")));
        assert!(labels.iter().any(|s| s == "1 volume(s) had nothing here"));
    }

    /// Three tilts over one point, reflectivity weakening with height.
    fn column() -> Vec<wxdata::udp::GateInputs> {
        [
            (0.5, 800.0, 55.0),
            (1.5, 1_900.0, 48.0),
            (2.4, 3_000.0, 40.0),
        ]
        .into_iter()
        .map(|(e, h, z)| wxdata::udp::GateInputs {
            elevation_deg: Some(e),
            beam_height_m: Some(h),
            beam_altitude_m: Some(h + 370.0),
            range_km: Some(40.0),
            reflectivity: Some(z),
            correlation_coefficient: Some(0.97),
            freezing_level_m: Some(4_000.0),
            ..Default::default()
        })
        .collect()
    }

    #[test]
    fn the_profile_csv_has_a_row_per_tilt_and_blanks_what_is_missing() {
        let csv = profile_csv(&column());
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(
            lines[0],
            "elevation_deg,beam_height_m,beam_altitude_m,range_km,REF,VEL,SW,ZDR,CC,KDP"
        );
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[1], "0.50,800,1170,40.00,55.000,,,,0.970,");
    }

    #[test]
    fn the_vertical_profile_renders_top_of_the_column_first() {
        let ctx = egui::Context::default();
        let mut popup = sample_popup(Moment::Reflectivity, false, Some(55.0));
        popup.column_inputs = column();
        let mut labels = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 1400.0),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| attributes(ui, &popup, None, &[]));
            labels = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                    _ => None,
                })
                .collect();
        }
        assert!(labels.iter().any(|s| s == "VERTICAL PROFILE"), "{labels:?}");
        assert!(
            labels.iter().any(|s| s == "0 °C"),
            "the melting level is marked"
        );
        let pos = |want: &str| labels.iter().position(|s| s == want).unwrap();
        assert!(
            pos("2.4°") < pos("0.5°"),
            "top of the column first: {labels:?}"
        );
        // One tilt is no profile.
        popup.column_inputs.truncate(1);
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            attributes(ui, &popup, None, &[])
        });
        assert!(!output.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.job.text == "VERTICAL PROFILE")));
    }

    /// Every documented B4 field must actually reach the screen — a label present in the layout
    /// but never rendered would defeat the whole point of an inspector.
    #[test]
    fn every_geometry_and_value_field_renders() {
        let ctx = egui::Context::default();
        let popup = sample_popup(Moment::Reflectivity, false, Some(42.5));
        let mut labels = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| attributes(ui, &popup, None, &[]));
            labels = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if s.clip_rect.contains(t.pos) => {
                        Some(t.galley.job.text.clone())
                    }
                    _ => None,
                })
                .collect();
        }
        assert!(labels.iter().any(|s| s == "KTLX"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "0.50°"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "123.4°"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "45.60 km"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "45.00 km"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "6200 ft"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "7100 / 5300 ft"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "0.73 km"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "182"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "42.5 dBZ"), "{labels:?}");
    }

    /// Velocity's extra rows (dealiased value, Nyquist) must not appear for a moment they have
    /// no meaning for — showing "Dealiased value —" on a reflectivity gate would just be noise.
    #[test]
    fn dealiasing_and_nyquist_rows_are_velocity_only() {
        let ctx = egui::Context::default();
        let refl = sample_popup(Moment::Reflectivity, false, Some(42.5));
        let vel = sample_popup(Moment::Velocity, false, Some(-12.0));
        for (popup, expect_extra_rows) in [(&refl, false), (&vel, true)] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| attributes(ui, popup, None, &[]));
            let labels: Vec<String> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if s.clip_rect.contains(t.pos) => {
                        Some(t.galley.job.text.clone())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                labels.iter().any(|s| s == "Dealiased value"),
                expect_extra_rows,
                "{popup:?} -> {labels:?}"
            );
        }
    }

    /// The decoded Nyquist is shown as decoded, and the estimate only when nothing was decoded —
    /// under its own "(est.)" label; an unknown range says so instead of inventing one.
    #[test]
    fn decoded_and_estimated_nyquist_keep_their_own_labels() {
        let mut popup = sample_popup(Moment::Velocity, false, Some(-12.0));
        let labels = labels_for(&popup, &[]);
        assert!(
            labels.iter().any(|s| s == "Nyquist velocity (est.)"),
            "{labels:?}"
        );
        assert!(labels.iter().any(|s| s == "not in this data"), "{labels:?}");
        popup.inspection.nyquist_decoded_mps = Some(26.42);
        popup.inspection.unambiguous_range_km = Some(117.3);
        let labels = labels_for(&popup, &[]);
        assert!(labels.iter().any(|s| s == "26.42 m/s"), "{labels:?}");
        assert!(
            labels.iter().any(|s| s == "117.3 km (decoded)"),
            "{labels:?}"
        );
        assert!(
            !labels.iter().any(|s| s == "Nyquist velocity (est.)"),
            "no estimate beside a decoded value: {labels:?}"
        );
    }

    /// A gate carried over from the previous rotation must say how far behind it is. Without
    /// this the inspector reports the volume's time for a reading that could be a minute older,
    /// which is a position error presented as a measurement.
    #[test]
    fn a_carried_over_gate_reports_its_own_age() {
        let mut popup = sample_popup(Moment::Reflectivity, false, Some(42.5));
        // Sweep ends at t=1_060_000 ms; this gate was collected a rotation earlier.
        popup.inspection.sample.collected_ms = Some(1_060_000 - 180_000);
        let labels = labels_for(&popup, &[]);
        assert!(labels.iter().any(|s| s == "Gate collected"), "{labels:?}");
        assert!(
            labels.iter().any(|s| s.contains("(180 s older)")),
            "{labels:?}"
        );

        // A gate from the current pass must not be labelled old at all.
        popup.inspection.sample.collected_ms = Some(1_055_000);
        let fresh = labels_for(&popup, &[]);
        assert!(
            !fresh.iter().any(|s| s.contains("older")),
            "current-pass gate marked stale: {fresh:?}"
        );
    }

    /// A range-folded gate must say so instead of showing a bogus numeric reading.
    #[test]
    fn a_folded_gate_reads_folded_not_a_number() {
        let ctx = egui::Context::default();
        let popup = sample_popup(Moment::Velocity, true, None);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| attributes(ui, &popup, None, &[]));
        let labels: Vec<String> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if s.clip_rect.contains(t.pos) => {
                    Some(t.galley.job.text.clone())
                }
                _ => None,
            })
            .collect();
        assert!(labels.iter().any(|s| s == "Range folded"), "{labels:?}");
    }

    fn labels_for(popup: &GateInspectorPopup, udp: &[wxdata::udp::ProductDef]) -> Vec<String> {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| attributes(ui, popup, None, udp));
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if s.clip_rect.contains(t.pos) => {
                    Some(t.galley.job.text.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// Phase C1: a saved product shows its name and live-evaluated value, and the whole section
    /// is simply absent when nothing is saved — no empty "USER-DEFINED" heading for nothing.
    #[test]
    fn a_saved_product_evaluates_against_this_gate() {
        let mut popup = sample_popup(Moment::Reflectivity, false, Some(42.5));
        popup.gate_inputs.reflectivity = Some(42.5);
        let none: Vec<String> = labels_for(&popup, &[]);
        assert!(!none.iter().any(|s| s == "USER-DEFINED"), "{none:?}");

        let products = [wxdata::udp::ProductDef {
            id: String::new(),
            name: "Boosted REF".into(),
            units: "dBZ".into(),
            expression: "REF + 10".into(),
            range: None,
            palette: None,
        }];
        let with = labels_for(&popup, &products);
        assert!(with.iter().any(|s| s == "USER-DEFINED"), "{with:?}");
        assert!(with.iter().any(|s| s == "Boosted REF"), "{with:?}");
        assert!(with.iter().any(|s| s == "52.50 dBZ"), "{with:?}");
    }

    /// The editor's unit advice travels with the value: flagged beside it, said underneath, and
    /// the value still shown as the formula computes it (roadmaps/radar-analysis R1).
    #[test]
    fn unit_advice_is_shown_beside_a_products_value() {
        let mut popup = sample_popup(Moment::Reflectivity, false, Some(42.5));
        popup.gate_inputs.reflectivity = Some(42.5);
        let products = [wxdata::udp::ProductDef {
            id: String::new(),
            name: "Mislabelled".into(),
            units: "m/s".into(),
            expression: "REF".into(),
            range: None,
            palette: None,
        }];
        let labels = labels_for(&popup, &products);
        assert!(
            labels.iter().any(|s| s == "42.50 m/s \u{26a0}"),
            "{labels:?}"
        );
        let at = labels
            .iter()
            .position(|s| s == "\u{26a0} unit advice")
            .expect("advice row");
        assert!(labels[at + 1].starts_with("Labelled m/s"), "{labels:?}");
    }

    /// A column formula reads the column under the point, based at its lowest level — what the
    /// map's `UserColumn` cell holds — not the clicked tilt.
    #[test]
    fn a_column_product_reads_the_column_not_the_clicked_tilt() {
        let mut popup = sample_popup(Moment::Reflectivity, false, Some(42.5));
        popup.gate_inputs.reflectivity = Some(42.5); // the clicked (upper) tilt
        let level = |h: f32, z: f32| wxdata::udp::GateInputs {
            reflectivity: Some(z),
            beam_height_m: Some(h),
            ..Default::default()
        };
        // Handed over out of order: the lowest level is still the base.
        popup.column_inputs = vec![level(3000.0, 42.5), level(800.0, 30.0), level(6000.0, 55.0)];
        let products = [wxdata::udp::ProductDef {
            id: String::new(),
            name: "Growth".into(),
            units: "dB".into(),
            expression: "max_vertical(REF) - REF".into(),
            range: None,
            palette: None,
        }];
        let labels = labels_for(&popup, &products);
        assert!(
            labels.iter().any(|s| s == "25.00 dB"),
            "55 − base 30: {labels:?}"
        );
        assert!(labels.iter().any(|s| s == "3"), "three levels: {labels:?}");
        assert!(
            labels.iter().any(|s| s == "none for this radar and time"),
            "{labels:?}"
        );
    }

    /// A formula that fails to compile shows the error inline rather than silently dropping the
    /// row or panicking the popup.
    #[test]
    fn a_broken_product_shows_its_error_instead_of_a_value() {
        let popup = sample_popup(Moment::Reflectivity, false, Some(42.5));
        let products = [wxdata::udp::ProductDef {
            id: String::new(),
            name: "Broken".into(),
            units: "".into(),
            expression: "REF +".into(),
            range: None,
            palette: None,
        }];
        let labels = labels_for(&popup, &products);
        assert!(labels.iter().any(|s| s.starts_with("Error:")), "{labels:?}");
    }

    /// A formula referencing an input this gate doesn't have reads "—", the same convention
    /// every other missing value in this popup already uses. This popup's reflectivity gate has
    /// a real value (not folded), so the only "—" `attributes` can produce here is this row's.
    #[test]
    fn a_missing_input_reads_as_a_dash() {
        let popup = sample_popup(Moment::Reflectivity, false, Some(42.5));
        // sample_popup's gate_inputs is all-None by default (see `Default::default()` above).
        let products = [wxdata::udp::ProductDef {
            id: String::new(),
            name: "Needs velocity".into(),
            units: "m/s".into(),
            expression: "VEL".into(),
            range: None,
            palette: None,
        }];
        let labels = labels_for(&popup, &products);
        assert!(labels.iter().any(|s| s == "Needs velocity"), "{labels:?}");
        assert!(labels.iter().any(|s| s == "—"), "{labels:?}");
    }
}

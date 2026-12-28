//! Vertical cross-section window: a distance×height reflectivity panel reconstructed from the
//! volume's stacked tilts, colored with the reflectivity palette.

use crate::colormap::ColorTable;
use wxdata::level2::Moment;
use wxdata::xsection::CrossSection;

/// Turn a cross-section into an egui image (row 0 = top of panel), colored via `table`.
pub fn to_image(xs: &CrossSection, table: &ColorTable) -> egui::ColorImage {
    let mut buf = vec![0u8; xs.cols * xs.rows * 4];
    for r in 0..xs.rows {
        for c in 0..xs.cols {
            let rgba = xs
                .at(c, r)
                .and_then(|v| table.sample(v))
                .unwrap_or([18, 18, 18, 255]);
            buf[(r * xs.cols + c) * 4..(r * xs.cols + c) * 4 + 4].copy_from_slice(&rgba);
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([xs.cols, xs.rows], &buf)
}

/// The panel from columns ([`wxdata::columns::LineColumns::section`]): scanned with no echo is dark,
/// and what no beam passed through is hatched. A value worked out for such a place is faded into
/// the hatching, so it is never taken for one that was measured.
pub fn to_measured_image(xs: &CrossSection, table: &ColorTable) -> egui::ColorImage {
    let mut buf = Vec::with_capacity(xs.cols * xs.rows * 4);
    for r in 0..xs.rows {
        for c in 0..xs.cols {
            let color = match xs.at(c, r) {
                Some(v) if xs.is_covered(c, r) => table.sample(v).unwrap_or([18, 18, 18, 255]),
                None if xs.is_covered(c, r) => [18, 18, 18, 255],
                Some(v) if (c + r) % 8 >= 2 => {
                    let v = table.sample(v).unwrap_or([18, 18, 18, 255]);
                    [0, 1, 2, 3]
                        .map(|k| ((u16::from(v[k]) * 3 + [38, 40, 46, 255][k] * 2) / 5) as u8)
                }
                _ if (c + r) % 8 < 2 => [66, 70, 80, 255],
                _ => [38, 40, 46, 255],
            };
            buf.extend_from_slice(&color);
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([xs.cols, xs.rows], &buf)
}

/// The same panel to lay over a scene: what no beam passed through is clear, scanned with no echo a
/// light shade, and a worked-out value half clear.
pub fn to_face_image(xs: &CrossSection, table: &ColorTable) -> egui::ColorImage {
    let mut buf = Vec::with_capacity(xs.cols * xs.rows * 4);
    for r in 0..xs.rows {
        for c in 0..xs.cols {
            let mut color = [18, 18, 18, 80];
            match xs.at(c, r) {
                Some(v) => {
                    color = table.sample(v).unwrap_or(color);
                    if !xs.is_covered(c, r) {
                        color[3] /= 2;
                    }
                }
                None if xs.is_covered(c, r) => {}
                None => color[3] = 0,
            }
            buf.extend_from_slice(&color);
        }
    }
    egui::ColorImage::from_rgba_unmultiplied([xs.cols, xs.rows], &buf)
}

/// Draw each tilt's beam-centre curve over the already-rendered panel `rect` (ROADMAP_NEW C3 /
/// suggestions.md §3.2). `xs.beam_lines` is radar-relative geometry already computed alongside the
/// reflectivity grid — this only maps it onto the same pixels the image was stretched to.
pub fn draw_beam_rise(ui: &egui::Ui, rect: egui::Rect, xs: &CrossSection) {
    let painter = ui.painter();
    // A handful of fixed hues cycled by tilt index rather than one flat color: with several tilts
    // in frame (a full VCP can be a dozen-plus), telling "which line is which" apart needs some
    // differentiation, but a full rainbow would fight the reflectivity palette underneath it for
    // attention. Muted and desaturated on purpose.
    const HUES: [egui::Color32; 6] = [
        egui::Color32::from_rgb(255, 255, 255),
        egui::Color32::from_rgb(255, 210, 120),
        egui::Color32::from_rgb(140, 210, 255),
        egui::Color32::from_rgb(200, 160, 255),
        egui::Color32::from_rgb(160, 255, 200),
        egui::Color32::from_rgb(255, 160, 190),
    ];
    let cols = xs.cols.max(2) as f32;
    for (i, line) in xs.beam_lines.iter().enumerate() {
        let color = HUES[i % HUES.len()].gamma_multiply(0.45);
        let stroke = egui::Stroke::new(1.0, color);
        // Break the polyline at every gap (the beam left the panel, or hasn't reached it yet)
        // rather than joining across one — a straight line spanning a None run would draw a false
        // segment that never corresponds to this tilt's actual geometry in that gap.
        let mut segment: Vec<egui::Pos2> = Vec::new();
        let flush = |segment: &mut Vec<egui::Pos2>| {
            if segment.len() >= 2 {
                painter.line(segment.clone(), stroke);
            }
            segment.clear();
        };
        for (col, h) in line.height_km.iter().enumerate() {
            match h {
                Some(h) => {
                    let x = rect.left() + rect.width() * col as f32 / (cols - 1.0);
                    let frac_from_top =
                        1.0 - (h / xs.max_height_km.max(f32::EPSILON)).clamp(0.0, 1.0);
                    let y = rect.top() + rect.height() * frac_from_top;
                    segment.push(egui::pos2(x, y));
                }
                None => flush(&mut segment),
            }
        }
        flush(&mut segment);
    }
    if !xs.beam_lines.is_empty() {
        // A small color-coded legend along the panel's top-right — one label per tilt, in the
        // same color as its line, rather than plain text that would need its own key.
        let mut x = rect.right() - 6.0;
        let y = rect.top() + 4.0;
        for (i, line) in xs.beam_lines.iter().enumerate().rev() {
            let color = HUES[i % HUES.len()];
            let label = format!("{:.1}°", line.elevation_deg);
            let galley = ui
                .painter()
                .layout_no_wrap(label, egui::FontId::proportional(9.5), color);
            x -= galley.size().x;
            painter.galley(egui::pos2(x, y), galley, color);
            x -= 6.0;
        }
    }
}

/// The line's exact edits: the page fills in what it is now, and writes back a new bearing or
/// length and one-shot requests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct XsControls {
    pub bearing_deg: f64,
    pub length_km: f64,
    /// Requested slide this frame, km to the right of A→B.
    pub slide_km: f64,
    pub radial: bool,
    pub swap: bool,
}

/// A column product whose value is a height (roadmaps/radar-analysis R3), sampled along the cut
/// the way the ground is: at each point, the height the map's column reduction found there,
/// above the antenna (the panel's own datum). One number per map cell, drawn as a line over
/// the measured gates, never as one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ColumnHeightLine {
    /// Its name, what it is and the volume it was built from, for the caption.
    pub label: String,
    /// Evenly spaced from A to B, km above the antenna; `None` where the column has no value.
    pub above_antenna_km: Vec<Option<f32>>,
}

/// The colour a column product's height is drawn in: clear of the reflectivity palette's greens,
/// yellows and reds, the beam-rise hues and the ground's brown.
pub(crate) const COLUMN_LINE: egui::Color32 = egui::Color32::from_rgb(90, 230, 255);

/// Where a column product's height is drawn on a panel `rect` whose top is `top_km` above the
/// antenna: one run of points per stretch with a value, broken wherever the column has none or
/// its height is off the panel (below the antenna or above the top), never drawn along an edge.
fn column_height_runs(
    rect: egui::Rect,
    top_km: f32,
    line: &ColumnHeightLine,
) -> Vec<Vec<egui::Pos2>> {
    let n = line.above_antenna_km.len();
    let top = top_km.max(f32::EPSILON);
    let mut runs = vec![Vec::new()];
    for (i, h) in line.above_antenna_km.iter().enumerate() {
        match h {
            Some(h) if n > 1 && (0.0..=top).contains(h) => {
                let x = rect.left() + rect.width() * i as f32 / (n - 1) as f32;
                let y = rect.bottom() - h / top * rect.height();
                runs.last_mut().unwrap().push(egui::pos2(x, y));
            }
            _ if runs.last().is_some_and(|r| !r.is_empty()) => runs.push(Vec::new()),
            _ => {}
        }
    }
    runs.retain(|r| !r.is_empty());
    runs
}

/// Draw a column product's height along the cut over the panel `rect`, with its caption along
/// the panel's bottom.
pub fn draw_column_height(
    ui: &egui::Ui,
    rect: egui::Rect,
    xs: &CrossSection,
    line: &ColumnHeightLine,
) {
    let painter = ui.painter_at(rect);
    for run in column_height_runs(rect, xs.max_height_km, line) {
        if let [p] = run.as_slice() {
            painter.circle_filled(*p, 2.0, COLUMN_LINE);
            continue;
        }
        painter.add(egui::Shape::line(
            run.clone(),
            egui::Stroke::new(3.5, egui::Color32::from_black_alpha(200)),
        ));
        painter.add(egui::Shape::line(run, egui::Stroke::new(1.8, COLUMN_LINE)));
    }
    // On a dark backing: over a storm core the caption would otherwise vanish into the gates.
    let galley = painter.layout(
        line.label.clone(),
        egui::FontId::proportional(10.0),
        COLUMN_LINE,
        rect.width() - 8.0,
    );
    let at = rect.left_bottom() + egui::vec2(4.0, -14.0 - galley.size().y);
    painter.rect_filled(
        egui::Rect::from_min_size(at, galley.size()).expand(2.0),
        2.0,
        egui::Color32::from_black_alpha(190),
    );
    painter.galley(at, galley, COLUMN_LINE);
}

/// Ground height along the cut (ROADMAP_PARITY M3.6): evenly spaced samples from A to B, metres
/// MSL, `None` where the terrain is not here; the grid's resolution; and whether more is on its
/// way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroundProfile {
    pub msl_m: Vec<Option<f32>>,
    pub resolution_m: Option<f64>,
    pub loading: bool,
}

impl GroundProfile {
    /// The ground `along_km` from A on a cut `length_km` long, metres MSL, from the nearest
    /// sample.
    pub fn at(&self, along_km: f64, length_km: f64) -> Option<f64> {
        let n = self.msl_m.len();
        if n == 0 || length_km <= 0.0 {
            return None;
        }
        let i = ((along_km / length_km).clamp(0.0, 1.0) * (n - 1) as f64).round() as usize;
        self.msl_m[i].map(f64::from)
    }
}

/// One end of the cross-section ruler: where it is on the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RulerEnd {
    /// Distance along the cut from A, km.
    pub along_km: f64,
    /// Height above the radar antenna, km (the panel's own axis).
    pub above_antenna_km: f64,
}

/// What the ruler measures (ROADMAP_PARITY M3.6).
#[derive(Clone, Debug, PartialEq)]
pub struct RulerReading {
    /// Ground distance between the ends along the cut, km.
    pub horizontal_km: f64,
    /// Height of the second end over the first, km.
    pub vertical_km: f64,
    /// Straight-line distance between them, km (flat over the span; the panel's heights already
    /// carry the earth's curvature through the beam model).
    pub slant_km: f64,
    /// Per end: height above the antenna, height above MSL when the antenna's is known, and the
    /// sampled value with whether a beam actually passes there.
    pub ends: [(f64, Option<f64>, Option<f32>, bool); 2],
    /// Per end: the ground there, km MSL, when known; and the terrain grid and whether it is
    /// still loading, for the text.
    pub ground_km: [Option<f64>; 2],
    pub ground_resolution_m: Option<f64>,
    pub ground_loading: bool,
}

/// The panel cell under a position, clamped to the panel.
fn cell_at(xs: &CrossSection, along_km: f64, above_km: f64) -> (usize, usize) {
    let cols = xs.cols.max(2) - 1;
    let rows = xs.rows.max(2) - 1;
    let col = (along_km / xs.length_km.max(1e-9) * cols as f64)
        .round()
        .clamp(0.0, cols as f64) as usize;
    let row = ((1.0 - above_km / f64::from(xs.max_height_km).max(1e-9)) * rows as f64)
        .round()
        .clamp(0.0, rows as f64) as usize;
    (col, row)
}

/// Measure between two points on the panel. `zero` is the panel's own zero at each, km above the
/// antenna.
pub fn ruler_reading(
    xs: &CrossSection,
    ends: [RulerEnd; 2],
    zero: [f64; 2],
    antenna_msl_km: Option<f64>,
    ground: &GroundProfile,
) -> RulerReading {
    let ground_at = |e: RulerEnd| ground.at(e.along_km, xs.length_km).map(|m| m / 1000.0);
    let horizontal_km = (ends[1].along_km - ends[0].along_km).abs();
    let vertical_km = ends[1].above_antenna_km - ends[0].above_antenna_km;
    let end = |e: RulerEnd, zero: f64| {
        let (c, r) = cell_at(xs, e.along_km, e.above_antenna_km - zero);
        (
            e.above_antenna_km,
            antenna_msl_km.map(|a| a + e.above_antenna_km),
            xs.at(c, r),
            xs.is_covered(c, r),
        )
    };
    RulerReading {
        horizontal_km,
        vertical_km,
        slant_km: horizontal_km.hypot(vertical_km),
        ends: [end(ends[0], zero[0]), end(ends[1], zero[1])],
        ground_km: [ground_at(ends[0]), ground_at(ends[1])],
        ground_resolution_m: ground.resolution_m,
        ground_loading: ground.loading,
    }
}

/// The ruler's reading as lines a person reads.
pub fn ruler_text(r: &RulerReading, moment: Moment) -> Vec<String> {
    let mut lines = vec![format!(
        "Ruler: {:.1} km across \u{b7} {:+.1} km up \u{b7} {:.1} km straight",
        r.horizontal_km, r.vertical_km, r.slant_km
    )];
    for ((name, (above, msl, value, covered)), ground) in
        ["1", "2"].iter().zip(&r.ends).zip(&r.ground_km)
    {
        let mut l = format!("{name}: {above:.1} km above the radar");
        match msl {
            Some(m) => l.push_str(&format!(" ({m:.1} km MSL)")),
            None => l.push_str(" (MSL unknown: no site altitude)"),
        }
        match (msl, ground) {
            (Some(m), Some(g)) => l.push_str(&format!(
                " \u{b7} {:.1} km above the ground (terrain on a {:.0} m grid)",
                m - g,
                r.ground_resolution_m.unwrap_or(f64::NAN)
            )),
            _ if r.ground_loading => l.push_str(" \u{b7} ground loading"),
            _ => l.push_str(" \u{b7} ground level here unknown: no terrain data"),
        }
        match value {
            Some(v) if *covered => l.push_str(&format!(" \u{b7} {v:.1} {}", moment.units())),
            Some(v) => l.push_str(&format!(
                " \u{b7} {v:.1} {} (held over from the nearest beam, not sampled here)",
                moment.units()
            )),
            None => l.push_str(" \u{b7} no beam here"),
        }
        lines.push(l);
    }
    lines
}

/// The share of the panel's cells inside real beam coverage.
pub fn covered_fraction(xs: &CrossSection) -> f32 {
    let total = xs.cols * xs.rows;
    if total == 0 {
        return 0.0;
    }
    let covered = (0..xs.rows)
        .flat_map(|r| (0..xs.cols).map(move |c| (c, r)))
        .filter(|&(c, r)| xs.is_covered(c, r))
        .count();
    covered as f32 / total as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxdata::level2::BinnedSweep;

    /// A column height sits on the panel's own axis, km above the antenna; a missing column, a
    /// height under the antenna or over the panel's top breaks the line instead of pinning it
    /// to an edge (roadmaps/radar-analysis R3).
    #[test]
    fn a_column_height_line_breaks_off_the_panel() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 200.0));
        let line = ColumnHeightLine {
            label: String::new(),
            above_antenna_km: vec![
                Some(5.0),
                Some(10.0),
                None,
                Some(2.5),
                Some(25.0),
                Some(-0.1),
                Some(0.0),
            ],
        };
        let runs = column_height_runs(rect, 20.0, &line);
        let x = |i: f32| i * 100.0 / 6.0;
        assert_eq!(
            runs,
            vec![
                vec![egui::pos2(0.0, 150.0), egui::pos2(x(1.0), 100.0)],
                vec![egui::pos2(x(3.0), 175.0)],
                vec![egui::pos2(100.0, 200.0)],
            ]
        );
        let empty = ColumnHeightLine {
            above_antenna_km: vec![None, Some(30.0)],
            ..line
        };
        assert!(column_height_runs(rect, 20.0, &empty).is_empty());
    }

    /// A synthetic storm at eight tilts of a standard VCP: a 60 dBZ core 60 km east of the radar,
    /// falling off 1 dBZ per km from it and 4 dBZ per km of height above 8 km, so the section has
    /// a core, an anvil-shaped top and the beam gaps between the upper tilts.
    fn storm_volume() -> Vec<BinnedSweep> {
        let (az_bins, gate_count) = (360usize, 600usize);
        let (first_gate_km, gate_interval_km) = (2.125f32, 0.25f32);
        let (vmin, vmax) = (-32.0f32, 95.0f32);
        [0.5f32, 1.5, 2.4, 3.4, 4.3, 6.0, 9.9, 14.6]
            .into_iter()
            .map(|elevation_deg| {
                let mut data = vec![0u8; az_bins * gate_count];
                for az in 0..az_bins {
                    let th = (az as f32 + 0.5).to_radians();
                    for g in 0..gate_count {
                        let r = first_gate_km + g as f32 * gate_interval_km;
                        let (x, y) = (r * th.sin(), r * th.cos());
                        let h =
                            r * elevation_deg.to_radians().sin() + r * r / (2.0 * 1.21 * 6371.0);
                        let d = ((x - 60.0).powi(2) + y.powi(2)).sqrt();
                        let dbz = 60.0 - d - (h - 8.0).max(0.0) * 4.0;
                        if dbz >= 5.0 {
                            data[az * gate_count + g] =
                                (2.0 + (dbz - vmin) / (vmax - vmin) * 253.0).round() as u8;
                        }
                    }
                }
                BinnedSweep {
                    moment: Moment::Reflectivity,
                    az_bins,
                    gate_count,
                    data,
                    first_gate_km,
                    gate_interval_km,
                    radar_lat: 35.0,
                    radar_lon: -97.0,
                    elevation_deg,
                    value_min: vmin,
                    value_max: vmax,
                    ..Default::default()
                }
            })
            .collect()
    }

    /// Golden check of the cross-section panel (ROADMAP_2 §8.3): the reconstruction and its
    /// colouring, west to east through the storm core. CPU-only, so it runs everywhere; per-channel
    /// delta ≤ 8 on ≤ 0.5% of pixels absorbs floating-point differences between platforms. A
    /// missing golden is written in place and the test fails, so a new one is looked at before it
    /// is checked in.
    /// The ruler measures between two panel points: distance across and up, straight-line, each
    /// end's height above the radar and above sea level, and the value the panel holds there —
    /// saying when it is held over rather than sampled, and that ground level is not known.
    #[test]
    fn the_ruler_reads_distances_both_datums_and_the_panel_value() {
        let sweeps = storm_volume();
        let xs = wxdata::xsection::build(&sweeps, (-97.22, 35.0), (-95.8, 35.0), 300, 120, 18.0)
            .expect("sweeps");
        let a = RulerEnd {
            along_km: 20.0,
            above_antenna_km: 1.0,
        };
        let b = RulerEnd {
            along_km: 50.0,
            above_antenna_km: 5.0,
        };
        let r = ruler_reading(&xs, [a, b], [0.0; 2], Some(0.37), &GroundProfile::default());
        assert!((r.horizontal_km - 30.0).abs() < 1e-9);
        assert!((r.vertical_km - 4.0).abs() < 1e-9);
        assert!((r.slant_km - 30.265_5).abs() < 1e-3, "{}", r.slant_km);
        assert!(
            (r.ends[1].1.unwrap() - 5.37).abs() < 1e-9,
            "MSL = antenna + above it"
        );
        // The value is the panel's own at that cell.
        let (c, row) = cell_at(&xs, b.along_km, b.above_antenna_km);
        assert_eq!(r.ends[1].2, xs.at(c, row));
        assert_eq!(r.ends[1].3, xs.is_covered(c, row));
        // Measured either way round, the distances are the same and the climb flips.
        let back = ruler_reading(&xs, [b, a], [0.0; 2], Some(0.37), &GroundProfile::default());
        assert_eq!(back.horizontal_km, r.horizontal_km);
        assert_eq!(back.vertical_km, -r.vertical_km);
        let text = ruler_text(
            &ruler_reading(&xs, [a, b], [0.0; 2], None, &GroundProfile::default()),
            Moment::Reflectivity,
        );
        assert!(
            text[0].starts_with("Ruler: 30.0 km across \u{b7} +4.0 km up"),
            "{text:?}"
        );
        assert!(text[1].contains("MSL unknown"), "{text:?}");
        assert!(text[1].contains("no terrain data"), "{text:?}");
        // With terrain along the cut: the end 50 km along stands 5.37 km MSL over 0.45 km ground.
        let ground = GroundProfile {
            msl_m: vec![Some(450.0); 11],
            resolution_m: Some(62.0),
            loading: false,
        };
        let with = ruler_text(
            &ruler_reading(&xs, [a, b], [0.0; 2], Some(0.37), &ground),
            Moment::Reflectivity,
        );
        assert!(
            with[2].contains("4.9 km above the ground (terrain on a 62 m grid)"),
            "{with:?}"
        );
        let loading = GroundProfile {
            loading: true,
            ..Default::default()
        };
        let l = ruler_text(
            &ruler_reading(&xs, [a, b], [0.0; 2], Some(0.37), &loading),
            Moment::Reflectivity,
        );
        assert!(l[1].contains("ground loading"), "{l:?}");
    }

    #[test]
    fn cross_section_matches_its_golden() {
        let sweeps = storm_volume();
        // 1° of longitude at 35°N is ~91 km: from 20 km west of the radar to ~110 km east.
        let xs = wxdata::xsection::build(&sweeps, (-97.22, 35.0), (-95.8, 35.0), 300, 120, 18.0)
            .expect("sweeps");
        let img = to_image(&xs, crate::colormap::default_table(Moment::Reflectivity));
        let actual: Vec<u8> = img.pixels.iter().flat_map(|p| p.to_array()).collect();
        let (w, h) = (xs.cols as u32, xs.rows as u32);

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let golden = dir.join("tests/golden/xsection_storm.png");
        if !golden.exists() {
            image::save_buffer(&golden, &actual, w, h, image::ColorType::Rgba8).unwrap();
            panic!(
                "wrote a new golden to {}; look at it, then check it in",
                golden.display()
            );
        }
        let expected = image::open(&golden).expect("decode golden").to_rgba8();
        assert_eq!((expected.width(), expected.height()), (w, h));
        let bad = expected
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(actual.as_chunks::<4>().0)
            .filter(|(e, a)| e.iter().zip(a.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
            .count();
        if bad * 200 > (w * h) as usize {
            let dump = dir.join("../../target/xsection_storm_actual.png");
            let _ = image::save_buffer(&dump, &actual, w, h, image::ColorType::Rgba8);
            panic!(
                "cross-section golden: {bad} pixels off; actual at {}",
                dump.display()
            );
        }
    }
}

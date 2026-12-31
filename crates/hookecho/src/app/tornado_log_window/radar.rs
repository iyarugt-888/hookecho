//! A logged verdict as the radar saw it: its scan's lowest tilt around the verdict, as
//! reflectivity, velocity and correlation coefficient, side by side. The evidence in pictures:
//! the hook and its debris ball, the couplet's inbound and outbound pair, the CC drop where debris
//! is lofted.
//!
//! Nothing is stored: the log keeps numbers, and the picture is made when it is asked for, from
//! the scan (already decoded, on disk, or downloaded again from the archive), so it works for
//! every verdict the log holds, live or read back.

use wxdata::level2::{self, BinnedSweep, Moment, Scan};

/// Half the width of what a panel shows (km): a couplet and its debris, with the hook around it.
pub(crate) const HALF_KM: f64 = 8.0;
/// Pixels across a panel's image.
pub(crate) const PX: usize = 128;
/// The tilts a moment is looked for on, lowest first: a split cut's lowest has no velocity.
const TILTS: usize = 4;

/// The moments shown, in order.
pub(crate) const MOMENTS: [Moment; 3] = [
    Moment::Reflectivity,
    Moment::Velocity,
    Moment::CorrelationCoefficient,
];

/// Which verdict a picture is of.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Key {
    pub site: String,
    pub volume: String,
    pub time: chrono::DateTime<chrono::Utc>,
    pub lon: f64,
    pub lat: f64,
}

/// One moment's picture.
#[derive(Debug, Clone)]
pub(crate) struct Panel {
    pub moment: Moment,
    pub elevation: f32,
    /// `PX` × `PX` RGBA, north up.
    pub rgba: Vec<u8>,
    /// What it shows at the verdict, in words: the strongest echo, the strongest inbound and outbound, the
    /// lowest CC, within a couple of kilometres.
    pub reading: String,
}

/// The panels for a verdict at `lon, lat` in `scan`: each moment on the lowest tilt that has it,
/// coloured by `tables` (in [`MOMENTS`] order). A moment the scan lacks is left out.
pub(crate) fn render(
    scan: &Scan,
    lon: f64,
    lat: f64,
    tables: &[crate::colormap::ColorTable; 3],
) -> Vec<Panel> {
    let elevations = level2::elevation_angles(scan);
    MOMENTS
        .iter()
        .zip(tables)
        .filter_map(|(&moment, table)| {
            let sweep = (0..elevations.len().min(TILTS)).find_map(|tilt| {
                level2::bin_scan_opts(scan, moment, tilt, moment == Moment::Velocity)
                    .ok()
                    .filter(|s| s.data.iter().any(|&c| c >= 2))
            })?;
            Some(paint(&sweep, moment, lon, lat, table))
        })
        .collect()
}

/// The ground position of a panel's pixel centre.
fn pixel_lonlat(lon: f64, lat: f64, i: usize, j: usize) -> (f64, f64) {
    let step = 2.0 * HALF_KM / PX as f64;
    let east = (i as f64 + 0.5) * step - HALF_KM;
    let north = HALF_KM - (j as f64 + 0.5) * step;
    (
        lon + east / (111.32 * lat.to_radians().cos()),
        lat + north / 110.57,
    )
}

fn paint(
    sweep: &BinnedSweep,
    moment: Moment,
    lon: f64,
    lat: f64,
    table: &crate::colormap::ColorTable,
) -> Panel {
    let mut rgba = vec![0u8; PX * PX * 4];
    // The values near the verdict, for its reading.
    let mut near: Vec<f32> = Vec::new();
    let near_km = 2.5;
    for j in 0..PX {
        for i in 0..PX {
            let (plon, plat) = pixel_lonlat(lon, lat, i, j);
            let Some(g) = sweep.sample_at(plon, plat) else {
                continue;
            };
            let colour = match g.value {
                Some(v) => {
                    let step = 2.0 * HALF_KM / PX as f64;
                    let (dx, dy) = (
                        (i as f64 + 0.5) * step - HALF_KM,
                        HALF_KM - (j as f64 + 0.5) * step,
                    );
                    if dx.hypot(dy) <= near_km {
                        near.push(v);
                    }
                    table.sample(v)
                }
                None if g.folded => Some([table.rf[0], table.rf[1], table.rf[2], 255]),
                None => None,
            };
            if let Some(c) = colour {
                rgba[(j * PX + i) * 4..][..4].copy_from_slice(&c);
            }
        }
    }
    Panel {
        moment,
        elevation: sweep.elevation_deg,
        rgba,
        reading: reading(moment, &near),
    }
}

/// What a moment shows near the verdict, in words.
fn reading(moment: Moment, near: &[f32]) -> String {
    let lo = near.iter().copied().reduce(f32::min);
    let hi = near.iter().copied().reduce(f32::max);
    match (moment, lo, hi) {
        (Moment::Reflectivity, _, Some(hi)) => format!("strongest {hi:.0} dBZ"),
        (Moment::Velocity, Some(lo), Some(hi)) => {
            let kt = |ms: f32| ms * 1.943_844;
            format!("in {:.0}, out {:.0} kt", kt(-lo).max(0.0), kt(hi).max(0.0))
        }
        (Moment::CorrelationCoefficient, Some(lo), _) => format!("lowest {lo:.2}"),
        _ => "no data here".into(),
    }
}

/// A panel's title.
pub(crate) fn title(p: &Panel) -> String {
    let name = match p.moment {
        Moment::Reflectivity => "Reflectivity",
        Moment::Velocity => "Velocity",
        Moment::CorrelationCoefficient => "CC",
        _ => "",
    };
    format!("{name} {:.1}\u{b0}", p.elevation)
}

/// A picture as made off the UI thread: its panels, or why there are none.
pub(crate) type Made = Result<Vec<Panel>, String>;
/// A picture made and on the GPU: its panels and their images, or why there are none.
pub(crate) type Shown = Result<Vec<(Panel, egui::TextureHandle)>, String>;

/// What the log keeps of its radar view.
#[derive(Default)]
pub(crate) struct State {
    /// The verdict asked for.
    pub want: Option<Key>,
    /// The picture being made, and where it will arrive.
    pub pending: Option<(Key, std::sync::mpsc::Receiver<Made>)>,
    /// The last picture made (its images on the GPU), or why it could not be.
    pub shown: Option<(Key, Shown)>,
}

impl State {
    /// Take a finished picture: its images made textures, their pixels let go.
    pub(crate) fn receive(&mut self, ctx: &egui::Context) {
        let Some((key, rx)) = &self.pending else {
            return;
        };
        let got = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("the scan could not be read".into())
            }
        };
        let shown = got.map(|panels| {
            panels
                .into_iter()
                .map(|mut p| {
                    let image = egui::ColorImage::from_rgba_unmultiplied(
                        [PX, PX],
                        &std::mem::take(&mut p.rgba),
                    );
                    let tex = ctx.load_texture(
                        format!("tlog_radar_{}", title(&p)),
                        image,
                        egui::TextureOptions::NEAREST,
                    );
                    (p, tex)
                })
                .collect()
        });
        self.shown = Some((key.clone(), shown));
        self.pending = None;
    }

    /// Whether a picture of `key` is wanted and neither made nor being made.
    pub(crate) fn to_start(&self) -> Option<Key> {
        let want = self.want.as_ref()?;
        let made = self.shown.as_ref().is_some_and(|(k, _)| k == want);
        let making = self.pending.as_ref().is_some_and(|(k, _)| k == want);
        (!made && !making).then(|| want.clone())
    }
}

fn key_of(e: &crate::tornado_log::Entry) -> Key {
    Key {
        site: e.site.clone(),
        volume: e.volume.clone(),
        time: e.time,
        lon: e.lon,
        lat: e.lat,
    }
}

/// The detail's radar section for a tornado's verdicts `pts`: a button for the scan at its peak,
/// then that scan's panels, stepping through its verdicts.
pub(super) fn section(
    ui: &mut egui::Ui,
    state: &State,
    pts: &[&crate::tornado_log::Entry],
    tz: Option<wxdata::tz::Tz>,
    actions: &mut Vec<super::Action>,
) {
    use super::Action;
    let at = state
        .want
        .as_ref()
        .and_then(|k| pts.iter().position(|e| key_of(e) == *k));
    let Some(i) = at else {
        let peak = pts
            .iter()
            .max_by(|a, b| a.tier.cmp(&b.tier).then(a.score.total_cmp(&b.score)));
        if let Some(p) = peak {
            if ui
                .button("Show the radar at its peak")
                .on_hover_text(
                    "Reflectivity, velocity and CC around it in that scan: the hook, the \
                     couplet and the debris. The scan is downloaded again if it is no longer on \
                     this device.",
                )
                .clicked()
            {
                actions.push(Action::Radar(Some(key_of(p))));
            }
        }
        return;
    };
    let e = pts[i];
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(i > 0, egui::Button::new("\u{25c0}"))
            .on_hover_text("Its verdict before")
            .clicked()
        {
            actions.push(Action::Radar(Some(key_of(pts[i - 1]))));
        }
        ui.label(
            egui::RichText::new(format!(
                "{} \u{b7} {}",
                crate::timefmt::fmt_clock(e.time, tz, false),
                crate::marker_words::title(e.tier)
            ))
            .strong()
            .color(super::tier_ink(e.tier)),
        );
        if ui
            .add_enabled(i + 1 < pts.len(), egui::Button::new("\u{25b6}"))
            .on_hover_text("Its verdict after")
            .clicked()
        {
            actions.push(Action::Radar(Some(key_of(pts[i + 1]))));
        }
        ui.weak(format!("{} of {}", i + 1, pts.len()));
        if ui.button("Hide").clicked() {
            actions.push(Action::Radar(None));
        }
    });
    let key = key_of(e);
    match state.shown.as_ref().filter(|(k, _)| *k == key) {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Reading the scan\u{2026}");
            });
        }
        Some((_, Err(why))) => {
            ui.weak(format!("No radar for this verdict: {why}."));
        }
        Some((_, Ok(panels))) if panels.is_empty() => {
            ui.weak("The scan has none of these moments.");
        }
        Some((_, Ok(panels))) => panels_row(ui, panels),
    }
}

/// The panels side by side, each square, the verdict ringed at its centre.
fn panels_row(ui: &mut egui::Ui, panels: &[(Panel, egui::TextureHandle)]) {
    let n = panels.len() as f32;
    let gap = 6.0;
    let side = ((ui.available_width() - gap * (n - 1.0)) / n).clamp(80.0, 220.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (p, tex) in panels {
            ui.vertical(|ui| {
                ui.set_width(side);
                ui.label(egui::RichText::new(title(p)).small().strong());
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, 2.0, egui::Color32::from_gray(12));
                painter.image(
                    tex.id(),
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
                // The verdict: a ring 1.5 km across its centre, dark under light to read on any
                // colour.
                let r = side * (1.5 / (2.0 * HALF_KM)) as f32;
                for (w, c) in [
                    (3.0, egui::Color32::from_black_alpha(200)),
                    (1.5, egui::Color32::WHITE),
                ] {
                    painter.circle_stroke(rect.center(), r, egui::Stroke::new(w, c));
                }
                resp.on_hover_text(format!(
                    "{}, {:.0} km across, north up; the ring is the verdict",
                    title(p),
                    2.0 * HALF_KM
                ));
                ui.label(egui::RichText::new(&p.reading).small().weak());
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pixel_maps_to_its_ground_position() {
        // The centre pixels straddle the verdict; the corners are HALF_KM out each way.
        let (lon, lat) = (-97.5, 35.3);
        let (a, b) = pixel_lonlat(lon, lat, PX / 2, PX / 2);
        assert!((a - lon).abs() < 0.001 && (b - lat).abs() < 0.001);
        let (w, n) = pixel_lonlat(lon, lat, 0, 0);
        assert!(w < lon && n > lat);
        let km = (n - lat) * 110.57;
        assert!((km - HALF_KM).abs() < 0.2, "{km}");
    }

    #[test]
    fn readings_say_what_matters_for_each_moment() {
        assert_eq!(
            reading(Moment::Reflectivity, &[40.0, 63.2]),
            "strongest 63 dBZ"
        );
        assert_eq!(
            reading(Moment::CorrelationCoefficient, &[0.97, 0.62]),
            "lowest 0.62"
        );
        let v = reading(Moment::Velocity, &[-30.0, 25.0]);
        assert_eq!(v, "in 58, out 49 kt");
        assert_eq!(reading(Moment::Velocity, &[]), "no data here");
    }

    /// The real Moore scan at the tornado: every panel drawn, with a debris-low CC under it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "archived KTLX volume: renders the radar panels at Moore"]
    fn moore_at_its_peak() {
        let scan = crate::tornado_history::moore_scan("KTLX20130520_201643_V06");
        let tables = MOMENTS.map(|m| crate::colormap::default_table(m).clone());
        let panels = render(&scan, -97.51, 35.33, &tables);
        assert_eq!(panels.len(), 3, "reflectivity, velocity and CC");
        for p in &panels {
            assert_eq!(p.rgba.len(), PX * PX * 4);
            let drawn = p.rgba.chunks(4).filter(|c| c[3] > 0).count();
            assert!(drawn > PX * PX / 2, "{}: {drawn} pixels", title(p));
        }
        eprintln!(
            "{:?}",
            panels.iter().map(|p| &p.reading).collect::<Vec<_>>()
        );
    }
}

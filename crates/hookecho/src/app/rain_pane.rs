//! Per-tilt rain rate as a pane product. Any pane holding a volume can show the rain rate of the
//! tilt it is on, worked out through a stated relation (`wxdata::rainrate`), in place of the tilt.
//!
//! The reflectivity (and KDP) are only read. The tilt is unchanged and comes back with *Back to
//! tilts*. The label names the relation, the tilt, the volume, and where KDP came from. Under the
//! pointer it gives the original reflectivity (and KDP) beside the rate and the rule that made
//! it. Dry gates are clear. Range-folded gates, which have no rate, are hatched, so a hole in
//! the data never looks like a dry spot.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use wxdata::rainrate::{Gate, Method, Source, ZR};

/// Grid cells across the product.
const N: usize = 400;

/// Rate scale (mm/h) and its colours: light rain to the 104 mm/h hail cap and beyond.
const SCALE: [(f32, [u8; 3]); 9] = [
    (0.1, [170, 210, 240]),
    (1.0, [90, 160, 230]),
    (2.5, [40, 110, 210]),
    (5.0, [30, 170, 90]),
    (10.0, [240, 220, 40]),
    (25.0, [245, 150, 30]),
    (50.0, [225, 40, 30]),
    (100.0, [190, 30, 160]),
    (150.0, [250, 250, 250]),
];

pub(crate) fn rate_colour(mm_h: f32) -> Option<egui::Color32> {
    if mm_h < SCALE[0].0 {
        return None;
    }
    let [r, g, b] = SCALE
        .iter()
        .rev()
        .find(|(v, _)| mm_h >= *v)
        .map(|(_, c)| *c)
        .unwrap_or(SCALE[0].1);
    Some(egui::Color32::from_rgba_unmultiplied(r, g, b, 235))
}

#[derive(Clone, PartialEq)]
struct Key {
    volume: String,
    revision: u64,
    tilt: usize,
    method: Method,
}

struct Built {
    key: Key,
    tex: egui::TextureHandle,
    world: [f64; 4],
    counts: [usize; 6],
    max_mm_h: f32,
    elevation: f32,
    refl: wxdata::level2::BinnedSweep,
    kdp: Option<wxdata::level2::BinnedSweep>,
}

thread_local! {
    static BUILT: RefCell<HashMap<usize, Built>> = RefCell::new(HashMap::new());
}

impl HookEchoApp {
    /// Turn the active pane's rain rate on or off (it replaces a CAPPI there).
    pub(crate) fn toggle_pane_rain(&mut self) {
        let on = self.views[self.active].rain.is_none();
        super::pane_products::clear(&mut self.views[self.active]);
        if on {
            self.views[self.active].rain = Some(Method::default());
        }
    }

    pub(crate) fn paint_pane_rain(
        &mut self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        let Some(m) = self.views[idx].rain else {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return;
        };
        let ctx = painter.ctx().clone();
        let built_ok = self.build_pane_rain(&ctx, idx, m);
        let mut label = String::new();
        let mut detail = String::new();
        let mut pointer = String::new();
        BUILT.with(|b| {
            let b = b.borrow();
            let Some(built) = b.get(&idx).filter(|_| built_ok) else {
                label = "Rain rate: this pane has no reflectivity on the shown tilt".into();
                return;
            };
            let p = |w: (f64, f64)| {
                let s = cam.world_to_screen(w, vp);
                egui::pos2(prect.left() + s.0, prect.top() + s.1)
            };
            let rect = egui::Rect::from_two_pos(
                p((built.world[0], built.world[1])),
                p((built.world[2], built.world[3])),
            );
            painter.image(
                built.tex.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            let kdp_note = match (m.kdp, &built.kdp) {
                (false, _) => String::new(),
                (true, Some(_)) => " · KDP derived from ΦDP by HookEcho's binning".into(),
                (true, None) => " · no ΦDP on this tilt, so R(Z) only".into(),
            };
            label = format!(
                "Rain rate {:.1}° tilt of {} · {}{kdp_note}",
                built.elevation,
                built.key.volume,
                m.describe()
            );
            let c = built.counts;
            let rain = (c[0] + c[1] + c[2]).max(1) as f32;
            detail = format!(
                "max {:.0} mm/h · rain gates by R(Z) {:.0}%, capped {:.0}%, R(KDP) {:.0}% · \
                 range-folded gates hatched",
                built.max_mm_h,
                100.0 * c[0] as f32 / rain,
                100.0 * c[1] as f32 / rain,
                100.0 * c[2] as f32 / rain,
            );
            if let Some(h) = ctx
                .input(|i| i.pointer.hover_pos())
                .filter(|h| prect.contains(*h))
            {
                let w = cam.screen_to_world((h.x - prect.left(), h.y - prect.top()), vp);
                let (lon, lat) = crate::render::mercator::world_to_lonlat(w.0, w.1);
                pointer = pointer_line(built, lat, lon, m);
            }
        });
        self.rain_controls(&ctx, prect, idx, &label, &detail, &pointer);
    }

    /// Build pane `idx`'s grid when its volume, tilt or method changed. False when the shown tilt
    /// has no reflectivity.
    fn build_pane_rain(&mut self, ctx: &egui::Context, idx: usize, m: Method) -> bool {
        let tilt = self.views[idx].tilt;
        let Some(vol) = self.views[idx].volume.as_mut() else {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return false;
        };
        let key = Key {
            volume: vol.name.clone(),
            revision: vol.revision(),
            tilt,
            method: m,
        };
        if BUILT.with(|b| b.borrow().get(&idx).is_some_and(|x| x.key == key)) {
            return true;
        }
        let Ok(refl) = vol.binned(Moment::Reflectivity, tilt, false).cloned() else {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return false;
        };
        let kdp = m
            .kdp
            .then(|| {
                vol.binned(Moment::SpecificDifferentialPhase, tilt, false)
                    .ok()
                    .cloned()
            })
            .flatten();
        let world = sweep_world(&refl);
        let grid = wxdata::rainrate::grid(&refl, kdp.as_ref(), m, N, |col, row| {
            cell_latlon(world, N, col, row)
        });
        let tex = ctx.load_texture(
            format!("pane-rain-{idx}"),
            rain_image(&grid),
            egui::TextureOptions::NEAREST,
        );
        let elevation = refl.elevation_deg;
        BUILT.with(|b| {
            b.borrow_mut().insert(
                idx,
                Built {
                    key,
                    tex,
                    world,
                    counts: grid.counts,
                    max_mm_h: grid.max_mm_h,
                    elevation,
                    refl,
                    kdp,
                },
            )
        });
        true
    }

    fn rain_controls(
        &mut self,
        ctx: &egui::Context,
        prect: egui::Rect,
        idx: usize,
        label: &str,
        detail: &str,
        pointer: &str,
    ) {
        let Some(mut m) = self.views[idx].rain else {
            return;
        };
        let before = m;
        let mut off = false;
        egui::Area::new(egui::Id::new(("pane-rain", idx)))
            .fade_in(false)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(prect.left_bottom() + egui::vec2(8.0, -28.0))
            .constrain_to(prect)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(ui.visuals().extreme_bg_color.to_opaque())
                    .show(ui, |ui| {
                        ui.set_max_width((prect.width() - 24.0).clamp(240.0, 460.0));
                        ui.label(egui::RichText::new(label).strong());
                        if !detail.is_empty() {
                            ui.weak(detail);
                        }
                        if !pointer.is_empty() {
                            ui.label(pointer);
                        }
                        ui.horizontal_wrapped(|ui| {
                            for zr in ZR::ALL {
                                ui.selectable_value(&mut m.zr, zr, zr.short());
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut m.kdp, "R(KDP) in heavy rain");
                            if ui.small_button("Back to tilts").clicked() {
                                off = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for (v, _) in SCALE.iter().take(8) {
                                let c = rate_colour(*v).unwrap_or_default();
                                ui.label(
                                    egui::RichText::new(format!(" {v} "))
                                        .background_color(c)
                                        .color(egui::Color32::BLACK)
                                        .small(),
                                );
                            }
                            ui.weak("mm/h");
                        });
                    });
            });
        let v = &mut self.views[idx];
        if off {
            v.rain = None;
        } else if m != before {
            v.rain = Some(m);
            ctx.request_repaint();
        }
    }

    /// Pane `idx`'s built rain grid: (rule counts, max mm/h), for tests.
    #[cfg(test)]
    pub(crate) fn pane_rain_built(&self, idx: usize) -> Option<([usize; 6], f32)> {
        BUILT.with(|b| b.borrow().get(&idx).map(|x| (x.counts, x.max_mm_h)))
    }

    /// The pointer line pane `idx` would show at (`lat`, `lon`), for tests.
    #[cfg(test)]
    pub(crate) fn pane_rain_at(&self, idx: usize, lat: f64, lon: f64) -> Option<String> {
        let m = self.views[idx].rain?;
        BUILT.with(|b| b.borrow().get(&idx).map(|x| pointer_line(x, lat, lon, m)))
    }
}

/// The Web Mercator square a sweep's range fills: `[x0, y0, x1, y1]`.
pub(super) fn sweep_world(s: &wxdata::level2::BinnedSweep) -> [f64; 4] {
    let (rlat, rlon) = (s.radar_lat as f64, s.radar_lon as f64);
    let half_km = (s.first_gate_km + s.gate_count as f32 * s.gate_interval_km).max(50.0) as f64;
    let (cx, cy) = crate::render::mercator::lonlat_to_world(rlon, rlat);
    let half_w = half_km * 1000.0 * crate::render::mercator::Camera::world_units_per_metre(rlat);
    [cx - half_w, cy - half_w, cx + half_w, cy + half_w]
}

/// The (lat, lon) of cell (`col`, `row`)'s centre on an `n × n` grid over `world`.
pub(super) fn cell_latlon(world: [f64; 4], n: usize, col: usize, row: usize) -> (f64, f64) {
    let wx = world[0] + (world[2] - world[0]) * (col as f64 + 0.5) / n as f64;
    let wy = world[1] + (world[3] - world[1]) * (row as f64 + 0.5) / n as f64;
    let (lon, lat) = crate::render::mercator::world_to_lonlat(wx, wy);
    (lat, lon)
}

/// "At pointer: 47.5 dBZ (KDP 1.20 °/km) → 23.1 mm/h by R(Z)". The original values come first.
fn pointer_line(built: &Built, lat: f64, lon: f64, m: Method) -> String {
    let (km, az) = wxdata::cappi::polar_from(
        built.refl.radar_lat as f64,
        built.refl.radar_lon as f64,
        lat,
        lon,
    );
    let (g, z, k) = wxdata::rainrate::gate(&built.refl, built.kdp.as_ref(), km, az, m);
    let orig = match (z, k) {
        (Some(z), Some(k)) => format!("{z:.1} dBZ, KDP {k:.2} °/km"),
        (Some(z), None) => format!("{z:.1} dBZ"),
        _ => String::new(),
    };
    match g {
        Gate::Rain { mm_h, from } => {
            let rule = match from {
                Source::Zr => "R(Z)",
                Source::ZrCapped => "R(Z) held at the hail cap",
                Source::Kdp => "R(KDP)",
            };
            format!("At pointer: {orig} → {mm_h:.1} mm/h by {rule}")
        }
        Gate::NoEcho => "At pointer: no echo, no rain".into(),
        Gate::Folded => "At pointer: range folded, no rate".into(),
        Gate::Beyond => "At pointer: beyond this tilt's range".into(),
    }
}

fn rain_image(grid: &wxdata::rainrate::Grid) -> egui::ColorImage {
    let n = grid.n;
    let mut px = vec![egui::Color32::TRANSPARENT; n * n];
    for (i, c) in grid.cells.iter().enumerate() {
        let (col, row) = (i % n, i / n);
        px[i] = match c {
            Gate::Rain { mm_h, .. } => rate_colour(*mm_h).unwrap_or_default(),
            Gate::NoEcho | Gate::Beyond => egui::Color32::TRANSPARENT,
            Gate::Folded => {
                if (col + row) % 6 < 2 {
                    egui::Color32::from_rgba_unmultiplied(150, 150, 160, 90)
                } else {
                    egui::Color32::TRANSPARENT
                }
            }
        };
    }
    egui::ColorImage::new([n, n], px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_scale_is_ordered_and_clear_below_a_tenth() {
        assert!(rate_colour(0.05).is_none());
        assert!(rate_colour(0.1).is_some());
        assert_ne!(rate_colour(12.0), rate_colour(60.0));
        assert_eq!(rate_colour(104.0), rate_colour(120.0));
    }
}

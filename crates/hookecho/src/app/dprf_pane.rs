//! Dual-PRF velocity correction as a pane product. The shown tilt's velocity is corrected for
//! dual-PRF unfolding errors (`wxdata::dualprf`) and painted in place of the tilt, with the
//! changed gates marked.
//!
//! The PRFs and wavelength come from the file's own record (ODIM `highprf`, `lowprf`,
//! `wavelength`). Without them, or for a single-PRF scan, the pane says there is nothing to
//! correct and draws nothing. The original velocity is unchanged and comes back with *Back to
//! tilts*. Under the pointer the pane gives the original and corrected velocity and the
//! multiple of which Nyquist was added.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use wxdata::dualprf::DualPrf;

const N: usize = 400;

#[derive(Clone, PartialEq)]
struct Key {
    volume: String,
    revision: u64,
    tilt: usize,
    dprf: crate::view::PaneDprf,
    palette: u64,
}

struct Built {
    key: Key,
    tex: egui::TextureHandle,
    world: [f64; 4],
    vel: wxdata::level2::BinnedSweep,
    corrected: wxdata::dualprf::Corrected,
}

thread_local! {
    static BUILT: RefCell<HashMap<usize, Built>> = RefCell::new(HashMap::new());
}

/// The PRF pair a pane's file states, if it is a dual-PRF scan.
pub(crate) fn pane_prf(view: &MapView) -> Option<DualPrf> {
    let v = view.volume.as_ref()?;
    let frame = crate::open_volume::frame(&v.name)?;
    DualPrf::from_attributes(&frame.records.first()?.attributes)
}

impl HookEchoApp {
    pub(crate) fn toggle_pane_dprf(&mut self) {
        let on = self.views[self.active].dprf.is_none();
        super::pane_products::clear(&mut self.views[self.active]);
        if on {
            self.views[self.active].dprf = Some(crate::view::PaneDprf::default());
        }
    }

    pub(crate) fn paint_pane_dprf(
        &mut self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        let Some(d) = self.views[idx].dprf else {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return;
        };
        let ctx = painter.ctx().clone();
        let prf = pane_prf(&self.views[idx]);
        let built_ok = prf.is_some_and(|p| self.build_pane_dprf(&ctx, idx, d, p));
        let (mut label, mut detail, mut pointer) = (String::new(), String::new(), String::new());
        BUILT.with(|b| {
            let b = b.borrow();
            let (Some(prf), Some(built)) = (prf, b.get(&idx).filter(|_| built_ok)) else {
                label = match prf {
                    None => "Dual-PRF correction: this pane's file states no PRF pair (a \
                             single-PRF scan, or not recorded), so there is nothing to correct"
                        .into(),
                    Some(_) => "Dual-PRF correction: this tilt has no velocity".into(),
                };
                return;
            };
            let p = |w: (f64, f64)| {
                let s = cam.world_to_screen(w, vp);
                egui::pos2(prect.left() + s.0, prect.top() + s.1)
            };
            painter.image(
                built.tex.id(),
                egui::Rect::from_two_pos(
                    p((built.world[0], built.world[1])),
                    p((built.world[2], built.world[3])),
                ),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            let c = &built.corrected;
            label = format!(
                "Dual-PRF corrected velocity, {:.1}° tilt of {} · PRF {:.0}/{:.0} Hz at {:.2} cm \
                 (from the file) · Nyquist {:.1}/{:.1} m/s, extended {:.1} m/s",
                built.vel.elevation_deg,
                built.key.volume,
                prf.high_hz,
                prf.low_hz,
                prf.wavelength_cm,
                prf.nyquist(prf.high_hz),
                prf.nyquist(prf.low_hz),
                prf.extended()
            );
            detail = format!(
                "{} gates changed by 2k × a Nyquist to their neighbours' median{} · outliers {} → \
                 {}",
                c.changes.len(),
                if d.mark_changes { " (marked)" } else { "" },
                c.outliers_before,
                c.outliers_after
            );
            if let Some(h) = ctx
                .input(|i| i.pointer.hover_pos())
                .filter(|h| prect.contains(*h))
            {
                let w = cam.screen_to_world((h.x - prect.left(), h.y - prect.top()), vp);
                let (lon, lat) = crate::render::mercator::world_to_lonlat(w.0, w.1);
                pointer = pointer_line(built, lat, lon);
            }
        });
        self.dprf_controls(&ctx, prect, idx, &label, &detail, &pointer);
    }

    fn build_pane_dprf(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        d: crate::view::PaneDprf,
        prf: DualPrf,
    ) -> bool {
        let tilt = self.views[idx].tilt;
        let palette = self.palettes.gen;
        let Some(vol) = self.views[idx].volume.as_mut() else {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return false;
        };
        let key = Key {
            volume: vol.name.clone(),
            revision: vol.revision(),
            tilt,
            dprf: d,
            palette,
        };
        if BUILT.with(|b| b.borrow().get(&idx).is_some_and(|x| x.key == key)) {
            return true;
        }
        let Ok(vel) = vol.binned(Moment::Velocity, tilt, false).cloned() else {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return false;
        };
        let corrected = wxdata::dualprf::correct(&vel, prf);
        let world = super::rain_pane::sweep_world(&vel);
        let table =
            crate::colormap::effective_table(&self.palettes, Moment::Velocity, self.settings.theme);
        let s = &corrected.sweep;
        let (rlat, rlon) = (s.radar_lat as f64, s.radar_lon as f64);
        let mut px = vec![egui::Color32::TRANSPARENT; N * N];
        for row in 0..N {
            for col in 0..N {
                let (lat, lon) = super::rain_pane::cell_latlon(world, N, col, row);
                let (km, az) = wxdata::cappi::polar_from(rlat, rlon, lat, lon);
                let Some(i) = wxdata::xsection::gate_index(s, km, az) else {
                    continue;
                };
                let code = s.data[i];
                if code < 2 {
                    continue;
                }
                px[row * N + col] = if d.mark_changes && corrected.change_at(i).is_some() {
                    egui::Color32::from_rgb(255, 0, 255)
                } else {
                    let v = s.value_min + (code as f32 - 2.0) / 253.0 * (s.value_max - s.value_min);
                    table
                        .sample(v)
                        .map(|[r, g, b, _]| egui::Color32::from_rgba_unmultiplied(r, g, b, 235))
                        .unwrap_or_default()
                };
            }
        }
        let tex = ctx.load_texture(
            format!("pane-dprf-{idx}"),
            egui::ColorImage::new([N, N], px),
            egui::TextureOptions::NEAREST,
        );
        BUILT.with(|b| {
            b.borrow_mut().insert(
                idx,
                Built {
                    key,
                    tex,
                    world,
                    vel,
                    corrected,
                },
            )
        });
        true
    }

    fn dprf_controls(
        &mut self,
        ctx: &egui::Context,
        prect: egui::Rect,
        idx: usize,
        label: &str,
        detail: &str,
        pointer: &str,
    ) {
        let Some(mut d) = self.views[idx].dprf else {
            return;
        };
        let before = d;
        let mut off = false;
        super::pane_products::controls_box(ctx, prect, ("pane-dprf", idx), |ui| {
            ui.label(egui::RichText::new(label).strong());
            if !detail.is_empty() {
                ui.weak(detail);
            }
            if !pointer.is_empty() {
                ui.label(pointer);
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.mark_changes, "Mark changed gates");
                if ui.small_button("Back to tilts").clicked() {
                    off = true;
                }
            });
        });
        let v = &mut self.views[idx];
        if off {
            v.dprf = None;
        } else if d != before {
            v.dprf = Some(d);
            ctx.request_repaint();
        }
    }

    /// Pane `idx`'s built correction: (gates changed, outliers before, after), for tests.
    #[cfg(test)]
    pub(crate) fn pane_dprf_built(&self, idx: usize) -> Option<(usize, usize, usize)> {
        BUILT.with(|b| {
            b.borrow().get(&idx).map(|x| {
                let c = &x.corrected;
                (c.changes.len(), c.outliers_before, c.outliers_after)
            })
        })
    }

    /// The first changed gate's position and the pointer line there, for tests.
    #[cfg(test)]
    pub(crate) fn pane_dprf_first_change(&self, idx: usize) -> Option<(f64, f64, String)> {
        BUILT.with(|b| {
            let b = b.borrow();
            let x = b.get(&idx)?;
            let ch = x.corrected.changes.first()?;
            let s = &x.vel;
            let (bin, g) = (ch.index / s.gate_count, ch.index % s.gate_count);
            let az = (bin as f64 + 0.5) * 360.0 / s.az_bins as f64;
            let slant = (s.first_gate_km + g as f32 * s.gate_interval_km) as f64;
            let ground = wxdata::xsection::ground_from_slant_km(slant, s.elevation_deg as f64);
            let p =
                crate::geo::destination_point([s.radar_lon as f64, s.radar_lat as f64], az, ground);
            Some((p[1], p[0], pointer_line(x, p[1], p[0])))
        })
    }
}

/// "At pointer: −3.5 m/s → 12.5 m/s (+2 × 1 × 8.0 m/s, low-PRF Nyquist)". Original first.
fn pointer_line(built: &Built, lat: f64, lon: f64) -> String {
    let s = &built.vel;
    let (km, az) = wxdata::cappi::polar_from(s.radar_lat as f64, s.radar_lon as f64, lat, lon);
    let Some(i) = wxdata::xsection::gate_index(s, km, az) else {
        return "At pointer: beyond this tilt's range".into();
    };
    match s.data[i] {
        0 => "At pointer: no echo".into(),
        1 => "At pointer: range folded".into(),
        c => {
            let v = s.value_min + (c as f32 - 2.0) / 253.0 * (s.value_max - s.value_min);
            match built.corrected.change_at(i) {
                Some(ch) => {
                    let prf = built.corrected.prf;
                    let which = if (ch.nyquist as f64 - prf.nyquist(prf.high_hz)).abs() < 1e-3 {
                        "high-PRF"
                    } else {
                        "low-PRF"
                    };
                    format!(
                        "At pointer: {:.1} m/s → {:.1} m/s (+2 × {} × {:.1} m/s, {which} Nyquist)",
                        ch.original, ch.corrected, ch.k, ch.nyquist
                    )
                }
                None => format!("At pointer: {v:.1} m/s, unchanged"),
            }
        }
    }
}

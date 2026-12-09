//! Rain attenuation correction as a pane product. The shown tilt's reflectivity is corrected
//! from its own differential phase (`wxdata::attenuation`) and painted in place of the tilt with
//! the pane's reflectivity colours.
//!
//! The original tilt is unchanged and comes back with *Back to tilts*. The band is taken from the
//! file's own metadata, from Level II (always S band), or from the network, and the label names
//! that source. Without one the pane refuses until a band is set by hand, which the label then
//! says. Under the pointer it gives the original dBZ, the phase, the coefficient, the correction
//! and the result.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use wxdata::attenuation::Band;

const N: usize = 400;

use crate::view::PaneAttn;

#[derive(Clone, PartialEq)]
struct Key {
    volume: String,
    revision: u64,
    tilt: usize,
    band: Band,
    palette: u64,
}

struct Built {
    key: Key,
    tex: egui::TextureHandle,
    world: [f64; 4],
    refl: wxdata::level2::BinnedSweep,
    corrected: wxdata::attenuation::Corrected,
}

thread_local! {
    static BUILT: RefCell<HashMap<usize, Built>> = RefCell::new(HashMap::new());
}

/// The band of pane `view`'s radar and where it came from; `None` when nothing states it.
pub(crate) fn pane_band(view: &MapView) -> Option<(Band, String)> {
    if let Some(b) = view.attn.and_then(|a| a.band_by_hand) {
        return Some((b, "set by hand".into()));
    }
    if let Some(frame) = view
        .volume
        .as_ref()
        .and_then(|v| crate::open_volume::frame(&v.name))
    {
        let r = frame.records.first()?;
        if r.format == wxdata::radar_file::Format::NexradLevel2 {
            return Some((Band::S, "NEXRAD Level II: WSR-88D, 10 cm".into()));
        }
        return wxdata::attenuation::band_from_attributes(&r.attributes)
            .map(|(b, from)| (b, format!("from the file ({from})")));
    }
    use wxdata::sites::Network;
    match wxdata::sites::network(view.site.as_deref()?) {
        Network::Nexrad => Some((Band::S, "WSR-88D network, 10 cm".into())),
        Network::Tdwr => Some((Band::C, "TDWR network, 5 cm".into())),
        Network::Dwd => Some((Band::C, "DWD network, 5 cm".into())),
        Network::Opera | Network::Local => None,
    }
}

impl HookEchoApp {
    pub(crate) fn toggle_pane_attn(&mut self) {
        let on = self.views[self.active].attn.is_none();
        super::pane_products::clear(&mut self.views[self.active]);
        if on {
            self.views[self.active].attn = Some(PaneAttn::default());
        }
    }

    pub(crate) fn paint_pane_attn(
        &mut self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        if self.views[idx].attn.is_none() {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return;
        }
        let ctx = painter.ctx().clone();
        let band = pane_band(&self.views[idx]);
        let built_ok = band
            .as_ref()
            .is_some_and(|(b, _)| self.build_pane_attn(&ctx, idx, *b));
        let (mut label, mut detail, mut pointer) = (String::new(), String::new(), String::new());
        BUILT.with(|b| {
            let b = b.borrow();
            let (Some((band, from)), Some(built)) = (&band, b.get(&idx).filter(|_| built_ok))
            else {
                label = match &band {
                    None => "Attenuation correction: nothing states this radar's band. Set it \
                             by hand below."
                        .into(),
                    Some(_) => "Attenuation correction: this tilt has no reflectivity and \
                                differential phase"
                        .into(),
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
                "Attenuation-corrected Z, {:.1}° tilt of {} · ΔZ = {} dB/° × (ΦDP − Φ₀) · {} \
                 ({from})",
                built.refl.elevation_deg,
                built.key.volume,
                band.alpha_db_per_deg(),
                band.label(),
            );
            detail = format!(
                "max +{:.1} dB · Φ₀ median {} · {} rays corrected, {} without enough rain \
                 phase · {} gates clipped at the scale top",
                c.max_db,
                c.phi0_median.map_or("—".into(), |p| format!("{p:.0}°")),
                c.rays_corrected,
                c.rays_skipped,
                c.clipped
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
        self.attn_controls(&ctx, prect, idx, &label, &detail, &pointer);
    }

    fn build_pane_attn(&mut self, ctx: &egui::Context, idx: usize, band: Band) -> bool {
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
            band,
            palette,
        };
        if BUILT.with(|b| b.borrow().get(&idx).is_some_and(|x| x.key == key)) {
            return true;
        }
        let (Ok(refl), Ok(phi)) = (
            vol.binned(Moment::Reflectivity, tilt, false).cloned(),
            vol.binned(Moment::DifferentialPhase, tilt, false).cloned(),
        ) else {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return false;
        };
        let cc = vol
            .binned(Moment::CorrelationCoefficient, tilt, false)
            .ok()
            .cloned();
        let corrected = wxdata::attenuation::correct(&refl, &phi, cc.as_ref(), band);
        let world = super::rain_pane::sweep_world(&refl);
        let table = crate::colormap::effective_table(
            &self.palettes,
            Moment::Reflectivity,
            self.settings.theme,
        );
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
                if code >= 2 {
                    let v = s.value_min + (code as f32 - 2.0) / 253.0 * (s.value_max - s.value_min);
                    if let Some([r, g, b, _]) = table.sample(v) {
                        px[row * N + col] = egui::Color32::from_rgba_unmultiplied(r, g, b, 235);
                    }
                }
            }
        }
        let tex = ctx.load_texture(
            format!("pane-attn-{idx}"),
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
                    refl,
                    corrected,
                },
            )
        });
        true
    }

    fn attn_controls(
        &mut self,
        ctx: &egui::Context,
        prect: egui::Rect,
        idx: usize,
        label: &str,
        detail: &str,
        pointer: &str,
    ) {
        let Some(mut a) = self.views[idx].attn else {
            return;
        };
        let before = a;
        let mut off = false;
        egui::Area::new(egui::Id::new(("pane-attn", idx)))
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
                        ui.horizontal(|ui| {
                            ui.weak("Band:");
                            ui.selectable_value(&mut a.band_by_hand, None, "as stated");
                            for b in Band::ALL {
                                ui.selectable_value(&mut a.band_by_hand, Some(b), b.label());
                            }
                            if ui.small_button("Back to tilts").clicked() {
                                off = true;
                            }
                        });
                    });
            });
        let v = &mut self.views[idx];
        if off {
            v.attn = None;
        } else if a != before {
            v.attn = Some(a);
            ctx.request_repaint();
        }
    }

    /// Pane `idx`'s built correction: (rays corrected, max dB, clipped), for tests.
    #[cfg(test)]
    pub(crate) fn pane_attn_built(&self, idx: usize) -> Option<(usize, f32, usize)> {
        BUILT.with(|b| {
            b.borrow().get(&idx).map(|x| {
                let c = &x.corrected;
                (c.rays_corrected, c.max_db, c.clipped)
            })
        })
    }

    /// The pointer line pane `idx` would show at (`lat`, `lon`), for tests.
    #[cfg(test)]
    pub(crate) fn pane_attn_at(&self, idx: usize, lat: f64, lon: f64) -> Option<String> {
        BUILT.with(|b| b.borrow().get(&idx).map(|x| pointer_line(x, lat, lon)))
    }
}

/// "At pointer: 45.2 dBZ + 2.4 dB (ΦDP 60° over Φ₀ × 0.04) = 47.6 dBZ". Original first.
fn pointer_line(built: &Built, lat: f64, lon: f64) -> String {
    let s = &built.refl;
    let (km, az) = wxdata::cappi::polar_from(s.radar_lat as f64, s.radar_lon as f64, lat, lon);
    let Some(i) = wxdata::xsection::gate_index(s, km, az) else {
        return "At pointer: beyond this tilt's range".into();
    };
    let dec = |s: &wxdata::level2::BinnedSweep, c: u8| {
        s.value_min + (c as f32 - 2.0) / 253.0 * (s.value_max - s.value_min)
    };
    match s.data[i] {
        0 => "At pointer: no echo".into(),
        1 => "At pointer: range folded".into(),
        c => {
            let c2 = &built.corrected;
            let z = dec(s, c);
            let d = c2.delta_db[i];
            format!(
                "At pointer: {z:.1} dBZ + {d:.1} dB (ΦDP {:.0}° over Φ₀ × {}) = {:.1} dBZ",
                c2.phase_deg[i],
                c2.band.alpha_db_per_deg(),
                z + d
            )
        }
    }
}

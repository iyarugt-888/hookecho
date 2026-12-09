//! CAPPI as a pane product: any pane can show a constant-altitude slice of its own volume in
//! place of the tilt, at its own altitude and datum, independently of every other pane and of the
//! CAPPI window.
//!
//! The slice is built per cell by `wxdata::cappi` on a grid laid out in Web Mercator, so it sits on
//! the map exactly. Cells with echo are coloured with the pane's reflectivity table. Cells a beam
//! passes through with nothing in it are left clear. Cells no beam passes through are hatched: the
//! cone of silence, under the lowest beam far out, and between widely spaced tilts. A gap is never
//! shown as "no echo". The label says which datum the altitude is in, the height above the antenna
//! it works out to, and where the antenna height came from. A slice in MSL with no known antenna
//! height is not drawn: the datum is never guessed.

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use wxdata::cappi::{Cell, HeightDatum};

/// Grid cells across the slice.
const N: usize = 320;

#[derive(Clone, PartialEq)]
struct Key {
    volume: String,
    cappi: crate::view::PaneCappi,
    antenna_m: Option<i64>,
}

struct Built {
    key: Key,
    tex: egui::TextureHandle,
    world: [f64; 4],
    #[cfg_attr(not(test), allow(dead_code))]
    alt_arl_km: f64,
    counts: [usize; 3],
}

thread_local! {
    /// Per pane: the last slice built and what it was built from.
    static BUILT: RefCell<HashMap<usize, Built>> = RefCell::new(HashMap::new());
}

/// The antenna's height (m MSL) for a pane and where it came from: a local file's own record or
/// the position set by hand; else the site registry's elevation (the tower is not in it, so that
/// figure is the ground under the radar, tens of metres low).
pub(crate) fn antenna_height(view: &MapView) -> Option<(f64, &'static str)> {
    if let Some(frame) = view
        .volume
        .as_ref()
        .and_then(|v| crate::open_volume::frame(&v.name))
    {
        if let Some((_, _, h)) = frame.position {
            return Some((h, "set by hand"));
        }
        return frame.records.first().map(|r| (r.height_m, "from the file"));
    }
    let site = view.site.as_deref()?;
    wxdata::sites::site_by_id(site).map(|s| {
        (
            s.elevation_meters as f64,
            "site elevation from the registry; tower not included",
        )
    })
}

impl HookEchoApp {
    /// Turn the active pane's CAPPI on or off.
    pub(crate) fn toggle_pane_cappi(&mut self) {
        let on = self.views[self.active].cappi.is_none();
        super::pane_products::clear(&mut self.views[self.active]);
        if on {
            self.views[self.active].cappi = Some(crate::view::PaneCappi::default());
        }
    }

    /// Paint pane `idx`'s CAPPI (building it when its inputs changed), its label and its
    /// controls. Nothing for a pane without one.
    pub(crate) fn paint_pane_cappi(
        &mut self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        let Some(c) = self.views[idx].cappi else {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return;
        };
        let ctx = painter.ctx().clone();
        let antenna = antenna_height(&self.views[idx]);
        let alt_arl = c
            .datum
            .above_radar_km(c.alt_km as f64, antenna.map(|a| a.0));
        let label = match (alt_arl, antenna) {
            (None, _) => format!(
                "CAPPI {:.1} km MSL: this radar's antenna height is unknown, so an MSL height \
                 cannot be placed. Switch the datum to above radar.",
                c.alt_km
            ),
            (Some(arl), Some((h, from))) if c.datum == HeightDatum::AboveSeaLevel => format!(
                "CAPPI {:.1} km MSL = {arl:.2} km above the antenna ({h:.0} m MSL, {from})",
                c.alt_km
            ),
            (Some(arl), _) => format!("CAPPI {arl:.1} km above the radar antenna"),
        };
        if let Some(arl) = alt_arl {
            self.build_pane_cappi(&ctx, idx, c, arl, antenna.map(|a| a.0));
        }
        let mut detail = String::new();
        BUILT.with(|b| {
            let b = b.borrow();
            let Some(built) = b.get(&idx).filter(|_| alt_arl.is_some()) else {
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
            let total = built.counts.iter().sum::<usize>().max(1) as f32;
            let pct = |i: usize| 100.0 * built.counts[i] as f32 / total;
            detail = format!(
                "echo {:.0}% · no echo {:.0}% · no beam at this height {:.0}%{}",
                pct(0),
                pct(1),
                pct(2),
                if c.show_gaps { " (hatched)" } else { "" }
            );
        });
        self.cappi_controls(&ctx, prect, idx, &label, &detail);
    }

    fn build_pane_cappi(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        c: crate::view::PaneCappi,
        alt_arl_km: f64,
        antenna_m: Option<f64>,
    ) {
        let Some(name) = self.views[idx].volume.as_ref().map(|v| v.name.clone()) else {
            BUILT.with(|b| b.borrow_mut().remove(&idx));
            return;
        };
        let key = Key {
            volume: name,
            cappi: c,
            antenna_m: antenna_m.map(|h| h.round() as i64),
        };
        if BUILT.with(|b| b.borrow().get(&idx).is_some_and(|x| x.key == key)) {
            return;
        }
        let Some(vol) = self.views[idx].volume.as_mut() else {
            return;
        };
        let sweeps = vol.reflectivity_tilts();
        let Some(first) = sweeps.first() else {
            return;
        };
        let (rlat, rlon) = (first.radar_lat as f64, first.radar_lon as f64);
        let half_km = wxdata::volume3d::max_sample_range_km(&sweeps).max(50.0) as f64;
        let (cx, cy) = crate::render::mercator::lonlat_to_world(rlon, rlat);
        let half_w =
            half_km * 1000.0 * crate::render::mercator::Camera::world_units_per_metre(rlat);
        let world = [cx - half_w, cy - half_w, cx + half_w, cy + half_w];
        let Some(grid) = wxdata::cappi::grid(&sweeps, alt_arl_km, N, |col, row| {
            let wx = world[0] + (world[2] - world[0]) * (col as f64 + 0.5) / N as f64;
            let wy = world[1] + (world[3] - world[1]) * (row as f64 + 0.5) / N as f64;
            let (lon, lat) = crate::render::mercator::world_to_lonlat(wx, wy);
            (lat, lon)
        }) else {
            return;
        };
        let table = crate::colormap::effective_table(
            &self.palettes,
            Moment::Reflectivity,
            self.settings.theme,
        );
        let image = cappi_image(&grid, &table, c.show_gaps);
        let tex = ctx.load_texture(
            format!("pane-cappi-{idx}"),
            image,
            egui::TextureOptions::NEAREST,
        );
        BUILT.with(|b| {
            b.borrow_mut().insert(
                idx,
                Built {
                    key,
                    tex,
                    world,
                    alt_arl_km,
                    counts: grid.counts,
                },
            )
        });
    }

    /// The pane's CAPPI label and its own controls: altitude, datum, gaps, off. Drawn in the
    /// pane's bottom-left corner, clear of the info card; left out of a figure frame with the rest of the floating UI.
    fn cappi_controls(
        &mut self,
        ctx: &egui::Context,
        prect: egui::Rect,
        idx: usize,
        label: &str,
        detail: &str,
    ) {
        let Some(mut c) = self.views[idx].cappi else {
            return;
        };
        let before = c;
        let mut off = false;
        egui::Area::new(egui::Id::new(("pane-cappi", idx)))
            .fade_in(false)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(prect.left_bottom() + egui::vec2(8.0, -28.0))
            .constrain_to(prect)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(ui.visuals().extreme_bg_color.to_opaque())
                    .show(ui, |ui| {
                        ui.set_max_width((prect.width() - 24.0).clamp(220.0, 420.0));
                        ui.label(egui::RichText::new(label).strong());
                        if !detail.is_empty() {
                            ui.weak(detail);
                        }
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::Slider::new(&mut c.alt_km, 0.5..=15.0)
                                    .step_by(0.25)
                                    .suffix(" km"),
                            );
                            for d in [HeightDatum::AboveSeaLevel, HeightDatum::AboveRadar] {
                                ui.selectable_value(&mut c.datum, d, d.label());
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut c.show_gaps, "Hatch gaps");
                            if ui.small_button("Back to tilts").clicked() {
                                off = true;
                            }
                        });
                    });
            });
        let v = &mut self.views[idx];
        if off {
            v.cappi = None;
        } else if c != before {
            v.cappi = Some(c);
            ctx.request_repaint();
        }
    }

    /// The altitude above the antenna pane `idx`'s CAPPI was last built at (tests, readouts).
    #[cfg(test)]
    pub(crate) fn pane_cappi_built(&self, idx: usize) -> Option<(f64, [usize; 3])> {
        BUILT.with(|b| b.borrow().get(&idx).map(|x| (x.alt_arl_km, x.counts)))
    }
}

/// Colour a grid: echo through the table, no echo clear, gaps hatched (or clear).
fn cappi_image(
    grid: &wxdata::cappi::Grid,
    table: &crate::colormap::ColorTable,
    hatch: bool,
) -> egui::ColorImage {
    let n = grid.n;
    let mut px = vec![egui::Color32::TRANSPARENT; n * n];
    for (i, c) in grid.cells.iter().enumerate() {
        let (col, row) = (i % n, i / n);
        px[i] = match c {
            Cell::Echo(v) => table
                .sample(*v)
                .map(|[r, g, b, _]| egui::Color32::from_rgba_unmultiplied(r, g, b, 235))
                .unwrap_or(egui::Color32::TRANSPARENT),
            Cell::NoEcho => egui::Color32::TRANSPARENT,
            Cell::NoCoverage if hatch => {
                if (col + row) % 6 < 2 {
                    egui::Color32::from_rgba_unmultiplied(150, 150, 160, 120)
                } else {
                    egui::Color32::from_rgba_unmultiplied(60, 60, 70, 70)
                }
            }
            Cell::NoCoverage => egui::Color32::TRANSPARENT,
        };
    }
    egui::ColorImage {
        size: [n, n],
        pixels: px,
        source_size: egui::vec2(n as f32, n as f32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_are_hatched_and_never_coloured_as_echo_or_left_clear_like_no_echo() {
        let grid = wxdata::cappi::Grid {
            n: 6,
            alt_arl_km: 3.0,
            cells: [
                vec![Cell::Echo(45.0); 12],
                vec![Cell::NoEcho; 12],
                vec![Cell::NoCoverage; 12],
            ]
            .concat(),
            counts: [12, 12, 12],
        };
        let table = crate::colormap::default_table(Moment::Reflectivity);
        let img = cappi_image(&grid, table, true);
        assert!(img.pixels[..12].iter().all(|p| p.a() > 200), "echo painted");
        assert!(
            img.pixels[12..24].iter().all(|p| p.a() == 0),
            "no echo clear"
        );
        let gap = &img.pixels[24..];
        assert!(gap.iter().all(|p| p.a() > 0), "every gap cell shaded");
        assert!(
            gap.iter().any(|p| p.a() == 120) && gap.iter().any(|p| p.a() == 70),
            "hatched, not flat"
        );
        let plain = cappi_image(&grid, table, false);
        assert!(plain.pixels[24..].iter().all(|p| p.a() == 0));
    }
}

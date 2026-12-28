//! A pinned place in the air: a spot and a height above the sea that stay put while the view is
//! turned, the cut moved and scans stepped, read from the same gate in every view. Beside it,
//! what is said of any reading: whether a beam measured it, which gate it is, and how much of
//! that beam the terrain hides on its way there.

use super::section_window::Say;
use super::*;
use crate::ui::workstation as ws;
use wxdata::columns::{Gate, Place, Support};

const PIN: egui::Color32 = egui::Color32::from_rgb(110, 235, 170);
/// Scans whose readings of the pinned place are kept beside it.
const TRAIL: usize = 6;
/// How far apart the ground is looked at along a beam, km.
const STEP_KM: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pin {
    pub ll: [f64; 2],
    /// Km above sea level.
    pub msl_km: f32,
}

impl Pin {
    /// `None` for a damaged one.
    pub fn sound(self) -> Option<Self> {
        let [lon, lat] = self.ll;
        let sound = lon.abs() <= 180.0 && lat.abs() <= 89.0 && (-1.0..=30.0).contains(&self.msl_km);
        sound.then_some(self)
    }
}

/// What the pinned place read in the scans stepped through, oldest first.
#[derive(Default)]
pub(crate) struct Trail {
    of: Option<(Pin, String, Moment)>,
    seen: Vec<(i64, String)>,
}

/// The highest angle the ground stands up to along the way to a place, degrees, looking from an
/// antenna `antenna_km` above the sea; `None` until all of the ground is known.
fn horizon(
    from: [f64; 2],
    to: [f64; 2],
    antenna_km: f64,
    mut ground: impl FnMut(f64, f64) -> Option<f64>,
) -> Option<f64> {
    let (km, toward) = crate::geo::great_circle(from, to);
    let steps = (km / STEP_KM).ceil().max(1.0) as usize;
    let mut highest = f64::NEG_INFINITY;
    let mut whole = true;
    for i in 1..=steps {
        let at = km * i as f64 / steps as f64;
        let p = crate::geo::destination_point(from, toward, at);
        match ground(p[0], p[1]) {
            Some(m) => {
                let up = crate::elevation::terrain_angle_deg(antenna_km * 1000.0, m, at);
                highest = highest.max(up);
            }
            None => whole = false,
        }
    }
    whole.then_some(highest)
}

impl HookEchoApp {
    /// How much of the beam at `elevation` the terrain hides before it gets to `ll`, 0 to 1;
    /// `None` while the ground on the way is not known.
    fn terrain_hides(
        &mut self,
        pane: usize,
        ll: [f64; 2],
        elevation: f32,
        ctx: &egui::Context,
    ) -> Option<f32> {
        let site = self.views[pane].site.as_deref();
        let site = site.and_then(wxdata::sites::site_by_id)?;
        let from = [f64::from(site.longitude), f64::from(site.latitude)];
        let antenna = self.antenna_msl_km(pane)?;
        let up = horizon(from, ll, antenna, |lon, lat| {
            self.request_ground(lon, lat, ctx);
            match self.terrain.ground(lon, lat) {
                terrain_cache::Ground::Known { msl_m, .. } => Some(msl_m),
                _ => None,
            }
        })?;
        Some(crate::elevation::blockage_fraction(
            up,
            f64::from(elevation),
        ))
    }

    /// The reading at `height` km above pane `pane`'s radar over `ll`: the value, and under it
    /// what it rests on. With `filled`, what the display shows between beams is said too, as the
    /// estimate it is.
    pub(super) fn say_reading(
        &mut self,
        pane: usize,
        say: &Say,
        place: &Place,
        (ll, height): ([f64; 2], f32),
        filled: bool,
        ctx: &egui::Context,
    ) -> (String, String) {
        let (mut value, mut detail) = say.reading(place, height, filled);
        if let Support::In(b) = place.support(height) {
            if let Some(hidden) = self.terrain_hides(pane, ll, b.elevation_deg, ctx) {
                if hidden >= 0.5 && b.gate == Gate::NoEcho {
                    value = "Blocked by terrain".into();
                }
                if hidden >= 0.05 {
                    let part = (hidden * 100.0).round();
                    detail.push_str(&format!(
                        "\nTerrain hides about {part:.0}% of this beam on its way"
                    ));
                }
            }
        }
        (value, detail)
    }

    /// The ground under `ll`, m above the sea, asked for when it is not here.
    pub(super) fn ground_under(&mut self, ll: [f64; 2], ctx: &egui::Context) -> Option<f64> {
        self.request_ground(ll[0], ll[1], ctx);
        match self.terrain.ground(ll[0], ll[1]) {
            terrain_cache::Ground::Known { msl_m, .. } => Some(msl_m),
            _ => None,
        }
    }

    /// Pin the place `height` km above pane `idx`'s radar over `ll`.
    pub(super) fn pin_at(&mut self, idx: usize, ll: [f64; 2], height: f32) {
        let antenna = self.antenna_msl_km(idx).unwrap_or(0.0) as f32;
        self.views[idx].map_3d.pin = Pin {
            ll,
            msl_km: height + antenna,
        }
        .sound();
    }

    /// The pinned place's height above pane `idx`'s radar, km.
    pub(super) fn pin_height(&self, idx: usize, pin: &Pin) -> f32 {
        pin.msl_km - self.antenna_msl_km(idx).unwrap_or(0.0) as f32
    }

    /// The pinned place read from `place`, with what it read in the scans before.
    pub(super) fn pin_reading(
        &mut self,
        idx: usize,
        ui: &mut egui::Ui,
        t: &ws::Tokens,
        say: &Say,
        place: &Place,
        (filled, brief): (bool, bool),
    ) {
        let Some(pin) = self.views[idx].map_3d.pin else {
            return;
        };
        let ctx = ui.ctx().clone();
        let height = self.pin_height(idx, &pin);
        let site = self.views[idx].site.clone().unwrap_or_default();
        let at = (pin.ll, height);
        let (value, detail) = self.say_reading(idx, say, place, at, filled, &ctx);
        let line = format!("Pinned \u{b7} {site} \u{b7} {value}");
        ui.label(ws::text(line, 14.0, PIN).strong());
        let scan = self.views[idx].volume.as_ref().map(|v| v.time.timestamp());
        let trail = &mut self.cut_panels[idx].trail;
        let of = Some((pin, site, say.moment));
        if trail.of != of {
            trail.seen.clear();
            trail.of = of;
        }
        if let Some(scan) = scan {
            match trail.seen.binary_search_by_key(&scan, |s| s.0) {
                Ok(i) => trail.seen[i].1 = value,
                Err(i) => trail.seen.insert(i, (scan, value)),
            }
            // The ones nearest the scan shown stay.
            while trail.seen.len() > TRAIL {
                let far = |s: &(i64, String)| (s.0 - scan).abs();
                let first = far(&trail.seen[0]) >= far(&trail.seen[TRAIL]);
                trail.seen.remove(if first { 0 } else { TRAIL });
            }
        }
        if brief {
            return;
        }
        let trail: Vec<String> = (trail.seen.iter())
            .map(|(s, v)| format!("{} {v}", say.clock(s * 1000)))
            .collect();
        let antenna = self.antenna_msl_km(idx);
        let ground = self.ground_under(pin.ll, &ctx);
        let mut words = super::section_window::altitudes(say, f64::from(height), antenna, ground);
        words.push_str(&format!("\n{detail}"));
        ws::note(ui, t, words);
        if trail.len() > 1 {
            ws::note(ui, t, trail.join("  \u{b7}  "));
        }
    }

    /// The pin over the map: its foot on the ground, and in 3D a post up to its height.
    pub(super) fn paint_pin(
        &self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        let m = &self.views[idx].map_3d;
        let Some(pin) = m.pin else { return };
        if !(m.enabled && m.inspect) && !(self.section.open && self.section_pane() == idx) {
            return;
        }
        let to = |p: (f32, f32)| prect.min + egui::vec2(p.0, p.1);
        let w = crate::render::mercator::lonlat_to_world(pin.ll[0], pin.ll[1]);
        let foot = to(cam.world_to_screen(w, vp));
        let mut head = foot;
        if m.enabled {
            let vex = f64::from(m.vertical_exaggeration);
            let msl = f64::from(pin.msl_km);
            let up = crate::render3d::lonlat_alt_screen(&cam, vp, pin.ll[0], pin.ll[1], msl, vex);
            if let Some(p) = up {
                head = to(p);
                for (wide, color) in [(4.0, egui::Color32::from_black_alpha(200)), (2.0, PIN)] {
                    painter.line_segment([foot, head], egui::Stroke::new(wide, color));
                }
            }
        }
        pin_mark(painter, head);
    }
}

/// The pin's mark: a square, so it is told from the round cursor without its colour.
pub(super) fn pin_mark(painter: &egui::Painter, at: egui::Pos2) {
    let square = egui::Rect::from_center_size(at, egui::Vec2::splat(10.0));
    for (wide, color) in [(4.0, egui::Color32::from_black_alpha(210)), (2.0, PIN)] {
        let line = egui::Stroke::new(wide, color);
        painter.rect_stroke(square, 1.0, line, egui::StrokeKind::Middle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ridge_hides_what_is_behind_it_and_unknown_ground_says_nothing() {
        let (radar, near, far) = ([-105.0, 40.0], [-105.0, 40.1], [-105.0, 40.9]);
        // Flat at 1.6 km, with a 2.6 km ridge about 40 km out.
        let ground = |_: f64, lat: f64| {
            Some(if (40.33..40.38).contains(&lat) {
                2600.0
            } else {
                1600.0
            })
        };
        let up = horizon(radar, far, 1.63, ground).unwrap();
        assert!((1.0..1.8).contains(&up), "{up}");
        assert!(crate::elevation::blockage_fraction(up, 0.5) > 0.95);
        assert_eq!(crate::elevation::blockage_fraction(up, 3.0), 0.0);
        assert!(horizon(radar, near, 1.63, ground).unwrap() < 0.0);
        let holed = |lon: f64, lat: f64| ground(lon, lat).filter(|_| lat < 40.5);
        assert_eq!(horizon(radar, far, 1.63, holed), None);
    }

    #[test]
    fn a_damaged_pin_is_dropped() {
        let pin = |lat, msl_km| Pin {
            ll: [-97.0, lat],
            msl_km,
        };
        assert!(pin(35.0, 3.0).sound().is_some());
        assert!(pin(f64::NAN, 3.0).sound().is_none());
        assert!(pin(35.0, 400.0).sound().is_none());
    }
}

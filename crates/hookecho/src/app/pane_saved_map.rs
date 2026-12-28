//! The map of a saved case on a pane: where it ends, which pieces of it are missing, and whose it
//! is. It is drawn from the case's own tiles ([`crate::vector_tiles::VectorTileManager::set_pack`]).

use super::*;
use crate::map_pack::{Area, Drawn};
use crate::render::mercator::{lonlat_to_world, world_to_lonlat, Camera};
use crate::tiles::BasemapStyle;

const EDGE: egui::Color32 = egui::Color32::from_rgb(255, 196, 84);

/// The outline of a box of world coordinates on the screen, in short steps so that it bends with
/// the globe. `None` when some of it is out of sight behind.
fn outline(
    (x0, y0): (f64, f64),
    (x1, y1): (f64, f64),
    prect: egui::Rect,
    cam: &Camera,
    vp: (f32, f32),
) -> Option<Vec<egui::Pos2>> {
    const STEPS: usize = 12;
    let corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)];
    let mut out = Vec::with_capacity(4 * STEPS + 1);
    for side in corners.windows(2) {
        for i in 0..STEPS {
            let t = i as f64 / STEPS as f64;
            let at = |a: f64, b: f64| a + (b - a) * t;
            let w = (at(side[0].0, side[1].0), at(side[0].1, side[1].1));
            let (x, y) = cam.world_to_screen(w, vp);
            if x < -9.0e5 {
                return None;
            }
            out.push(prect.min + egui::vec2(x, y));
        }
    }
    out.push(out[0]);
    Some(out)
}

fn of_area(a: &Area, prect: egui::Rect, cam: &Camera, vp: (f32, f32)) -> Option<Vec<egui::Pos2>> {
    let nw = lonlat_to_world(a.west, a.north);
    let se = lonlat_to_world(a.east, a.south);
    outline(nw, se, prect, cam, vp)
}

impl HookEchoApp {
    /// The map pane `idx` is drawn on. A saved case with a map of its own is on that: no other
    /// source may be kept, so a satellite or street style gives way to the plain map.
    pub(crate) fn basemap_drawn(&self, idx: usize, dark: bool) -> BasemapStyle {
        let style = self.views[idx].basemap.resolve(dark);
        let plain =
            style == BasemapStyle::None || (style.vector_palette().is_some() && !style.is_raster());
        if self.vtiles.pack().is_none() || plain {
            return style;
        }
        match dark {
            true => BasemapStyle::Dark,
            false => BasemapStyle::Light,
        }
    }

    /// What the view of the active pane lacks of the saved map, if it lacks something.
    pub(crate) fn saved_map_note(&self) -> Option<&'static str> {
        let pack = self.vtiles.pack()?;
        let cam = &self.views[self.active].camera;
        let (lon, lat) = world_to_lonlat(cam.center.0, cam.center.1);
        if !pack.holds(lon, lat) {
            return Some("Past the edge of the saved map");
        }
        let holes = self.saved_map_holes(pack, cam, self.last_viewport);
        (!holes.is_empty()).then_some("Part of this map is not downloaded")
    }

    /// The tiles in view that belong to the pack and are not in it.
    fn saved_map_holes(
        &self,
        pack: &Drawn,
        cam: &Camera,
        vp: (f32, f32),
    ) -> Vec<crate::render::TileId> {
        let seen = self.vtiles.visible(cam, vp).into_iter().map(|v| v.id);
        let hole = |t: &crate::render::TileId| pack.wants(*t) && !pack.have.contains(t);
        seen.filter(hole).collect()
    }

    /// The edge of the saved map, its missing pieces and its credit.
    pub(crate) fn paint_saved_map(
        &self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: Camera,
        vp: (f32, f32),
    ) {
        let Some(pack) = self.vtiles.pack() else {
            return;
        };
        for t in self.saved_map_holes(pack, &cam, vp) {
            let n = (1u64 << t.0) as f64;
            let nw = (t.1 as f64 / n, t.2 as f64 / n);
            let se = (nw.0 + 1.0 / n, nw.1 + 1.0 / n);
            let Some(line) = outline(nw, se, prect, &cam, vp) else {
                continue;
            };
            let (a, c) = (line[0], line[24]); // opposite corners
            let (b, d) = (line[12], line[36]);
            let ink = egui::Stroke::new(1.0, EDGE.gamma_multiply(0.22));
            // Hatched, so that it is not taken for open country.
            const LINES: usize = 9;
            for i in 1..LINES * 2 {
                let t = i as f32 / LINES as f32;
                let (p, q) = match t <= 1.0 {
                    true => (a.lerp(b, t), a.lerp(d, t)),
                    false => (b.lerp(c, t - 1.0), d.lerp(c, t - 1.0)),
                };
                painter.line_segment([p, q], ink);
            }
        }
        let named = std::cell::Cell::new(false);
        for (i, a) in pack.areas.iter().enumerate() {
            let Some(line) = of_area(a, prect, &cam, vp) else {
                continue;
            };
            if !prect.intersects(egui::Rect::from_points(&line)) {
                continue;
            }
            // Only where no other box goes on: a route is one strip, not a row of boxes.
            let open = |p: egui::Pos2| {
                let w = cam.screen_to_world((p.x - prect.left(), p.y - prect.top()), vp);
                let (lon, lat) = world_to_lonlat(w.0, w.1);
                let mut rest = pack.areas.iter().enumerate();
                !rest.any(|(k, b)| k != i && b.holds(lon, lat))
            };
            let line: Vec<_> = match pack.areas.len() {
                1 => line.windows(2).map(|w| [w[0], w[1]]).collect(),
                _ => {
                    let each = line.windows(2).map(|w| [w[0], w[1]]);
                    each.filter(|w| open(w[0].lerp(w[1], 0.5))).collect()
                }
            };
            let ink = egui::Stroke::new(1.5, EDGE.gamma_multiply(0.8));
            for side in line.chunk_by(|a, b| a[1] == b[0]) {
                let mut run: Vec<_> = side.iter().map(|s| s[0]).collect();
                run.extend(side.last().map(|s| s[1]));
                painter.extend(egui::Shape::dashed_line(&run, ink, 7.0, 5.0));
            }
            if named.get() {
                continue;
            }
            // Named where it crosses the view, nearest the middle.
            let mid = prect.center();
            let room = prect.shrink2(egui::vec2(20.0, 90.0));
            let on = line.iter().flat_map(|w| [w[0], w[0].lerp(w[1], 0.5)]);
            let near = on
                .filter(|p| room.contains(*p))
                .min_by(|a, b| a.distance_sq(mid).total_cmp(&b.distance_sq(mid)));
            let Some(at) = near else { continue };
            named.set(pack.areas.len() > 4);
            let font = egui::FontId::proportional(11.0);
            let words = painter.layout_no_wrap("Edge of the saved map".into(), font, EDGE);
            let mut spot = egui::Rect::from_center_size(at, words.size() + egui::vec2(10.0, 4.0));
            spot = spot.translate(egui::vec2(
                (prect.left() + 4.0 - spot.left()).max(0.0)
                    - (spot.right() - prect.right() + 4.0).max(0.0),
                0.0,
            ));
            painter.rect_filled(spot, 4.0, egui::Color32::from_black_alpha(190));
            painter.galley(spot.min + egui::vec2(5.0, 2.0), words, EDGE);
        }
        painter.text(
            egui::pos2(prect.left() + 6.0, prect.bottom() - 4.0),
            egui::Align2::LEFT_BOTTOM,
            match &pack.title {
                Some(t) => format!("{t} \u{b7} {}", crate::map_pack::CREDIT),
                None => crate::map_pack::CREDIT.into(),
            },
            egui::FontId::proportional(10.0),
            egui::Color32::from_gray(200).gamma_multiply(0.75),
        );
    }

    /// The page of saved areas, and what is done on it.
    pub(crate) fn offline_maps_page(&mut self, ctx: &egui::Context) {
        use crate::ui::map_picker::Place;
        use crate::ui::offline_areas::{Ask, Here};
        if !self.offline_areas.open {
            return;
        }
        let dark = ctx.theme() == egui::Theme::Dark;
        let context = match self.offline_areas.map_view() {
            Some((cam, size)) => self.map_preview(&cam, size),
            None => Default::default(),
        };
        let view = &self.views[self.active];
        let (lon, lat) = world_to_lonlat(view.camera.center.0, view.camera.center.1);
        let mut places = vec![Place {
            name: "the map",
            lon,
            lat,
        }];
        if let Some((lon, lat)) = self.chase_pos {
            places.push(Place {
                name: "where I am",
                lon,
                lat,
            });
        }
        let site = view.site.as_deref().and_then(wxdata::sites::site_by_id);
        places.extend(site.map(|s| Place {
            name: s.id,
            lon: f64::from(s.longitude),
            lat: f64::from(s.latitude),
        }));
        let picked = view.basemap.resolve(dark);
        let here = Here {
            places,
            now: self.map_in_use(dark),
            refused: crate::map_terms::saved_source(picked).err(),
            context,
        };
        let desk = &self.archive.offline;
        let ask = self
            .offline_areas
            .show(ctx, &mut self.drawer, &mut self.settings, desk, &here);
        match ask {
            Some(Ask::Do(a)) => self.offline_action(a, ctx),
            Some(Ask::Use(id)) => {
                self.settings.archive.areas.used = id;
                self.settings.save();
                ctx.request_repaint();
            }
            None => {}
        }
    }

    /// Which map the active pane is drawn on, in words: a saved one, the live one, or both.
    fn map_in_use(&self, dark: bool) -> String {
        let picked = self.views[self.active].basemap.resolve(dark);
        if let Some(p) = self.vtiles.pack() {
            let what = p
                .title
                .clone()
                .unwrap_or_else(|| "the map of the saved case".into());
            return match self.saved_map_note() {
                Some(note) => format!("{what}. {note}"),
                None => what,
            };
        }
        if picked.is_raster() || picked.vector_palette().is_none() {
            return format!("{}, live", picked.label());
        }
        let cam = &self.views[self.active].camera;
        let seen = self.vtiles.visible(cam, self.last_viewport);
        let of: Vec<_> = seen.iter().map(|v| self.vtiles.from_saved(&v.id)).collect();
        let own = of.iter().flatten().filter(|own| **own).count();
        let coarse = of.iter().flatten().count() - own;
        let name = picked.label();
        match (own, coarse) {
            (_, 1..) => format!("{name}, no connection: saved pieces, less detailed in places"),
            (0, 0) => format!("{name}, live"),
            (n, _) if n == of.len() => format!("{name}, from your saved maps"),
            _ => format!("{name}, live and from your saved maps"),
        }
    }

    /// What the map preview of the Event Library shows, from the tiles the map is drawn with.
    pub(crate) fn map_preview(
        &mut self,
        cam: &Camera,
        size: (f32, f32),
    ) -> tornado_history_projection::map_context::Context {
        let seen = self.vtiles.visible(cam, size);
        self.vtiles.request_missing(&seen);
        self.vtiles.touch_visible(&seen);
        let (w, n) = {
            let c = cam.screen_to_world((0.0, 0.0), size);
            world_to_lonlat(c.0, c.1)
        };
        let (e, s) = {
            let c = cam.screen_to_world(size, size);
            world_to_lonlat(c.0, c.1)
        };
        tornado_history_projection::map_context::gather(&self.vtiles, [w, s, e, n])
    }
}

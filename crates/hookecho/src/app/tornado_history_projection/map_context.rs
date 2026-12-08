//! Roads and towns under the Tornado ID windows' small maps (the log's path map and the history's
//! projected path), so a track has a place: "it crossed I-44 north of Newcastle" rather than a
//! line in a black box. Read from the basemap's vector tiles already loaded for the main map, so
//! it costs no fetch; an area the main map has not been to shows none.

use crate::vector_tiles::VectorTileManager;
use egui::{Color32, Pos2, Rect, Stroke};

/// What a small map draws under its track, in lon/lat.
#[derive(Debug, Clone, Default)]
pub(crate) struct Context {
    /// Major roads: class (0 motorway, 1 trunk, 2 primary) and the line.
    pub roads: Vec<(u8, Vec<[f64; 2]>)>,
    /// Towns and cities, most important first.
    pub towns: Vec<Town>,
}

#[derive(Debug, Clone)]
pub(crate) struct Town {
    pub name: String,
    pub lon: f64,
    pub lat: f64,
    pub city: bool,
}

/// The roads and towns in a lon/lat box (west, south, east, north).
pub(crate) fn gather(tiles: &VectorTileManager, bounds: [f64; 4]) -> Context {
    use crate::render::mercator::{lonlat_to_world, world_to_lonlat};
    let [w, s, e, n] = bounds;
    let (x0, y1) = lonlat_to_world(w, s);
    let (x1, y0) = lonlat_to_world(e, n);
    let (roads, places) = tiles.context_in([[x0 as f32, y0 as f32], [x1 as f32, y1 as f32]]);
    let ll = |p: &[f32; 2]| {
        let (lon, lat) = world_to_lonlat(p[0] as f64, p[1] as f64);
        [lon, lat]
    };
    let mut towns: Vec<(&crate::vector_tiles::PlaceLabel, Town)> = places
        .into_iter()
        .map(|l| {
            let [lon, lat] = ll(&l.world);
            (
                l,
                Town {
                    name: l.name.clone(),
                    lon,
                    lat,
                    city: l.city,
                },
            )
        })
        .filter(|(_, t)| t.lon >= w && t.lon <= e && t.lat >= s && t.lat <= n)
        .collect();
    towns.sort_by_key(|(l, _)| (!l.city, l.rank));
    // The same town from two tiles' edges, once.
    let mut seen = std::collections::HashSet::new();
    let towns = towns
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| seen.insert(t.name.clone()))
        .collect();
    Context {
        roads: roads
            .into_iter()
            .map(|r| (r.class, r.pts.iter().map(ll).collect()))
            .collect(),
        towns,
    }
}

/// Paint the roads and as many town names as fit without overlapping each other or the `keep`
/// rects (the track's own labels), dim enough that the track stays the subject. Returns where
/// the names went.
pub(crate) fn paint(
    painter: &egui::Painter,
    area: Rect,
    context: &Context,
    to_screen: impl Fn(f64, f64) -> Pos2,
    keep: &[Rect],
    text: Color32,
) -> Vec<Rect> {
    for (class, line) in &context.roads {
        let (width, alpha) = match class {
            0 => (2.0, 0.42),
            1 => (1.5, 0.32),
            _ => (1.0, 0.24),
        };
        let pts: Vec<Pos2> = line.iter().map(|p| to_screen(p[0], p[1])).collect();
        painter.add(egui::Shape::line(
            pts,
            Stroke::new(width, text.gamma_multiply(alpha)),
        ));
    }
    let font = egui::FontId::proportional(10.0);
    let mut placed: Vec<Rect> = keep.to_vec();
    let mut names = Vec::new();
    for t in &context.towns {
        if names.len() >= 10 {
            break;
        }
        let at = to_screen(t.lon, t.lat);
        // Off the map, or its dot under a name already placed (a dot on the track is kept: a
        // town in its path is the one most worth naming).
        if !area.shrink(2.0).contains(at) || names.iter().any(|p: &Rect| p.contains(at)) {
            continue;
        }
        let ink = text.gamma_multiply(if t.city { 0.75 } else { 0.55 });
        let galley = painter.layout_no_wrap(t.name.clone(), font.clone(), ink);
        // Right of the dot, else left, below or above it: the first clear of the map's edge,
        // the names placed and the track.
        let size = galley.size();
        let right = Rect::from_min_size(at + egui::vec2(4.0, -size.y / 2.0), size);
        let left = Rect::from_min_size(at + egui::vec2(-4.0 - size.x, -size.y / 2.0), size);
        let below = Rect::from_min_size(at + egui::vec2(-size.x / 2.0, 10.0), size);
        let above = Rect::from_min_size(at + egui::vec2(-size.x / 2.0, -10.0 - size.y), size);
        let Some(r) = [right, left, below, above]
            .into_iter()
            .find(|r| area.contains_rect(*r) && !placed.iter().any(|p| p.intersects(*r)))
        else {
            continue;
        };
        painter.circle_filled(at, if t.city { 2.5 } else { 1.8 }, ink);
        painter.galley(r.min, galley, ink);
        placed.push(r.expand(2.0));
        names.push(r);
    }
    names
}

/// Small rects along a track on screen (its dots and the line between them), for [`paint`]'s
/// `keep`: a town's name is not written across the track.
pub(crate) fn along(track: &[Pos2]) -> Vec<Rect> {
    let mut out: Vec<Rect> = track
        .iter()
        .map(|p| Rect::from_center_size(*p, egui::vec2(12.0, 12.0)))
        .collect();
    for w in track.windows(2) {
        let steps = (w[0].distance(w[1]) / 8.0).ceil() as usize;
        for k in 1..steps {
            let p = w[0].lerp(w[1], k as f32 / steps as f32);
            out.push(Rect::from_center_size(p, egui::vec2(8.0, 8.0)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names never overlap each other or the track's own labels, and none is drawn off the map.
    #[test]
    fn town_names_give_way() {
        let ctx = egui::Context::default();
        let area = Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 100.0));
        let town = |name: &str, lon: f64| Town {
            name: name.into(),
            lon,
            lat: 0.0,
            city: false,
        };
        let context = Context {
            roads: vec![(0, vec![[0.0, 0.0], [100.0, 0.0]])],
            // Norman's dot under Moore's name, and one past the edge.
            towns: vec![
                town("Moore", 50.0),
                town("Norman", 60.0),
                town("Far", 500.0),
            ],
        };
        let keep = Rect::from_min_size(Pos2::new(150.0, 40.0), egui::vec2(40.0, 20.0));
        let mut names = Vec::new();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            names = paint(
                ui.painter(),
                area,
                &context,
                |lon, _| Pos2::new(lon as f32, 50.0),
                &[keep],
                Color32::WHITE,
            );
        });
        assert_eq!(
            names.len(),
            1,
            "Norman gives way to Moore, Far is off the map"
        );
        assert!(area.contains_rect(names[0]) && !names[0].intersects(keep));
    }
}

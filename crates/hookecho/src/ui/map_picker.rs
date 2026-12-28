//! Choosing the map to keep with a saved case: where, how wide and how detailed, on a small map,
//! with what that comes to.

use crate::app::map_context::{self, Context};
use crate::map_pack::{self as pack, Area, MapChoice, MapPack, Relief, Route, Shown};
use crate::offline_case as store;
use crate::render::mercator::{lonlat_to_world, world_to_lonlat, Camera};
use crate::storage::human;
use crate::ui::a11y::Named as _;
use crate::ui::event_window::GAP;

/// Tiles one map may be. Four downloads, each started by hand.
const MOST: u64 = 4 * pack::PART_TILES as u64;
const HEIGHT: f32 = 190.0;
const EDGE: egui::Color32 = egui::Color32::from_rgb(255, 196, 84);

/// What an area comes to.
#[derive(Clone, Copy, Default, PartialEq)]
struct Cost {
    tiles: u64,
    /// Not in any map here.
    new: usize,
    bytes: u64,
}

#[derive(Default)]
pub struct Picker {
    /// Where the area is, once it was moved from where it began.
    center: Option<(f64, f64)>,
    /// On a phone a finger on the small map scrolls the page until this is on.
    moving: bool,
    cost: Option<(MapPack, u64, Cost)>,
    /// The points of a route.
    pub route: Vec<[f64; 2]>,
    /// Kilometres across the small map while a route is drawn on it.
    across: f64,
    /// The small map as it was last drawn.
    view: Option<(Camera, (f32, f32))>,
}

/// The place an area may be centred on.
pub struct Place<'a> {
    pub name: &'a str,
    pub lon: f64,
    pub lat: f64,
}

impl Picker {
    /// The small map to have ready, while it is on screen.
    pub fn view(&mut self) -> Option<(Camera, (f32, f32))> {
        self.view.take()
    }

    fn cost(&mut self, m: &MapPack, library: &store::Library) -> Cost {
        let rev = store::map_rev();
        if let Some((_, _, c)) = self.cost.as_ref().filter(|c| c.0 == *m && c.1 == rev) {
            return *c;
        }
        let mut c = Cost {
            tiles: MOST + 1,
            ..Cost::default()
        };
        if m.bounded() {
            c.tiles = (m.wanted().len() + m.wanted_relief().len()) as u64;
        }
        if c.tiles <= MOST {
            let (map, ground) = library.new_tiles(m);
            c.new = map.len() + ground.len();
            c.bytes = pack::estimate(&map) + ground.len() as u64 * pack::RELIEF_BYTES;
        }
        self.cost = Some((m.clone(), rev, c));
        c
    }

    /// The controls for a strip along a route, `strip` kilometres wide.
    #[allow(clippy::too_many_arguments)]
    pub fn along(
        &mut self,
        ui: &mut egui::Ui,
        choice: &mut MapChoice,
        strip: &mut f64,
        relief: Option<u8>,
        places: &[Place],
        context: &Context,
        library: &store::Library,
    ) -> Option<(MapPack, u64)> {
        let first = places.first()?;
        if self.across < 1.0 {
            self.across = 250.0;
        }
        let center = self.center.unwrap_or((first.lon, first.lat));
        let area = Area::around(center.0, center.1, self.across / 2.0, choice.depth);
        let route = Route {
            points: self.route.clone(),
            half: *strip / 2.0,
            depth: choice.depth,
        };
        let whole = route.points.len() > 1;
        let hit = self.preview(ui, area, self.across, places, None, context, Some(&route));
        let full = self.route.len() >= Route::MOST;
        if let Some(p) = hit.filter(|_| !full) {
            self.route.push(p);
        }
        ui.horizontal_wrapped(|ui| {
            ui.weak("Tap the map for each point of the route, or");
            let here = ui.add_enabled(!full, egui::Button::new("Add its middle"));
            if here
                .named("Add the middle of the map to the route")
                .clicked()
            {
                self.route.push([center.0, center.1]);
            }
            let any = !self.route.is_empty();
            if ui
                .add_enabled(any, egui::Button::new("Undo point"))
                .clicked()
            {
                self.route.pop();
            }
            if ui.add_enabled(any, egui::Button::new("Clear")).clicked() {
                self.route.clear();
            }
        });
        ui.horizontal_wrapped(|ui| {
            self.moves(ui, places);
            if ui.button("Closer").clicked() {
                self.across = (self.across / 2.0).max(10.0);
            }
            if ui.button("Wider").clicked() {
                self.across = (self.across * 2.0).min(3000.0);
            }
        });
        let wide = egui::Slider::new(strip, 10.0..=100.0)
            .step_by(5.0)
            .suffix(" km wide");
        ui.add(wide).named("Width of the strip");
        detail(ui, choice);
        shown(ui, &mut choice.shown);
        if !whole {
            ui.weak("Two points or more make a route.");
            return None;
        }
        ui.weak(format!(
            "{} points, {:.0} km",
            route.points.len(),
            route.km()
        ));
        let mut m = MapPack::along(route, choice.shown);
        m.relief = relief.map(empty);
        self.sum(ui, &m, library).map(|bytes| (m, bytes))
    }

    /// The controls that move the small map.
    fn moves(&mut self, ui: &mut egui::Ui, places: &[Place]) {
        if crate::platform::phone_layout() {
            let word = format!("{}  Move", egui_phosphor::regular::ARROWS_OUT);
            let b = ui.add(egui::Button::new(word).selected(self.moving));
            if b.named_toggle("Move the map by dragging", self.moving)
                .clicked()
            {
                self.moving = !self.moving;
            }
            ui.weak("or centre on");
        } else {
            ui.weak("Drag the map, or centre it on");
        }
        for p in places {
            if ui.button(p.name).clicked() {
                self.center = Some((p.lon, p.lat));
            }
        }
    }

    /// What `m` comes to. The bytes it brings, if it is one that can be saved.
    fn sum(&mut self, ui: &mut egui::Ui, m: &MapPack, library: &store::Library) -> Option<u64> {
        let c = self.cost(m, library);
        if c.tiles > MOST {
            ui.colored_label(
                GAP,
                "That is too much map. Make it smaller or less detailed.",
            );
            return None;
        }
        let mut words = match c.new {
            0 => "All of this map is on this device already.".to_string(),
            _ => format!("Map: about {}", human(c.bytes)),
        };
        if c.new > 0 && (c.new as u64) < c.tiles {
            let here = c.tiles - c.new as u64;
            words += &format!(", {here} of {} pieces are here already", c.tiles);
        }
        let parts =
            (c.new.div_ceil(pack::PART_TILES)).max(c.bytes.div_ceil(store::PART_STOP) as usize);
        if parts > 1 {
            words += &format!(", in {parts} downloads, each started by you");
        }
        ui.label(words);
        ui.weak(format!(
            "From {}. Satellite and other map styles may not be kept, so a saved map is this one.",
            pack::CREDIT
        ));
        Some(c.bytes)
    }

    /// The controls. The area, and the bytes it brings, once it is one that can be saved.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        choice: &mut MapChoice,
        places: &[Place],
        saved: Option<&MapPack>,
        context: &Context,
        library: &store::Library,
    ) -> Option<(Area, u64)> {
        let (m, bytes) = self.square(ui, choice, None, places, saved, context, library)?;
        Some((m.areas[0], bytes))
    }

    /// The controls for a square, with terrain at the zoom `relief` if that is wanted.
    #[allow(clippy::too_many_arguments)]
    pub fn square(
        &mut self,
        ui: &mut egui::Ui,
        choice: &mut MapChoice,
        relief: Option<u8>,
        places: &[Place],
        saved: Option<&MapPack>,
        context: &Context,
        library: &store::Library,
    ) -> Option<(MapPack, u64)> {
        let first = places.first()?;
        let center = self.center.unwrap_or((first.lon, first.lat));
        let area = Area::around(center.0, center.1, choice.width / 2.0, choice.depth);
        self.preview(ui, area, choice.width, places, saved, context, None);
        ui.horizontal_wrapped(|ui| self.moves(ui, places));
        let wide = egui::Slider::new(&mut choice.width, 20.0..=800.0)
            .logarithmic(true)
            .step_by(10.0)
            .suffix(" km across");
        ui.add(wide).named("Map width");
        detail(ui, choice);
        shown(ui, &mut choice.shown);
        let mut m = MapPack::new(area, choice.shown);
        m.relief = relief.map(empty);
        self.sum(ui, &m, library).map(|bytes| (m, bytes))
    }

    #[allow(clippy::too_many_arguments)]
    fn preview(
        &mut self,
        ui: &mut egui::Ui,
        area: Area,
        width: f64,
        places: &[Place],
        saved: Option<&MapPack>,
        context: &Context,
        route: Option<&Route>,
    ) -> Option<[f64; 2]> {
        let size = egui::vec2(ui.available_width(), HEIGHT);
        let sense = match crate::platform::phone_layout() && !self.moving {
            true if route.is_some() => egui::Sense::click(),
            true => egui::Sense::hover(),
            false if route.is_some() => egui::Sense::click_and_drag(),
            false => egui::Sense::drag(),
        };
        let (rect, r) = ui.allocate_exact_size(size, sense);
        let r = r.named("Map area");
        let (lon, lat) = area.center();
        // The area takes three quarters of the height.
        let world = width / (40_075.0 * lat.to_radians().cos().max(0.1));
        let mut cam = Camera {
            center: lonlat_to_world(lon, lat),
            zoom: (f64::from(HEIGHT) * 0.75 / 256.0 / world).log2(),
            pitch: 0.0,
            bearing: 0.0,
        };
        let vp = (size.x, size.y);
        if r.dragged() {
            let (dx, dy) = (r.drag_delta().x, r.drag_delta().y);
            cam.center = cam.screen_to_world((vp.0 / 2.0 - dx, vp.1 / 2.0 - dy), vp);
            self.center = Some(world_to_lonlat(cam.center.0, cam.center.1));
        }
        self.view = Some((cam, vp));
        let painter = ui.painter_at(rect);
        let look = ui.visuals();
        painter.rect_filled(rect, 4.0, look.extreme_bg_color);
        let at = |lon: f64, lat: f64| {
            let (x, y) = cam.world_to_screen(lonlat_to_world(lon, lat), vp);
            rect.min + egui::vec2(x, y)
        };
        let frame = |a: &Area| egui::Rect::from_two_pos(at(a.west, a.north), at(a.east, a.south));
        for a in saved.iter().flat_map(|m| &m.areas) {
            painter.rect_filled(frame(a), 0.0, EDGE.gamma_multiply(0.12));
        }
        map_context::paint(&painter, rect, context, at, &[], look.strong_text_color());
        let mut named = Vec::new();
        for p in places.iter().rev() {
            let c = at(p.lon, p.lat);
            painter.circle_filled(c, 3.5, EDGE);
            // Two in one spot are named once.
            if named
                .iter()
                .any(|n: &egui::Pos2| (*n - c).abs().max_elem() < 60.0)
            {
                continue;
            }
            named.push(c);
            painter.text(
                c + egui::vec2(6.0, 0.0),
                egui::Align2::LEFT_CENTER,
                p.name,
                egui::FontId::proportional(11.0),
                EDGE,
            );
        }
        let edge = egui::Stroke::new(2.0, EDGE);
        if let Some(r) = route {
            // The strip under its line, the line under its points.
            let half = r.half / width * f64::from(HEIGHT) * 0.75;
            let line: Vec<_> = r.points.iter().map(|p| at(p[0], p[1])).collect();
            for w in line.windows(2) {
                let strip = egui::Stroke::new(2.0 * half as f32, EDGE.gamma_multiply(0.18));
                painter.line_segment([w[0], w[1]], strip);
            }
            painter.add(egui::Shape::line(line.clone(), edge));
            for p in line {
                painter.circle_filled(p, 4.0, EDGE);
            }
            let c = rect.center();
            for d in [egui::vec2(6.0, 0.0), egui::vec2(0.0, 6.0)] {
                painter.line_segment([c - d, c + d], look.widgets.active.fg_stroke);
            }
        } else {
            painter.rect_stroke(frame(&area), 0.0, edge, egui::StrokeKind::Middle);
        }
        painter.rect_stroke(
            rect,
            4.0,
            look.widgets.noninteractive.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let hit = r
            .interact_pointer_pos()
            .filter(|_| r.clicked() && route.is_some())?;
        let w = cam.screen_to_world((hit.x - rect.left(), hit.y - rect.top()), vp);
        let (lon, lat) = world_to_lonlat(w.0, w.1);
        Some([lon, lat])
    }
}

/// Terrain wanted at `zoom`, none of it here yet.
fn empty(zoom: u8) -> Relief {
    Relief {
        zoom,
        tiles: Default::default(),
    }
}

/// How detailed the map is.
fn detail(ui: &mut egui::Ui, choice: &mut MapChoice) {
    let word = |d: u8| pack::DEPTHS.iter().find(|x| x.0 == d).map_or("", |x| x.1);
    ui.horizontal(|ui| {
        ui.label("Detail");
        let detail = egui::ComboBox::from_id_salt("map-detail")
            .selected_text(word(choice.depth))
            .show_ui(ui, |ui| {
                for (d, name) in pack::DEPTHS {
                    let words = format!("{name} (zoom 0 to {d})");
                    ui.selectable_value(&mut choice.depth, d, words);
                }
            });
        detail.response.named("Map detail");
    });
}

/// What the saved map shows. True when that was changed.
pub fn shown(ui: &mut egui::Ui, s: &mut Shown) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.weak("Show");
        let a = ui.checkbox(&mut s.sites, "Radar sites").changed();
        let b = ui.checkbox(&mut s.borders, "State and county lines");
        let c = ui.checkbox(&mut s.names, "Place names").changed();
        a | b.changed() | c
    })
    .inner
}

/// One line about a map that is here.
pub fn words(m: &MapPack) -> String {
    let depth = |d: u8| {
        let name = pack::DEPTHS.iter().rev().find(|x| x.0 <= d);
        name.map_or("overview", |x| x.1).to_lowercase()
    };
    let one = |a: &Area| {
        let (w, h) = a.size();
        format!("{w:.0} by {h:.0} km, {}", depth(a.depth))
    };
    if let Some(r) = &m.route {
        let mut out = format!(
            "Route, {:.0} km, {:.0} km wide, {}",
            r.km(),
            2.0 * r.half,
            depth(r.depth)
        );
        if let Some(day) = m.dated() {
            out += &format!(", as of {day}");
        }
        return out;
    }
    let mut out = match m.areas.as_slice() {
        [a] => format!("Map, {}", one(a)),
        [a, rest @ ..] => format!("Map, {} and {} more", one(a), rest.len()),
        [] => "Map".into(),
    };
    if let Some(day) = m.dated() {
        out += &format!(", as of {day}");
    }
    out
}

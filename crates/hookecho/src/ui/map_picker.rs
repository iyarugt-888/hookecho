//! Choosing the map to keep with a saved case: where, how wide and how detailed, on a small map,
//! with what that comes to.

use crate::app::map_context::{self, Context};
use crate::map_pack::{self as pack, Area, MapChoice, MapPack, Shown};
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
    cost: Option<(Area, u64, Cost)>,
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

    fn cost(&mut self, area: Area, library: &store::Library) -> Cost {
        let rev = store::map_rev();
        if let Some((_, _, c)) = self.cost.filter(|c| c.0 == area && c.1 == rev) {
            return c;
        }
        let tiles = area.count();
        let mut c = Cost {
            tiles,
            ..Cost::default()
        };
        if tiles <= MOST {
            let new = library.new_tiles(area);
            (c.new, c.bytes) = (new.len(), pack::estimate(&new));
        }
        self.cost = Some((area, rev, c));
        c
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
        let first = places.first()?;
        let center = self.center.unwrap_or((first.lon, first.lat));
        let area = Area::around(center.0, center.1, choice.width / 2.0, choice.depth);
        self.preview(ui, area, choice.width, places, saved, context);
        ui.horizontal_wrapped(|ui| {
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
        });
        let wide = egui::Slider::new(&mut choice.width, 20.0..=800.0)
            .logarithmic(true)
            .step_by(10.0)
            .suffix(" km across");
        ui.add(wide).named("Map width");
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
        shown(ui, &mut choice.shown);
        let c = self.cost(area, library);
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
            words += ", the rest is here already";
        }
        let parts =
            (c.new.div_ceil(pack::PART_TILES)).max(c.bytes.div_ceil(store::PART_STOP) as usize);
        if parts > 1 {
            words += &format!(", in {parts} downloads, each started by you");
        }
        ui.label(words);
        ui.weak(format!(
            "From {}. Satellite and other map styles may not be kept, so a saved case is shown on this one.",
            pack::CREDIT
        ));
        Some((area, c.bytes))
    }

    fn preview(
        &mut self,
        ui: &mut egui::Ui,
        area: Area,
        width: f64,
        places: &[Place],
        saved: Option<&MapPack>,
        context: &Context,
    ) {
        let size = egui::vec2(ui.available_width(), HEIGHT);
        let sense = match crate::platform::phone_layout() && !self.moving {
            true => egui::Sense::hover(),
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
        painter.rect_stroke(frame(&area), 0.0, edge, egui::StrokeKind::Middle);
        painter.rect_stroke(
            rect,
            4.0,
            look.widgets.noninteractive.bg_stroke,
            egui::StrokeKind::Inside,
        );
    }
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

//! Drawing, watch zones and storm motion without a drag or a double tap: the map is moved under a
//! cross and points are put there by buttons. For a switch, a reader or a keyboard, whose press
//! lands on the middle of the map, and for a hand that cannot hold a finger down and move it.
use super::*;
use crate::app::{HookEchoApp, MapTool, Stroke2d};
use crate::ui::a11y::Named as _;

/// The finger's height and, at least, width.
const TALL: f32 = 48.0;

/// Where a line, or a storm's motion, put down by buttons has got to: in egui's memory, as it is
/// worth nothing once the tool is put away.
#[derive(Clone, Copy, Default, PartialEq)]
struct ByPoints {
    /// The newest stroke is still being added to.
    line: bool,
    /// Where the storm is; the next point is where it will be in an hour.
    storm: Option<[f64; 2]>,
}

fn state_id() -> Id {
    Id::new("tool_by_points")
}

/// The tools a finger drags, or finishes with a double tap.
fn takes_points(tool: MapTool) -> bool {
    matches!(
        tool,
        MapTool::Draw | MapTool::AlertZone | MapTool::StormTrack
    )
}

impl HookEchoApp {
    /// Close the ring being clicked out into a zone, which then asks for its name.
    pub(crate) fn close_zone(&mut self) {
        let mut ring = std::mem::take(&mut self.zone_pts);
        // The two clicks of the closing double-click each dropped a vertex on the same spot.
        ring.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
        let n = self.settings.alert_polygons.len() + 1;
        self.zone_naming = Some((ring, format!("Zone {n}")));
        self.tool = MapTool::Interrogate;
    }

    /// Whether the buttons for `takes_points` are on screen, in the corner of the notices.
    pub(crate) fn point_tool_open(&self) -> bool {
        crate::platform::phone_layout() && takes_points(self.tool)
    }

    /// What the active pane has under its middle.
    fn middle(&self) -> [f64; 2] {
        let (x, y) = self.views[self.active].camera.center;
        let (lon, lat) = crate::render::mercator::world_to_lonlat(x, y);
        [lon, lat]
    }

    /// The cross on the active pane and the buttons beside the map's own.
    pub(super) fn point_tool(&mut self, ctx: &egui::Context) {
        let was: ByPoints = ctx.data(|d| d.get_temp(state_id())).unwrap_or_default();
        let mut st = was;
        if !takes_points(self.tool) {
            st = ByPoints::default();
        } else {
            self.point_tool_shown(ctx, &mut st);
        }
        if st != was {
            ctx.data_mut(|d| d.insert_temp(state_id(), st));
        }
    }

    fn point_tool_shown(&mut self, ctx: &egui::Context, st: &mut ByPoints) {
        let map = self.chrome_rect;
        let n = self.views.len();
        let panes = crate::app::placed_pane_rects(self.maps_rect, n, self.pane_layout);
        let pane = panes.get(self.active).copied().unwrap_or(map);
        let painter = ctx
            .layer_painter(egui::LayerId::new(
                egui::Order::Background,
                Id::new("point_tool_cross"),
            ))
            .with_clip_rect(map);
        let mid = pane.center();
        for (w, c) in [(4.0, Color32::BLACK), (1.5, Color32::WHITE)] {
            for d in [vec2(1.0, 0.0), vec2(0.0, 1.0)] {
                painter.line_segment([mid - d * 14.0, mid - d * 4.0], (w, c));
                painter.line_segment([mid + d * 4.0, mid + d * 14.0], (w, c));
            }
        }
        let here = self.middle();
        // A lone point has no line to be seen by, nor a storm its motion.
        let lone = match self.tool {
            MapTool::Draw => self
                .strokes
                .last()
                .filter(|s| st.line && s.points.len() == 1)
                .map(|s| s.points[0]),
            _ => st.storm,
        };
        if let Some(p) = lone {
            let cam = self.views[self.active].camera;
            let w = crate::render::mercator::lonlat_to_world(p[0], p[1]);
            let (x, y) = cam.world_to_screen(w, (pane.width(), pane.height()));
            let at = pane.left_top() + vec2(x, y);
            painter.circle(at, 5.0, self.draw_color, (1.5, Color32::BLACK));
        }

        let (put, count, done, ready) = match self.tool {
            MapTool::Draw => {
                let n = self.strokes.last().filter(|_| st.line);
                let n = n.map_or(0, |s| s.points.len());
                (
                    "Add a point at the middle of the map",
                    n,
                    "Finish the line",
                    true,
                )
            }
            MapTool::AlertZone => {
                let n = self.zone_pts.len();
                (
                    "Add a corner at the middle of the map",
                    n,
                    "Close the zone and name it",
                    n >= 3,
                )
            }
            _ if st.storm.is_none() => ("The storm is at the middle of the map", 0, "", false),
            _ => ("In an hour it is at the middle of the map", 1, "", false),
        };
        let undo = count > 0 || (self.tool == MapTool::Draw && !self.strokes.is_empty());
        // Beside the control column, as wide as its words need and no wider than there is.
        let room = map.width() - crate::app::chrome::phone_tools_width(ctx) - 20.0;
        let (mut add, mut back, mut finish, mut cancel) = (false, false, false, false);
        let mut clear = false;
        // Above the card of a storm motion already there.
        let card = ctx
            .memory(|m| m.area_rect(Id::new("storm_track_card")))
            .filter(|_| self.tool == MapTool::StormTrack && !self.storm_tracks.tracks.is_empty())
            .filter(|r| {
                let bar = ctx.memory(|m| m.area_rect(Id::new("point_tool")));
                r.right() > map.right() - 10.0 - bar.map_or(room, |b| b.width())
            })
            .map(|r| r.top() - 8.0);
        let foot = card.unwrap_or(map.bottom() - 28.0).max(map.top() + 160.0);
        egui::Area::new(Id::new("point_tool"))
            .constrain_to(map)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(pos2(map.right() - 10.0, foot))
            .show(ctx, |ui| {
                ui.set_max_width(room);
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                ui.spacing_mut().button_padding.x = 6.0;
                if self.tool == MapTool::Draw {
                    ui.horizontal_wrapped(|ui| {
                        let names = ["Red", "Yellow", "Blue", "White"];
                        for (c, name) in crate::app::DRAW_COLORS.into_iter().zip(names) {
                            let on = self.draw_color == c;
                            let (r, b) =
                                ui.allocate_exact_size(vec2(TALL, TALL), egui::Sense::click());
                            ui.painter()
                                .circle(r.center(), 12.0, c, (1.0, Color32::BLACK));
                            if on {
                                ui.painter()
                                    .circle_stroke(r.center(), 16.0, (2.0, Color32::WHITE));
                            }
                            if b.named_toggle(&format!("{name} line"), on).clicked() {
                                self.draw_color = c;
                            }
                        }
                        let b = egui::Button::new("Clear").min_size(vec2(TALL, TALL));
                        clear = ui
                            .add_enabled(!self.strokes.is_empty(), b)
                            .named("Remove every line drawn")
                            .clicked();
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    let mut button = |on: bool, text: &str, name: &str| {
                        let b = egui::Button::new(text).min_size(vec2(TALL, TALL));
                        ui.add_enabled(on, b).named(name).clicked()
                    };
                    add = button(true, "Point", put);
                    back = button(undo, "Undo", "Take back the last one");
                    if !done.is_empty() {
                        finish = button(ready, "Done", done);
                    }
                    cancel = button(true, "Cancel", "Put the tool away");
                });
                // Heard as it changes: the count is only a mark on the map otherwise.
                let said = match (self.tool, count) {
                    (_, 0) => return,
                    (MapTool::Draw, n) => format!("{n} in this line"),
                    (MapTool::AlertZone, n) => format!("{n} corners"),
                    _ => "Now where it will be in an hour".into(),
                };
                crate::ui::reader::announce(ctx, Id::new("point_tool_count"), &said, false);
            });
        if add {
            match self.tool {
                MapTool::Draw => {
                    crate::app::draw_append(&mut self.strokes, here, self.draw_color, !st.line);
                    st.line = true;
                }
                MapTool::AlertZone => {
                    if self.zone_pts.last() != Some(&here) {
                        self.zone_pts.push(here);
                    }
                }
                _ => match st.storm.take() {
                    None => st.storm = Some(here),
                    // The same place twice is a storm that is going nowhere: ask again.
                    Some(from) if from == here => st.storm = Some(from),
                    Some(from) => {
                        let t0 = self.views[self.active]
                            .displayed_radar_time()
                            .unwrap_or_else(chrono::Utc::now);
                        self.storm_tracks.place(from, here, t0);
                    }
                },
            }
        } else if back {
            match self.tool {
                MapTool::Draw => {
                    let points = self
                        .strokes
                        .last_mut()
                        .map(|s: &mut Stroke2d| &mut s.points);
                    match points {
                        Some(p) if st.line && p.len() > 1 => {
                            p.pop();
                        }
                        _ => {
                            self.strokes.pop();
                            st.line = false;
                        }
                    }
                }
                MapTool::AlertZone => {
                    self.zone_pts.pop();
                }
                _ => st.storm = None,
            }
        } else if clear {
            self.strokes.clear();
            st.line = false;
        } else if finish {
            match self.tool {
                MapTool::AlertZone => self.close_zone(),
                _ => {
                    // One point is not a line, and would be kept with nothing to see.
                    if st.line && self.strokes.last().is_some_and(|s| s.points.len() < 2) {
                        self.strokes.pop();
                    }
                    st.line = false;
                }
            }
        } else if cancel {
            if st.line && self.strokes.last().is_some_and(|s| s.points.len() < 2) {
                self.strokes.pop();
            }
            self.zone_pts.clear();
            *st = ByPoints::default();
            self.tool = MapTool::Interrogate;
        }
    }
}

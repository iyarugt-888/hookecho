//! The cross-section as an analysis tool: where its line is placed (by hand, or through a watched
//! storm, which it then follows from scan to scan), its cursor and that cursor's mark on the map
//! and in the 3D cut, what its heights are measured from, and keeping all of it between runs and
//! in workspaces. The panel and the time-height history beside it are `section_window`.

use super::*;
use crate::storm_scans::{Link, Watch};
use crate::ui::xsection_window::GroundProfile;
use wxdata::columns::LineColumns;
use xsection_edit::SectionLine;

/// Columns sampled along the line, and rows drawn.
/// The cursor stands on a column, so what is read is what is drawn; one is in the middle.
pub(super) const COLUMNS: usize = 361;
const ROWS: usize = 150;

/// A share of the way along, on the nearest column.
pub(super) fn on_column(share: f64) -> f64 {
    let last = (COLUMNS - 1) as f64;
    (share.clamp(0.0, 1.0) * last).round() / last
}

/// How long a section through a storm is at first, km.
const THROUGH_KM: f64 = 60.0;
/// A storm's row belongs to the scan shown within this many seconds.
const SAME_SCAN_S: i64 = 150;
/// A line farther than this from the radar cannot be sampled by it.
const REACH_KM: f64 = 460.0;
pub(super) const CURSOR: egui::Color32 = egui::Color32::from_rgb(255, 240, 120);

/// What the panel's zero is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HeightRef {
    #[default]
    Radar,
    Sea,
    Ground,
}

impl HeightRef {
    pub(super) const ALL: [Self; 3] = [Self::Radar, Self::Sea, Self::Ground];

    pub(super) fn words(self) -> &'static str {
        match self {
            Self::Radar => "above the radar",
            Self::Sea => "above sea level",
            Self::Ground => "above the ground",
        }
    }
}

/// Which way a section runs through a storm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Through {
    Along,
    Across,
    /// Its motion is not known.
    WestEast,
}

/// The storm a line moves with: the line's middle stays this far (km) and this way (degrees) from
/// the storm's centre.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Anchor {
    pub watch: u64,
    pub km: f64,
    pub toward: f64,
}

/// The section as it is kept between runs and in workspaces.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SavedSection {
    pub line: Option<[[f64; 2]; 2]>,
    pub anchor: Option<Anchor>,
    pub moment: Moment,
    /// Km from the line's first end and km above the radar.
    pub cursor: Option<[f64; 2]>,
    pub height: HeightRef,
    pub top_km: f32,
    /// Draw between the beams too.
    pub fill: bool,
    pub storm_relative: bool,
    pub cut_3d: bool,
    pub beams: bool,
    /// The time-height page rather than the section.
    pub history: bool,
    /// The history shows the strongest gate near the storm's centre, not the one over it.
    pub strongest: bool,
    pub open: bool,
}

impl Default for SavedSection {
    fn default() -> Self {
        Self {
            line: None,
            anchor: None,
            moment: Moment::Reflectivity,
            cursor: None,
            height: HeightRef::Radar,
            top_km: 18.0,
            fill: false,
            storm_relative: false,
            cut_3d: false,
            beams: true,
            history: false,
            strongest: false,
            open: false,
        }
    }
}

impl SavedSection {
    /// With a damaged file's numbers dropped or bounded.
    pub fn sound(mut self) -> Self {
        let place = |p: &[f64; 2]| p[0].abs() <= 180.0 && p[1].abs() <= 89.0;
        self.line = self.line.filter(|l| l.iter().all(place) && l[0] != l[1]);
        self.anchor = self
            .anchor
            .filter(|a| a.km.is_finite() && a.km.abs() <= REACH_KM && a.toward.is_finite());
        self.cursor = self.cursor.filter(|c| {
            c.iter()
                .all(|x| x.is_finite() && (0.0..=1000.0).contains(x))
        });
        self.top_km = if self.top_km.is_finite() {
            self.top_km.clamp(3.0, 20.0)
        } else {
            18.0
        };
        self
    }
}

/// What the picture on the panel was drawn from.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Drawn {
    columns: usize,
    base: Vec<f32>,
    top_km: f32,
    fill: bool,
    motion: Option<(f32, f32)>,
    moment: Moment,
    palette: u64,
    theme: crate::settings::Theme,
}

/// The section's state while the app runs.
#[derive(Default)]
pub(crate) struct SectionTool {
    pub open: bool,
    pub kept: SavedSection,
    /// What the scan's beams measured along the line.
    pub columns: Option<Arc<LineColumns>>,
    /// The ground along the line.
    pub ground: GroundProfile,
    pub(super) drawn: Option<Drawn>,
    /// The line as it was placed, for Reset.
    placed: Option<(SectionLine, Option<Anchor>)>,
    /// The 3D cut and its cursor as this last left them, to tell a move made there.
    linked: Option<(
        crate::render3d::VerticalPlane,
        Option<volume_inspect::CutPoint>,
    )>,
    /// The cursor's mark on the map is being dragged.
    pub marking: bool,
    /// Why the line did not go with its storm in the scan shown.
    pub stayed: Option<&'static str>,
    /// Why the scan shown has no section.
    pub why: Option<&'static str>,
    /// A time-height column under the finger: its time, before it is let go.
    pub over: Option<i64>,
    /// The height read in the time-height page, km above the radar.
    pub at_km: Option<f32>,
}

impl HookEchoApp {
    /// The pane the section is sampled from.
    pub(super) fn section_pane(&self) -> usize {
        let pane = self.xsection_source.as_ref().map(|s| s.pane);
        pane.filter(|p| *p < self.views.len())
            .unwrap_or(self.active)
    }

    /// The storm the line moves with.
    pub(super) fn section_storm(&self) -> Option<&Watch> {
        let a = self.section.kept.anchor?;
        self.settings.watchlist.get(a.watch)
    }

    /// Where an anchored line belongs in the scan at `time`; why not, when it does not go along.
    fn anchored_line(&self, time: i64) -> Result<Option<SectionLine>, &'static str> {
        let (Some(a), Some(line)) = (self.section.kept.anchor, self.xsection_line()) else {
            return Ok(None);
        };
        let Some(w) = self.settings.watchlist.get(a.watch) else {
            return Ok(None);
        };
        match w.at(time, SAME_SCAN_S) {
            None => {
                Err("The storm has not been read in this scan yet; the line stays where it was")
            }
            Some(r) if r.link == Link::Missing => {
                Err("The storm was not found in this scan; the line stays where it was")
            }
            Some(r) if r.link == Link::Unsure => Err(
                "This may be another storm, so the line does not go along; it stays where it was",
            ),
            Some(r) => Ok(Some(
                line.moved_to(crate::geo::destination_point(r.ll, a.toward, a.km)),
            )),
        }
    }

    /// The line as pane `idx`'s scan at `time` is to be cut.
    pub(super) fn section_line_for(&self, time: DateTime<Utc>) -> Option<SectionLine> {
        let moved = self.anchored_line(time.timestamp()).ok().flatten();
        moved.or_else(|| self.xsection_line())
    }

    /// Move the line with its storm to the scan of pane `idx`.
    pub(super) fn section_follow(&mut self, idx: usize) {
        let Some(time) = self.views[idx].volume.as_ref().map(|v| v.time.timestamp()) else {
            return;
        };
        match self.anchored_line(time) {
            Ok(Some(l)) => {
                self.section.stayed = None;
                // Not for a rounding: the same place must stay the same line.
                let line = self.xsection_line().unwrap_or(l);
                if crate::geo::great_circle(line.midpoint(), l.midpoint()).0 > 0.01 {
                    self.xsection_pts = vec![l.a, l.b];
                }
            }
            Ok(None) => self.section.stayed = None,
            Err(why) => self.section.stayed = Some(why),
        }
    }

    /// The line has been moved by hand: an anchored one keeps its new place beside the storm.
    pub(super) fn section_reanchor(&mut self, idx: usize, line: SectionLine) {
        let Some(a) = self.section.kept.anchor else {
            return;
        };
        let time = self.views[idx].volume.as_ref().map(|v| v.time.timestamp());
        let row = self
            .settings
            .watchlist
            .get(a.watch)
            .and_then(|w| w.at(time?, SAME_SCAN_S))
            .filter(|r| r.link != Link::Missing);
        self.section.kept.anchor = row.map(|r| {
            let (km, toward) = crate::geo::great_circle(r.ll, line.midpoint());
            Anchor { km, toward, ..a }
        });
    }

    /// A line drawn by hand on the map.
    pub(super) fn section_placed(&mut self, idx: usize, ctx: &egui::Context) {
        self.section.kept.anchor = None;
        self.section.kept.cursor = None;
        self.section.kept.history = false;
        self.section.stayed = None;
        self.section.placed = self.xsection_line().map(|l| (l, None));
        self.section.open = true;
        self.build_xsection(idx, ctx);
    }

    /// Show the page again on the line there is.
    pub(crate) fn open_section(&mut self, ctx: &egui::Context) {
        self.section.open = true;
        self.drawer.raise("Cross-section");
        if self.phone_station() {
            self.dock.sheet = chrome::Sheet::Half;
        }
        if self.xsection_line().is_some() {
            self.build_xsection(self.section_pane(), ctx);
        }
    }

    /// Leave it: the line is kept, and comes back with the tool.
    pub(crate) fn close_section(&mut self) {
        self.section.open = false;
        self.xsection = None;
        self.xsection_tex = None;
        self.xsection_source = None;
        self.section.columns = None;
        self.section.drawn = None;
        self.section.linked = None;
        self.section.over = None;
        if self.tool == MapTool::CrossSection {
            self.tool = MapTool::Interrogate;
        }
    }

    /// The section tool was armed: an earlier line in this radar's reach is there to go on with.
    pub(crate) fn section_armed(&mut self, ctx: &egui::Context) {
        let Some(line) = self.xsection_line() else {
            return;
        };
        if self.within_reach(self.active, &line) {
            self.open_section(ctx);
        } else {
            self.xsection_pts.clear();
            self.section.kept.anchor = None;
        }
    }

    pub(super) fn within_reach(&self, idx: usize, line: &SectionLine) -> bool {
        let site = self.views[idx].site.as_deref();
        site.and_then(wxdata::sites::site_by_id).is_none_or(|s| {
            let radar = [f64::from(s.longitude), f64::from(s.latitude)];
            crate::geo::great_circle(radar, line.midpoint()).0 < REACH_KM
        })
    }

    /// Cut through a watched storm and move with it.
    pub(crate) fn section_through(&mut self, id: u64, way: Through, ctx: &egui::Context) {
        let Some(w) = self.settings.watchlist.get(id).cloned() else {
            return;
        };
        let pane = self.inspector_pane(&w.site).unwrap_or(self.active);
        let shown = self.shown_time(pane);
        let seen = |r: &&crate::storm_scans::Row| r.link != Link::Missing;
        let here = shown
            .and_then(|t| w.at(t, SAME_SCAN_S))
            .filter(seen)
            .cloned();
        let elsewhere = here.is_none();
        let Some(row) = here.or_else(|| w.rows.iter().rfind(seen).cloned()) else {
            self.toast(
                ToastKind::Info,
                "The storm has not been read in any scan yet",
            );
            return;
        };
        let bearing = match (way, w.motion()) {
            (Through::Along, Some(m)) => m.toward_deg,
            (Through::Across, Some(m)) => m.toward_deg + 90.0,
            _ => 90.0,
        };
        let wide = row.area_km2.map_or(0.0, crate::storm_scans::radius_km) * 4.0;
        let line = SectionLine::centred(
            row.ll,
            bearing.rem_euclid(360.0),
            THROUGH_KM.max(wide.min(150.0)),
        );
        let anchor = Anchor {
            watch: id,
            km: 0.0,
            toward: 0.0,
        };
        self.active = pane;
        self.storm_inspector.selected = Some(id);
        self.xsection_pts = vec![line.a, line.b];
        let k = &mut self.section.kept;
        k.anchor = Some(anchor);
        k.history = false;
        k.cursor = None;
        self.section.placed = Some((line, Some(anchor)));
        if elsewhere {
            self.storm_goto(&w.site, row.time, row.ll, ctx);
        } else if self.phone_station() {
            self.views[pane].camera.center =
                crate::render::mercator::lonlat_to_world(row.ll[0], row.ll[1]);
        }
        self.xsection_source = None;
        self.open_section(ctx);
        // On the storm, in the lowest beam over it.
        let foot = self.section.columns.as_ref().and_then(|c| {
            let beams = c.columns.get(c.index(c.length_km / 2.0))?;
            Some([c.length_km / 2.0, f64::from(beams.first()?.height_km)])
        });
        self.section.kept.cursor = foot;
    }

    /// The line as first placed, the whole height, measured cells only, and no cursor.
    pub(super) fn section_reset(&mut self, ctx: &egui::Context) {
        let pane = self.section_pane();
        if let Some((line, anchor)) = self.section.placed {
            self.xsection_pts = vec![line.a, line.b];
            self.section.kept.anchor = anchor;
        }
        let fresh = SavedSection::default();
        let k = &mut self.section.kept;
        (k.cursor, k.height, k.top_km, k.fill) = (None, fresh.height, fresh.top_km, fresh.fill);
        self.build_xsection(pane, ctx);
        self.sync_xsection_3d(pane);
    }

    /// The time-height page, on a place on the ground that is then kept with the storms.
    pub(super) fn section_history_here(&mut self, ll: [f64; 2]) {
        let pane = self.section_pane();
        let (Some(site), Some(time)) = (self.views[pane].site.clone(), self.shown_time(pane))
        else {
            return;
        };
        let near = |w: &&Watch| {
            w.pinned && w.site == site && crate::geo::great_circle(w.seeds[0].ll, ll).0 < 0.5
        };
        let known = self.settings.watchlist.storms.iter().find(near);
        let id = match known.map(|w| w.id) {
            Some(id) => id,
            None => {
                let seed = crate::storm_scans::Seed { time, ll };
                let name = Some(format!("Point {:.2}, {:.2}", ll[1], ll[0]));
                match self.settings.watchlist.add(&site, seed, name) {
                    Ok(id) => {
                        if let Some(w) = self.settings.watchlist.get_mut(id) {
                            w.pinned = true;
                        }
                        self.storm_inspector.revisit();
                        self.settings.save();
                        id
                    }
                    Err(why) => return self.toast(ToastKind::Error, why),
                }
            }
        };
        self.section_history(id);
    }

    /// The time-height page of a watched storm or place.
    pub(crate) fn section_history(&mut self, id: u64) {
        self.storm_inspector.selected = Some(id);
        self.section.kept.history = true;
        self.section.open = true;
        self.drawer.raise("Cross-section");
        if self.phone_station() {
            self.dock.sheet = chrome::Sheet::Half;
        }
    }

    /// The storm's motion (east, north, m/s) and its words, for storm-relative velocity.
    pub(super) fn section_motion(&self) -> Option<((f32, f32), String)> {
        let w = self.section_storm().or_else(|| {
            let id = self.storm_inspector.selected?;
            self.settings.watchlist.get(id)
        });
        let m = w?.motion()?;
        let (sin, cos) = m.toward_deg.to_radians().sin_cos();
        let ms = m.kmh / 3.6;
        let speed = if self.metric_in(self.section_pane()) {
            format!("{:.0} km/h", m.kmh)
        } else {
            format!("{:.0} mph", m.kmh / 1.609_344)
        };
        let toward = storm_track::compass(m.toward_deg);
        Some((
            ((ms * sin) as f32, (ms * cos) as f32),
            format!("{toward} {speed}"),
        ))
    }

    pub(super) fn section_antenna_km(&self) -> Option<f64> {
        let site = self.views[self.section_pane()].site.as_deref();
        site.and_then(wxdata::sites::site_by_id)
            .map(|s| (f64::from(s.elevation_meters) + wxdata::towers::tower_m(s.id)) / 1000.0)
    }

    /// The panel's zero, km above the radar, at a share (0 to 1) of the way along. `None` where the
    /// ground is not known.
    pub(super) fn section_zero(&self, share: f64) -> Option<f32> {
        let antenna = self.section_antenna_km();
        match self.section.kept.height {
            // The nearby radars' panel is measured from this one's antenna.
            _ if self.xs_fusion.on => Some(0.0),
            HeightRef::Radar => Some(0.0),
            HeightRef::Sea => antenna.map(|a| -a as f32),
            HeightRef::Ground => {
                let g = self.section.ground.at(share, 1.0)?;
                Some((g / 1000.0 - antenna?) as f32)
            }
        }
    }

    /// Whether the zero asked for is known all along; the radar's is used until it is.
    pub(super) fn section_zero_known(&self) -> bool {
        (0..=20).all(|i| self.section_zero(f64::from(i) / 20.0).is_some())
    }

    /// Draw the panel again if anything it shows has changed.
    pub(super) fn draw_section_panel(&mut self, ctx: &egui::Context) {
        let Some(columns) = self.section.columns.clone() else {
            return;
        };
        let known = self.section_zero_known();
        let n = columns.columns.len();
        let base: Vec<f32> = (0..n)
            .map(|c| {
                let share = c as f64 / (n - 1).max(1) as f64;
                self.section_zero(share).filter(|_| known).unwrap_or(0.0)
            })
            .collect();
        let k = &self.section.kept;
        let moment = self
            .xsection_source
            .as_ref()
            .map_or(self.xsection_moment, |s| s.moment);
        let motion = (k.storm_relative && moment == Moment::Velocity)
            .then(|| self.section_motion().map(|m| m.0))
            .flatten();
        let key = Drawn {
            columns: Arc::as_ptr(&columns) as usize,
            base,
            top_km: if self.xs_fusion.on { 18.0 } else { k.top_km },
            fill: k.fill,
            motion,
            moment,
            palette: self.palettes.gen,
            theme: self.settings.theme,
        };
        if self.section.drawn.as_ref() == Some(&key) && self.xsection_tex.is_some() {
            return;
        }
        let relative;
        let columns = match motion {
            Some(uv) => {
                relative = columns.storm_relative(uv);
                &relative
            }
            None => &*columns,
        };
        let section = columns.section(ROWS, key.top_km, |c| key.base[c], key.fill);
        let table = crate::colormap::effective_table(&self.palettes, moment, key.theme);
        let image = ui::xsection_window::to_measured_image(&section, &table);
        self.xsection_tex =
            Some(ctx.load_texture("xsection", image, egui::TextureOptions::NEAREST));
        self.xsection = Some(section);
        self.section.drawn = Some(key);
    }

    /// The ground under the cursor.
    pub(super) fn section_cursor_ll(&self) -> Option<[f64; 2]> {
        let [along, _] = self.section.kept.cursor?;
        let line = self.xsection_line()?;
        let share = (along / line.length_km().max(1e-9)).clamp(0.0, 1.0);
        Some([0, 1].map(|k| line.a[k] + (line.b[k] - line.a[k]) * share))
    }

    /// The cursor put over the place on the line nearest `ll`.
    pub(super) fn section_cursor_to(&mut self, ll: [f64; 2]) {
        let Some(line) = self.xsection_line() else {
            return;
        };
        let (km, toward) = crate::geo::great_circle(line.a, ll);
        let along = km * (toward - line.bearing()).to_radians().cos();
        let height = self.section.kept.cursor.map_or(1.0, |c| c[1]);
        let length = line.length_km().max(1e-9);
        self.section.kept.cursor = Some([on_column(along / length) * length, height]);
    }

    /// Carry the cursor and the line between the panel and pane `idx`'s 3D cut, whichever moved.
    pub(super) fn section_link_cut(&mut self, idx: usize, ctx: &egui::Context) {
        let linked = self.xsection_cut_3d && self.section.open;
        let (true, Some(line), Some(_)) = (linked, self.xsection_line(), self.smooth_vol_dims[idx])
        else {
            self.section.linked = None;
            return;
        };
        let m = &self.views[idx].map_3d;
        if !m.enabled {
            self.section.linked = None;
            return;
        }
        // Moved in the 3D view: the line goes there.
        if let (Some((left, _)), Some(now)) = (self.section.linked, m.plane) {
            if left.bearing_deg != now.bearing_deg || left.offset != now.offset {
                let half = self.smooth_vol_dims[idx].map_or(230.0, |d| d.2);
                let by = f64::from((now.offset - left.offset) * half);
                let next = line
                    .with_bearing(f64::from(now.bearing_deg - 90.0).rem_euclid(360.0))
                    .slid(by);
                self.set_xsection_line(idx, next, ctx);
            }
        }
        self.sync_xsection_3d(idx);
        let Some(cut) = self.cut_of(idx) else {
            return;
        };
        let was = self.section.linked.and_then(|l| l.1);
        let now = self.views[idx].map_3d.cut_point;
        if self.section.linked.is_some() && now != was {
            if let Some(p) = now {
                self.section_cursor_to(cut.ground(p.along_km));
                if let Some(c) = &mut self.section.kept.cursor {
                    c[1] = f64::from(p.height_km);
                }
            }
        } else {
            let place = self.section_cursor_ll().zip(self.section.kept.cursor);
            let point = place.map(|(ll, c)| volume_inspect::CutPoint {
                along_km: cut.along(ll),
                height_km: c[1] as f32,
            });
            self.views[idx].map_3d.cut_point = point;
        }
        let m = &self.views[idx].map_3d;
        self.section.linked = m.plane.map(|p| (p, m.cut_point));
    }

    /// The cursor on the map: a mark on the ground, and in 3D a post up to the height it reads.
    pub(super) fn paint_section_cursor(
        &self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        if !self.section.open || self.section.kept.history {
            return;
        }
        let m = &self.views[idx].map_3d;
        // The 3D cut draws its own.
        if m.enabled && m.inspect && self.xsection_cut_3d {
            return;
        }
        let (Some(ll), Some(c)) = (self.section_cursor_ll(), self.section.kept.cursor) else {
            return;
        };
        let to = |p: (f32, f32)| prect.min + egui::vec2(p.0, p.1);
        let w = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
        let ground = to(cam.world_to_screen(w, vp));
        let dark = egui::Stroke::new(4.0, egui::Color32::from_black_alpha(200));
        let line = egui::Stroke::new(2.0, CURSOR);
        if m.enabled {
            let vex = f64::from(m.vertical_exaggeration);
            let msl = self.antenna_msl_km(idx).unwrap_or(0.0) + c[1];
            let top = crate::render3d::lonlat_alt_screen(&cam, vp, ll[0], ll[1], msl, vex);
            if let Some(top) = top.map(to) {
                painter.line_segment([ground, top], dark);
                painter.line_segment([ground, top], line);
                painter.circle_stroke(top, 6.0, line);
            }
        }
        painter.circle_stroke(ground, 7.0, dark);
        painter.circle_stroke(ground, 7.0, line);
        for d in [egui::vec2(1.0, 0.0), egui::vec2(0.0, 1.0)] {
            for s in [-1.0, 1.0] {
                painter.line_segment([ground + d * 7.0 * s, ground + d * 13.0 * s], line);
            }
        }
    }

    /// Keep the section in the settings once it settles.
    pub(super) fn keep_section(&mut self, ctx: &egui::Context) {
        if self.obs_mode || ctx.input(|i| i.pointer.any_down() || i.any_touches()) {
            return;
        }
        let now = self.section_now();
        if self.settings.section != now {
            self.settings.section = now;
            self.settings.save();
        }
    }

    /// The section as it stands, to keep.
    pub(super) fn section_now(&self) -> SavedSection {
        SavedSection {
            line: self.xsection_line().map(|l| [l.a, l.b]),
            moment: self.xsection_moment,
            cut_3d: self.xsection_cut_3d,
            beams: self.xsection_beam_rise,
            open: self.section.open,
            ..self.section.kept.clone()
        }
    }

    /// For a workspace: nothing when no section is up.
    pub(super) fn section_to_keep(&self) -> Option<SavedSection> {
        (self.section.open && self.xsection_line().is_some()).then(|| self.section_now())
    }

    /// Put a kept section back. `open`: its page too, if it was up.
    pub(super) fn restore_section(&mut self, saved: &SavedSection, open: bool) {
        let mut saved = saved.clone().sound();
        let there = |a: &Anchor| self.settings.watchlist.get(a.watch).is_some();
        saved.anchor = saved.anchor.filter(there);
        self.close_section();
        self.xsection_pts = saved.line.map(|l| l.to_vec()).unwrap_or_default();
        self.xsection_moment = saved.moment;
        self.xsection_cut_3d = saved.cut_3d;
        self.xsection_beam_rise = saved.beams;
        self.section.placed = self.xsection_line().map(|l| (l, saved.anchor));
        self.section.open = open && saved.open;
        self.section.kept = saved;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_section_reads_back_and_a_damaged_one_is_bounded() {
        let kept = SavedSection {
            line: Some([[-97.7, 35.3], [-97.2, 35.4]]),
            anchor: Some(Anchor {
                watch: 3,
                km: 4.5,
                toward: 210.0,
            }),
            moment: Moment::Velocity,
            cursor: Some([12.0, 3.25]),
            height: HeightRef::Sea,
            top_km: 12.0,
            history: true,
            ..Default::default()
        };
        let text = serde_json::to_string(&kept).unwrap();
        let read: SavedSection = serde_json::from_str(&text).unwrap();
        assert_eq!(read.clone().sound(), kept);
        // A file from before a field was added still reads.
        let old: SavedSection = serde_json::from_str("{\"fill\":true}").unwrap();
        assert!(old.fill && old.top_km == 18.0);
        let bad = SavedSection {
            line: Some([[-97.7, 350.0], [-97.2, 35.4]]),
            cursor: Some([f64::NAN, 1.0]),
            top_km: 900.0,
            ..kept
        }
        .sound();
        assert_eq!((bad.line, bad.cursor, bad.top_km), (None, None, 20.0));
    }
}

//! The storm inspector's Places page: each storm followed against places on the ground, with the
//! corridor on the map and a line of distance over time. The geometry is `storm_impact`.
//!
//! Official warnings are listed apart from the estimates and are never made from them. Nothing
//! here sends a notification.

use super::storm_inspector::{Act, Page, StormInspector, COLORS};
use super::*;
use crate::storm_impact::{self as impact, Basis, ByHand, Estimate, Outlook, Withheld};
use crate::storm_scans::{self as scans, Link, Seed};
use crate::ui::a11y::Named as _;
use crate::ui::workstation as ws;

const MOST_PLACES: usize = 8;
/// An official warning that ran out is still named for this long.
const ENDED_S: i64 = 3600;
/// Storms further from every place than this are not picked up by "Follow the nearest".
const NEAR_KM: f64 = 150.0;

/// The part of this kept between runs.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ImpactPrefs {
    /// Ids of the saved places picked.
    pub places: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Place {
    pub id: String,
    pub name: String,
    pub ll: [f64; 2],
    /// One of the user's own, rather than a point dropped for now.
    pub saved: bool,
}

/// An official warning whose polygon holds a place.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Official {
    place: String,
    key: String,
    pub event: String,
    pub issued: Option<i64>,
    pub expires: Option<i64>,
    /// In the list last read.
    pub listed: bool,
}

#[derive(Default)]
pub(super) struct Impact {
    pub on: bool,
    /// The next press on the map drops a place.
    pub dropping: bool,
    /// Points dropped, gone with the app.
    pub spots: Vec<Place>,
    dropped: usize,
    /// The summary names the places and says where they are.
    pub detail: bool,
    seen: Vec<Official>,
}

pub(super) enum ImpactAct {
    Show,
    Pick(String),
    Drop,
    Forget(String),
    Keep(String),
    FollowNear,
    Hand(u64, Option<ByHand>),
    Share(String),
}

/// A storm of the list at the scan shown.
pub(super) struct Runner {
    id: u64,
    name: String,
    site: String,
    color: egui::Color32,
    pub basis: Result<Basis, Withheld>,
}

/// Everything the page and the map say, for one scan.
pub(super) struct Board {
    pub at: i64,
    live: bool,
    pub places: Vec<Place>,
    pub storms: Vec<Runner>,
    warnings_loaded: bool,
    pub warnings: Vec<Official>,
}

fn speed(kmh: f64, metric: bool) -> String {
    if metric {
        format!("{kmh:.0} km/h")
    } else {
        format!("{:.0} mph", kmh / 1.609_344)
    }
}

impl Official {
    fn words(&self, at: i64, live: bool, clock: &dyn Fn(i64) -> String) -> String {
        let issued = match self.issued {
            Some(t) => format!("issued {}", clock(t)),
            None => "issue time not given".into(),
        };
        let end = match self.expires {
            None => "no expiry given".into(),
            Some(e) if e <= at => format!("EXPIRED {}", clock(e)),
            Some(e) if !self.listed => {
                format!("no longer listed; it was to run to {}", clock(e))
            }
            Some(e) if live => format!("in effect until {}", clock(e)),
            Some(e) => format!("in effect then, until {}", clock(e)),
        };
        let kind = if live { "" } else { "Recorded: " };
        format!("{kind}{}, {issued}, {end}", self.event)
    }

    fn over(&self, at: i64) -> bool {
        !self.listed || self.expires.is_some_and(|e| e <= at)
    }
}

/// Why nothing is estimated, in the user's words.
pub(super) fn withheld_words(why: Withheld, clock: &dyn Fn(i64) -> String, metric: bool) -> String {
    let no = "No estimate:";
    match why {
        Withheld::Place => format!("{no} this is a place on the ground, not a storm."),
        Withheld::NotRead => format!("{no} it has not been followed to the scan shown."),
        Withheld::Short { scans } => {
            format!("{no} seen in {scans} of the 3 scans a motion needs.")
        }
        Withheld::Gap { last } => {
            format!("{no} not found in this scan. Last seen {}.", clock(last))
        }
        Withheld::Lost { last } => format!(
            "{no} lost after {}. That does not mean the danger is over.",
            clock(last)
        ),
        Withheld::Merged { last } => {
            format!("{no} it merged into another storm after {}.", clock(last))
        }
        Withheld::Unsure { at } => format!(
            "{no} at {} it may have been another storm, and there are too few scans since.",
            clock(at)
        ),
        Withheld::Jumped { at } => format!(
            "{no} its centre jumped at {} as another storm joined or left it, and there are too \
             few scans since.",
            clock(at)
        ),
        Withheld::Fast { kmh } => format!(
            "{no} {} is faster than storms go, so the track is not of one storm.",
            speed(kmh, metric)
        ),
        Withheld::Slow { kmh } => format!(
            "{no} at about {} it hardly moves, so its direction is not known.",
            speed(kmh, metric)
        ),
        Withheld::Old { at } => format!("{no} the last scan of it is from {}.", clock(at)),
    }
}

pub(super) fn outlook_words(
    b: &Basis,
    e: &Estimate,
    clock: &dyn Fn(i64) -> String,
    metric: bool,
) -> String {
    let at = |min: f64| clock(b.at + (min * 60.0) as i64);
    let km = |d: f64| storm_track::distance(d, metric);
    let range = |d: f64, a: f64, b: f64| {
        if km(a) == km(b) {
            km(d)
        } else {
            format!("{} ({} to {})", km(d), km(a), km(b))
        }
    };
    match e.outlook {
        Outlook::Over => format!("Its core is over this place at {}.", clock(b.at)),
        Outlook::Reaches { from, to, all } => {
            let mut s = format!("Could reach it between {} and {}", at(from), at(to));
            if !all {
                s += &format!(", or miss by up to {}", km(e.most_km));
            }
            s + "."
        }
        Outlook::Passes { nearest_min } if nearest_min < 1.0 => format!(
            "Going past or away; the edge of its core comes no nearer than {}.",
            km(e.least_km)
        ),
        Outlook::Passes { nearest_min } => format!(
            "The edge of its core would come within {} about {}.",
            range(e.nearest_km, e.least_km, e.most_km),
            at(nearest_min)
        ),
        Outlook::Beyond => "More than 2 hours away.".into(),
        Outlook::Leaves => "Moving away from it.".into(),
    }
}

fn motion_words(b: &Basis, clock: &dyn Fn(i64) -> String, metric: bool) -> String {
    let toward = storm_track::compass(b.toward_deg);
    let (v, s) = (speed(b.kmh, metric), speed(b.spread_kmh, metric));
    if b.by_hand {
        return format!("{toward} at {v}, set by hand; taken as right within {s}.");
    }
    let mut out = format!(
        "{toward} at {v}, give or take {s}, from {} scans {} to {}.",
        b.scans,
        clock(b.from),
        clock(b.at)
    );
    if let Some(t) = b.turned_deg {
        out += &format!(" It turned {t:.0}\u{b0} before that, so earlier scans are left out.");
    }
    out
}

impl HookEchoApp {
    pub(super) fn impact_places(&self) -> Vec<Place> {
        let picked = &self.settings.impact.places;
        let saved = self.settings.markers.iter();
        let saved = saved.filter(|m| picked.contains(&m.id)).map(|m| Place {
            id: m.id.clone(),
            name: m.name.clone(),
            ll: [m.lon, m.lat],
            saved: true,
        });
        let spots = self.storm_inspector.impact.spots.iter().cloned();
        saved.chain(spots).collect()
    }

    /// The storms, places and warnings at the scan pane `pane` shows.
    pub(super) fn impact_board(&self, pane: usize) -> Option<Board> {
        let shown = self.shown_time(pane)?;
        let v = &self.views[pane];
        let live = v.timeline.following && !self.replaying();
        let now = live.then(|| Utc::now().timestamp());
        let storms = self.settings.watchlist.storms.iter().enumerate();
        let storms = storms.map(|(n, w)| {
            // Another radar's scans fall between this one's.
            let mut at = shown;
            if v.site.as_deref() != Some(w.site.as_str()) {
                let near = |t: &i64| (shown - 600..=shown).contains(t);
                at = w
                    .rows
                    .iter()
                    .map(|r| r.time)
                    .filter(near)
                    .max()
                    .unwrap_or(at);
            }
            Runner {
                id: w.id,
                name: w.name.clone(),
                site: w.site.clone(),
                color: COLORS[n % COLORS.len()],
                basis: impact::basis(w, self.storm_inspector.path(w.id), at, now),
            }
        });
        let at = now.unwrap_or(shown);
        let seen = self.storm_inspector.impact.seen.iter();
        let warnings = seen
            .filter(|w| w.issued.is_none_or(|t| t <= at + 60))
            .filter(|w| w.expires.is_none_or(|t| t > at - ENDED_S))
            .cloned()
            .collect();
        Some(Board {
            at: shown,
            live,
            places: self.impact_places(),
            storms: storms.collect(),
            warnings_loaded: self.warnings_beside_markers().0.is_some(),
            warnings,
        })
    }

    /// Note which official polygons hold the places, so one that runs out can be said to have.
    fn impact_warnings(&mut self) {
        let places = self.impact_places();
        let mut seen = std::mem::take(&mut self.storm_inspector.impact.seen);
        seen.retain(|s| places.iter().any(|p| p.id == s.place));
        if let (Some(list), at) = self.warnings_beside_markers() {
            for s in &mut seen {
                s.listed = false;
            }
            for f in list {
                let Some(a) = &f.alert else { continue };
                if !a.event.ends_with("Warning") {
                    continue;
                }
                for p in places.iter().filter(|p| f.contains(p.ll[0], p.ll[1])) {
                    let key = a.event_key();
                    let new = Official {
                        place: p.id.clone(),
                        event: a.event.clone(),
                        issued: a.issued.or(a.effective).map(|t| t.timestamp()),
                        expires: a.expires.map(|t| t.timestamp()),
                        listed: a.expires.is_none_or(|e| e > at),
                        key,
                    };
                    match seen
                        .iter_mut()
                        .find(|s| s.key == new.key && s.place == p.id)
                    {
                        Some(s) => *s = new,
                        None => seen.push(new),
                    }
                }
            }
        }
        self.storm_inspector.impact.seen = seen;
    }

    /// The board for the page, `None` when it is not open.
    pub(super) fn impact_step(&mut self) -> Option<Board> {
        if !self.storm_inspector.open || !self.storm_inspector.impact.on {
            self.storm_inspector.impact.dropping = false;
            return None;
        }
        self.impact_warnings();
        self.impact_board(self.active)
    }

    /// A press on the map while a place is to be dropped.
    pub(super) fn impact_drop(&mut self, ll: [f64; 2]) {
        let i = &mut self.storm_inspector.impact;
        i.dropping = false;
        i.dropped += 1;
        let name = format!("Point {}", i.dropped);
        i.spots.push(Place {
            id: format!("spot-{}", i.dropped),
            name,
            ll,
            saved: false,
        });
        self.open_storm_inspector();
    }

    pub(super) fn impact_act(&mut self, act: ImpactAct, ctx: &egui::Context) {
        let full = self.impact_places().len() >= MOST_PLACES;
        let too_many = "Eight places at most. Take one off first.";
        match act {
            ImpactAct::Show => {
                let i = &mut self.storm_inspector.impact;
                i.on = !i.on;
            }
            ImpactAct::Pick(id) => {
                let picked = &mut self.settings.impact.places;
                if picked.contains(&id) {
                    picked.retain(|p| *p != id);
                } else if full {
                    return self.toast(ToastKind::Info, too_many);
                } else {
                    picked.push(id);
                }
                self.settings.save();
            }
            ImpactAct::Drop if full => self.toast(ToastKind::Info, too_many),
            ImpactAct::Drop => {
                let i = &mut self.storm_inspector.impact;
                i.dropping = !i.dropping;
                if i.dropping && self.phone_station() {
                    self.dock.sheet = chrome::Sheet::Peek;
                }
            }
            ImpactAct::Forget(id) => {
                self.storm_inspector.impact.spots.retain(|s| s.id != id);
            }
            ImpactAct::Keep(id) => {
                let spots = &mut self.storm_inspector.impact.spots;
                let Some(i) = spots.iter().position(|s| s.id == id) else {
                    return;
                };
                let s = spots.remove(i);
                let id = crate::settings::new_marker_id();
                self.settings.markers.push(crate::settings::Marker {
                    id: id.clone(),
                    name: s.name,
                    lat: s.ll[1],
                    lon: s.ll[0],
                    icon: None,
                    alert_radius_mi: crate::settings::default_alert_radius_mi(),
                    video_url: String::new(),
                    home: false,
                });
                self.settings.impact.places.push(id);
                self.settings.save();
                self.toast(ToastKind::Success, "Saved with your places");
            }
            ImpactAct::FollowNear => self.follow_nearest(),
            ImpactAct::Hand(id, m) => {
                if let Some(w) = self.settings.watchlist.get_mut(id) {
                    w.by_hand = m;
                    self.settings.save();
                }
            }
            ImpactAct::Share(text) => {
                if !crate::platform::share_text("Storms and places", &text) {
                    ctx.copy_text(text);
                    self.toast(ToastKind::Info, "Summary copied");
                }
            }
        }
    }

    /// Watch the storms of the table nearest the places, three at most.
    fn follow_nearest(&mut self) {
        let places = self.impact_places();
        let site = self.views[self.active].site.clone();
        let (Some(site), Some(time)) = (site, self.shown_time(self.active)) else {
            return;
        };
        let km = |a: [f64; 2], b: [f64; 2]| crate::geo::great_circle(a, b).0;
        let mut near: Vec<(f64, [f64; 2])> = Vec::new();
        for c in self.active_storm_cells() {
            let ll = [c.lon, c.lat];
            let d = places.iter().map(|p| km(p.ll, ll)).fold(f64::MAX, f64::min);
            let watched = self.settings.watchlist.storms.iter().any(|w| {
                let at = w
                    .at(time, 300)
                    .map(|r| r.ll)
                    .or(w.seeds.last().map(|s| s.ll));
                w.site == site && at.is_some_and(|a| km(a, ll) < 8.0)
            });
            if d <= NEAR_KM && !watched {
                near.push((d, ll));
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(3);
        if near.is_empty() {
            let words = "No other storm in this scan's table is near these places";
            return self.toast(ToastKind::Info, words);
        }
        for (_, ll) in near {
            match self.settings.watchlist.add(&site, Seed { time, ll }, None) {
                Ok(id) => self.storm_inspector.selected = Some(id),
                Err(why) => {
                    self.toast(ToastKind::Info, why);
                    break;
                }
            }
        }
        self.settings.save();
        self.storm_inspector.revisit();
    }

    /// The picked storm's corridor and the places, on pane `idx`.
    pub(super) fn paint_impact(
        &self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        if !self.storm_inspector.impact.on {
            return;
        }
        let Some(board) = self.impact_board(idx) else {
            return;
        };
        let screen = |ll: [f64; 2]| {
            let w = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
            let (x, y) = cam.world_to_screen(w, vp);
            egui::pos2(prect.left() + x, prect.top() + y)
        };
        let back = egui::Color32::from_black_alpha(170);
        let tag = |p: egui::Pos2, words: String, color| {
            let font = egui::FontId::proportional(11.5);
            let galley = painter.layout_no_wrap(words, font, color);
            let r = egui::Rect::from_min_size(p, galley.size());
            painter.rect_filled(r.expand(2.0), 3.0, back);
            painter.galley(p, galley, color);
        };
        let site = self.views[idx].site.as_deref();
        let tz = self.active_tz();
        let picked = self.storm_inspector.selected;
        let runs = board
            .storms
            .iter()
            .filter(|s| site == Some(s.site.as_str()));
        for s in runs.filter(|s| Some(s.id) == picked) {
            let Ok(b) = &s.basis else { continue };
            let ring: Vec<_> = b.corridor(60.0).into_iter().map(screen).collect();
            // Two circles and all between them: always convex.
            painter.add(egui::Shape::convex_polygon(
                ring.clone(),
                s.color.gamma_multiply(0.14),
                egui::Stroke::NONE,
            ));
            let mut closed = ring;
            closed.extend(closed.first().copied());
            let line = egui::Stroke::new(2.5, egui::Color32::WHITE);
            // Dark under light, to stand out over echo and warning polygons alike.
            painter.line(closed.clone(), (5.0, back));
            painter.extend(egui::Shape::dashed_line(&closed, line, 8.0, 4.0));
            let (end, _) = b.after(60.0);
            painter.line_segment([screen(b.ll), screen(end)], line);
            let mut told: Option<egui::Pos2> = None;
            for min in [15.0, 30.0, 45.0, 60.0] {
                let (at, half) = b.after(min);
                let side = |by: f64| {
                    let way = b.toward_deg + by;
                    screen(crate::geo::destination_point(at, way, half))
                };
                let c = side(90.0);
                painter.line_segment([side(-90.0), c], (1.5, egui::Color32::WHITE));
                let room = |l: egui::Pos2| (c.x - l.x).abs() > 76.0 || (c.y - l.y).abs() > 17.0;
                let when = chrono::DateTime::from_timestamp(b.at + min as i64 * 60, 0);
                if let Some(t) = when.filter(|_| told.is_none_or(room)) {
                    told = Some(c);
                    let words = crate::timefmt::fmt_clock(t, tz, false);
                    tag(c + egui::vec2(4.0, -7.0), words, egui::Color32::WHITE);
                }
            }
        }
        for p in &board.places {
            let c = screen(p.ll);
            if !prect.contains(c) {
                continue;
            }
            painter.circle_stroke(c, 8.0, (4.0, back));
            painter.circle_stroke(c, 8.0, (2.0, egui::Color32::WHITE));
            if !p.saved {
                painter.circle_filled(c, 2.5, egui::Color32::WHITE);
                tag(
                    c + egui::vec2(12.0, -8.0),
                    p.name.clone(),
                    egui::Color32::WHITE,
                );
            }
        }
    }
}

impl Page<'_> {
    fn note(&self, ui: &mut egui::Ui, words: impl Into<String>, color: egui::Color32) {
        ui.add(egui::Label::new(ws::text(words, 12.0, color)).wrap());
    }

    /// The Places page.
    pub(super) fn places(
        &self,
        ui: &mut egui::Ui,
        list: &scans::Watchlist,
        markers: &[crate::settings::Marker],
        s: &mut StormInspector,
        board: Option<&Board>,
        act: &mut Option<Act>,
    ) {
        let t = self.t;
        let mut go = |a: ImpactAct| *act = Some(Act::Impact(a));
        let Some(board) = board else {
            self.note(ui, "No scan is shown.", t.text_dim);
            return;
        };
        let clock = |t: i64| self.clock(t);
        ui.horizontal_wrapped(|ui| {
            for m in markers {
                let on = board.places.iter().any(|p| p.id == m.id);
                if ui.selectable_label(on, &m.name).clicked() {
                    go(ImpactAct::Pick(m.id.clone()));
                }
            }
            let words = if s.impact.dropping {
                "Cancel"
            } else {
                "Drop a point"
            };
            if ui.selectable_label(s.impact.dropping, words).clicked() {
                go(ImpactAct::Drop);
            }
        });
        if board.places.is_empty() {
            let words = if markers.is_empty() {
                "Drop a point on the map, or save places in the marker list, to see each storm's \
                 distance, motion and time range there."
            } else {
                "Press your places above, or drop a point on the map, to see each storm's \
                 distance, motion and time range there."
            };
            self.note(ui, words, t.text);
            return;
        }
        if ui.button("Follow the nearest storms").clicked() {
            go(ImpactAct::FollowNear);
        }
        let mut inner = None;
        self.reading(ui, s, &mut inner);
        let day = chrono::DateTime::from_timestamp(board.at, 0)
            .map(|d| crate::archive_events::stamp(d, self.tz))
            .unwrap_or_default();
        if board.live {
            let age = humanize((Utc::now().timestamp() - board.at).max(0));
            self.note(ui, format!("Scan of {day}, {age} ago."), t.text_dim);
        } else {
            let words = format!(
                "Recorded scan of {day}. Estimates use only it and those before; later ones show \
                 as hollow dots."
            );
            self.note(ui, words, t.text_dim);
        }
        let picked = s.selected;
        for p in &board.places {
            ws::section_rule(ui, t, &p.name);
            if !p.saved {
                ui.horizontal(|ui| {
                    if ui.button("Save this place").clicked() {
                        go(ImpactAct::Keep(p.id.clone()));
                    }
                    if ui.button("Remove").clicked() {
                        go(ImpactAct::Forget(p.id.clone()));
                    }
                });
            }
            if board.storms.is_empty() {
                self.note(ui, "No storm is followed yet.", t.text);
            }
            for r in &board.storms {
                let Some(w) = list.get(r.id) else { continue };
                if let Some(a) = self.run(ui, board, p, r, w, picked) {
                    inner = Some(a);
                }
            }
            self.note(ui, "Official warnings here", t.text_dim);
            let here: Vec<&Official> = board.warnings.iter().filter(|o| o.place == p.id).collect();
            if !board.warnings_loaded {
                self.note(ui, "Not loaded for this time.", t.text_dim);
            } else if here.is_empty() {
                self.note(ui, "No warning polygon in the list covers it.", t.text_dim);
            }
            for o in here {
                let color = if o.over(board.at) { t.text_dim } else { t.warn };
                self.note(ui, o.words(board.at, board.live, &clock), color);
            }
        }
        if inner.is_some() {
            *act = inner;
        }
        self.hand(ui, board, list, s, act);
        self.assumed(ui);
        self.summary(ui, board, list, s, act);
    }

    /// One storm against one place.
    fn run(
        &self,
        ui: &mut egui::Ui,
        board: &Board,
        p: &Place,
        r: &Runner,
        w: &scans::Watch,
        picked: Option<u64>,
    ) -> Option<Act> {
        let t = self.t;
        let mut act = None;
        let clock = |t: i64| self.clock(t);
        let km = |d: f64| storm_track::distance(d, self.metric);
        ui.add_space(4.0);
        let name = egui::RichText::new(&r.name).color(r.color).strong();
        if ui
            .selectable_label(picked == Some(r.id), name)
            .on_hover_text("Its corridor on the map")
            .clicked()
        {
            act = Some(Act::Choose(r.id));
        }
        let near = impact::nearest_seen(w, p.ll, board.at);
        if !w.fixed && !w.pinned {
            if let Some(last) = w
                .rows
                .iter()
                .rfind(|q| q.time <= board.at + 60 && q.link != Link::Missing)
            {
                let (d, from) = crate::geo::great_circle(p.ll, last.ll);
                self.note(
                    ui,
                    format!(
                        "{} {} of it at {}",
                        km(d),
                        storm_track::compass(from),
                        clock(last.time)
                    ),
                    t.text,
                );
            }
        }
        match &r.basis {
            Err(why) => self.note(ui, withheld_words(*why, &clock, self.metric), t.warn),
            Ok(b) => {
                self.note(
                    ui,
                    format!("Moving {}", motion_words(b, &clock, self.metric)),
                    t.text_dim,
                );
                let e = b.estimate(p.ll);
                self.note(ui, outlook_words(b, &e, &clock, self.metric), t.text);
            }
        }
        if w.fixed || w.pinned || w.rows.is_empty() {
            return act;
        }
        act = self.line(ui, board, p, r, w).or(act);
        ui.horizontal_wrapped(|ui| {
            if let Some((q, d)) = near {
                let words = format!("Nearest seen {}, {}", clock(q.time), km(d));
                if ui.button(words).on_hover_text("Open that scan").clicked() {
                    act = Some(Act::At(r.id, q.time, q.ll));
                }
            }
            if let Ok(b) = &r.basis {
                let words = format!("Scan it is from, {}", clock(b.at));
                if ui.button(words).clicked() {
                    act = Some(Act::At(r.id, b.at, b.ll));
                }
            }
        });
        act
    }

    /// Distance over time: the scans, then the spread of where it may be. A press opens the scan
    /// there, or past them the one the estimate is from.
    fn line(
        &self,
        ui: &mut egui::Ui,
        board: &Board,
        p: &Place,
        r: &Runner,
        w: &scans::Watch,
    ) -> Option<Act> {
        let t = self.t;
        let seen: Vec<(&scans::Row, f64)> = w
            .rows
            .iter()
            .filter(|q| q.link != Link::Missing)
            .map(|q| (q, crate::geo::great_circle(p.ll, q.ll).0))
            .collect();
        let first = seen.first()?.0.time.max(board.at - 5400);
        let last = seen.last()?.0.time;
        let ahead = r.basis.is_ok();
        let (x0, x1) = (
            first - 120,
            (board.at + 7200 * i64::from(ahead)).max(last) + 120,
        );
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 74.0), egui::Sense::click());
        let plot = egui::Rect::from_min_max(
            rect.min + egui::vec2(8.0, 6.0),
            rect.max - egui::vec2(8.0, 16.0),
        );
        let now_km = seen.iter().map(|s| s.1).fold(0.0, f64::max);
        let top = (now_km * 1.1).clamp(20.0, 200.0);
        let x = |time: f64| {
            let f = (time - x0 as f64) / (x1 - x0) as f64;
            plot.left() + plot.width() * f as f32
        };
        let y = |d: f64| plot.bottom() - plot.height() * (d / top).min(1.0) as f32;
        let paint = ui.painter().with_clip_rect(rect);
        paint.rect_filled(rect, 4.0, t.field);
        if let Ok(b) = &r.basis {
            let step = |m: usize| {
                let min = m as f64 * 5.0;
                let (a, z) = b.distance_at(p.ll, min);
                (x(b.at as f64 + min * 60.0), y(a), y(z))
            };
            for m in 0..24 {
                let ((xa, a0, a1), (xb, b0, b1)) = (step(m), step(m + 1));
                let quad = [(xa, a1), (xb, b1), (xb, b0), (xa, a0)];
                paint.add(egui::Shape::convex_polygon(
                    quad.map(|(x, y)| egui::pos2(x, y)).to_vec(),
                    r.color.gamma_multiply(0.22),
                    egui::Stroke::NONE,
                ));
            }
            if let Outlook::Reaches { from, to, .. } = b.estimate(p.ll).outlook {
                let at = |m: f64| x(b.at as f64 + m * 60.0);
                let bar = egui::Rect::from_min_max(
                    egui::pos2(at(from), plot.bottom() - 5.0),
                    egui::pos2(at(to).max(at(from) + 2.0), plot.bottom()),
                );
                paint.rect_filled(bar, 1.0, t.warn);
            }
        }
        let shown = x(board.at as f64);
        paint.vline(shown, plot.y_range(), (1.0, t.text_dim));
        let dot = |q: &scans::Row, d: f64| egui::pos2(x(q.time as f64), y(d));
        for pair in seen.windows(2) {
            if pair[1].0.time <= board.at + 60 {
                let ends = [dot(pair[0].0, pair[0].1), dot(pair[1].0, pair[1].1)];
                paint.line_segment(ends, (1.5, r.color));
            }
        }
        for (q, d) in &seen {
            let c = dot(q, *d);
            if q.time <= board.at + 60 {
                paint.circle_filled(c, 3.0, r.color);
            } else {
                paint.circle_stroke(c, 3.0, (1.2, r.color));
            }
        }
        let font = egui::FontId::proportional(10.0);
        let under = |time: i64, align| {
            let at = egui::pos2(x(time as f64), rect.bottom() - 2.0);
            paint.text(at, align, self.clock(time), font.clone(), t.text_dim);
        };
        if board.at - first > (x1 - x0) / 5 {
            under(first, egui::Align2::LEFT_BOTTOM);
        }
        under(board.at, egui::Align2::CENTER_BOTTOM);
        if x1 - board.at > (x1 - x0) / 5 {
            under(x1 - 120, egui::Align2::RIGHT_BOTTOM);
        }
        paint.text(
            rect.right_top() + egui::vec2(-6.0, 2.0),
            egui::Align2::RIGHT_TOP,
            storm_track::distance(top, self.metric),
            font.clone(),
            t.text_faint,
        );
        let pressed = resp.clicked();
        let to = resp.interact_pointer_pos().map(|p| p.x);
        let words = format!(
            "{} from {} over time. Press a scan to open it",
            r.name, p.name
        );
        resp.named(&words);
        if !pressed {
            return None;
        }
        let nearest = |x_at: f32| {
            let off = |s: &&(&scans::Row, f64)| (x(s.0.time as f64) - x_at).abs();
            seen.iter().min_by(|a, b| off(a).total_cmp(&off(b)))
        };
        // Past the last scan there is none to open but the one it all rests on.
        let from = r.basis.as_ref().ok().map(|b| (b.at, b.ll));
        let past = to.is_none_or(|p| p > x(last.max(board.at) as f64) + 8.0);
        let (time, ll) = match from.filter(|_| past) {
            Some(f) => f,
            None => nearest(to.unwrap_or(shown)).map(|s| (s.0.time, s.0.ll))?,
        };
        Some(Act::At(r.id, time, ll))
    }

    /// The picked storm's motion, set by hand or as observed.
    fn hand(
        &self,
        ui: &mut egui::Ui,
        board: &Board,
        list: &scans::Watchlist,
        s: &mut StormInspector,
        act: &mut Option<Act>,
    ) {
        let Some(w) = s.selected.and_then(|id| list.get(id)) else {
            return;
        };
        if w.fixed || w.pinned {
            return;
        }
        let run = board.storms.iter().find(|r| r.id == w.id);
        let basis = run.and_then(|r| r.basis.as_ref().ok());
        ws::section_rule(ui, self.t, &format!("Motion of {}", w.name));
        let mut set = |m| *act = Some(Act::Impact(ImpactAct::Hand(w.id, m)));
        let Some(m) = w.by_hand else {
            let clock = |t: i64| self.clock(t);
            if let Some(b) = basis {
                self.note(ui, motion_words(b, &clock, self.metric), self.t.text);
            }
            if ui.button("Set the motion by hand").clicked() {
                let (toward_deg, kmh) = basis.map_or((45.0, 50.0), |b| (b.toward_deg, b.kmh));
                set(Some(ByHand {
                    toward_deg: toward_deg.round(),
                    kmh: kmh.round(),
                    at: board.at,
                }));
            }
            return;
        };
        let words = format!(
            "Set by hand at the scan of {}. It stays until you go back to the observed motion.",
            self.clock(m.at)
        );
        self.note(ui, words, self.t.warn);
        let mut new = m;
        let factor = if self.metric { 1.0 } else { 1.609_344 };
        let mut v = m.kmh / factor;
        let suffix = if self.metric { " km/h" } else { " mph" };
        let toward = format!("Toward {}", storm_track::compass(m.toward_deg));
        let turned = ui.add(
            egui::Slider::new(&mut new.toward_deg, 0.0..=359.0)
                .integer()
                .suffix("\u{b0}")
                .text(toward),
        );
        turned.named("Direction it moves toward");
        let sped = ui.add(
            egui::Slider::new(&mut v, 0.0..=(impact::MAX_KMH / factor).floor())
                .integer()
                .suffix(suffix)
                .text("Speed"),
        );
        if sped.changed() {
            new.kmh = v * factor;
        }
        sped.named("Speed");
        if new != m {
            new.at = board.at;
            set(Some(new));
        }
        if ui.button("Use the observed motion").clicked() {
            set(None);
        }
    }

    fn assumed(&self, ui: &mut egui::Ui) {
        ws::section_rule(ui, self.t, "What this assumes");
        for words in [
            "The storm keeps its speed and direction. Storms turn, speed up, split, grow and die.",
            "It is a circle the size of its 45 dBZ core. Wind, hail and lightning reach further.",
            "The range is two standard errors of its motion, from how far its centres were off a \
             straight line over at most 6 scans; for one set by hand, 20%.",
            "Estimates are not warnings. No estimate, or a storm moving away, is not an all-clear.",
        ] {
            self.note(ui, format!("\u{2022} {words}"), self.t.text_dim);
        }
    }

    fn summary(
        &self,
        ui: &mut egui::Ui,
        board: &Board,
        list: &scans::Watchlist,
        s: &mut StormInspector,
        act: &mut Option<Act>,
    ) {
        ws::section_rule(ui, self.t, "Share");
        ui.checkbox(&mut s.impact.detail, "Say which places and where");
        let text = summary(board, list, s.impact.detail, self.tz, self.metric);
        egui::CollapsingHeader::new("What will be sent").show(ui, |ui| {
            ui.add(egui::Label::new(ws::text(&text, 11.5, self.t.text_dim)).wrap());
        });
        if ui.button("Share this summary").clicked() {
            *act = Some(Act::Impact(ImpactAct::Share(text)));
        }
    }
}

/// The page as text. Without `detail` nothing in it says where a place is: no name, no
/// coordinates, and no distance or direction from a storm.
pub(super) fn summary(
    board: &Board,
    list: &scans::Watchlist,
    detail: bool,
    tz: Option<wxdata::tz::Tz>,
    metric: bool,
) -> String {
    let clock = |t: i64| {
        chrono::DateTime::from_timestamp(t, 0)
            .map(|t| crate::timefmt::fmt_clock(t, tz, false))
            .unwrap_or_default()
    };
    let day = chrono::DateTime::from_timestamp(board.at, 0)
        .map(|t| crate::archive_events::stamp(t, tz))
        .unwrap_or_default();
    let kind = if board.live {
        "Radar"
    } else {
        "RECORDED radar"
    };
    let mut out = format!("Storms and places. {kind} scan of {day}.\n");
    for (n, p) in board.places.iter().enumerate() {
        let name = if detail {
            format!("{} ({:.3}, {:.3})", p.name, p.ll[1], p.ll[0])
        } else {
            format!("Place {}", n + 1)
        };
        out += &format!("\n{name}\n");
        for r in &board.storms {
            let said = match &r.basis {
                Err(why) => withheld_words(*why, &clock, metric),
                Ok(b) => {
                    let e = b.estimate(p.ll);
                    let said = match e.outlook {
                        Outlook::Reaches { .. } | Outlook::Passes { .. } if !detail => {
                            match e.outlook {
                                Outlook::Reaches { from, to, .. } => format!(
                                    "Could reach it between {} and {}.",
                                    clock(b.at + (from * 60.0) as i64),
                                    clock(b.at + (to * 60.0) as i64)
                                ),
                                _ => "Would pass it by.".into(),
                            }
                        }
                        _ => outlook_words(b, &e, &clock, metric),
                    };
                    format!("{said} Moving {}", motion_words(b, &clock, metric))
                }
            };
            let last = list.get(r.id).and_then(|w| w.at(board.at, 600));
            let place = match last.filter(|q| detail && q.link != Link::Missing) {
                Some(q) => {
                    let (d, from) = crate::geo::great_circle(p.ll, q.ll);
                    let d = storm_track::distance(d, metric);
                    format!("{d} {} of it. ", storm_track::compass(from))
                }
                None => String::new(),
            };
            out += &format!("- {} ({}): {place}{said}\n", r.name, r.site);
        }
        for o in board.warnings.iter().filter(|o| o.place == p.id) {
            out += &format!("- Official: {}\n", o.words(board.at, board.live, &clock));
        }
        if !board.warnings_loaded {
            out += "- Official warnings were not loaded.\n";
        }
    }
    out += "\nEstimates assume each storm keeps its motion. They are not official warnings, and \
            none is an all-clear.\nRadar: NOAA/NWS NEXRAD Level II. ";
    out += if board.live {
        "Warnings: National Weather Service. "
    } else {
        "Warnings: National Weather Service, from the Iowa Environmental Mesonet's archive. "
    };
    out + "Estimates: HookEcho.\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_summary_says_where_only_when_asked_and_keeps_warnings_apart() {
        let board = |live| Board {
            at: 1_369_080_749,
            live,
            places: vec![Place {
                id: "m".into(),
                name: "Grandma".into(),
                ll: [-97.4, 35.4],
                saved: true,
            }],
            storms: vec![Runner {
                id: 1,
                name: "Storm 1".into(),
                site: "KTLX".into(),
                color: COLORS[0],
                basis: Ok(Basis {
                    at: 1_369_080_749,
                    ll: [-97.7, 35.4],
                    radius_km: 3.0,
                    toward_deg: 90.0,
                    kmh: 50.0,
                    spread_kmh: 8.0,
                    scans: 5,
                    from: 1_369_079_549,
                    turned_deg: None,
                    by_hand: false,
                }),
            }],
            warnings_loaded: true,
            warnings: vec![Official {
                place: "m".into(),
                key: "k".into(),
                event: "Tornado Warning".into(),
                issued: Some(1_369_079_000),
                expires: Some(1_369_080_700),
                listed: false,
            }],
        };
        let list = scans::Watchlist::default();
        let hidden = summary(&board(false), &list, false, None, true);
        for word in ["Grandma", "35.4", " km ", "miss by"] {
            assert!(!hidden.contains(word), "{word}: {hidden}");
        }
        assert!(hidden.contains("RECORDED") && hidden.contains("Could reach it between"));
        assert!(hidden.contains("Official: Recorded: Tornado Warning"));
        assert!(hidden.contains("EXPIRED") && hidden.contains("Iowa Environmental Mesonet"));
        assert!(hidden.contains("not official warnings") && hidden.contains("all-clear"));
        let told = summary(&board(true), &list, true, None, true);
        assert!(told.contains("Grandma (35.400, -97.400)") && !told.contains("ecorded"));
    }
}

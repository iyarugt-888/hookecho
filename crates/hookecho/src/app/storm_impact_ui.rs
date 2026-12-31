//! The storm inspector's Places page: each storm followed against places on the ground, with a line
//! of distance over time, and on the map the outline of its core as measured (a full line) and as
//! it may go (dashed). The geometry is `storm_impact` and `wxdata::footprint`.
//!
//! Official warnings are listed apart from the estimates and are never made from them. Nothing
//! here sends a notification.

use super::storm_inspector::{Act, Page, StormInspector, COLORS};
use super::*;
use crate::storm_impact::{self as impact, Basis, ByHand, Estimate, Outlook, Withheld};
use crate::storm_scans::{self as scans, Doubt, Link, Seed};
use crate::ui::a11y::Named as _;
use crate::ui::workstation as ws;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wxdata::footprint::{Footprint, Near};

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

/// What a storm's motion says of one place, worked out once.
pub(super) struct Told {
    pub estimate: Estimate,
    /// Least and most distance, a step at a time.
    band: Vec<(f64, f64)>,
}

/// A place against an outline, or against a motion of it: each corner of the outline is looked at,
/// so not once a frame.
#[derive(Default)]
pub(super) struct Worked {
    near: HashMap<[u64; 3], Near>,
    told: HashMap<[u64; 6], Rc<Told>>,
}

/// Answers kept before the lot is dropped.
const MOST_WORKED: usize = 4096;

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
    /// The scan whose outline is looked at, when not the one shown.
    pub past: Option<i64>,
    seen: Vec<Official>,
    worked: RefCell<Worked>,
}

impl Impact {
    pub(super) fn near(&self, f: &Footprint, place: [f64; 2]) -> Near {
        let map = &mut self.worked.borrow_mut().near;
        if map.len() > MOST_WORKED {
            map.clear();
        }
        let key = [f.id, place[0].to_bits(), place[1].to_bits()];
        *map.entry(key).or_insert_with(|| f.near(f.plane(place)))
    }

    pub(super) fn told(&self, b: &Basis, place: [f64; 2]) -> Rc<Told> {
        let map = &mut self.worked.borrow_mut().told;
        if map.len() > MOST_WORKED / 8 {
            map.clear();
        }
        let key = [
            b.outline.id,
            b.toward_deg.to_bits(),
            b.kmh.to_bits(),
            b.scans as u64,
            place[0].to_bits(),
            place[1].to_bits(),
        ];
        let work = || {
            Rc::new(Told {
                estimate: b.estimate(place),
                band: b.band(place),
            })
        };
        Rc::clone(map.entry(key).or_insert_with(work))
    }
}

pub(super) enum ImpactAct {
    Show,
    Pick(String),
    Drop,
    Forget(String),
    Keep(String),
    FollowNear,
    Hand(u64, Option<ByHand>),
    /// Look at the outline of this scan; `None` for the one shown.
    Past(Option<i64>),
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

fn area(km2: f64, metric: bool) -> String {
    if metric {
        format!("{km2:.0} km\u{b2}")
    } else {
        format!("{:.0} sq mi", km2 / 2.589_988)
    }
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
        Withheld::Unsure { at, why } => format!(
            "{no} at {} {}, and there are too few scans since.",
            clock(at),
            doubt_words(why)
        ),
        Withheld::Parted { last, at } => format!(
            "{no} followed to {}; at {} the nearest core is another one.",
            clock(last),
            clock(at)
        ),
        Withheld::Turned { by_deg } => format!(
            "{no} it turned by {by_deg:.0}\u{b0} within the last scans, so which way it goes on \
             is not known."
        ),
        Withheld::NoOutline { at } => {
            format!(
                "{no} the scan of {} has not been read again for its outline.",
                clock(at)
            )
        }
        Withheld::Open { share } => format!(
            "{no} {:.0}% of its edge is on ground that was not measured, so its size is not known.",
            100.0 * share
        ),
        Withheld::NotWeather { cc } => {
            format!("{no} its CC of {cc:.2} is not that of rain or hail, so it may not be a storm.")
        }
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

pub(super) fn doubt_words(why: Option<Doubt>) -> &'static str {
    match why {
        Some(Doubt::Split) => "it split into cores of like size",
        Some(Doubt::Merger) => "another core as large ran into it",
        Some(Doubt::Apart) => "it was found away from where it was heading",
        None => "it may have been another storm",
    }
}

/// How far the measured edge is from a place.
pub(super) fn edge_words(n: &Near, metric: bool) -> String {
    let km = storm_track::distance(n.km, metric);
    let mut out = if n.inside {
        "Its core is over this place".to_string()
    } else if n.in_hole {
        format!("This place is in a gap in its core, {km} from the edge")
    } else {
        format!("The measured edge of its core is {km} away")
    };
    if n.open && !n.inside {
        out += ". Beyond that edge nothing was measured, so it may be nearer";
    }
    out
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
            let when = format!("between {} and {}", at(from), at(to));
            if all {
                format!("Every motion tried takes its core there, {when}.")
            } else {
                format!("Could reach it {when}, or miss by up to {}.", km(e.most_km))
            }
        }
        Outlook::Passes { nearest_min } if nearest_min < 1.0 => {
            if e.may_touch() {
                "Going past or away, though a few of the motions tried reach it.".into()
            } else {
                format!(
                    "Going past or away; the edge of its core comes no nearer than {}.",
                    km(e.least_km)
                )
            }
        }
        Outlook::Passes { nearest_min } => format!(
            "The edge of its core would come within {} about {}{}.",
            range(e.nearest_km, e.least_km, e.most_km),
            at(nearest_min),
            if e.may_touch() {
                "; a few of the motions tried reach it"
            } else {
                ""
            }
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
    let kmh = |w: &[f64; 2]| w[0].hypot(w[1]);
    let least = b.ways.iter().map(kmh).fold(f64::MAX, f64::min);
    let most = b.ways.iter().map(kmh).fold(0.0, f64::max);
    if !b.ways.is_empty() && speed(least, metric) != speed(most, metric) {
        out += &format!(
            " Lately {} to {}.",
            speed(least, metric),
            speed(most, metric)
        );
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
            ImpactAct::Past(at) => self.storm_inspector.impact.past = at,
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

    /// The picked storm's outline, where it may go and the places, on pane `idx`.
    pub(super) fn paint_impact(
        &self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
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
        let Some(shown) = self.shown_time(idx) else {
            return;
        };
        let picked = self.storm_inspector.selected;
        let of = picked.and_then(|id| self.settings.watchlist.get(id));
        if of.is_some_and(|w| site == Some(w.site.as_str())) {
            self.paint_outline(painter, &screen, &tag, shown);
        }
        if !self.storm_inspector.impact.on {
            return;
        }
        let Some(board) = self.impact_board(idx) else {
            return;
        };
        let tz = self.active_tz();
        let runs = board
            .storms
            .iter()
            .filter(|s| site == Some(s.site.as_str()));
        for s in runs.filter(|s| Some(s.id) == picked) {
            let Ok(b) = &s.basis else { continue };
            let ring: Vec<_> = b.corridor(60.0).into_iter().map(screen).collect();
            // A hull: always convex.
            painter.add(egui::Shape::convex_polygon(
                ring.clone(),
                s.color.gamma_multiply(0.12),
                egui::Stroke::NONE,
            ));
            let close = |mut l: Vec<egui::Pos2>| {
                l.extend(l.first().copied());
                l
            };
            let dashed = |l: &[egui::Pos2], width: f32| {
                // Dark under light, to stand out over echo and warning polygons alike.
                let line = egui::Stroke::new(width, egui::Color32::WHITE);
                painter.extend(egui::Shape::dashed_line(l, (width + 1.5, back), 8.0, 5.0));
                painter.extend(egui::Shape::dashed_line(l, line, 8.0, 5.0));
            };
            dashed(&close(ring), 1.5);
            painter.extend(egui::Shape::dashed_line(
                &[screen(b.ll), screen(b.centre_at(60.0))],
                egui::Stroke::new(2.0, egui::Color32::WHITE),
                8.0,
                5.0,
            ));
            let mut told: Option<egui::Pos2> = None;
            for min in [15.0, 30.0, 45.0, 60.0] {
                let c = screen(b.centre_at(min));
                painter.circle(c, 3.0, back, (1.5, egui::Color32::WHITE));
                if min == 60.0 {
                    let moved: Vec<_> = b.moved(min).into_iter().map(screen).collect();
                    dashed(&close(moved), 1.2);
                }
                let room = |l: egui::Pos2| (c.x - l.x).abs() > 96.0 || (c.y - l.y).abs() > 17.0;
                let when = chrono::DateTime::from_timestamp(b.at + min as i64 * 60, 0);
                if let Some(t) = when.filter(|_| told.is_none_or(room)) {
                    told = Some(c);
                    let words = format!("maybe {}", crate::timefmt::fmt_clock(t, tz, false));
                    tag(c + egui::vec2(6.0, 5.0), words, egui::Color32::WHITE);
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

impl HookEchoApp {
    /// The picked storm's measured outline in the scan shown, or the one looked back at, and the
    /// cores to choose from where it split.
    fn paint_outline(
        &self,
        painter: &egui::Painter,
        screen: &dyn Fn([f64; 2]) -> egui::Pos2,
        tag: &dyn Fn(egui::Pos2, String, egui::Color32),
        shown: i64,
    ) {
        let list = &self.settings.watchlist;
        let picked = self.storm_inspector.selected;
        let Some(n) = list.storms.iter().position(|w| Some(w.id) == picked) else {
            return;
        };
        let (w, color) = (&list.storms[n], COLORS[n % COLORS.len()]);
        let back = egui::Color32::from_black_alpha(190);
        let draw = |f: &Footprint, color: egui::Color32, width: f32| {
            for r in &f.rings {
                let mut line: Vec<_> = r.points.iter().map(|p| screen(f.lonlat(*p))).collect();
                // A gap of a gate or two is a blot at this scale; nearer in it shows.
                if r.hole && egui::Rect::from_points(&line).size().max_elem() < 9.0 {
                    continue;
                }
                line.extend(line.first().copied());
                painter.line(line.clone(), (width + 1.5, back));
                // One line a stretch: full where the edge was measured, dots where it was not.
                let mut from = 0;
                for i in 1..=r.open.len() {
                    if i < r.open.len() && r.open[i] == r.open[from] {
                        continue;
                    }
                    let part = &line[from..=i];
                    if r.open[from] {
                        painter.extend(egui::Shape::dotted_line(
                            part,
                            egui::Color32::WHITE,
                            6.0,
                            1.8,
                        ));
                    } else {
                        painter.line(part.to_vec(), (width, color));
                    }
                    from = i;
                }
            }
        };
        let north = |f: &Footprint| {
            let top = f.rings[0]
                .points
                .iter()
                .max_by(|a, b| a[1].total_cmp(&b[1]));
            screen(f.lonlat(*top.unwrap_or(&[0.0; 2])))
        };
        let clock = |t: i64| {
            chrono::DateTime::from_timestamp(t, 0)
                .map(|t| crate::timefmt::fmt_clock(t, self.active_tz(), false))
                .unwrap_or_default()
        };
        let past = self.storm_inspector.impact.past;
        let name = |f: &Footprint, t: i64, color: egui::Color32| {
            let at = north(f) + egui::vec2(-60.0, -20.0);
            tag(at, format!("measured {}", clock(t)), color);
        };
        let past = past.filter(|t| (t - shown).abs() > 60);
        if let Some((r, f)) = w.at(shown, 60).and_then(|r| Some((r, r.outline.as_ref()?))) {
            draw(f, color, 1.8);
            if past.is_none() {
                name(f, r.time, color);
            }
        }
        let back_at = past.and_then(|t| w.at(t, 0));
        if let Some((r, f)) = back_at.and_then(|r| Some((r, r.outline.as_ref()?))) {
            draw(f, egui::Color32::WHITE, 1.5);
            name(f, r.time, egui::Color32::WHITE);
        }
        let at = past.unwrap_or(shown);
        let path = self.storm_inspector.path(w.id);
        let choices = path.iter().flat_map(|p| &p.choices);
        for c in choices.filter(|c| (c.time - at).abs() <= 60) {
            for (i, core) in c.cores.iter().enumerate() {
                draw(&core.outline, egui::Color32::from_rgb(255, 235, 120), 2.0);
                let p = screen(core.ll);
                painter.circle(p, 11.0, back, (2.0, egui::Color32::from_rgb(255, 235, 120)));
                painter.text(
                    p,
                    egui::Align2::CENTER_CENTER,
                    letter(i),
                    egui::FontId::proportional(14.0),
                    egui::Color32::WHITE,
                );
            }
        }
    }
}

/// The name of a core to choose, on the map and on its button.
fn letter(i: usize) -> char {
    char::from(b'A' + (i as u8).min(25))
}

impl Page<'_> {
    /// Where the storm may be more than one core: which is it?
    pub(super) fn choices(
        &self,
        ui: &mut egui::Ui,
        path: Option<&scans::Path>,
        act: &mut Option<Act>,
    ) {
        for c in path.iter().flat_map(|p| &p.choices).rev().take(3) {
            let at = self.clock(c.time);
            // Followed for now: the track still has it.
            let rows = path.iter().flat_map(|p| &p.rows);
            let on = rows.filter(|r| r.time == c.time).map(|r| r.ll).next();
            let going = match c.cores.iter().position(|k| Some(k.ll) == on) {
                Some(i) => format!("{} is followed until you", letter(i)),
                None => "None is followed until you".into(),
            };
            let words = format!("At {at} more than one core lies where it was going. {going} say.");
            self.note(ui, words, self.t.warn);
            ui.horizontal_wrapped(|ui| {
                for (i, k) in c.cores.iter().enumerate() {
                    let size = area(k.area_km2, self.metric);
                    let words = format!("{}: {size}", letter(i));
                    let hint = format!(
                        "Go on with this one. {:.0}% of the storm as it was lies in it.",
                        100.0 * k.share
                    );
                    if ui.button(words).on_hover_text(hint).clicked() {
                        *act = Some(Act::Continue(Seed {
                            time: c.time,
                            ll: k.ll,
                        }));
                    }
                }
                if self.shown != Some(c.time) && ui.button("Show them").clicked() {
                    *act = Some(Act::Goto(c.time, c.cores[0].ll));
                }
            });
        }
    }

    /// A mark a scan, hollow after the one shown; the one pressed is the answer. On a phone only
    /// presses count: a drag that begins here scrolls the page.
    fn scans_strip(
        &self,
        ui: &mut egui::Ui,
        wide: f32,
        seen: &[&scans::Row],
        on: usize,
        shown: i64,
    ) -> Option<usize> {
        let phone = crate::platform::phone_layout();
        let sense = if phone {
            egui::Sense::click()
        } else {
            egui::Sense::click_and_drag()
        };
        let size = egui::vec2(wide, ui.spacing().interact_size.y);
        let (rect, resp) = ui.allocate_exact_size(size, sense);
        let resp = resp.named("Scan whose outline is shown. Press a mark");
        let step = rect.width() / seen.len() as f32;
        let at = |i: usize| egui::pos2(rect.left() + step * (i as f32 + 0.5), rect.center().y);
        let paint = ui.painter();
        paint.rect_filled(rect, 4.0, self.t.field);
        paint.line_segment([at(0), at(seen.len() - 1)], (1.0, self.t.text_faint));
        for (i, r) in seen.iter().enumerate() {
            let big = if i == on { 7.0 } else { 3.5 };
            if r.time <= shown + 60 {
                paint.circle_filled(at(i), big, self.t.text);
            } else {
                paint.circle(at(i), big, self.t.field, (1.5, self.t.text));
            }
        }
        let held = resp.clicked() || resp.dragged();
        let x = resp.interact_pointer_pos().filter(|_| held)?.x;
        Some((((x - rect.left()) / step).max(0.0) as usize).min(seen.len() - 1))
    }

    /// What the picked storm's outline is, and those of its earlier scans.
    fn outline(
        &self,
        ui: &mut egui::Ui,
        board: &Board,
        list: &scans::Watchlist,
        s: &StormInspector,
        act: &mut Option<Act>,
    ) {
        let Some(w) = s.selected.and_then(|id| list.get(id)) else {
            return;
        };
        if w.fixed || w.pinned {
            return;
        }
        ws::section_rule(ui, self.t, &format!("Outline of {}", w.name));
        self.choices(ui, s.path(w.id), act);
        let seen: Vec<&scans::Row> = w.rows.iter().filter(|r| r.link != Link::Missing).collect();
        let at = s.impact.past.unwrap_or(board.at);
        let near = |r: &&scans::Row| (r.time - at).abs();
        let Some(i) = seen
            .iter()
            .map(near)
            .enumerate()
            .min_by_key(|x| x.1)
            .map(|x| x.0)
        else {
            return self.note(ui, "No scan of it is read.", self.t.text_dim);
        };
        let row = seen[i];
        let mut pick = i;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(i > 0, egui::Button::new("\u{25c0}"))
                .named("Scan before")
                .clicked()
            {
                pick = i - 1;
            }
            let wide = (ui.available_width() - 60.0).max(80.0);
            pick = self
                .scans_strip(ui, wide, &seen, i, board.at)
                .unwrap_or(pick);
            let last = seen.len() - 1;
            let more = ui.add_enabled(i < last, egui::Button::new("\u{25b6}"));
            if more.named("Scan after").clicked() {
                pick = i + 1;
            }
        });
        if pick != i && pick < seen.len() {
            let t = seen[pick].time;
            let past = ((t - board.at).abs() > 60).then_some(t);
            *act = Some(Act::Impact(ImpactAct::Past(past)));
        }
        let when = self.clock(row.time);
        match &row.outline {
            None => self.note(ui, format!("{when}: not read yet."), self.t.text_dim),
            Some(f) => {
                let clock = |ms: i64| {
                    chrono::DateTime::from_timestamp_millis(ms)
                        .map(|t| crate::timefmt::fmt_clock(t, self.tz, true))
                        .unwrap_or_default()
                };
                let scanned = f.scanned_ms.map_or(String::new(), |(a, b)| {
                    format!(", scanned {} to {}", clock(a), clock(b))
                });
                let words = format!(
                    "{} dBZ and over on the {:.1}\u{b0} tilt of {}, scan of {when}{scanned}.",
                    f.threshold_dbz, f.elevation_deg, w.site
                );
                self.note(ui, words, self.t.text);
                let mut words = area(f.area_km2, self.metric);
                words += &match f.holes() {
                    0 => ", no gaps in it".to_string(),
                    1 => ", one gap in it".to_string(),
                    n => format!(", {n} gaps in it"),
                };
                if f.open_share >= 0.005 {
                    words += &format!(
                        "; {:.0}% of its edge is on ground not measured (dotted)",
                        100.0 * f.open_share
                    );
                }
                if let Some(cc) = f.cc {
                    words += &format!("; median CC {cc:.2}");
                }
                self.note(ui, words + ".", self.t.text_dim);
            }
        }
        if let Some(why) = row.doubt {
            let words = format!("In that scan {}.", doubt_words(Some(why)));
            self.note(ui, words, self.t.warn);
        }
        if s.impact.past.is_some() {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open that scan").clicked() {
                    *act = Some(Act::At(w.id, row.time, row.ll));
                }
                if ui.button("Back to the scan shown").clicked() {
                    *act = Some(Act::Impact(ImpactAct::Past(None)));
                }
            });
        }
        let words = "On the map: a full line is the edge as measured; dashed lines are how far \
                     it may reach in the next hour, and where it would lie at the end of it.";
        self.note(ui, words, self.t.text_dim);
    }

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
                if let Some(a) = self.run(ui, board, p, r, w, (picked, &s.impact)) {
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
        self.outline(ui, board, list, s, act);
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
        (picked, impact): (Option<u64>, &Impact),
    ) -> Option<Act> {
        let t = self.t;
        let mut act = None;
        let clock = |t: i64| self.clock(t);
        let km = |d: f64| storm_track::distance(d, self.metric);
        ui.add_space(4.0);
        let name = egui::RichText::new(&r.name).color(r.color).strong();
        if ui
            .selectable_label(picked == Some(r.id), name)
            .on_hover_text("Its outline and where it may go, on the map")
            .clicked()
        {
            act = Some(Act::Choose(r.id));
        }
        let near = crate::storm_impact::nearest_seen(w, board.at, |f| impact.near(f, p.ll));
        if !w.fixed && !w.pinned {
            if let Some(last) = w
                .rows
                .iter()
                .rfind(|q| q.time <= board.at + 60 && q.link != Link::Missing)
            {
                let (d, from) = crate::geo::great_circle(p.ll, last.ll);
                let middle = format!("its middle {} {}", km(d), storm_track::compass(from));
                let words = match &last.outline {
                    Some(f) => {
                        let edge = edge_words(&impact.near(f, p.ll), self.metric);
                        format!("{}: {edge}; {middle}.", clock(last.time))
                    }
                    None => format!(
                        "{}: {middle}. Its outline is not read yet.",
                        clock(last.time)
                    ),
                };
                self.note(ui, words, t.text);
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
                let e = impact.told(b, p.ll).estimate;
                self.note(ui, outlook_words(b, &e, &clock, self.metric), t.text);
            }
        }
        if w.fixed || w.pinned || w.rows.is_empty() {
            return act;
        }
        act = self.line(ui, board, p, r, w, impact).or(act);
        ui.horizontal_wrapped(|ui| {
            if let Some((q, n)) = near {
                let words = if n.inside {
                    format!("Over it {}", clock(q.time))
                } else {
                    format!("Edge nearest {}, {}", clock(q.time), km(n.km))
                };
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
        impact: &Impact,
    ) -> Option<Act> {
        let t = self.t;
        let seen: Vec<(&scans::Row, f64)> = w
            .rows
            .iter()
            .filter(|q| q.link != Link::Missing)
            .filter_map(|q| Some((q, impact.near(q.outline.as_ref()?, p.ll).km)))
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
            let told = impact.told(b, p.ll);
            let step = |m: usize| {
                let min = m as f64 * impact::HORIZON_MIN / impact::STEPS as f64;
                let (a, z) = told.band[m];
                (x(b.at as f64 + min * 60.0), y(a), y(z))
            };
            for m in 0..impact::STEPS {
                let ((xa, a0, a1), (xb, b0, b1)) = (step(m), step(m + 1));
                let quad = [(xa, a1), (xb, b1), (xb, b0), (xa, a0)];
                paint.add(egui::Shape::convex_polygon(
                    quad.map(|(x, y)| egui::pos2(x, y)).to_vec(),
                    r.color.gamma_multiply(0.22),
                    egui::Stroke::NONE,
                ));
            }
            if let Outlook::Reaches { from, to, .. } = told.estimate.outlook {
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
            "It keeps the shape of its 45 dBZ core in the scan shown. Wind, hail and lightning \
             reach further.",
            "The range is what different motions give: two standard errors from how far its middles \
             were off a straight line over at most 6 scans, and its motion over each shorter run \
             of them; for one set by hand, 20%. It is not a chance of anything.",
            impact::HOW_SURE,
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
        let text = || summary(board, list, &s.impact, self.tz, self.metric);
        egui::CollapsingHeader::new("What will be sent").show(ui, |ui| {
            ui.add(egui::Label::new(ws::text(text(), 11.5, self.t.text_dim)).wrap());
        });
        if ui.button("Share this summary").clicked() {
            *act = Some(Act::Impact(ImpactAct::Share(text())));
        }
    }
}

/// The page as text. Without `detail` nothing in it says where a place is: no name, no
/// coordinates, and no distance or direction from a storm.
pub(super) fn summary(
    board: &Board,
    list: &scans::Watchlist,
    impact: &Impact,
    tz: Option<wxdata::tz::Tz>,
    metric: bool,
) -> String {
    let detail = impact.detail;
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
                    let e = impact.told(b, p.ll).estimate;
                    let said = match e.outlook {
                        Outlook::Reaches { .. } | Outlook::Passes { .. } if !detail => {
                            match e.outlook {
                                Outlook::Reaches { from, to, all } => {
                                    let when = format!(
                                        "between {} and {}",
                                        clock(b.at + (from * 60.0) as i64),
                                        clock(b.at + (to * 60.0) as i64)
                                    );
                                    if all {
                                        format!("Every motion tried takes its core there, {when}.")
                                    } else {
                                        format!("Could reach it {when}, or miss it.")
                                    }
                                }
                                _ if e.may_touch() => {
                                    "As it goes it would pass it by, but it could reach it.".into()
                                }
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
                Some(q) => match &q.outline {
                    Some(f) => edge_words(&impact.near(f, p.ll), metric) + ". ",
                    None => String::new(),
                },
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
    out += "\nEstimates assume each storm keeps its shape and motion. They are not official warnings, and \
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
    fn the_words_tell_a_sure_arrival_from_a_maybe_and_a_near_miss() {
        let at = 1_369_080_749;
        let ll = [-97.7, 35.4];
        let b = Basis {
            at,
            ll,
            outline: Arc::new(Footprint::circle([-97.28, 35.33], ll, 3.0)),
            ways: Vec::new(),
            toward_deg: 90.0,
            kmh: 50.0,
            spread_kmh: 12.0,
            scans: 5,
            from: at - 1200,
            by_hand: false,
        };
        let clock = |t: i64| format!("+{}", (t - at) / 60);
        let words = |east: f64, north: f64| {
            let p = crate::geo::destination_point(
                ll,
                east.atan2(north).to_degrees(),
                east.hypot(north),
            );
            outlook_words(&b, &b.estimate(p), &clock, true)
        };
        assert!(words(8.0, 0.0).starts_with("Every motion tried"), "{}", words(8.0, 0.0));
        let maybe = words(40.0, 4.0);
        assert!(maybe.starts_with("Could reach it") && maybe.contains("or miss by"), "{maybe}");
        // None of the wide motions may be left unsaid where the plain one passes it by.
        let (mut near, mut clear) = (0, 0);
        for north in 4..30 {
            let p = words(40.0, f64::from(north));
            if p.starts_with("The edge of its core would come") {
                if p.contains("; a few of the motions tried reach it") {
                    assert!(p.contains("(0 km to"), "{p}");
                    near += 1;
                } else {
                    clear += 1;
                }
            }
        }
        assert!(near > 0 && clear > 0, "{near} {clear}");
    }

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
                    outline: Arc::new(Footprint::circle([-97.28, 35.33], [-97.7, 35.4], 3.0)),
                    ways: Vec::new(),
                    toward_deg: 90.0,
                    kmh: 50.0,
                    spread_kmh: 8.0,
                    scans: 5,
                    from: 1_369_079_549,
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
        let mut how = Impact::default();
        let hidden = summary(&board(false), &list, &how, None, true);
        for word in ["Grandma", "35.4", " km ", "miss by"] {
            assert!(!hidden.contains(word), "{word}: {hidden}");
        }
        assert!(hidden.contains("RECORDED") && hidden.contains("Could reach it between"));
        assert!(hidden.contains("Official: Recorded: Tornado Warning"));
        assert!(hidden.contains("EXPIRED") && hidden.contains("Iowa Environmental Mesonet"));
        assert!(hidden.contains("not official warnings") && hidden.contains("all-clear"));
        how.detail = true;
        let told = summary(&board(true), &list, &how, None, true);
        assert!(told.contains("Grandma (35.400, -97.400)") && !told.contains("ecorded"));
    }
}

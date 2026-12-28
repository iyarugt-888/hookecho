//! The storm inspector: a storm (or a place) picked on the map, measured in every scan near the
//! one shown, with the scan and spot of any sample one press away. The storms are kept in the
//! user's watchlist (`settings.watchlist`); who is who from scan to scan is `storm_scans`.
//!
//! It keeps three kinds of statement apart: what the radar measured, official warnings, and the
//! app's experimental markers.

use super::*;
use crate::storm_scans::{self as scans, End, Kin, Link, Path, Reading, Record, Row, Seed};
use crate::ui::a11y::Named as _;
use crate::ui::workstation as ws;
use std::collections::{HashMap, HashSet};

/// Readings kept, over an hour of three radars.
const RECORDS: usize = 90;
/// Before a volume that did not come is asked for again, and how often.
const REFETCH: std::time::Duration = std::time::Duration::from_secs(45);
const ATTEMPTS: u32 = 3;
const SPANS: [(i64, &str); 3] = [(20, "20 min"), (40, "40 min"), (90, "90 min")];
const PATH: egui::Color32 = egui::Color32::from_rgb(236, 236, 255);
/// One colour a watched storm, by its place in the list.
pub(super) const COLORS: [egui::Color32; scans::MAX_WATCHED] = [
    egui::Color32::from_rgb(88, 166, 255),
    egui::Color32::from_rgb(255, 159, 67),
    egui::Color32::from_rgb(63, 207, 142),
    egui::Color32::from_rgb(242, 106, 170),
    egui::Color32::from_rgb(240, 214, 70),
    egui::Color32::from_rgb(150, 130, 255),
    egui::Color32::from_rgb(120, 220, 220),
    egui::Color32::from_rgb(210, 180, 140),
];

type Done = (u64, String, Result<Record, String>);
type Get = fn(&Reading) -> Option<f32>;

/// The measured quantities: name, unit, decimals, reader.
const MEASURED: [(&str, &str, usize, Get); 5] = [
    ("Strongest echo", "dBZ", 0, |r| r.dbz),
    ("Velocity spread", "m/s", 0, |r| r.delta_v),
    ("Lowest CC", "", 2, |r| r.cc),
    ("Highest ZDR", "dB", 1, |r| r.zdr),
    ("Highest KDP", "\u{b0}/km", 1, |r| r.kdp),
];

/// Where the map was before the first sample was opened.
struct Home {
    pane: usize,
    camera: crate::render::mercator::Camera,
}

pub(crate) struct StormInspector {
    pub open: bool,
    /// The next press on the map picks a storm.
    pub picking: bool,
    pub selected: Option<u64>,
    compare: bool,
    /// Minutes either side of the scan shown (and of the pick) that are read.
    span: i64,
    /// The user let it download the scans this device does not have.
    fetch: bool,
    records: HashMap<String, Record>,
    paths: HashMap<u64, Path>,
    /// The records the paths were built from, as a count of changes.
    revision: u64,
    built: u64,
    reading: Option<String>,
    failed: HashMap<String, String>,
    requested: HashMap<String, (Instant, u32)>,
    /// Volumes in this device's own store, looked up once for a set of frames.
    kept: (Vec<String>, HashSet<String>),
    generation: u64,
    tx: std::sync::mpsc::Sender<Done>,
    rx: std::sync::mpsc::Receiver<Done>,
    home: Option<Home>,
    scroll_to: Option<i64>,
    pub(super) progress: Progress,
    pub(super) impact: super::storm_impact_ui::Impact,
}

impl StormInspector {
    /// A place was added or changed: follow again.
    pub(super) fn revisit(&mut self) {
        self.revision += 1;
    }

    /// A sample was opened, away from the live radar.
    pub(super) fn away_from_home(&self) -> bool {
        self.home.is_some()
    }

    /// The next press on the map is for this page.
    pub(super) fn wants_press(&self) -> bool {
        self.picking || self.impact.dropping
    }

    /// How storm `id` was followed, once its scans are read.
    pub(super) fn path(&self, id: u64) -> Option<&Path> {
        self.paths.get(&id)
    }

    /// What the scan named `volume` holds, once read.
    pub(super) fn record(&self, volume: &str) -> Option<&Record> {
        self.records.get(volume)
    }
}

impl Default for StormInspector {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            open: false,
            picking: false,
            selected: None,
            compare: false,
            span: SPANS[0].0,
            fetch: false,
            records: HashMap::new(),
            paths: HashMap::new(),
            revision: 0,
            built: 0,
            reading: None,
            failed: HashMap::new(),
            requested: HashMap::new(),
            kept: Default::default(),
            generation: 0,
            tx,
            rx,
            home: None,
            scroll_to: None,
            progress: Progress::default(),
            impact: Default::default(),
        }
    }
}

/// How much of what is wanted has been read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Progress {
    read: usize,
    of: usize,
    /// Not on this device.
    away: usize,
    failed: usize,
}

pub(super) enum Act {
    Select(u64),
    Remove(u64),
    Pick,
    Compare,
    Span(i64),
    Fetch(bool),
    Goto(i64, [f64; 2]),
    Continue(Seed),
    Retry,
    Live,
    /// Keep to the place pressed, not the cell around it.
    Pin,
    /// Cut through it.
    Section(super::Through),
    History,
    /// The storm whose corridor the map shows, from the Places page.
    Choose(u64),
    /// A scan of that storm.
    At(u64, i64, [f64; 2]),
    Impact(super::storm_impact_ui::ImpactAct),
}

/// Measure one volume: its cells, and what is around the places wanted. `hints` are where watched
/// storms are about now; `places` are measured as they are.
fn read(
    scan: Arc<Scan>,
    known: Option<Record>,
    (site, time, volume): (String, i64, String),
    hints: &[[f64; 2]],
    places: &[[f64; 2]],
    radar: Option<[f64; 2]>,
) -> Result<Record, String> {
    let mut out = match known {
        Some(r) => r,
        None => {
            let sweep = level2::bin_scan(&scan, Moment::Reflectivity, 0)
                .map_err(|e| format!("no reflectivity: {e}"))?;
            let cc = level2::bin_scan(&scan, Moment::CorrelationCoefficient, 0).ok();
            let cores = wxdata::celltrack::find_cores(&sweep, scans::CELL_DBZ, cc.as_ref());
            let (cells, outlines) = cores.into_iter().map(|(b, o)| (b, o.map(Arc::new))).unzip();
            Record {
                site,
                time,
                volume,
                cells,
                outlines,
                readings: Vec::new(),
                columns: Vec::new(),
            }
        }
    };
    let mut want: Vec<[f64; 2]> = places.to_vec();
    for &h in hints {
        let mut near: Vec<(f64, [f64; 2])> = out
            .cells
            .iter()
            .map(|c| [c.lon, c.lat])
            .map(|c| (crate::geo::great_circle(h, c).0, c))
            .filter(|n| n.0 < 30.0)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        want.extend(near.into_iter().take(2).map(|n| n.1));
    }
    let mut centres: Vec<[f64; 2]> = Vec::new();
    for w in want {
        if out.reading(w).is_none() && !centres.contains(&w) {
            centres.push(w);
        }
    }
    if centres.is_empty() {
        return Ok(out);
    }
    let has = level2::available_moments(&scan);
    let absent: Vec<String> = [
        (Moment::Velocity, "velocity"),
        (Moment::CorrelationCoefficient, "CC"),
        (Moment::DifferentialReflectivity, "ZDR"),
        (Moment::SpecificDifferentialPhase, "KDP"),
    ]
    .iter()
    .filter(|(m, _)| !Moment::ALL.iter().zip(has).any(|(a, h)| a == m && h))
    .map(|(_, n)| n.to_string())
    .collect();
    let at = centres.iter().map(|c| (c[0], c[1])).collect();
    let mut job = cell_core::CoreJob::new(scan, at);
    while !job.step() {}
    out.columns.extend(job.take_columns());
    for (c, (_, core)) in centres.into_iter().zip(job.finish()) {
        let km = radar.map(|r| crate::geo::great_circle(r, c).0);
        let reading = core.map(|s| {
            let mut r = chrome::core_reading(&s);
            if let Some(km) = km {
                let tilts = s.tilts();
                let beam = |e: Option<&f32>| {
                    let e = f64::from(*e?);
                    let slant = wxdata::xsection::slant_from_ground_km(km, e);
                    Some(wxdata::xsection::beam_height_km(slant, e) as f32)
                };
                r.low_km = beam(tilts.first());
                r.high_km = beam(tilts.last());
            }
            r.absent = absent.clone();
            r
        });
        out.readings.push((c, reading));
    }
    Ok(out)
}

#[cfg(test)]
impl StormInspector {
    /// A cell of the first scan read that is lost in the ones after.
    pub(crate) fn doomed(&self) -> Option<Seed> {
        let mut r: Vec<&Record> = self.records.values().collect();
        r.sort_by_key(|r| r.time);
        let first = r.first()?;
        let seeds = first.cells.iter().map(|c| Seed {
            time: first.time,
            ll: [c.lon, c.lat],
        });
        let lost = |s: &Seed| matches!(scans::follow(&r, &[*s], false).end, End::Lost { .. });
        seeds.into_iter().find(lost)
    }

    /// A storm that split into like cores, picked in the scan before, and that split.
    pub(crate) fn split(&self) -> Option<(Seed, scans::Choice)> {
        let mut r: Vec<&Record> = self.records.values().collect();
        r.sort_by_key(|r| r.time);
        let seeds = r.iter().flat_map(|r| {
            r.cells.iter().map(|c| Seed {
                time: r.time,
                ll: [c.lon, c.lat],
            })
        });
        let split = |s: Seed| {
            let path = scans::follow(&r, &[s], false);
            let c = path.choices.iter().find(|c| c.time > s.time)?.clone();
            Some((s, c))
        };
        seeds.into_iter().filter_map(split).next()
    }

    /// Every storm of the scans read, scan by scan, against `place`.
    pub(crate) fn survey(&self, place: [f64; 2]) -> String {
        use crate::storm_impact as impact;
        let mut r: Vec<&Record> = self.records.values().collect();
        r.sort_by_key(|r| r.time);
        let mut list = scans::Watchlist::default();
        let (mut out, mut had) = (String::new(), Vec::new());
        for rec in &r {
            for c in &rec.cells {
                let seed = Seed {
                    time: rec.time,
                    ll: [c.lon, c.lat],
                };
                if had.contains(&(rec.time, seed.ll[0].to_bits())) {
                    continue;
                }
                list.storms.clear();
                let id = list.add("KTLX", seed, None).unwrap();
                let path = scans::follow(&r, &[seed], false);
                let w = list.get_mut(id).unwrap();
                w.take(&path);
                had.extend(path.rows.iter().map(|q| (q.time, q.ll[0].to_bits())));
                if path.rows.len() < 3 {
                    continue;
                }
                out += &format!("{:?} {:?} {:?}\n", seed, path.end, path.beside);
                for q in &path.rows {
                    let b = impact::basis(w, Some(&path), q.time, None);
                    let e = b.as_ref().map(|b| b.estimate(place));
                    let away = crate::geo::great_circle(place, q.ll).0;
                    out += &format!("  {} {:?} {away:.0} km {b:?}\n    {e:?}\n", q.time, q.link);
                }
            }
        }
        out
    }

    pub(crate) fn dump(&self) -> String {
        let mut r: Vec<&Record> = self.records.values().collect();
        r.sort_by_key(|r| r.time);
        let mut s = format!(
            "fetch {} reading {:?} failed {:?} requested {:?} kept {:?}\n",
            self.fetch, self.reading, self.failed, self.requested, self.kept.1
        );
        for r in r {
            s += &format!("{} readings {}\n", r.volume, r.readings.len());
            for c in &r.cells {
                s += &format!(
                    "   {:.3} {:.3} {:.0} dBZ {:.0} km2\n",
                    c.lon, c.lat, c.dbz_max, c.area_km2
                );
            }
        }
        s
    }
}

impl HookEchoApp {
    /// The pane the inspector works in for `site`: the active one if it shows that radar.
    pub(super) fn inspector_pane(&self, site: &str) -> Option<usize> {
        let shows = |i: &usize| self.views[*i].site.as_deref() == Some(site);
        Some(self.active)
            .filter(shows)
            .or_else(|| (0..self.views.len()).find(shows))
    }

    pub(super) fn shown_time(&self, pane: usize) -> Option<i64> {
        let v = &self.views[pane];
        let id = v.timeline.current().and_then(|id| id.date_time());
        id.or(v.volume.as_ref().map(|v| v.time))
            .map(|t| t.timestamp())
    }

    /// Open the page on the storm at `ll` in the scan shown: one already watched there, or a new
    /// one on the list.
    pub(crate) fn inspect_storm(&mut self, ll: [f64; 2], name: Option<String>) {
        let pane = self.active;
        self.storm_inspector.picking = false;
        let site = self.views[pane].site.clone();
        let (Some(site), Some(time)) = (site, self.shown_time(pane)) else {
            self.toast(ToastKind::Info, "No scan is shown to pick a storm from");
            return;
        };
        let here = |w: &&scans::Watch| {
            let near = |r: &Row| crate::geo::great_circle(r.ll, ll).0 < 5.0;
            w.site == site && w.at(time, 60).is_some_and(near)
        };
        let known = self
            .settings
            .watchlist
            .storms
            .iter()
            .find(here)
            .map(|w| w.id);
        let id = match known {
            Some(id) => id,
            None => match self.settings.watchlist.add(&site, Seed { time, ll }, name) {
                Ok(id) => id,
                Err(why) => {
                    self.toast(ToastKind::Info, why);
                    self.open_storm_inspector();
                    return;
                }
            },
        };
        self.settings.save();
        let s = &mut self.storm_inspector;
        s.selected = Some(id);
        s.compare = false;
        s.impact.past = None;
        s.revision += 1;
        if self.phone_station() {
            // The page is about to cover the lower half of the map.
            let at = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
            self.views[pane].camera.center = at;
        }
        self.open_storm_inspector();
    }

    pub(crate) fn open_storm_inspector(&mut self) {
        let s = &mut self.storm_inspector;
        s.open = true;
        self.drawer.raise("Storm inspector");
        if s.selected.is_none() {
            s.selected = self.settings.watchlist.storms.last().map(|w| w.id);
        }
        if self.phone_station() {
            self.dock.sheet = chrome::Sheet::Half; // the map stays in sight beside the samples
        }
    }

    /// The frames of `pane` near the scan shown and near the picks.
    fn inspector_wanted(&self, pane: usize, site: &str) -> Vec<(i64, Identifier)> {
        let Some(shown) = self.shown_time(pane) else {
            return Vec::new();
        };
        let s = &self.storm_inspector;
        let span = s.span * 60;
        let mut near = vec![shown];
        let watch = s.selected.and_then(|id| self.settings.watchlist.get(id));
        if let Some(w) = watch.filter(|w| w.site == site) {
            near.extend(w.seeds.iter().map(|s| s.time));
        }
        // And those already followed through without measuring it.
        let bare = |t: i64| {
            let watch = watch.filter(|w| w.site == site);
            let rows = watch.into_iter().flat_map(|w| &w.rows);
            rows.filter(|r| r.time == t)
                .any(|r| r.reading.is_none() && r.link != Link::Missing)
        };
        let frames = &self.views[pane].timeline.frames;
        let mut out: Vec<(i64, Identifier)> = frames
            .iter()
            .filter_map(|id| Some((id.date_time()?.timestamp(), id.clone())))
            .filter(|(t, _)| near.iter().any(|n| (t - n).abs() <= span) || bare(*t))
            .collect();
        out.sort_by_key(|(t, _)| (t - shown).abs());
        out.truncate(RECORDS / 2);
        out
    }

    /// Where the watched storms of `site` are about `time`, and the fixed places.
    fn inspector_places(&self, site: &str, time: i64) -> (Vec<[f64; 2]>, Vec<[f64; 2]>) {
        let (mut hints, mut places) = (Vec::new(), Vec::new());
        for w in &self.settings.watchlist.storms {
            let Some(seed) = w.seeds.first().filter(|_| w.site == site) else {
                continue;
            };
            if w.fixed || w.pinned || w.rows.is_empty() {
                places.push(seed.ll);
            }
            if !w.fixed {
                hints.push(w.at(time, i64::MAX / 4).map_or(seed.ll, |r| r.ll));
            }
        }
        (hints, places)
    }

    /// Volumes this device has a copy of.
    fn inspector_kept(&mut self, wanted: &[(i64, Identifier)]) {
        let names: Vec<String> = wanted.iter().map(|w| w.1.name().to_string()).collect();
        if self.storm_inspector.kept.0 == names {
            return;
        }
        let dir = crate::paths::cache_dir().map(|d| d.join("volumes"));
        let has = |n: &&String| {
            crate::open_volume::frame(n).is_some()
                || cfg!(not(target_arch = "wasm32"))
                    && dir.as_ref().is_some_and(|d| d.join(n).exists())
        };
        let kept = names.iter().filter(has).cloned().collect();
        self.storm_inspector.kept = (names, kept);
    }

    /// Once a frame: take a finished reading, start the next, and follow the storms through what
    /// has been read. One volume at a time; downloads only with the page open and the user's leave.
    fn storm_inspector_step(&mut self, ctx: &egui::Context) -> Progress {
        let mut progress = Progress::default();
        while let Ok((generation, name, got)) = self.storm_inspector.rx.try_recv() {
            let s = &mut self.storm_inspector;
            if generation != s.generation {
                continue;
            }
            s.reading = None;
            match got {
                Ok(r) => {
                    s.records.insert(name, r);
                    s.revision += 1;
                }
                Err(e) => {
                    s.failed.insert(name, e);
                }
            }
            if s.records.len() > RECORDS {
                let oldest = s.records.iter().min_by_key(|(_, r)| r.time);
                if let Some(name) = oldest.map(|(n, _)| n.clone()) {
                    s.records.remove(&name);
                }
            }
        }
        self.storm_inspector_follow();
        if self.settings.watchlist.storms.is_empty() {
            return progress;
        }
        let picked = self
            .storm_inspector
            .selected
            .and_then(|id| self.settings.watchlist.get(id))
            .map(|w| w.site.clone());
        let active = self.views[self.active].site.clone();
        let sites = [picked, active].into_iter().flatten();
        let Some((pane, site)) = sites
            .filter(|s| self.settings.watchlist.storms.iter().any(|w| w.site == *s))
            .find_map(|s| Some((self.inspector_pane(&s)?, s)))
        else {
            return progress;
        };
        let mut wanted = self.inspector_wanted(pane, &site);
        // The time-height page and a section that goes with a storm need the scans around too.
        let open = self.storm_inspector.open
            || self.section.open
                && (self.section.kept.history || self.section.kept.anchor.is_some());
        if !open {
            wanted.truncate(1); // the list keeps up with what is on screen, and no more
        }
        self.inspector_kept(&wanted);
        progress.of = wanted.len();
        let radar = wxdata::sites::site_by_id(&site)
            .map(|r| [f64::from(r.longitude), f64::from(r.latitude)]);
        let playing = self.views[pane].timeline.playing;
        for (time, id) in wanted {
            let name = id.name().to_string();
            let s = &self.storm_inspector;
            let known = s.records.get(&name);
            let missing: Vec<[f64; 2]> = known
                .map(|r| {
                    let watches = self.settings.watchlist.storms.iter();
                    watches
                        .filter(|w| w.site == site)
                        .filter_map(|w| s.paths.get(&w.id))
                        .flat_map(|p| p.rows.iter())
                        .filter(|q| q.time == time && q.link != Link::Missing)
                        .map(|q| q.ll)
                        .filter(|ll| r.reading(*ll).is_none())
                        .collect()
                })
                .unwrap_or_default();
            if known.is_some() && missing.is_empty() {
                progress.read += 1;
                continue;
            }
            if s.failed.contains_key(&name) {
                progress.failed += 1;
                continue;
            }
            if s.reading.is_some() {
                continue;
            }
            if let Some(scan) = self.scan_cache.peek(&name).cloned() {
                if playing {
                    continue; // the loop needs the processor more
                }
                let known = known.cloned();
                let (hints, places) = match known {
                    Some(_) => (Vec::new(), missing),
                    None => self.inspector_places(&site, time),
                };
                let s = &mut self.storm_inspector;
                s.reading = Some(name.clone());
                let (tx, generation, ctx) = (s.tx.clone(), s.generation, ctx.clone());
                let site = site.clone();
                self.spawner.spawn_blocking(move || {
                    let id = (site, time, name.clone());
                    let got = read(scan, known, id, &hints, &places, radar);
                    let _ = tx.send((generation, name, got));
                    ctx.request_repaint();
                });
                continue;
            }
            let near = self.storm_inspector.kept.1.contains(&name);
            if !near {
                progress.away += 1;
            }
            if !open || !(near || self.storm_inspector.fetch) {
                continue;
            }
            // One on its way at a time, behind whatever the panes want.
            let waiting = {
                let book = book(&self.archive_loads);
                let ours = |n: &String| book.contains_key(n);
                book.is_full() || self.storm_inspector.requested.keys().any(ours)
            };
            let tries = self.storm_inspector.requested.get(&name).copied();
            match tries {
                Some((at, _)) if at.elapsed() < REFETCH => {}
                Some((_, n)) if n >= ATTEMPTS => {
                    let why = "could not be downloaded".to_string();
                    self.storm_inspector.failed.insert(name, why);
                }
                _ if waiting => {}
                _ => {
                    let n = tries.map_or(0, |t| t.1) + 1;
                    self.storm_inspector
                        .requested
                        .insert(name, (Instant::now(), n));
                    self.spawn_prefetch(pane, id, ctx);
                }
            }
        }
        if open && (self.storm_inspector.reading.is_some() || self.storm_inspector.fetch) {
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }
        progress
    }

    /// Follow every watched storm through the scans read, and keep what was found.
    fn storm_inspector_follow(&mut self) {
        let s = &mut self.storm_inspector;
        if s.built == s.revision {
            return;
        }
        s.built = s.revision;
        let mut changed = false;
        for w in &mut self.settings.watchlist.storms {
            let mut records: Vec<&Record> =
                s.records.values().filter(|r| r.site == w.site).collect();
            records.sort_by_key(|r| r.time);
            let path = scans::follow(&records, &w.seeds, w.pinned);
            changed |= w.take(&path);
            s.paths.insert(w.id, path);
        }
        if changed {
            self.settings.save();
        }
    }

    /// Show the scan at `time` with `ll` in the middle, in every pane linked to that one.
    pub(super) fn storm_goto(&mut self, site: &str, time: i64, ll: [f64; 2], ctx: &egui::Context) {
        let pane = match self.inspector_pane(site) {
            Some(p) => p,
            None => {
                let site = super::encode_site_id(site);
                self.apply_palette(PaletteAction::SetSite(site), ctx);
                self.active
            }
        };
        self.active = pane;
        let camera = self.views[pane].camera;
        let live = self.views[pane].timeline.following;
        if self.storm_inspector.home.is_none() && live {
            self.storm_inspector.home = Some(Home { pane, camera });
        }
        self.views[pane].timeline.playing = false;
        self.apply_palette(PaletteAction::SeekTime(time), ctx);
        self.views[pane].camera.center = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
    }

    /// Live radar again, where the map was before the first sample was opened.
    fn storm_back_to_live(&mut self, ctx: &egui::Context) {
        if self.replaying() {
            self.end_replay(ctx);
            return;
        }
        let home = self.storm_inspector.home.take();
        if let Some(h) = home.filter(|h| h.pane < self.views.len()) {
            self.active = h.pane;
            self.views[h.pane].camera = h.camera;
        }
        self.radar_timeline();
        let today = Utc::now().date_naive();
        self.views[self.active].timeline.follow_day(today);
        self.select_linked_explicit(self.active, None);
    }

    /// A press on the map while picking, or on a watched storm's mark. True when it was taken.
    pub(super) fn storm_inspector_click(
        &mut self,
        idx: usize,
        ll: [f64; 2],
        pos: egui::Pos2,
        prect: egui::Rect,
        vp: (f32, f32),
        ctx: &egui::Context,
    ) -> bool {
        if self.storm_inspector.impact.dropping {
            self.active = idx;
            self.impact_drop(ll);
            return true;
        }
        if self.storm_inspector.picking {
            self.active = idx;
            self.inspect_storm(ll, None);
            return true;
        }
        if !self.storm_inspector.open {
            return false;
        }
        let Some(site) = self.views[idx].site.clone() else {
            return false;
        };
        let cam = self.views[idx].camera;
        let shown = self.shown_time(idx);
        let far = |ll: [f64; 2]| {
            let w = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
            let (x, y) = cam.world_to_screen(w, vp);
            (egui::pos2(prect.left() + x, prect.top() + y) - pos).length_sq()
        };
        let mut hits: Vec<(f32, u64, Option<Row>)> = Vec::new();
        for w in self.settings.watchlist.storms.iter() {
            if w.site != site {
                continue;
            }
            if Some(w.id) == self.storm_inspector.selected {
                let rows = w.rows.iter().filter(|r| r.link != Link::Missing);
                hits.extend(rows.map(|r| (far(r.ll), w.id, Some(r.clone()))));
            } else if let Some(r) = shown.and_then(|t| w.at(t, 300)) {
                hits.push((far(r.ll), w.id, None));
            }
        }
        hits.retain(|h| h.0 <= tap_r2(12.0));
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        match hits.into_iter().next() {
            // The one on screen already: the press is for what is under it.
            Some((_, _, Some(r))) if Some(r.time) == shown => false,
            Some((_, _, Some(r))) => {
                self.storm_inspector.scroll_to = Some(r.time);
                self.active = idx;
                self.storm_goto(&site, r.time, self.camera_ll(idx), ctx);
                true
            }
            Some((_, id, None)) => {
                self.storm_inspector.selected = Some(id);
                self.storm_inspector.compare = false;
                true
            }
            None => false,
        }
    }

    fn camera_ll(&self, idx: usize) -> [f64; 2] {
        let c = self.views[idx].camera.center;
        let (lon, lat) = crate::render::mercator::world_to_lonlat(c.0, c.1);
        [lon, lat]
    }

    /// The watched storms on pane `idx`: the picked one's path with a dot a scan, dashed over
    /// scans it was not found in, and every one's name where the scan shown has it.
    pub(super) fn paint_watched_storms(
        &self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        if !self.storm_inspector.open {
            return;
        }
        let Some(site) = self.views[idx].site.as_deref() else {
            return;
        };
        let shown = self.shown_time(idx);
        let screen = |ll: [f64; 2]| {
            let w = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
            let (x, y) = cam.world_to_screen(w, vp);
            egui::pos2(prect.left() + x, prect.top() + y)
        };
        self.paint_impact(painter, prect, cam, vp, idx);
        let back = egui::Color32::from_black_alpha(170);
        for (n, w) in self.settings.watchlist.storms.iter().enumerate() {
            if w.site != site {
                continue;
            }
            let color = COLORS[n % COLORS.len()];
            let picked = Some(w.id) == self.storm_inspector.selected;
            if picked && !w.fixed {
                let mut last: Option<egui::Pos2> = None;
                let mut gap = false;
                for r in &w.rows {
                    if r.link == Link::Missing {
                        gap = true;
                        continue;
                    }
                    let p = screen(r.ll);
                    if let Some(q) = last {
                        painter.line_segment([q, p], egui::Stroke::new(4.0, back));
                        let line = egui::Stroke::new(2.0, PATH);
                        if gap {
                            painter.extend(egui::Shape::dashed_line(&[q, p], line, 5.0, 5.0));
                        } else {
                            painter.line_segment([q, p], line);
                        }
                    }
                    last = Some(p);
                    gap = false;
                }
                for r in w.rows.iter().filter(|r| r.link != Link::Missing) {
                    let p = screen(r.ll);
                    painter.circle(p, 4.0, color, egui::Stroke::new(1.0, back));
                    if r.link == Link::Unsure {
                        painter.circle_stroke(p, 6.5, egui::Stroke::new(1.0, PATH));
                    }
                }
            }
            let Some(r) = shown.and_then(|t| w.at(t, 150)) else {
                continue;
            };
            let p = screen(r.ll);
            if !prect.expand(40.0).contains(p) {
                continue;
            }
            let missing = r.link == Link::Missing;
            let ring = egui::Stroke::new(if picked { 2.5 } else { 1.5 }, color);
            if missing {
                let c: Vec<egui::Pos2> = (0..=24)
                    .map(|i| p + egui::Vec2::angled(i as f32 / 24.0 * std::f32::consts::TAU) * 12.0)
                    .collect();
                painter.extend(egui::Shape::dashed_line(&c, ring, 3.0, 4.0));
            } else {
                painter.circle_stroke(p, 12.0, egui::Stroke::new(4.0, back));
                painter.circle_stroke(p, 12.0, ring);
            }
            let words = if missing {
                format!("{}: not found in this scan", w.name)
            } else {
                w.name.clone()
            };
            let font = egui::FontId::proportional(12.0);
            let galley = painter.layout_no_wrap(words, font, color);
            let at = p + egui::vec2(15.0, -galley.size().y - 4.0);
            let rect = egui::Rect::from_min_size(at, galley.size()).expand(3.0);
            painter.rect_filled(rect, 3.0, back);
            painter.galley(at, galley, color);
        }
    }

    /// While the map waits for a press, the page may be folded away: say so on the map.
    fn picking_bar(&mut self, ctx: &egui::Context) {
        let up = ctx.content_rect().bottom() - self.chrome_rect.bottom() + 16.0;
        let area = egui::Area::new(egui::Id::new("storm_pick"))
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -up))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(if self.storm_inspector.picking {
                            "Press a storm or a place"
                        } else {
                            "Press the place"
                        });
                        let cancel = egui::Button::new("Cancel").min_size(egui::vec2(60.0, 40.0));
                        ui.add(cancel).clicked()
                    })
                    .inner
                })
            });
        self.mobile_occlusion.push(area.response.rect);
        if area.inner.inner {
            self.storm_inspector.picking = false;
            self.storm_inspector.impact.dropping = false;
        }
    }

    /// The page.
    pub(crate) fn storm_inspector_window(&mut self, ctx: &egui::Context) {
        let progress = self.storm_inspector_step(ctx);
        self.storm_inspector.progress = progress;
        let board = self.impact_step();
        if !self.storm_inspector.open {
            self.storm_inspector.picking = false;
            return;
        }
        if self.storm_inspector.wants_press() {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            self.picking_bar(ctx);
        }
        let mut open = true;
        let title = "Storm inspector";
        let t = self.ws_tokens();
        let metric = self.metric_in(self.active);
        let mut act = None;
        let selected = self
            .storm_inspector
            .selected
            .and_then(|id| self.settings.watchlist.get(id))
            .cloned();
        let site = selected.as_ref().map(|w| w.site.clone());
        let pane = site.as_deref().and_then(|s| self.inspector_pane(s));
        let shown = pane.and_then(|p| self.shown_time(p));
        let row = selected
            .as_ref()
            .and_then(|w| w.at(shown?, 150))
            .filter(|r| r.link != Link::Missing);
        // What other sources say about the spot, for the scan shown only.
        let beside = match (row, pane) {
            (Some(r), Some(p)) if p == self.active => Some(self.beside_place(r.ll)),
            _ => None,
        };
        let tz = match &site {
            Some(s) => self.replay_tz(s),
            None => self.active_tz(),
        };
        let live = !self.replaying()
            && self.views[self.active].timeline.following
            && self.storm_inspector.home.is_none();
        let window = self.drawer.page_sized(
            ctx,
            title,
            &mut open,
            false,
            400.0,
            egui::Window::new(title)
                .id(egui::Id::new("storm_inspector"))
                .default_width(400.0)
                .vscroll(true),
        );
        if let Some(window) = window {
            let markers = &self.settings.markers;
            let list = &mut self.settings.watchlist;
            let s = &mut self.storm_inspector;
            let page = Page {
                t: &t,
                tz,
                shown,
                live,
                progress,
                metric,
            };
            window.show(ctx, |ui| {
                if crate::platform::phone_layout() {
                    ui.spacing_mut().interact_size.y = 44.0;
                    ui.spacing_mut().button_padding.y = 8.0;
                }
                page.head(ui, list, s, &mut act);
                if s.impact.on {
                    page.places(ui, list, markers, s, board.as_ref(), &mut act);
                    return;
                }
                let Some(w) = selected else {
                    ui.add_space(6.0);
                    ui.label(if s.picking {
                        "Press a storm on the map."
                    } else {
                        "Press \u{201c}Pick on map\u{201d}, then a storm or any spot. It is \
                         measured in each scan near the one shown and kept here."
                    });
                    return;
                };
                if s.compare {
                    page.compare(ui, list);
                    return;
                }
                let path = s.paths.get(&w.id).cloned();
                page.storm(ui, list, s, &w, path.as_ref(), beside.as_ref(), &mut act);
            });
        }
        if !open {
            self.storm_inspector.open = false;
            self.storm_inspector.fetch = false;
        }
        if let Some(act) = act {
            self.storm_act(act, site, ctx);
        }
    }

    pub(super) fn storm_act(&mut self, act: Act, site: Option<String>, ctx: &egui::Context) {
        let s = &mut self.storm_inspector;
        match act {
            Act::Select(id) => {
                s.selected = Some(id);
                s.compare = false;
                s.impact.on = false;
                s.impact.past = None;
            }
            Act::Choose(id) => {
                s.selected = Some(id);
                s.impact.past = None;
            }
            Act::At(id, time, ll) => {
                s.selected = Some(id);
                s.impact.past = None;
                let site = self.settings.watchlist.get(id).map(|w| w.site.clone());
                if let Some(site) = site {
                    self.storm_goto(&site, time, ll, ctx);
                }
            }
            Act::Impact(a) => self.impact_act(a, ctx),
            Act::Pick => {
                s.picking = !s.picking;
                if s.picking && self.phone_station() {
                    self.dock.sheet = chrome::Sheet::Peek;
                }
            }
            Act::Compare => {
                s.compare = !s.compare;
                s.impact.on = false;
                if s.compare && self.dock.phone {
                    self.dock.sheet = chrome::Sheet::Full; // a table
                }
            }
            Act::Span(m) => s.span = m,
            Act::Fetch(on) => {
                s.fetch = on;
                if !on {
                    // What is on its way may land; nothing further is asked for.
                    s.requested.clear();
                }
            }
            Act::Retry => {
                s.failed.clear();
                s.requested.clear();
                s.fetch = true;
            }
            Act::Remove(id) => {
                self.settings.watchlist.storms.retain(|w| w.id != id);
                s.paths.remove(&id);
                s.selected = self.settings.watchlist.storms.last().map(|w| w.id);
                self.settings.save();
            }
            Act::Pin => {
                if let Some(w) = s
                    .selected
                    .and_then(|id| self.settings.watchlist.get_mut(id))
                {
                    w.pinned = true;
                    w.rows.clear();
                    s.revision += 1;
                    self.settings.save();
                }
            }
            Act::Continue(seed) => {
                if let Some(w) = s
                    .selected
                    .and_then(|id| self.settings.watchlist.get_mut(id))
                {
                    w.continue_with(seed);
                    s.revision += 1;
                    self.settings.save();
                }
            }
            Act::Goto(time, ll) => {
                if let Some(site) = site {
                    self.storm_goto(&site, time, ll, ctx);
                }
            }
            Act::Live => self.storm_back_to_live(ctx),
            Act::Section(way) => {
                if let Some(id) = self.storm_inspector.selected {
                    self.section_through(id, way, ctx);
                }
            }
            Act::History => {
                if let Some(id) = self.storm_inspector.selected {
                    self.section_history(id);
                }
            }
        }
    }
}

/// What the page needs of the app to draw itself.
pub(super) struct Page<'a> {
    pub t: &'a ws::Tokens,
    pub tz: Option<wxdata::tz::Tz>,
    pub shown: Option<i64>,
    pub live: bool,
    pub progress: Progress,
    pub metric: bool,
}

/// A storm's name, its colour and its samples, on one chart.
type Line<'a> = (&'a str, egui::Color32, Vec<(f64, f32)>);

impl Page<'_> {
    pub(super) fn clock(&self, t: i64) -> String {
        chrono::DateTime::from_timestamp(t, 0)
            .map(|t| crate::timefmt::fmt_clock(t, self.tz, false))
            .unwrap_or_default()
    }

    fn weak(&self, ui: &mut egui::Ui, words: impl Into<String>) {
        ui.add(egui::Label::new(ws::text(words, 11.5, self.t.text_dim)).wrap());
    }

    fn head(
        &self,
        ui: &mut egui::Ui,
        list: &scans::Watchlist,
        s: &StormInspector,
        act: &mut Option<Act>,
    ) {
        ui.horizontal_wrapped(|ui| {
            let words = if s.picking {
                "Cancel picking"
            } else {
                "Pick on map"
            };
            if ui.selectable_label(s.picking, words).clicked() {
                *act = Some(Act::Pick);
            }
            for w in &list.storms {
                let on = s.selected == Some(w.id) && !s.compare && !s.impact.on;
                if ui.selectable_label(on, &w.name).clicked() {
                    *act = Some(Act::Select(w.id));
                }
            }
            if list.storms.len() > 1 && ui.selectable_label(s.compare, "Compare").clicked() {
                *act = Some(Act::Compare);
            }
            if ui
                .selectable_label(s.impact.on, "Places")
                .on_hover_text("Each storm against your places: how far, which way, and when")
                .clicked()
            {
                *act = Some(Act::Impact(super::storm_impact_ui::ImpactAct::Show));
            }
            if !self.live && ui.button("Back to live").clicked() {
                *act = Some(Act::Live);
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn storm(
        &self,
        ui: &mut egui::Ui,
        list: &mut scans::Watchlist,
        s: &mut StormInspector,
        w: &scans::Watch,
        path: Option<&Path>,
        beside: Option<&chrome::BesidePlace>,
        act: &mut Option<Act>,
    ) {
        let end = path.map_or(End::Unread, |p| p.end);
        let warn = |ui: &mut egui::Ui, words: String| {
            ui.add(egui::Label::new(ws::text(words, 12.0, self.t.warn)).wrap());
        };
        let date = w
            .rows
            .iter()
            .rfind(|r| r.link != Link::Missing)
            .and_then(|r| chrono::DateTime::from_timestamp(r.time, 0));
        if let Some(d) = date {
            let age = humanize((Utc::now() - d).num_seconds().max(0));
            let day = crate::archive_events::stamp(d, self.tz);
            self.weak(ui, format!("{}: last sample {day}, {age} ago", w.site));
        }
        if w.pinned {
            self.weak(ui, "A fixed place on the ground. Storms pass over it.");
        } else if w.fixed {
            warn(
                ui,
                "No storm cell (45 dBZ or more) was at this point, so it is a fixed place on the \
                 ground. Storms pass over it."
                    .into(),
            );
            if let (Some(near), Some(seed)) = (path.and_then(|p| p.near), w.seeds.first()) {
                let (km, toward) = crate::geo::great_circle(seed.ll, near.ll);
                let away = storm_track::distance(km, self.metric);
                let words = format!(
                    "Follow the storm {away} {} instead",
                    storm_track::compass(toward)
                );
                if ui.button(words).clicked() {
                    *act = Some(Act::Continue(near));
                }
            }
        }
        match end {
            End::Followed => {}
            End::Unread if w.rows.is_empty() => {
                self.weak(ui, "The scan it was picked in has not been read yet.")
            }
            End::Unread => self.weak(ui, "From an earlier session."),
            End::Gap { last } => warn(
                ui,
                format!(
                    "Not found since {}. It may come back; no other storm is taken for it.",
                    self.clock(last)
                ),
            ),
            End::Lost { last } => warn(
                ui,
                format!(
                    "Lost after {}. That says the cell was no longer found, not that the danger \
                     is over.",
                    self.clock(last)
                ),
            ),
            End::Merged { last } => warn(
                ui,
                format!("Merged into another storm after {}.", self.clock(last)),
            ),
            End::Parted { last, at } => warn(
                ui,
                format!(
                    "Followed to {}. At {} the nearest core is another one, so it is not taken \
                     for this storm.",
                    self.clock(last),
                    self.clock(at)
                ),
            ),
        }
        self.choices(ui, path, act);
        self.reading(ui, s, act);
        self.sections(ui, w, act);

        ws::section_rule(ui, self.t, "Measured by the radar");
        self.rows(ui, s, w, act);
        for b in path.iter().flat_map(|p| &p.beside) {
            let at = self.clock(b.time);
            let words = match b.what {
                Kin::CameFrom => format!("{at}: began beside another storm"),
                Kin::Split => format!("{at}: another storm began beside it"),
                Kin::Joined => format!("{at}: another storm merged into it"),
                Kin::WentInto => format!("{at}: merged into the storm there"),
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(ws::text(words, 12.0, self.t.text));
                let seed = Seed {
                    time: b.time,
                    ll: b.ll,
                };
                if ui.button("Show").clicked() {
                    *act = Some(Act::Goto(b.time, b.ll));
                }
                if matches!(b.what, Kin::Split | Kin::WentInto)
                    && ui
                        .button("Follow that one from there")
                        .on_hover_text("The samples before stay this storm's")
                        .clicked()
                {
                    *act = Some(Act::Continue(seed));
                }
            });
        }
        self.trends(ui, &[(w, PATH)]);
        self.limits(ui, w, act);

        ws::section_rule(ui, self.t, "Official warnings");
        match beside {
            None => self.weak(ui, "Shown for the scan on screen, when it has a sample."),
            Some(b) if !b.warnings_loaded => self.weak(ui, "Not loaded."),
            Some(b) if b.warnings.is_empty() => {
                self.weak(ui, "None loaded covers it at the time shown.")
            }
            Some(b) => {
                for w in &b.warnings {
                    warn(ui, w.clone());
                }
            }
        }
        ws::section_rule(ui, self.t, "Markers (experimental)");
        match beside {
            None => {}
            Some(b) => match &b.marker {
                Some(m) => {
                    ui.label(ws::text(m, 12.0, self.t.text));
                    self.weak(ui, crate::marker_words::NOT);
                }
                None if b.ambiguous > 0 => self.weak(
                    ui,
                    "A marker is about as near to another storm, so it is given to neither.",
                ),
                None if b.detectors_ran => self.weak(
                    ui,
                    format!("None at this storm. {}.", crate::marker_words::NO_ALL_CLEAR),
                ),
                None => self.weak(ui, "Off."),
            },
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if let Some(w) = list.get_mut(w.id) {
                let edit = egui::TextEdit::singleline(&mut w.name).desired_width(150.0);
                ui.add(edit).named("Name");
            }
            if ui.button("Remove").clicked() {
                *act = Some(Act::Remove(w.id));
            }
        });
    }

    /// How far the reading has got, and what is asked of the user for more.
    pub(super) fn reading(&self, ui: &mut egui::Ui, s: &StormInspector, act: &mut Option<Act>) {
        let p = self.progress;
        ui.horizontal_wrapped(|ui| {
            for (m, name) in SPANS {
                if ui
                    .selectable_label(s.span == m, name)
                    .on_hover_text("Scans this long before and after the one shown")
                    .clicked()
                {
                    *act = Some(Act::Span(m));
                }
            }
            if p.read == p.of {
                return self.weak(ui, format!("{} scans read", p.of));
            }
            if s.reading.is_some() || s.fetch && p.away > 0 {
                ui.spinner();
            }
            self.weak(ui, format!("{} of {} scans read", p.read, p.of));
            if p.away > 0 && !s.fetch {
                let mb = p.away * 9;
                if ui
                    .button(format!("Download {} more (about {mb} MB)", p.away))
                    .clicked()
                {
                    *act = Some(Act::Fetch(true));
                }
            } else if p.away > 0 && ui.button("Stop").clicked() {
                *act = Some(Act::Fetch(false));
            }
            if p.failed > 0 {
                ui.label(ws::text(
                    format!("{} could not be read", p.failed),
                    11.5,
                    self.t.warn,
                ));
                if ui.button("Try again").clicked() {
                    *act = Some(Act::Retry);
                }
            }
        });
    }

    /// The ways into the section page.
    pub(super) fn sections(&self, ui: &mut egui::Ui, w: &scans::Watch, act: &mut Option<Act>) {
        let ready = w.rows.iter().any(|r| r.link != Link::Missing);
        ui.horizontal_wrapped(|ui| {
            let ways: &[(&str, &str, super::Through)] = if w.motion().is_some() {
                &[
                    (
                        "Section along its motion",
                        "Cut through it the way it moves; the cut goes with it",
                        super::Through::Along,
                    ),
                    (
                        "Across",
                        "Cut through it square to the way it moves",
                        super::Through::Across,
                    ),
                ]
            } else {
                &[(
                    "Section, west to east",
                    "Along or across its motion needs three scans of it",
                    super::Through::WestEast,
                )]
            };
            for (name, why, way) in ways {
                let b = ui.add_enabled(ready, egui::Button::new(*name));
                if b.on_hover_text(*why).clicked() {
                    *act = Some(Act::Section(*way));
                }
            }
            let b = ui.add_enabled(ready, egui::Button::new("Time-height"));
            if b.on_hover_text("Its beams over the place, a column a scan")
                .clicked()
            {
                *act = Some(Act::History);
            }
        });
    }

    /// A line a scan, newest first; pressing one shows that scan there.
    fn rows(
        &self,
        ui: &mut egui::Ui,
        s: &mut StormInspector,
        w: &scans::Watch,
        act: &mut Option<Act>,
    ) {
        let t = self.t;
        let phone = crate::platform::phone_layout();
        let h = if phone { 44.0 } else { 24.0 };
        let clock_w = 92.0;
        let col = |rect: egui::Rect, i: usize| {
            let w = (rect.width() - clock_w) / MEASURED.len() as f32;
            rect.left() + clock_w + w * (i as f32 + 1.0) - 6.0
        };
        let (head, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
        for (i, short) in ["dBZ", "\u{394}V m/s", "CC", "ZDR", "KDP"]
            .iter()
            .enumerate()
        {
            ui.painter().text(
                egui::pos2(col(head, i), head.center().y),
                egui::Align2::RIGHT_CENTER,
                short,
                egui::FontId::proportional(11.0),
                t.text_faint,
            );
        }
        for r in w.rows.iter().rev() {
            let here = self.shown.is_some_and(|t| (t - r.time).abs() <= 60);
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
            let clock = self.clock(r.time);
            let values: Vec<String> = MEASURED
                .iter()
                .map(|(_, _, d, get)| {
                    let v = r.reading.as_ref().and_then(get);
                    v.map_or("\u{2013}".into(), |v| format!("{v:.*}", d))
                })
                .collect();
            let said = match r.link {
                Link::Missing => format!("{clock}: not found in this scan. Show it"),
                _ => {
                    let words = MEASURED.iter().zip(&values).map(|((name, unit, ..), v)| {
                        if v == "\u{2013}" {
                            format!("{name} not measured")
                        } else {
                            format!("{name} {v} {unit}").trim_end().to_string()
                        }
                    });
                    let words: Vec<String> = words.collect();
                    let sure = if r.link == Link::Unsure {
                        ", may be another storm"
                    } else {
                        ""
                    };
                    format!("{clock}{sure}: {}. Show it", words.join(", "))
                }
            };
            if s.scroll_to == Some(r.time) {
                resp.scroll_to_me(Some(egui::Align::Center));
                s.scroll_to = None;
            }
            if resp.clicked() {
                *act = Some(Act::Goto(r.time, r.ll));
            }
            let p = ui.painter();
            let fill = if here {
                t.accent.gamma_multiply(0.35)
            } else if resp.hovered() || resp.has_focus() {
                t.field_hi
            } else {
                t.field
            };
            p.rect_filled(rect.shrink2(egui::vec2(0.0, 1.0)), 3.0, fill);
            let mark = match r.link {
                Link::Unsure => " ?",
                Link::Picked if !w.fixed => " \u{2022}",
                _ => "",
            };
            p.text(
                rect.left_center() + egui::vec2(6.0, 0.0),
                egui::Align2::LEFT_CENTER,
                format!("{clock}{mark}"),
                egui::FontId::proportional(12.0),
                t.text,
            );
            if r.link == Link::Missing {
                p.text(
                    egui::pos2(rect.right() - 6.0, rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    "not found in this scan",
                    egui::FontId::proportional(12.0),
                    t.warn,
                );
            } else {
                for (i, v) in values.iter().enumerate() {
                    p.text(
                        egui::pos2(col(rect, i), rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        v,
                        egui::FontId::monospace(12.0),
                        t.text,
                    );
                }
            }
            resp.named(&said);
        }
        if w.rows.iter().any(|r| r.link == Link::Unsure) {
            self.weak(ui, "? may be another storm: one was nearly as near.");
        }
        if let Some(m) = w.motion() {
            let speed = if self.metric {
                format!("{:.0} km/h", m.kmh)
            } else {
                format!("{:.0} mph", m.kmh / 1.609_344)
            };
            let toward = storm_track::compass(m.toward_deg);
            let off = storm_track::distance(m.off_km, self.metric);
            ui.label(ws::text(
                format!("Moving {toward} at {speed}"),
                13.0,
                t.text,
            ));
            self.weak(
                ui,
                format!(
                    "From {} scans; its centre was up to {off} off that line.",
                    m.scans
                ),
            );
        }
    }

    fn trends(&self, ui: &mut egui::Ui, storms: &[(&scans::Watch, egui::Color32)]) {
        let fmt = |x: f64| self.clock(x as i64);
        for (name, unit, _, get) in MEASURED {
            let lines: Vec<Line> = storms
                .iter()
                .map(|(w, c)| {
                    let points = w
                        .rows
                        .iter()
                        .filter_map(|r| Some((r.time as f64, get(r.reading.as_ref()?)?)))
                        .collect();
                    (w.name.as_str(), *c, points)
                })
                .collect();
            if lines.iter().all(|l| l.2.len() < 2) {
                continue;
            }
            let series: Vec<ws::Series> = lines
                .iter()
                .map(|(name, color, points)| ws::Series {
                    name,
                    color: *color,
                    points,
                })
                .collect();
            ws::series_chart(ui, self.t, ("storm", name), name, unit, &series, &fmt);
            ui.add_space(3.0);
        }
    }

    /// What the numbers cannot say.
    fn limits(&self, ui: &mut egui::Ui, w: &scans::Watch, act: &mut Option<Act>) {
        let row = self.shown.and_then(|t| w.at(t, 150)).or(w.rows.last());
        let wide = row
            .and_then(|r| r.area_km2)
            .filter(|a| scans::radius_km(*a) > cell_core::CORE_KM * 1.3);
        if let Some(a) = wide {
            let words = format!(
                "Its cell covers {a:.0} km\u{b2} and may hold several storms. The numbers are for \
                 its middle only."
            );
            ui.add(egui::Label::new(ws::text(words, 12.0, self.t.warn)).wrap());
            if ui.button("Measure where I pressed instead").clicked() {
                *act = Some(Act::Pin);
            }
        }
        let Some(r) = row.and_then(|r| r.reading.as_ref()) else {
            return;
        };
        if let (Some(lo), Some(hi)) = (r.low_km, r.high_km) {
            let (lo, hi) = (f64::from(lo), f64::from(hi));
            let height = |km: f64| {
                if self.metric {
                    format!("{km:.1} km")
                } else {
                    format!("{:.0} ft", (km * 328.084).round() * 10.0)
                }
            };
            self.weak(
                ui,
                format!(
                    "The beam passed {} to {} above the radar here. Nothing below was seen.",
                    height(lo),
                    height(hi)
                ),
            );
        }
        if !r.absent.is_empty() {
            let what = r.absent.join(", ");
            let words = format!("This scan has no {what}.");
            ui.add(egui::Label::new(ws::text(words, 12.0, self.t.warn)).wrap());
        }
        self.weak(
            ui,
            format!(
                "Within {:.0} km of the centre, every tilt; CC, ZDR and KDP where the echo is 40 \
                 dBZ or more. \u{2013} is not measured. A quiet number is not an all-clear.",
                cell_core::CORE_KM
            ),
        );
    }

    /// The watched storms side by side at the scan shown.
    fn compare(&self, ui: &mut egui::Ui, list: &scans::Watchlist) {
        let rows: Vec<Option<&Row>> = list
            .storms
            .iter()
            .map(|w| w.at(self.shown?, 300).filter(|r| r.link != Link::Missing))
            .collect();
        egui::ScrollArea::horizontal().show(ui, |ui| {
            egui::Grid::new("storm_compare")
                .striped(true)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    ui.label("");
                    for (n, w) in list.storms.iter().enumerate() {
                        ui.colored_label(COLORS[n % COLORS.len()], &w.name);
                    }
                    ui.end_row();
                    let line = |ui: &mut egui::Ui, name: &str, f: &dyn Fn(usize) -> String| {
                        ui.label(ws::text(name, 12.0, self.t.text_dim));
                        for i in 0..rows.len() {
                            ui.monospace(f(i));
                        }
                        ui.end_row();
                    };
                    line(ui, "Radar", &|i| list.storms[i].site.clone());
                    line(ui, "Scan", &|i| {
                        rows[i].map_or("none near".into(), |r| self.clock(r.time))
                    });
                    for (name, unit, d, get) in MEASURED {
                        let label = format!("{name} {unit}");
                        line(ui, &label, &|i| {
                            let v = rows[i].and_then(|r| get(r.reading.as_ref()?));
                            v.map_or("\u{2013}".into(), |v| format!("{v:.d$}"))
                        });
                    }
                    line(ui, "Lowest beam km", &|i| {
                        let v = rows[i].and_then(|r| r.reading.as_ref()?.low_km);
                        v.map_or("\u{2013}".into(), |v| format!("{v:.1}"))
                    });
                    let unit = if self.metric { "km/h" } else { "mph" };
                    line(ui, &format!("Moving {unit}"), &|i| {
                        list.storms[i].motion().map_or("\u{2013}".into(), |m| {
                            let toward = storm_track::compass(m.toward_deg);
                            let speed = if self.metric { 1.0 } else { 1.609_344 };
                            format!("{toward} {:.0}", m.kmh / speed)
                        })
                    });
                });
        });
        self.weak(
            ui,
            "Storms farther from the radar are seen higher up and by a wider beam, so numbers at \
             different ranges do not compare like for like.",
        );
        let storms: Vec<(&scans::Watch, egui::Color32)> = list
            .storms
            .iter()
            .enumerate()
            .map(|(n, w)| (w, COLORS[n % COLORS.len()]))
            .collect();
        self.trends(ui, &storms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first records of a real volume are its surveillance cut, which carries no velocity.
    #[test]
    fn a_scan_without_a_product_says_which() {
        let bytes =
            include_bytes!("../../../wxdata/tests/data/corpus/mayfield-2021-first-records.ar2");
        let scan = Arc::new(level2::decode_volume(bytes.to_vec()).unwrap());
        let id = ("KPAH".to_string(), 1, "V".to_string());
        let at = [-88.64, 36.74];
        let nowhere = [-80.0, 30.0];
        let radar = Some([-88.772, 37.068]);
        let r = read(scan, None, id, &[], &[at, nowhere], radar).unwrap();
        let got = r.reading(at).unwrap().as_ref().unwrap();
        assert!(got.dbz.is_some() && got.delta_v.is_none(), "{got:?}");
        assert_eq!(got.absent, ["velocity"], "{got:?}");
        assert!(got.low_km.unwrap() > 0.1 && got.high_km >= got.low_km);
        assert_eq!(
            r.reading(nowhere),
            Some(&None),
            "read, and nothing was there"
        );
    }
}

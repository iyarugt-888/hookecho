//! Radar, satellite and lightning read together: panes, a divider or one map with the imagery
//! under the radar, on one clock that steps by whichever source's own scans the reader picks.
//! Nothing is shown that is not within the chosen match of that clock: a layer with no such frame
//! is blank and says so. The card is in `observe_ui`.
//!
//! It is built from what was there: the shared pane clock (`pane_time`), the satellite requests
//! (`goes_context`, `goes_panes`), the divider (`pane_swipe`) and saved workspaces.

use super::goes_context::GoesRequest;
use super::*;
use crate::render::FieldLayer as FL;
use wxdata::glm::Covered;
use wxdata::goes_abi::{Satellite, ScanFrame, Sector};

/// The sun this high (degrees) at the middle of the map is enough for the visible band.
const DAYLIGHT: f64 = 8.0;
/// Length of the strip, minutes.
const SPAN_MIN: i64 = 60;
/// A frame that has not come by then is stepped past, s.
const STEP_WAIT_S: f64 = 8.0;
/// The first radar scan has the network to itself for at most this long, s.
const RADAR_FIRST_S: f64 = 8.0;
/// Tries for one archive minute's lightning, and one listing's pause between tries at most, s.
const TRIES: u32 = 4;
const LISTING_WAIT_S: f64 = 300.0;
/// The newest lightning file older than this, or the newest satellite scan later than this many
/// scans, is a stopped feed, s.
const LIGHTNING_LATE_S: i64 = 180;
const LATE_SCANS: u64 = 4;
/// Decoded satellite kept on a phone.
#[cfg(not(target_arch = "wasm32"))]
const PHONE_DECODED: usize = 32 << 20;

/// How many minutes of GLM flashes a scrubbed-back view shows: the dots' fade is fifteen, but
/// the last ten carry all but the faintest, at a third fewer granules to read.
pub(super) const GLM_ARCHIVE_MINUTES: i64 = 10;

/// The GLM flashes a view at `target` shows, and the time their age is told against: live, the
/// feed and now; scrubbed back, the archive window when it is the one for this minute (else
/// nothing, rather than today's flashes over an old scan).
pub(super) fn glm_flashes_for<'a>(
    target: Option<DateTime<Utc>>,
    live: &'a std::collections::VecDeque<wxdata::glm::Flash>,
    archive: Option<&'a (DateTime<Utc>, Vec<wxdata::glm::Flash>)>,
    now: DateTime<Utc>,
) -> (Vec<&'a wxdata::glm::Flash>, DateTime<Utc>) {
    match target {
        None => (live.iter().collect(), now),
        Some(t) => match archive {
            Some((end, flashes)) if glm_slot(*end) == glm_slot(t) => {
                (flashes.iter().filter(|f| f.time <= t).collect(), t)
            }
            _ => (Vec::new(), t),
        },
    }
}

/// The minute a GLM archive window belongs to.
pub(super) fn glm_slot(t: DateTime<Utc>) -> i64 {
    t.timestamp().div_euclid(60)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Layout {
    /// The imagery under the radar, on one map.
    OneMap,
    #[default]
    SideBySide,
    /// Two maps in one place, with a line to drag between them.
    Divider,
    /// Radar, visible and infrared.
    Three,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Imagery {
    /// Visible by day, infrared by night, at the time and place shown.
    #[default]
    Auto,
    Visible,
    Infrared,
}

/// Whose scans the clock steps by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Step {
    #[default]
    Radar,
    Satellite,
}

/// The reader's choices, kept between runs.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ObservePrefs {
    pub(crate) layout: Layout,
    pub(crate) imagery: Imagery,
    pub(crate) step: Step,
    /// Every pane on one time.
    pub(crate) linked: bool,
    pub(crate) lightning: bool,
    /// Frames a second.
    pub(crate) speed: f32,
}

impl Default for ObservePrefs {
    fn default() -> Self {
        Self {
            layout: Layout::default(),
            imagery: Imagery::default(),
            step: Step::default(),
            linked: true,
            lightning: true,
            speed: 2.0,
        }
    }
}

/// What a saved view holds beside its panes: the choices, and the app's own settings they go with.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedView {
    #[serde(flatten)]
    prefs: ObservePrefs,
    opacity: f32,
    match_min: u16,
    west: bool,
    sector: Sector,
}

/// The arrangement to go back to.
struct Before {
    active: usize,
    others: Vec<MapView>,
    layout: crate::workspace::PaneLayout,
    link_times: bool,
    lock_source_time: bool,
    lightning: bool,
    links: crate::pane_links::SpatialLinks,
    imagery: Vec<FL>,
}

/// A listing of a band's scans over some hours.
#[derive(Clone, Copy, PartialEq, Debug)]
struct ListKey {
    west: bool,
    sector: Sector,
    band: u8,
    from: DateTime<Utc>,
    /// `None`: up to now, read again as scans come.
    to: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct Listing {
    key: Option<ListKey>,
    scans: Vec<ScanFrame>,
    /// The key was answered at least once.
    read: bool,
    busy: bool,
    error: Option<String>,
    failures: u32,
    at: f64,
    #[allow(clippy::type_complexity)]
    rx: Option<std::sync::mpsc::Receiver<(ListKey, Result<Vec<ScanFrame>, String>)>>,
}

struct Play {
    stepped: f64,
}

#[derive(Default)]
pub(crate) struct Observe {
    pub on: bool,
    /// The card shows its controls and the table.
    pub open: bool,
    before: Option<Before>,
    /// What the strip spans.
    pub(super) span: Option<(DateTime<Utc>, DateTime<Utc>)>,
    listing: Listing,
    play: Option<Play>,
    ahead: std::sync::Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// What the archive lightning in hand was read from, and for when.
    pub(super) glm_covered: Option<(DateTime<Utc>, Covered)>,
    glm_tries: (i64, u32, f64),
    radar_since: Option<f64>,
    /// Where the panes were last drawn.
    pub(super) rects: Vec<egui::Rect>,
}

/// What a satellite layer has for the time asked of it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Sat {
    Shown(DateTime<Utc>),
    Loading,
    /// No scan within the match; the nearest there is.
    None(Option<DateTime<Utc>>),
    Failed(String),
}

/// How high the sun is over a place, degrees.
pub(super) fn sun_up(lon: f64, lat: f64, t: DateTime<Utc>) -> f64 {
    let cos = crate::astro::solar_zenith_cos(lat, lon, crate::astro::subsolar_point(t));
    90.0 - cos.clamp(-1.0, 1.0).acos().to_degrees()
}

/// The band to show by the sun's height, and the reader's say.
pub(super) fn band_for(choice: Imagery, sun: f64) -> FL {
    match choice {
        Imagery::Visible => FL::GoesVisible,
        Imagery::Infrared => FL::GoesIr,
        Imagery::Auto if sun >= DAYLIGHT => FL::GoesVisible,
        Imagery::Auto => FL::GoesIr,
    }
}

pub(super) fn band_name(layer: FL) -> &'static str {
    match layer {
        FL::GoesVisible => "visible",
        FL::GoesIr => "infrared",
        other => other.descriptor().map_or("imagery", |d| d.name),
    }
}

/// "42 s", "3 min 12 s", "2 h 05 min".
pub(super) fn how_long(d: chrono::Duration) -> String {
    let s = d.num_seconds().abs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 if s % 60 == 0 => format!("{} min", s / 60),
        60..3600 => format!("{} min {:02} s", s / 60, s % 60),
        _ => format!("{} h {:02} min", s / 3600, s % 3600 / 60),
    }
}

/// A time against the clock: "3 min 12 s before", or its age when the clock is now.
pub(super) fn against(t: DateTime<Utc>, clock: Option<DateTime<Utc>>) -> String {
    match clock {
        Some(c) if (t - c).num_seconds().abs() <= 1 => "at the clock".into(),
        Some(c) if t < c => format!("{} before", how_long(c - t)),
        Some(c) => format!("{} after", how_long(t - c)),
        None => format!("{} old", how_long(Utc::now() - t)),
    }
}

/// A failure as a reader is told it.
pub(super) fn why(e: &str) -> String {
    if e.contains("hdf5") {
        "the file came damaged, trying again".into()
    } else if e.contains("no GLM granules") {
        "no files for it".into()
    } else {
        run_compare::brief(e)
    }
}

/// The span of the strip at `at`: the one there while `at` is inside it, so it holds still as the
/// clock steps through it.
fn span_at(
    held: Option<(DateTime<Utc>, DateTime<Utc>)>,
    at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> (DateTime<Utc>, DateTime<Utc>) {
    let length = chrono::Duration::minutes(SPAN_MIN);
    match at {
        None => (now - length, now),
        Some(t) => held
            .filter(|(from, to)| *from <= t && t <= *to)
            .unwrap_or_else(|| {
                let to = (t + length / 3).min(now.max(t));
                (to - length, to)
            }),
    }
}

/// The tick after (or before) `at`, round to the other end past the last.
pub(super) fn next_tick(
    ticks: &[DateTime<Utc>],
    at: Option<DateTime<Utc>>,
    forward: bool,
    round: bool,
) -> Option<DateTime<Utc>> {
    let near = chrono::Duration::seconds(1);
    let found = match (at, forward) {
        (None, true) => None,
        (None, false) => ticks.len().checked_sub(2).map(|i| ticks[i]),
        (Some(t), true) => ticks.iter().find(|x| **x > t + near).copied(),
        (Some(t), false) => ticks.iter().rev().find(|x| **x < t - near).copied(),
    };
    found.or_else(|| {
        let end = if forward { ticks.first() } else { ticks.last() };
        end.filter(|_| round).copied()
    })
}

impl HookEchoApp {
    /// The panes with imagery on them, and which.
    pub(super) fn imagery_panes(&self) -> Vec<(usize, FL)> {
        if !self.observe.on || self.views.is_empty() {
            return Vec::new();
        }
        let one = |idx: usize| (idx, self.band_shown(idx).0);
        match self.settings.observe.layout {
            Layout::OneMap => vec![one(0)],
            Layout::SideBySide | Layout::Divider if self.views.len() > 1 => vec![one(1)],
            Layout::Three if self.views.len() > 2 => vec![(1, FL::GoesVisible), (2, FL::GoesIr)],
            _ => Vec::new(),
        }
    }

    /// Whether pane `idx` is imagery alone.
    pub(super) fn imagery_only(&self, idx: usize) -> bool {
        self.observe.on && idx > 0
    }

    /// Whether pane `idx` has the row of radar products on it.
    pub(super) fn pane_picks(&self, idx: usize) -> bool {
        let here = self.imagery_only(idx) || crate::platform::phone_layout();
        !self.obs_mode && !(self.observe.on && here)
    }

    /// The band pane `idx` is due, and how high the sun is there.
    pub(super) fn band_shown(&self, idx: usize) -> (FL, f64) {
        let c = self.views[idx].camera.center;
        let (lon, lat) = crate::render::mercator::world_to_lonlat(c.0, c.1);
        let at = self.model_target_time(idx).unwrap_or_else(Utc::now);
        let sun = sun_up(lon, lat, at);
        (band_for(self.settings.observe.imagery, sun), sun)
    }

    /// What the satellite has for pane `idx`.
    pub(super) fn sat_shown(&self, idx: usize, layer: FL) -> Sat {
        if self.goes_ready_for(idx, layer) {
            if let Some(grid) = self
                .field_state_for(idx, layer)
                .and_then(|s| s.grid.as_ref())
            {
                return Sat::Shown(grid.time);
            }
        }
        let Some(request) = self.selected_goes_request_for(idx, layer) else {
            return Sat::Loading;
        };
        if let Some(nearest) = self.no_scan_near(request) {
            return Sat::None(nearest);
        }
        match self.goes_error(request) {
            Some(e) => Sat::Failed(e),
            None => Sat::Loading,
        }
    }

    fn goes_error(&self, request: GoesRequest) -> Option<String> {
        self.acquisition.health(&RequestLane::Goes(request)).error
    }

    /// The scans listed are all there are near the time asked for, and none is near enough: the
    /// nearest of them.
    fn no_scan_near(&self, request: GoesRequest) -> Option<Option<DateTime<Utc>>> {
        let at = request.at?;
        let l = &self.observe.listing;
        let key = l.key.filter(|_| l.read)?;
        let listed = key.west == request.west && key.sector == request.sector && key.from <= at;
        if !listed || key.to.is_some_and(|to| to < at) {
            return None;
        }
        let nearest = l.scans.iter().map(|f| f.start);
        let nearest = nearest.min_by_key(|t| (*t - at).num_seconds().abs());
        (!nearest.is_some_and(|t| request.accepts_time(t))).then_some(nearest)
    }

    /// Minutes either side of the clock a satellite scan still counts.
    pub(super) fn match_min(&self, sector: Sector) -> u64 {
        u64::from(self.settings.time_mismatch_minutes).max(sector.cadence_secs() / 60)
    }

    /// The time the panes are on: `None` is live.
    pub(super) fn observe_clock(&self) -> Option<DateTime<Utc>> {
        self.model_target_time(self.active)
    }

    /// The first radar scan loads before anything beside it is asked for.
    pub(super) fn radar_goes_first(&self) -> bool {
        self.observe.on && self.observe.radar_since.is_some()
    }

    pub(super) fn open_observe(&mut self) {
        if self.observe.on {
            self.observe.open = !self.observe.open;
            return;
        }
        self.start_observe();
    }

    fn start_observe(&mut self) {
        if self.views.is_empty() {
            return;
        }
        if self.sat_loop.on {
            self.toggle_sat_loop();
        }
        pane_swipe::end();
        let active = self.active.min(self.views.len() - 1);
        let radar = self.views.remove(active);
        let imagery = [FL::GoesVisible, FL::GoesIr];
        self.observe.before = Some(Before {
            active,
            others: std::mem::take(&mut self.views),
            layout: self.pane_layout,
            link_times: self.link_times,
            lock_source_time: self.lock_source_time,
            lightning: self.show_glm,
            links: radar.spatial_links,
            imagery: imagery
                .into_iter()
                .filter(|l| radar.fields_on.contains(l))
                .collect(),
        });
        self.views = vec![radar];
        self.active = 0;
        self.observe.on = true;
        self.observe.play = None;
        self.observe.span = None;
        self.lock_source_time = false;
        self.show_glm = self.settings.observe.lightning;
        #[cfg(not(target_arch = "wasm32"))]
        if crate::platform::phone_layout() {
            wxdata::goes_abi::set_decoded_budget(PHONE_DECODED);
        }
        self.arrange_observe();
    }

    /// Give the layout chosen its panes.
    pub(super) fn arrange_observe(&mut self) {
        let layout = self.settings.observe.layout;
        let n = match layout {
            Layout::OneMap => 1,
            Layout::SideBySide | Layout::Divider => 2,
            Layout::Three => 3,
        };
        pane_swipe::end();
        self.active = 0;
        self.pane_layout = crate::workspace::PaneLayout::Balanced;
        self.views[0].spatial_links = crate::pane_links::SpatialLinks::legacy(true, true, true);
        self.set_pane_count(n);
        let moment = self.views[0].moment;
        for v in self.views.iter_mut().skip(1) {
            v.moment = moment;
            v.show_radar = false;
        }
        self.link_times = self.settings.observe.linked;
        if layout == Layout::Divider {
            pane_swipe::toggle(0, 2);
        }
        self.observe.rects.clear();
        self.put_imagery();
        self.pane_shown.clear();
    }

    /// The bands due on the panes that show them, and off the others.
    fn put_imagery(&mut self) {
        let wanted = self.imagery_panes();
        for (idx, v) in self.views.iter_mut().enumerate() {
            let layer = wanted.iter().find(|(i, _)| *i == idx).map(|(_, l)| *l);
            for l in [FL::GoesVisible, FL::GoesIr] {
                if Some(l) == layer {
                    v.fields_on.insert(l);
                } else {
                    v.fields_on.remove(&l);
                }
            }
        }
    }

    /// Back to the panes there were, the radar where it was read last.
    pub(super) fn end_observe(&mut self) {
        if !self.observe.on {
            return;
        }
        self.stop_observe();
        self.views.truncate(1);
        self.active = 0;
        let radar = &mut self.views[0];
        radar.fields_on.remove(&FL::GoesVisible);
        radar.fields_on.remove(&FL::GoesIr);
        if let Some(b) = self.observe.before.take() {
            radar.fields_on.extend(b.imagery);
            radar.spatial_links = b.links;
            let radar = self.views.remove(0);
            self.views = b.others;
            self.active = b.active.min(self.views.len());
            self.views.insert(self.active, radar);
            self.pane_layout = b.layout;
            self.lock_source_time = b.lock_source_time;
            self.show_glm = b.lightning;
            self.link_times = b.link_times;
        }
    }

    fn stop_observe(&mut self) {
        self.observe.on = false;
        self.observe.play = None;
        self.observe.radar_since = None;
        self.observe.listing = Listing::default();
        pane_swipe::end();
        #[cfg(not(target_arch = "wasm32"))]
        wxdata::goes_abi::set_decoded_budget(usize::MAX);
        self.pane_shown.clear();
        self.settings.save();
    }

    /// For a workspace being saved.
    pub(super) fn observe_to_keep(&self) -> Option<SavedView> {
        self.observe.on.then(|| SavedView {
            prefs: self.settings.observe.clone(),
            opacity: self.imagery_opacity(),
            match_min: self.settings.time_mismatch_minutes,
            west: self.settings.goes_satellite_west,
            sector: self.settings.goes_sector,
        })
    }

    /// A workspace is about to replace the panes: nothing of this view is kept.
    pub(super) fn drop_observe(&mut self) {
        self.observe.before = None;
        self.end_observe();
    }

    /// A workspace saved from this view, its panes just put back.
    pub(super) fn restore_observe(&mut self, saved: SavedView) {
        self.set_pane_count(1);
        self.active = 0;
        for l in [FL::GoesVisible, FL::GoesIr] {
            self.views[0].fields_on.remove(&l);
        }
        self.views[0].show_radar = true;
        self.settings.observe = saved.prefs;
        self.settings.time_mismatch_minutes = saved.match_min.clamp(1, 180);
        self.settings.goes_satellite_west = saved.west;
        self.settings.goes_sector = saved.sector;
        self.set_imagery_opacity(saved.opacity);
        self.start_observe();
    }

    pub(super) fn imagery_opacity(&self) -> f32 {
        let held = &self.settings.field_opacity;
        held.get(&FL::GoesIr).copied().unwrap_or(1.0)
    }

    pub(super) fn set_imagery_opacity(&mut self, v: f32) {
        for l in [FL::GoesVisible, FL::GoesIr] {
            self.settings.field_opacity.insert(l, v.clamp(0.1, 1.0));
        }
    }

    /// Every scan known of the source the clock steps by.
    fn all_ticks(&self, step: Step) -> Vec<DateTime<Utc>> {
        match step {
            Step::Radar => {
                let frames = &self.views[0].timeline.frames;
                frames.iter().filter_map(|id| id.date_time()).collect()
            }
            Step::Satellite => {
                let scans = &self.observe.listing.scans;
                scans.iter().map(|f| f.start).collect()
            }
        }
    }

    /// Those on the strip, which playback goes round.
    pub(super) fn ticks(&self, step: Step) -> Vec<DateTime<Utc>> {
        let Some((from, to)) = self.observe.span else {
            return Vec::new();
        };
        let mut ticks = self.all_ticks(step);
        ticks.retain(|t| from <= *t && *t <= to);
        ticks
    }

    pub(super) fn listing_error(&self) -> Option<&str> {
        self.observe.listing.error.as_deref()
    }

    /// Put the clock on `time`; `None` is live. Unlinked, only the pane in hand moves.
    pub(super) fn set_observe_clock(&mut self, time: Option<DateTime<Utc>>) {
        let v = &mut self.views[self.active];
        v.timeline.playing = false;
        if self.link_times {
            self.select_linked_external(time);
            return;
        }
        let site = v.site.clone().unwrap_or_default();
        let stale = match time {
            Some(t) => v.timeline.seek_to_valid_time(&site, t),
            None => v.timeline.follow_day(Utc::now().date_naive()),
        };
        if stale {
            v.volume = None;
        }
    }

    pub(super) fn step_observe(&mut self, forward: bool) {
        self.observe.play = None;
        let ticks = self.all_ticks(self.settings.observe.step);
        if let Some(t) = next_tick(&ticks, self.observe_clock(), forward, false) {
            self.set_observe_clock(Some(t));
        }
    }

    pub(super) fn observe_playing(&self) -> bool {
        self.observe.play.is_some()
    }

    pub(super) fn play_observe(&mut self, on: bool, now: f64) {
        self.observe.play = on.then_some(Play {
            stepped: now - 10.0,
        });
    }

    /// Every pane shows what the clock asks of it, or has said it cannot.
    fn observe_settled(&self) -> bool {
        let radar = self.views.iter().enumerate().all(|(idx, v)| {
            let want = v.timeline.current().map(|id| id.name());
            self.imagery_only(idx)
                || v.volume.as_ref().map(|x| x.name.as_str()) == want
                || v.timeline.unreached().is_some()
        });
        let panes = self.imagery_panes();
        let mut imagery = panes.iter().map(|(i, l)| self.sat_shown(*i, *l));
        radar && imagery.all(|s| s != Sat::Loading)
    }

    /// Per frame, before the feeds are asked: the bands, the listing, lightning that failed, and
    /// playback.
    pub(super) fn drive_observe(&mut self, ctx: &egui::Context) {
        if !self.observe.on {
            return;
        }
        let now = ctx.input(|i| i.time);
        let panes = match self.settings.observe.layout {
            Layout::OneMap => 1,
            Layout::SideBySide | Layout::Divider => 2,
            Layout::Three => 3,
        };
        // Another tool rearranged the map: its panes stay, without what this one put on them.
        if self.views.len() != panes {
            for v in &mut self.views {
                v.show_radar = true;
                v.fields_on.remove(&FL::GoesVisible);
                v.fields_on.remove(&FL::GoesIr);
            }
            let lightning = self.observe.before.take().is_some_and(|b| b.lightning);
            self.show_glm = lightning;
            self.stop_observe();
            return;
        }
        if self.settings.observe.layout == Layout::Divider && pane_swipe::current().is_none() {
            self.settings.observe.layout = Layout::SideBySide;
        }
        let v = &self.views[0];
        let waiting = v.site.is_some() && v.volume.is_none() && v.on_archive_axis();
        self.observe.radar_since = match self.observe.radar_since {
            _ if !waiting => None,
            None if self.observe.listing.key.is_none() => Some(now),
            since => since.filter(|t| now - t < RADAR_FIRST_S),
        };
        self.put_imagery();
        let clock = self.observe_clock();
        self.observe.span = Some(span_at(self.observe.span, clock, Utc::now()));
        self.list_scans(ctx, now);
        self.retry_lightning(now, clock);
        self.play_on(ctx, now, clock);
    }

    pub(super) fn list_scans(&mut self, ctx: &egui::Context, now: f64) {
        let l = &mut self.observe.listing;
        while let Some((key, result)) = l.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            if l.key != Some(key) {
                continue; // another sector or band by now
            }
            l.busy = false;
            match result {
                Ok(mut scans) => {
                    // By the time a scan is stamped with, its middle.
                    for f in &mut scans {
                        f.start = wxdata::goes_abi::scan_middle(&f.key).unwrap_or(f.start);
                    }
                    (l.scans, l.read) = (scans, true);
                    (l.error, l.failures) = (None, 0);
                }
                Err(e) => {
                    l.error = Some(e);
                    l.failures += 1;
                }
            }
        }
        if self.radar_goes_first() {
            return;
        }
        let panes = self.imagery_panes();
        let Some((idx, layer)) = panes.first().copied().or_else(|| self.saved_imagery()) else {
            return;
        };
        let Some(request) = self.selected_goes_request_for(idx, layer) else {
            return;
        };
        let Some(band) = sat_loop::goes_layer_band(layer) else {
            return;
        };
        // Whole hours, so stepping within them asks nothing new.
        let hour = |t: DateTime<Utc>| {
            DateTime::from_timestamp(t.timestamp().div_euclid(3600) * 3600, 0).unwrap_or(t)
        };
        let hours = chrono::Duration::hours;
        let (from, to) = match request.at {
            Some(at) => {
                let to = hour(at) + hours(2);
                (hour(at) - hours(1), (to < Utc::now()).then_some(to))
            }
            None => (hour(Utc::now()) - hours(1), None),
        };
        let key = ListKey {
            west: request.west,
            sector: request.sector,
            band,
            from,
            to,
        };
        let l = &mut self.observe.listing;
        if l.key != Some(key) {
            // The same scans a band over: kept on the strip till its own come.
            let same = l.key.is_some_and(|k| ListKey { band, ..k } == key);
            let scans = std::mem::take(&mut l.scans);
            *l = Listing {
                key: Some(key),
                scans: if same { scans } else { Vec::new() },
                at: f64::NEG_INFINITY,
                ..Default::default()
            };
        }
        let wait = match (l.failures, l.read, key.to) {
            (0, true, Some(_)) => return,
            (0, true, None) => 60.0,
            (0, ..) => 0.0,
            (n, ..) => (15.0 * f64::from(1u32 << n.min(6))).min(LISTING_WAIT_S),
        };
        if l.busy || now - l.at < wait {
            return;
        }
        (l.busy, l.at) = (true, now);
        let (tx, rx) = std::sync::mpsc::channel();
        l.rx = Some(rx);
        let (http, ctx) = (self.http.clone(), ctx.clone());
        self.spawner.spawn(async move {
            let satellite = if key.west {
                Satellite::West
            } else {
                Satellite::East
            };
            let to = key.to.unwrap_or_else(Utc::now);
            let scans =
                wxdata::goes_abi::scan_frames(&http, satellite, key.sector, band, key.from, to);
            let _ = tx.send((
                key,
                scans.await.map_err(|e| run_compare::brief(&e.to_string())),
            ));
            ctx.request_repaint();
        });
    }

    /// Lightning asked for once a minute of the archive: again, a few times, when that failed.
    fn retry_lightning(&mut self, now: f64, clock: Option<DateTime<Utc>>) {
        let Some(slot) = clock.map(glm_slot).filter(|_| self.show_glm) else {
            return;
        };
        if self.observe.glm_tries.0 != slot {
            self.observe.glm_tries = (slot, 0, now);
        }
        let (_, tries, since) = self.observe.glm_tries;
        let wait = 10.0 * f64::from(1u32 << tries.min(TRIES));
        if tries < TRIES && self.glm_failed(clock).is_some() && now - since > wait {
            self.observe.glm_tries = (slot, tries + 1, now);
            self.glm_archive_slot = None;
        }
    }

    /// Why there is no lightning for the clock's minute, once that is known.
    pub(super) fn glm_failed(&self, clock: Option<DateTime<Utc>>) -> Option<String> {
        let slot = glm_slot(clock?);
        let held = self.glm_archive.as_ref().map(|(end, _)| glm_slot(*end));
        if held == Some(slot) || self.glm_archive_slot != Some(slot) {
            return None;
        }
        let lane = RequestLane::Feed(crate::source_health::FeedSource::GlmArchive);
        let health = self.acquisition.health(&lane);
        health.error.filter(|_| !health.fetching)
    }

    fn play_on(&mut self, ctx: &egui::Context, now: f64, clock: Option<DateTime<Utc>>) {
        if self.views[self.active].timeline.playing {
            self.observe.play = None; // the radar's own playback leads
        }
        let Some(play) = &self.observe.play else {
            return;
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
        let speed = f64::from(self.settings.observe.speed.clamp(0.5, 10.0));
        let ticks = self.ticks(self.settings.observe.step);
        let last = clock.is_some()
            && clock.map(|c| c + chrono::Duration::seconds(1)) >= ticks.last().copied();
        let dwell = 1.0 / speed + if last { 0.8 } else { 0.0 };
        let waited = now - play.stepped;
        if waited < dwell || (waited < STEP_WAIT_S && !self.observe_settled()) {
            return;
        }
        let Some(next) = next_tick(&ticks, clock, true, true) else {
            return;
        };
        self.observe.play = Some(Play { stepped: now });
        self.set_observe_clock(Some(next));
        self.scans_ahead(ctx, &ticks, next);
    }

    /// Read the scans of the next steps while this one is looked at: two, or one on a phone.
    fn scans_ahead(&self, ctx: &egui::Context, ticks: &[DateTime<Utc>], at: DateTime<Utc>) {
        let Some(key) = self.observe.listing.key else {
            return;
        };
        let most = if crate::platform::phone_layout() {
            1
        } else {
            2
        };
        let satellite = if key.west {
            Satellite::West
        } else {
            Satellite::East
        };
        let (nx, ny) = goes_grid(key.sector);
        for t in ticks.iter().filter(|t| **t > at).take(most) {
            let scans = self.observe.listing.scans.iter();
            let Some(f) = scans.min_by_key(|f| (f.start - *t).num_seconds().abs()) else {
                return;
            };
            {
                let Ok(mut busy) = self.observe.ahead.lock() else {
                    return;
                };
                if busy.len() >= most || !busy.insert(f.key.clone()) {
                    continue;
                }
            }
            let (object, busy) = (f.key.clone(), self.observe.ahead.clone());
            let (http, ctx) = (self.http.clone(), ctx.clone());
            self.spawner.spawn(async move {
                let read = wxdata::goes_abi::decode_ahead(&http, satellite, &object, nx, ny).await;
                if let Err(e) = read {
                    log::debug!("satellite ahead {object}: {e:#}");
                }
                if let Ok(mut busy) = busy.lock() {
                    busy.remove(&object);
                }
                ctx.request_repaint();
            });
        }
    }

    /// The flashes the map shows, and what they were read from.
    pub(super) fn lightning_read(&self) -> Option<Covered> {
        match self.observe_clock() {
            None => self.glm.lock().ok()?.covered(),
            Some(t) => self
                .observe
                .glm_covered
                .filter(|(end, _)| glm_slot(*end) == glm_slot(t))
                .map(|(_, c)| c),
        }
    }

    /// How many of them are on the map of pane 0, and how many within `km` of a place.
    pub(super) fn flashes_seen(&self, at: (f64, f64), km: f64) -> (usize, usize) {
        let Ok(feed) = self.glm.lock() else {
            return (0, 0);
        };
        let archive = self.glm_archive.as_ref();
        let (flashes, _) =
            glm_flashes_for(self.observe_clock(), feed.flashes(), archive, Utc::now());
        let size = self.observe.rects.first().map(|r| r.size());
        let size = size.unwrap_or(egui::vec2(400.0, 400.0));
        let corner = |x: f32, y: f32| {
            let w = self.views[0]
                .camera
                .screen_to_world((x, y), (size.x, size.y));
            crate::render::mercator::world_to_lonlat(w.0, w.1)
        };
        let (nw, se) = (corner(0.0, 0.0), corner(size.x, size.y));
        let on = |f: &&&wxdata::glm::Flash| {
            (nw.0..=se.0).contains(&f.lon) && (se.1..=nw.1).contains(&f.lat)
        };
        let near = |f: &&&wxdata::glm::Flash| {
            crate::geo::great_circle([at.0, at.1], [f.lon, f.lat]).0 <= km
        };
        (
            flashes.iter().filter(on).count(),
            flashes.iter().filter(near).count(),
        )
    }

    pub(super) fn sat_name(&self) -> &'static str {
        if self.settings.goes_satellite_west {
            "GOES-West"
        } else {
            "GOES-East"
        }
    }

    /// What pane `idx`'s imagery is, in a line, and whether it is as asked.
    pub(super) fn imagery_line(&self, idx: usize, layer: FL) -> (String, bool) {
        let name = format!("{} {}", self.sat_name(), band_name(layer));
        let clock = self.model_target_time(idx);
        let tz = self.active_tz();
        match self.sat_shown(idx, layer) {
            Sat::Shown(t) => {
                let sector = self.goes_sector_for_pane(idx);
                let late = clock.is_none()
                    && Utc::now() - t
                        > chrono::Duration::seconds((LATE_SCANS * sector.cadence_secs()) as i64);
                let when = crate::timefmt::fmt_clock(t, tz, true);
                let note = if late { "stopped: " } else { "" };
                (format!("{name} {when}, {note}{}", against(t, clock)), !late)
            }
            Sat::Loading => (format!("{name}: loading"), true),
            Sat::None(nearest) => {
                let within = self.match_min(self.goes_sector_for_pane(idx));
                let near = nearest.map_or(String::new(), |t| {
                    let when = crate::timefmt::fmt_clock(t, tz, false);
                    format!(", nearest {when}")
                });
                (format!("{name}: no scan within {within} min{near}"), false)
            }
            Sat::Failed(e) => (format!("{name}: {}", why(&e)), false),
        }
    }

    /// Whether the lightning stops short of the clock.
    pub(super) fn lightning_late(&self, c: &Covered) -> bool {
        let (clock, most) = match self.observe_clock() {
            None => (Utc::now(), LIGHTNING_LATE_S),
            Some(t) => (t, 60),
        };
        clock - c.to > chrono::Duration::seconds(most)
    }

    /// The satellite and lightning on screen, with their own times: for a picture that leaves the
    /// app. `None` when there is neither.
    pub(crate) fn beside_radar(&self) -> Option<String> {
        let mut said: Vec<String> = Vec::new();
        let panes = self.imagery_panes();
        let active = self.active;
        let others = GOES_FRAME_LAYERS
            .into_iter()
            .filter(|l| !self.observe.on && self.views[active].fields_on.contains(l));
        for (idx, layer) in panes.into_iter().chain(others.map(|l| (active, l))) {
            if let Sat::Shown(t) = self.sat_shown(idx, layer) {
                let when = crate::timefmt::fmt_clock(t, self.active_tz(), true);
                said.push(format!("{} {} {when}", self.sat_name(), band_name(layer)));
            }
        }
        if let Some(c) = self.lightning_read().filter(|_| self.show_glm) {
            said.push(format!("GLM lightning {}", self.window_words(&c)));
        }
        (!said.is_empty()).then(|| said.join(" \u{b7} "))
    }

    /// "7:02:00 PM to 7:12:20 PM CDT".
    pub(super) fn window_words(&self, c: &Covered) -> String {
        let tz = self.active_tz();
        let from = crate::timefmt::fmt_clock(c.from, tz, true);
        let to = crate::timefmt::fmt_clock(c.to, tz, true);
        format!("{from} to {to}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2024, 5, 7, h, m, 0).unwrap()
    }

    #[test]
    fn the_band_follows_the_sun_unless_the_reader_says_otherwise() {
        // Moore, Oklahoma, sunset 8:17 pm CDT.
        let sun = |at| sun_up(-97.49, 35.34, at);
        assert!((sun(t(1, 17)) + 0.8).abs() < 1.0, "{}", sun(t(1, 17)));
        assert_eq!(band_for(Imagery::Auto, sun(t(0, 5))), FL::GoesVisible);
        assert_eq!(band_for(Imagery::Auto, sun(t(0, 45))), FL::GoesIr);
        assert_eq!(band_for(Imagery::Auto, sun(t(6, 0))), FL::GoesIr);
        assert_eq!(band_for(Imagery::Visible, -30.0), FL::GoesVisible);
        assert_eq!(band_for(Imagery::Infrared, 60.0), FL::GoesIr);
    }

    #[test]
    fn the_clock_steps_by_a_sources_own_scans() {
        let ticks = [t(0, 1), t(0, 6), t(0, 16)];
        assert_eq!(
            next_tick(&ticks, Some(t(0, 3)), true, false),
            Some(ticks[1])
        );
        assert_eq!(
            next_tick(&ticks, Some(ticks[1]), true, false),
            Some(ticks[2])
        );
        assert_eq!(
            next_tick(&ticks, Some(ticks[1]), false, false),
            Some(ticks[0])
        );
        assert_eq!(next_tick(&ticks, Some(ticks[2]), true, false), None);
        assert_eq!(
            next_tick(&ticks, Some(ticks[2]), true, true),
            Some(ticks[0])
        );
        assert_eq!(
            next_tick(&ticks, None, false, false),
            Some(ticks[1]),
            "back from live"
        );
        assert_eq!(next_tick(&[], None, true, true), None);
    }

    #[test]
    fn the_strip_holds_still_while_the_clock_is_on_it() {
        let now = t(12, 0);
        let first = span_at(None, Some(t(0, 10)), now);
        assert_eq!(first, (t(0, 10) - chrono::Duration::minutes(40), t(0, 30)));
        assert_eq!(span_at(Some(first), Some(t(0, 30)), now), first);
        assert_ne!(span_at(Some(first), Some(t(0, 31)), now), first);
        assert_eq!(span_at(Some(first), None, now), (t(11, 0), now));
    }

    #[test]
    fn times_are_said_against_the_clock() {
        let c = Some(t(0, 10));
        assert_eq!(against(t(0, 10), c), "at the clock");
        assert_eq!(against(t(0, 7), c), "3 min before");
        let late = t(0, 11) + chrono::Duration::seconds(5);
        assert_eq!(against(late, c), "1 min 05 s after");
        assert_eq!(how_long(chrono::Duration::minutes(125)), "2 h 05 min");
    }

    #[test]
    fn a_saved_view_reads_back_and_one_from_a_newer_app_keeps_what_is_known() {
        let saved = SavedView {
            prefs: ObservePrefs {
                layout: Layout::Divider,
                imagery: Imagery::Infrared,
                ..Default::default()
            },
            opacity: 0.6,
            match_min: 5,
            west: true,
            sector: Sector::Meso1,
        };
        let mut v = serde_json::to_value(&saved).unwrap();
        assert_eq!(
            serde_json::from_value::<SavedView>(v.clone()).unwrap(),
            saved
        );
        v["something-new"] = serde_json::json!(1);
        assert_eq!(serde_json::from_value::<SavedView>(v).unwrap(), saved);
    }
}

//! A snapshot opened again as it was. Every layer is asked for at the run, hour or scan it was
//! saved with, whatever the pane's own settings or another layer of it say. One that is not there,
//! or comes back as another, stays off the map until it is asked for by hand. What its source does
//! not keep is drawn from the copy in the snapshot, or not at all. The table is `exact_replay_ui`.

use super::observe::Sat;
use super::*;
use crate::app::RunCompare;
use crate::evidence::{self, Bounds, Evidence};
use crate::library::{self, Back, CaseRef, Fact, Snapshot, Sort};
use crate::model_pane::ModelControls;
use crate::render::FieldLayer as FL;
use std::collections::HashMap;
use OverlayToggle as T;

/// Radar, by the name its record goes by.
pub(super) const RADAR: &str = "radar";
pub(super) const LIGHTNING: &str = "lightning";
pub(super) const WARNINGS: &str = "warnings";
const STATIONS: &str = "stations";
const REPORTS: &str = "reports";
const WIND: &str = "wind";
/// How many runs either side of a missing one are tried for another of the same hour.
const OTHER_RUNS: i64 = 4;

/// What has been said to do with one layer of the snapshot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Choice {
    /// As it was saved, or not at all.
    #[default]
    Exact,
    /// The nearest there is.
    Nearest,
    Off,
}

/// What a layer is asked for as.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pin {
    Model(ModelRequest),
    /// The time of a satellite scan or an analysis.
    At(DateTime<Utc>),
}

/// The screen a snapshot was opened over, besides what a workspace says of it.
struct Over {
    strokes: Vec<Stroke2d>,
    clocks: Vec<Option<DateTime<Utc>>>,
    /// The storm that came with the snapshot, and the one that was picked before.
    storm: Option<u64>,
    selected: Option<u64>,
    storms_open: bool,
}

/// A snapshot that is open.
pub(crate) struct Returned {
    pub id: String,
    pub name: String,
    pub time: i64,
    /// When the warnings it has a copy of were in effect.
    pub(super) warned: Option<i64>,
    /// The time each pane was on.
    scans: Vec<Option<i64>>,
    saved: Vec<Fact>,
    pub choices: Vec<Choice>,
    since: f64,
    checked: f64,
    /// Said beside the layers: a case that is not here.
    pub also: Option<String>,
    pub back: Vec<(Fact, Back)>,
    /// What is not the same about one that is back.
    pub notes: Vec<Vec<String>>,
    pub done: bool,
    /// The scan each pane came to rest on, to tell when it is taken elsewhere.
    landed: Vec<Option<DateTime<Utc>>>,
    /// The sweep of it each pane was turned to, of how many: a file can have several of one tilt,
    /// minutes apart, and they come as it is read.
    swept: Vec<Option<(usize, Option<usize>)>>,
    /// The clock was moved off the snapshot: its layers follow the clock again.
    pub moved: bool,
    /// The note over the map was closed.
    pub quiet: bool,
    pins: HashMap<(usize, FL), Pin>,
    models: Vec<ModelControls>,
    compared: Vec<Option<RunCompare>>,
    /// Other runs being tried for a layer whose own is gone.
    tries: HashMap<usize, Vec<ModelRequest>>,
    kept: Evidence,
    over: Over,
}

/// How long a snapshot is given to load before what is missing counts as missing.
const LAND_S: f64 = 40.0;

/// Drawn over the map, and what it is.
struct Overlay {
    toggle: T,
    key: &'static str,
    what: &'static str,
    source: &'static str,
    feed: FeedSource,
}

const fn overlay(
    toggle: T,
    key: &'static str,
    what: &'static str,
    source: &'static str,
    feed: FeedSource,
) -> Overlay {
    Overlay {
        toggle,
        key,
        what,
        source,
        feed,
    }
}

/// Those there is only today's of, and that are not copied either.
const TODAY_ONLY: [Overlay; 12] = {
    use FeedSource as F;
    [
        overlay(
            T::Spotters,
            "spotters",
            "Spotter positions",
            "Spotter Network",
            F::SpotterNetwork,
        ),
        overlay(T::Webcams, "webcams", "Weather cameras", "FAA", F::Webcams),
        overlay(
            T::Aqi,
            "air-quality",
            "Air quality",
            "AirNow",
            F::AirQuality,
        ),
        overlay(
            T::Stations,
            "live-stations",
            "Live stations",
            "station networks",
            F::LiveStations,
        ),
        overlay(
            T::Dat,
            "surveys",
            "Damage surveys",
            "National Weather Service",
            F::DamageSurveys,
        ),
        overlay(
            T::Gauges,
            "gauges",
            "River gauges",
            "National Weather Service",
            F::RiverGauges,
        ),
        overlay(T::Mping, "mping", "Crowd reports", "mPING", F::MpingReports),
        overlay(
            T::Pireps,
            "pireps",
            "Pilot reports",
            "Aviation Weather Center",
            F::PilotReports,
        ),
        overlay(
            T::Recon,
            "recon",
            "Hurricane aircraft",
            "National Hurricane Center",
            F::HurricaneReconnaissance,
        ),
        overlay(
            T::Fronts,
            "fronts",
            "Fronts",
            "Weather Prediction Center",
            F::SurfaceAnalysis,
        ),
        overlay(
            T::Tropical,
            "tropical",
            "Tropical cyclones",
            "National Hurricane Center",
            F::TropicalCyclones,
        ),
        overlay(
            T::Strikes,
            "strikes",
            "Ground strikes",
            "your own broker",
            F::LiveStations,
        ),
    ]
};

/// Worked out from the scan: with no scan to show there are none of them either.
const FROM_THE_SCAN: [T; 11] = [
    T::Cells,
    T::Tracks,
    T::ArrivalCones,
    T::Nowcast,
    T::Trail,
    T::TornadoId,
    T::Tbss,
    T::ZdrColumns,
    T::LocalTracks,
    T::ScanAge,
    T::RadarWind,
];

/// Outlines on the map, from one source.
struct Shapes<'a> {
    key: String,
    what: String,
    source: &'static str,
    sort: Sort,
    feed: FeedSource,
    list: &'a [GeoFeature],
}

/// What is off the map while a past moment is drawn.
#[derive(Default)]
pub(crate) struct Held {
    toggles: Vec<T>,
    radar: Vec<usize>,
    fields: Vec<(usize, FL)>,
    stations: Option<Vec<wxdata::metar::SurfaceOb>>,
    contours: std::collections::BTreeSet<contours::ContourKind>,
}

fn at(t: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(t, 0)
}

/// `controls`, set to ask for `layer` from `run`, `lead` minutes ahead.
fn asking(controls: &ModelControls, run: DateTime<Utc>, lead: i64) -> ModelControls {
    let hours = lead / 60;
    ModelControls {
        model_run: Some(run),
        hrrr_fcst_hour: hours.clamp(0, 255) as u8,
        global_fcst_hour: hours.clamp(0, 999) as u16,
        hrrr_fcst_min: lead.clamp(0, 9999) as u16,
        ..controls.clone()
    }
}

/// The request that brings back what `f` names.
fn request_of(f: &Fact, layer: FL, pane: &ModelControls) -> Option<ModelRequest> {
    let time = at(f.time?)?;
    if model_context::rtma_field(layer).is_some() {
        return Some(ModelRequest::Analysis(layer, Some(time)));
    }
    let run = at(f.run?)?;
    let saved = f.pin.as_ref();
    let saved = saved.and_then(|p| serde_json::from_value::<ModelControls>(p.clone()).ok());
    let controls = asking(
        saved.as_ref().unwrap_or(pane),
        run,
        f.lead.unwrap_or((time - run).num_minutes()),
    );
    let r = model_context::request_for(&controls, layer, None, Utc::now())?;
    // One saved before this is known by its words alone.
    (saved.is_some() || r.product_name() == f.what).then_some(r)
}

/// Hours between two runs of what `r` is from.
fn cycle(r: ModelRequest) -> i64 {
    use super::model_field::InventorySource as I;
    match r {
        ModelRequest::Reflectivity(m, ..) | ModelRequest::Environment(_, m, ..) => {
            i64::from(m.cycle_hours())
        }
        ModelRequest::Discovered(p, ..) => match p.model {
            I::Regional(m) => i64::from(m.cycle_hours()),
            I::Gfs | I::Ecmwf => 6,
        },
        ModelRequest::Global(..) => 6,
        _ => 1,
    }
}

/// The runs either side of the one `f` names that also reach its hour, the nearest first and of
/// two as near the older, which has surely come out.
fn other_runs(f: &Fact, layer: FL, pane: &ModelControls) -> Vec<ModelRequest> {
    let Some(r) = request_of(f, layer, pane) else {
        return Vec::new();
    };
    let Some(time) = f.time.and_then(at) else {
        return Vec::new();
    };
    let step = chrono::Duration::hours(cycle(r));
    let sides = (1..=OTHER_RUNS as i32).flat_map(|k| [-k, k]);
    if let ModelRequest::Analysis(..) = r {
        return sides
            .map(|k| ModelRequest::Analysis(layer, Some(time + step * k)))
            .collect();
    }
    let Some(run) = f.run.and_then(at) else {
        return Vec::new();
    };
    sides
        .map(|k| run + step * k)
        .filter(|run| *run <= time)
        .filter_map(|run| {
            let f = Fact {
                run: Some(run.timestamp()),
                lead: Some((time - run).num_minutes()),
                ..f.clone()
            };
            request_of(&f, layer, pane)
        })
        .collect()
}

/// The layer a record is of. One saved before layers were named is known by what it is called.
fn layer_of(f: &Fact, on: &[FL], models: &ModelControls) -> Option<FL> {
    if !f.layer.is_empty() {
        return FL::from_slug(&f.layer);
    }
    on.iter().copied().find(|l| match f.run {
        Some(_) => request_of(f, *l, models).is_some(),
        None => super::view_library::plain_name(*l) == f.what,
    })
}

/// The records of `s`, and one for each overlay an older build turned on without saying of when.
pub(crate) fn records(s: &Snapshot, ws: &crate::workspace::Workspace) -> Vec<Fact> {
    let mut facts = s.facts.clone();
    if s.version >= library::VERSION {
        return facts;
    }
    for f in &mut facts {
        if f.layer.is_empty() {
            match f.sort {
                Sort::Official => f.layer = WARNINGS.into(),
                Sort::Observed if f.what == "Lightning flashes" => f.layer = LIGHTNING.into(),
                Sort::Observed | Sort::Derived if f.site.is_some() => f.layer = RADAR.into(),
                _ => {}
            }
        }
    }
    let shapes = [
        (T::Metar, STATIONS, "Station reports", Sort::Observed),
        (T::StormReports, REPORTS, "Storm reports", Sort::Observed),
        (
            T::Mds,
            "discussions",
            "Mesoscale discussions",
            Sort::Official,
        ),
        (T::Watches, "watches", "Watches", Sort::Official),
        (T::Outages, "outages", "Power outages", Sort::Observed),
        (T::ProbSevere, "probsevere", "ProbSevere", Sort::Derived),
        (
            T::Aviation,
            "aviation",
            "Aviation advisories",
            Sort::Official,
        ),
        (T::Tfr, "tfr", "Flight restrictions", Sort::Official),
        (T::Fires, "fires", "Wildfires", Sort::Observed),
        (T::Wind, WIND, "Wind animation", Sort::Forecast),
    ];
    let today = TODAY_ONLY
        .iter()
        .map(|o| (o.toggle, o.key, o.what, Sort::Observed));
    for (toggle, key, what, sort) in shapes.into_iter().chain(today) {
        let slug = toggle.slug();
        let on = ws.overlays_on.contains(&slug);
        if !on || facts.iter().any(|f| f.layer == key) {
            continue;
        }
        facts.push(Fact {
            pane: ws.active,
            what: what.into(),
            source: "source not recorded".into(),
            sort,
            layer: key.into(),
            gap: Some("Its time was not recorded by the version that saved this.".into()),
            ..Default::default()
        });
    }
    facts
}

impl Returned {
    pub(super) fn clock(&self, pane: usize) -> Option<DateTime<Utc>> {
        at(self.scans.get(pane).copied().flatten().unwrap_or(self.time))
    }

    fn find(&self, pane: usize, key: &str) -> Option<usize> {
        let of = |f: &Fact| f.pane == pane && f.layer == key;
        self.saved.iter().position(of)
    }

    /// Whether a layer that is of `time` and `run` stays off the map.
    fn holds(&self, i: usize, time: Option<i64>, run: Option<i64>) -> bool {
        let f = &self.saved[i];
        match self.choices[i] {
            Choice::Off => true,
            Choice::Nearest => false,
            Choice::Exact => {
                let near = |t: i64| f.time.is_some_and(|s| (s - t).abs() <= f.slack());
                f.gap.is_some() || f.run != run || !time.is_some_and(near)
            }
        }
    }

    /// Copies kept in the snapshot and wanted on the map.
    fn copies(&self, key: &str) -> bool {
        let of = |i: usize| self.choices[i] != Choice::Off && self.saved[i].gap.is_none();
        self.saved
            .iter()
            .position(|f| f.layer == key)
            .is_some_and(of)
    }

    pub(super) fn layer(&self, i: usize) -> Option<FL> {
        FL::from_slug(&self.saved[i].layer)
    }
}

impl HookEchoApp {
    /// The snapshot on screen, while the clock is still on it.
    pub(super) fn exact(&self) -> Option<&Returned> {
        self.library.returned.as_ref().filter(|r| !r.moved)
    }

    /// Only what belongs to a past moment may be drawn: a snapshot is open, or the picture of one
    /// is being taken over the archive.
    pub(crate) fn only_past(&self) -> bool {
        self.exact().is_some()
            || (self.library.shooting() && self.model_target_time(self.active).is_some())
    }

    /// The run and hour a layer of the open snapshot is held to.
    pub(super) fn pinned_model(&self, idx: usize, layer: FL) -> Option<ModelRequest> {
        match self.exact()?.pins.get(&(idx, layer))? {
            Pin::Model(r) => Some(*r),
            Pin::At(_) => None,
        }
    }

    /// The scan or analysis a layer of the open snapshot is held to.
    pub(super) fn pinned_time(&self, idx: usize, layer: FL) -> Option<DateTime<Utc>> {
        match self.exact()?.pins.get(&(idx, layer))? {
            Pin::At(t) => Some(*t),
            Pin::Model(_) => None,
        }
    }

    /// What pane `idx` has of a field: its own time and run.
    pub(super) fn field_now(&self, idx: usize, layer: FL) -> (Option<i64>, Option<i64>) {
        if goes_context::is_goes(layer) {
            let time = match self.sat_shown(idx, layer) {
                Sat::Shown(t) => Some(t.timestamp()),
                _ => None,
            };
            return (time, None);
        }
        let request = self.selected_model_request_for(idx, layer);
        let state = match request {
            Some(r) => self.model_fields.get(&r).map(|slot| &slot.state),
            None => self.field_state_for(idx, layer),
        };
        let ready = request.is_none() || self.model_field_ready_for(idx, layer);
        let Some(stamp) = state.and_then(|s| s.stamp.as_ref()).filter(|_| ready) else {
            return (None, None);
        };
        let run = request.and_then(|r| stamp.run_time.or(r.run()));
        (
            Some(stamp.valid_time.timestamp()),
            run.map(|t| t.timestamp()),
        )
    }

    /// The outlines on the map beside the warnings, each from its source.
    fn shapes_on(&self) -> Vec<Shapes<'_>> {
        use FeedSource as F;
        let mut out = Vec::new();
        let mut add = |on: bool, key: &str, what: String, source, sort, feed, list| {
            if on {
                out.push(Shapes {
                    key: key.into(),
                    what,
                    source,
                    sort,
                    feed,
                    list,
                });
            }
        };
        let f = &self.filters;
        let (spc, wpc) = ("Storm Prediction Center", "Weather Prediction Center");
        let day = f.outlook_day;
        if (1..=8).contains(&day) {
            let list = self.outlook_features[usize::from(day) - 1].as_slice();
            let what = format!("Convective outlook, day {day}");
            add(
                true,
                "outlook",
                what,
                spc,
                Sort::Official,
                F::SpcOutlook,
                list,
            );
        }
        let mds = alerts_watch::archived_or_live(
            self.arch_md_shown,
            |b| self.arch_mds.peek(&b).map(Vec::as_slice),
            &self.md_features,
        );
        let what = "Mesoscale discussions".to_string();
        let feed = F::MesoscaleDiscussions;
        add(
            f.show_mds,
            "discussions",
            what,
            spc,
            Sort::Official,
            feed,
            mds,
        );
        let of = [
            (
                f.show_watches,
                "watches",
                "Watches".to_string(),
                spc,
                Sort::Official,
                F::WatchBoxes,
                &self.watch_features,
            ),
            (
                (1..=3).contains(&f.wssi_day),
                "winter",
                format!("Winter storm severity, day {}", f.wssi_day),
                wpc,
                Sort::Official,
                F::WinterStormSeverity,
                &self.wssi_features,
            ),
            (
                (1..=3).contains(&f.ero_day),
                "rain-outlook",
                format!("Excessive rain outlook, day {}", f.ero_day),
                wpc,
                Sort::Official,
                F::ExcessiveRainfallOutlook,
                &self.ero_features,
            ),
            (
                (1..=2).contains(&f.fire_day),
                "fire-outlook",
                format!("Fire weather outlook, day {}", f.fire_day),
                spc,
                Sort::Official,
                F::FireWeatherOutlook,
                &self.fire_features,
            ),
            (
                self.show_outages,
                "outages",
                "Power outages".into(),
                "ODIN",
                Sort::Observed,
                F::PowerOutages,
                &self.outage_features,
            ),
            (
                self.show_probsevere,
                "probsevere",
                "ProbSevere".into(),
                "NOAA/CIMSS",
                Sort::Derived,
                F::ProbSevere,
                &self.probsevere,
            ),
            (
                self.show_aviation,
                "aviation",
                "Aviation advisories".into(),
                "Aviation Weather Center",
                Sort::Official,
                F::AviationAdvisories,
                &self.aviation_features,
            ),
            (
                self.show_fires,
                "fires",
                "Wildfires".into(),
                "WFIGS",
                Sort::Observed,
                F::Wildfires,
                &self.fire_perims,
            ),
        ];
        for (on, key, what, source, sort, feed, list) in of {
            add(on, key, what, source, sort, feed, list.as_slice());
        }
        out
    }

    /// What may be drawn of outlines over a past moment (`rebuild_overlays`).
    pub(super) fn past_shapes(&self) -> Vec<GeoFeature> {
        let Some(r) = self.exact() else {
            let on = self.shapes_on().into_iter();
            let mds = on.filter(|s| s.key == "discussions" && self.arch_md_shown.is_some());
            return mds.flat_map(|s| s.list.to_vec()).collect();
        };
        let mine = r.kept.shapes.iter();
        mine.filter(|(key, _)| key != WARNINGS && r.copies(key))
            .flat_map(|(_, list)| list.iter().cloned())
            .collect()
    }

    /// The warnings the open snapshot has a copy of.
    pub(crate) fn kept_warnings(&self) -> Option<&[GeoFeature]> {
        let r = self.exact()?;
        match r.copies(WARNINGS) {
            true => r.kept.shapes(WARNINGS),
            // Turned off, or none known: none drawn.
            false => r.saved.iter().any(|f| f.layer == WARNINGS).then_some(&[]),
        }
    }

    pub(crate) fn kept_reports(&self) -> Option<&[wxdata::spc::StormReport]> {
        let r = self.exact()?;
        Some(match r.copies(REPORTS) {
            true => r.kept.reports.as_slice(),
            false => &[],
        })
    }

    fn panes_bounds(&self) -> Vec<Bounds> {
        let rects = placed_pane_rects(self.chrome_rect, self.views.len(), self.pane_layout);
        let whole = self.chrome_rect.size();
        let of = |(i, v): (usize, &MapView)| {
            let size = rects.get(i).map_or(whole, |r| r.size());
            v.camera.bounds((size.x, size.y))
        };
        self.views.iter().enumerate().map(of).collect()
    }

    fn fetched(&self, feed: FeedSource) -> Option<i64> {
        let ago = self
            .acquisition
            .health(&RequestLane::Feed(feed))
            .last_success?;
        Some(Utc::now().timestamp() - ago.as_secs() as i64)
    }

    /// A record for everything over the map that is no grid: stations, reports, outlines and what
    /// there is only today's of. Warnings and lightning have theirs beside the fields.
    pub(super) fn overlay_facts(&self, out: &mut Vec<Fact>) {
        // Files of the user's own: of no time, and drawn as they are now.
        let [below, above] = self.gis_overlay_parts();
        let mine = below.len() + above.len();
        if mine > 0 {
            out.push(Fact {
                pane: self.active,
                what: "Shapes from your own files".into(),
                source: "kept on this device, not copied".into(),
                layer: "own-shapes".into(),
                units: library::COUNTS.into(),
                got: Some(Utc::now().timestamp()),
                ..Default::default()
            });
        }
        if let Some(r) = self.exact() {
            // Drawn from the copy, so it is what was saved.
            for f in r
                .saved
                .iter()
                .filter(|f| f.kept.is_some() && f.gap.is_none())
            {
                let here = match f.layer.as_str() {
                    STATIONS => !r.kept.stations.is_empty() || f.kept == Some(0),
                    REPORTS => !r.kept.reports.is_empty() || f.kept == Some(0),
                    WARNINGS => continue,
                    key => r.kept.shapes(key).is_some(),
                };
                if here {
                    out.push(f.clone());
                }
            }
            return;
        }
        let pane = self.active;
        let past = self.model_target_time(pane).is_some();
        let views = self.panes_bounds();
        const TODAY: &str = "Left off: its source has only the current one.";
        let plain = |layer: &str, what: &str, source: &str, sort| Fact {
            pane,
            what: what.into(),
            source: source.into(),
            sort,
            layer: layer.into(),
            ..Default::default()
        };
        if self.show_metar {
            let mut f = plain(
                STATIONS,
                "Station reports",
                "Aviation Weather Center",
                Sort::Observed,
            );
            let mine = self.metars.iter();
            let mine = mine.filter(|o| evidence::seen(&views, o.lon, o.lat));
            let times: Vec<i64> = mine.clone().filter_map(|o| o.obs_time).collect();
            if past {
                f.gap = Some(TODAY.into());
            } else {
                f.time = times.iter().min().copied();
                f.to = times.iter().max().copied();
                f.got = self.metars_received.map(|t| t.timestamp());
                f.kept = Some(mine.count());
                f.units = self.settings.temp_unit.label().into();
            }
            out.push(f);
        }
        if self.show_storm_reports {
            let mut f = plain(
                REPORTS,
                "Storm reports",
                "National Weather Service",
                Sort::Observed,
            );
            let list = self.active_storm_reports().iter();
            f.kept = Some(
                list.filter(|r| evidence::seen(&views, r.lon, r.lat))
                    .count(),
            );
            match past {
                true if self.arch_lsr_shown.is_none() => f.gap = Some("Not loaded.".into()),
                true => f.time = self.shown_time(pane),
                false => f.got = self.fetched(FeedSource::StormReports),
            }
            out.push(f);
        }
        for s in self.shapes_on() {
            let mut f = plain(&s.key, &s.what, s.source, s.sort);
            f.units = library::COUNTS.into();
            let archived = s.key == "discussions" && self.arch_md_shown.is_some();
            if past && !archived {
                f.gap = Some(TODAY.into());
            } else {
                let mine = evidence::shapes_in(s.list, &views);
                f.kept = Some(mine.len());
                f.legend = kinds(&mine);
                match past {
                    true => f.time = self.shown_time(pane),
                    false => f.got = self.fetched(s.feed),
                }
            }
            out.push(f);
        }
        for o in &TODAY_ONLY {
            let on = match o.toggle {
                T::Spotters => self.show_spotters,
                T::Webcams => self.show_webcams,
                T::Aqi => self.show_aqi,
                T::Stations => self.show_stations,
                T::Dat => self.show_dat,
                T::Gauges => self.show_gauges,
                T::Mping => self.show_mping,
                T::Pireps => self.show_pireps,
                T::Recon => self.show_recon,
                T::Fronts => self.show_fronts,
                T::Tropical => self.show_tropical && self.tropical.is_some(),
                T::Strikes => self.show_strikes,
                _ => false,
            };
            if on {
                let mut f = plain(o.key, o.what, o.source, Sort::Observed);
                match past {
                    true => f.gap = Some(TODAY.into()),
                    false if o.toggle == T::Strikes => {
                        f.time = self.strikes.back().map(|s| s.2.timestamp());
                    }
                    false => f.got = self.fetched(o.feed),
                }
                out.push(f);
            }
        }
        for k in &self.active_contours {
            let mut f = plain(
                &format!("contours-{k:?}").to_lowercase(),
                &format!("{} contours", k.display_label(self.settings.temp_unit)),
                "HRRR",
                Sort::Forecast,
            );
            match past {
                true => f.gap = Some(TODAY.into()),
                false => {
                    let c = self.contours.get(k);
                    f.time = c.and_then(|c| c.valid).map(|t| t.timestamp());
                    f.units = k.unit(self.settings.temp_unit).unwrap_or("").into();
                }
            }
            out.push(f);
        }
        if self.show_wind {
            let mut f = plain(WIND, "Wind animation", "HRRR", Sort::Forecast);
            match self.wind.as_ref().filter(|_| !past) {
                Some(w) => {
                    f.run = Some(w.run.timestamp());
                    f.lead = Some(i64::from(w.fcst_hour) * 60);
                    f.time = f.run.zip(f.lead).map(|(r, l)| r + l * 60);
                    f.level = Some(format!("{:?}", w.level));
                }
                None if past => f.gap = Some(TODAY.into()),
                None => f.gap = Some("Not loaded.".into()),
            }
            out.push(f);
        }
        let mine = self
            .settings
            .placefiles
            .iter()
            .filter(|c| c.enabled)
            .count();
        if mine > 0 {
            let what = match mine {
                1 => "One placefile of yours".to_string(),
                n => format!("{n} placefiles of yours"),
            };
            let mut f = plain("placefiles", &what, "not copied", Sort::Observed);
            f.gap = past.then(|| TODAY.into());
            f.got = (!past).then(|| Utc::now().timestamp());
            out.push(f);
        }
    }

    /// Copy what the sources of the snapshot being saved will not give again.
    pub(super) fn copy_evidence(&self, facts: &[Fact]) -> Evidence {
        let views = self.panes_bounds();
        let wanted = |key: &str| {
            let mut of = facts.iter();
            of.any(|f| f.layer == key && f.kept.is_some() && f.gap.is_none())
        };
        let mut e = Evidence::default();
        if wanted(WARNINGS) {
            let list = self.warnings_beside_markers().0.unwrap_or_default();
            e.shapes
                .push((WARNINGS.into(), evidence::shapes_in(list, &views)));
        }
        for s in self.shapes_on().into_iter().filter(|s| wanted(&s.key)) {
            e.shapes.push((s.key, evidence::shapes_in(s.list, &views)));
        }
        if wanted(STATIONS) {
            let mine = self.metars.iter();
            let mine = mine.filter(|o| evidence::seen(&views, o.lon, o.lat));
            e.stations = mine.cloned().collect();
        }
        if wanted(REPORTS) {
            let mine = self.active_storm_reports().iter();
            let mine = mine.filter(|r| evidence::seen(&views, r.lon, r.lat));
            e.reports = mine.cloned().collect();
        }
        e
    }

    /// Take off the map what is not of the moment shown, for as long as it is drawn.
    pub(crate) fn stand_in(&mut self) -> Held {
        let mut held = Held::default();
        if !self.only_past() {
            return held;
        }
        let mut off: Vec<T> = TODAY_ONLY.iter().map(|o| o.toggle).collect();
        off.extend([T::Wind, T::Metar]);
        held.contours = std::mem::take(&mut self.active_contours);
        if let Some(r) = self.exact() {
            if r.copies(STATIONS) {
                held.stations = Some(r.kept.stations.clone());
            }
            let light = r.saved.iter().position(|f| f.layer == LIGHTNING);
            let read = self.lightning_read().map(|c| c.to.timestamp());
            let lightning = light.is_none_or(|i| match r.choices[i] {
                Choice::Off => true,
                Choice::Nearest => false,
                Choice::Exact => {
                    let s = &r.saved[i];
                    let near = |(a, b): (i64, i64)| (a - b).abs() <= 120;
                    s.gap.is_some() || !s.to.zip(read).is_some_and(near)
                }
            });
            if lightning {
                off.push(T::GlmLightning);
            }
            for (idx, v) in self.views.iter().enumerate() {
                let scan = v.displayed_radar_time().map(|t| t.timestamp());
                let radar = r.find(idx, RADAR);
                if radar.is_some_and(|i| r.holds(i, scan, None)) {
                    held.radar.push(idx);
                }
                for layer in &v.fields_on {
                    let Some(i) = r.find(idx, layer.slug()) else {
                        continue;
                    };
                    let (time, run) = self.field_now(idx, *layer);
                    if r.holds(i, time, run) {
                        held.fields.push((idx, *layer));
                    }
                }
            }
        }
        if held.radar.contains(&self.active) {
            off.extend(FROM_THE_SCAN);
        }
        for t in off {
            if std::mem::take(self.overlay_flag(t)) {
                held.toggles.push(t);
            }
        }
        held.radar
            .retain(|i| std::mem::take(&mut self.views[*i].show_radar));
        for (i, l) in &held.fields {
            self.views[*i].fields_on.remove(l);
        }
        if let Some(mine) = &mut held.stations {
            std::mem::swap(mine, &mut self.metars);
            *self.overlay_flag(T::Metar) = true;
        }
        held
    }

    pub(crate) fn stand_back(&mut self, mut held: Held) {
        if let Some(mine) = held.stations.take() {
            self.metars = mine;
            *self.overlay_flag(T::Metar) = false;
        }
        for t in held.toggles {
            *self.overlay_flag(t) = true;
        }
        for i in held.radar {
            self.views[i].show_radar = true;
        }
        for (i, l) in held.fields {
            self.views[i].fields_on.insert(l);
        }
        self.active_contours.extend(held.contours);
    }

    /// Open a snapshot of `ws` over the screen as it is. `exact` leaves off what is not as saved.
    pub(super) fn open_snapshot(
        &mut self,
        id: &str,
        mut ws: crate::workspace::Workspace,
        s: Snapshot,
        exact: bool,
        ctx: &egui::Context,
    ) {
        let selected = self.storm_inspector.selected;
        let mut over = Over {
            strokes: self.strokes.clone(),
            clocks: self.clocks(),
            storm: None,
            selected,
            storms_open: self.storm_inspector.open,
        };
        if self.settings.view_before.is_none() {
            let mut workspace = self.capture_workspace();
            if let Some(chrome) = self
                .library
                .chrome
                .clone()
                .filter(|_| self.library.was_open)
            {
                workspace.chrome = Some(chrome);
            }
            self.settings.view_before = Some(Box::new(crate::archive_events::Before {
                workspace,
                strict: self.vol3d.strict,
            }));
        }
        let saved = records(&s, &ws);
        let case = |c: &CaseRef| self.play_linked(c, s.time, ctx);
        let also = s.case.as_ref().and_then(case);
        // In a saved case each radar goes by the name of its files.
        let named: Vec<(String, String)> = self
            .views
            .iter()
            .filter_map(|v| v.site.clone())
            .map(|site| (self.archive_name(&site), site))
            .collect();
        let here = |site: &str| {
            let of = named.iter().find(|n| n.0 == site && self.replaying());
            of.map_or(site.to_string(), |n| n.1.clone())
        };
        for p in &mut ws.panes {
            p.site = p.site.as_deref().map(here);
        }
        let storm = s.storm.clone().map(|st| crate::library::StormRef {
            site: here(&st.site),
            ..st
        });
        self.apply_workspace(&ws, ctx);
        for (i, v) in self.views.iter_mut().enumerate() {
            let when = s.scans.get(i).copied().flatten().unwrap_or(s.time);
            let Some(t) = at(when) else { continue };
            v.timeline.playing = false;
            v.timeline.replay_span_min = 0;
            let site = v.site.clone().unwrap_or_default();
            if v.timeline.seek_to_valid_time(&site, t) {
                v.volume = None; // of another day or radar
                v.loading = false;
            }
        }
        let scan = s.scans.get(self.active).copied().flatten();
        self.select_linked_explicit(self.active, at(scan.unwrap_or(s.time)));
        let drawn = scenes::drawn_strokes(&s.strokes);
        crate::case::merge_by(&mut self.strokes, &drawn, |s| s.points.clone());
        let known = &mut self.settings.bookmarks;
        crate::case::merge_by(known, &s.bookmarks, |b| b.name.clone());
        if let Some(st) = storm {
            let list = &mut self.settings.watchlist;
            let same = |w: &&crate::storm_scans::Watch| {
                w.site == st.site && w.seeds.first() == Some(&st.seed)
            };
            let known = list.storms.iter().find(same).map(|w| w.id);
            let id = known.or_else(|| {
                over.storm = list.add(&st.site, st.seed, Some(st.name)).ok();
                over.storm
            });
            self.storm_inspector.selected = id.or(self.storm_inspector.selected);
            self.storm_inspector.revisit();
            self.open_storm_inspector();
        }
        self.filters.show_alerts |= saved.iter().any(|f| f.layer == WARNINGS);
        let mut pins = HashMap::new();
        let mut saved = saved;
        for f in &mut saved {
            let Some(v) = self.views.get(f.pane) else {
                continue;
            };
            let on: Vec<FL> = v.fields_on.iter().copied().collect();
            let Some(layer) = layer_of(f, &on, &v.models) else {
                continue;
            };
            f.layer = layer.slug().into();
            let pin = match f.time.and_then(at) {
                _ if model_context::MODEL_LAYERS.contains(&layer) => {
                    request_of(f, layer, &v.models).map(Pin::Model)
                }
                Some(t) => Some(Pin::At(t)),
                None => None,
            };
            if let Some(pin) = pin {
                pins.insert((f.pane, layer), pin);
            }
        }
        let first = match exact {
            true => Choice::Exact,
            false => Choice::Nearest,
        };
        self.library.returned = Some(Returned {
            id: id.into(),
            name: ws.name,
            time: s.time,
            scans: s.scans.clone(),
            warned: saved
                .iter()
                .find(|f| f.layer == WARNINGS)
                .and_then(|f| f.time),
            choices: vec![first; saved.len()],
            notes: vec![Vec::new(); saved.len()],
            saved,
            since: ctx.input(|i| i.time),
            checked: f64::MIN,
            also,
            back: Vec::new(),
            done: false,
            landed: vec![None; self.views.len()],
            swept: vec![None; self.views.len()],
            moved: false,
            quiet: false,
            pins,
            models: self.views.iter().map(|v| v.models.clone()).collect(),
            compared: self.views.iter().map(|v| v.run_compare).collect(),
            tries: HashMap::new(),
            kept: Evidence::get(id).unwrap_or_default(),
            over,
        });
        self.settings.save();
        self.rebuild_overlays();
        ctx.request_repaint();
    }

    fn clocks(&self) -> Vec<Option<DateTime<Utc>>> {
        let of = |v: &MapView| {
            let there = v.timeline.current().and_then(|id| id.date_time());
            there.filter(|_| !v.timeline.following)
        };
        self.views.iter().map(of).collect()
    }

    /// Back to the screen a snapshot was opened over, on its own clock.
    pub(crate) fn leave_snapshot(&mut self, ctx: &egui::Context) {
        let Some(r) = self.library.returned.take() else {
            return;
        };
        if self.replaying() || self.settings.archive.before.is_some() {
            self.end_replay(ctx);
        }
        self.strokes = r.over.strokes;
        if let Some(id) = r.over.storm {
            self.settings.watchlist.storms.retain(|w| w.id != id);
        }
        self.storm_inspector.selected = r.over.selected;
        self.storm_inspector.open = r.over.storms_open;
        self.storm_inspector.revisit();
        self.back_from_view(&r.over.clocks, ctx);
    }

    /// Put back the screen kept in the settings when a snapshot was opened.
    pub(super) fn back_from_view(&mut self, clocks: &[Option<DateTime<Utc>>], ctx: &egui::Context) {
        let Some(before) = self.settings.view_before.take() else {
            return;
        };
        self.apply_workspace(&before.workspace, ctx);
        self.vol3d.strict = before.strict;
        self.linked_analysis = pane_time::LinkedTimes::default();
        let today = Utc::now().date_naive();
        for (i, v) in self.views.iter_mut().enumerate() {
            match clocks.get(i).copied().flatten() {
                Some(t) => {
                    let site = v.site.clone().unwrap_or_default();
                    v.timeline.seek_to_valid_time(&site, t);
                }
                None => {
                    v.timeline.follow_day(today);
                }
            }
            v.timeline.reach = None;
            v.volume = None;
            v.loading = false;
            v.error = None;
            v.last_poll = None;
        }
        self.pane_shown.clear();
        self.rebuild_overlays();
        self.settings.save();
        ctx.request_repaint();
    }

    /// Say what to do with one layer; the others stay as they are.
    pub(super) fn choose(&mut self, i: usize, choice: Choice) {
        let Some(r) = self.library.returned.as_mut() else {
            return;
        };
        r.choices[i] = choice;
        r.done = false;
        r.checked = f64::MIN;
        r.since = f64::MAX; // from the next check
        let (f, layer) = (r.saved[i].clone(), r.layer(i));
        if let (Some(layer), Some(models)) = (layer, r.models.get(f.pane)) {
            let key = (f.pane, layer);
            let own = request_of(&f, layer, models).map(Pin::Model);
            let scan = f.time.and_then(at).map(Pin::At);
            if let Some(own) = own.or(scan.filter(|_| f.run.is_none())) {
                r.tries.remove(&i);
                r.pins.insert(key, own);
            }
        }
        self.rebuild_overlays();
    }

    /// Ask the source again for one that did not come.
    pub(super) fn try_again(&mut self, i: usize) {
        let Some(r) = self.library.returned.as_mut() else {
            return;
        };
        r.done = false;
        r.since = f64::MAX;
        let (f, layer) = (r.saved[i].clone(), r.layer(i));
        if f.layer == RADAR {
            let v = &mut self.views[f.pane];
            v.error = None;
            v.last_poll = None;
            v.loading = false;
            let site = v.site.clone().unwrap_or_default();
            if let Some(t) = f.time.and_then(at) {
                v.timeline.frames.clear();
                v.timeline.frames_key = None;
                v.timeline.seek_to_valid_time(&site, t);
                if let Some(r) = self.library.returned.as_mut() {
                    (r.landed[f.pane], r.swept[f.pane]) = (None, None);
                }
            }
            return;
        }
        let Some(layer) = layer else { return };
        if let Some(q) = self.selected_model_request_for(f.pane, layer) {
            if let Some(slot) = self.model_fields.get_mut(&q) {
                slot.state.last_fetch = None;
            }
        } else if let Some(q) = self.selected_mrms_context_for(f.pane, layer) {
            if let Some(slot) = self.mrms_fields.get_mut(&q) {
                slot.state.last_fetch = None;
            }
        } else if let Some(q) = self.selected_goes_request_for(f.pane, layer) {
            self.acquisition.reset(&RequestLane::Goes(q));
            self.goes_fields.remove(&layer);
        }
    }

    /// The first satellite layer of the open snapshot.
    pub(super) fn saved_imagery(&self) -> Option<(usize, FL)> {
        let of = |f: &Fact| Some((f.pane, FL::from_slug(&f.layer)?));
        let mut all = self.exact()?.saved.iter().filter_map(of);
        all.find(|(_, l)| goes_context::is_goes(*l))
    }

    /// The satellite scan nearest the one asked for, where that one is not to be had.
    fn nearest_scan(&self, idx: usize, layer: FL) -> Option<DateTime<Utc>> {
        match goes_context::is_goes(layer).then(|| self.sat_shown(idx, layer))? {
            Sat::None(near) => near,
            _ => None,
        }
    }

    /// Why the source has not given a layer, in its own words.
    pub(super) fn why_not(&self, f: &Fact) -> Option<String> {
        if f.kept.is_some() {
            return Some("The copy kept with this snapshot is not on this device.".into());
        }
        let error = if f.layer == RADAR {
            self.views.get(f.pane)?.error.clone()
        } else {
            let layer = FL::from_slug(&f.layer)?;
            if let Some(t) = self.nearest_scan(f.pane, layer) {
                let t = crate::briefing::stamp(t.timestamp(), self.active_tz(), false);
                return Some(format!("The nearest the satellite has is {t}."));
            }
            let lane = if let Some(q) = self.selected_model_request_for(f.pane, layer) {
                RequestLane::Model(q)
            } else if let Some(q) = self.selected_mrms_context_for(f.pane, layer) {
                RequestLane::Mrms(q)
            } else {
                RequestLane::Goes(self.selected_goes_request_for(f.pane, layer)?)
            };
            self.acquisition.health(&lane).error
        };
        error.map(|e| run_compare::brief(&e).to_string())
    }

    /// Once a pass while a snapshot is open.
    pub(super) fn check_returned(&mut self, now: f64, ctx: &egui::Context) {
        let Some(r) = self.library.returned.as_mut() else {
            return;
        };
        let mut moved = false;
        for (i, v) in self.views.iter_mut().enumerate() {
            let (landed, swept) = (&mut r.landed[i], &mut r.swept[i]);
            if v.timeline.following && landed.is_some() {
                return self.leave_snapshot(ctx); // every "Live" control is the way out
            }
            let here = v.timeline.current().and_then(|id| id.date_time());
            if v.timeline.following || v.timeline.seek_target.is_some() || here.is_none() {
                continue;
            }
            match landed {
                None => *landed = here,
                Some(t) => moved |= Some(*t) != here,
            }
            let name = v.timeline.current().map(|id| id.name().to_string());
            let read = v
                .volume
                .as_ref()
                .filter(|vol| Some(&vol.name) == name.as_ref());
            let Some(vol) = read else { continue };
            let visits = vol.visits(v.moment, v.tilt);
            match swept {
                Some((n, at)) if *n == visits.len() => moved |= *at != v.timeline.visit(),
                _ => {
                    let mut of = r.saved.iter();
                    let saved = of.find(|f| f.pane == i && f.layer == RADAR);
                    v.timeline.visits = visits.len();
                    if let Some(t) = saved.and_then(|f| f.time) {
                        let near = visits.iter().enumerate();
                        let near = near.min_by_key(|(_, v)| (v.1 - t * 1000).abs());
                        if let Some((n, _)) = near {
                            v.timeline.show_visit(n);
                        }
                    }
                    *swept = Some((visits.len(), v.timeline.visit()));
                }
            }
        }
        if moved && !r.moved {
            r.moved = true;
            r.quiet = false;
            self.rebuild_overlays();
            return;
        }
        if r.moved || r.done {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        if now - r.checked < 0.5 {
            return;
        }
        r.checked = now;
        r.since = r.since.min(now);
        // To name the nearest satellite scan where the one saved does not come.
        let away = |(f, b): &(Fact, Back)| {
            *b == Back::Missing && FL::from_slug(&f.layer).is_some_and(goes_context::is_goes)
        };
        if r.back.iter().any(away) && !self.observe.on {
            self.list_scans(ctx, now);
        }
        self.follow_hands();
        self.try_other_runs();
        let shown = self.view_facts();
        let Some(r) = self.library.returned.as_mut() else {
            return;
        };
        let back = library::compare(&r.saved, &shown);
        let settled = |(i, b): (usize, &Back)| {
            *b == Back::Same || r.saved[i].gap.is_some() || r.choices[i] == Choice::Off
        };
        r.done = back.iter().enumerate().all(settled) || now - r.since > LAND_S;
        r.back = r.saved.iter().cloned().zip(back).collect();
        if r.done {
            let same: Vec<bool> = r.back.iter().map(|b| b.1 == Back::Same).collect();
            let summed = self.summed(shown);
            let r = self.library.returned.as_mut().expect("still open");
            for (i, same) in same.into_iter().enumerate() {
                let s = &r.saved[i];
                let now = summed
                    .iter()
                    .find(|f| f.pane == s.pane && f.layer == s.layer);
                r.notes[i] = match now.filter(|_| same) {
                    Some(f) => library::differs(s, f),
                    None => Vec::new(),
                };
            }
        }
    }

    /// The same records with a sum over the values of each grid.
    pub(super) fn summed(&self, mut facts: Vec<Fact>) -> Vec<Fact> {
        for f in facts
            .iter_mut()
            .filter(|f| f.gap.is_none() && f.time.is_some())
        {
            let Some(layer) = FL::from_slug(&f.layer) else {
                continue;
            };
            let state = self.field_state_for(f.pane, layer);
            if let Some(g) = state.and_then(|s| s.grid.as_ref()) {
                f.sum = Some(library::sum_of(g.nx, g.ny, &g.values));
            }
        }
        facts
    }

    /// A pane whose model, run or hour was changed by hand is no longer held to the snapshot's.
    fn follow_hands(&mut self) {
        let Some(r) = self.library.returned.as_mut() else {
            return;
        };
        for (i, v) in self.views.iter().enumerate() {
            let Some(was) = r.models.get_mut(i) else {
                continue;
            };
            let key = |m: &ModelControls| {
                (
                    m.model_run,
                    m.lead_min(),
                    m.model_sel,
                    m.field.clone(),
                    (m.refl_model, m.env_model, m.global_model),
                )
            };
            let turned = std::mem::replace(&mut r.compared[i], v.run_compare) != v.run_compare;
            if key(was) == key(&v.models) && !turned {
                continue;
            }
            *was = v.models.clone();
            r.pins
                .retain(|(pane, _), p| *pane != i || matches!(p, Pin::At(_)));
            for (f, c) in r.saved.iter().zip(&mut r.choices) {
                if f.pane == i && f.run.is_some() {
                    *c = Choice::Nearest;
                }
            }
        }
    }

    /// Turn to the next other run where the one being tried is not there either.
    fn try_other_runs(&mut self) {
        let Some(r) = self.library.returned.as_ref() else {
            return;
        };
        let (mut next, mut scans) = (Vec::new(), Vec::new());
        for (i, f) in r.saved.iter().enumerate() {
            let Some(layer) = r.layer(i).filter(|_| r.choices[i] == Choice::Nearest) else {
                continue;
            };
            if let Some(t) = self.nearest_scan(f.pane, layer) {
                scans.push(((f.pane, layer), Pin::At(t)));
            }
            let Some(Pin::Model(q)) = r.pins.get(&(f.pane, layer)) else {
                continue;
            };
            let failed = self.acquisition.health(&RequestLane::Model(*q)).error;
            if failed.is_none() || self.model_field_ready_for(f.pane, layer) {
                continue;
            }
            let left = r.tries.get(&i).cloned();
            let left = left.unwrap_or_else(|| other_runs(f, layer, &r.models[f.pane]));
            next.push((i, (f.pane, layer), left));
        }
        let Some(r) = self.library.returned.as_mut() else {
            return;
        };
        r.pins.extend(scans);
        for (i, key, mut left) in next {
            if !left.is_empty() {
                r.pins.insert(key, Pin::Model(left.remove(0)));
            }
            r.tries.insert(i, left);
        }
    }

    /// Where a layer of a snapshot will come from.
    pub(super) fn where_from(&self, f: &Fact, s: &Snapshot) -> (bool, String) {
        if let Some(gap) = &f.gap {
            return (false, gap.clone());
        }
        if f.kept.is_some() {
            return (true, "Copied into this snapshot.".into());
        }
        if f.layer == "own-shapes" {
            return (
                true,
                "Your own files, as they are on this device now.".into(),
            );
        }
        if let Some(c) = s.case.as_ref().filter(|_| f.layer == RADAR) {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let near = |t: i64| f.time.is_some_and(|s| (s - t).abs() < 600);
                let site = f.site.as_deref().unwrap_or_default();
                let found = crate::offline_case::with(|l| {
                    let scans = l.case(&c.id)?.scans(site).0;
                    Some(scans.iter().any(|v| near(v.time.timestamp())))
                });
                match found.flatten() {
                    Some(true) => {
                        return (
                            true,
                            format!("In your saved case \u{201c}{}\u{201d}.", c.name),
                        )
                    }
                    Some(false) => {
                        return (false, "Your saved case does not have this scan.".into())
                    }
                    None => {}
                }
            }
            let _ = c;
        }
        let layer = FL::from_slug(&f.layer);
        if matches!(
            layer,
            Some(FL::Mosaic | FL::SnowBands | FL::GoesDustDiff | FL::GoesCoolingRate)
        ) {
            return (
                false,
                "Its source has only the current one: it will be left off.".into(),
            );
        }
        if layer.is_some() || f.layer == RADAR || f.layer == LIGHTNING || f.layer == WARNINGS {
            return (true, "From its source's archive, over the network.".into());
        }
        if f.layer.is_empty() {
            return (true, "Looked for by its name.".into());
        }
        (
            false,
            "Its source has only the current one: it will be left off.".into(),
        )
    }
}

/// How many of each there are, in the order they come.
pub(super) fn kinds(list: &[GeoFeature]) -> Vec<library::Key> {
    let mut kinds: Vec<(&str, [u8; 3], usize)> = Vec::new();
    for f in list {
        match kinds.iter_mut().find(|k| k.0 == f.title) {
            Some(k) => k.2 += 1,
            None => {
                let [r, g, b, _] = f.stroke;
                kinds.push((&f.title, [r, g, b], 1));
            }
        }
    }
    let key = |(title, rgb, n): (&str, [u8; 3], usize)| library::Key {
        rgb,
        says: format!("{title}: {n}"),
    };
    kinds.into_iter().map(key).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hrrr(run: i64, lead: i64) -> Fact {
        Fact {
            what: "Composite reflectivity".into(),
            source: "HRRR".into(),
            sort: Sort::Forecast,
            run: Some(run),
            time: Some(run + lead * 60),
            lead: Some(lead),
            layer: "hrrr".into(),
            ..Default::default()
        }
    }

    /// Each layer is asked for from its own run, whatever the pane has picked.
    #[test]
    fn a_layer_keeps_its_own_run() {
        let day = 1_715_029_200; // 21Z
        let pane = ModelControls {
            model_run: at(day + 3600),
            ..Default::default()
        };
        let r = request_of(&hrrr(day, 180), FL::Hrrr, &pane).unwrap();
        assert_eq!((r.run(), r.lead_min()), (at(day), Some(180)));
        let mut smoke = hrrr(day + 3600, 120);
        (smoke.layer, smoke.what) = ("smoke".into(), "Near-surface smoke".into());
        let r = request_of(&smoke, FL::Smoke, &pane).unwrap();
        assert_eq!((r.run(), r.lead_min()), (at(day + 3600), Some(120)));
        // Under another product's name it is not that layer.
        smoke.what = "Updraft helicity swath".into();
        assert!(request_of(&smoke, FL::Smoke, &pane).is_none());
    }

    #[test]
    fn other_runs_reach_the_same_hour_the_nearest_first() {
        let day = 1_715_029_200;
        let runs = other_runs(&hrrr(day, 180), FL::Hrrr, &ModelControls::default());
        let runs: Vec<_> = runs.iter().map(|r| (r.run(), r.lead_min())).collect();
        let hours = [-1, 1, -2, 2, -3, 3, -4].map(|h: i64| {
            let lead = u16::try_from(180 - h * 60).unwrap();
            (at(day + h * 3600), Some(lead))
        });
        assert_eq!(runs, hours);
    }

    /// One from before layers were named: what it had is found by its words, and what it drew
    /// without saying of when is said to be unknown.
    #[test]
    fn an_old_snapshot_says_what_it_does_not_know() {
        let old = r#"{"time":1715040429,"live":false,"scans":[1715040429],"facts":[
            {"pane":0,"what":"Reflectivity","source":"weather radar","site":"KTLX",
             "sort":"observed","time":1715040471,"units":"dBZ","legend":[]},
            {"pane":0,"what":"Active warnings","source":"National Weather Service",
             "sort":"official","time":1715040300,"units":"","legend":[]}]}"#;
        let s: Snapshot = serde_json::from_str(old).unwrap();
        assert_eq!(s.version, 0);
        let ws = crate::workspace::Workspace {
            overlays_on: vec![T::Metar.slug(), T::Spotters.slug()],
            ..crate::workspace::starters().remove(0)
        };
        let facts = records(&s, &ws);
        let of: Vec<_> = facts
            .iter()
            .map(|f| (f.layer.as_str(), f.gap.is_some()))
            .collect();
        let want = [
            (RADAR, false),
            (WARNINGS, false),
            (STATIONS, true),
            ("spotters", true),
        ];
        assert_eq!(of, want);
        let new = Snapshot {
            version: library::VERSION,
            ..s
        };
        assert_eq!(records(&new, &ws).len(), 2, "a new one says so itself");
    }
}

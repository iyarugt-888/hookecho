//! The forecast window's model forecast at the tapped point, from every model the app reads and
//! for any product they publish. Pick a product (a common one, or any field from a model's own
//! file inventory), tick the models, and each ticked model's run is read at its own leads over
//! the chosen span and graphed beside the others on one time axis.
//!
//! Nothing is read until it is asked for: first the next six hours, then further. What was read is
//! kept by point, model, run, product and lead (`cache`), so going further reads only the rest.
//! `runs` finds which runs are out and for which hours, `verify` how the forecasts held here did.
//! `section` draws the controls, the graph, the table and each model's own state; `history` how a
//! place's forecast changed from run to run.
//!
//! With low data on, the HRRR, RAP and GFS are read as the grid point nearest the place
//! ([`wxdata::point_cut`]), a few hundred bytes an hour. The others only come as whole fields, and
//! those are never read in its place without being asked for by name.
//!
//! Each model's line is one run: of the HRRR, RAP and GFS the newest with the hours asked for, by
//! the buckets' listings, or the one the user picked; of the others the newest with lead 12 posted. A product is matched in each model's own inventory (the same quantity, level and timing
//! kind), so a model without it says so instead of standing in another field. A lead a run has not
//! posted is a gap in its line. Regional models outside their grid are not asked.
//!
//! Values are in the field's vetted display unit (`wxdata::model_inventory::vetted`), wind as
//! speed in knots from both components, temperatures in the user's unit.

use super::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use wxdata::global::{GlobalField, GlobalModel};
use wxdata::hrrr::Model as Regional;
use wxdata::model_inventory::{Field, Level, Stat, TimingKind};
use wxdata::point_cut::{self, Cut};

mod cache;
mod history;
mod runs;
mod section;
mod verify;
use cache::{Cache, SetKey};

/// Leads fetched at once for one model.
const AT_ONCE: usize = 4;
/// The lead whose inventory picks a model's run and matches the product: one every model has,
/// and late enough that a total since the run began is told from a first bucket (the GEFS's
/// 0–6 h precipitation is both at lead 6, and only 6 h buckets after).
const REF_LEAD: u16 = 12;
/// How long a run counts as the newest before its model is asked again.
const CACHE_SECS: u64 = 900;
/// How far before now the graph starts.
pub(super) const BACK_H: i64 = 3;
/// At most this many models are read at once.
pub(crate) const MAX_MODELS: usize = 6;
/// Places forecasts are kept of longer.
const MAX_PLACES: usize = 24;
const MS_TO_KT: f32 = 1.943_844;

/// A model the point forecast can read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum PointModel {
    Regional(Regional),
    Global(GlobalModel),
}

/// Every model, in the order they are offered: convection-allowing regional models, the coarser
/// regional ones and the blend, then the global models.
pub(crate) const ALL: [PointModel; 16] = [
    PointModel::Regional(Regional::Hrrr),
    PointModel::Regional(Regional::Rap),
    PointModel::Regional(Regional::NamNest),
    PointModel::Regional(Regional::HireswArw),
    PointModel::Regional(Regional::HireswFv3),
    PointModel::Regional(Regional::Rrfs),
    PointModel::Regional(Regional::HrefMean),
    PointModel::Regional(Regional::HrefPmm),
    PointModel::Regional(Regional::HrefProb),
    PointModel::Regional(Regional::Nam),
    PointModel::Regional(Regional::Nbm),
    PointModel::Regional(Regional::HrrrPressure),
    PointModel::Global(GlobalModel::Gfs),
    PointModel::Global(GlobalModel::Ecmwf),
    PointModel::Global(GlobalModel::Gefs),
    PointModel::Global(GlobalModel::Gdps),
];

/// Ticked until the user picks their own.
const DEFAULT_MODELS: [PointModel; 4] = [
    PointModel::Regional(Regional::Hrrr),
    PointModel::Regional(Regional::Rap),
    PointModel::Global(GlobalModel::Gfs),
    PointModel::Global(GlobalModel::Ecmwf),
];

impl PointModel {
    pub(crate) fn label(self) -> &'static str {
        match self {
            PointModel::Regional(Regional::HrrrPressure) => "HRRR pressure levels",
            PointModel::Regional(m) => m.label(),
            PointModel::Global(GlobalModel::Gefs) => "GEFS mean",
            PointModel::Global(g) => g.label(),
        }
    }

    /// The id a saved choice carries.
    pub(crate) fn id(self) -> &'static str {
        match self {
            PointModel::Regional(m) => m.def().id,
            PointModel::Global(GlobalModel::Gfs) => "gfs",
            PointModel::Global(GlobalModel::Ecmwf) => "ecmwf",
            PointModel::Global(GlobalModel::Gefs) => "gefs-mean",
            PointModel::Global(GlobalModel::Gdps) => "gdps",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        ALL.into_iter().find(|m| m.id() == id)
    }

    /// Whether the model's grid covers the point.
    pub(crate) fn covers(self, lon: f64, lat: f64) -> bool {
        match self {
            PointModel::Regional(m) => m.def().domain.contains(lon, lat),
            PointModel::Global(_) => true,
        }
    }

    /// Whether its file inventory can be read (every model but the GDPS, whose files are one
    /// field each with no index).
    pub(crate) fn has_inventory(self) -> bool {
        self != PointModel::Global(GlobalModel::Gdps)
    }

    /// Why this build cannot read the model, if it cannot: the reasons the map's model pickers
    /// give (`model_browser::regional_unreadable_here`).
    pub(crate) fn unreadable_here(self) -> Option<&'static str> {
        match self {
            PointModel::Regional(m) => crate::model_browser::regional_unreadable_here(m),
            PointModel::Global(g) => crate::model_browser::global_unreadable_here(g),
        }
    }

    /// Where a few grid points of it can be had alone.
    fn cut(self) -> Option<Cut> {
        match self {
            PointModel::Regional(Regional::Hrrr) => Some(Cut::Hrrr),
            PointModel::Regional(Regional::Rap) => Some(Cut::Rap),
            PointModel::Global(GlobalModel::Gfs) => Some(Cut::Gfs),
            _ => None,
        }
    }

    /// The fewest hours between its points: NOMADS limits how often one address may ask, so its
    /// models are read every third hour (the HiresW has 2 m temperature only then anyway).
    fn min_step(self) -> u16 {
        match self {
            PointModel::Regional(m) if from_nomads(m) => 3,
            _ => 1,
        }
    }

    /// The longest lead `run` publishes.
    fn max_lead(self, run: DateTime<Utc>) -> u16 {
        use chrono::Timelike;
        match self {
            PointModel::Regional(m) => m.max_lead_for_cycle(run.hour()),
            PointModel::Global(GlobalModel::Gfs | GlobalModel::Gefs) => 384,
            PointModel::Global(GlobalModel::Ecmwf) if run.hour().is_multiple_of(12) => 360,
            PointModel::Global(GlobalModel::Ecmwf) => 144,
            PointModel::Global(GlobalModel::Gdps) => 240,
        }
    }

    /// Whether a run already in hand is read further rather than another looked for: a day on, even
    /// where it ends sooner, so that what is held is not read twice. Beyond that a run that ends
    /// within the first hours is no use.
    fn reaches(self, run: DateTime<Utc>, (first, to): (DateTime<Utc>, DateTime<Utc>)) -> bool {
        let ends = run + chrono::Duration::hours(i64::from(self.max_lead(run)));
        to - first <= chrono::Duration::hours(24 + 1) || ends >= to
    }

    /// Whether the model publishes a file for `lead` (before its run's end).
    fn publishes(self, lead: u16) -> bool {
        match self {
            PointModel::Regional(Regional::Nam) => lead <= 36 || lead.is_multiple_of(3),
            PointModel::Regional(Regional::Nbm) => {
                lead >= 1
                    && (lead <= 36
                        || (lead <= 192 && lead.is_multiple_of(3))
                        || lead.is_multiple_of(6))
            }
            PointModel::Regional(_) => true,
            PointModel::Global(GlobalModel::Gdps) => lead.is_multiple_of(3),
            PointModel::Global(g) => g.inventory_lead(lead) == lead,
        }
    }

    /// The leads of `run` valid within `from..=to`, on whole multiples of `step` hours of valid
    /// time (so every model's points line up), that the model publishes.
    pub(crate) fn leads(
        self,
        run: DateTime<Utc>,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        step: u16,
    ) -> Vec<u16> {
        use chrono::Timelike;
        let max = self.max_lead(run);
        let step = step.max(self.min_step());
        (0..=max)
            .filter(|&lead| {
                let valid = run + chrono::Duration::hours(i64::from(lead));
                valid >= from
                    && valid <= to
                    && valid.hour().is_multiple_of(u32::from(step))
                    && self.publishes(lead)
            })
            .collect()
    }
}

/// The models read from NOMADS rather than a cloud bucket.
fn from_nomads(m: Regional) -> bool {
    matches!(
        m,
        Regional::HireswArw
            | Regional::HireswFv3
            | Regional::Rrfs
            | Regional::HrefMean
            | Regional::HrefPmm
            | Regional::HrefProb
    )
}

/// Leads read at once for `model`: fewer from NOMADS, which limits how often one address asks.
fn at_once(model: PointModel) -> usize {
    match model {
        PointModel::Regional(m) if from_nomads(m) => 2,
        _ => AT_ONCE,
    }
}

/// A common product, matched in each model's inventory by quantity, level and timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Quick {
    Temp2m,
    Dewpoint2m,
    Rh2m,
    Wind10m,
    Gust,
    Mslp,
    Precip,
    Cape,
    Reflectivity,
    Cloud,
    Visibility,
    Pwat,
    Temp850,
    Height500,
    Snow,
}

/// How a common product is found in an inventory.
struct Spec {
    /// The abbreviations that mean it, in preference order (the HRRR names its sea-level pressure
    /// `MSLMA`).
    vars: &'static [&'static str],
    level: Level,
    kind: TimingKind,
    vector: bool,
    /// The same quantity on the GDPS, which has no inventory.
    gdps: Option<GlobalField>,
}

impl Quick {
    pub(crate) const ALL: [Quick; 15] = [
        Quick::Temp2m,
        Quick::Dewpoint2m,
        Quick::Rh2m,
        Quick::Wind10m,
        Quick::Gust,
        Quick::Mslp,
        Quick::Precip,
        Quick::Cape,
        Quick::Reflectivity,
        Quick::Cloud,
        Quick::Visibility,
        Quick::Pwat,
        Quick::Temp850,
        Quick::Height500,
        Quick::Snow,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Quick::Temp2m => "Temperature (2 m)",
            Quick::Dewpoint2m => "Dew point (2 m)",
            Quick::Rh2m => "Relative humidity (2 m)",
            Quick::Wind10m => "Wind speed (10 m)",
            Quick::Gust => "Wind gust",
            Quick::Mslp => "Sea-level pressure",
            Quick::Precip => "Precipitation since the run began",
            Quick::Cape => "Surface CAPE",
            Quick::Reflectivity => "Composite reflectivity",
            Quick::Cloud => "Total cloud cover",
            Quick::Visibility => "Visibility",
            Quick::Pwat => "Precipitable water",
            Quick::Temp850 => "Temperature (850 hPa)",
            Quick::Height500 => "500 hPa height",
            Quick::Snow => "Snow depth",
        }
    }

    pub(crate) fn slug(self) -> &'static str {
        match self {
            Quick::Temp2m => "t2m",
            Quick::Dewpoint2m => "td2m",
            Quick::Rh2m => "rh2m",
            Quick::Wind10m => "wind10m",
            Quick::Gust => "gust",
            Quick::Mslp => "mslp",
            Quick::Precip => "precip",
            Quick::Cape => "cape",
            Quick::Reflectivity => "refc",
            Quick::Cloud => "tcdc",
            Quick::Visibility => "vis",
            Quick::Pwat => "pwat",
            Quick::Temp850 => "t850",
            Quick::Height500 => "z500",
            Quick::Snow => "snod",
        }
    }

    fn spec(self) -> Spec {
        fn at(vars: &'static [&'static str], level: Level, gdps: Option<GlobalField>) -> Spec {
            Spec {
                vars,
                level,
                kind: TimingKind::Instant,
                vector: false,
                gdps,
            }
        }
        match self {
            Quick::Temp2m => at(&["TMP"], Level::AboveGround(2.0), Some(GlobalField::Temp2m)),
            Quick::Dewpoint2m => at(
                &["DPT"],
                Level::AboveGround(2.0),
                Some(GlobalField::Dewpoint2m),
            ),
            Quick::Rh2m => at(&["RH"], Level::AboveGround(2.0), None),
            Quick::Wind10m => Spec {
                vector: true,
                // The GDPS publishes the speed itself.
                ..at(
                    &["UGRD"],
                    Level::AboveGround(10.0),
                    Some(GlobalField::Wind10m),
                )
            },
            Quick::Gust => at(&["GUST"], Level::Surface, None),
            Quick::Mslp => at(
                &["PRMSL", "MSLMA"],
                Level::MeanSeaLevel,
                Some(GlobalField::Mslp),
            ),
            Quick::Precip => Spec {
                kind: TimingKind::SinceRun(Stat::Accumulation),
                ..at(&["APCP"], Level::Surface, Some(GlobalField::Precip))
            },
            Quick::Cape => at(&["CAPE"], Level::Surface, None),
            Quick::Reflectivity => at(&["REFC"], Level::Column, None),
            Quick::Cloud => at(&["TCDC"], Level::Column, None),
            Quick::Visibility => at(&["VIS"], Level::Surface, None),
            Quick::Pwat => at(&["PWAT"], Level::Column, None),
            Quick::Temp850 => at(&["TMP"], Level::Pressure(850.0), None),
            Quick::Height500 => at(
                &["HGT"],
                Level::Pressure(500.0),
                Some(GlobalField::Height500),
            ),
            Quick::Snow => at(&["SNOD"], Level::Surface, None),
        }
    }
}

/// What is graphed: a common product, or one field picked from a model's inventory (matched in
/// the others by the same quantity, level and timing kind).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Product {
    Quick(Quick),
    Field {
        var: String,
        level: String,
        kind: TimingKind,
        vector: bool,
    },
}

impl Default for Product {
    fn default() -> Self {
        Product::Quick(Quick::Temp2m)
    }
}

impl Product {
    pub(crate) fn label(&self) -> String {
        match self {
            Product::Quick(q) => q.label().to_string(),
            Product::Field {
                var,
                level,
                kind,
                vector,
            } => {
                let level = Level::parse(level).label();
                let name = if *vector {
                    "Wind speed".to_string()
                } else {
                    wxdata::model_inventory::name(var)
                };
                format!("{name} \u{b7} {level} \u{b7} {}", kind.label())
            }
        }
    }

    /// Whether a value is of its hour alone, not of the hours since the run began or before it.
    pub(crate) fn instant(&self) -> bool {
        let kind = match self {
            Product::Quick(q) => q.spec().kind,
            Product::Field { kind, .. } => *kind,
        };
        kind == TimingKind::Instant
    }

    /// The display unit of the values as fetched.
    pub(crate) fn unit(&self) -> &'static str {
        let (var, vector) = match self {
            Product::Quick(q) => {
                let s = q.spec();
                (s.vars[0], s.vector)
            }
            Product::Field { var, vector, .. } => (var.as_str(), *vector),
        };
        if vector {
            return "kt";
        }
        wxdata::model_inventory::vetted(var).map_or("", |q| q.unit)
    }
}

/// One model's message for the product, as its inventory names it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Resolved {
    pub var: String,
    pub level: String,
    pub kind: TimingKind,
    pub vector: bool,
}

/// Find `product` in an inventory: the same quantity at the same level with the same timing kind.
/// A wind is a pair of components at the level.
pub(crate) fn resolve(product: &Product, fields: &[Field]) -> Option<Resolved> {
    let (vars, level, kind, vector): (Vec<&str>, Level, TimingKind, bool) = match product {
        Product::Quick(q) => {
            let s = q.spec();
            (s.vars.to_vec(), s.level, s.kind, s.vector)
        }
        Product::Field {
            var,
            level,
            kind,
            vector,
        } => (vec![var.as_str()], Level::parse(level), *kind, *vector),
    };
    let level_text = match product {
        Product::Field { level, .. } => Some(level.as_str()),
        Product::Quick(_) => None,
    };
    let matches = |f: &Field| {
        f.entry.timing.kind() == Some(kind)
            && (level_text == Some(f.entry.level_text.as_str()) || f.entry.level == level)
    };
    let found = |f: &Field| Resolved {
        var: f.entry.var.clone(),
        level: f.entry.level_text.clone(),
        kind,
        vector,
    };
    if vector {
        return wxdata::model_inventory::vector_pairs(fields)
            .into_iter()
            .find(|(u, _)| matches(u))
            .map(|(u, _)| found(u));
    }
    vars.iter().find_map(|var| {
        fields
            .iter()
            .find(|f| f.supported() && f.entry.var == *var && matches(f))
            .map(found)
    })
}

/// `product` as `cut`'s files name it, which is known without reading an inventory.
fn small_names(product: &Product, cut: Cut) -> Resolved {
    match product {
        Product::Quick(q) => {
            let s = q.spec();
            // The HRRR and RAP reduce pressure to sea level their own way, under its own name.
            let var = match cut {
                Cut::Hrrr | Cut::Rap => s.vars.last(),
                Cut::Gfs => s.vars.first(),
            };
            Resolved {
                var: var.map(|v| v.to_string()).unwrap_or_default(),
                level: match s.level {
                    Level::AboveGround(m) => format!("{m} m above ground"),
                    Level::Pressure(p) => format!("{p} mb"),
                    Level::MeanSeaLevel => "mean sea level".into(),
                    Level::Column => "entire atmosphere".into(),
                    _ => "surface".into(),
                },
                kind: s.kind,
                vector: s.vector,
            }
        }
        Product::Field {
            var,
            level,
            kind,
            vector,
        } => Resolved {
            var: var.clone(),
            level: level.clone(),
            kind: *kind,
            vector: *vector,
        },
    }
}

/// How a model is read while low data is on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    Small(Cut),
    Whole,
    /// Low data is on and the model only comes as whole fields: not without being asked for.
    Ask,
}

/// How far ahead the graph reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub(crate) enum Span {
    #[default]
    H6,
    H24,
    H48,
    D5,
    D10,
}

impl Span {
    pub(crate) const ALL: [Span; 5] = [Span::H6, Span::H24, Span::H48, Span::D5, Span::D10];

    /// The first hour asked for: the present one in the quick view, a little before it otherwise.
    pub(super) fn from(self, now: DateTime<Utc>) -> DateTime<Utc> {
        now - chrono::Duration::hours(if self == Span::H6 { 1 } else { BACK_H })
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Span::H6 => "6 hours",
            Span::H24 => "24 hours",
            Span::H48 => "48 hours",
            Span::D5 => "5 days",
            Span::D10 => "Full range",
        }
    }

    pub(crate) fn hours(self) -> i64 {
        match self {
            Span::H6 => 6,
            Span::H24 => 24,
            Span::H48 => 48,
            Span::D5 => 120,
            Span::D10 => 240,
        }
    }

    /// Hours between points: hourly over two days, then coarser so a line stays a few dozen reads.
    pub(crate) fn step(self) -> u16 {
        match self {
            Span::H6 | Span::H24 | Span::H48 => 1,
            Span::D5 => 3,
            Span::D10 => 6,
        }
    }
}

/// A value (or a gap) per valid time.
pub(super) type Series = Vec<(DateTime<Utc>, Option<f32>)>;

/// A fetch's progress, as it sends it.
pub(super) enum LineMsg {
    /// How the run's files name the product, and the size of one lead's values where it is told.
    Named(Option<Resolved>, Option<u64>),
    Run(DateTime<Utc>, usize),
    Points(Series),
    /// Why hours are gaps.
    Why(String),
    /// What a listing said of a run.
    Listed(DateTime<Utc>, runs::Inventory),
    /// The model has no such product (or does not cover the point).
    NotOffered(String),
    Failed(String),
    Done,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LineStatus {
    Loading,
    Done,
    NotOffered(String),
    Failed(String),
}

/// One model's line.
pub(crate) struct Line {
    pub run: Option<DateTime<Utc>>,
    /// Leads asked for, once the run is known.
    pub expected: usize,
    pub points: Series,
    listed: Vec<(DateTime<Utc>, runs::Inventory)>,
    pub status: LineStatus,
    /// Why its missing hours are missing.
    why: Option<String>,
    /// The run was looked for, rather than taken from what is held.
    found: bool,
    named: Option<Resolved>,
    lead_bytes: Option<u64>,
    /// Leads answered so far, and what they cost.
    got: usize,
    tally: Arc<wxdata::net::Tally>,
    rx: Option<std::sync::mpsc::Receiver<LineMsg>>,
    _stop: Stop,
}

/// Dropping it stops the fetch where it is, rather than when it next has something to send.
#[derive(Default)]
struct Stop(Option<futures_util::future::AbortHandle>);

impl Drop for Stop {
    fn drop(&mut self) {
        if let Some(h) = &self.0 {
            h.abort();
        }
    }
}

impl Line {
    fn settled(status: LineStatus) -> Self {
        Line {
            run: None,
            expected: 0,
            points: Vec::new(),
            listed: Vec::new(),
            status,
            why: None,
            found: false,
            named: None,
            lead_bytes: None,
            got: 0,
            tally: Arc::default(),
            rx: None,
            _stop: Stop::default(),
        }
    }

    /// A line whose fetch is under way, fed by `rx` (the watch link's; not on the web).
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn loading(rx: std::sync::mpsc::Receiver<LineMsg>) -> Self {
        Line {
            rx: Some(rx),
            ..Line::settled(LineStatus::Loading)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn settled_with(status: LineStatus) -> Self {
        Line::settled(status)
    }

    /// Take what the fetch sent since last frame.
    pub(super) fn drain(&mut self) {
        let Some(rx) = &self.rx else { return };
        loop {
            match rx.try_recv() {
                Ok(LineMsg::Named(names, bytes)) => {
                    (self.found, self.named, self.lead_bytes) = (true, names, bytes);
                }
                Ok(LineMsg::Run(run, n)) => {
                    self.run = Some(run);
                    self.expected = n;
                }
                Ok(LineMsg::Points(p)) => {
                    self.got += p.len();
                    self.points.extend(p);
                    self.points.sort_by_key(|(t, _)| *t);
                }
                Ok(LineMsg::Listed(run, i)) => self.listed.push((run, i)),
                Ok(LineMsg::Why(why)) => self.why = Some(why),
                Ok(LineMsg::NotOffered(why)) => self.status = LineStatus::NotOffered(why),
                Ok(LineMsg::Failed(e)) => self.status = LineStatus::Failed(e),
                Ok(LineMsg::Done) => {
                    if self.status == LineStatus::Loading {
                        self.status = LineStatus::Done;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if self.status == LineStatus::Loading {
                        self.status = LineStatus::Failed("the fetch stopped".into());
                    }
                    self.rx = None;
                    return;
                }
            }
        }
    }
}

/// The "Any field" picker: one model's whole inventory, searchable.
#[derive(Default)]
pub(crate) struct FieldPicker {
    pub open: bool,
    pub model: Option<PointModel>,
    pub search: String,
    pub state: Option<(PointModel, super::model_field::InventoryState)>,
    rx: Option<std::sync::mpsc::Receiver<(PointModel, super::model_field::InventoryState)>>,
}

pub(crate) struct PointModels {
    /// How far the user asked to read. `None` until they do: what is held is shown, and nothing
    /// is asked of the network.
    wanted: Option<Span>,
    /// How far the graph shows.
    pub span: Span,
    /// Runs older than [`CACHE_SECS`] are looked for again by themselves while the page is open.
    /// Off on a phone, in battery saver and on a metered link: the section says how old they are.
    pub(super) renews: bool,
    /// Reading more costs the user's data: every change of model or product waits for a tap.
    pub(super) metered: bool,
    /// Low data as the user set it; until then it goes by the device ([`Self::low`]).
    low: Option<bool>,
    /// Models whose whole fields were asked for by name while low data is on.
    whole: BTreeSet<&'static str>,
    history: history::History,
    runs: runs::Runs,
    verify: verify::Verify,
    /// The places the user keeps forecasts of, and one of them to open.
    kept: Vec<(f64, f64)>,
    go: Option<(f64, f64)>,
    started: Instant,
    pub product: Product,
    /// Ticked models, in [`ALL`]'s order.
    pub models: Vec<PointModel>,
    pub picker: FieldPicker,
    key: Option<((i32, i32), Product)>,
    at: Option<(f64, f64)>,
    /// What each model's reading is doing. The values themselves are in `cache`.
    lines: HashMap<PointModel, Line>,
    /// Ticked on a metered link, and not asked for yet.
    waiting: BTreeSet<&'static str>,
    cache: Cache,
    /// What the last thing asked for has cost, stopped readings included.
    tallies: Vec<Arc<wxdata::net::Tally>>,
    /// Bytes for one lead, by model and product, as last read here.
    sizes: BTreeMap<String, u32>,
    /// The hour every model is read out at; `None` follows the present.
    cursor: Option<DateTime<Utc>>,
    pub table: bool,
    /// The choice changed this frame (for saving).
    pub changed: bool,
}

impl Default for PointModels {
    fn default() -> Self {
        PointModels {
            wanted: None,
            span: Span::default(),
            renews: false,
            metered: false,
            low: None,
            whole: BTreeSet::new(),
            history: history::History::default(),
            runs: runs::Runs::default(),
            verify: verify::Verify::default(),
            kept: Vec::new(),
            go: None,
            started: Instant::now(),
            product: Product::default(),
            models: DEFAULT_MODELS.to_vec(),
            picker: FieldPicker::default(),
            key: None,
            at: None,
            lines: HashMap::new(),
            waiting: BTreeSet::new(),
            cache: Cache::default(),
            tallies: Vec::new(),
            sizes: BTreeMap::new(),
            cursor: None,
            table: false,
            changed: false,
        }
    }
}

/// What reading would transfer.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Estimate {
    pub bytes: u64,
    /// Models whose files' size is not known.
    pub unknown: Vec<&'static str>,
    /// Hours to read, over all models.
    pub leads: usize,
    /// Hours in reach that are on this device already.
    pub held: usize,
}

impl PointModels {
    /// Whether only the grid point nearest the place is read: as the user chose, or on a phone and
    /// on a metered link.
    pub(super) fn low(&self) -> bool {
        !cfg!(target_arch = "wasm32")
            && self
                .low
                .unwrap_or(self.metered || crate::platform::phone_layout())
    }

    pub(super) fn way(&self, m: PointModel) -> Way {
        match m.cut() {
            _ if !self.low() || self.whole.contains(m.id()) => Way::Whole,
            Some(cut) => Way::Small(cut),
            None => Way::Ask,
        }
    }

    fn small(&self, m: PointModel) -> bool {
        matches!(self.way(m), Way::Small(_))
    }

    /// Low data on or off. What was being read stops: the next reading costs something else.
    pub(super) fn set_low(&mut self, on: bool) {
        self.halt();
        (self.low, self.changed) = (Some(on), true);
        self.whole.clear();
    }

    /// Read `m`'s whole fields although low data is on.
    fn read_whole(&mut self, m: PointModel) {
        self.absorb();
        self.whole.insert(m.id());
        self.retry(m);
    }

    /// The page closed, or moved to another place: whatever is out is stopped, and what came
    /// stays.
    pub(super) fn stop(&mut self) {
        self.picker.open = false;
        self.halt();
        self.span = Span::default();
        self.cursor = None;
        self.whole.clear();
        self.history.stop();
        self.runs.stop();
        self.verify.stop();
        self.tallies.clear();
    }

    /// Stop reading.
    fn halt(&mut self) {
        self.absorb();
        self.wanted = None;
        self.lines.clear();
        self.waiting.clear();
        self.cache.save();
    }

    /// Read as far as `span`, or again.
    pub(super) fn load(&mut self, span: Span) {
        self.absorb();
        (self.wanted, self.span) = (Some(span), span);
        self.lines.clear();
        self.waiting.clear();
        self.started = Instant::now();
        self.tallies.clear();
        for m in self.models.clone() {
            self.forget_gaps(m);
        }
    }

    /// Read one model again, leaving the others alone.
    fn retry(&mut self, m: PointModel) {
        self.absorb();
        self.lines.remove(&m);
        self.waiting.remove(m.id());
        self.forget_gaps(m);
        self.wanted = self.wanted.or(Some(self.span));
    }

    fn forget_gaps(&mut self, m: PointModel) {
        self.runs.forget_unsettled(m);
        if let Some(key) = self.shown_key(m) {
            self.cache.forget_gaps(&key);
        }
    }

    #[cfg(test)]
    pub(super) fn settled(&self) -> bool {
        self.wanted.is_some()
            && self
                .models
                .iter()
                .all(|m| self.lines.contains_key(m) || self.way(*m) == Way::Ask)
            && self.history.reading.is_none()
            && self.lines.values().all(|l| l.status != LineStatus::Loading)
    }

    #[cfg(test)]
    pub(super) fn reading(&self) -> bool {
        self.wanted.is_some()
    }

    #[cfg(test)]
    pub(super) fn spent(&self) -> (u64, u64) {
        self.cost()
    }

    /// As if the app had been closed and opened with only its files left.
    #[cfg(test)]
    pub(super) fn reopen_from_disk(&mut self) {
        self.cache = Cache::from_json(&self.cache.to_json(), super::point_forecast::clock());
    }

    pub(super) fn load_cache(&mut self) {
        self.cache = Cache::load();
    }

    /// Requests and bytes of the last thing asked for.
    fn cost(&self) -> (u64, u64) {
        self.tallies
            .iter()
            .fold((0, 0), |(r, b), t| (r + t.requests(), b + t.bytes()))
    }

    /// Take what the readings sent into the cache.
    fn absorb(&mut self) {
        self.absorb_history();
        let ways: HashMap<_, _> = self.lines.keys().map(|m| (*m, self.small(*m))).collect();
        let Some((cell, product)) = &self.key else {
            return;
        };
        for (m, line) in &mut self.lines {
            let small = ways[m];
            let had = line.run;
            line.drain();
            for (run, i) in line.listed.drain(..) {
                self.runs.put((*m, run), i);
            }
            let Some(run) = line.run else { continue };
            let key = SetKey {
                cell: *cell,
                model: *m,
                product: product.clone(),
                run,
                small,
            };
            let now = super::point_forecast::clock();
            if had.is_none() && self.runs.picked(*m) == Some(run) {
                self.cache.seen_older(key.clone(), line.named.clone(), now);
            } else if had.is_none() && line.found {
                self.cache.seen(key.clone(), line.named.clone(), now);
            }
            for (t, v) in std::mem::take(&mut line.points) {
                if let Ok(lead) = u16::try_from((t - run).num_hours()) {
                    self.cache.put(&key, lead, v);
                }
            }
            if line.status == LineStatus::Done && line.got > 0 {
                // The larger of what the file says and what came: part may have been on disk.
                let came = line.tally.bytes() / line.got as u64;
                let size = came.max(line.lead_bytes.unwrap_or(0));
                line.got = 0;
                if let Ok(size @ 1..) = u32::try_from(size) {
                    let name = size_name(*m, product, small);
                    if self.sizes.get(&name) != Some(&size) && self.sizes.len() < 200 {
                        self.sizes.insert(name, size);
                        self.changed = true;
                    }
                }
            }
        }
    }

    /// The run on show for a model: the one being read once it has values, or the newest held.
    fn shown_key(&self, m: PointModel) -> Option<SetKey> {
        let (cell, product) = self.key.as_ref()?;
        let small = self.small(m);
        let runs = self.cache.runs(*cell, m, product, small);
        // A run picked is that run, whatever it has.
        if let Some(run) = self.runs.picked(m) {
            return Some(SetKey {
                cell: *cell,
                model: m,
                product: product.clone(),
                run,
                small,
            });
        }
        let some = |s: &cache::Set| s.leads.values().any(Option::is_some);
        let reading = self.lines.get(&m).and_then(|l| l.run);
        let run = runs
            .iter()
            .find(|(run, s)| Some(*run) == reading && some(s))
            .or_else(|| runs.iter().find(|(_, s)| some(s)))
            .or_else(|| runs.first())?
            .0;
        Some(SetKey {
            cell: *cell,
            model: m,
            product: product.clone(),
            run,
            small,
        })
    }

    /// The newest run known, while it can still be taken for the newest.
    fn known(
        &self,
        m: PointModel,
        now: DateTime<Utc>,
    ) -> Option<(DateTime<Utc>, Option<Resolved>)> {
        let (cell, product) = self.key.as_ref()?;
        let (run, set) = *self
            .cache
            .runs(*cell, m, product, self.small(m))
            .iter()
            .filter(|(_, s)| s.newest)
            .max_by_key(|(_, s)| s.read)?;
        let fresh = now - set.read < chrono::Duration::seconds(CACHE_SECS as i64);
        fresh.then(|| (run, set.resolved.clone()))
    }

    /// A model's values within the graph, in display units as fetched.
    fn series(&self, m: PointModel, now: DateTime<Utc>) -> Series {
        let Some(key) = self.shown_key(m) else {
            return Vec::new();
        };
        let (from, to) = (
            self.span.from(now),
            now + chrono::Duration::hours(self.span.hours()),
        );
        self.cache.series(&key, from, to)
    }

    /// What reading as far as `span` would take, from sizes read here before or measured for the
    /// app; what is known of neither is named instead of guessed.
    pub(super) fn estimate(&self, at: (f64, f64), span: Span, now: DateTime<Utc>) -> Estimate {
        let mut e = Estimate::default();
        let (from, to) = (span.from(now), now + chrono::Duration::hours(span.hours()));
        for m in self.models.iter().copied() {
            if !m.covers(at.0, at.1) || m.unreadable_here().is_some() || self.way(m) == Way::Ask {
                continue;
            }
            let small = self.small(m);
            let known = self.known(m, now);
            // About the newest main run a model has out.
            let day = chrono::Duration::hours(6);
            let guess =
                DateTime::from_timestamp((now - day).timestamp().div_euclid(21_600) * 21_600, 0);
            let Some(run) = known.as_ref().map(|k| k.0).or(guess) else {
                continue;
            };
            let run = match m {
                _ if self.runs.picked(m).is_some() => self.runs.picked(m).unwrap_or(run),
                PointModel::Regional(r)
                    if !m.reaches(run, (now - chrono::Duration::hours(1), to)) =>
                {
                    longer_run(r, run).unwrap_or(run)
                }
                _ => run,
            };
            let known_run = known.as_ref().map(|k| k.0);
            let have = known
                .or(self.runs.picked(m).map(|r| (r, None)))
                .and_then(|_| {
                    let (cell, product) = self.key.clone()?;
                    self.cache.get(&SetKey {
                        cell,
                        model: m,
                        product,
                        run,
                        small,
                    })
                });
            let leads = m.leads(run, from, to, span.step());
            let n = leads
                .iter()
                .filter(|l| !have.is_some_and(|s| s.leads.get(*l).is_some_and(Option::is_some)))
                .count();
            e.leads += n;
            e.held += leads.len() - n;
            let size = self
                .sizes
                .get(&size_name(m, &self.product, small))
                .copied()
                .or_else(|| section::measured(m, &self.product, small));
            match size {
                _ if n == 0 => {}
                Some(size) => {
                    e.bytes += n as u64 * u64::from(size);
                    // Finding the run is most of what little a few points take.
                    if small && known_run.is_none() {
                        e.bytes += runs::LISTING_BYTES;
                    }
                }
                None => e.unknown.push(m.label()),
            }
        }
        e
    }

    /// The saved choice of models and common product, where one was saved.
    pub(crate) fn restore(&mut self, models: &[String], product: &str) {
        let mut picked: Vec<PointModel> = models
            .iter()
            .filter_map(|id| PointModel::from_id(id))
            .collect();
        picked.sort_by_key(|m| ALL.iter().position(|x| x == m));
        picked.dedup();
        picked.truncate(MAX_MODELS);
        if !picked.is_empty() {
            self.models = picked;
        }
        if let Some(q) = Quick::ALL.into_iter().find(|q| q.slug() == product) {
            self.product = Product::Quick(q);
        }
    }

    pub(crate) fn restore_view(
        &mut self,
        table: bool,
        sizes: &BTreeMap<String, u32>,
        low: Option<bool>,
    ) {
        (self.table, self.sizes, self.low) = (table, sizes.clone(), low);
    }
}

/// The name a model's size for a product is kept under.
fn size_name(m: PointModel, p: &Product, small: bool) -> String {
    let point = if small { "point:" } else { "" };
    match p {
        Product::Quick(q) => format!("{point}{}/{}", m.id(), q.slug()),
        Product::Field { var, level, .. } => format!("{point}{}/{var}:{level}", m.id()),
    }
}

/// What to read of one model.
pub(super) struct Ask {
    pub model: PointModel,
    pub product: Product,
    /// Read only the grid point nearest `at`.
    pub small: Option<Cut>,
    pub at: (f64, f64),
    pub window: (DateTime<Utc>, DateTime<Utc>),
    pub step: u16,
    /// Hours from here on are read first: what is on show before what is over.
    pub first: DateTime<Utc>,
    /// The newest run, where it was found lately.
    pub known: Option<(DateTime<Utc>, Option<Resolved>)>,
    /// The page's time.
    pub now: DateTime<Utc>,
    /// The run the user picked: no other stands in for it.
    pub picked: Option<DateTime<Utc>>,
    /// What is known already of the runs that are out.
    pub listed: HashMap<DateTime<Utc>, runs::Inventory>,
    /// Leads held already, by run.
    pub have: HashMap<DateTime<Utc>, BTreeSet<u16>>,
}

/// Read one model's whole window, holding nothing of it yet (the watch link's).
#[allow(clippy::too_many_arguments)]
pub(super) async fn fetch_line(
    http: reqwest::Client,
    model: PointModel,
    product: Product,
    at: (f64, f64),
    window: (DateTime<Utc>, DateTime<Utc>),
    step: u16,
    tx: std::sync::mpsc::Sender<LineMsg>,
    ctx: egui::Context,
) {
    let ask = Ask {
        model,
        product,
        small: None,
        at,
        window,
        step,
        first: window.0,
        known: None,
        now: Utc::now(),
        picked: None,
        listed: HashMap::new(),
        have: HashMap::new(),
    };
    read_line(http, ask, tx, ctx).await;
}

/// The newest run that has the product, how its files name it, and one lead's size.
enum Found {
    Run(DateTime<Utc>, Option<Resolved>, Option<u64>),
    NotOffered(&'static str),
}

async fn find_run(http: &reqwest::Client, ask: &Ask) -> anyhow::Result<Found> {
    let Ask {
        model,
        product,
        window: (_, to),
        ..
    } = ask;
    // The GDPS: the common products it publishes, one file each.
    if let PointModel::Global(GlobalModel::Gdps) = model {
        let Product::Quick(q) = product else {
            return Ok(Found::NotOffered(
                "fields picked from an inventory are not on the GDPS",
            ));
        };
        let Some(gf) = q.spec().gdps else {
            return Ok(Found::NotOffered("not among the GDPS's fields"));
        };
        let first = wxdata::global::fetch(http, GlobalModel::Gdps, gf, REF_LEAD).await?;
        return Ok(Found::Run(first.run, None, None));
    }
    let (mut run, mut fields) = match *model {
        PointModel::Regional(m) => wxdata::hrrr::fetch_inventory(http, m, None, REF_LEAD as u8)
            .await
            .map(|(run, _, fields)| (run, fields)),
        PointModel::Global(g) => {
            wxdata::global::fetch_global_inventory(http, g, None, REF_LEAD).await
        }
    }?;
    // The HRRR's and RAP's newest run is often a short one: when it ends before the span does,
    // the newest long run reads further.
    if let PointModel::Regional(m) = *model {
        if run + chrono::Duration::hours(i64::from(model.max_lead(run))) < *to {
            if let Some(long) = longer_run(m, run) {
                if let Ok((r, _, f)) =
                    wxdata::hrrr::fetch_inventory(http, m, Some(long), REF_LEAD as u8).await
                {
                    (run, fields) = (r, f);
                }
            }
        }
    }
    let Some(r) = resolve(product, &fields) else {
        return Ok(Found::NotOffered("not in this model's file"));
    };
    let bytes = lead_bytes(&r, &fields);
    Ok(Found::Run(run, Some(r), bytes))
}

/// How `run`'s files name the product, from the inventory of one of its hours: hour 12 where it is
/// out, by which a total since the run began is told from one of its first hours.
async fn names_of(
    http: &reqwest::Client,
    ask: &Ask,
    run: DateTime<Utc>,
    i: &runs::Inventory,
) -> anyhow::Result<Found> {
    // Whether anything of it can be read at all.
    let there = |l: &u16| matches!(i.hour(ask.model, run, *l), runs::Hour::Out);
    let wanted = ask.model.leads(run, ask.first, ask.window.1, ask.step);
    let gone = |l: &u16| {
        matches!(
            i.hour(ask.model, run, *l),
            runs::Hour::Absent | runs::Hour::Pending
        )
    };
    if wanted.iter().all(gone) {
        return Ok(Found::Run(run, None, None));
    }
    let lead = Some(REF_LEAD)
        .filter(there)
        .or_else(|| wanted.iter().rev().copied().find(there))
        .unwrap_or(REF_LEAD);
    let fields = match ask.model {
        PointModel::Regional(m) => {
            wxdata::hrrr::fetch_inventory(http, m, Some(run), lead as u8)
                .await?
                .2
        }
        PointModel::Global(g) => {
            wxdata::global::fetch_global_inventory(http, g, Some(run), lead)
                .await?
                .1
        }
    };
    let Some(r) = resolve(&ask.product, &fields) else {
        return Ok(Found::NotOffered("not in this model's file"));
    };
    let bytes = lead_bytes(&r, &fields);
    Ok(Found::Run(run, Some(r), bytes))
}

/// Where the listing gives no answer: the newest run whose last hour wanted the point service has,
/// by asking it for that hour. With it, the hour and the value that came. Runs that end before `to` are passed over while a longer one is as near.
async fn find_small(
    http: &reqwest::Client,
    ask: &Ask,
    cut: Cut,
) -> anyhow::Result<(DateTime<Utc>, u16, f32)> {
    let ends = |run: &DateTime<Utc>| {
        *run + chrono::Duration::hours(i64::from(ask.model.max_lead(*run))) >= ask.window.1
    };
    let near =
        |run: &DateTime<Utc>| ask.now - *run < chrono::Duration::hours(24 + cut.cycle_hours() * 2);
    let mut runs: Vec<_> = cut.cycles(ask.now).take_while(near).collect();
    // Those that last to the end of what is wanted first, or as long as any do.
    let longest = runs.iter().map(|r| ask.model.max_lead(*r)).max();
    runs.sort_by_key(|r| !ends(r) && Some(ask.model.max_lead(*r)) != longest);
    let names = small_names(&ask.product, cut);
    for run in runs.into_iter().take(4) {
        let wanted = ask.model.leads(run, ask.first, ask.window.1, ask.step);
        let Some(lead) = wanted.last().copied() else {
            continue;
        };
        match read_small(http, cut, run, lead, &names, ask.at).await {
            Ok(v) => return Ok((run, lead, v)),
            Err(e) if e.is::<point_cut::NotThere>() => {}
            Err(e) => return Err(e),
        }
    }
    anyhow::bail!("the point service has no recent run with this field")
}

/// One hour at the nearest grid point, in display units.
async fn read_small(
    http: &reqwest::Client,
    cut: Cut,
    run: DateTime<Utc>,
    lead: u16,
    r: &Resolved,
    at: (f64, f64),
) -> anyhow::Result<f32> {
    let vars = match r.vector {
        true => vec!["UGRD".into(), "VGRD".into()],
        false => vec![r.var.clone()],
    };
    let want = point_cut::Want {
        vars,
        level: r.level.clone(),
        kind: r.kind,
    };
    let s = point_cut::fetch(http, cut, run, lead, &want, at).await?;
    Ok(if r.vector {
        s.value * MS_TO_KT
    } else {
        s.value
    })
}

/// What one lead's message, or both of a wind's, take in the file.
fn lead_bytes(r: &Resolved, fields: &[Field]) -> Option<u64> {
    let size = |var: &str| {
        let e = &fields
            .iter()
            .find(|f| {
                f.entry.var == var
                    && f.entry.level_text == r.level
                    && f.entry.timing.kind() == Some(r.kind)
            })?
            .entry;
        Some((e.offset, e.end?.checked_sub(e.offset)?))
    };
    if !r.vector {
        return size(&r.var).map(|(_, n)| n);
    }
    let (u, v) = (size("UGRD")?, size("VGRD")?);
    Some(if u.0 == v.0 { u.1 } else { u.1 + v.1 })
}

/// Read one model's run at the point: its inventory, the product in it, then each lead not held.
pub(super) async fn read_line(
    http: reqwest::Client,
    mut ask: Ask,
    tx: std::sync::mpsc::Sender<LineMsg>,
    ctx: egui::Context,
) {
    use futures_util::StreamExt;
    let send = |m: LineMsg| {
        let sent = tx.send(m).is_ok();
        if sent {
            ctx.request_repaint();
        }
        sent
    };
    let (from, to) = ask.window;
    let model = ask.model;
    let mut came = None;
    let mut inventory = None;
    let known = ask.known.take();
    if model.listing().is_some() {
        let mut find = runs::Finder {
            http: &http,
            model,
            held: std::mem::take(&mut ask.listed),
            now: ask.now,
        };
        let tell = |run, i| send(LineMsg::Listed(run, i));
        let span = (ask.first, to);
        let held = known.as_ref().map(|k| k.0);
        inventory = find.run(ask.picked, held, span, ask.step, &tell).await;
    }
    let found = match (known, &inventory, ask.small) {
        // The run is settled: the names of its fields come with it, or are read from one of its hours.
        (known, Some((run, i)), small) => {
            let names = known.filter(|k| k.1.is_some() || (small.is_some() && k.0 == *run));
            let new = names.as_ref().is_none_or(|k| k.0 != *run) && ask.picked.is_none();
            match (names, small) {
                (Some((_, names)), _) => {
                    if new && !send(LineMsg::Named(names.clone(), None)) {
                        return;
                    }
                    Found::Run(*run, names, None)
                }
                (None, Some(_)) => {
                    if !send(LineMsg::Named(None, None)) {
                        return;
                    }
                    Found::Run(*run, None, None)
                }
                (None, None) => match names_of(&http, &ask, *run, i).await {
                    Ok(found) => {
                        if let Found::Run(_, names, bytes) = &found {
                            if !send(LineMsg::Named(names.clone(), *bytes)) {
                                return;
                            }
                        }
                        found
                    }
                    Err(e) => {
                        send(LineMsg::Failed(wxdata::forecast::reason(&e)));
                        return;
                    }
                },
            }
        }
        (Some((run, names)), None, _) if model.reaches(run, (ask.first, to)) => {
            Found::Run(run, names, None)
        }
        (_, None, Some(cut)) => match find_small(&http, &ask, cut).await {
            Ok((run, lead, value)) => {
                came = Some((lead, value));
                if !send(LineMsg::Named(None, None)) {
                    return;
                }
                Found::Run(run, None, None)
            }
            Err(e) => {
                send(LineMsg::Failed(wxdata::forecast::reason(&e)));
                return;
            }
        },
        _ => match find_run(&http, &ask).await {
            Ok(found) => {
                if let Found::Run(_, names, bytes) = &found {
                    if !send(LineMsg::Named(names.clone(), *bytes)) {
                        return;
                    }
                }
                found
            }
            Err(e) => {
                send(LineMsg::Failed(wxdata::forecast::reason(&e)));
                return;
            }
        },
    };
    let (run, names) = match found {
        Found::Run(run, names, _) => (run, names),
        Found::NotOffered(why) => {
            send(LineMsg::NotOffered(why.into()));
            return;
        }
    };
    let have = ask.have.remove(&run).unwrap_or_default();
    let mut leads = model.leads(run, from, to, ask.step);
    leads.retain(|l| !have.contains(l));
    let valid = |lead: u16| run + chrono::Duration::hours(i64::from(lead));
    leads.sort_by_key(|l| (valid(*l) < ask.first, *l));
    if !send(LineMsg::Run(run, leads.len())) {
        return;
    }
    let count = leads.len();
    // The hour that found the run is one of those wanted, as often as not.
    if let Some((lead, v)) = came.filter(|(l, _)| leads.contains(l)) {
        if !send(LineMsg::Points(vec![(valid(lead), Some(v))])) {
            return;
        }
        leads.retain(|l| *l != lead);
    }
    // Hours the listing says are not there are not asked for: they are gaps, with the reason.
    let mut told = None;
    let mut unread = Vec::new();
    if let Some((_, i)) = &inventory {
        leads.sort_unstable();
        told = runs::not_read(i, model, run, &leads);
        let there = |l: &u16| {
            matches!(
                i.hour(model, run, *l),
                runs::Hour::Out | runs::Hour::Unlisted
            )
        };
        unread = leads.iter().copied().filter(|l| !there(l)).collect();
        leads.retain(there);
        leads.sort_by_key(|l| (valid(*l) < ask.first, *l));
    }
    let small = ask.small.map(|cut| (cut, small_names(&ask.product, cut)));
    let gdps = match &ask.product {
        Product::Quick(q) => q.spec().gdps,
        Product::Field { .. } => None,
    };
    let jobs = leads.into_iter().map(|lead| {
        let (http, names, small, at) = (&http, names.as_ref(), small.as_ref(), ask.at);
        async move {
            if let Some((cut, r)) = small {
                let v = read_small(http, *cut, run, lead, r, at).await;
                return (valid(lead), v.map(Some));
            }
            let value = match (names, gdps) {
                (Some(r), _) => read_lead(http, model, run, lead, r, at).await,
                (None, Some(gf)) => {
                    wxdata::global::fetch_at_run(http, GlobalModel::Gdps, gf, run, lead)
                        .await
                        .map(|f| {
                            f.field
                                .sample_bilinear(at.0, at.1)
                                .map(|v| gdps_display(gf, v))
                        })
                }
                (None, None) => Err(anyhow::anyhow!("no product named")),
            };
            (valid(lead), value)
        }
    });
    let mut jobs = futures_util::stream::iter(jobs).buffered(at_once(model));
    // Told as gaps only once something was read: with nothing at all there is a reason instead.
    let count = count - unread.len();
    let (mut gaps, mut why) = (Vec::new(), None);
    while let Some((t, value)) = jobs.next().await {
        match value {
            Ok(v) if !send(LineMsg::Points(vec![(t, v)])) => return,
            Ok(_) => {}
            Err(e) => {
                gaps.push((t, None));
                why = Some(e);
            }
        }
    }
    match why {
        Some(e) if gaps.len() == count && have.is_empty() && unread.is_empty() => {
            send(LineMsg::Failed(wxdata::forecast::reason(&e)));
        }
        why => {
            let why = why.map(|e| wxdata::forecast::reason(&e));
            let words: Vec<String> = told.into_iter().chain(why).collect();
            if !words.is_empty() {
                send(LineMsg::Why(words.join("; ")));
                gaps.extend(unread.into_iter().map(|l| (valid(l), None)));
                send(LineMsg::Points(gaps));
            }
            send(LineMsg::Done);
        }
    }
}

/// The newest run before `run` that runs longer than it, for a model with extended cycles.
fn longer_run(m: Regional, run: DateTime<Utc>) -> Option<DateTime<Utc>> {
    use chrono::Timelike;
    let own = m.max_lead_for_cycle(run.hour());
    (1..24)
        .map(|back| run - chrono::Duration::hours(back))
        .find(|r| m.max_lead_for_cycle(r.hour()) > own)
}

/// One lead's value at the point, in display units; `None` where the run does not have it.
async fn read_lead(
    http: &reqwest::Client,
    model: PointModel,
    run: DateTime<Utc>,
    lead: u16,
    r: &Resolved,
    (lon, lat): (f64, f64),
) -> anyhow::Result<Option<f32>> {
    let speed = |u: &wxdata::mrms::MrmsField, v: &wxdata::mrms::MrmsField| {
        let (u, v) = (u.sample_bilinear(lon, lat)?, v.sample_bilinear(lon, lat)?);
        Some(u.hypot(v) * MS_TO_KT)
    };
    Ok(match (model, r.vector) {
        (PointModel::Regional(m), false) => wxdata::hrrr::fetch_inventory_field(
            http,
            m,
            Some(run),
            u8::try_from(lead)?,
            &r.var,
            &r.level,
            r.kind,
        )
        .await?
        .field
        .sample_bilinear(lon, lat),
        (PointModel::Regional(m), true) => {
            let (_, _, u, v) = wxdata::hrrr::fetch_inventory_vector(
                http,
                m,
                Some(run),
                u8::try_from(lead)?,
                &r.level,
                r.kind,
            )
            .await?;
            speed(&u, &v)
        }
        (PointModel::Global(g), false) => wxdata::global::fetch_global_inventory_field(
            http,
            g,
            Some(run),
            lead,
            &r.var,
            &r.level,
            r.kind,
        )
        .await?
        .field
        .sample_bilinear(lon, lat),
        (PointModel::Global(g), true) => {
            let (_, u, v) = wxdata::global::fetch_global_inventory_vector(
                http,
                g,
                Some(run),
                lead,
                &r.level,
                r.kind,
            )
            .await?;
            speed(&u, &v)
        }
    })
}

/// A GDPS value in the unit the inventory's vetted quantity shows it in.
fn gdps_display(field: GlobalField, raw: f32) -> f32 {
    match field {
        GlobalField::Temp2m | GlobalField::Dewpoint2m => raw - 273.15,
        GlobalField::Mslp => raw * 0.01,
        GlobalField::Height500 => raw * 0.1,
        GlobalField::Wind10m => raw * MS_TO_KT,
        GlobalField::Precip => raw,
    }
}

impl HookEchoApp {
    /// Drain what the models' readings sent, and while the user has asked for them start one for
    /// each ticked model without one.
    pub(crate) fn sync_point_models(&mut self, ctx: &egui::Context) {
        let pm = &mut self.point_models;
        pm.absorb();
        if pm.changed {
            pm.changed = false;
            self.settings.point_models = pm.models.iter().map(|m| m.id().to_string()).collect();
            self.settings.point_product = match &pm.product {
                Product::Quick(q) => q.slug().to_string(),
                Product::Field { .. } => String::new(),
            };
            self.settings.point_table = pm.table;
            self.settings.point_low_data = pm.low;
            self.settings.point_sizes = pm.sizes.clone();
            self.settings.save();
        }
        self.sync_field_picker(ctx);
        let kept = &self.settings.forecast_places;
        let own = self.settings.markers.iter().map(|m| (m.lon, m.lat));
        let own = own.chain(kept.iter().map(|p| (p[0], p[1])));
        self.point_models
            .cache
            .set_saved(own.map(|(x, y)| super::point_forecast::point_key(x, y)));
        if self.point_models.kept.len() != kept.len() {
            self.point_models.kept = kept.iter().map(|p| (p[0], p[1])).collect();
        }
        let Some((lon, lat)) = self.forecast_at else {
            return;
        };
        if let Some(keep) = self.point_models.history.keep.take() {
            let here = super::point_forecast::point_key(lon, lat);
            let places = &mut self.settings.forecast_places;
            places.retain(|p| super::point_forecast::point_key(p[0], p[1]) != here);
            if keep {
                places.push([lon, lat]);
                let over = places.len().saturating_sub(MAX_PLACES);
                places.drain(..over);
            }
            self.point_models.kept.clear();
            self.settings.save();
        }
        if let Some((lon, lat)) = self.point_models.go.take() {
            self.fetch_point_forecast(lon, lat);
            return;
        }
        let pm = &mut self.point_models;
        let key = (
            super::point_forecast::point_key(lon, lat),
            pm.product.clone(),
        );
        if pm.key.as_ref() != Some(&key) {
            pm.lines.clear();
            pm.whole.clear();
            pm.history.stop();
            if pm.key.as_ref().is_some_and(|k| k.0 != key.0) {
                pm.verify.stop();
            }
            // Another product is more to read: on a metered link that is asked for again.
            if pm.metered || pm.key.as_ref().is_some_and(|k| k.0 != key.0) {
                pm.wanted = None;
            }
            pm.key = Some(key.clone());
            pm.at = Some((lon, lat));
            pm.tallies.clear();
        }
        pm.lines.retain(|m, _| pm.models.contains(m));
        let here = (key.0, (lon, lat), super::point_forecast::clock());
        if let Some(tally) = pm.runs.sync(&self.http, &self.spawner, ctx, here.2) {
            pm.tallies.push(tally);
        }
        pm.verify
            .sync(&self.http, &self.spawner, ctx, here.0, here.1, here.2);
        if let Some(ask) = pm.history.ask.take() {
            let line = read(&self.http, &self.spawner, ctx, ask);
            pm.tallies.push(line.tally.clone());
            pm.history.reading = Some(line);
        }
        let Some(wanted) = pm.wanted else {
            return;
        };
        let loading = pm.lines.values().any(|l| l.status == LineStatus::Loading);
        if !loading {
            pm.cache.save();
            if pm.renews && !pm.metered && pm.started.elapsed().as_secs() >= CACHE_SECS {
                pm.load(wanted);
            }
        }
        let now = super::point_forecast::clock();
        let window = (
            wanted.from(now),
            now + chrono::Duration::hours(wanted.hours()),
        );
        for m in pm.models.clone() {
            if pm.lines.contains_key(&m) || pm.waiting.contains(m.id()) {
                continue;
            }
            let small = match pm.way(m) {
                Way::Small(cut) => Some(cut),
                _ => None,
            };
            let why = (!m.covers(lon, lat))
                .then_some("outside its grid")
                .or_else(|| m.unreadable_here());
            if let Some(why) = why {
                pm.lines
                    .insert(m, Line::settled(LineStatus::NotOffered(why.into())));
                continue;
            }
            if pm.way(m) == Way::Ask {
                continue;
            }
            let ask = Ask {
                model: m,
                product: key.1.clone(),
                small,
                at: (lon, lat),
                window,
                step: wanted.step(),
                first: now - chrono::Duration::hours(1),
                known: pm.known(m, now),
                now,
                picked: pm.runs.picked(m),
                listed: pm.runs.of(m),
                have: pm
                    .cache
                    .runs(key.0, m, &key.1, small.is_some())
                    .into_iter()
                    .map(|(run, s)| (run, s.leads.keys().copied().collect()))
                    .collect(),
            };
            let line = read(&self.http, &self.spawner, ctx, ask);
            pm.tallies.push(line.tally.clone());
            pm.lines.insert(m, line);
        }
    }

    /// Read the picker's model inventory once per model.
    fn sync_field_picker(&mut self, ctx: &egui::Context) {
        use super::model_field::InventoryState;
        let p = &mut self.point_models.picker;
        if let Some(rx) = &p.rx {
            if let Ok(got) = rx.try_recv() {
                p.state = Some(got);
                p.rx = None;
            }
        }
        let Some(model) = p.model.filter(|_| p.open) else {
            return;
        };
        if p.state.as_ref().is_some_and(|(m, _)| *m == model) {
            return;
        }
        p.state = Some((model, InventoryState::Pending));
        let (tx, rx) = std::sync::mpsc::channel();
        p.rx = Some(rx);
        let http = self.http.clone();
        let ctx = ctx.clone();
        self.spawner.spawn(async move {
            let got = match model {
                PointModel::Regional(m) => {
                    wxdata::hrrr::fetch_inventory(&http, m, None, REF_LEAD as u8)
                        .await
                        .map(|(run, lead, fields)| (run, u16::from(lead), fields))
                }
                PointModel::Global(g) => {
                    wxdata::global::fetch_global_inventory(&http, g, None, REF_LEAD)
                        .await
                        .map(|(run, fields)| (run, REF_LEAD, fields))
                }
            };
            let state = match got {
                Ok((run, lead_h, fields)) => InventoryState::Ready {
                    run,
                    lead_h,
                    fields,
                },
                Err(e) => InventoryState::Failed(format!("{e:#}")),
            };
            let _ = tx.send((model, state));
            ctx.request_repaint();
        });
    }
}

/// Start reading what `ask` says; dropping the line stops it.
fn read(
    http: &reqwest::Client,
    spawner: &crate::rt::Spawner,
    ctx: &egui::Context,
    ask: Ask,
) -> Line {
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop, registration) = futures_util::future::AbortHandle::new_pair();
    let line = Line {
        rx: Some(rx),
        _stop: Stop(Some(stop)),
        ..Line::settled(LineStatus::Loading)
    };
    let job = read_line(http.clone(), ask, tx, ctx.clone());
    let fetch = wxdata::net::tallied(line.tally.clone(), job);
    spawner.spawn(async move {
        let _ = futures_util::future::Abortable::new(fetch, registration).await;
    });
    line
}

/// A distinct colour per model, stable across products.
pub(crate) fn model_color(m: PointModel) -> egui::Color32 {
    const COLORS: [[u8; 3]; 16] = [
        [102, 194, 255],
        [255, 160, 80],
        [120, 220, 130],
        [235, 110, 150],
        [190, 150, 255],
        [255, 220, 90],
        [90, 220, 210],
        [200, 200, 120],
        [255, 120, 100],
        [170, 230, 255],
        [150, 160, 255],
        [240, 240, 240],
        [255, 110, 220],
        [130, 200, 90],
        [230, 180, 140],
        [180, 120, 90],
    ];
    let i = ALL.iter().position(|x| *x == m).unwrap_or(0);
    let [r, g, b] = COLORS[i % COLORS.len()];
    egui::Color32::from_rgb(r, g, b)
}

/// Decimals a value in `unit` is shown with.
pub(super) fn decimals(unit: &str) -> usize {
    match unit {
        "g/kg" | "in" | "mm/h" | "km" | "mm" => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(var: &str, level: &str, timing: &str) -> Field {
        let line = format!("1:0:d=2026101212:{var}:{level}:{timing}:");
        wxdata::model_inventory::discover(&line)
            .into_iter()
            .next()
            .unwrap()
    }

    /// A common product is found by quantity, level and timing kind, under any of its names; a
    /// model without it is not given another field.
    #[test]
    fn a_product_is_matched_in_each_inventory_or_not_at_all() {
        let hrrr = vec![
            field("MSLMA", "mean sea level", "6 hour fcst"),
            field("TMP", "2 m above ground", "6 hour fcst"),
            field("APCP", "surface", "5-6 hour acc fcst"),
            field("APCP", "surface", "0-6 hour acc fcst"),
            field("UGRD", "10 m above ground", "6 hour fcst"),
            field("VGRD", "10 m above ground", "6 hour fcst"),
        ];
        let mslp = resolve(&Product::Quick(Quick::Mslp), &hrrr).unwrap();
        assert_eq!(mslp.var, "MSLMA");
        let precip = resolve(&Product::Quick(Quick::Precip), &hrrr).unwrap();
        assert_eq!(precip.kind, TimingKind::SinceRun(Stat::Accumulation));
        let wind = resolve(&Product::Quick(Quick::Wind10m), &hrrr).unwrap();
        assert!(wind.vector);
        assert_eq!(wind.level, "10 m above ground");
        assert!(resolve(&Product::Quick(Quick::Gust), &hrrr).is_none());
        // Only a 1 h bucket: not the total since the run began.
        let nbm = vec![field("APCP", "surface", "5-6 hour acc fcst")];
        assert!(resolve(&Product::Quick(Quick::Precip), &nbm).is_none());
        // A picked field matches the same quantity and level in another model.
        let picked = Product::Field {
            var: "TMP".into(),
            level: "2 m above ground".into(),
            kind: TimingKind::Instant,
            vector: false,
        };
        assert_eq!(resolve(&picked, &hrrr).unwrap().var, "TMP");
    }

    /// Leads land on the same valid hours in every model, within the span, on files it publishes.
    #[test]
    fn leads_line_up_on_valid_time_and_published_files() {
        let t = |h: i64| {
            DateTime::<Utc>::from_timestamp(1_791_763_200, 0).unwrap() + chrono::Duration::hours(h)
        };
        // A 12Z NAM run, read from 02Z the next day for three days, every 3 h of valid time.
        let nam = PointModel::Regional(Regional::Nam);
        let leads = nam.leads(t(12), t(38), t(38 + 72), 3);
        assert_eq!(leads.first(), Some(&27));
        assert!(leads.iter().all(|l| (12 + l) % 3 == 0));
        assert_eq!(leads.last(), Some(&84));
        // ECMWF past F+144 publishes every 6 h.
        let ec = PointModel::Global(GlobalModel::Ecmwf);
        let leads = ec.leads(t(0), t(0), t(240), 3);
        assert!(leads.contains(&144) && !leads.contains(&147) && leads.contains(&150));
        // The NBM has no analysis file.
        let nbm = PointModel::Regional(Regional::Nbm);
        assert_eq!(nbm.leads(t(0), t(0), t(3), 1), vec![1, 2, 3]);
        // NOMADS is asked every third hour at most.
        let hiresw = PointModel::Regional(Regional::HireswArw);
        assert_eq!(hiresw.leads(t(12), t(12), t(24), 1), vec![0, 3, 6, 9, 12]);
    }

    #[test]
    fn a_short_run_reaches_back_to_the_newest_long_one() {
        let t = |h: i64| {
            DateTime::<Utc>::from_timestamp(1_791_763_200, 0).unwrap() + chrono::Duration::hours(h)
        };
        assert_eq!(longer_run(Regional::Hrrr, t(19)), Some(t(18)));
        assert_eq!(longer_run(Regional::Hrrr, t(18)), None);
        assert_eq!(longer_run(Regional::Rap, t(1)), Some(t(-3)));
        assert_eq!(longer_run(Regional::Nam, t(18)), None);
    }

    #[test]
    fn a_saved_choice_comes_back() {
        let mut pm = PointModels::default();
        pm.restore(
            &["rap".into(), "gefs-mean".into(), "nonsense".into()],
            "gust",
        );
        assert_eq!(
            pm.models,
            vec![
                PointModel::Regional(Regional::Rap),
                PointModel::Global(GlobalModel::Gefs)
            ]
        );
        assert_eq!(pm.product, Product::Quick(Quick::Gust));
        for m in ALL {
            assert_eq!(PointModel::from_id(m.id()), Some(m), "{}", m.label());
        }
    }

    /// What one lead of each common product weighs in each model's newest files, live: the table
    /// in `section::measured`.
    /// `cargo test -p hookecho sizes_live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "network"]
    async fn sizes_live() {
        let http = reqwest::Client::new();
        for m in ALL.into_iter().filter(|m| m.has_inventory()) {
            let tally = Arc::new(wxdata::net::Tally::default());
            let ask = Ask {
                small: None,
                model: m,
                product: Product::default(),
                at: (0.0, 0.0),
                window: (Utc::now(), Utc::now()),
                step: 1,
                first: Utc::now(),
                known: None,
                now: Utc::now(),
                picked: None,
                listed: HashMap::new(),
                have: HashMap::new(),
            };
            let mut row = Vec::new();
            for q in Quick::ALL {
                let ask = Ask {
                    small: None,
                    product: Product::Quick(q),
                    have: HashMap::new(),
                    known: None,
                    now: Utc::now(),
                    picked: None,
                    listed: HashMap::new(),
                    ..ask
                };
                let found = wxdata::net::tallied(tally.clone(), find_run(&http, &ask)).await;
                let index = tally.bytes() / tally.requests().max(1);
                if let Ok(Found::Run(_, _, Some(n))) = found {
                    row.push(format!("(\"{}\", {})", q.slug(), (n + index) / 1000));
                }
            }
            println!("(\"{}\", &[{}]),", m.id(), row.join(", "));
        }
    }

    /// Every model's 2 m temperature at Oklahoma City over two days, live.
    /// `cargo test -p hookecho every_model_at_a_point_live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "network"]
    async fn every_model_at_a_point_live() {
        let ctx = egui::Context::default();
        let now = Utc::now();
        let (from, to) = (
            now - chrono::Duration::hours(3),
            now + chrono::Duration::hours(48),
        );
        for product in [
            Product::Quick(Quick::Temp2m),
            Product::Quick(Quick::Wind10m),
            Product::Quick(Quick::Precip),
        ] {
            for m in ALL {
                let (tx, rx) = std::sync::mpsc::channel();
                fetch_line(
                    reqwest::Client::new(),
                    m,
                    product.clone(),
                    (-97.52, 35.47),
                    (from, to),
                    6,
                    tx,
                    ctx.clone(),
                )
                .await;
                let mut line = Line {
                    rx: Some(rx),
                    ..Line::settled(LineStatus::Loading)
                };
                line.drain();
                let got: Vec<String> = line
                    .points
                    .iter()
                    .map(|(t, v)| {
                        format!(
                            "{}={}",
                            t.format("%d/%H"),
                            v.map_or("-".into(), |v| format!("{v:.1}"))
                        )
                    })
                    .collect();
                println!(
                    "{:?} {:<22} run {:?} {:?}: {}",
                    product,
                    m.label(),
                    line.run.map(|r| r.format("%d %HZ").to_string()),
                    line.status,
                    got.join(" ")
                );
            }
        }
    }

    /// The next six hours in low data from nothing: finding the run by its listing, and as it was
    /// done before, by asking the point service for hour 12 of one run after another.
    #[tokio::test]
    #[ignore = "network"]
    async fn finding_the_run_live() {
        let at = (-97.44, 35.18);
        let http = reqwest::Client::new();
        let now = Utc::now();
        println!("at {now}");
        for (model, cut) in [ALL[0], ALL[1], ALL[12]].map(|m| (m, m.cut().unwrap())) {
            let window = (
                now - chrono::Duration::hours(1),
                now + chrono::Duration::hours(6),
            );
            let product = Product::Quick(Quick::Temp2m);
            let names = small_names(&product, cut);
            let tally = Arc::new(wxdata::net::Tally::default());
            let start = Instant::now();
            let old = wxdata::net::tallied(tally.clone(), async {
                for run in cut.cycles(now).take(4) {
                    if read_small(&http, cut, run, REF_LEAD, &names, at)
                        .await
                        .is_err()
                    {
                        continue;
                    }
                    let leads = model.leads(run, window.0, window.1, 1);
                    let mut first = None;
                    let mut n = 0;
                    for l in &leads {
                        n += usize::from(read_small(&http, cut, run, *l, &names, at).await.is_ok());
                        first = first.or(Some(start.elapsed().as_secs_f32()));
                    }
                    return Some((run, n, leads.len(), first));
                }
                None
            });
            println!(
                "{} before: {:?}, {} requests, {} bytes",
                model.label(),
                old.await,
                tally.requests(),
                tally.bytes()
            );
            let ask = Ask {
                model,
                product,
                small: Some(cut),
                at,
                window,
                step: 1,
                first: window.0,
                known: None,
                now: Utc::now(),
                picked: None,
                listed: HashMap::new(),
                have: HashMap::new(),
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let tally = Arc::new(wxdata::net::Tally::default());
            let start = Instant::now();
            let ctx = egui::Context::default();
            let job = wxdata::net::tallied(tally.clone(), read_line(http.clone(), ask, tx, ctx));
            let watch = std::thread::spawn(move || {
                let (mut run, mut first, mut n, mut of) = (None, None, 0, 0);
                for m in rx {
                    match m {
                        LineMsg::Run(r, k) => (run, of) = (Some(r), k),
                        LineMsg::Points(p) => {
                            n += p.iter().filter(|p| p.1.is_some()).count();
                            first = first.or(Some(start.elapsed().as_secs_f32()));
                        }
                        LineMsg::Why(w) | LineMsg::Failed(w) => println!("  {w}"),
                        _ => {}
                    }
                }
                (run, n, of, first)
            });
            job.await;
            println!(
                "{} now: {:?}, {} requests, {} bytes",
                model.label(),
                watch.join().unwrap(),
                tally.requests(),
                tally.bytes()
            );
        }
    }

    /// The same place, product, runs and hours by both ways of reading: bytes, and seconds to the
    /// first value and the last.
    #[tokio::test]
    #[ignore = "network"]
    async fn small_against_whole_live() {
        let at = (-97.44, 35.18);
        for (model, cut) in [ALL[0], ALL[1], ALL[12]].map(|m| (m, m.cut().unwrap())) {
            let run = cut.cycles(Utc::now()).nth(2).unwrap();
            let window = (
                run + chrono::Duration::hours(6),
                run + chrono::Duration::hours(11),
            );
            for small in [Some(cut), None] {
                let product = Product::Quick(Quick::Temp2m);
                let ask = Ask {
                    model,
                    product: product.clone(),
                    small,
                    at,
                    window,
                    step: 1,
                    first: window.0,
                    known: Some((run, Some(small_names(&product, cut)))),
                    now: Utc::now(),
                    picked: None,
                    listed: HashMap::new(),
                    have: HashMap::new(),
                };
                let (tx, rx) = std::sync::mpsc::channel();
                let tally = Arc::new(wxdata::net::Tally::default());
                let start = Instant::now();
                let (http, ctx) = (reqwest::Client::new(), egui::Context::default());
                let job = wxdata::net::tallied(tally.clone(), read_line(http, ask, tx, ctx));
                let watch = std::thread::spawn(move || {
                    let mut first = None;
                    let mut got = Vec::new();
                    while let Ok(m) = rx.recv() {
                        if let LineMsg::Points(p) = m {
                            first.get_or_insert(start.elapsed().as_secs_f32());
                            got.extend(p.into_iter().filter_map(|(_, v)| v));
                        }
                    }
                    (first, got)
                });
                job.await;
                let all = start.elapsed().as_secs_f32();
                let (first, got) = watch.join().unwrap();
                println!(
                    "MEASURED {} {run} {}: {} bytes, {} requests, first {:.1} s, all {all:.1} s, {got:.1?}",
                    model.label(),
                    if small.is_some() { "small" } else { "whole" },
                    tally.bytes(),
                    tally.requests(),
                    first.unwrap_or(f32::NAN),
                );
                assert_eq!(got.len(), 6);
            }
        }
    }
}

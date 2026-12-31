//! Two runs of one model at one valid time, in one pane: the selected run, another, or the one
//! minus the other. The model controls are not touched, so ending it is the way back.

use super::model_context::request_for;
use super::*;
use crate::fielddiff::{DiffField, GlobalFieldKind};
use crate::model_browser::{format_lead, BModel, Engine, Product, Selection};
use wxdata::field::DataStamp;
use wxdata::mrms::MrmsField;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum RunView {
    Selected,
    Other,
    Difference,
}

/// A pane's comparison. It holds only while the model and the run picked are still the ones it
/// was started with; product and lead may change under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunCompare {
    model: BModel,
    /// The run menu's own choice, `None` for "Latest".
    picked: Option<DateTime<Utc>>,
    /// The run that choice meant when the comparison began. A newer one posting does not move it.
    pub run: DateTime<Utc>,
    pub other: DateTime<Utc>,
    pub view: RunView,
}

/// A pane's comparison in a saved workspace: the runs by name, so it opens as it was even when
/// one of them has gone since. What is gone is then said to be.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SavedRunCompare {
    schema: u8,
    reference: DateTime<Utc>,
    compare: Option<RunCompare>,
    before: Option<crate::model_pane::ModelControls>,
}

impl SavedRunCompare {
    pub fn of(v: &crate::view::MapView) -> Option<Self> {
        Some(Self {
            schema: 1,
            reference: v.run_reference?,
            compare: v.run_compare,
            before: v.run_before.as_deref().cloned(),
        })
    }

    /// Put it back on a pane whose model controls are already in place.
    pub fn restore(self, v: &mut crate::view::MapView) {
        let model = v.models.model_sel.model;
        if self.schema != 1
            || self.before.as_ref().is_some_and(|b| !b.valid())
            || self
                .compare
                .is_some_and(|c| c.other != self.reference || c.model != model || c.run == c.other)
        {
            return;
        }
        v.run_reference = Some(self.reference);
        v.run_before = self.before.map(Box::new);
        // "Latest" would be another run by now.
        v.run_compare = self.compare.map(|c| RunCompare {
            picked: Some(c.run),
            ..c
        });
        if let Some(c) = self.compare {
            let lead = v.models.lead_min();
            v.models.model_run = Some(c.run);
            v.models.set_lead(lead, Utc::now());
        }
    }
}

/// Exactly what is compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RunPair {
    sel: Selection,
    mixed: bool,
    depth: u8,
    pub run: DateTime<Utc>,
    pub other: DateTime<Utc>,
    /// The selected run's lead.
    lead_min: u16,
}

pub(crate) fn run_name(r: DateTime<Utc>, beside: DateTime<Utc>) -> String {
    if r.date_naive() == beside.date_naive() {
        r.format("%HZ").to_string()
    } else {
        r.format("%HZ %d %b").to_string()
    }
}

impl RunPair {
    pub fn valid(self) -> DateTime<Utc> {
        self.run + chrono::Duration::minutes(i64::from(self.lead_min))
    }

    pub fn layer(self) -> crate::render::FieldLayer {
        self.sel.layer()
    }

    pub fn names(self) -> (String, String) {
        (
            run_name(self.run, self.other),
            run_name(self.other, self.run),
        )
    }

    /// The lead at which `run` reaches this valid time, or why it does not.
    pub fn lead_of(self, run: DateTime<Utc>) -> Result<u16, String> {
        super::run_browser::lead_at(self.sel.model, run, self.valid())
    }

    /// The ordinary request for one side: the same one its own run would make by itself.
    pub fn side(self, run: DateTime<Utc>) -> Result<ModelRequest, String> {
        let lead = self.lead_of(run)?;
        let mut m = crate::model_pane::ModelControls {
            model_sel: self.sel,
            model_run: Some(run),
            env_cape_ml: self.mixed,
            env_srh_km: self.depth,
            ..Default::default()
        };
        m.apply_engine(self.sel);
        m.set_lead(lead, run);
        request_for(&m, self.layer(), None, run).ok_or_else(|| "has no such field".into())
    }

    /// Why the two may not be subtracted, whatever their files say.
    pub fn refused(self) -> Option<&'static str> {
        let from_start = match (self.sel.product, self.sel.model) {
            (Product::Snowfall | Product::UpdraftHelicity, _) => true,
            // Total precipitation since the run began. The GFS and GEFS have precipitable water
            // here, which is of the moment.
            (Product::Moisture, BModel::Gfs | BModel::GefsMean) => false,
            (Product::Moisture, _) => true,
            _ => false,
        };
        from_start.then_some(
            "This adds up from each run's own start, so the two cover different hours. \
             No difference is drawn.",
        )
    }

    /// The stamps and grids themselves: same source, product and level, valid time and cells.
    pub fn check(
        self,
        (a, grid_a): (&DataStamp, &MrmsField),
        (b, grid_b): (&DataStamp, &MrmsField),
    ) -> Result<(), &'static str> {
        let at = self.valid();
        if a.source_id != b.source_id {
            Err("The two came from different models.")
        } else if a.product_id != b.product_id {
            Err("The two are different fields or heights.")
        } else if [a.valid_time, b.valid_time, grid_a.time, grid_b.time] != [at; 4] {
            Err("The two are not valid at the same time.")
        } else if a.run_time != Some(self.run) || b.run_time != Some(self.other) {
            Err("The files are not from these two runs.")
        } else if !super::model_field::same_lattice(grid_a, grid_b) {
            Err("The two are on different grids.")
        } else {
            Ok(())
        }
    }

    /// Native units to shown ones, the shown unit, full scale, and what counts as no change.
    pub fn scale(self, temp: crate::settings::TempUnit) -> (f32, &'static str, f32, f32) {
        let of = |f: DiffField| {
            let (range, dead) = f.range();
            (f.input_scale(), f.units(), range, dead)
        };
        let global = |k| of(DiffField::Global(k));
        match self.sel.product {
            Product::Cape => of(DiffField::RunToRunCape),
            Product::Srh => of(DiffField::Srh),
            Product::Smoke => (1e9, "µg/m³", 50.0, 5.0),
            Product::ThunderChance => (1.0, "%", 50.0, 5.0),
            Product::Temp2m | Product::Dewpoint2m => {
                let (s, unit, range, dead) = global(GlobalFieldKind::Temp2m);
                match temp {
                    crate::settings::TempUnit::Fahrenheit => (s * 1.8, "°F", 10.0, 1.0),
                    _ => (s, unit, range, dead),
                }
            }
            Product::Wind10m => global(GlobalFieldKind::Wind10m),
            Product::Mslp => global(GlobalFieldKind::Mslp),
            Product::Height500 => global(GlobalFieldKind::Height500),
            Product::Moisture => global(GlobalFieldKind::Precip),
            _ => of(DiffField::Reflectivity),
        }
    }

    pub fn upload(
        self,
        f: &MrmsField,
        temp: crate::settings::TempUnit,
    ) -> crate::render::MrmsUpload {
        let (scale, _, range, dead) = self.scale(temp);
        field_index_upload(
            f,
            |v| crate::fielddiff::diff_index(v * scale, range),
            crate::fielddiff::diverging_lut(range, dead),
        )
    }

    fn product_id(self) -> String {
        format!("{} run difference", self.sel.slug())
    }

    pub fn accepts(self, stamp: &DataStamp) -> bool {
        stamp.product_id == self.product_id()
            && stamp.run_time == Some(self.run)
            && stamp.valid_time == self.valid()
    }

    pub fn description(self) -> String {
        let (a, b) = self.names();
        format!(
            "{} / {}; run {a} beside run {b}; valid {} UTC",
            self.sel.model.label(),
            self.sel.product.label(),
            self.valid().format("%Y-%m-%d %H:%M")
        )
    }
}

/// The strip on the map was tapped: the pane it is on.
const FLIP: &str = "flip_compared_runs";

/// Where pane `idx`'s strip was drawn, and when.
fn strip_id(idx: usize) -> egui::Id {
    egui::Id::new(("compared_runs_strip", idx))
}

/// Whether `at` is on a pane's comparison strip: a tap there is not a tap on the map.
pub(super) fn on_strip(ctx: &egui::Context, idx: usize, at: egui::Pos2) -> bool {
    let now = ctx.input(|i| i.time);
    ctx.data(|d| d.get_temp::<(f64, egui::Rect)>(strip_id(idx)))
        .is_some_and(|(t, r)| now - t < 0.5 && r.contains(at))
}

/// A difference being worked out off the UI thread.
pub(super) type Working = (RunPair, std::sync::mpsc::Receiver<MrmsField>);

/// `a - b`, cell by cell. A hole in either is a hole.
fn subtract(a: &MrmsField, b: &MrmsField) -> MrmsField {
    let mut out = a.clone();
    for (x, y) in out.values.iter_mut().zip(&b.values) {
        *x = if x.is_finite() && y.is_finite() {
            *x - *y
        } else {
            f32::NAN
        };
    }
    out
}

/// A failure without the address it asked.
pub(super) fn brief(e: &str) -> String {
    if e.contains("404") {
        return "not published (HTTP 404)".into();
    }
    let e = e.split(" for url").next().unwrap_or(e);
    e.chars().take(80).collect()
}

/// How far along one view of a comparison is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CompareState {
    Ready,
    Loading,
    Unavailable(String),
}

/// What the model panel needs of it.
#[derive(Default)]
pub(crate) struct CompareInput {
    pub on: Option<(RunCompare, RunPair, CompareState)>,
    /// The pane's own scale: unit and full range.
    pub scale: (&'static str, f32),
    /// Other runs at this valid time, nearest first, and the lead each would have.
    pub choices: Vec<(DateTime<Utc>, Result<u16, String>)>,
    /// Why nothing can be compared, when nothing can.
    pub why_not: Option<&'static str>,
}

impl HookEchoApp {
    /// Pane `idx`'s comparison, while it still stands.
    pub(crate) fn run_compare(&self, idx: usize) -> Option<(RunCompare, RunPair)> {
        let v = self.views.get(idx)?;
        let c = v.run_compare?;
        let m = &v.models;
        (m.model_sel.model == c.model
            && m.model_run == c.picked
            && v.model_restore_raw.is_none()
            && v.fields_on.contains(&m.model_sel.layer()))
        .then(|| (c, self.run_pair(idx, c.run, c.other)))
    }

    fn run_pair(&self, idx: usize, run: DateTime<Utc>, other: DateTime<Utc>) -> RunPair {
        let m = &self.views[idx].models;
        RunPair {
            sel: m.model_sel,
            mixed: m.env_cape_ml,
            depth: m.env_srh_km,
            run,
            other,
            lead_min: m.lead_min(),
        }
    }

    /// What pane `idx` draws in `layer` because of its comparison. A side that does not reach the
    /// time is the pair itself, which is never ready: nothing is drawn in its place.
    pub(super) fn compared_request(
        &self,
        idx: usize,
        layer: crate::render::FieldLayer,
    ) -> Option<ModelRequest> {
        let (c, pair) = self.run_compare(idx)?;
        (pair.layer() == layer).then(|| {
            match c.view {
                RunView::Selected => pair.side(pair.run),
                RunView::Other => pair.side(pair.other),
                RunView::Difference => Err(String::new()),
            }
            .unwrap_or(ModelRequest::RunPair(pair))
        })
    }

    /// Both runs' files, for as long as they are compared: turning from one to the other is then
    /// not a wait.
    pub(super) fn compared_sides(&self, idx: usize) -> Vec<ModelRequest> {
        self.run_compare(idx).map_or_else(Vec::new, |(_, p)| {
            [p.run, p.other]
                .into_iter()
                .filter_map(|r| p.side(r).ok())
                .collect()
        })
    }

    fn side_state(&self, pair: RunPair, run: DateTime<Utc>) -> CompareState {
        let (a, b) = pair.names();
        let name = if run == pair.run { a } else { b };
        let request = match pair.side(run) {
            Ok(r) => r,
            Err(why) => return CompareState::Unavailable(format!("The {name} run {why}.")),
        };
        if self
            .model_fields
            .get(&request)
            .is_some_and(|s| s.state.model_ready(request))
        {
            return CompareState::Ready;
        }
        match self.acquisition.health(&RequestLane::Model(request)) {
            h if h.fetching => CompareState::Loading,
            SourceHealth { error: Some(e), .. } => {
                let lead = pair.lead_of(run).map(format_lead).unwrap_or_default();
                CompareState::Unavailable(format!("{name} {lead}: {}.", brief(&e)))
            }
            _ => CompareState::Loading,
        }
    }

    fn side_field(
        &self,
        pair: RunPair,
        run: DateTime<Utc>,
    ) -> Option<(&wxdata::field::DataStamp, &MrmsField)> {
        let request = pair.side(run).ok()?;
        let state = &self.model_fields.get(&request)?.state;
        state
            .model_ready(request)
            .then_some((state.stamp.as_ref()?, state.grid.as_ref()?))
    }

    pub(crate) fn compare_state(&self, c: RunCompare, pair: RunPair) -> CompareState {
        match c.view {
            RunView::Selected => return self.side_state(pair, pair.run),
            RunView::Other => return self.side_state(pair, pair.other),
            RunView::Difference => {}
        }
        if let Some(why) = pair.refused() {
            return CompareState::Unavailable(why.into());
        }
        for run in [pair.run, pair.other] {
            match self.side_state(pair, run) {
                CompareState::Ready => {}
                not => return not,
            }
        }
        let sides = self
            .side_field(pair, pair.run)
            .zip(self.side_field(pair, pair.other));
        match sides.map(|(a, b)| pair.check(a, b)) {
            Some(Err(why)) => CompareState::Unavailable(why.into()),
            Some(Ok(())) if self.run_difference(pair).is_some() => CompareState::Ready,
            _ => CompareState::Loading,
        }
    }

    /// The finished difference.
    pub(crate) fn run_difference(&self, pair: RunPair) -> Option<&MrmsField> {
        let request = ModelRequest::RunPair(pair);
        let state = &self.model_fields.get(&request)?.state;
        state
            .model_ready(request)
            .then_some(state.grid.as_ref())
            .flatten()
    }

    /// Compare the active pane's run with another, or stop.
    pub(crate) fn set_run_compare(&mut self, other: Option<DateTime<Utc>>) {
        let idx = self.active;
        let now = self.run_compare(idx);
        let Some(other) = other else {
            self.end_run_compare(idx);
            return;
        };
        let Some(run) = self.compare_base(idx).filter(|r| *r != other) else {
            return;
        };
        let pair = self.run_pair(idx, run, other);
        self.keep_controls(idx);
        self.views[idx].run_reference = Some(other);
        let picked = self.views[idx].models.model_run;
        if now.is_none() && picked.is_none() {
            self.adopt_latest(idx, pair);
        }
        self.views[idx].run_compare = Some(RunCompare {
            model: pair.sel.model,
            picked,
            run,
            other,
            view: match now {
                Some((c, _)) => c.view,
                None if pair.refused().is_some() => RunView::Other,
                None => RunView::Difference,
            },
        });
    }

    fn keep_controls(&mut self, idx: usize) {
        let v = &mut self.views[idx];
        if v.run_before.is_none() {
            v.run_before = Some(Box::new(v.models.clone()));
        }
    }

    /// Back to the pane as it was before a run was kept beside it.
    fn end_run_compare(&mut self, idx: usize) {
        let v = &mut self.views[idx];
        v.run_compare = None;
        v.run_reference = None;
        if let Some(before) = v.run_before.take() {
            if before.model_sel.model == v.models.model_sel.model {
                let layer = v.models.model_sel.layer();
                if before.model_sel.layer() != layer && v.fields_on.remove(&layer) {
                    v.fields_on.insert(before.model_sel.layer());
                }
                v.models = *before;
            }
        }
    }

    /// Keep `run` as the reference; the next run picked is compared with it.
    pub(super) fn pin_run(&mut self, run: DateTime<Utc>) {
        let idx = self.active;
        self.keep_controls(idx);
        let v = &mut self.views[idx];
        v.run_compare = None;
        v.run_reference = Some(run);
        v.models.model_run = Some(run);
    }

    /// Pick the active pane's run. A reference stays where it is and is compared with the new
    /// one.
    pub(super) fn set_model_run(&mut self, next: Option<DateTime<Utc>>) {
        let idx = self.active;
        let view = self.run_compare(idx).map(|(c, _)| c.view);
        let lead = self.model_lead_min();
        let shown = self.compare_base(idx);
        let lead = if self.settings.model_keep_valid || self.views[idx].run_reference.is_some() {
            super::palette_apply::aligned_lead(shown, None, lead, next)
        } else {
            lead
        };
        let v = &mut self.views[idx];
        v.models.model_run = next;
        v.run_compare = None;
        self.set_model_lead_min(lead);
        self.resume_run_compare(idx, view);
    }

    /// With a reference kept and another run on the map, the two are compared.
    fn resume_run_compare(&mut self, idx: usize, view: Option<RunView>) {
        let v = &self.views[idx];
        let (Some(other), None) = (v.run_reference, v.run_compare) else {
            return;
        };
        let Some(run) = self.compare_base(idx).filter(|r| *r != other) else {
            return;
        };
        let pair = self.run_pair(idx, run, other);
        self.views[idx].run_compare = Some(RunCompare {
            model: pair.sel.model,
            picked: self.views[idx].models.model_run,
            run,
            other,
            view: match view {
                Some(view) => view,
                None if pair.refused().is_some() => RunView::Other,
                None => RunView::Difference,
            },
        });
    }

    /// The two runs in turn, without the difference between them.
    pub(crate) fn flip_run(&mut self) {
        let Some((c, _)) = self.run_compare(self.active) else {
            return;
        };
        self.set_run_view(match c.view {
            RunView::Other => RunView::Selected,
            _ => RunView::Other,
        });
    }

    /// The runs a step may turn to next, at the time on the map.
    pub(super) fn neighbour_requests(&self) -> Vec<ModelRequest> {
        let idx = self.active;
        self.neighbour_runs()
            .into_iter()
            .filter_map(|r| self.run_pair(idx, self.compare_base(idx)?, r).side(r).ok())
            .collect()
    }

    pub(crate) fn set_run_view(&mut self, view: RunView) {
        if let Some(c) = &mut self.views[self.active].run_compare {
            c.view = view;
        }
    }

    /// The run the pane shows: the one picked, or the one "Latest" brought.
    pub(super) fn compare_base(&self, idx: usize) -> Option<DateTime<Utc>> {
        if let Some((c, _)) = self.run_compare(idx) {
            return Some(c.run);
        }
        let v = &self.views[idx];
        let layer = v.models.model_sel.layer();
        if !v.fields_on.contains(&layer) {
            return None;
        }
        v.models.model_run.or_else(|| {
            self.model_field_ready_for(idx, layer)
                .then(|| self.field_state_for(idx, layer)?.stamp.as_ref()?.run_time)
                .flatten()
        })
    }

    /// The latest run's field is already here: do not ask for the same file under its name.
    fn adopt_latest(&mut self, idx: usize, pair: RunPair) {
        let Some(latest) = self.selected_model_request_for(idx, pair.layer()) else {
            return;
        };
        let Ok(named) = pair.side(pair.run) else {
            return;
        };
        let Some((stamp, grid)) = self.model_fields.get(&latest).and_then(|s| {
            s.state
                .model_ready(latest)
                .then(|| Some((s.state.stamp.clone()?, s.state.grid.clone()?)))?
        }) else {
            return;
        };
        if self
            .model_fields
            .get(&named)
            .is_some_and(|s| s.state.model_ready(named))
            || !named.accepts(&stamp)
        {
            return;
        }
        let upload = self.model_upload(named, &grid);
        let state = &mut self.model_fields.ensure(named).state;
        state.begin_model(named, Instant::now());
        state.stage_model(named, wxdata::field::Stamped { data: grid, stamp }, upload);
    }

    /// Work out the differences panes show, off the UI thread, one at a time.
    pub(super) fn sync_run_differences(&mut self, ctx: &egui::Context) {
        self.poll_run_inventory(ctx);
        if let Some(idx) = ctx.data_mut(|d| d.remove_temp::<usize>(egui::Id::new(FLIP))) {
            self.active = idx.min(self.views.len() - 1);
            self.flip_run();
        }
        for idx in 0..self.views.len() {
            let v = &self.views[idx];
            // Another model, or the layer off: nothing is left to compare.
            let model = v.models.model_sel.model;
            if v.run_before
                .as_ref()
                .is_some_and(|b| b.model_sel.model != model)
                || !v.fields_on.contains(&v.models.model_sel.layer())
            {
                let v = &mut self.views[idx];
                v.run_reference = None;
                v.run_before = None;
            }
            if self.run_compare(idx).is_none() {
                self.views[idx].run_compare = None;
                self.resume_run_compare(idx, None);
            }
        }
        if let Some((pair, rx)) = &self.run_difference_rx {
            let pair = *pair;
            match rx.try_recv() {
                Ok(grid) => {
                    self.run_difference_rx = None;
                    self.stage_difference(pair, grid);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.run_difference_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
            }
        }
        let next = (0..self.views.len()).find_map(|idx| {
            let (c, pair) = self.run_compare(idx)?;
            if c.view != RunView::Difference
                || pair.refused().is_some()
                || self.run_difference(pair).is_some()
            {
                return None;
            }
            let (a, b) = (
                self.side_field(pair, pair.run)?,
                self.side_field(pair, pair.other)?,
            );
            pair.check(a, b).ok()?;
            Some((pair, a.1.clone(), b.1.clone()))
        });
        if let Some((pair, a, b)) = next {
            let (tx, rx) = std::sync::mpsc::channel();
            self.run_difference_rx = Some((pair, rx));
            let ctx = ctx.clone();
            self.spawner.spawn_blocking(move || {
                let _ = tx.send(subtract(&a, &b));
                ctx.request_repaint();
            });
        }
    }

    fn stage_difference(&mut self, pair: RunPair, grid: MrmsField) {
        let request = ModelRequest::RunPair(pair);
        if !self.wanted_model_requests().contains(&request) {
            return;
        }
        let stamp = DataStamp {
            source_id: pair.sel.model.label().into(),
            product_id: pair.product_id(),
            issue_time: None,
            run_time: Some(pair.run),
            valid_time: pair.valid(),
            received_time: Utc::now(),
            source_latency: None,
            is_forecast: true,
            is_derived: true,
            quality: wxdata::field::QualitySummary::Unknown,
            grid: None,
        };
        let upload = self.model_upload(request, &grid);
        let state = &mut self.model_fields.ensure(request).state;
        state.begin_model(request, Instant::now());
        state.stage_model(
            request,
            wxdata::field::Stamped { data: grid, stamp },
            upload,
        );
    }

    pub(crate) fn compare_input(&self, idx: usize) -> CompareInput {
        let v = &self.views[idx];
        let model = v.models.model_sel.model;
        let base = self.compare_base(idx);
        let on = self
            .run_compare(idx)
            .map(|(c, p)| (c, p, self.compare_state(c, p)));
        let why_not = if matches!(model.engine(), Engine::Analysis) {
            Some("An analysis has one run for each hour, so there is no second one to compare.")
        } else if !v.fields_on.contains(&v.models.model_sel.layer()) {
            Some("Put a product on the map to compare its runs.")
        } else if base.is_none() {
            Some("Waiting for the run on the map.")
        } else {
            None
        };
        let mut choices = Vec::new();
        let mut scale = ("", 0.0);
        if let (Some(run), None) = (base, why_not) {
            let mut runs = model.runs_around(Some(run), Utc::now(), model.run_list_len());
            runs.retain(|r| *r != run);
            // The nearest first, and of two as near, the one before.
            runs.sort_by_key(|r| ((run - *r).num_minutes().abs(), *r > run));
            let of = |other| self.run_pair(idx, run, other);
            choices = runs.iter().map(|r| (*r, of(*r).lead_of(*r))).collect();
            let (_, unit, range, _) = of(run).scale(self.settings.temp_unit);
            scale = (unit, range);
        }
        CompareInput {
            on,
            scale,
            choices,
            why_not,
        }
    }

    /// Says on the map itself which run is shown, or that a difference is. `false` when pane
    /// `idx` shows the run its own controls name.
    pub(super) fn paint_run_compare(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        prect: egui::Rect,
        idx: usize,
    ) -> bool {
        let Some((c, pair)) = self.run_compare(idx) else {
            return false;
        };
        let (a, b) = pair.names();
        let valid = crate::timefmt::fmt_date_clock(pair.valid(), self.active_tz());
        let what = format!(
            "{} {}",
            pair.sel.model.label().to_uppercase(),
            pair.sel.product.label()
        );
        let state = self.compare_state(c, pair);
        let diff = c.view == RunView::Difference;
        let text = match (&state, diff) {
            (CompareState::Unavailable(why), true) => format!("NO COMPARISON — {why}"),
            (CompareState::Unavailable(why), false) => format!("NOTHING SHOWN — {why}"),
            (CompareState::Loading, true) => format!("Comparing {a} and {b}…"),
            (CompareState::Loading, false) => {
                let run = if c.view == RunView::Other { &b } else { &a };
                format!("Loading the {run} run…")
            }
            (CompareState::Ready, true) => {
                format!("DIFFERENCE {a} − {b} — {what} forecast — valid {valid}")
            }
            (CompareState::Ready, false) => {
                let (name, run) = match c.view {
                    RunView::Other => ("REFERENCE RUN", &b),
                    _ => ("RUN", &a),
                };
                format!("{name} {run} — {what} forecast, NOT OBSERVED — valid {valid}")
            }
        };
        let for_reader = format!("{text}. Turns to the other run");
        let font = egui::FontId::proportional(13.0);
        let pad = egui::vec2(10.0, 4.0);
        let (wrap, center_x, top) = self.forecast_strip(ui, prect);
        let wrap = wrap.min(prect.width() - 28.0);
        let galley = painter.layout(text, font, egui::Color32::BLACK, wrap);
        let scale =
            (diff && state == CompareState::Ready).then(|| pair.scale(self.settings.temp_unit));
        let bar_h = if scale.is_some() { 26.0 } else { 0.0 };
        let size = egui::vec2(
            galley
                .size()
                .x
                .max(if scale.is_some() { 170.0 } else { 0.0 }),
            galley.size().y + bar_h,
        ) + pad * 2.0;
        // Beside a control column in a narrow pane there is less room than the scale needs.
        let edge = prect.right() - 4.0 - size.x;
        let left = (center_x - size.x / 2.0).min(edge).max(prect.left() + 4.0);
        let mut rect = egui::Rect::from_min_size(egui::pos2(left, top), size);
        // Never over the point being read.
        if let Some((_, lon, lat)) = self.layer_probe_pin.filter(|(pane, ..)| *pane == idx) {
            let world = crate::render::mercator::lonlat_to_world(lon, lat);
            let (x, y) = self.views[idx]
                .camera
                .world_to_screen(world, (prect.width(), prect.height()));
            let point = prect.left_top() + egui::vec2(x, y);
            if rect.expand(16.0).contains(point) {
                let up = if crate::platform::phone_layout() {
                    160.0
                } else {
                    70.0
                };
                rect = rect.translate(egui::vec2(0.0, prect.bottom() - up - rect.bottom()));
            }
        }
        self.note_forecast_strip(ui.ctx(), idx, rect.bottom());
        // A tap turns to the other run: quicker than the panel's own buttons.
        let hit = rect.expand2(egui::vec2(0.0, ((48.0 - rect.height()) / 2.0).max(0.0)));
        let id = ui.id().with(("compared runs", idx));
        let now = ui.input(|i| i.time);
        ui.data_mut(|d| d.insert_temp(strip_id(idx), (now, hit)));
        use crate::ui::a11y::Named as _;
        if ui
            .interact(hit, id, egui::Sense::click())
            .named(&for_reader)
            .clicked()
        {
            ui.data_mut(|d| d.insert_temp(egui::Id::new(FLIP), idx));
        }
        let fill = match state {
            CompareState::Unavailable(_) => egui::Color32::from_rgb(255, 150, 110),
            _ => egui::Color32::from_rgb(160, 215, 255),
        };
        painter.rect_filled(rect, 4.0, fill);
        let under = rect.top() + pad.y + galley.size().y;
        painter.galley(rect.min + pad, galley, egui::Color32::BLACK);
        if let Some((_, unit, range, dead)) = scale {
            let lut = crate::fielddiff::diverging_lut(range, dead);
            let bar = egui::Rect::from_min_max(
                egui::pos2(rect.left() + pad.x, under + 2.0),
                egui::pos2(rect.right() - pad.x, under + 10.0),
            );
            painter.rect_filled(bar, 0.0, egui::Color32::from_gray(30));
            let n = 60;
            let w = bar.width() / n as f32;
            for i in 0..n {
                let v = ((i as f32 + 0.5) / n as f32 * 2.0 - 1.0) * range;
                let k = crate::fielddiff::diff_index(v, range) as usize * 4;
                painter.rect_filled(
                    egui::Rect::from_min_size(
                        bar.left_top() + egui::vec2(i as f32 * w, 0.0),
                        egui::vec2(w + 0.5, bar.height()),
                    ),
                    0.0,
                    egui::Color32::from_rgba_unmultiplied(
                        lut[k],
                        lut[k + 1],
                        lut[k + 2],
                        lut[k + 3],
                    ),
                );
            }
            let small = egui::FontId::proportional(11.0);
            for (x, align, t) in [
                (
                    bar.left(),
                    egui::Align2::LEFT_TOP,
                    format!("−{range:.0} {unit}"),
                ),
                (bar.center().x, egui::Align2::CENTER_TOP, "same".into()),
                (
                    bar.right(),
                    egui::Align2::RIGHT_TOP,
                    format!("+{range:.0} {unit}"),
                ),
            ] {
                let at = egui::pos2(x, bar.bottom() + 1.0);
                painter.text(at, align, t, small.clone(), egui::Color32::BLACK);
            }
        }
        true
    }

    /// Whether the probe has a row for `layer` in pane `idx`: a field, or two runs' difference.
    pub(super) fn probe_reads(&self, idx: usize, layer: crate::render::FieldLayer) -> bool {
        self.field_state_for(idx, layer)
            .is_some_and(|state| state.grid.is_some())
            || matches!(
                self.compared_request(idx, layer),
                Some(ModelRequest::RunPair(_))
            )
    }

    /// Both runs at a point, whichever of them is on the map: each value with its run and lead,
    /// the change where there is one, and the time they share.
    pub(super) fn run_compare_reading(
        &self,
        idx: usize,
        layer: crate::render::FieldLayer,
        lon: f64,
        lat: f64,
    ) -> Option<String> {
        let (_, pair) = self.run_compare(idx).filter(|(_, p)| p.layer() == layer)?;
        let (a, b) = pair.names();
        let raw = |run| {
            self.side_field(pair, run)?
                .1
                .sample_bilinear(lon, lat)
                .filter(|v| v.is_finite())
        };
        let one = |name: &str, run| {
            let lead = pair.lead_of(run).map(format_lead).unwrap_or_else(|why| why);
            let value = match self.side_state(pair, run) {
                CompareState::Ready => raw(run)
                    .and_then(|v| self.probe_field_value(layer, v))
                    .unwrap_or_else(|| "no value here".into()),
                CompareState::Loading => "loading".into(),
                CompareState::Unavailable(_) => "not available".into(),
            };
            format!("{name} {lead}: {value}")
        };
        let (scale, unit, ..) = pair.scale(self.settings.temp_unit);
        let change = match (raw(pair.run), raw(pair.other)) {
            _ if pair.refused().is_some() => "no change: different hours".into(),
            (Some(x), Some(y)) => format!("change {:+.1} {unit}", (x - y) * scale),
            _ => "no change to give".into(),
        };
        Some(format!(
            "{}\n{}\n{change} ({a} − {b})\nboth valid {}, {}",
            one(&a, pair.run),
            one(&b, pair.other),
            crate::timefmt::fmt_date_clock(pair.valid(), self.active_tz()),
            pair.valid().format("%H:%MZ"),
        ))
    }

    /// The probe's reading of a pane that shows a difference or nothing: never a plain value.
    pub(super) fn run_compare_probe(
        &self,
        idx: usize,
        layer: crate::render::FieldLayer,
        lon: f64,
        lat: f64,
    ) -> Option<crate::ui::cursor_probe::ProbeRow> {
        let Some(ModelRequest::RunPair(pair)) = self.compared_request(idx, layer) else {
            return None;
        };
        let (a, b) = pair.names();
        let (scale, unit, ..) = pair.scale(self.settings.temp_unit);
        Some(crate::ui::cursor_probe::ProbeRow {
            pane: idx,
            source: format!("{} {a} − {b}", pair.sel.model.label()),
            product: format!("{} difference", pair.sel.product.label()),
            time: Some(pair.valid()),
            value: self
                .run_difference(pair)
                .and_then(|g| g.sample_bilinear(lon, lat))
                .filter(|v| v.is_finite())
                .map(|v| format!("{:+.1} {unit}", v * scale)),
            folded: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(d: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, d, h, 0, 0).unwrap()
    }

    fn pair(model: BModel, product: Product, run: u32, other: u32, lead_h: u16) -> RunPair {
        RunPair {
            sel: Selection { model, product },
            mixed: false,
            depth: 3,
            run: at(12, run),
            other: at(12, other),
            lead_min: lead_h * 60,
        }
    }

    #[test]
    fn a_run_is_offered_only_where_its_own_cycle_reaches() {
        let p = pair(BModel::Hrrr, Product::Reflectivity, 12, 11, 6);
        assert_eq!(p.lead_of(at(12, 12)), Ok(360));
        assert_eq!(p.lead_of(at(12, 11)), Ok(420));
        assert_eq!(p.lead_of(at(12, 19)).unwrap_err(), "starts after this time");
        // 12Z goes to 48 hours and 13Z to 18, so F+20 of the one is past the end of the other.
        let far = pair(BModel::Hrrr, Product::Reflectivity, 12, 13, 24);
        assert_eq!(far.lead_of(at(12, 13)).unwrap_err(), "ends at F+18h");
        assert_eq!(far.lead_of(at(12, 6)), Ok(30 * 60));
        // The quarter hours stay quarter hours.
        let mut sub = pair(BModel::Hrrr15, Product::Reflectivity, 12, 11, 0);
        sub.lead_min = 45;
        assert_eq!(sub.lead_of(at(12, 11)), Ok(105));
        assert_eq!(
            sub.side(at(12, 11)).unwrap(),
            ModelRequest::Subhourly(105, Some(at(12, 11)))
        );
        // The GFS is three-hourly out there.
        let g = pair(BModel::Gfs, Product::Temp2m, 12, 6, 12);
        assert_eq!(g.lead_of(at(12, 6)), Ok(18 * 60));
    }

    #[test]
    fn totals_since_the_start_of_a_run_are_never_subtracted() {
        let refused = |m, p| pair(m, p, 12, 6, 6).refused().is_some();
        assert!(refused(BModel::Hrrr, Product::Snowfall));
        assert!(refused(BModel::Hrrr, Product::UpdraftHelicity));
        assert!(refused(BModel::Ecmwf, Product::Moisture));
        assert!(!refused(BModel::Gfs, Product::Moisture));
        assert!(!refused(BModel::Nbm, Product::ThunderChance));
        assert!(!refused(BModel::Hrrr, Product::Reflectivity));
    }

    #[test]
    fn a_pair_that_disagrees_in_any_way_is_refused() {
        let p = pair(BModel::Hrrr, Product::Cape, 12, 11, 6);
        let stamp = |run| DataStamp {
            source_id: "HRRR".into(),
            product_id: "CAPE:surface".into(),
            issue_time: None,
            run_time: Some(run),
            valid_time: p.valid(),
            received_time: p.valid(),
            source_latency: None,
            is_forecast: true,
            is_derived: false,
            quality: wxdata::field::QualitySummary::Unknown,
            grid: None,
        };
        let grid = MrmsField {
            values: vec![1500.0, 200.0, f32::NAN, 3.0],
            nx: 2,
            ny: 2,
            lon_west: -98.0,
            lon_east: -96.0,
            lat_north: 36.0,
            lat_south: 34.0,
            time: p.valid(),
        };
        let (a, b) = (stamp(p.run), stamp(p.other));
        let check = |b: &DataStamp, g: &MrmsField| p.check((&a, &grid), (b, g));
        assert_eq!(check(&b, &grid), Ok(()));
        let with = |f: &dyn Fn(&mut DataStamp)| {
            let mut b = b.clone();
            f(&mut b);
            check(&b, &grid)
        };
        assert!(with(&|b| b.product_id = "CAPE:90-0 mb above ground".into()).is_err());
        assert!(with(&|b| b.source_id = "RAP".into()).is_err());
        assert!(with(&|b| b.valid_time += chrono::Duration::hours(1)).is_err());
        assert!(with(&|b| b.run_time = Some(p.run)).is_err());
        let mut other = grid.clone();
        other.lon_east = -95.0;
        assert!(check(&b, &other).is_err());
        other = grid.clone();
        other.time += chrono::Duration::hours(1);
        assert!(check(&b, &other).is_err());
        // Signed, and a hole stays a hole.
        let mut low = grid.clone();
        low.values = vec![1000.0, 500.0, 1.0, 3.0];
        let d = subtract(&grid, &low).values;
        assert_eq!((d[0], d[1], d[3]), (500.0, -300.0, 0.0));
        assert!(d[2].is_nan());
    }

    #[test]
    fn a_failure_is_told_without_its_address() {
        assert_eq!(
            brief("HTTP status client error (404 Not Found) for url (https://x/y?lat=1)"),
            "not published (HTTP 404)"
        );
        assert_eq!(
            brief("HTTP status server error (503) for url (https://x)"),
            "HTTP status server error (503)"
        );
    }
}

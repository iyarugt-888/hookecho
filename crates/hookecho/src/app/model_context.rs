//! Request-owned model identity. Displayed metadata is never reconstructed from a later picker.

use super::models::archive_run;
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ModelRequest {
    Reflectivity(wxdata::hrrr::Model, u8, Option<DateTime<Utc>>),
    Subhourly(u16, Option<DateTime<Utc>>),
    Environment(
        crate::render::FieldLayer,
        wxdata::hrrr::Model,
        bool,
        u8,
        u8,
        Option<DateTime<Utc>>,
    ),
    RegionalProduct(crate::render::FieldLayer, u8, Option<DateTime<Utc>>),
    Global(
        crate::render::FieldLayer,
        wxdata::global::GlobalModel,
        wxdata::global::GlobalField,
        u16,
        Option<DateTime<Utc>>,
    ),
    Analysis(crate::render::FieldLayer, Option<DateTime<Utc>>),
    /// A field from a regional model's inventory (M5.3) at a forecast hour, from a pinned run.
    Discovered(super::model_field::FieldPick, u16, Option<DateTime<Utc>>),
    /// Two runs of one model beside each other: worked out here from their own fields, never
    /// fetched (`run_compare`).
    RunPair(super::run_compare::RunPair),
}

pub(super) const MODEL_LAYERS: [crate::render::FieldLayer; 22] = {
    use crate::render::FieldLayer as L;
    [
        L::Hrrr,
        L::Cape,
        L::Srh,
        L::UpdraftHelicity,
        L::Smoke,
        L::Snowfall,
        L::ThunderProb,
        L::GlobalMslp,
        L::GlobalHeight500,
        L::GlobalTemp2m,
        L::GlobalDewpoint2m,
        L::GlobalWind10m,
        L::GlobalPrecip,
        L::ModelField,
        L::RtmaTemp2m,
        L::RtmaDewpoint2m,
        L::RtmaWind10m,
        L::RtmaGust10m,
        L::RtmaVisibility,
        L::RtmaCeiling,
        L::RtmaMslp,
        L::RtmaPrecip1h,
    ]
};

impl ModelRequest {
    /// Why this build cannot read the request's model, if it cannot (the browser build's JPEG
    /// 2000 and NOMADS models; `model_browser::regional_unreadable_here`). A workspace saved on
    /// the desktop can still carry one of them into the browser.
    pub(super) fn unreadable_here(self) -> Option<&'static str> {
        use crate::model_browser::{global_unreadable_here, regional_unreadable_here};
        match self {
            Self::Reflectivity(m, ..) | Self::Environment(_, m, ..) => regional_unreadable_here(m),
            Self::Global(_, g, ..) => global_unreadable_here(g),
            Self::Discovered(pick, ..) => pick
                .model
                .unreadable_here()
                .or_else(|| pick.minus.and_then(|m| m.unreadable_here())),
            Self::Subhourly(..)
            | Self::RegionalProduct(..)
            | Self::Analysis(..)
            | Self::RunPair(_) => None,
        }
    }

    pub(super) fn description(self) -> String {
        use crate::render::FieldLayer as L;
        let (source, product, minutes, run) = match self {
            Self::RunPair(pair) => return pair.description(),
            Self::Reflectivity(model, hour, run) => (
                model.label(),
                "Composite reflectivity".into(),
                i64::from(hour) * 60,
                run,
            ),
            Self::Subhourly(minutes, run) => (
                crate::model_browser::BModel::Hrrr15.label(),
                "Composite reflectivity".into(),
                i64::from(minutes),
                run,
            ),
            Self::Environment(layer, model, mixed, depth, hour, run) => (
                model.label(),
                match layer {
                    L::Cape if mixed => "Mixed-layer CAPE".into(),
                    L::Cape => "Surface CAPE".into(),
                    _ => format!("0–{depth} km SRH"),
                },
                i64::from(hour) * 60,
                run,
            ),
            Self::RegionalProduct(layer, hour, run) => (
                if layer == L::ThunderProb {
                    "NBM"
                } else {
                    "HRRR"
                },
                match layer {
                    L::UpdraftHelicity => "Updraft helicity swath",
                    L::Smoke => "Near-surface smoke",
                    L::Snowfall => "Accumulated snowfall",
                    L::ThunderProb => "Thunder probability",
                    _ => "Regional product",
                }
                .into(),
                i64::from(if matches!(layer, L::UpdraftHelicity | L::ThunderProb) {
                    hour.max(1)
                } else {
                    hour
                }) * 60,
                run,
            ),
            Self::Global(_, model, field, hour, run) => (
                model.label(),
                field.label().into(),
                i64::from(hour) * 60,
                run,
            ),
            Self::Discovered(pick, hour, run) => (
                super::model_field::model_label(pick.model),
                pick.label(),
                i64::from(hour) * 60,
                run,
            ),
            Self::Analysis(layer, hour) => {
                return format!(
                    "RTMA/URMA / {}; {}",
                    rtma_field(layer).map_or("Analysis", |field| field.label()),
                    hour.map(|time| format!("analysis {} UTC", time.format("%Y-%m-%d %H:%M")))
                        .unwrap_or_else(|| "latest analysis requested".into())
                )
            }
        };
        format!(
            "{source} / {product}; lead {minutes} min; {}",
            run.map(|time| format!("run {} UTC", time.format("%Y-%m-%d %H:%M")))
                .unwrap_or_else(|| "latest available run requested".into())
        )
    }
    #[cfg(test)]
    pub(super) fn current(self, selected: Option<Self>, requested: Option<Self>) -> bool {
        selected == Some(self) && requested == Some(self)
    }
    pub(super) fn from_source(source: &OverlaySource) -> Option<Self> {
        Some(match *source {
            OverlaySource::Hrrr(model, lead, run) => Self::Reflectivity(model, lead, run),
            OverlaySource::HrrrSub(lead, run) => Self::Subhourly(lead, run),
            OverlaySource::Env(layer, model, ml, depth, lead, run) => {
                Self::Environment(layer, model, ml, depth, lead, run)
            }
            OverlaySource::HrrrLayer(layer, lead, run) => Self::RegionalProduct(layer, lead, run),
            OverlaySource::Global(layer, model, field, lead, run) => {
                Self::Global(layer, model, field, lead, run)
            }
            OverlaySource::Rtma(layer, hour) => Self::Analysis(layer, hour),
            OverlaySource::ModelField(pick, lead, run) => Self::Discovered(pick, lead, run),
            _ => return None,
        })
    }

    pub(super) fn accepts_message(self, msg: &OverlayMsg) -> bool {
        match msg {
            OverlayMsg::StampedField(layer, field) => {
                *layer == self.layer()
                    && self.accepts(&field.stamp)
                    && field.data.time == field.stamp.valid_time
            }
            // Only a wind pick's request takes a wind, and only on the speed grid's lattice.
            OverlayMsg::VectorField(field, uv) => {
                matches!(self, Self::Discovered(pick, ..) if pick.vector)
                    && self.accepts(&field.stamp)
                    && field.data.time == field.stamp.valid_time
                    && super::model_field::same_lattice(&uv.0, &field.data)
                    && super::model_field::same_lattice(&uv.1, &field.data)
            }
            _ => false,
        }
    }

    pub(super) fn source(self) -> OverlaySource {
        match self {
            Self::Reflectivity(model, lead, run) => OverlaySource::Hrrr(model, lead, run),
            Self::Subhourly(lead, run) => OverlaySource::HrrrSub(lead, run),
            Self::Environment(layer, model, ml, depth, lead, run) => {
                OverlaySource::Env(layer, model, ml, depth, lead, run)
            }
            Self::RegionalProduct(layer, lead, run) => OverlaySource::HrrrLayer(layer, lead, run),
            Self::Global(layer, model, field, lead, run) => {
                OverlaySource::Global(layer, model, field, lead, run)
            }
            Self::Analysis(layer, hour) => OverlaySource::Rtma(layer, hour),
            Self::Discovered(pick, lead, run) => OverlaySource::ModelField(pick, lead, run),
            Self::RunPair(_) => unreachable!("a pair of runs is not a file"),
        }
    }

    /// The run asked for by name, and the lead.
    pub(super) fn run(self) -> Option<DateTime<Utc>> {
        match self {
            Self::Reflectivity(_, _, run)
            | Self::Subhourly(_, run)
            | Self::Environment(.., run)
            | Self::RegionalProduct(_, _, run)
            | Self::Global(.., run)
            | Self::Discovered(_, _, run)
            | Self::Analysis(_, run) => run,
            Self::RunPair(pair) => Some(pair.run),
        }
    }

    pub(super) fn lead_min(self) -> Option<u16> {
        match self {
            Self::Subhourly(m, _) => Some(m),
            Self::Reflectivity(_, h, _)
            | Self::Environment(.., h, _)
            | Self::RegionalProduct(_, h, _) => Some(u16::from(h) * 60),
            Self::Global(.., h, _) | Self::Discovered(_, h, _) => Some(h * 60),
            Self::Analysis(..) | Self::RunPair(_) => None,
        }
    }

    /// "Composite reflectivity".
    pub(super) fn product_name(self) -> String {
        let all = self.description();
        let what = all.split(';').next().unwrap_or(&all);
        what.split_once(" / ").map_or(what, |(_, p)| p).to_string()
    }

    pub(super) fn layer(self) -> crate::render::FieldLayer {
        match self {
            Self::Reflectivity(..) | Self::Subhourly(..) => crate::render::FieldLayer::Hrrr,
            Self::Discovered(..) => crate::render::FieldLayer::ModelField,
            Self::RunPair(pair) => pair.layer(),
            Self::Environment(layer, ..)
            | Self::RegionalProduct(layer, ..)
            | Self::Global(layer, ..)
            | Self::Analysis(layer, ..) => layer,
        }
    }

    pub(super) fn accepts(self, stamp: &wxdata::field::DataStamp) -> bool {
        use crate::render::FieldLayer as L;
        use wxdata::model::ModelField as F;
        let (source, product, lead, requested_run) = match self {
            Self::RunPair(pair) => return pair.accepts(stamp),
            Self::Reflectivity(model, hour, run) => (
                model.label(),
                "Composite reflectivity".into(),
                i64::from(hour) * 60,
                run,
            ),
            Self::Subhourly(minutes, run) => (
                crate::model_browser::BModel::Hrrr15.label(),
                "Composite reflectivity".into(),
                i64::from(minutes),
                run,
            ),
            Self::Environment(layer, model, mixed, depth, hour, run) => {
                let field = match layer {
                    L::Cape if mixed => F::MixedLayerCape,
                    L::Cape => F::SurfaceCape,
                    L::Srh if depth == 1 => F::Srh1km,
                    L::Srh => F::Srh3km,
                    _ => return false,
                };
                let Some(key) = field.grib(model) else {
                    return false;
                };
                (
                    model.label(),
                    format!("{}:{}", key.var, key.level),
                    i64::from(hour) * 60,
                    run,
                )
            }
            Self::RegionalProduct(layer, hour, run) => {
                let (source, hour) = match layer {
                    L::ThunderProb => ("NBM", hour.max(1)),
                    L::UpdraftHelicity => ("HRRR", hour.max(1)),
                    L::Smoke | L::Snowfall => ("HRRR", hour),
                    _ => return false,
                };
                (source, layer.slug().into(), i64::from(hour) * 60, run)
            }
            Self::Global(_, model, field, hour, run) => (
                model.label(),
                field.slug().into(),
                i64::from(hour) * 60,
                run,
            ),
            Self::Discovered(pick, hour, run) => (
                pick.model.source_id(),
                pick.product_id(),
                i64::from(hour) * 60,
                run,
            ),
            Self::Analysis(layer, hour) => {
                let Some(field) = rtma_field(layer) else {
                    return false;
                };
                if ![
                    wxdata::rtma::AnalysisKind::Rtma.label(),
                    wxdata::rtma::AnalysisKind::Urma.label(),
                ]
                .contains(&stamp.source_id.as_str())
                    || stamp.product_id != field.slug()
                {
                    return false;
                }
                return stamp.run_time.is_some_and(|actual| {
                    hour.is_none_or(|selected| selected == actual) && stamp.valid_time == actual
                });
            }
        };
        stamp.source_id == source
            && stamp.product_id == product
            && stamp.run_time.is_some_and(|run| {
                requested_run.is_none_or(|selected| selected == run)
                    && run
                        .checked_add_signed(chrono::Duration::minutes(lead))
                        .is_some_and(|valid| stamp.valid_time == valid)
            })
    }
}

/// Health describes the selected request; retained previous data is explicitly historical.
pub(super) fn model_health(
    request: ModelRequest,
    state: Option<&FieldState>,
    mut health: SourceHealth,
) -> SourceHealth {
    let description = request.description();
    health.source = description.split(';').next().unwrap_or(&description).into();
    health.details.push(("Selected model request", description));
    let requested = state.is_some_and(|state| state.model_requested == Some(request));
    let ready = state.is_some_and(|state| state.model_ready(request));
    if !requested {
        health.fetching = false;
        health.last_attempt = None;
        health.last_success = None;
        health.last_failure = None;
        health.error = None;
        health.recent_outcomes = None;
    }
    if ready {
        health.latest_valid_time = state
            .and_then(|state| state.stamp.as_ref())
            .map(|stamp| stamp.valid_time);
    } else {
        health.latest_valid_time = None;
        health.cache_state = CacheState::Empty;
        if let Some(stamp) = state.and_then(|state| state.stamp.as_ref()) {
            health.details.push((
                "Previous model field",
                format!(
                    "{} / {}; run {}; valid {} UTC. Unavailable for the selected request.",
                    stamp.source_id,
                    stamp.product_id,
                    stamp
                        .run_time
                        .map(|time| time.format("%Y-%m-%d %H:%M UTC").to_string())
                        .unwrap_or_else(|| "unknown".into()),
                    stamp.valid_time.format("%Y-%m-%d %H:%M")
                ),
            ));
        }
    }
    health
}

pub(super) fn rtma_field(layer: crate::render::FieldLayer) -> Option<wxdata::rtma::RtmaField> {
    use crate::render::FieldLayer as L;
    use wxdata::rtma::RtmaField as F;
    Some(match layer {
        L::RtmaTemp2m => F::Temp2m,
        L::RtmaDewpoint2m => F::Dewpoint2m,
        L::RtmaWind10m => F::Wind10m,
        L::RtmaGust10m => F::Gust10m,
        L::RtmaVisibility => F::Visibility,
        L::RtmaCeiling => F::Ceiling,
        L::RtmaMslp => F::Mslp,
        L::RtmaPrecip1h => F::Precip1h,
        _ => return None,
    })
}

pub(super) fn request_for(
    models: &crate::model_pane::ModelControls,
    layer: crate::render::FieldLayer,
    target: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<ModelRequest> {
    use chrono::Timelike;
    let pinned_regional = |model: wxdata::hrrr::Model| {
        let cycle = model.def().cycle_hours;
        models
            .model_run
            .filter(|run| run.hour() % cycle == 0)
            .or_else(|| archive_run(target?, now, cycle))
    };
    let pinned_global = || {
        models
            .model_run
            .filter(|run| run.hour() % 6 == 0)
            .or_else(|| archive_run(target?, now, 6))
    };
    use crate::render::FieldLayer as L;
    use wxdata::global::GlobalField as G;
    if layer == L::ModelField {
        use super::model_field::InventorySource;
        let pick = models.field.as_ref()?.pick();
        let run = match pick.model {
            InventorySource::Regional(m) => pinned_regional(m),
            InventorySource::Gfs | InventorySource::Ecmwf => pinned_global(),
        };
        return Some(ModelRequest::Discovered(pick, pick.model.lead(models), run));
    }
    Some(match layer {
        L::Hrrr => {
            let run = pinned_regional(models.refl_model);
            if models.hrrr_subhourly {
                ModelRequest::Subhourly(models.hrrr_fcst_min, run)
            } else {
                ModelRequest::Reflectivity(models.refl_model, models.hrrr_fcst_hour, run)
            }
        }
        L::Cape | L::Srh => ModelRequest::Environment(
            layer,
            models.env_model,
            models.env_cape_ml,
            models.env_srh_km,
            models.hrrr_fcst_hour,
            pinned_regional(models.env_model),
        ),
        L::UpdraftHelicity | L::Smoke | L::Snowfall | L::ThunderProb => {
            ModelRequest::RegionalProduct(
                layer,
                models.hrrr_fcst_hour,
                pinned_regional(if layer == L::ThunderProb {
                    wxdata::hrrr::Model::Nbm
                } else {
                    wxdata::hrrr::Model::Hrrr
                }),
            )
        }
        L::GlobalMslp
        | L::GlobalHeight500
        | L::GlobalTemp2m
        | L::GlobalDewpoint2m
        | L::GlobalWind10m
        | L::GlobalPrecip => {
            let field = match layer {
                L::GlobalMslp => G::Mslp,
                L::GlobalHeight500 => G::Height500,
                L::GlobalTemp2m => G::Temp2m,
                L::GlobalDewpoint2m => G::Dewpoint2m,
                L::GlobalWind10m => G::Wind10m,
                _ => G::Precip,
            };
            ModelRequest::Global(
                layer,
                models.global_model,
                field,
                models.global_fcst_hour,
                pinned_global(),
            )
        }
        L::RtmaTemp2m
        | L::RtmaDewpoint2m
        | L::RtmaWind10m
        | L::RtmaGust10m
        | L::RtmaVisibility
        | L::RtmaCeiling
        | L::RtmaMslp
        | L::RtmaPrecip1h => ModelRequest::Analysis(
            layer,
            if models.model_sel.model == crate::model_browser::BModel::Rtma {
                models.model_run
            } else {
                None
            },
        ),
        _ => return None,
    })
}

impl HookEchoApp {
    pub(super) fn selected_model_request(
        &self,
        layer: crate::render::FieldLayer,
    ) -> Option<ModelRequest> {
        self.selected_model_request_for(self.active, layer)
    }
    pub(super) fn selected_model_request_for(
        &self,
        idx: usize,
        layer: crate::render::FieldLayer,
    ) -> Option<ModelRequest> {
        if let Some(saved) = self.pinned_model(idx, layer) {
            return Some(saved);
        }
        if let Some(shown) = self.compared_request(idx, layer) {
            return Some(shown);
        }
        request_for(
            &self.views.get(idx)?.models,
            layer,
            self.model_target_time(idx),
            Utc::now(),
        )
    }

    pub(crate) fn model_field_ready(&self, layer: crate::render::FieldLayer) -> bool {
        self.model_field_ready_for(self.active, layer)
    }
    pub(crate) fn model_field_ready_for(
        &self,
        idx: usize,
        layer: crate::render::FieldLayer,
    ) -> bool {
        if self
            .views
            .get(idx)
            .is_none_or(|v| v.model_restore_raw.is_some())
            && MODEL_LAYERS.contains(&layer)
        {
            return false;
        }
        self.selected_model_request_for(idx, layer)
            .is_none_or(|request| {
                self.model_fields
                    .get(&request)
                    .is_some_and(|slot| slot.state.model_ready(request))
            })
    }
    pub(super) fn field_state_for(
        &self,
        idx: usize,
        layer: crate::render::FieldLayer,
    ) -> Option<&FieldState> {
        if let Some(request) = self.selected_model_request_for(idx, layer) {
            // A difference is no value of the field: only what asks for one gets it
            // (`run_difference`).
            self.model_fields
                .get(&request)
                .filter(|_| !matches!(request, ModelRequest::RunPair(_)))
                .map(|slot| &slot.state)
        } else if let Some(request) = self.selected_mrms_context_for(idx, layer) {
            self.mrms_fields.get(&request).map(|slot| &slot.state)
        } else if layer == crate::render::FieldLayer::UserColumn {
            // Each pane's column product is its own build (roadmaps/radar-analysis R2).
            self.column_pane_state(idx)
        } else if let Some(request) = self.goes_pane_request(idx, layer) {
            // A pane on its own GOES request reads its own field, never the active pane's.
            self.goes_panes
                .get(&request)
                .filter(|slot| slot.ready(request))
                .map(|slot| &slot.state)
        } else if mrms_context::is_mrms(layer)
            || (goes_context::is_goes(layer) && !self.goes_ready_for(idx, layer))
        {
            None
        } else {
            self.fields.get(&layer)
        }
    }
    pub(super) fn model_target_time(&self, idx: usize) -> Option<DateTime<Utc>> {
        // A snapshot keeps its own, whatever scan the radar has come to.
        if let Some(t) = self.exact().and_then(|r| r.clock(idx)) {
            return Some(t);
        }
        // The pane's own time group's clock (M5.1): never another group's. A pane with time
        // linking off resolves its own archive playhead.
        analysis_target_time(
            &self.views.get(idx)?.timeline,
            self.linked_archive_time_for(idx),
        )
    }
    pub(super) fn wanted_model_requests(&self) -> std::collections::HashSet<ModelRequest> {
        self.views
            .iter()
            .enumerate()
            .flat_map(|(idx, view)| {
                view.fields_on.iter().filter_map(move |layer| {
                    if view.model_restore_raw.is_none() {
                        self.selected_model_request_for(idx, *layer)
                    } else {
                        None
                    }
                })
            })
            .chain((0..self.views.len()).flat_map(|idx| self.compared_sides(idx)))
            .collect()
    }
    // Speculation never appears in the active source list. Only the active forecast
    // may prefetch, and visible pane requests get the first network slots.
    pub(super) fn model_prefetch(&self) -> Vec<ModelRequest> {
        if self.settings.battery_saver
            || !crate::platform::activity::is_active()
            || self.views.get(self.active).is_none()
            || !self.model_timeline_active()
        {
            return Vec::new();
        }
        let v = &self.views[self.active];
        if !v.models.model_sel.model.has_lead() || v.model_restore_raw.is_some() {
            return Vec::new();
        }
        let now = Utc::now();
        let range = super::models::scrub_range(v, now);
        let layer = v.models.model_sel.layer();
        let target = self.model_target_time(self.active);
        let mut controls = v.models.clone();
        let mut out = self.neighbour_requests();
        // Two runs side by side are load enough: only the next run to turn to is read ahead.
        if v.run_reference.is_none() {
            out.extend(
                prefetch_leads(range, controls.lead_min())
                    .into_iter()
                    .filter_map(|lead| {
                        controls.set_lead(lead, now);
                        request_for(&controls, layer, target, now)
                    }),
            );
        }
        out
    }

    pub(super) fn schedule_model_fields(&mut self, ctx: &egui::Context) {
        self.sync_run_differences(ctx);
        let now = Instant::now();
        let cap = self.field_texture_cap();
        let visible = self.wanted_model_requests();
        let mut wanted = visible.clone();
        let mut upcoming = Vec::new();
        if !visible.is_empty()
            && visible.iter().all(|r| {
                matches!(r, ModelRequest::RunPair(_))
                    || self
                        .model_fields
                        .get(r)
                        .is_some_and(|slot| slot.state.model_ready(*r))
            })
        {
            for request in self.model_prefetch() {
                if wanted.insert(request) {
                    upcoming.push(request);
                    // Only one speculative cache miss at a time. A successful delivery
                    // or a change in selection schedules another pass.
                    if self
                        .model_fields
                        .get(&request)
                        .is_none_or(|x| !x.state.model_ready(request))
                    {
                        break;
                    }
                }
            }
        }
        for request in self.acquisition.cancel_unwanted_models(&wanted) {
            if let Some(slot) = self.model_fields.get_mut(&request) {
                slot.state.last_fetch = None;
            }
        }
        self.model_fields.reconcile(&wanted, now);
        for request in visible.into_iter().chain(upcoming) {
            let state = &mut self.model_fields.ensure(request).state;
            if matches!(request, ModelRequest::RunPair(_)) {
                continue;
            }
            if state.model_due(
                request,
                std::time::Duration::from_secs(field_refresh_secs(request.layer())),
                now,
            ) {
                state.begin_model(request, now);
                self.acquisition.spawn_model(ctx, request, cap);
            }
        }
        for (request, texture) in self.model_fields.take_dropped() {
            self.acquisition.reset(&RequestLane::Model(request));
            self.model_drop_textures.push(texture);
        }
    }
}

fn prefetch_leads(range: crate::model_browser::LeadRange, lead: u16) -> Vec<u16> {
    let lead = range.clamp(lead);
    let mut forward = lead;
    let mut back = lead;
    let mut out = Vec::with_capacity(4);
    for _ in 0..2 {
        for (cursor, later) in [(&mut forward, true), (&mut back, false)] {
            let next = range.neighbour(*cursor, later);
            if next != *cursor {
                out.push(next);
                *cursor = next;
            }
        }
    }
    out
}

/// Preserve a deferred archive seek while its radar listing loads. A missing listing must not
/// silently redirect analysis fields to latest.
pub(super) fn analysis_target_time(
    timeline: &crate::timeline::Timeline,
    linked: Option<DateTime<Utc>>,
) -> Option<DateTime<Utc>> {
    linked.or_else(|| {
        if timeline.following || timeline.forecast_hour().is_some() {
            None
        } else {
            timeline
                .seek_target
                .or_else(|| timeline.current().and_then(|id| id.date_time()))
        }
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::render::{FieldLayer as L, MrmsUpload};
    use wxdata::global::{GlobalField as F, GlobalModel as G};
    use wxdata::hrrr::Model as M;

    #[test]
    fn prefetch_uses_distinct_published_leads_even_at_a_cadence_change() {
        let range = crate::model_browser::LeadRange {
            min: 0,
            max: 540,
            step: 60,
            coarse: Some((180, 180)),
        };
        assert_eq!(prefetch_leads(range, 180), [360, 120, 540, 60]);
        assert_eq!(prefetch_leads(range, 0), [60, 120]);
        assert_eq!(prefetch_leads(range, 540), [360, 180]);
    }

    /// The requests a browser could not read are only refused there: on the desktop every
    /// model, and a difference against one, is still asked for.
    #[test]
    fn unreadable_requests_are_refused_only_where_they_cannot_be_read() {
        let rap = ModelRequest::Reflectivity(M::Rap, 3, None);
        let gdps = ModelRequest::Global(L::GlobalTemp2m, G::Gdps, F::Temp2m, 6, None);
        assert!(crate::model_browser::regional_unreadable_in_browser(M::Rap).is_some());
        assert!(crate::model_browser::global_unreadable_in_browser(G::Gdps).is_some());
        #[cfg(not(target_arch = "wasm32"))]
        {
            assert_eq!(rap.unreadable_here(), None);
            assert_eq!(gdps.unreadable_here(), None);
        }
        #[cfg(target_arch = "wasm32")]
        {
            assert!(rap.unreadable_here().is_some() && gdps.unreadable_here().is_some());
        }
    }

    #[test]
    fn model_pane_request_resolver_separates_runs_with_the_same_valid_time() {
        use crate::model_browser::{BModel, Product, Selection};
        let now = Utc::now();
        let a_run = run();
        let mut controls = crate::model_pane::ModelControls {
            model_sel: Selection {
                model: BModel::Gfs,
                product: Product::Temp2m,
            },
            model_run: Some(a_run),
            global_fcst_hour: 6,
            ..Default::default()
        };
        // Runs in the fixtures lie on a six-hour boundary.
        use chrono::Timelike;
        controls.model_run = Some(
            a_run
                .with_hour(12)
                .unwrap()
                .with_minute(0)
                .unwrap()
                .with_second(0)
                .unwrap(),
        );
        let first = request_for(&controls, L::GlobalTemp2m, None, now).unwrap();
        controls.model_run = controls.model_run.map(|r| r - chrono::Duration::hours(6));
        controls.global_fcst_hour = 12;
        let second = request_for(&controls, L::GlobalTemp2m, None, now).unwrap();
        assert_ne!(
            first, second,
            "matching valid times do not make different cycles interchangeable"
        );
        // The discovered-field layer asks for nothing until a field is picked.
        assert_eq!(request_for(&controls, L::ModelField, None, now), None);
        controls.field = Some(super::super::model_field::SavedFieldPick {
            model: super::super::model_field::InventorySource::Regional(M::Hrrr),
            var: "TMP".into(),
            level: "500 mb".into(),
            kind: wxdata::model_inventory::TimingKind::Instant,
            vector: false,
            minus: None,
        });
        let requests = MODEL_LAYERS.map(|layer| request_for(&controls, layer, None, now).unwrap());
        assert_eq!(
            requests
                .into_iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            MODEL_LAYERS.len()
        );
    }

    #[test]
    fn model_pane_request_resolver_keeps_source_variants_and_archive_times_attached() {
        let now = Utc::now();
        let mut a = crate::model_pane::ModelControls {
            env_model: M::Rap,
            env_cape_ml: true,
            env_srh_km: 1,
            hrrr_fcst_hour: 6,
            ..Default::default()
        };
        let b = crate::model_pane::ModelControls::default();
        let key = request_for(&a, L::Cape, None, now).unwrap();
        assert_ne!(key, request_for(&b, L::Cape, None, now).unwrap());
        a.env_cape_ml = false;
        assert_ne!(key, request_for(&a, L::Cape, None, now).unwrap());
        assert_ne!(
            request_for(&a, L::Hrrr, Some(now - chrono::Duration::days(1)), now),
            request_for(&a, L::Hrrr, None, now)
        );
        // Resolving any other pane never mutates this pane's controls or key.
        let before = a.clone();
        for layer in MODEL_LAYERS {
            request_for(&b, layer, None, now);
        }
        assert_eq!(a, before);
    }

    fn run() -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000, 0).unwrap()
    }
    fn field(
        source: &str,
        product: &str,
        cycle: DateTime<Utc>,
        minutes: i64,
        value: f32,
    ) -> wxdata::field::Stamped<wxdata::mrms::MrmsField> {
        let valid = cycle + chrono::Duration::minutes(minutes);
        let grid = wxdata::mrms::MrmsField {
            values: vec![value],
            nx: 1,
            ny: 1,
            lon_west: -100.0,
            lon_east: -100.0,
            lat_north: 35.0,
            lat_south: 35.0,
            time: valid,
        };
        let mut stamped =
            field_state::model_field(source, product, grid, Some(cycle), valid, false).unwrap();
        stamped.stamp.received_time = cycle + chrono::Duration::minutes(10);
        stamped
    }
    fn upload(value: u8) -> MrmsUpload {
        MrmsUpload {
            data: vec![value],
            nx: 1,
            ny: 1,
            world_min: [0.0; 2],
            world_max: [1.0; 2],
            uniform: [0.0; 12],
            lut: vec![0; 1024],
        }
    }
    fn stage(state: &mut FieldState, request: ModelRequest, value: f32) -> bool {
        state.stage_model(
            request,
            field(M::Hrrr.label(), "Composite reflectivity", run(), 60, value),
            upload(value as u8),
        )
    }

    #[test]
    fn model_context_reflectivity_keeps_original_source_and_exact_clocks() {
        let request = ModelRequest::Reflectivity(M::Hrrr, 1, Some(run()));
        let stamped = field(M::Hrrr.label(), "Composite reflectivity", run(), 60, 30.0);
        assert!(request.accepts(&stamped.stamp));
        for other in [
            ModelRequest::Reflectivity(M::Rap, 1, Some(run())),
            ModelRequest::Reflectivity(M::Hrrr, 2, Some(run())),
            ModelRequest::Reflectivity(M::Hrrr, 1, Some(run() - chrono::Duration::hours(1))),
            ModelRequest::Subhourly(60, Some(run())),
        ] {
            assert!(!other.accepts(&stamped.stamp));
            assert!(!request.current(Some(other), Some(request)));
        }
        let mut wrong = stamped.stamp.clone();
        wrong.product_id = "CAPE".into();
        assert!(!request.accepts(&wrong));
        wrong = stamped.stamp.clone();
        wrong.run_time = None;
        assert!(!request.accepts(&wrong));
        wrong = stamped.stamp.clone();
        wrong.valid_time += chrono::Duration::seconds(1);
        assert!(!request.accepts(&wrong));
        let mut msg = OverlayMsg::StampedField(L::Hrrr, stamped);
        assert!(request.accepts_message(&msg));
        if let OverlayMsg::StampedField(_, ref mut field) = msg {
            field.data.time += chrono::Duration::seconds(1);
        }
        assert!(!request.accepts_message(&msg));
    }

    #[test]
    fn model_context_latest_is_request_identity_not_a_rewritten_provider_run() {
        let request = ModelRequest::Reflectivity(M::Hrrr, 1, None);
        let original = field(M::Hrrr.label(), "Composite reflectivity", run(), 60, 30.0);
        assert!(request.accepts(&original.stamp));
        assert!(!request.current(
            Some(ModelRequest::Reflectivity(M::Hrrr, 1, Some(run()))),
            Some(request)
        ));
        let expected = serde_json::to_value(&original.stamp).unwrap();
        let mut state = FieldState::default();
        state.begin_model(request, Instant::now());
        assert!(state.stage_model(request, original, upload(30)));
        assert_eq!(
            serde_json::to_value(state.stamp.as_ref().unwrap()).unwrap(),
            expected
        );
        assert!(matches!(
            state.stamp.as_ref().unwrap().quality,
            wxdata::field::QualitySummary::Unknown
        ));
        assert!(state.stamp.as_ref().unwrap().source_latency.is_none());
    }

    #[test]
    fn model_context_selection_change_rejects_old_delivery_and_switch_back_needs_upload() {
        let a = ModelRequest::Reflectivity(M::Hrrr, 1, Some(run()));
        let b = ModelRequest::Reflectivity(M::Rap, 1, Some(run()));
        let now = Instant::now();
        let mut state = FieldState::default();
        assert!(state.begin_model(a, now));
        assert!(stage(&mut state, a, 30.0));
        assert!(state.model_ready(a));
        let old_stamp = serde_json::to_value(state.stamp.as_ref().unwrap()).unwrap();
        assert!(state.begin_model(b, now));
        assert!(state.pending.is_none());
        assert!(!state.model_ready(a));
        assert!(!state.model_ready(b));
        assert!(!stage(&mut state, a, 80.0));
        assert!(
            !stage(&mut state, b, 90.0),
            "a reply stamped HRRR cannot fulfill RAP"
        );
        assert_eq!(state.grid.as_ref().unwrap().values, [30.0]);
        assert_eq!(
            serde_json::to_value(state.stamp.as_ref().unwrap()).unwrap(),
            old_stamp
        );
        assert!(state.pending.is_none());
        assert!(state.begin_model(a, now));
        assert!(
            !state.model_ready(a),
            "a discarded pending upload must not resurrect as a resident texture"
        );
        assert!(stage(&mut state, a, 40.0));
        assert!(state.model_ready(a));
        assert!(!state.begin_model(a, now));
        assert!(state.model_ready(a));
        assert_eq!(state.pending.as_ref().unwrap().data, [40]);
    }

    #[test]
    fn model_context_variants_bypass_cadence_and_dispatch_roundtrips() {
        let now = Instant::now();
        let cadence = std::time::Duration::from_secs(600);
        let variants = [
            ModelRequest::Environment(L::Cape, M::Hrrr, false, 1, 1, Some(run())),
            ModelRequest::Environment(L::Cape, M::Hrrr, true, 1, 1, Some(run())),
            ModelRequest::Environment(L::Srh, M::Hrrr, false, 1, 1, Some(run())),
            ModelRequest::Environment(L::Srh, M::Hrrr, false, 3, 1, Some(run())),
        ];
        let mut state = FieldState::default();
        for request in variants {
            assert!(state.model_due(request, cadence, now));
            state.begin_model(request, now);
            assert!(!state.model_due(request, cadence, now));
            assert!(state.model_due(request, cadence, now + cadence));
            assert_eq!(ModelRequest::from_source(&request.source()), Some(request));
        }
        for request in [
            ModelRequest::Reflectivity(M::Rap, 12, None),
            ModelRequest::Subhourly(75, None),
            ModelRequest::RegionalProduct(L::ThunderProb, 1, None),
            ModelRequest::Global(L::GlobalMslp, G::Gfs, F::Mslp, 384, None),
            ModelRequest::Analysis(L::RtmaTemp2m, None),
            ModelRequest::Discovered(
                super::super::model_field::SavedFieldPick {
                    model: super::super::model_field::InventorySource::Regional(M::HrrrPressure),
                    var: "HGT".into(),
                    level: "500 mb".into(),
                    kind: wxdata::model_inventory::TimingKind::Instant,
                    vector: false,
                    minus: None,
                }
                .pick(),
                6,
                Some(run()),
            ),
        ] {
            assert_eq!(ModelRequest::from_source(&request.source()), Some(request));
        }
        assert_eq!(
            MODEL_LAYERS
                .into_iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            22
        );
        assert!(ModelRequest::from_source(&OverlaySource::Fronts).is_none());
    }

    #[test]
    fn model_context_hidden_pending_upload_is_consumed_only_by_its_exact_context() {
        let a = ModelRequest::Reflectivity(M::Hrrr, 1, Some(run()));
        let b = ModelRequest::Reflectivity(M::Hrrr, 2, Some(run()));
        let mut state = FieldState::default();
        state.begin_model(a, Instant::now());
        assert!(stage(&mut state, a, 30.0));
        // A different product changes the shared lead while this layer is hidden, so no
        // replacement request for this layer has begun. The original upload must survive.
        assert!(state.take_upload(Some(b)).is_none());
        assert_eq!(state.pending.as_ref().unwrap().data, [30]);
        assert_eq!(state.take_upload(Some(a)).unwrap().data, [30]);
        assert!(state.pending.is_none());
        assert!(state.model_ready(a));
        assert!(stage(&mut state, a, 40.0));
        state.begin_model(b, Instant::now());
        assert!(state.take_upload(Some(a)).is_none());
        assert!(!state.model_ready(a));
    }

    #[test]
    fn model_context_environment_products_global_leads_and_analysis_fallback_are_exact() {
        let surface = ModelRequest::Environment(L::Cape, M::Hrrr, false, 1, 1, Some(run()));
        let mixed = ModelRequest::Environment(L::Cape, M::Hrrr, true, 1, 1, Some(run()));
        let key = wxdata::model::ModelField::SurfaceCape
            .grib(M::Hrrr)
            .unwrap();
        let stamped = field(
            M::Hrrr.label(),
            &format!("{}:{}", key.var, key.level),
            run(),
            60,
            1000.0,
        );
        assert!(surface.accepts(&stamped.stamp));
        assert!(!mixed.accepts(&stamped.stamp));
        let global = ModelRequest::Global(L::GlobalMslp, G::Gfs, F::Mslp, 384, Some(run()));
        assert!(
            global.accepts(&field(G::Gfs.label(), F::Mslp.slug(), run(), 384 * 60, 1010.0).stamp)
        );
        let extreme = ModelRequest::Global(L::GlobalMslp, G::Gfs, F::Mslp, u16::MAX, Some(run()));
        assert!(
            !extreme.accepts(&stamped.stamp),
            "untrusted leads cannot overflow arithmetic"
        );
        for layer in MODEL_LAYERS
            .into_iter()
            .filter(|layer| rtma_field(*layer).is_some())
        {
            let request = ModelRequest::Analysis(layer, Some(run()));
            for kind in [
                wxdata::rtma::AnalysisKind::Rtma,
                wxdata::rtma::AnalysisKind::Urma,
            ] {
                let stamped = field(
                    kind.label(),
                    rtma_field(layer).unwrap().slug(),
                    run(),
                    0,
                    1.0,
                );
                assert!(request.accepts(&stamped.stamp));
                assert!(
                    !ModelRequest::Analysis(layer, Some(run() - chrono::Duration::hours(1)))
                        .accepts(&stamped.stamp)
                );
            }
        }
    }

    #[test]
    fn model_context_obsolete_success_and_failure_cannot_change_selected_health() {
        let a = ModelRequest::Reflectivity(M::Hrrr, 1, Some(run()));
        let b = ModelRequest::Reflectivity(M::Rap, 1, Some(run()));
        let lane = RequestLane::Field(L::Hrrr);
        let mut book = RequestBook::default();
        let old = book.start(lane.clone());
        // Selection changes before a replacement request starts. Both result types are discarded.
        assert!(!a.current(Some(b), Some(a)));
        book.discard(&lane, old);
        assert!(!book.finish(&lane, old, None, Some(run())));
        assert!(!book.finish(&lane, old, Some("obsolete failure"), None));
        assert!(book.health(&lane).last_success.is_none());
        assert!(book.health(&lane).error.is_none());
        book.reset(&lane);
        let current = book.start(lane.clone());
        assert_ne!(old, current);
        assert!(!book.finish(&lane, old, Some("old failure"), None));
        assert!(book.health(&lane).fetching);
        assert!(book.finish(
            &lane,
            current,
            None,
            Some(run() + chrono::Duration::hours(1))
        ));
        assert_eq!(book.health(&lane).recent_outcomes, Some((1, 0)));
    }

    #[test]
    fn model_context_health_discloses_previous_field_without_current_cache_or_clock() {
        let a = ModelRequest::Reflectivity(M::Hrrr, 1, Some(run()));
        let b = ModelRequest::Reflectivity(M::Rap, 1, Some(run()));
        let lane = RequestLane::Field(L::Hrrr);
        let mut book = RequestBook::default();
        let generation = book.start(lane.clone());
        book.finish(
            &lane,
            generation,
            None,
            Some(run() + chrono::Duration::hours(1)),
        );
        let mut state = FieldState::default();
        state.begin_model(a, Instant::now());
        assert!(stage(&mut state, a, 30.0));
        let pending = model_health(b, Some(&state), book.health(&lane));
        assert_eq!(pending.state(), HealthState::Waiting);
        assert_eq!(pending.cache_state, CacheState::Empty);
        assert!(pending.latest_valid_time.is_none());
        assert!(pending.last_success.is_none());
        assert!(pending.recent_outcomes.is_none());
        assert!(pending.recovery().contains("No usable data"));
        assert!(!pending.recovery().contains("marked Cached"));
        assert_eq!(pending.source, "RAP / Composite reflectivity");
        assert_eq!(pending.details[1].0, "Previous model field");
        assert!(pending.details[1].1.contains(M::Hrrr.label()));
        state.begin_model(b, Instant::now());
        book.reset(&lane);
        let generation = book.start(lane.clone());
        book.finish(&lane, generation, Some("current failure"), None);
        let failed = model_health(b, Some(&state), book.health(&lane));
        assert_eq!(failed.state(), HealthState::Failed);
        assert_eq!(failed.error.as_deref(), Some("current failure"));
        assert_eq!(failed.recent_outcomes, Some((0, 1)));
        assert!(failed.latest_valid_time.is_none());
        let rap = field(M::Rap.label(), "Composite reflectivity", run(), 60, 45.0);
        assert!(state.stage_model(b, rap, upload(45)));
        let generation = book.start(lane.clone());
        book.finish(
            &lane,
            generation,
            None,
            Some(run() + chrono::Duration::hours(1)),
        );
        let loaded = model_health(b, Some(&state), book.health(&lane));
        assert_eq!(loaded.cache_state, CacheState::Memory);
        assert!(loaded.recovery().contains("If a refresh fails"));
        assert!(loaded
            .details
            .iter()
            .all(|(key, _)| *key != "Previous model field"));
        let generation = book.start(lane.clone());
        book.finish(&lane, generation, Some("retry failed"), None);
        assert_eq!(
            model_health(b, Some(&state), book.health(&lane)).state(),
            HealthState::Cached
        );
    }
    #[test]
    fn model_context_latest_health_uses_the_resident_field_after_older_run_fallback() {
        let request = ModelRequest::Reflectivity(M::Hrrr, 1, None);
        let lane = RequestLane::Field(L::Hrrr);
        let mut book = RequestBook::default();
        let generation = book.start(lane.clone());
        book.finish(
            &lane,
            generation,
            None,
            Some(run() + chrono::Duration::hours(1)),
        );
        let older = field(
            M::Hrrr.label(),
            "Composite reflectivity",
            run() - chrono::Duration::hours(6),
            60,
            20.0,
        );
        let actual = older.stamp.valid_time;
        let mut state = FieldState::default();
        state.begin_model(request, Instant::now());
        assert!(state.stage_model(request, older, upload(20)));
        assert_ne!(book.health(&lane).latest_valid_time, Some(actual));
        assert_eq!(
            model_health(request, Some(&state), book.health(&lane)).latest_valid_time,
            Some(actual)
        );
    }

    /// Fixtures pass through the real request book and field admission before Sources renders them.
    pub(in crate::app) fn review_health(case: &str) -> SourceHealth {
        let a = ModelRequest::Reflectivity(M::Hrrr, 1, Some(run()));
        let b = ModelRequest::Reflectivity(M::Rap, 1, Some(run()));
        let lane = RequestLane::Field(L::Hrrr);
        let mut book = RequestBook::default();
        let generation = book.start(lane.clone());
        book.finish(
            &lane,
            generation,
            None,
            Some(run() + chrono::Duration::hours(1)),
        );
        let mut state = FieldState::default();
        state.begin_model(a, Instant::now());
        assert!(stage(&mut state, a, 30.0));
        if case != "waiting" {
            state.begin_model(b, Instant::now());
            book.reset(&lane);
            let generation = book.start(lane.clone());
            match case {
                "failed" => {
                    book.finish(&lane, generation, Some("RAP request timed out"), None);
                }
                "loaded" => {
                    assert!(state.stage_model(
                        b,
                        field(M::Rap.label(), "Composite reflectivity", run(), 60, 45.0),
                        upload(45)
                    ));
                    book.finish(
                        &lane,
                        generation,
                        None,
                        Some(run() + chrono::Duration::hours(1)),
                    );
                }
                "fetching" => {}
                _ => panic!("unknown review case"),
            }
        }
        model_health(b, Some(&state), book.health(&lane))
    }
}

//! Radar signature detectors on the active pane's volume: debris (TDS), rotation couplets, hail
//! spikes (TBSS), ZDR columns, local cell tracks and score histories, with their caches, and the
//! alert rules that watch them. Moved out of `app.rs` unchanged (ROADMAP_2 §7).

use super::*;
use crate::marker_words as words;

/// How many volumes' fused verdicts are kept for frames shown again.
pub(crate) const HELD_FUSED: usize = 96;
/// How much older (s) the previous volume's fused verdict may be and still stand while a live
/// volume's own is computed: about two volumes.
const HOLD_PREVIOUS_S: i64 = 12 * 60;

/// A volume's fused Tornado ID verdicts, kept (see `HookEchoApp::fused_held`).
#[derive(Debug, Clone)]
pub(crate) struct HeldFused {
    pub circulations: Vec<wxdata::tornado_id::Circulation>,
    pub ids: Vec<wxdata::tornado_id::TornadoId>,
    pub lineage: wxdata::detection_lineage::DetectionLineage,
}

/// What stands for a fused volume whose own verdict is not ready: its verdict kept from when it
/// was last made (`own`), else on a full volume the previous volume's, else nothing; never the
/// original pipeline's. With why, for the lineage.
fn held_fused(
    own: Option<HeldFused>,
    light: bool,
    previous: impl FnOnce() -> Option<HeldFused>,
) -> (Option<HeldFused>, &'static str) {
    match own {
        Some(h) if light => (
            Some(h),
            "a loop frame carries one tilt: this is the fused verdict made when the whole volume \
             was read",
        ),
        Some(h) => (
            Some(h),
            "the fused verdict for this volume is being updated",
        ),
        None if light => (
            None,
            "a loop frame carries one tilt, and the fused evidence is a column through several; \
             no fused verdict was kept for this volume",
        ),
        None => match previous() {
            Some(h) => (
                Some(h),
                "the fused verdict for this volume is still being computed: the previous \
                 volume's is shown",
            ),
            None => (
                None,
                "the fused verdict for this volume is still being computed",
            ),
        },
    }
}

impl HookEchoApp {
    /// Run the user's scan rules over one volume's detections.
    ///
    /// Once per volume, not per frame: the same reason `check_rain_arrival` keys on the volume.
    /// Called with every scan detector's hits already computed — including detectors whose layer
    /// is off, which is what makes a rule independent of what happens to be drawn.
    pub(crate) fn evaluate_scan_rules(
        &mut self,
        idx: usize,
        tds: &[wxdata::tds::TdsHit],
        tbss: &[wxdata::dualpol::TbssHit],
        zdr: &[wxdata::dualpol::ZdrColumnHit],
        couplets: &[wxdata::rotation::CoupletHit],
    ) {
        use crate::rules::Detection;
        use crate::settings::RuleTrigger as T;
        if self.settings.alert_rules.iter().all(|r| !r.enabled) || !self.scan_speaks_for_now(idx) {
            return;
        }
        let key = self.volume_key(idx);
        if self.rules_key.as_ref() == Some(&key) {
            return;
        }
        self.rules_key = Some(key);
        // Strengths in the units the rule is written in: knots for rotation, and nothing for the
        // signatures that are their own answer.
        let hits = |t: &T| -> Vec<Detection> {
            match t {
                T::Tds => tds.iter().map(|h| Detection::at(h.lon, h.lat)).collect(),
                T::Tbss => tbss.iter().map(|h| Detection::at(h.lon, h.lat)).collect(),
                T::ZdrColumn => zdr.iter().map(|h| Detection::at(h.lon, h.lat)).collect(),
                T::Rotation => couplets
                    .iter()
                    .map(|h| Detection::with_strength(h.lon, h.lat, h.vrot_ms as f64 * 1.943_844))
                    .collect(),
                _ => Vec::new(),
            }
        };
        // Every scan detector's hits are remembered, not only the armed ones: a compound rule
        // asks about a trigger no rule is armed on all the time ("rotation and also a TDS").
        for t in [T::Tds, T::Tbss, T::ZdrColumn, T::Rotation] {
            let h = hits(&t);
            self.note_hits(&t, &h);
        }
        let recent = self.recent_for_rules();
        for rule in self.settings.alert_rules.clone() {
            if !rule.enabled || !rule.trigger.is_scan() {
                continue;
            }
            // The closest qualifying detection is the one worth naming.
            let hit = hits(&rule.trigger)
                .into_iter()
                .filter(|h| crate::rules::matches(&rule, h, &self.settings))
                .min_by(|a, b| {
                    let d = |h: &Detection| self.distance_from_radar_km(idx, h.lon, h.lat);
                    d(a).total_cmp(&d(b))
                });
            let Some(hit) = hit else { continue };
            if !crate::rules::compound_ok(&rule, &hit, &recent) {
                continue;
            }
            self.fire_rule(&rule, &hit);
        }
    }

    /// Hail spikes (TBSS) for the active pane's lowest tilt, cached per volume like the TDS
    /// detector. Display-only: a spike is context about hail, not a reason to make noise.
    pub(crate) fn compute_tbss(&mut self, idx: usize) -> Vec<wxdata::dualpol::TbssHit> {
        let key = self.tuned_key(idx);
        let core_dbz = self.settings.detectors.tbss_core_dbz;
        if let Some((k, v)) = &self.tbss_cache {
            if *k == key {
                return v.clone();
            }
        }
        let z = self.views[idx]
            .volume
            .as_mut()
            .and_then(|v| v.binned(Moment::Reflectivity, 0, false).ok())
            .cloned();
        let cc = self.views[idx]
            .volume
            .as_mut()
            .and_then(|v| v.binned(Moment::CorrelationCoefficient, 0, false).ok())
            .cloned();
        let out = match (z, cc) {
            (Some(z), Some(cc)) => wxdata::dualpol::tbss(&z, &cc, core_dbz, 20.0, 0.8, 4.0, 150.0),
            _ => Vec::new(),
        };
        self.tbss_cache = Some((key, out.clone()));
        out
    }

    /// ZDR columns and the bright band, both from a full pass over the active pane's tilts.
    ///
    /// The freezing level is the same one the hail grids use (`freezing_for`: the live analysis,
    /// or the observed sounding for an archived volume), so this needs that fetch already done;
    /// without it there is nothing to be "above" and the answer is empty.
    pub(crate) fn compute_zdr_columns(
        &mut self,
        idx: usize,
        ctx: &egui::Context,
    ) -> Vec<wxdata::dualpol::ZdrColumnHit> {
        let key = self.tuned_key(idx);
        let (min_zdr, min_depth) = (
            self.settings.detectors.zdr_min_db,
            self.settings.detectors.zdr_min_depth_km,
        );
        if let Some((k, v, _)) = &self.zdr_cache {
            if *k == key {
                return v.clone();
            }
        }
        // Model heights are above sea level; beam heights are above the radar.
        let site = self.views[idx].site.clone();
        let radar_km = site
            .as_deref()
            .and_then(wxdata::sites::site_by_id)
            .map_or(0.0, |s| s.elevation_meters as f64 / 1000.0);
        let h0_km = match self.freezing_for(idx) {
            Some((h0, _)) => h0 / 1000.0 - radar_km,
            None => {
                self.fetch_freezing_levels(ctx, idx);
                return Vec::new();
            }
        };
        let Some(vol) = self.views[idx].volume.as_mut() else {
            return Vec::new();
        };
        let zdr = vol.moment_tilts(Moment::DifferentialReflectivity);
        let z = vol.moment_tilts(Moment::Reflectivity);
        let cc = vol.moment_tilts(Moment::CorrelationCoefficient);
        let hits = wxdata::dualpol::zdr_columns(&zdr, &z, h0_km, min_zdr, min_depth, 40.0, 100.0);
        // The mid tilts are the ones that cut the melting layer at a range where the beam is
        // still narrow enough to mean something.
        let mid = |v: &[wxdata::level2::BinnedSweep]| -> Vec<wxdata::level2::BinnedSweep> {
            v.iter()
                .filter(|s| (2.0..=10.0).contains(&s.elevation_deg))
                .cloned()
                .collect()
        };
        let bb = wxdata::dualpol::bright_band(&mid(&cc), &mid(&z), 6.0);
        self.zdr_cache = Some((key, hits.clone(), bb));
        hits
    }

    /// Auto TDS detection for the active pane's lowest tilt: bin reflectivity + CC and flag debris
    /// signatures (low CC in high Z), then cross-corroborate with rotation. Fires a chime + banner
    /// on the rising edge of a new detection.
    pub(crate) fn compute_tds(&mut self, idx: usize) -> Vec<wxdata::tds::TdsHit> {
        let mut hits = self.tds_raw(idx);
        // Cross-corroborate from each side's own raw evidence: a debris signature beside a
        // couplet, and (symmetrically) a couplet beside a debris signature. `couplets_raw`
        // reads the rotation cache without chiming — a TDS layer must not sound the rotation
        // alarm for rotation the user never asked about, only use it to corroborate its own hits.
        // `rot` itself is discarded once corroborated: what it gained here is not this cache's to
        // keep, or the couplet layer would see an already-boosted couplet and double-count it.
        // `scanned` (velocity tilts read) lets a signature with no couplet beside it be held to
        // `NO_ROTATION_FACTOR` only when there was velocity to find one in.
        let (mut rot, _, scanned) = self.couplets_raw(idx);
        wxdata::tds::cross_corroborate(&mut hits, &mut rot, scanned > 0);
        // By volume name, so a score-timeline sparkline can replay several volumes' worth of
        // history using the exact confidence the marker itself shows, not `tds_raw`'s earlier,
        // pre-corroboration one — see `tds_shown_cache`'s own doc comment.
        if let Some(name) = self.views[idx].volume.as_ref().map(|v| v.name.clone()) {
            self.tds_shown_cache.put(name, hits.clone());
        }

        // No alert of its own: debris is evidence for Tornado detection, which alerts on its verdicts
        // (`Self::tornado_alert`). A user's rule on debris signatures still fires from these hits.

        // The user's confidence threshold is applied on the way out (after corroboration, not
        // baked into the cache), so lowering it shows the hidden hits at once instead of at the
        // next scan.
        let min = self.settings.detectors.tds_min_confidence;
        let evidence = self.confirm_evidence(idx);
        let minute = self.volume_minute(idx);
        let mut shown: Vec<_> = hits
            .into_iter()
            .map(|mut h| {
                h.confirmation = wxdata::confirm::confirm(h.lon, h.lat, minute, &evidence);
                h
            })
            // Human confirmation outranks the radar score, so the slider never hides it.
            .filter(|h| h.confidence >= min || h.confirmation.level().is_some())
            .collect();
        shown.sort_by_key(|h| std::cmp::Reverse(h.confirmation.level()));
        // Whatever the detector makes of a bad sweep, the map is never buried under markers: the
        // strongest and the confirmed are kept.
        shown.truncate(MAX_COUPLET_MARKERS);
        shown
    }

    /// This volume's debris signatures without side effects and never corroborated: the cached
    /// raw hits if this volume has already been scanned, otherwise a fresh (expensive, per-tilt)
    /// detection, cached before returning. Kept raw so the rotation layer reading this to
    /// corroborate its own couplets never sees a confidence corroboration already raised — see
    /// `compute_tds` and `wxdata::tds::cross_corroborate`.
    pub(crate) fn tds_raw(&mut self, idx: usize) -> Vec<wxdata::tds::TdsHit> {
        let key = self.volume_key(idx);
        if let Some((k, v)) = &self.tds_cache {
            if *k == key {
                return v.clone();
            }
        }
        let hits = self.compute_tds_uncached(idx);
        self.tds_cache = Some((key, hits.clone()));
        hits
    }

    /// Same as [`Self::tds_raw`] — the name a caller reads when it specifically wants raw hits
    /// without side effects (i.e. it must not chime), mirroring [`Self::couplets_raw`].
    pub(crate) fn tds_quiet(&mut self, idx: usize) -> Vec<wxdata::tds::TdsHit> {
        self.tds_raw(idx)
    }

    /// Tornado ID for this volume, from the source the settings name: the fusion (default) or the
    /// legacy couplets and debris. `merged` asks for one detection per tornado
    /// ([`wxdata::tornado_id::Circulation`]s, with `couplets` and `tds` tied in) instead of the
    /// separate verdicts.
    pub(crate) fn tornado_identifications(
        &mut self,
        idx: usize,
        ctx: &egui::Context,
        couplets: &[wxdata::rotation::CoupletHit],
        tds: &[wxdata::tds::TdsHit],
        merged: bool,
    ) -> (
        Vec<wxdata::tornado_id::TornadoId>,
        Vec<wxdata::tornado_id::Circulation>,
        wxdata::detection_lineage::DetectionLineage,
    ) {
        use wxdata::detection_lineage::{DetectionLineage, Pipeline};
        // The fusion's verdict once this volume's columns are ready. Until then, and for a light
        // loop frame (one tilt), a fused verdict kept for it (or, for a live volume, the previous
        // one's); never the original pipeline's, which made the markers switch pipelines.
        let fused = self.settings.detectors.tornado_id_source.fused();
        let environment = if fused {
            self.near_storm_hour(idx, ctx)
        } else {
            None
        };
        let analysed = if fused {
            self.compute_llsd(idx, ctx)
        } else {
            None
        };
        let vol = self.views[idx].volume.as_ref();
        let mut lineage = DetectionLineage {
            pipeline: Pipeline::Original,
            algorithms: wxdata::detection_lineage::original_algorithms(),
            site: self.views[idx].site.clone(),
            volume: vol.map(|v| v.name.clone()).unwrap_or_default(),
            volume_time: vol.map(|v| v.time),
            // The couplets were read from these sweeps; see `detect_couplets`.
            inputs: self.rotation_inputs(idx),
            // Both pipelines read the app's debris for the newest pass; see `compute_tds_uncached`.
            debris_inputs: self.debris_inputs(idx),
            earlier_passes: Vec::new(),
            counted_passes: Vec::new(),
            stand_in: None,
        };
        match analysed {
            // Fused, and this volume's own verdict not ready: never the original pipeline's
            // markers in its place, which made the markers switch pipelines from frame to frame.
            None if fused => {
                let light = vol.is_some_and(|v| v.light);
                let (name, time) = (lineage.volume.clone(), lineage.volume_time);
                let site = lineage.site.clone();
                // This volume's fused verdict from when it was last computed (a loop frame shown
                // in full earlier, or the live volume before its newest sweep).
                let own = self.fused_held.get(&name).cloned();
                // A live volume still arriving: the previous volume's, until its own is ready.
                let previous = || {
                    self.fused_held
                        .iter()
                        .filter(|(_, h)| h.lineage.site == site)
                        .filter_map(|(_, h)| {
                            let (t, now) = (h.lineage.volume_time?, time?);
                            let age = (now - t).num_seconds();
                            (age > 0 && age <= HOLD_PREVIOUS_S).then_some((t, h))
                        })
                        .max_by_key(|(t, _)| *t)
                        .map(|(_, h)| h.clone())
                };
                let (held, why) = held_fused(own, light, previous);
                match held {
                    Some(h) => {
                        let mut l = h.lineage.clone();
                        l.stand_in = Some(why);
                        if merged {
                            (
                                Vec::new(),
                                retie(
                                    h.circulations,
                                    &couplets.iter().map(|c| (c.lon, c.lat)).collect::<Vec<_>>(),
                                    &tds.iter().map(|d| (d.lon, d.lat)).collect::<Vec<_>>(),
                                ),
                                l,
                            )
                        } else {
                            (h.ids, Vec::new(), l)
                        }
                    }
                    None => {
                        lineage.pipeline = Pipeline::Fused;
                        lineage.algorithms = wxdata::detection_lineage::fused_algorithms();
                        lineage.stand_in = Some(why);
                        (Vec::new(), Vec::new(), lineage)
                    }
                }
            }
            None => {
                if merged {
                    (
                        Vec::new(),
                        wxdata::tornado_id::circulations(couplets, tds),
                        lineage,
                    )
                } else {
                    (
                        wxdata::tornado_id::identify(couplets, tds),
                        Vec::new(),
                        lineage,
                    )
                }
            }
            Some(analysed) => {
                lineage.pipeline = Pipeline::Fused;
                lineage.algorithms = wxdata::detection_lineage::fused_algorithms();
                lineage.inputs = self.llsd_inputs(idx);
                lineage.earlier_passes = self.llsd_earlier_passes(idx);
                let evidence = self.confirm_evidence(idx);
                let minute = self.volume_minute(idx);
                let confirm =
                    |lon: f64, lat: f64| wxdata::confirm::confirm(lon, lat, minute, &evidence);
                let options = self.verdict_options(idx, environment.as_deref());
                let passes = self.llsd_tracker.as_ref().map(|t| &t.passes);
                let lifts_wait = !self.settings.detectors.early_rotation;
                if merged {
                    let mut c = wxdata::llsd_analyst::circulations_with(
                        &analysed, couplets, tds, confirm, options,
                    );
                    if let Some(p) = passes {
                        p.apply_circulations(&analysed, &mut c, lifts_wait);
                        lineage.counted_passes =
                            counted_passes(p, &analysed, c.iter().map(|c| (c.id.lon, c.id.lat)));
                    }
                    self.fused_held.put(
                        lineage.volume.clone(),
                        HeldFused {
                            circulations: c.clone(),
                            ids: c.iter().map(|c| c.id.clone()).collect(),
                            lineage: lineage.clone(),
                        },
                    );
                    (Vec::new(), c, lineage)
                } else {
                    let mut ids = wxdata::llsd_analyst::identify_with(&analysed, confirm, options);
                    if let Some(p) = passes {
                        p.apply(&analysed, &mut ids, lifts_wait);
                        lineage.counted_passes =
                            counted_passes(p, &analysed, ids.iter().map(|id| (id.lon, id.lat)));
                    }
                    (ids, Vec::new(), lineage)
                }
            }
        }
    }

    /// The same circulations for a volume already computed, read-only (the Cell dock): the
    /// fusion's from its cache when that holds this volume, else the legacy ones.
    pub(crate) fn cached_circulations(
        &self,
        volume_name: &str,
        couplets: &[wxdata::rotation::CoupletHit],
        tds: &[wxdata::tds::TdsHit],
    ) -> Vec<wxdata::tornado_id::Circulation> {
        if self.settings.detectors.tornado_id_source.fused() {
            if let Some((key, analysed, _)) = &self.llsd_cache {
                if key.1 == volume_name {
                    let idx = key.0;
                    let evidence = self.confirm_evidence(idx);
                    let minute = self.volume_minute(idx);
                    let environment = self.views[idx]
                        .volume
                        .as_ref()
                        .and_then(|v| self.near_storm.hour(near_storm::valid_hour(v.time)));
                    let mut c = wxdata::llsd_analyst::circulations_with(
                        analysed,
                        couplets,
                        tds,
                        |lon, lat| wxdata::confirm::confirm(lon, lat, minute, &evidence),
                        self.verdict_options(idx, environment.as_deref()),
                    );
                    if let Some(t) = &self.llsd_tracker {
                        let lifts_wait = !self.settings.detectors.early_rotation;
                        t.passes.apply_circulations(analysed, &mut c, lifts_wait);
                    }
                    return c;
                }
            }
        }
        wxdata::tornado_id::circulations(couplets, tds)
    }

    /// The fused pipeline for this volume, analysed (detectionplan.md Phases 12-13), or `None`
    /// while it is still being computed or cannot be: rotation columns from the same four lowest
    /// tilts the couplet detector reads, tracked from the previous volume, with the volume's debris
    /// signatures classified beside them and every column fused. Cached per volume.
    ///
    /// The tracker is fed once per low-level pass ([`wxdata::low_passes`]): under SAILS or MRLE
    /// the lowest tilt is revisited partway through the volume, and each pass is tracked at its
    /// own time, under the volume's upper tilts, so a live tornado is marked at the pass that
    /// shows it rather than when the volume ends. Each pass also counts toward the two passes at
    /// *likely* a verdict needs before it is shown so ([`LlsdTracking::likely`]). A volume's first
    /// pass waits for the four lowest velocity tilts; a pass already fed is not fed again, so the
    /// sweeps of a live volume arriving one by one re-analyse the last pass (its debris and other
    /// tilts) without moving the tracker.
    ///
    /// The columns cost about a third of a second a pass (four LLSD fields and their objects;
    /// the legacy couplets take about 12 ms), so off the browser build they are computed on a
    /// background thread: the first call for a volume starts it and returns `None`, and when it
    /// is done it asks `ctx` for a repaint and the next call tracks, classifies and fuses (well
    /// under a millisecond). Only the newest volume's job is kept. A light loop frame carries one
    /// tilt, and the fusion's evidence is a column through several, so it is not computed for one
    /// (`None`). The tracker starts over when the site changes or a volume comes before the passes
    /// it has seen (stepping back through a loop), so a track is only built forward in time.
    pub(crate) fn compute_llsd(
        &mut self,
        idx: usize,
        ctx: &egui::Context,
    ) -> Option<Vec<wxdata::llsd_analyst::Analysed>> {
        const TILTS: usize = 4;
        let key = self.volume_key(idx);
        if let Some((k, v, _)) = &self.llsd_cache {
            if *k == key {
                return Some(v.clone());
            }
        }
        if self.views[idx].volume.as_ref().is_none_or(|v| v.light) {
            return None;
        }
        let site = self.views[idx].site.clone().unwrap_or_default();
        let (scan, name, time) = {
            let v = self.views[idx].volume.as_ref()?;
            (v.scan.clone(), v.name.clone(), v.time)
        };
        // The passes to feed: those after the last one fed, or all of them on a new track.
        let mut passes = wxdata::low_passes::passes(&scan, time);
        if passes.is_empty() {
            // No velocity timestamps: the volume is one step, at its own time.
            passes.push(wxdata::low_passes::Pass {
                sweep: usize::MAX,
                time,
            });
        }
        let newest = passes.last().map(|p| p.time).unwrap_or(time);
        let tracking = self.llsd_tracker.as_ref().filter(|t| t.site == site);
        let fed = tracking.and_then(|t| t.fed.clone());
        let restart = match &fed {
            None => true,
            // Stepping back: a different volume that begins before the passes already tracked.
            Some((v, at)) => *v != name && passes[0].time.timestamp() <= *at,
        };
        let after = if restart {
            i64::MIN
        } else {
            fed.map_or(i64::MIN, |(_, at)| at)
        };
        let todo: Vec<wxdata::low_passes::Pass> = passes
            .iter()
            .copied()
            .filter(|p| p.time.timestamp() > after)
            .collect();

        let results: Option<LlsdJob> = if todo.is_empty() {
            None
        } else {
            match self.llsd_job.take() {
                Some((k, rx)) if k == key => match rx.try_recv() {
                    Ok(done) => Some(done),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        self.llsd_job = Some((k, rx));
                        return None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
                },
                // A job for another volume (or none): this one is what is wanted now.
                _ => {
                    let vol = self.views[idx].volume.as_mut()?;
                    let low = vol.elevations.first().copied();
                    let is_low = |s: &wxdata::level2::BinnedSweep| {
                        low.is_some_and(|e| (s.elevation_deg - e).abs() < 0.15)
                    };
                    let velocity: Vec<_> = vol
                        .velocity_tilts_dealiased()
                        .into_iter()
                        .zip(vol.moment_tilts(Moment::Reflectivity))
                        .take(TILTS)
                        .collect();
                    // A volume's first pass waits for the upper tilts its columns are built from;
                    // until they arrive the last pass fed stands, the newest look at low levels.
                    if velocity.len() < TILTS {
                        None
                    } else {
                        // Earlier passes read their own debris; the volume's newest pass reads the
                        // app's (`tds_quiet`), as it always has.
                        let earlier = todo.iter().any(|p| p.time < newest);
                        let (dual_pol, zdr) = if earlier {
                            (
                                vol.moment_tilts(Moment::Reflectivity)
                                    .into_iter()
                                    .zip(vol.moment_tilts(Moment::CorrelationCoefficient))
                                    .take(TILTS)
                                    .collect::<Vec<_>>(),
                                vol.moment_tilts(Moment::DifferentialReflectivity)
                                    .into_iter()
                                    .take(TILTS)
                                    .collect::<Vec<_>>(),
                            )
                        } else {
                            (Vec::new(), Vec::new())
                        };
                        let lowest = wxdata::low_passes::Lowest {
                            velocity: velocity.first().is_some_and(|(v, _)| is_low(v)),
                            dual_pol: dual_pol.first().is_some_and(|(z, _)| is_low(z)),
                            zdr: zdr.first().is_some_and(is_low),
                        };
                        let job = move || {
                            pass_columns(scan, todo, newest, velocity, dual_pol, zdr, lowest)
                        };
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            let (tx, rx) = std::sync::mpsc::channel();
                            let ctx = ctx.clone();
                            std::thread::spawn(move || {
                                let _ = tx.send(job());
                                ctx.request_repaint();
                            });
                            self.llsd_job = Some((key, rx));
                            return None;
                        }
                        #[cfg(target_arch = "wasm32")]
                        {
                            let _ = ctx;
                            Some(job())
                        }
                    }
                }
            }
        };

        let debris = self.tds_quiet(idx);
        let bar = self.settings.detectors.rotation_only_possible;
        if restart && results.is_some() {
            self.llsd_tracker = Some(LlsdTracking::new(site.clone()));
        }
        let tracking = self.llsd_tracker.as_mut().filter(|t| t.site == site)?;
        // A volume's records carry over as it grows; another volume's are never borrowed.
        let mut inputs = self
            .llsd_cache
            .as_ref()
            .filter(|(k, ..)| k.1 == name)
            .map(|(_, _, i)| i.clone())
            .unwrap_or_default();
        if let Some((steps, coverage)) = results {
            inputs.newest = coverage;
            for step in steps {
                if let Some(pass) = step.lineage {
                    inputs.earlier.push(pass);
                }
                let tracked = tracking.tracker.update(step.time, step.columns);
                let analysed = wxdata::llsd_analyst::analyse(
                    tracked.clone(),
                    step.debris.as_deref().unwrap_or(&debris),
                    &[],
                );
                // Stamped with the volume and the pass's own time, so a verdict can list the
                // passes its count was made on across volumes (`detection_lineage`).
                let stamp =
                    chrono::DateTime::from_timestamp(step.time, 0).map(|t| (name.as_str(), t));
                tracking.passes.record_at(&analysed, bar, stamp);
                tracking.fed = Some((name.clone(), step.time));
                tracking.last = tracked;
            }
        }
        // The last pass fed, re-analysed with the debris this volume has now.
        let out = wxdata::llsd_analyst::analyse(tracking.last.clone(), &debris, &[]);
        self.llsd_cache = Some((key, out.clone(), inputs));
        Some(out)
    }

    /// When the sweeps behind this volume's couplets were scanned, if they were read.
    pub(crate) fn rotation_inputs(
        &self,
        idx: usize,
    ) -> Option<wxdata::level2::temporal::TemporalCoverage> {
        let key = self.volume_key(idx);
        self.couplet_inputs
            .as_ref()
            .filter(|(k, _)| *k == key)
            .and_then(|(_, inputs)| inputs.clone())
    }

    /// When the sweeps behind this volume's debris signatures were scanned, if they were read.
    pub(crate) fn debris_inputs(
        &self,
        idx: usize,
    ) -> Option<wxdata::level2::temporal::TemporalCoverage> {
        let key = self.volume_key(idx);
        self.tds_inputs
            .as_ref()
            .filter(|(k, _)| *k == key)
            .and_then(|(_, inputs)| inputs.clone())
    }

    /// This volume's earlier low-level passes the fused tracker read, oldest first, with when
    /// their sweeps were scanned; empty until computed, or for a volume with one pass.
    pub(crate) fn llsd_earlier_passes(
        &self,
        idx: usize,
    ) -> Vec<wxdata::detection_lineage::EarlierPass> {
        let key = self.volume_key(idx);
        self.llsd_cache
            .as_ref()
            .filter(|(k, _, _)| *k == key)
            .map(|(_, _, inputs)| inputs.earlier.clone())
            .unwrap_or_default()
    }

    /// When the sweeps behind this volume's fused columns were scanned, once they are computed;
    /// `None` when they are not (yet), or were not recorded.
    pub(crate) fn llsd_inputs(
        &self,
        idx: usize,
    ) -> Option<wxdata::level2::temporal::TemporalCoverage> {
        let key = self.volume_key(idx);
        self.llsd_cache
            .as_ref()
            .filter(|(k, _, _)| *k == key)
            .and_then(|(_, _, inputs)| inputs.newest.clone())
    }

    /// The tornado reports and tornado warnings a detection can be confirmed by right now: the live
    /// ones, or the archived ones while the playhead is off live. See [`wxdata::confirm`].
    pub(crate) fn confirm_evidence(&self, idx: usize) -> wxdata::confirm::Evidence {
        use wxdata::confirm::{is_observed, report_minute, TornadoReport, TornadoWarning};
        let minute = self.volume_minute(idx);
        let warnings = self
            .active_alert_features()
            .iter()
            .filter_map(|f| {
                let a = f.alert.as_ref()?;
                if !a.event.eq_ignore_ascii_case("Tornado Warning") {
                    return None;
                }
                Some(TornadoWarning {
                    rings: f.rings.clone(),
                    observed: is_observed(
                        a.tornado_detection.as_deref(),
                        wxdata::alerts::escalation(a) >= 3,
                    ),
                })
            })
            .collect();
        let reports = self
            .active_storm_reports()
            .iter()
            .filter(|r| r.kind == wxdata::spc::ReportKind::Tornado)
            .filter_map(|r| {
                Some(TornadoReport {
                    lon: r.lon,
                    lat: r.lat,
                    minute: report_minute(&r.time, minute)?,
                })
            })
            .collect();
        wxdata::confirm::Evidence { reports, warnings }
    }

    /// Minutes since the Unix epoch of the pane's displayed volume, the moment its detections are
    /// about. Zero with no volume, when there are no detections to place anyway.
    /// How the fused Tornado ID draws verdicts for pane `idx`: the rotation-only bar from settings,
    /// the wind-turbine mask for the turbines standing in its volume's year, and the environment
    /// gate in `environment`, its HRRR hour ([`Self::near_storm_hour`]).
    pub(crate) fn verdict_options<'a>(
        &self,
        idx: usize,
        environment: Option<&'a wxdata::near_storm::EnvHour>,
    ) -> wxdata::llsd_analyst::VerdictOptions<'a> {
        use chrono::Datelike;
        wxdata::llsd_analyst::VerdictOptions {
            rotation_only_possible: self.settings.detectors.rotation_only_possible,
            turbines_in_year: self.views[idx].volume.as_ref().map(|v| v.time.year()),
            // The HRRR hour is fetched either way, for the card's Environment lines.
            environment: environment.filter(|_| self.settings.detectors.environment_gate),
        }
    }

    pub(crate) fn volume_minute(&self, idx: usize) -> i64 {
        self.views[idx]
            .volume
            .as_ref()
            .map_or(0, |v| v.time.timestamp().div_euclid(60))
    }

    /// The real (expensive) per-tilt gate scan behind [`Self::tds_raw`]: bin reflectivity + CC on
    /// the lowest few tilts, flag debris signatures, and discount by ZDR. No corroboration and no
    /// alerting — see [`Self::compute_tds`], which layers both on afterward.
    pub(crate) fn compute_tds_uncached(&mut self, idx: usize) -> Vec<wxdata::tds::TdsHit> {
        // The lowest few tilts, not just the lowest one: a debris ball that repeats up through
        // them is real vertical evidence a single tilt cannot offer at all (see
        // `tds::detect_volume`). Capped at 4 tilts' worth of gate scanning rather than the whole
        // volume — this only runs once per new volume (cached on `volume_key`), but there is no
        // reason to pay for tilts high enough that lofted-debris relevance has already dropped off.
        const TILTS: usize = 4;
        let key = self.volume_key(idx);
        self.tds_inputs = Some((key.clone(), None));
        let Some(vol) = self.views[idx].volume.as_mut() else {
            return Vec::new();
        };
        let z_tilts = vol.moment_tilts(Moment::Reflectivity);
        let cc_tilts = vol.moment_tilts(Moment::CorrelationCoefficient);
        // Differential reflectivity separates debris (near 0 dB) from the rain and large drops
        // that also lower CC; absent on a volume without it, which is then simply not discounted.
        let zdr_tilts = vol.moment_tilts(Moment::DifferentialReflectivity);
        let pairs: Vec<_> = z_tilts.into_iter().zip(cc_tilts).take(TILTS).collect();
        if pairs.is_empty() {
            return Vec::new(); // no dual-pol CC on this volume (legacy pre-dual-pol, or TDWR)
        }
        let mut hits = wxdata::tds::detect_volume(&pairs, 0.80, 40.0, 150.0, 4);
        wxdata::tds::apply_zdr(&mut hits, &zdr_tilts);
        let site = self.views[idx].site.as_deref().unwrap_or("?");
        log::debug!(
            target: "wxdata::tds",
            "{site}: {} tilt(s) scanned, {} debris signature(s)",
            pairs.len(),
            hits.len(),
        );
        // When these sweeps were scanned: the debris evidence's input clocks.
        let inputs = wxdata::detection_lineage::debris_input_coverage(pairs, zdr_tilts);
        self.tds_inputs = Some((key, inputs));
        hits
    }

    /// Client-side rotation detection for the active pane's lowest tilt: bin the dealiased
    /// velocity sweep and flag gate-to-gate couplets, then cross-corroborate with debris. Fires a
    /// chime + banner on the rising edge, like the TDS detector (they're complementary: rotation
    /// aloft precedes debris at the ground).
    pub(crate) fn compute_couplets(&mut self, idx: usize) -> Vec<wxdata::rotation::CoupletHit> {
        let (mut hits, _, scanned) = self.couplets_raw(idx);
        // Cross-corroborate from each side's own raw evidence (see `compute_tds`'s matching
        // comment). `tds_quiet` reads the debris cache without chiming — the rotation layer must
        // not sound the TDS alarm for debris the user never asked about, only use it to
        // corroborate its own couplets. `debris` itself is discarded once corroborated.
        let mut debris = self.tds_quiet(idx);
        wxdata::tds::cross_corroborate(&mut debris, &mut hits, scanned > 0);
        // By volume name, so a score-timeline sparkline can replay several volumes' worth of
        // history using the exact confidence the marker itself shows — see `rot_shown_cache`'s
        // own doc comment.
        if let Some(name) = self.views[idx].volume.as_ref().map(|v| v.name.clone()) {
            self.rot_shown_cache.put(name, hits.clone());
        }

        let site = self.views[idx].site.clone().unwrap_or_default();
        log::debug!(
            target: "wxdata::rotation",
            "{site}: {} tilt(s) scanned, {} couplet(s)",
            scanned,
            hits.len(),
        );

        // No alert of its own: rotation is evidence for Tornado detection, which alerts on its
        // verdicts (`Self::tornado_alert`). A user's rule on rotation still fires from these hits,
        // and the near-you check still reads the couplets that clear the user's floor.
        let min = self.settings.detectors.rotation_min_confidence;
        let alertable: Vec<_> = hits
            .iter()
            .copied()
            .filter(|h| h.confidence >= min)
            .collect();
        if self.scan_speaks_for_now(idx) {
            self.rotation_near_you(&alertable);
        }

        // The user's confidence threshold is applied on the way out (after corroboration, not
        // baked into the cache), so lowering it shows the hidden ones at once instead of at the
        // next scan.
        let evidence = self.confirm_evidence(idx);
        let minute = self.volume_minute(idx);
        let mut shown: Vec<_> = hits
            .into_iter()
            .map(|mut h| {
                h.confirmation = wxdata::confirm::confirm(h.lon, h.lat, minute, &evidence);
                h
            })
            .filter(|h| h.confidence >= min || h.confirmation.level().is_some())
            .collect();
        shown.sort_by_key(|h| std::cmp::Reverse(h.confirmation.level()));
        shown
    }

    /// Cell tracks for the active pane, computed here from reflectivity rather than read from a
    /// Level 3 storm-cell table — the point of the layer is the sites that have no such table.
    ///
    /// Built by folding [`wxdata::celltrack::associate`] over the timeline frames still in the
    /// decode cache, so it needs no extra downloads and silently produces nothing on a fresh boot
    /// with one volume in hand.
    /// The reflectivity cells of up to `window` decoded frames ending at the active pane's
    /// playhead, oldest first: what local cell tracks and an archive's storm cells are built from.
    /// A frame not in the decode cache is skipped, so this downloads nothing.
    fn local_cell_frames(
        &mut self,
        window: usize,
    ) -> Vec<(chrono::DateTime<chrono::Utc>, Vec<wxdata::celltrack::Blob>)> {
        let playhead = self.views[self.active].timeline.playhead;
        let frames: Vec<_> = self.views[self.active]
            .timeline
            .frames
            .iter()
            .take(playhead + 1)
            .rev()
            .take(window)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .filter_map(|id| id.date_time().map(|t| (id.name().to_string(), t)))
            .filter(|(name, _)| self.scan_cache.contains(name))
            .collect();
        let mut out = Vec::new();
        for (name, at) in frames {
            let cells = match self.celltrack_cache.get(&name) {
                Some(c) => c.clone(),
                None => {
                    let Some(scan) = self.scan_cache.get(&name).map(Arc::clone) else {
                        continue;
                    };
                    // Lowest tilt: the cell a chaser is driving toward is the one at the ground.
                    let cells = match level2::bin_scan(&scan, Moment::Reflectivity, 0) {
                        Ok(sweep) => wxdata::celltrack::find_cells(&sweep, 45.0),
                        Err(e) => {
                            log::debug!("celltrack: skipping {name}: {e}");
                            Vec::new()
                        }
                    };
                    self.celltrack_cache.put(name.clone(), cells.clone());
                    cells
                }
            };
            out.push((at, cells));
        }
        out
    }

    /// Keep the archive's storm cells current for the active pane's volume: rebuilt from the
    /// trailing window whenever the volume changes, so the storm list, follow and compare work
    /// on a scrubbed-to time. Each rebuild takes its labels from the table it replaces
    /// (`LocalLabels`): a storm keeps its ID through a step, a loop or a backward scrub that shares
    /// a volume with the last table, and an ID never passes to another storm. Cleared live.
    pub(crate) fn sync_archive_cells(&mut self) {
        /// Over an hour of volumes: enough for a storm's identity and motion to settle.
        const WINDOW_FRAMES: usize = 16;
        if self.archive_bucket().is_none() {
            self.archive_cells = None;
            return;
        }
        let key = self.volume_key(self.active);
        if self.archive_cells.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let site = self.views[self.active].site.clone().unwrap_or_default();
        let frames = self.local_cell_frames(WINDOW_FRAMES);
        let mut cells = wxdata::celltrack::replay(&frames, &site);
        // A table from another radar (its volume named for that site) hands on no label.
        let previous = self
            .archive_cells
            .as_ref()
            .filter(|((_, volume, _), _)| volume.starts_with(&site))
            .map_or(&[][..], |(_, c)| c.as_slice());
        self.archive_labels.relabel(previous, &mut cells);
        // Where each is from the radar, as SCIT's table gives it.
        if let Some(radar) = wxdata::sites::site_by_id(&site) {
            let at = [f64::from(radar.longitude), f64::from(radar.latitude)];
            for c in &mut cells {
                let (km, bearing) = crate::geo::great_circle(at, [c.lon, c.lat]);
                c.range_nm = Some((km / 1.852) as f32);
                c.az_deg = Some(bearing as f32);
            }
        }
        self.archive_cells = Some((key, cells));
    }

    pub(crate) fn compute_local_tracks(&mut self) -> Vec<wxdata::celltrack::Track> {
        // A bounded trailing window, not "everything from frame 0 to the playhead": association
        // only ever looks at a track's *last* point and `fit_motion` only ever fits the last
        // `FIT_POINTS` (6) of them, so frames older than this window contribute nothing to the
        // answer — only cost. Recomputing the full history on every volume tick made this scale
        // with how long the session (or the scrubbed-to archive day) had been running, freezing
        // the UI thread for whole seconds once a live session or a deep timeline scrub had
        // accumulated a few dozen volumes, and it never got cheaper again for the rest of the
        // session. 16 volumes is over an hour at a typical VCP, comfortably more than
        // `FIT_POINTS` needs.
        const WINDOW_FRAMES: usize = 16;
        let key = self.volume_key(self.active);
        if let Some((k, v)) = &self.tracks_cache {
            if *k == key {
                return v.clone();
            }
        }
        let mut tracks: Vec<wxdata::celltrack::Track> = Vec::new();
        for (at, cells) in self.local_cell_frames(WINDOW_FRAMES) {
            tracks = wxdata::celltrack::associate(&tracks, &cells, at, 30.0);
        }
        // A track whose last point is older than the newest frame stopped being seen; drop it
        // rather than leave a stale arrow pointing at empty sky.
        if let Some(newest) = tracks
            .iter()
            .filter_map(|t| t.points.last())
            .map(|p| p.2)
            .max()
        {
            tracks
                .retain(|t| t.points.last().is_some_and(|p| p.2 == newest) && t.points.len() >= 2);
        }
        self.tracks_cache = Some((key, tracks.clone()));
        tracks
    }

    /// Confidence-over-time for the active pane's debris signatures — C5's "timeline of score
    /// changes" (`wxdata::scoretrack`), built the same bounded-trailing-window way
    /// [`Self::compute_local_tracks`] builds cell tracks, and for the same reason: replaying a
    /// whole session's history on every tick does not scale. Folds `wxdata::scoretrack::associate`
    /// over `tds_shown_cache` (the *corroborated* hits, the same confidence the marker itself
    /// shows), so it costs nothing beyond what `compute_tds` already paid to decode and
    /// corroborate each volume once — a frame not yet in that cache (never viewed, or aged out of
    /// it) is silently skipped rather than triggering a fresh per-tilt gate scan just to backfill
    /// a history nobody may ever look at.
    pub(crate) fn compute_tds_score_track(
        &mut self,
        idx: usize,
    ) -> Vec<wxdata::scoretrack::ScoreTrack> {
        const WINDOW_FRAMES: usize = 16;
        let key = self.volume_key(idx);
        if let Some((k, v)) = &self.tds_tracks_cache {
            if *k == key {
                return v.clone();
            }
        }
        let playhead = self.views[idx].timeline.playhead;
        let frames: Vec<_> = self.views[idx]
            .timeline
            .frames
            .iter()
            .take(playhead + 1)
            .rev()
            .take(WINDOW_FRAMES)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .filter_map(|id| id.date_time().map(|t| (id.name().to_string(), t)))
            .collect();
        let mut tracks: Vec<wxdata::scoretrack::ScoreTrack> = Vec::new();
        for (name, at) in frames {
            let Some(hits) = self.tds_shown_cache.get(&name) else {
                continue;
            };
            let points: Vec<_> = hits
                .iter()
                .map(|h| wxdata::scoretrack::ScorePoint {
                    lon: h.lon,
                    lat: h.lat,
                    confidence: h.confidence,
                    time: at,
                })
                .collect();
            tracks = wxdata::scoretrack::associate(&tracks, &points);
        }
        self.tds_tracks_cache = Some((key, tracks.clone()));
        tracks
    }

    /// Same as [`Self::compute_tds_score_track`], for rotation couplets, folded over the
    /// corroborated `rot_shown_cache`.
    pub(crate) fn compute_rot_score_track(
        &mut self,
        idx: usize,
    ) -> Vec<wxdata::scoretrack::ScoreTrack> {
        const WINDOW_FRAMES: usize = 16;
        let key = self.volume_key(idx);
        if let Some((k, v)) = &self.rot_tracks_cache {
            if *k == key {
                return v.clone();
            }
        }
        let playhead = self.views[idx].timeline.playhead;
        let frames: Vec<_> = self.views[idx]
            .timeline
            .frames
            .iter()
            .take(playhead + 1)
            .rev()
            .take(WINDOW_FRAMES)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .filter_map(|id| id.date_time().map(|t| (id.name().to_string(), t)))
            .collect();
        let mut tracks: Vec<wxdata::scoretrack::ScoreTrack> = Vec::new();
        for (name, at) in frames {
            let Some(hits) = self.rot_shown_cache.get(&name) else {
                continue;
            };
            let points: Vec<_> = hits
                .iter()
                .map(|h| wxdata::scoretrack::ScorePoint {
                    lon: h.lon,
                    lat: h.lat,
                    confidence: h.confidence,
                    time: at,
                })
                .collect();
            tracks = wxdata::scoretrack::associate(&tracks, &points);
        }
        self.rot_tracks_cache = Some((key, tracks.clone()));
        tracks
    }
}

/// One volume's rotation columns and, from the same sweeps once the columns are done, when those
/// sweeps were scanned (the fused Tornado ID's input clocks).
#[allow(clippy::type_complexity)]
/// The fused pipeline's tracking on one site ([`HookEchoApp::compute_llsd`]).
pub(crate) struct LlsdTracking {
    site: String,
    tracker: wxdata::rotation_tracks::Tracker,
    /// The volume and the low-level pass (seconds since the epoch) last fed to the tracker.
    fed: Option<(String, i64)>,
    /// What the tracker made of that pass, re-analysed as the volume's other sweeps arrive.
    last: Vec<wxdata::rotation_tracks::Tracked>,
    /// What each track has read on the passes so far, for the two-pass rules.
    pub(crate) passes: wxdata::llsd_analyst::PassConfirmation,
}

impl LlsdTracking {
    fn new(site: String) -> Self {
        LlsdTracking {
            site,
            tracker: wxdata::rotation_tracks::Tracker::new(
                wxdata::rotation_tracks::TrackParams::default(),
            ),
            fed: None,
            last: Vec::new(),
            passes: Default::default(),
        }
    }
}

/// One low-level pass's columns, oldest first, from the background job: when (seconds since the
/// epoch), the columns, and, for a pass before the volume's newest, its own debris signatures and
/// when the sweeps behind both were scanned.
pub(crate) struct PassColumns {
    time: i64,
    columns: Vec<wxdata::rotation_columns::RotationColumn>,
    debris: Option<Vec<wxdata::tds::TdsHit>>,
    lineage: Option<wxdata::detection_lineage::EarlierPass>,
}

/// When the sweeps behind the fused columns were scanned: the volume's newest pass, and each
/// earlier low-level pass in it, oldest first (`detection_lineage`).
#[derive(Clone, Default)]
pub(crate) struct FusedInputs {
    pub(crate) newest: Option<wxdata::level2::temporal::TemporalCoverage>,
    pub(crate) earlier: Vec<wxdata::detection_lineage::EarlierPass>,
}

/// What [`HookEchoApp::compute_llsd`]'s job hands back: each pass's columns, and when the sweeps
/// behind the newest were scanned.
pub(crate) type LlsdJob = (
    Vec<PassColumns>,
    Option<wxdata::level2::temporal::TemporalCoverage>,
);

/// The columns of each pass in `todo`: the newest from the volume's own sweeps (`velocity`, its
/// newest cuts), each earlier one from its own lowest-tilt sweeps under them
/// ([`wxdata::low_passes::at_pass`]), with its own debris signatures.
fn pass_columns(
    scan: std::sync::Arc<wxdata::level2::Scan>,
    todo: Vec<wxdata::low_passes::Pass>,
    newest: chrono::DateTime<chrono::Utc>,
    velocity: Vec<(wxdata::level2::BinnedSweep, wxdata::level2::BinnedSweep)>,
    dual_pol: Vec<(wxdata::level2::BinnedSweep, wxdata::level2::BinnedSweep)>,
    zdr: Vec<wxdata::level2::BinnedSweep>,
    lowest: wxdata::low_passes::Lowest,
) -> LlsdJob {
    let mut steps = Vec::new();
    for pass in todo.iter().filter(|p| p.time < newest) {
        let Some(inputs) =
            wxdata::low_passes::at_pass(&scan, pass, &velocity, &dual_pol, &zdr, lowest)
        else {
            continue;
        };
        let mut debris = wxdata::tds::detect_volume(&inputs.dual_pol, 0.80, 40.0, 150.0, 4);
        wxdata::tds::apply_zdr(&mut debris, &inputs.zdr);
        let columns = wxdata::rotation_columns::from_sweeps(&inputs.velocity);
        // The detectors are done with this pass's sweeps: their clocks, without a copy.
        let wxdata::low_passes::PassInputs {
            velocity: pass_velocity,
            dual_pol: pass_dual_pol,
            zdr: pass_zdr,
        } = inputs;
        let lineage = wxdata::detection_lineage::EarlierPass {
            time: pass.time,
            inputs: wxdata::detection_lineage::input_coverage(
                pass_velocity
                    .into_iter()
                    .flat_map(|(v, z)| [v, z])
                    .collect(),
            ),
            debris_inputs: wxdata::detection_lineage::debris_input_coverage(
                pass_dual_pol,
                pass_zdr,
            ),
        };
        steps.push(PassColumns {
            time: pass.time.timestamp(),
            columns,
            debris: Some(debris),
            lineage: Some(lineage),
        });
    }
    steps.push(PassColumns {
        time: newest.timestamp(),
        columns: wxdata::rotation_columns::from_sweeps(&velocity),
        debris: None,
        lineage: None,
    });
    let sweeps = velocity.into_iter().flat_map(|(v, z)| [v, z]).collect();
    (steps, wxdata::detection_lineage::input_coverage(sweeps))
}

impl HookEchoApp {
    /// Tornado detection's one alert: a banner, notification and sound when a verdict reaches
    /// Likely or higher (Likely, Debris, Confirmed), or rises to a higher tier, on the active pane.
    /// Possible does not alert: on a random sample of ordinary severe days it was wrong about once
    /// per radar-hour, where Likely was wrong once in forty (detectionplan.md). While the original
    /// pipeline stands in for a fused verdict still being computed, nothing is decided, so an alert
    /// cannot flip when the fused one lands.
    pub(crate) fn tornado_alert(
        &mut self,
        idx: usize,
        circulations: &[wxdata::tornado_id::Circulation],
        lineage: Option<&wxdata::detection_lineage::DetectionLineage>,
    ) {
        use wxdata::tornado_id::Tier;
        // A scan from the past says nothing about now: it neither alerts nor changes what the live
        // storm last alerted on.
        let scan = lineage.and_then(words::scanned);
        if words::past(scan, Utc::now()) {
            return;
        }
        let ids: Vec<_> = circulations.iter().map(|c| c.id.clone()).collect();
        let standing_in = lineage.is_some_and(|l| l.stand_in.is_some());
        let (fire, state) = tornado_alert_decision(self.tornado_alerted, &ids, standing_in);
        self.tornado_alerted = state;
        if let Some(t) = fire {
            let site = self.views[idx].site.clone().unwrap_or_default();
            let where_ = wxdata::sites::site_by_id(&site)
                .map(|s| {
                    let (km, bearing) = crate::geo::great_circle(
                        [s.longitude as f64, s.latitude as f64],
                        [t.lon, t.lat],
                    );
                    format!("{km:.0} km {} of {site}", cardinal(bearing))
                })
                .unwrap_or_else(|| format!("{:.2}, {:.2}", t.lat, t.lon));
            // What matters most on a phone: how far it is from you, or from a place you watch.
            let where_ = match nearest_watched(&self.watched_points(), t.lon, t.lat) {
                Some(near) => format!("{near}; {where_}"),
                None => where_,
            };
            let mut detail = vec![format!(
                "evidence {}",
                wxdata::evidence::out_of_100(t.score)
            )];
            if let Some(v) = t.vrot_ms {
                detail.push(format!("{:.0} kt rotation", v * 1.943_844));
            }
            if let Some(cc) = t.min_cc {
                detail.push(format!("debris CC down to {cc:.2}"));
            }
            log::info!(
                target: "wxdata::tornado_id",
                "{site}: {} — {where_} ({})",
                words::title(t.tier),
                detail.join(", ")
            );
            let title = banner_title(t.tier);
            let (official, _) = words::official(self.warnings_beside_markers(), t.lon, t.lat);
            let scan = words::when(scan, Utc::now());
            // One banner per tornado: a rise (Likely to Debris, or to Confirmed once the reports
            // load) replaces the card it raised before instead of stacking a second one about the
            // same storm.
            self.warning_banners
                .retain(|(event, _, _)| !is_tornado_detection_banner(event));
            self.banner(
                title.clone(),
                format!("{where_} ({}). {scan}. {official}.", detail.join(", ")),
            );
            let body = format!("{where_}. {scan}. {official}. {}", words::NOT);
            self.notify_alert(&title, &body, true);
            if self.settings.alert_sound {
                let sound = if t.tier >= Tier::Debris {
                    self.settings.tds_sound.clone()
                } else {
                    self.settings.rotation_sound.clone()
                };
                self.play_alert_urgent(&sound);
            }
        }
    }
}

/// How far a tornado at (`lon`, `lat`) is from the nearest watched point (your location when
/// alerts follow it, or a saved marker), when one is within [`NEAR_KM`]: "8 km WSW of Home". Your
/// own location wins over a marker that is only a little nearer, since that is where you are.
fn nearest_watched(points: &[WatchedPoint], lon: f64, lat: f64) -> Option<String> {
    let mut best: Option<(f64, f64, &WatchedPoint)> = None;
    for p in points {
        // From the place to the tornado: "the tornado is 8 km WSW of Home".
        let (km, bearing) = crate::geo::great_circle([p.lon, p.lat], [lon, lat]);
        let rank = if p.id == GPS_POINT_ID { km * 0.5 } else { km };
        if km <= NEAR_KM && best.is_none_or(|(r, _, _)| rank < r) {
            best = Some((rank, bearing, p));
        }
    }
    best.map(|(_, bearing, p)| {
        let (km, _) = crate::geo::great_circle([p.lon, p.lat], [lon, lat]);
        if km < 1.5 {
            format!("at {}", p.name)
        } else {
            format!("{km:.0} km {} of {}", cardinal(bearing), p.name)
        }
    })
}

/// Farthest a watched point can be from a tornado and still be named in its alert (km).
const NEAR_KM: f64 = 120.0;

/// The title of Tornado detection's banner and push. It opens with what it is: a lock screen may
/// show no more.
pub(crate) fn banner_title(tier: wxdata::tornado_id::Tier) -> String {
    format!("Experimental marker: {}", words::title(tier))
}

/// Whether a banner is one Tornado detection raised, as `tornado_alert` titles them.
pub(crate) fn is_tornado_detection_banner(event: &str) -> bool {
    event.starts_with("Experimental marker: ")
}

/// What Tornado detection alerts on, given the tier it last alerted on (`previous`) and this
/// volume's verdicts: the verdict to alert on, if any, and the state to keep. It alerts when the
/// best verdict reaches Likely or higher, or rises above what it alerted on; it stays quiet while
/// that holds; it resets once nothing is Likely or higher. While the original pipeline stands in
/// for a fused verdict (`standing_in`), nothing changes.
pub(crate) fn tornado_alert_decision(
    previous: Option<wxdata::tornado_id::Tier>,
    ids: &[wxdata::tornado_id::TornadoId],
    standing_in: bool,
) -> (
    Option<wxdata::tornado_id::TornadoId>,
    Option<wxdata::tornado_id::Tier>,
) {
    use wxdata::tornado_id::Tier;
    if standing_in {
        return (None, previous);
    }
    let best = ids
        .iter()
        .filter(|t| t.tier >= Tier::Likely)
        .max_by(|a, b| a.tier.cmp(&b.tier).then(a.score.total_cmp(&b.score)))
        .cloned();
    let state = best.as_ref().map(|t| t.tier);
    let fire = best.filter(|t| previous.is_none_or(|was| t.tier > was));
    (fire, state)
}

/// A held verdict's circulations, their members re-pointed at this volume's own couplets and
/// debris. A held verdict is often another volume's (the previous one, standing in while this
/// one's is computed), and its members' indices are into that volume's lists: read against this
/// one's they pointed at the wrong detection, or past the end, which panicked (an index out of
/// bounds in `pane_detect`, on a phone, whose slow read makes the stand-in common). Each member
/// keeps the detection of its kind at its own place (within about 10 m), or is dropped.
pub(crate) fn retie(
    mut circulations: Vec<wxdata::tornado_id::Circulation>,
    couplets: &[(f64, f64)],
    tds: &[(f64, f64)],
) -> Vec<wxdata::tornado_id::Circulation> {
    use wxdata::tornado_id::Evidence;
    let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4;
    for c in &mut circulations {
        c.members.retain_mut(|m| {
            let at = (m.lon, m.lat);
            let found = match m.evidence {
                Evidence::Rotation(_) => couplets
                    .iter()
                    .position(|&h| same(h, at))
                    .map(Evidence::Rotation),
                Evidence::Debris(_) => tds.iter().position(|&h| same(h, at)).map(Evidence::Debris),
            };
            match found {
                Some(e) => {
                    m.evidence = e;
                    true
                }
                None => false,
            }
        });
    }
    circulations
}

#[cfg(test)]
mod pass_lineage_corpus {
    /// The fused job on a real SAILS volume (Mayfield 2021, KPAH 03:23:49Z, the scientific
    /// corpus's cached copy), read as `compute_llsd` reads it: each earlier low-level pass comes
    /// back with its own sweeps' scan times, and the lineage lists them.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "cached corpus volume: writes the earlier passes' lineage for review"]
    fn earlier_passes_carry_their_own_scan_times_on_mayfield() {
        use wxdata::level2::{self, Moment};
        const TILTS: usize = 4;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let bytes = std::fs::read(root.join("scientific-corpus/KPAH20211211_032349_V06"))
            .expect("cached Mayfield volume (provision the scientific corpus first)");
        let scan = level2::decode_volume(bytes).unwrap();
        let time: chrono::DateTime<chrono::Utc> = "2021-12-11T03:23:49Z".parse().unwrap();
        let n = level2::elevation_angles(&scan).len();
        let tilts = |m: Moment| -> Vec<level2::BinnedSweep> {
            (0..n)
                .filter_map(|t| level2::bin_scan(&scan, m, t).ok())
                .collect()
        };
        let velocity: Vec<_> = (0..n)
            .filter_map(|t| level2::bin_scan_opts(&scan, Moment::Velocity, t, true).ok())
            .zip(tilts(Moment::Reflectivity))
            .take(TILTS)
            .collect();
        let dual_pol: Vec<_> = tilts(Moment::Reflectivity)
            .into_iter()
            .zip(tilts(Moment::CorrelationCoefficient))
            .take(TILTS)
            .collect();
        let zdr: Vec<_> = tilts(Moment::DifferentialReflectivity)
            .into_iter()
            .take(TILTS)
            .collect();
        // The newest pass's debris, as `compute_tds_uncached` reads it (every ZDR tilt offered;
        // the lowest is the one that counts).
        let newest_debris = wxdata::detection_lineage::debris_input_coverage(
            dual_pol.clone(),
            tilts(Moment::DifferentialReflectivity),
        );
        let low = level2::elevation_angles(&scan)[0];
        let is_low = |s: &level2::BinnedSweep| (s.elevation_deg - low).abs() < 0.15;
        let lowest = wxdata::low_passes::Lowest {
            velocity: velocity.first().is_some_and(|(v, _)| is_low(v)),
            dual_pol: dual_pol.first().is_some_and(|(z, _)| is_low(z)),
            zdr: zdr.first().is_some_and(is_low),
        };
        let passes = wxdata::low_passes::passes(&scan, time);
        assert!(passes.len() >= 2, "a SAILS volume: {passes:?}");
        let newest = passes.last().unwrap().time;
        let (steps, newest_inputs) = super::pass_columns(
            std::sync::Arc::new(scan),
            passes.clone(),
            newest,
            velocity,
            dual_pol,
            zdr,
            lowest,
        );
        let earlier: Vec<_> = steps.into_iter().filter_map(|s| s.lineage).collect();
        assert_eq!(earlier.len(), passes.len() - 1, "every earlier pass, once");
        for (p, pass) in earlier.iter().zip(&passes) {
            assert_eq!(p.time, pass.time);
            // Its own lowest tilt was scanned at the pass's time, before the newest pass.
            let (start, _) = p.inputs.as_ref().unwrap().acquisition_range_ms().unwrap();
            assert!(start <= p.time.timestamp_millis() + 1_000, "{p:?}");
            assert!(p.time < newest);
            assert!(p.debris_inputs.is_some(), "Mayfield has dual-pol");
        }
        let lineage = wxdata::detection_lineage::DetectionLineage {
            pipeline: wxdata::detection_lineage::Pipeline::Fused,
            algorithms: wxdata::detection_lineage::fused_algorithms(),
            site: Some("KPAH".into()),
            volume: "KPAH20211211_032349_V06".into(),
            volume_time: Some(time),
            inputs: newest_inputs,
            debris_inputs: newest_debris,
            earlier_passes: earlier,
            counted_passes: Vec::new(),
            stand_in: None,
        };
        let destination = root.join("parity-review/m1.4");
        std::fs::create_dir_all(&destination).unwrap();
        std::fs::write(
            destination.join("mayfield-earlier-passes.txt"),
            lineage.lines().join("\n") + "\n",
        )
        .unwrap();
        std::fs::write(
            destination.join("mayfield-earlier-passes.json"),
            serde_json::to_string_pretty(&lineage.to_json()).unwrap(),
        )
        .unwrap();
    }
}

#[cfg(test)]
mod tornado_alert_tests {
    use super::{is_tornado_detection_banner, tornado_alert_decision};

    #[test]
    fn a_rise_replaces_the_tornado_banner_and_leaves_the_others() {
        for tier in [Tier::Possible, Tier::Likely, Tier::Debris, Tier::Confirmed] {
            assert!(is_tornado_detection_banner(&super::banner_title(tier)));
        }
        // An NWS warning banner, or anything else, is not one.
        assert!(!is_tornado_detection_banner("Tornado Warning"));
        assert!(!is_tornado_detection_banner("\u{26a0} Tornado Emergency"));
    }
    use wxdata::tornado_id::{Tier, TornadoId};

    fn id(tier: Tier, score: f32) -> TornadoId {
        TornadoId {
            lon: -97.5,
            lat: 35.3,
            tier,
            score,
            terms: Vec::new(),
            vrot_ms: None,
            min_cc: None,
            reasons: Vec::new(),
        }
    }

    #[test]
    fn it_alerts_on_likely_or_higher_once_and_again_only_when_it_rises() {
        // Possible alone never alerts.
        let (fire, state) = tornado_alert_decision(None, &[id(Tier::Possible, 0.4)], false);
        assert!(fire.is_none() && state.is_none());
        // Likely alerts, once.
        let (fire, state) = tornado_alert_decision(None, &[id(Tier::Likely, 0.65)], false);
        assert_eq!(fire.map(|t| t.tier), Some(Tier::Likely));
        let (fire, state) = tornado_alert_decision(state, &[id(Tier::Likely, 0.70)], false);
        assert!(fire.is_none(), "the same tier again stays quiet");
        // Debris beside it raises it: alert again.
        let (fire, state) = tornado_alert_decision(
            state,
            &[id(Tier::Likely, 0.7), id(Tier::Debris, 0.8)],
            false,
        );
        assert_eq!(fire.map(|t| t.tier), Some(Tier::Debris));
        // A stand-in volume decides nothing.
        let (fire, held) = tornado_alert_decision(state, &[], true);
        assert!(fire.is_none());
        assert_eq!(held, Some(Tier::Debris));
        // It ends, and a new one alerts afresh.
        let (_, state) = tornado_alert_decision(held, &[id(Tier::Possible, 0.35)], false);
        assert!(state.is_none());
        let (fire, _) = tornado_alert_decision(state, &[id(Tier::Likely, 0.62)], false);
        assert!(fire.is_some());
    }
}

/// The passes behind each verdict at `at`, for its lineage (1008.md A4).
fn counted_passes(
    passes: &wxdata::llsd_analyst::PassConfirmation,
    analysed: &[wxdata::llsd_analyst::Analysed],
    at: impl Iterator<Item = (f64, f64)>,
) -> Vec<wxdata::detection_lineage::VerdictPasses> {
    at.map(|(lon, lat)| wxdata::detection_lineage::VerdictPasses {
        lon,
        lat,
        passes: passes.counted_at(analysed, lon, lat),
    })
    .filter(|v| !v.passes.is_empty())
    .collect()
}

#[cfg(test)]
mod held_fused_tests {
    use super::{held_fused, HeldFused};
    use wxdata::detection_lineage::{DetectionLineage, Pipeline};

    fn held(volume: &str) -> HeldFused {
        HeldFused {
            circulations: Vec::new(),
            ids: Vec::new(),
            lineage: DetectionLineage {
                pipeline: Pipeline::Fused,
                algorithms: wxdata::detection_lineage::fused_algorithms(),
                site: Some("KTLX".into()),
                volume: volume.into(),
                volume_time: None,
                inputs: None,
                debris_inputs: None,
                earlier_passes: Vec::new(),
                counted_passes: Vec::new(),
                stand_in: None,
            },
        }
    }

    /// Fused never gives way to the original pipeline: a frame shows its own kept fused verdict,
    /// a live volume the previous volume's, and a loop frame never read whole shows none.
    #[test]
    fn a_fused_frame_without_its_verdict_shows_a_kept_fused_one_or_none() {
        let (h, why) = held_fused(Some(held("A")), true, || Some(held("B")));
        assert_eq!(h.unwrap().lineage.volume, "A");
        assert!(why.contains("loop frame"));
        let (h, _) = held_fused(Some(held("A")), false, || None);
        assert_eq!(h.unwrap().lineage.volume, "A");
        let (h, why) = held_fused(None, false, || Some(held("B")));
        assert_eq!(h.unwrap().lineage.volume, "B");
        assert!(why.contains("previous volume"));
        let (h, why) = held_fused(None, false, || None);
        assert!(h.is_none() && why.contains("still being computed"));
        // A loop frame does not borrow another volume's: its markers would be in the wrong place.
        let (h, _) = held_fused(None, true, || Some(held("B")));
        assert!(h.is_none());
        // Every result is fused.
        for (own, light) in [(Some(held("A")), true), (None, false)] {
            if let (Some(h), _) = held_fused(own, light, || Some(held("B"))) {
                assert_eq!(h.lineage.pipeline, Pipeline::Fused);
            }
        }
    }
}

#[cfg(test)]
mod retie_tests {
    use super::retie;
    use wxdata::tornado_id::{Circulation, Evidence, Member};

    fn member(evidence: Evidence, lon: f64, lat: f64) -> Member {
        Member {
            evidence,
            lon,
            lat,
            confidence: 0.5,
            km: 0.0,
        }
    }

    /// The crash report's case: a held verdict from a volume with more detections than this
    /// one. Its members come back pointing into this volume's lists, or not at all.
    #[test]
    fn a_held_verdicts_members_point_into_this_volumes_lists() {
        let couplets = [(-97.5, 35.2), (-97.4, 35.3)];
        let tds = [(-97.4, 35.3)];
        let held = vec![Circulation {
            id: wxdata::tornado_id::TornadoId {
                lon: -97.4,
                lat: 35.3,
                tier: wxdata::tornado_id::Tier::Possible,
                score: 0.5,
                terms: vec![],
                vrot_ms: None,
                min_cc: None,
                reasons: vec![],
            },
            members: vec![
                // Same place, another index: re-pointed.
                member(Evidence::Rotation(7), -97.4, 35.3),
                member(Evidence::Debris(7), -97.4, 35.3),
                // Nothing here this volume: dropped.
                member(Evidence::Rotation(3), -96.0, 36.0),
            ],
        }];
        let got = retie(held, &couplets, &tds);
        let e: Vec<Evidence> = got[0].members.iter().map(|m| m.evidence).collect();
        assert_eq!(e, [Evidence::Rotation(1), Evidence::Debris(0)]);
    }
}

#[cfg(test)]
mod nearest_watched_tests {
    use super::*;

    fn at(id: &str, name: &str, lon: f64, lat: f64) -> WatchedPoint {
        WatchedPoint {
            id: id.into(),
            name: name.into(),
            lon,
            lat,
            radius_mi: 20.0,
        }
    }

    #[test]
    fn an_alert_names_the_nearest_place_you_watch() {
        let home = || at("h", "Home", -97.5, 35.3);
        let work = at("w", "Work", -97.0, 35.3);
        // About 9 km west of Home, 54 of Work.
        let got = nearest_watched(&[work, home()], -97.59, 35.27).unwrap();
        assert_eq!(got, "9 km W of Home");
        // Your own location is named before a marker barely nearer.
        let me = at(GPS_POINT_ID, "my location", -97.65, 35.27);
        let got = nearest_watched(&[home(), me], -97.59, 35.27).unwrap();
        assert_eq!(got, "5 km E of my location");
        assert_eq!(
            nearest_watched(&[home()], -97.5, 35.3).as_deref(),
            Some("at Home")
        );
        // Nothing near: nothing said.
        assert_eq!(nearest_watched(&[home()], -90.0, 40.0), None);
        assert_eq!(nearest_watched(&[], -97.5, 35.3), None);
    }
}

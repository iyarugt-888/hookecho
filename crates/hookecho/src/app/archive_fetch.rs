//! Loading and showing archive volumes: what `archive_loads` decides, carried out. One path in,
//! [`HookEchoApp::spawn_load`] to the scan cache, and from there to the screen only for the volume
//! selected at that moment ([`HookEchoApp::sync_archive_frame`]).

use super::*;

/// How far along a playing loop's own order prefetch looks for frames it has not kept yet.
const LONG_LOOP_LOOKAHEAD: usize = 16;

/// Frames kept loaded ahead of an ordinary playing loop, whose cache cannot hold a longer run.
const LOOP_LOOKAHEAD: usize = 3;

/// When a volume started: as its name says, or its own first radial for a name that does not say.
/// Never the present, which would date an old scan as a new one.
fn volume_time(id: &Identifier, scan: &Scan) -> DateTime<Utc> {
    let first = || {
        let radials = scan.sweeps().iter().flat_map(|s| s.radials());
        let ms = radials.map(|r| r.collection_timestamp()).min()?;
        DateTime::from_timestamp_millis(ms)
    };
    id.date_time().or_else(first).unwrap_or_default()
}

impl HookEchoApp {
    /// Show the volume at the playhead if it is loaded, and load it if not, then those near it.
    /// It reads the playhead afresh each time, so nothing that arrives late can be shown for the
    /// wrong selection. Only [`Self::leave_archive`] shows an archive volume besides.
    pub(super) fn sync_archive_frame(&mut self, idx: usize, ctx: &egui::Context) {
        let v = &self.views[idx];
        let (Some(site), Some(id)) = (v.site.clone(), v.timeline.current().cloned()) else {
            // The forecast tail, or a listing still on its way.
            if book(&self.archive_loads).wanted(idx).is_some() {
                self.views[idx].loading = false;
            }
            book(&self.archive_loads).release(idx);
            return;
        };
        let name = id.name().to_string();
        if book(&self.archive_loads).select(idx, &site, &id) {
            // Whatever went wrong or was loading was about another volume.
            let v = &mut self.views[idx];
            v.error = None;
            v.loading = false;
        }
        let light_ok = self.light_ok(idx);
        // A light loop frame on screen stands until the loop stops (or needs the whole
        // volume for 3D, Max or Clean); then the full volume replaces it.
        let need = match self.views[idx].volume.as_ref() {
            Some(v) if v.name == name => v.light && !light_ok,
            _ => true,
        };
        let light = self.light_frame(idx, &name).filter(|_| light_ok);
        let missing = need && light.is_none() && !self.scan_cache.contains(&name);
        // Strict playback owns publication, but still needs the demand loader to
        // fetch missing scans ahead of neighbouring and background jobs.
        if need && !missing && !self.strict_owns(idx) {
            if let Some(scan) = self.scan_cache.get(&name).map(Arc::clone) {
                wxdata::stats::bump(wxdata::stats::Counter::ScanCacheHits);
                self.remember_light(idx, &name, &scan);
                self.show_archive_volume(idx, &id, scan);
            } else if let Some(light) = light {
                let time = volume_time(&id, &light);
                let v = &mut self.views[idx];
                v.show_light_volume(light, name, time);
                v.loading = false;
                v.error = None;
                self.pane_shown.remove(&idx);
            }
        }
        let near = self.frames_near(idx);
        let playing = self.views[idx].timeline.playing;
        book(&self.archive_loads).want(idx, missing, near, playing);
        self.load_selected(idx, id, ctx);
        // Pull neighbouring frames in behind the playhead, on slots of their own. Without this,
        // playback is a serial download per frame with the loop stalled between, and scrubbing,
        // which runs this same path paused, was a cold download per step.
        self.prefetch_frames(idx, ctx);
        // The trail's window can reach past what the loop keeps; fetch it, bounded.
        self.prefetch_trail_window(idx, ctx);
    }

    /// Pane `idx` is live and not looping: its display belongs to the live feed. The one archive
    /// volume it may still take is the newest one, asked for just before it went live, and only
    /// over something older.
    pub(super) fn leave_archive(&mut self, idx: usize) {
        let Some(wanted) = book(&self.archive_loads).wanted(idx).map(str::to_string) else {
            book(&self.archive_loads).release(idx);
            return;
        };
        let v = &mut self.views[idx];
        v.loading = false; // or the live poll would wait for the archive
        let head = v.timeline.current().filter(|id| id.name() == wanted);
        let head = head.cloned().filter(|id| {
            let shown = v.volume.as_ref().map(|vol| vol.time);
            shown.is_none_or(|shown| id.date_time().is_some_and(|t| t > shown))
        });
        if let Some(id) = head {
            if let Some(scan) = self.scan_cache.get(&wanted).map(Arc::clone) {
                self.show_archive_volume(idx, &id, scan);
            } else if book(&self.archive_loads).contains_key(&wanted) {
                book(&self.archive_loads).want(idx, true, Vec::new(), false);
                return;
            }
        }
        book(&self.archive_loads).release(idx);
    }

    pub(super) fn show_archive_volume(&mut self, idx: usize, id: &Identifier, scan: Arc<Scan>) {
        let time = volume_time(id, &scan);
        let v = &mut self.views[idx];
        v.show_volume(scan, id.name().to_string(), time);
        v.loading = false;
        v.error = None;
        v.clamp_tilt();
        v.clamp_moment();
        self.pane_shown.remove(&idx);
    }

    /// The volumes to have ready around pane `idx`'s playhead, most wanted first.
    fn frames_near(&self, idx: usize) -> Vec<String> {
        let tl = &self.views[idx].timeline;
        let light_ok = self.light_ok(idx);
        let near = if light_ok {
            // A long loop: the frames playback reaches next, in its own order and well ahead,
            // skipping those already kept light, so the first pass fills while it plays.
            crate::loop3d::upcoming(tl, LONG_LOOP_LOOKAHEAD)
        } else if tl.playing {
            crate::loop3d::upcoming(tl, LOOP_LOOKAHEAD)
        } else {
            let travel = book(&self.archive_loads).travel(idx);
            archive_loads::neighbours(tl.playhead, tl.frames.len(), travel)
        };
        near.into_iter()
            .filter_map(|i| Some(tl.frames.get(i)?.name().to_string()))
            .filter(|name| !light_ok || self.light_frame(idx, name).is_none())
            .collect()
    }

    /// Load the volume pane `idx` has selected, when the pane cannot show it yet, ahead of
    /// everything else.
    fn load_selected(&mut self, idx: usize, id: Identifier, ctx: &egui::Context) {
        let now = Instant::now();
        let ask = book(&self.archive_loads).ask(idx, now);
        let v = &mut self.views[idx];
        match ask {
            archive_loads::Ask::Nothing => {}
            archive_loads::Ask::Wait => v.loading = true,
            archive_loads::Ask::Start => {
                v.loading = true;
                wxdata::stats::bump(wxdata::stats::Counter::ScanCacheMisses);
                self.spawn_load(idx, id, false, ctx);
            }
            archive_loads::Ask::Failed { error, retry_in } => {
                v.loading = false;
                // The newest archive volume is published while the radar is still writing it, so
                // one without its VCP message yet is not finished, not broken.
                match error {
                    Some(e) if e.contains("missing coverage pattern") => {
                        log::debug!("{} not complete yet: {e}", id.name());
                    }
                    Some(e) => v.error = Some(e),
                    None => {}
                }
                ctx.request_repaint_after(retry_in);
            }
        }
    }

    /// Start loading the volumes near pane `idx`'s playhead into the scan cache, as slots allow,
    /// so neither playback nor scrubbing is a serial download per frame.
    pub(super) fn prefetch_frames(&mut self, idx: usize, ctx: &egui::Context) {
        let as_set = self.strict_owns(idx);
        loop {
            let held = |name: &str| self.scan_cache.contains(name);
            let next = book(&self.archive_loads).next_neighbour(idx, as_set, Instant::now(), held);
            let Some(name) = next else { return };
            self.spawn_load(idx, Identifier::new(name), false, ctx);
        }
    }

    /// Load one volume into the scan cache for a tool that is owed it wherever the playhead goes,
    /// unless it is already cached or in flight.
    pub(super) fn spawn_prefetch(&mut self, idx: usize, id: Identifier, ctx: &egui::Context) {
        if self.scan_cache.contains(id.name()) || book(&self.archive_loads).adopt(id.name()) {
            return;
        }
        self.spawn_load(idx, id, true, ctx);
    }

    /// Load a volume a strict set needs that no pane has selected. It belongs to that set, not to
    /// a tool: once the set is given up it is dropped like any other volume nobody wants.
    pub(super) fn spawn_for_set(&mut self, idx: usize, id: Identifier, ctx: &egui::Context) {
        self.spawn_load(idx, id, false, ctx);
    }

    /// Read or download a volume the timeline names, decode it, and send it to the scan cache.
    /// Dropped by the book when nothing wants it before it is decoded.
    fn spawn_load(&self, view: usize, id: Identifier, background: bool, ctx: &egui::Context) {
        let Some(site) = self.views[view].site.clone() else {
            return;
        };
        let name = id.name().to_string();
        let loads = self.archive_loads.clone();
        let (token, registration) = book(&loads).begin(&name, background, Instant::now());
        let (tx, ctx) = (self.msg_tx.clone(), ctx.clone());
        self.spawner.spawn(async move {
            let raw = wxdata::task::timeout(
                VOLUME_TIMEOUT,
                crate::volume::read(id, true, crate::paths::cache_dir()),
            );
            let Ok(raw) = futures_util::future::Abortable::new(raw, registration).await else {
                return; // dropped, and out of the book already
            };
            let decoded = match raw.unwrap_or_else(Err) {
                Ok(raw) => {
                    let downloaded = raw.downloaded();
                    if !book(&loads).decoding(&name, token, downloaded, Instant::now()) {
                        return;
                    }
                    wxdata::task::timeout(VOLUME_TIMEOUT, raw.decode())
                        .await
                        .unwrap_or_else(Err)
                }
                Err(e) => Err(e),
            };
            match decoded {
                Ok(scan) => {
                    book(&loads).landed(&name, token, Instant::now());
                    let _ = tx.send(DataMsg::Loaded {
                        view,
                        site,
                        name,
                        token,
                        scan,
                    });
                }
                Err(e) => {
                    log::debug!("{name} did not load: {e}");
                    book(&loads).failed(&name, token, e.to_string(), Instant::now());
                }
            }
            ctx.request_repaint();
        });
    }

    /// Take a loaded volume into the scan cache, if a pane still shows its radar.
    pub(super) fn archive_volume_loaded(
        &mut self,
        view: usize,
        site: &str,
        name: String,
        token: u64,
        scan: Scan,
    ) {
        book(&self.archive_loads).received(&name, token);
        let shows = |v: &MapView| v.site.as_deref() == Some(site);
        if !self.views.iter().any(shows) {
            return;
        }
        if self.views.get(view).is_some_and(shows) {
            self.remember_light(view, &name, &scan);
        }
        self.scan_cache.put(name, Arc::new(scan));
    }

    /// Fill the loop window *backwards* from the head, for the browser's opening auto-play.
    ///
    /// Ordinary prefetch only looks ahead of the playhead, which is the right thing once a loop is
    /// running and useless before one starts: at the live head there is nothing ahead. This walks
    /// back from the newest frame instead, under the same in-flight budget, so the visitor's first
    /// volume is the current one and the recent past fills in behind it.
    pub(super) fn backfill_loop_frames(&mut self, idx: usize, ctx: &egui::Context) {
        let tl = &self.views[idx].timeline;
        let window = tl.live_window.max(1);
        let start = tl.frames.len().saturating_sub(window);
        let tail: Vec<Identifier> = tl.frames[start..].iter().rev().cloned().collect();
        for id in tail {
            if book(&self.archive_loads).is_full() {
                break;
            }
            self.spawn_prefetch(idx, id, ctx);
        }
    }
}

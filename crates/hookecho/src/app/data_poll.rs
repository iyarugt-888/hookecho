//! Delivery of radar data messages (volumes, frame lists, live chunks and progress) into the panes.
//! Moved out of `app.rs` unchanged (ROADMAP_2 §7).

use super::*;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "delivery_fault_tests.rs"]
mod delivery_fault_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "live_failover_tests.rs"]
mod live_failover_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "live_fault_matrix_tests.rs"]
mod live_fault_matrix_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "live_presentation_tests.rs"]
mod live_presentation_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "live_observe_tests.rs"]
mod live_observe_tests;

impl HookEchoApp {
    pub(crate) fn poll_messages(&mut self) {
        self.drain_feed_errors();
        while let Ok(msg) = self.msg_rx.try_recv() {
            let idx = msg.view();
            // LiveEnded must be handled even after a site change (to drop the stream handle).
            if let DataMsg::LiveEnded {
                view,
                gen,
                lost,
                error,
                ..
            } = msg
            {
                self.live_ended(view, gen, lost, error);
                continue;
            }
            // So must a loaded archive volume, to give its slot back.
            if let DataMsg::Loaded {
                view,
                site,
                name,
                token,
                scan,
            } = msg
            {
                self.archive_volume_loaded(view, &site, name, token, scan);
                continue;
            }
            if let DataMsg::FirstTilt {
                site,
                name,
                token,
                tilt,
            } = msg
            {
                self.first_tilt_arrived(&site, name, token, tilt);
                continue;
            }
            if idx >= self.views.len() || self.views[idx].site.as_deref() != Some(msg.site()) {
                if let (DataMsg::Live { .. }, Some(v)) = (&msg, self.views.get_mut(idx)) {
                    v.live_tally.rejected_retired += 1;
                }
                continue; // view gone or its site changed since the fetch spawned
            }
            if let DataMsg::Live { gen, .. } | DataMsg::LiveProgress { gen, .. } = &msg {
                if !self.live_session.accepts_delivery(idx, *gen, &self.views) {
                    // Intake precedes manage_stream: a just-scrubbed/looping pane can still
                    // have the old transport generation. Neither gates nor progress own it.
                    if matches!(msg, DataMsg::Live { .. }) {
                        let current = self.live_session.accepts(idx, *gen);
                        let tally = &mut self.views[idx].live_tally;
                        if current {
                            tally.rejected_not_live += 1;
                        } else {
                            tally.rejected_retired += 1;
                        }
                    }
                    continue;
                }
            }
            match msg {
                DataMsg::Volume {
                    view,
                    name,
                    time,
                    scan,
                    live_poll,
                    ..
                } => {
                    let scan = Arc::new(scan);
                    self.scan_cache.put(name.clone(), Arc::clone(&scan));
                    // Strict linked playback shows it from the cache, with its linked views.
                    let strict = self.strict_owns(view);
                    let v = &mut self.views[view];
                    // A completed fetch may belong to a cursor the user has since left. Keep
                    // the scan in cache for a later revisit, but never paint it over the frame
                    // now selected (including a late live poll after an archive scrub).
                    if !v.timeline.accepts_fetched_volume(&name, live_poll) {
                        v.loading = false;
                        continue;
                    }
                    let previous_provider = v.live_scan.provider.clone();
                    let reason = v.live_scan.poll_reason();
                    // Compared with the stream's clock, which dates an update by its end. The
                    // volume's start would lose to the partial copy of the same volume that a
                    // dead stream left on screen.
                    let newest_radial = wxdata::live::newest_radial_clock(&scan, time);
                    let source_end = newest_radial.unwrap_or(time);
                    if live_poll && v.timeline.following && !v.accept_live(&name, source_end) {
                        v.live_tally.rejected_polls += 1;
                        v.loading = false;
                        continue;
                    }
                    if live_poll && v.timeline.following {
                        if let Some(from) = previous_provider
                            .filter(|from| v.live_scan.provider.as_deref() != Some(from.as_str()))
                        {
                            log::info!(
                                target: "hookecho::radar_provider_manager",
                                "{}: provider switch {from} -> Completed-volume poll: {reason}",
                                v.site.as_deref().unwrap_or("?"),
                            );
                            v.live_scan.set_switch_reason(reason);
                            v.restart_live_timings();
                            v.live_tally.source_changes += 1;
                        }
                    }
                    let looping = v.timeline.live_looping();
                    // A newly-arrived live head (following): roll the day at UTC midnight, or grow
                    // the frame list so the loop window slides forward. A frame-fetch result for a
                    // scrubbed/loop-display frame is older than the head and isn't a new head.
                    //
                    // This is *not* the same question as `live_poll`: the bucket listing
                    // (`DataMsg::Frames`) can independently learn this exact name before this
                    // fetch completes, so "new to `t.frames`" and "came from the live poll" can
                    // disagree — both checks exist because each answers a different question.
                    let new_head = v.timeline.following
                        && v.site.as_deref().is_some_and(wxdata::sites::is_nexrad)
                        && {
                            let last_time = v.timeline.frames.last().and_then(|id| id.date_time());
                            if time.date_naive() != v.timeline.date {
                                v.timeline.date = time.date_naive(); // re-list fires via frames_key
                                true
                            } else if last_time.is_none_or(|t| time > t)
                                && v.timeline.frames.last().map(|id| id.name())
                                    != Some(name.as_str())
                            {
                                v.timeline.append_head(Identifier::new(name.clone()));
                                true
                            } else {
                                false
                            }
                        };
                    log::debug!(
                        target: "hookecho::live_sweep",
                        "{}: volume loaded {name} ({time}), live_poll={live_poll}",
                        v.site.as_deref().unwrap_or("?"),
                    );
                    // While looping, the playhead frame owns the display: a new head is only
                    // appended, and a poll that returns the head already listed must not paint
                    // it over an older loop frame either (it did, every poll, so a live loop kept
                    // snapping to its newest scan between frames). Every other case updates the
                    // displayed volume.
                    if !strict
                        && (!looping
                            || (!new_head
                                && v.timeline.current().is_some_and(|id| id.name() == name)))
                    {
                        v.show_volume(scan, name, time);
                    }
                    // A stale in-flight poll completing after the user scrubbed away from live is
                    // simply not recorded — `following` is checked at the only point that matters,
                    // when the result actually lands, rather than trusted from when the fetch
                    // started.
                    if live_poll && v.timeline.following {
                        v.last_live_arrival = newest_radial.map(|newest| (Utc::now(), newest));
                    }
                    v.loading = false;
                    v.error = None;
                    v.clamp_tilt();
                    v.clamp_moment();
                    self.pane_shown.remove(&view);
                    self.scan_chime(view, time);
                }
                DataMsg::Frames {
                    view,
                    site,
                    date,
                    frames,
                } => {
                    let v = &mut self.views[view];
                    if v.timeline.date == date && v.site.as_deref() == Some(site.as_str()) {
                        v.timeline.listing = false;
                        v.timeline.set_frames(frames, (site, date));
                        self.pane_shown.remove(&view);
                    }
                }
                DataMsg::Live {
                    view,
                    gen: _accepted_generation,
                    name,
                    time,
                    received_at,
                    transfer,
                    radial_coverage,
                    scan,
                    changed,
                    retries,
                    decode_time,
                    ..
                } => {
                    let v = &mut self.views[view];
                    if v.timeline.playing {
                        v.live_tally.rejected_not_live += 1;
                        continue; // looping pane owns its displayed frame (cf. Volume above)
                    }
                    let source_clock =
                        wxdata::live::update_source_clock(time, radial_coverage.as_ref());
                    // The same update again after a reconnect. A relay numbers its updates afresh
                    // on each connection, but dates them by their newest radial.
                    let repeated = v.live_scan.volume_time == Some(time)
                        && (v.live_scan.volume.as_deref() == Some(name.as_str())
                            || (radial_coverage.is_some() && source_clock == time));
                    if !v.accept_live(&name, time) {
                        v.live_tally.rejected_older += 1;
                        continue; // late chunk from an older volume cannot reverse display time
                    }
                    v.live_sweep = radial_coverage.as_ref().and_then(|coverage| {
                        live_sweep::LiveSweep::capture(&scan, v.site.as_deref(), coverage)
                    });
                    // Only the feed's own statement counts: `time` is an upload or end time.
                    let volume_start_unix_ms = radial_coverage
                        .as_ref()
                        .and_then(|coverage| coverage.progress.volume_start_ms);
                    let raw_acquisition = radial_coverage
                        .as_ref()
                        .map(crate::render::live_trace::RawAcquisition::from_coverage);
                    let last_radial = raw_acquisition
                        .as_ref()
                        .and_then(|raw| raw.last_radial_unix_ms())
                        .and_then(DateTime::from_timestamp_millis);
                    let acquisition = radial_coverage
                        .and_then(|coverage| v.live_scan.capture_acquisition(coverage, Utc::now()));
                    v.live_render_started = received_at.filter(|_| !repeated);
                    log::debug!(
                        target: "hookecho::live_sweep",
                        "{}: live chunk merged into {name} ({time}), {} tilt(s) changed, \
                         decode {}, {retries} retr{}",
                        v.site.as_deref().unwrap_or("?"),
                        changed.len(),
                        decode_time.map(|d| format!("{:.0} ms", d.as_secs_f64() * 1000.0))
                            .unwrap_or_else(|| "not measured".into()),
                        if retries == 1 { "y" } else { "ies" },
                    );
                    match &mut v.volume {
                        Some(vol) => {
                            vol.apply_live_captured(scan, name, time, &changed, acquisition)
                        }
                        None => {
                            v.volume =
                                Some(Volume::from_live_captured(scan, name, time, acquisition))
                        }
                    }
                    v.live_scan_revision = v.live_scan_revision.wrapping_add(1);
                    self.live_session.record_accepted_delivery(
                        view,
                        _accepted_generation,
                        source_clock,
                        v,
                    );
                    if raw_acquisition
                        .as_ref()
                        .is_some_and(|raw| raw.unknown_clock_radials > 0)
                    {
                        v.live_tally.unknown_clock_revisions += 1;
                    }
                    if repeated {
                        v.live_tally.repeated += 1;
                    } else {
                        v.live_tally.accepted += 1;
                        v.live_queue_timings.accept_revision(
                            crate::render::live_trace::RevisionIdentity {
                                receiver_pane: view,
                                site: v.site.clone(),
                                provider: v.live_scan.provider.clone(),
                                volume: v.live_scan.volume.clone().unwrap_or_default(),
                                volume_start_unix_ms,
                                accepted_revision: v.live_scan_revision,
                                raw_acquisition,
                            },
                            received_at,
                            transfer.map(|t| *t),
                            decode_time,
                        );
                    }
                    // Phase B5's "follow newest low-level cut": jump to the lowest tilt the
                    // instant a sweep there lands, including a SAILS/MRLE mid-volume rescan,
                    // rather than waiting for the tilt already selected or the volume as a whole.
                    if v.follow_lowest_cut
                        && v.timeline.following
                        && v.volume
                            .as_ref()
                            .is_some_and(|vol| vol.changed_includes_lowest_tilt(&changed))
                    {
                        v.tilt = 0;
                    }
                    // Follow the live sweep: when a new sweep's first chunk has merged (so its
                    // tilt exists to show), move to it — once per sweep, so a tilt picked by hand
                    // mid-sweep holds until the radar starts the next one.
                    v.follow_sweep();
                    if !repeated {
                        v.last_live_arrival = last_radial.map(|last| (Utc::now(), last));
                    }
                    // `LiveProgress` immediately precedes this partial merge. Keep it: the
                    // scrubber needs to describe the chunk now on screen. The map marker owns
                    // the accepted native radial geometry separately, without angular prediction.
                    // Stream end and site changes clear it, so it cannot linger indefinitely.
                    v.live_retries = retries;
                    v.last_decode_time = decode_time;
                    let now = Utc::now();
                    if !repeated {
                        v.live_history.push_back((
                            now,
                            last_radial.map(|last| (now - last).num_milliseconds() as f32 / 1000.0),
                            decode_time.map(|d| d.as_secs_f32() * 1000.0),
                        ));
                    }
                    while v.live_history.len() > crate::view::LIVE_HISTORY {
                        v.live_history.pop_front();
                    }
                    v.loading = false;
                    v.error = None;
                    v.clamp_tilt();
                    v.clamp_moment();
                    // A healthy stream pushes the poll deadline forward — this line IS the
                    // fallback: if the stream dies, interval polling resumes on schedule.
                    v.last_poll = Some(Instant::now());
                    self.pane_shown.remove(&view);
                    self.scan_chime(view, time);
                }
                DataMsg::UpToDate { view, .. } => self.views[view].loading = false,
                DataMsg::Error { view, err, .. } => {
                    let v = &mut self.views[view];
                    v.loading = false;
                    if !v.timeline.following {
                        // A poll from before the pane left live: not about the volume it shows.
                        continue;
                    }
                    // The newest archive volume is published while the radar is still writing it,
                    // so the head can briefly lack its VCP message. That is a "not finished yet",
                    // not a failure: the next poll gets a complete file a minute later. Showing a
                    // red chip for it left the map looking broken while nothing was wrong.
                    if err.contains("missing coverage pattern") {
                        log::debug!("head volume not complete yet: {err}");
                    } else {
                        v.error = Some(err);
                    }
                }
                DataMsg::LiveProgress { view, progress, .. } => {
                    self.views[view].observe_live_progress(progress, Utc::now(), Instant::now());
                }
                DataMsg::LiveEnded { .. } | DataMsg::Loaded { .. } | DataMsg::FirstTilt { .. } => {
                    unreachable!("handled above")
                }
            }
        }
    }
}

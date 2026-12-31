//! Strict linked playback: the linked radar panes, the cross-section and the 3D views move to a
//! new scan in one step, and only when every one of them has accepted that scan and revision.
//!
//! Strict is the default. Fluid playback, a choice for this session, swaps the map as soon as its
//! scan is decoded; the section and the 3D follow when their own work lands, each under its own
//! time, and the map says which of them are on another scan (`view_times`). Strict playback
//! prepares the next scan off screen in a [`Stage`] while the last complete set stays up, then
//! installs all of it at the start of a pass, before any view is painted ([`commit`]).
//!
//! One worker builds sections and grids. A result is kept only if it answers the key its stage
//! wants *now*, so a scrub, a radar or a palette change makes the old result neutral. No wait is
//! open-ended: a scan that fails or outlasts [`FETCH_HOLD`], or a build that outlasts
//! [`BUILD_HOLD`], is passed over by playback with the reason on screen. A build that finishes
//! with nothing to show is an answer for its scan, not something to wait for.
//!
//! [`commit`]: HookEchoApp::commit_stage
use super::standalone_volume::{VolumeBuilt, VolumeKey};
use super::*;
use crate::loop3d::SourceKey;
use crate::stage_clock::timed;
use std::collections::BTreeMap;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;
use wxdata::level2::temporal::TemporalPolicy;

/// How long playback waits for a stage's scans before passing the frame over.
const FETCH_HOLD: Duration = Duration::from_secs(20);
/// How long it waits for the builds, once the scans are here.
const BUILD_HOLD: Duration = Duration::from_secs(60);
/// How soon a scan that failed is asked for again while the playhead stays on it.
const FETCH_RETRY: Duration = Duration::from_secs(10);
/// A finished download leaves the in-flight book just before its scan reaches the cache.
const DELIVERY_GRACE: Duration = Duration::from_millis(500);
/// How often held playback looks again; workers also ask for a repaint when they finish.
pub(super) const HELD_REPAINT: Duration = Duration::from_millis(50);
/// The same once a set was given up: only a late arrival can change it now.
const GIVEN_UP_REPAINT: Duration = Duration::from_secs(1);

/// The scan one pane shows in a set, `None` where its radar has none on the selected day.
#[derive(Clone, Debug, PartialEq)]
struct Member {
    pane: usize,
    site: Option<String>,
    scan: Option<(String, DateTime<Utc>)>,
}

/// Everything a section is sampled from.
#[derive(Clone, Debug, PartialEq)]
struct SectionKey {
    pane: usize,
    volume: String,
    scan: crate::volume::ScanIdentity,
    moment: Moment,
    line: [[f64; 2]; 2],
}

/// What the worker builds for one set: its section and its 3D grid, whichever are open.
#[derive(Clone, Debug, PartialEq, Default)]
struct BuildKey {
    section: Option<SectionKey>,
    grid: Option<(usize, VolumeKey)>,
}

#[derive(Default)]
struct Built {
    section: Option<SectionSample>,
    grid: Option<Result<VolumeBuilt, String>>,
}

struct Worker {
    key: BuildKey,
    since: Instant,
    rx: std::sync::mpsc::Receiver<Built>,
}

#[derive(Debug)]
struct Fetch {
    tries: u32,
    asked: Instant,
    /// When the request was first seen gone with no scan to show for it.
    gone: Option<Instant>,
}

/// One set being prepared.
struct Stage {
    members: Vec<Member>,
    since: Instant,
    /// When the last scan arrived, from which [`BUILD_HOLD`] runs.
    loaded: Option<Instant>,
    /// The decoded scans, held here so a cache eviction cannot change what was built.
    scans: BTreeMap<usize, Arc<Scan>>,
    fetches: BTreeMap<String, Fetch>,
    built: Option<(BuildKey, Built)>,
    /// Map volumes and isosurfaces already asked for: one the cache had no room to keep must
    /// not be built again every pass.
    asked_3d: Vec<JobKey>,
    ready: bool,
    /// Why playback may pass this set over.
    skip: Option<String>,
}

impl Stage {
    fn new(members: Vec<Member>) -> Self {
        Self {
            members,
            since: Instant::now(),
            loaded: None,
            scans: BTreeMap::new(),
            fetches: BTreeMap::new(),
            built: None,
            asked_3d: Vec::new(),
            ready: false,
            skip: None,
        }
    }
}

#[derive(Default)]
pub(super) struct StrictPlayback {
    /// By the pane whose timeline leads the set.
    stages: BTreeMap<usize, Stage>,
    worker: Option<Worker>,
    /// Since when a lead has waited for a linked pane's listing, or for the first set's 3D.
    waiting: BTreeMap<usize, Instant>,
    /// Leads whose next set cannot be known before the playhead moves (another pane's day has
    /// to be listed first): the step is allowed, and the set is held afterwards instead.
    blind: Vec<usize>,
    /// What each lead is waiting for, and since when it has been waiting for anything.
    held: BTreeMap<usize, (Instant, String)>,
    /// The section was taken down because its radar changed; its line is kept.
    pub(super) section_down: bool,
}

/// Panes that move together, the one whose timeline drives them first.
#[derive(Clone, Debug, PartialEq)]
struct Group {
    lead: usize,
    panes: Vec<usize>,
}

/// Whether playback may leave the set it is on: the next one is ready or was given up.
fn may_leave(stage: Option<&Stage>) -> bool {
    stage.is_some_and(|s| s.ready || s.skip.is_some())
}

impl Fetch {
    /// One look at a scan that is not in the cache. `(ask, failed)`: start a request now, and
    /// whether the last one is known to have come back empty.
    fn look(slot: &mut Option<Self>, in_flight: bool, room: bool, now: Instant) -> (bool, bool) {
        let Some(f) = slot else {
            if !in_flight && !room {
                return (false, false);
            }
            *slot = Some(Self {
                tries: 1,
                asked: now,
                gone: None,
            });
            return (!in_flight, false);
        };
        if in_flight {
            f.gone = None;
            return (false, f.tries > 1);
        }
        let gone = *f.gone.get_or_insert(now);
        if now.duration_since(gone) < DELIVERY_GRACE {
            return (false, f.tries > 1);
        }
        if room && now.duration_since(f.asked) >= FETCH_RETRY {
            f.tries += 1;
            f.asked = now;
            f.gone = None;
            return (true, true);
        }
        (false, true)
    }
}

fn clock(name: &str) -> String {
    Identifier::new(name.to_string())
        .date_time()
        .map_or_else(|| name.to_string(), |t| t.format("%H:%M:%SZ").to_string())
}

impl HookEchoApp {
    /// Whether pane `idx`'s timeline, rather than its live feed, decides what it shows.
    pub(super) fn on_timeline(&self, idx: usize) -> bool {
        let v = &self.views[idx];
        // Past the newest scan (the forecast tail) the last one stays up, as in fluid mode.
        (!v.timeline.following || v.timeline.playing)
            && v.timeline.forecast_hour().is_none()
            && v.on_archive_axis()
    }

    /// The panes that hold each other to one set. A lone flat map has nothing to wait for and
    /// plays as in fluid mode, light frames and all.
    fn strict_groups(&self) -> Vec<Group> {
        if !self.vol3d.strict || self.views.is_empty() {
            return Vec::new();
        }
        let active = self.active.min(self.views.len() - 1);
        let mut out = Vec::new();
        if self.link_times {
            let ids: std::collections::BTreeSet<u8> =
                self.views.iter().map(|v| v.time_group).collect();
            for id in ids {
                let all: Vec<usize> = (0..self.views.len())
                    .filter(|&i| self.views[i].time_group == id)
                    .collect();
                // The same pane `pane_time::sync_time_groups` takes its clock from.
                let lead = if all.contains(&active) {
                    active
                } else {
                    self.linked_analysis
                        .group(id)
                        .and_then(|g| g.source())
                        .filter(|i| all.contains(i))
                        .unwrap_or(all[0])
                };
                if self.on_timeline(lead) {
                    let rest = all
                        .into_iter()
                        .filter(|&i| i != lead && self.on_timeline(i));
                    out.push(Group {
                        lead,
                        panes: std::iter::once(lead).chain(rest).collect(),
                    });
                }
            }
        } else {
            out.extend(
                (0..self.views.len())
                    .filter(|&i| self.on_timeline(i))
                    .map(|i| Group {
                        lead: i,
                        panes: vec![i],
                    }),
            );
        }
        out.retain(|g| {
            g.panes.len() > 1
                || self.strict_section_pane(g).is_some()
                || self.strict_grid_pane(g).is_some()
                || g.panes.iter().any(|&p| self.has_built_3d(p))
        });
        out
    }

    fn strict_section_pane(&self, g: &Group) -> Option<usize> {
        self.xsection_line().filter(|_| self.section.open)?;
        let pane = self.xsection_source.as_ref()?.pane;
        g.panes.contains(&pane).then_some(pane)
    }

    fn strict_grid_pane(&self, g: &Group) -> Option<usize> {
        (self.show_3d && self.volume3d_supported && g.panes.contains(&self.active))
            .then_some(self.active)
    }

    /// Whether the pane's own 3D map draws something that has to be built (Observed does not).
    fn has_built_3d(&self, pane: usize) -> bool {
        let m = &self.views[pane].map_3d;
        m.enabled && (m.iso_enabled || m.representation.smooth_moment().is_some())
    }

    /// Whether strict playback decides when pane `idx` changes scan.
    pub(super) fn strict_owns(&self, idx: usize) -> bool {
        self.strict_panes().contains(&idx)
    }

    /// Every pane strict playback decides for.
    pub(super) fn strict_panes(&self) -> Vec<usize> {
        self.strict_groups()
            .into_iter()
            .flat_map(|g| g.panes)
            .collect()
    }

    /// Whether playback may move pane `idx` on. Always so for a step within the scan on screen,
    /// at the end of a loop that stops, and for a pane that does not lead a set.
    pub(super) fn strict_may_tick(&self, idx: usize) -> bool {
        let tl = &self.views[idx].timeline;
        if tl.visit_pending() || !self.strict_groups().iter().any(|g| g.lead == idx) {
            return true;
        }
        match self.next_playhead(idx) {
            None => true,
            Some(next) if next == tl.playhead => true,
            Some(_) => self.strict.blind.contains(&idx) || may_leave(self.strict.stages.get(&idx)),
        }
    }

    /// What pane `idx`'s set is held for, when that has to be said on the map: the scan its
    /// timeline is on is not up (`behind`), or playback has waited `long` for the next one. A set
    /// that is ready goes up at the start of the next pass, and is not a hold.
    pub(super) fn strict_hold(&self, idx: usize, behind: bool, long: Duration) -> Option<String> {
        let groups = self.strict_groups();
        let g = groups.iter().find(|g| g.panes.contains(&idx))?;
        if self.strict.stages.get(&g.lead).is_some_and(|s| s.ready) {
            return None;
        }
        let held = self.strict.held.get(&g.lead);
        match held {
            Some((since, line)) if behind || since.elapsed() >= long => Some(line.clone()),
            None if behind => Some("Preparing the selected scan.".into()),
            _ => None,
        }
    }

    fn next_playhead(&self, idx: usize) -> Option<usize> {
        let tl = &self.views[idx].timeline;
        crate::loop3d::next_frame(
            tl.playhead,
            tl.frames.len(),
            tl.replay,
            tl.following,
            tl.loop_enabled,
            tl.live_window,
        )
    }

    /// The set the timelines point at. `None` while a listing it depends on is on its way;
    /// `lenient` stops waiting for one and leaves that pane empty.
    fn members_now(&self, g: &Group, lenient: bool) -> Option<Vec<Member>> {
        g.panes
            .iter()
            .map(|&pane| {
                let v = &self.views[pane];
                let tl = &v.timeline;
                let key = v.site.clone().map(|s| (s, tl.date));
                let settling = v.site != v.loaded_site
                    || tl.listing
                    || tl.frames_key != key
                    || (tl.seek_target.is_some() && !tl.frames.is_empty());
                if settling && !lenient {
                    return None;
                }
                Some(Member {
                    pane,
                    site: v.site.clone(),
                    scan: tl.current().and_then(scan_id),
                })
            })
            .collect()
    }

    /// The set one playback step ahead: the lead's next frame, and the nearest scan of every
    /// linked radar to it. `None` when a linked pane has another day to list first.
    fn members_next(&self, g: &Group) -> Option<Vec<Member>> {
        let next = self.next_playhead(g.lead)?;
        let lead = scan_id(self.views[g.lead].timeline.frames.get(next)?)?;
        g.panes
            .iter()
            .map(|&pane| {
                let v = &self.views[pane];
                let scan = if pane == g.lead {
                    Some(lead.clone())
                } else {
                    let tl = &v.timeline;
                    if !tl.covers(lead.1) || tl.listing {
                        return None;
                    }
                    tl.frame_for(lead.1)
                        .and_then(|i| tl.frames.get(i))
                        .and_then(scan_id)
                };
                Some(Member {
                    pane,
                    site: v.site.clone(),
                    scan,
                })
            })
            .collect()
    }

    fn shows(&self, members: &[Member]) -> bool {
        members.iter().all(|m| {
            let shown = self.views[m.pane].volume.as_ref();
            match (&m.scan, shown) {
                (Some((name, _)), Some(v)) => v.name == *name && !v.light,
                (None, None) => true,
                _ => false,
            }
        })
    }

    /// Whether the views of the set on screen have finished with it (built, or known empty), so
    /// that opening the 3D window mid-loop shows this scan before the loop moves on.
    fn shown_set_settled(&self, g: &Group) -> bool {
        let section = self.strict_section_pane(g).is_none_or(|p| {
            self.xsection.is_none()
                || self.xsection_source.as_ref().map(|s| s.volume.as_str())
                    == self.views[p].volume.as_ref().map(|v| v.name.as_str())
        });
        section
            && (self.strict_grid_pane(g).is_none() || self.volume3d_settled())
            && g.panes.iter().all(|&p| {
                self.shown_volume_key(p).is_none_or(|source| {
                    self.loop3d_missing_for(p, source, self.views[p].timeline.playing)
                        .is_empty()
                })
            })
    }

    /// Once a pass, after messages are read and before anything is drawn.
    pub(crate) fn drive_strict_playback(&mut self, ctx: &egui::Context) {
        self.vol3d.painted = None;
        if self.vol3d.strict {
            // A pane given another radar lets go of the old one here, before its section and 3D
            // are drawn; `sync_pane` waits for this and then starts on the new one.
            for v in self.views.iter_mut().filter(|v| v.site != v.loaded_site) {
                v.volume = None;
            }
            // A step taken since the panes were last aligned (a loop export takes its own before
            // this) has moved the lead alone. Its set is not the one the timelines say yet.
            self.sync_linked_pane_times();
        }
        let groups = self.strict_groups();
        self.strict.blind.clear();
        self.strict
            .stages
            .retain(|lead, _| groups.iter().any(|g| g.lead == *lead));
        self.strict
            .waiting
            .retain(|lead, _| groups.iter().any(|g| g.lead == *lead));
        self.keep_section_with_its_radar(&groups, ctx);
        self.vol3d.strict_status = None;
        if !self.vol3d.strict || !crate::platform::activity::is_active() {
            self.strict.held.clear();
            self.reserve_for_sets();
            if self.strict.stages.is_empty() {
                // Its answer has nowhere to go; the thread finishes on its own.
                self.strict.worker = None;
            }
            return;
        }
        self.loop3d_jobs.drain(&mut self.loop3d);
        self.drain_strict_worker();
        let mut status = Vec::new();
        let mut was = std::mem::take(&mut self.strict.held);
        for g in &groups {
            if let Some((line, again)) = self.drive_group(g, ctx) {
                let since = was.remove(&g.lead).map_or_else(Instant::now, |(t, _)| t);
                self.strict.held.insert(g.lead, (since, line.clone()));
                status.push(line);
                ctx.request_repaint_after(again);
            }
        }
        self.reserve_for_sets();
        self.vol3d.strict_status = Some(if groups.is_empty() {
            "Nothing to hold: strict playback applies to a timeline with a section, a built 3D \
             view or linked panes, not to the live head."
                .into()
        } else if status.is_empty() {
            "Every linked view is on the same scan.".into()
        } else {
            status.join("\n")
        });
    }

    /// A section never stays up beside another radar's (or no) map. Its line and source are
    /// kept, so the next set, or fluid playback, puts it back.
    fn keep_section_with_its_radar(&mut self, groups: &[Group], ctx: &egui::Context) {
        let Some(pane) = self.xsection_source.as_ref().map(|s| s.pane) else {
            self.strict.section_down = false;
            return;
        };
        let Some(view) = self.views.get(pane) else {
            return;
        };
        if self.vol3d.strict && view.volume.is_none() && self.xsection.is_some() {
            self.xsection = None;
            self.xsection_tex = None;
            self.section.columns = None; // or the window would draw it again
            self.strict.section_down = true;
        }
        if !self.strict.section_down {
            return;
        }
        if self.xsection.is_some() {
            self.strict.section_down = false;
        } else if view.volume.is_some() && !groups.iter().any(|g| g.panes.contains(&pane)) {
            self.strict.section_down = false;
            self.build_xsection(pane, ctx);
        }
    }

    /// Prepare the set the playhead is on, or while that one is up and playing, the next.
    /// Returns what is being waited for, and when to look again.
    fn drive_group(&mut self, g: &Group, ctx: &egui::Context) -> Option<(String, Duration)> {
        let waited = |s: &Self| s.strict.waiting.get(&g.lead).map(|t| t.elapsed());
        let lenient = waited(self).is_some_and(|t| t >= FETCH_HOLD);
        let Some(now) = self.members_now(g, lenient) else {
            self.strict.stages.remove(&g.lead);
            self.strict
                .waiting
                .entry(g.lead)
                .or_insert_with(Instant::now);
            return Some(("Waiting for a radar's list of scans.".into(), HELD_REPAINT));
        };
        if now[0].scan.is_none() {
            // No scans that day, or the list could not be had: as in fluid mode, what is up stays.
            self.strict.stages.remove(&g.lead);
            return Some(("No scan is listed for this time.".into(), GIVEN_UP_REPAINT));
        }
        let shown = self.shows(&now);
        let target = if !shown {
            now
        } else if !self.views[g.lead].timeline.playing {
            self.strict.waiting.remove(&g.lead);
            self.strict.stages.remove(&g.lead);
            return None;
        } else {
            if self.shown_set_settled(g) {
                self.strict.waiting.remove(&g.lead);
            } else if waited(self).is_none_or(|t| t < BUILD_HOLD) {
                self.strict.stages.remove(&g.lead);
                self.strict
                    .waiting
                    .entry(g.lead)
                    .or_insert_with(Instant::now);
                return Some((
                    "Finishing the scan on screen before moving on.".into(),
                    HELD_REPAINT,
                ));
            }
            let Some(next) = self.members_next(g) else {
                self.strict.blind.push(g.lead);
                return None;
            };
            next
        };
        let mut stage = self
            .strict
            .stages
            .remove(&g.lead)
            .filter(|s| s.members == target)
            .unwrap_or_else(|| Stage::new(target));
        let waiting_for = self.advance_stage(g, &mut stage, ctx);
        if stage.ready && !shown {
            self.strict.waiting.remove(&g.lead);
            self.commit_stage(stage, ctx);
            return None;
        }
        let line = waiting_for.map(|what| {
            let to = stage.members[0]
                .scan
                .as_ref()
                .map_or_else(|| "the next set".into(), |(n, _)| clock(n));
            match (&stage.skip, self.views[g.lead].volume.as_ref()) {
                (Some(why), Some(v)) => (
                    format!("{to} passed over: {why}. Still on {}.", clock(&v.name)),
                    GIVEN_UP_REPAINT,
                ),
                (Some(why), None) => (format!("{to} not shown: {why}."), GIVEN_UP_REPAINT),
                (None, _) => (format!("Preparing {to}: {what}."), HELD_REPAINT),
            }
        });
        self.strict.stages.insert(g.lead, stage);
        line
    }

    /// Move a stage on as far as it can go this pass. Returns what is still missing.
    fn advance_stage(
        &mut self,
        g: &Group,
        stage: &mut Stage,
        ctx: &egui::Context,
    ) -> Option<&'static str> {
        stage.ready = false;
        if !self.load_scans(stage, ctx) {
            return Some("downloading");
        }
        let loaded = *stage.loaded.get_or_insert_with(Instant::now);
        // A line being dragged is on the shown scan; it is sampled for the next one on release.
        if self
            .xsection_drag
            .is_some_and(|d| g.panes.contains(&d.pane))
        {
            stage.loaded = Some(Instant::now());
            return Some("the section line is being moved");
        }
        let late = loaded.elapsed() >= BUILD_HOLD;
        let key = self.stage_build_key(g, stage);
        let mut waiting = None;
        if stage.built.as_ref().map(|(k, _)| k) != Some(&key) {
            stage.built = None;
            if key == BuildKey::default() {
                stage.built = Some((key, Built::default()));
            } else {
                if self.strict.worker.is_none() {
                    self.start_strict_worker(key, stage, ctx);
                }
                waiting = Some("building the section and 3D grid");
            }
        }
        if !self.build_map_3d(stage, ctx) {
            waiting = waiting.or(Some("building the 3D map"));
        }
        if waiting.is_some() {
            if late {
                let secs = BUILD_HOLD.as_secs();
                stage.skip = Some(format!("its 3D was not built in {secs} s"));
            }
            return waiting;
        }
        stage.ready = true;
        stage.skip = None;
        None
    }

    /// Tell the book which volumes the sets being prepared still miss: those are kept loading,
    /// and those of a set that was scrubbed past are not.
    fn reserve_for_sets(&self) {
        let missing = |s: &Stage| {
            let absent = |m: &&Member| !s.scans.contains_key(&m.pane);
            let names = s.members.iter().filter(absent);
            let names = names.filter_map(|m| Some(m.scan.as_ref()?.0.clone()));
            names.collect::<Vec<_>>()
        };
        let names = self.strict.stages.values().flat_map(missing).collect();
        book(&self.archive_loads).reserve(names);
    }

    /// Hold every scan of the stage, asking for the ones not decoded yet. One a pane has
    /// selected and cannot show is loaded ahead of everything by the demand loader; this waits
    /// for it. The rest are the set's own.
    fn load_scans(&mut self, stage: &mut Stage, ctx: &egui::Context) -> bool {
        let mut all = true;
        for m in &stage.members {
            let (Some((name, _)), false) = (&m.scan, stage.scans.contains_key(&m.pane)) else {
                continue;
            };
            let held = self
                .scan_cache
                .get(name)
                .cloned()
                .or_else(|| self.views[m.pane].held_scan(name));
            if let Some(scan) = held {
                stage.scans.insert(m.pane, scan);
                continue;
            }
            all = false;
            let (in_flight, room) = {
                let loads = book(&self.archive_loads);
                (loads.contains_key(name), !loads.is_full())
            };
            let mut slot = stage.fetches.remove(name);
            let (ask, failed) = Fetch::look(&mut slot, in_flight, room, Instant::now());
            stage.fetches.extend(slot.map(|s| (name.clone(), s)));
            // One the demand loader is after is its own to start and to retry.
            let demanded = book(&self.archive_loads).wanted(m.pane) == Some(name.as_str());
            if ask && !demanded {
                self.spawn_for_set(m.pane, Identifier::new(name.clone()), ctx);
            }
            if failed {
                stage.skip = Some(format!("{} could not be loaded", clock(name)));
            } else if stage.since.elapsed() >= FETCH_HOLD {
                let secs = FETCH_HOLD.as_secs();
                stage.skip = Some(format!("{} did not arrive in {secs} s", clock(name)));
            }
        }
        if all && stage.loaded.is_none() {
            stage.skip = None; // it came after all
        }
        all
    }

    fn stage_build_key(&self, g: &Group, stage: &Stage) -> BuildKey {
        let of = |pane: usize| {
            let m = stage.members.iter().find(|m| m.pane == pane)?;
            Some((m, m.scan.as_ref()?.0.clone(), stage.scans.get(&pane)?))
        };
        let section = self
            .strict_section_pane(g)
            .and_then(of)
            .and_then(|(m, volume, scan)| {
                let line = self.section_line_for(m.scan.as_ref()?.1)?;
                Some((m, volume, scan, line))
            })
            .map(|(m, volume, scan, line)| SectionKey {
                pane: m.pane,
                volume,
                scan: crate::volume::ScanIdentity::new(scan),
                moment: self.xsection_moment,
                line: [line.a, line.b],
            });
        let grid = self
            .strict_grid_pane(g)
            .and_then(of)
            .map(|(m, volume, scan)| {
                let key = self.volume3d_key_for(m.site.clone(), volume, scan);
                (m.pane, key)
            });
        BuildKey { section, grid }
    }

    fn start_strict_worker(&mut self, key: BuildKey, stage: &Stage, ctx: &egui::Context) {
        let job = |pane: usize| {
            let m = stage.members.iter().find(|m| m.pane == pane)?;
            let (name, time) = m.scan.clone()?;
            Some(Volume::new(Arc::clone(stage.scans.get(&pane)?), name, time))
        };
        let section_volume = key.section.as_ref().and_then(|s| job(s.pane));
        // The section's own volume where it can be: its tilts are then binned once for both.
        let one = matches!((&key.section, &key.grid), (Some(s), Some((p, _))) if s.pane == *p);
        let grid_volume = key
            .grid
            .as_ref()
            .filter(|_| !one || section_volume.is_none());
        let grid_volume = grid_volume.and_then(|(pane, _)| job(*pane));
        let table = crate::colormap::effective_table(
            &self.palettes,
            Moment::Reflectivity,
            self.settings.theme,
        );
        let (tx, rx) = std::sync::mpsc::channel();
        self.strict.worker = Some(Worker {
            key: key.clone(),
            since: Instant::now(),
            rx,
        });
        let ctx = ctx.clone();
        self.spawner.spawn(async move {
            // A job that panics sends nothing, which the receiver reads as a failed build.
            if let Ok(built) = wxdata::task::blocking(move || {
                let mut section_volume = section_volume;
                let section = key
                    .section
                    .zip(section_volume.as_mut())
                    .and_then(|(k, vol)| {
                        timed("section", || {
                            sample_section(vol, k.pane, k.moment, k.line[0], k.line[1])
                        })
                    });
                let volume = grid_volume.or(section_volume);
                let grid = key.grid.zip(volume).map(|((_, k), mut vol)| {
                    let tilts = timed("grid tilts", || vol.reflectivity_tilts());
                    timed("grid", || standalone_volume::build_grid(tilts, &k, &table))
                });
                Built { section, grid }
            })
            .await
            {
                let _ = tx.send(built);
            }
            ctx.request_repaint();
        });
    }

    /// Hand a finished build to the stage that still wants it, if any does. A worker that died
    /// answers with failures, and one past [`BUILD_HOLD`] is let go so it cannot block the next.
    fn drain_strict_worker(&mut self) {
        let Some(worker) = &self.strict.worker else {
            return;
        };
        let built = match worker.rx.try_recv() {
            Ok(built) => built,
            Err(TryRecvError::Empty) => {
                if worker.since.elapsed() >= BUILD_HOLD {
                    self.strict.worker = None;
                }
                return;
            }
            Err(TryRecvError::Disconnected) => Built {
                section: None,
                grid: worker
                    .key
                    .grid
                    .is_some()
                    .then(|| Err("3D worker stopped before delivering a grid".into())),
            },
        };
        let Some(Worker { key, .. }) = self.strict.worker.take() else {
            return;
        };
        let groups = self.strict_groups();
        let wanted = groups.iter().find_map(|g| {
            let stage = self.strict.stages.get(&g.lead)?;
            (self.stage_build_key(g, stage) == key).then_some(g.lead)
        });
        if let Some(stage) = wanted.and_then(|lead| self.strict.stages.get_mut(&lead)) {
            stage.built = Some((key, built));
        }
    }

    /// Whether a set being put together is waiting for `job`.
    pub(crate) fn strict_asked(&self, job: &JobKey) -> bool {
        let mut stages = self.strict.stages.values();
        stages.any(|s| s.asked_3d.contains(job))
    }

    /// Ask for the smooth volumes and isosurfaces the stage's panes will draw. True when each is
    /// in its pane's cache, came up empty, or was built and did not fit the cache.
    fn build_map_3d(&mut self, stage: &mut Stage, ctx: &egui::Context) -> bool {
        let mut done = true;
        for m in &stage.members {
            let (Some((name, _)), Some(scan)) = (&m.scan, stage.scans.get(&m.pane)) else {
                continue;
            };
            let source = SourceKey::new(
                m.site.clone(),
                name.clone(),
                0,
                scan,
                TemporalPolicy::Continuous,
            );
            let loop_quality = self.views[m.pane].timeline.playing;
            let missing = self.loop3d_missing_for(m.pane, source, loop_quality);
            for job in &missing {
                let asked = stage.asked_3d.contains(job);
                if !asked {
                    self.start_loop3d(m.pane, vec![job.clone()], scan, loop_quality, ctx);
                }
                let running = self.loop3d_jobs.started(job).is_some();
                if running && !asked {
                    stage.asked_3d.push(job.clone());
                }
                // Asked for, finished and still missing: the cache could not keep it.
                done &= asked && !running;
            }
        }
        done
    }

    /// Install a ready set in every view it belongs to, before any of them is painted.
    fn commit_stage(&mut self, stage: Stage, ctx: &egui::Context) {
        let Stage {
            members,
            mut scans,
            built,
            ..
        } = stage;
        for m in members {
            let v = &mut self.views[m.pane];
            v.loading = false;
            v.error = None;
            match (m.scan, scans.remove(&m.pane)) {
                (Some((name, time)), Some(scan)) => {
                    v.show_prepared(scan, name, time);
                    v.clamp_tilt();
                    v.clamp_moment();
                }
                _ => v.volume = None,
            }
            self.pane_shown.remove(&m.pane);
        }
        let Some((key, built)) = built else {
            return;
        };
        // Not for one closed since it was asked for.
        if let Some(k) = key.section.filter(|_| self.section.open) {
            match built.section {
                Some(sample) => {
                    self.show_section(sample, k.line, ctx);
                }
                None => {
                    // This scan has nothing along the line. Say so by showing no section, not
                    // the last scan's, and remember which scan that was.
                    self.xsection = None;
                    self.xsection_tex = None;
                    self.section.columns = None;
                    self.section.why = Some("This scan has none of this product");
                    self.strict.section_down = true;
                    let time = self.views[k.pane].volume.as_ref().map(|v| v.time);
                    if let Some((src, time)) = self.xsection_source.as_mut().zip(time) {
                        *src = XsectionSource {
                            pane: k.pane,
                            volume: k.volume,
                            revision: 0,
                            time,
                            moment: k.moment,
                            tilts: 0,
                            span: None,
                        };
                    }
                }
            }
        }
        if let Some(((_, k), result)) = key.grid.zip(built.grid) {
            self.install_volume3d(k, result);
        }
        ctx.request_repaint();
    }
}

fn scan_id(id: &Identifier) -> Option<(String, DateTime<Utc>)> {
    Some((id.name().to_string(), id.date_time()?))
}

#[cfg(test)]
impl StrictPlayback {
    pub(super) fn is_idle(&self) -> bool {
        self.stages.is_empty()
    }
}

#[cfg(test)]
impl HookEchoApp {
    pub(super) fn strict_cancel_ready(&self) -> bool {
        self.strict.worker.is_some()
    }

    /// The running build dies without an answer, as a panicking or cancelled job does.
    pub(super) fn cancel_strict_worker(&mut self) {
        let (_, rx) = std::sync::mpsc::channel();
        self.strict.worker.as_mut().expect("a build is running").rx = rx;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(names: &[&str]) -> Stage {
        Stage::new(
            names
                .iter()
                .enumerate()
                .map(|(pane, n)| Member {
                    pane,
                    site: Some(n[..4].into()),
                    scan: scan_id(&Identifier::new((*n).to_string())),
                })
                .collect(),
        )
    }

    /// Playback leaves a scan only for a set that is ready or given up; with nothing prepared it
    /// waits.
    #[test]
    fn playback_waits_for_a_ready_or_abandoned_set() {
        assert!(!may_leave(None));
        let mut s = stage(&["KTLX20130520_200356_V06.gz"]);
        assert!(!may_leave(Some(&s)));
        s.ready = true;
        assert!(may_leave(Some(&s)));
        s.ready = false;
        s.skip = Some("it could not be loaded".into());
        assert!(may_leave(Some(&s)));
    }

    /// A missing scan is asked for once, known to have failed only after its delivery had time
    /// to arrive, and asked for again at a slow, steady pace.
    #[test]
    fn a_missing_scan_fails_and_is_retried_without_a_storm() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut slot = None;
        // Every download slot busy: nothing is asked and nothing has failed.
        assert_eq!(Fetch::look(&mut slot, false, false, t0), (false, false));
        assert!(slot.is_none());
        assert_eq!(Fetch::look(&mut slot, false, true, t0), (true, false));
        assert_eq!(Fetch::look(&mut slot, true, true, at(100)), (false, false));
        // It left the book; its scan may still be on the way.
        assert_eq!(Fetch::look(&mut slot, false, true, at(200)), (false, false));
        assert_eq!(Fetch::look(&mut slot, false, true, at(800)), (false, true));
        let asks = (800..60_000)
            .step_by(16)
            .filter(|&ms| Fetch::look(&mut slot, false, true, at(ms)).0)
            .count();
        assert!((3..=6).contains(&asks), "{asks} retries in a minute");
    }

    /// Someone else's download of the same scan is waited for, not doubled.
    #[test]
    fn a_scan_already_on_its_way_is_not_asked_for_again() {
        let t0 = Instant::now();
        let mut slot = None;
        assert_eq!(Fetch::look(&mut slot, true, false, t0), (false, false));
        assert!(slot.is_some());
    }

    /// Two builds answer the same question only for the same line, product and decoded scan: an
    /// equal name on another decode of the file is another scan.
    #[test]
    fn a_section_key_is_the_line_the_product_and_the_very_scan() {
        let scan = || {
            Arc::new(
                level2::decode_volume(
                    include_bytes!(
                        "../../../wxdata/tests/data/corpus/mayfield-2021-first-records.ar2"
                    )
                    .to_vec(),
                )
                .unwrap(),
            )
        };
        let (a, b) = (scan(), scan());
        let key = |scan: &Arc<Scan>, moment, x: f64| SectionKey {
            pane: 0,
            volume: "KPAH20211211_032349_V06".into(),
            scan: crate::volume::ScanIdentity::new(scan),
            moment,
            line: [[x, 37.0], [-88.0, 37.0]],
        };
        let base = key(&a, Moment::Reflectivity, -89.0);
        assert_eq!(base, key(&a, Moment::Reflectivity, -89.0));
        assert_ne!(base, key(&b, Moment::Reflectivity, -89.0));
        assert_ne!(base, key(&a, Moment::Velocity, -89.0));
        assert_ne!(base, key(&a, Moment::Reflectivity, -89.1));
    }
}

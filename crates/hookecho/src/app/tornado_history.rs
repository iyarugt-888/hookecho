//! The Tornado ID history explorer (`crate::tornado_history`): which of the active pane's scans it
//! reads, fetching any the decode cache lacks, reading each one's evidence off the UI thread,
//! rebuilding the tracks as they arrive, and taking the map to a scan picked in the window. A click
//! on a Tornado ID marker opens it on that tornado; while it is open the picked tornado's path is
//! drawn on the map.

use super::tornado_history_window::{self as window, Action, UiState};
use super::*;
use crate::tornado_history::{self as history, ScanEvidence, StableIds, Track};
use std::collections::{HashMap, HashSet};

/// Scans read at once. Each bins eight sweeps, so two keeps a laptop responsive while loading.
/// A phone or a browser reads one: binning a volume briefly holds some 70 MB more (measured on a
/// 2013 KTLX volume; a newer one holds more), on top of a decode cache sized to what they can
/// afford, and a phone out of memory is closed by the system without a word.
const MAX_READING: usize = if cfg!(target_os = "android") || cfg!(target_arch = "wasm32") {
    1
} else {
    2
};
/// A requested scan not in the decode cache after this long is asked for again, three times.
const REFETCH: std::time::Duration = std::time::Duration::from_secs(115);
const MAX_ATTEMPTS: u8 = 3;

type Reading = (u64, String, ScanEvidence);

pub(crate) struct TornadoHistory {
    pub open: bool,
    site: Option<String>,
    /// Each read scan's evidence, by volume name.
    evidence: HashMap<String, ScanEvidence>,
    reading: HashSet<String>,
    /// Scans asked of the downloader: when, and how many times.
    requested: HashMap<String, (wxdata::clock::Instant, u8)>,
    failed: HashSet<String>,
    /// Bumped on a re-read or a site change, so a reading still running for the old set is dropped.
    generation: u64,
    tx: std::sync::mpsc::Sender<Reading>,
    rx: std::sync::mpsc::Receiver<Reading>,
    /// The scans the tracks were last built from, in time order.
    built_from: Vec<String>,
    pub tracks: Vec<Track>,
    ids: StableIds,
    ui: UiState,
    /// A tornado to pick once the scans are read: the scan it was clicked in, and where.
    focus: Option<(DateTime<Utc>, f64, f64)>,
    /// Tornadoes whose projected path's towns were asked for: looked up again as it moves.
    towns_for: HashSet<u32>,
}

impl TornadoHistory {
    /// Whether its dock tab is marked: open, and a tornado it follows has a Likely-or-stronger
    /// verdict in the newest scan read.
    pub(crate) fn attention(&self) -> bool {
        self.open && history::current_strong(&self.tracks)
    }
}

impl Default for TornadoHistory {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        TornadoHistory {
            open: false,
            site: None,
            evidence: HashMap::new(),
            reading: HashSet::new(),
            requested: HashMap::new(),
            failed: HashSet::new(),
            generation: 0,
            tx,
            rx,
            built_from: Vec::new(),
            tracks: Vec::new(),
            ids: StableIds::default(),
            ui: UiState::default(),
            focus: None,
            towns_for: HashSet::new(),
        }
    }
}

impl TornadoHistory {
    /// Forget every read scan (the IDs stay, so a re-read tornado keeps its number).
    fn forget_scans(&mut self) {
        self.generation += 1;
        self.evidence.clear();
        self.reading.clear();
        self.requested.clear();
        self.failed.clear();
        self.built_from.clear();
    }

    /// The picked tornado's projected path from the scan at `playhead`.
    fn projection(
        &self,
        playhead: Option<DateTime<Utc>>,
    ) -> Option<(&Track, crate::tornado_projection::Projection)> {
        let t = self.selected()?;
        let p = super::tornado_history_projection::projection(t, playhead, self.ui.horizon)?;
        Some((t, p))
    }

    /// The towns lookup's key for a projection: the cone moves with every scan and lead time.
    fn towns_key(&self, id: u32, p: &crate::tornado_projection::Projection) -> String {
        format!(
            "tornado:{}:{id}:{}:{}",
            self.site.as_deref().unwrap_or(""),
            p.from.timestamp(),
            p.minutes
        )
    }

    /// The picked tornado, while the window is open.
    fn selected(&self) -> Option<&Track> {
        let id = self.ui.selected?;
        self.tracks.iter().find(|t| t.id == id)
    }
}

impl HookEchoApp {
    /// Open the explorer, picking the tornado at `(lon, lat)` in the scan at `time` once it is read.
    pub(crate) fn open_tornado_history(&mut self, focus: Option<(DateTime<Utc>, f64, f64)>) {
        // In the workstation layouts it is a dock window: brought to the front of its dock.
        if self.workstation_chrome() {
            self.dock.bring_forward(chrome::DockWin::TornadoHistory);
        }
        let th = &mut self.tornado_history;
        th.open = true;
        th.focus = focus;
        if focus.is_some() {
            th.ui.selected = None;
        }
    }

    /// What is on screen, for the note an exit without a panic leaves (see `crash`): the phone
    /// sheet's window and the Tornado ID windows' state, and how many volumes are held decoded.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn on_screen_note(&self) -> String {
        let th = &self.tornado_history;
        let mut s = format!(
            "sheet {:?} ({:?}); {} volumes decoded in memory",
            self.dock.phone_front,
            self.dock.sheet,
            self.scan_cache.len()
        );
        if th.open {
            s.push_str(&format!(
                "; Tornado ID history open, {}, {} of {} read, {} reading, {} tornadoes",
                th.ui.span.label(),
                th.evidence.len(),
                self.tornado_history_span().len(),
                th.reading.len(),
                th.tracks.len()
            ));
        }
        if self.tornado_log.open {
            s.push_str("; Tornado ID log open");
        }
        s
    }

    /// The active pane's frames the explorer reads: the span ending at the playhead.
    fn tornado_history_wanted(&self) -> Vec<Identifier> {
        self.tornado_history_span().to_vec()
    }

    /// [`Self::tornado_history_wanted`], borrowed: counted every frame on a phone, for its note.
    fn tornado_history_span(&self) -> &[Identifier] {
        let tl = &self.views[self.active].timeline;
        if tl.frames.is_empty() {
            return &[];
        }
        // The whole loop whatever the playhead; a "last N" span ends at the playhead.
        let Some(n) = self.tornado_history.ui.span.scans() else {
            return &tl.frames;
        };
        let end = tl.playhead.min(tl.frames.len() - 1);
        &tl.frames[(end + 1).saturating_sub(n)..=end]
    }

    /// Once a frame: take finished readings, start the next ones, fetch what the cache lacks, and
    /// rebuild the tracks when the set of read scans changed.
    fn tornado_history_step(&mut self, ctx: &egui::Context) {
        let idx = self.active;
        let site = self.views[idx].site.clone();
        if self.tornado_history.site != site {
            let th = &mut self.tornado_history;
            th.forget_scans();
            th.ids = StableIds::default();
            th.tracks.clear();
            th.ui.selected = None;
            th.site = site.clone();
        }
        if site.is_none() {
            return;
        }

        // Finished readings.
        {
            let th = &mut self.tornado_history;
            while let Ok((generation, name, evidence)) = th.rx.try_recv() {
                if generation == th.generation {
                    th.reading.remove(&name);
                    th.evidence.insert(name, evidence);
                }
            }
        }

        let wanted = self.tornado_history_wanted();
        // Fetched no faster than read. Unpaced, a long read kept downloading while one scan at a
        // time was read: the volumes it fetched filled the decode cache (eight on a phone),
        // pushed out the loop on screen and each other, and were downloaded again; with the
        // decodes and a reading at once on top, a phone ran out of memory reading a whole loop.
        // Now at most this many of its scans wait, decoded or downloading, for their reading.
        let ahead = {
            let th = &self.tornado_history;
            let book = book(&self.archive_loads);
            wanted
                .iter()
                .map(|id| id.name())
                .filter(|n| !th.evidence.contains_key(*n) && !th.reading.contains(*n))
                .filter(|n| self.scan_cache.contains(*n) || book.contains_key(n))
                .count()
        };
        let mut room = (MAX_READING + 1).saturating_sub(ahead);
        let mut fetch = Vec::new();
        for id in &wanted {
            let name = id.name().to_string();
            let th = &self.tornado_history;
            if th.evidence.contains_key(&name)
                || th.reading.contains(&name)
                || th.failed.contains(&name)
            {
                continue;
            }
            let Some(time) = id.date_time() else {
                self.tornado_history.failed.insert(name);
                continue;
            };
            if let Some(scan) = self.scan_cache.peek(&name).cloned() {
                if th.reading.len() >= MAX_READING {
                    continue;
                }
                let th = &mut self.tornado_history;
                th.reading.insert(name.clone());
                let (tx, generation, ctx) = (th.tx.clone(), th.generation, ctx.clone());
                self.spawner.spawn_blocking(move || {
                    let evidence = history::evidence(&scan, name.clone(), time);
                    let _ = tx.send((generation, name, evidence));
                    ctx.request_repaint();
                });
                continue;
            }
            match th.requested.get(&name) {
                Some((at, _)) if at.elapsed() < REFETCH => {}
                Some((_, tries)) if *tries >= MAX_ATTEMPTS => {
                    self.tornado_history.failed.insert(name);
                }
                _ if room > 0 && !book(&self.archive_loads).contains_key(&name) => {
                    room -= 1;
                    fetch.push(id.clone());
                }
                _ => {}
            }
        }
        for id in fetch {
            if book(&self.archive_loads).is_full() {
                break;
            }
            let name = id.name().to_string();
            let tries = self.tornado_history.requested.get(&name).map_or(0, |r| r.1);
            self.tornado_history
                .requested
                .insert(name, (wxdata::clock::Instant::now(), tries + 1));
            self.spawn_prefetch(idx, id, ctx);
        }

        // Rebuild when the read scans in the span changed.
        let mut read: Vec<&ScanEvidence> = wanted
            .iter()
            .filter_map(|id| self.tornado_history.evidence.get(id.name()))
            .collect();
        read.sort_by_key(|e| e.time);
        let names: Vec<String> = read.iter().map(|e| e.volume.clone()).collect();
        if names != self.tornado_history.built_from {
            let evidence = self.confirm_evidence(idx);
            let bar = self.settings.detectors.rotation_only_possible;
            let raw = history::build(
                &read,
                |lon, lat, t| {
                    wxdata::confirm::confirm(lon, lat, t.timestamp().div_euclid(60), &evidence)
                },
                bar,
            );
            let th = &mut self.tornado_history;
            let was = th.selected().map(|t| t.points.clone());
            th.tracks = th.ids.assign(raw);
            // The picked tornado keeps being shown when it merged into another track.
            let next = was
                .filter(|_| th.selected().is_none())
                .and_then(|points| StableIds::successor(&th.tracks, &points).map(|t| t.id));
            if next.is_some() {
                th.ui.selected = next;
            }
            th.built_from = names;
            // Scans outside the loop are not coming back; let their evidence go.
            let frames: HashSet<&str> = self.views[idx]
                .timeline
                .frames
                .iter()
                .map(|f| f.name())
                .collect();
            th.evidence.retain(|k, _| frames.contains(k.as_str()));
            if let Some(site) = self.views[idx].site.clone() {
                self.log_explorer_verdicts(&site);
            }
        }

        // A tornado clicked on the map: pick the track seen nearest there in that scan.
        let th = &mut self.tornado_history;
        if let Some((time, lon, lat)) = th.focus {
            let best = th
                .tracks
                .iter()
                .filter_map(|t| {
                    let p = t.at(time)?;
                    let km = crate::geo::great_circle([lon, lat], [p.lon, p.lat]).0;
                    (km <= 8.0).then_some((t.id, km))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let done = wanted
                .iter()
                .all(|id| th.evidence.contains_key(id.name()) || th.failed.contains(id.name()));
            if let Some((id, _)) = best {
                th.ui.selected = Some(id);
                th.focus = None;
            } else if done {
                th.focus = None;
            }
        }
        let busy = !self.tornado_history.reading.is_empty()
            || wanted.iter().any(|id| {
                let n = id.name();
                let th = &self.tornado_history;
                !th.evidence.contains_key(n) && !th.failed.contains(n)
            });
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// Once a frame: in the workstation layouts the explorer is a dock window, open while it is;
    /// open, it reads the loop's scans, and in the classic layouts it is a floating window here.
    pub(crate) fn tornado_history_window(&mut self, ctx: &egui::Context) {
        self.take_tornado_card_request(ctx);
        let docked = self.workstation_chrome();
        if docked {
            self.tornado_history.open = self.dock.tornado_history.open;
        }
        if !self.tornado_history.open {
            return;
        }
        self.tornado_history_step(ctx);
        // The picked tornado's towns, once asked for: looked up for each new cone, whether or
        // not the window is in front.
        let playhead = self.views[self.active]
            .timeline
            .current()
            .and_then(|id| id.date_time());
        if let Some((key, ring)) = self.tornado_history_towns(playhead) {
            self.request_towns_in(key, vec![ring], ctx);
        }
        if docked {
            return;
        }
        let mut open = true;
        self.tornado_history_ui(ctx, |view, state, actions| {
            open = window::show(ctx, view, state, actions);
        });
        if !open {
            self.tornado_history.open = false;
        }
    }

    /// The picked tornado's towns lookup, when asked for: its key and the cone it searches.
    fn tornado_history_towns(
        &self,
        playhead: Option<DateTime<Utc>>,
    ) -> Option<(String, Vec<[f64; 2]>)> {
        let th = &self.tornado_history;
        th.projection(playhead)
            .filter(|(t, _)| th.towns_for.contains(&t.id))
            .map(|(t, p)| (th.towns_key(t.id, &p), p.cone()))
    }

    /// Gather what the explorer shows, let `draw` draw it, and do what it asked.
    pub(crate) fn tornado_history_ui(
        &mut self,
        ctx: &egui::Context,
        draw: impl FnOnce(&window::View<'_>, &mut UiState, &mut Vec<Action>),
    ) {
        let idx = self.active;
        let wanted = self.tornado_history_wanted();
        let playhead = self.views[idx]
            .timeline
            .current()
            .and_then(|id| id.date_time());
        let site = self.views[idx].site.clone().unwrap_or_default();
        let tz = self.active_tz();
        let metric_units = self.metric();
        let markers: Vec<(String, [f64; 2])> = self
            .settings
            .markers
            .iter()
            .map(|m| (m.name.clone(), [m.lon, m.lat]))
            .collect();
        let towns_key = self.tornado_history_towns(playhead);
        use super::community_targets::TownsState;
        let towns = match towns_key.as_ref().map(|(k, _)| self.towns.state(k)) {
            None => window::Towns::Off,
            Some(None | Some(TownsState::Pending)) => window::Towns::Pending,
            Some(Some(TownsState::Ready(t))) => window::Towns::Ready(t),
            Some(Some(TownsState::Failed(e))) => window::Towns::Failed(e),
        };
        let mut actions = Vec::new();
        let th = &mut self.tornado_history;
        let newest = wanted
            .iter()
            .filter(|id| th.evidence.contains_key(id.name()))
            .filter_map(|id| id.date_time())
            .max();
        let loaded = wanted
            .iter()
            .filter(|id| th.evidence.contains_key(id.name()))
            .count();
        let failed = wanted
            .iter()
            .filter(|id| th.failed.contains(id.name()))
            .count();
        let busy = !th.reading.is_empty() || loaded + failed < wanted.len();
        let view = window::View {
            site: &site,
            tracks: &th.tracks,
            loaded,
            wanted: wanted.len(),
            loop_len: self.views[self.active].timeline.frames.len(),
            failed,
            busy,
            playhead,
            newest,
            tz,
            metric_units,
            markers: &markers,
            towns,
            tiles: Some(&self.vtiles),
        };
        draw(&view, &mut th.ui, &mut actions);
        for action in actions {
            self.tornado_history_action(action, ctx);
        }
    }

    /// Do what the window asked.
    fn tornado_history_action(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Seek(t) => self.apply_palette(PaletteAction::SeekTime(t.timestamp()), ctx),
            Action::Center(t, lon, lat) => {
                self.apply_palette(PaletteAction::SeekTime(t.timestamp()), ctx);
                let cam = &mut self.views[self.active].camera;
                cam.center = crate::render::mercator::lonlat_to_world(lon, lat);
                cam.zoom = cam.zoom.max(9.0);
                self.dock.reveal_map();
            }
            Action::Pan(lon, lat) => {
                self.views[self.active].camera.center =
                    crate::render::mercator::lonlat_to_world(lon, lat);
                self.dock.reveal_map();
            }
            Action::FindTowns => {
                if let Some(id) = self.tornado_history.ui.selected {
                    let th = &mut self.tornado_history;
                    th.towns_for.insert(id);
                    // A failed lookup is asked again.
                    let playhead = self.views[self.active]
                        .timeline
                        .current()
                        .and_then(|f| f.date_time());
                    if let Some(key) = th.projection(playhead).map(|(t, p)| th.towns_key(t.id, &p))
                    {
                        self.towns.forget_failed(&key);
                    }
                }
            }
            Action::SetSpan => {}
            Action::Reload => self.tornado_history.forget_scans(),
            Action::OpenLog => {
                let site = self.views[self.active].site.clone();
                self.open_tornado_log_at(site);
            }
            Action::Copy(text) => ctx.copy_text(text),
            Action::Save(name, ext, text) => self.save_tornado_track(&name, ext, &text),
            Action::Share(text) => self.share_tornado(text, ctx),
        }
        ctx.request_repaint();
    }

    /// While the explorer is open, a click on a Tornado ID marker or a drawn tornado picks that
    /// tornado in it. True when the click was taken. (With it closed, a marker's card opens it:
    /// `detector_markers`' "History & stats".)
    pub(crate) fn tornado_history_click(
        &mut self,
        idx: usize,
        pos: egui::Pos2,
        cam: crate::render::mercator::Camera,
        prect: egui::Rect,
        vp: (f32, f32),
    ) -> bool {
        if !self.tornado_history.open || idx != self.active {
            return false;
        }
        let Some(time) = self.views[idx]
            .timeline
            .current()
            .and_then(|id| id.date_time())
        else {
            return false;
        };
        let near = |lon: f64, lat: f64| {
            let (sx, sy) =
                cam.world_to_screen(crate::render::mercator::lonlat_to_world(lon, lat), vp);
            let (dx, dy) = (prect.left() + sx - pos.x, prect.top() + sy - pos.y);
            dx * dx + dy * dy <= tap_r2(14.0)
        };
        let volume = self.views[idx].volume.as_ref().map(|v| v.name.as_str());
        let marker = self
            .filters
            .show_tornado_id
            .then_some(self.tornado_shown.as_ref())
            .flatten()
            // This volume's own verdicts, or ones held over from an earlier volume of this radar
            // standing in for it (they are what the marker shows).
            .filter(|(name, _, lineage)| {
                Some(name.as_str()) == volume
                    || (lineage.stand_in.is_some()
                        && lineage.site.is_some()
                        && lineage.site == self.views[idx].site)
            })
            .and_then(|(_, ids, _)| ids.iter().find(|t| near(t.lon, t.lat)))
            .map(|t| (t.lon, t.lat));
        let drawn = self
            .tornado_history
            .tracks
            .iter()
            .filter_map(|t| t.at(time))
            .find(|p| near(p.lon, p.lat))
            .map(|p| (p.lon, p.lat));
        match marker.or(drawn) {
            Some((lon, lat)) => {
                self.open_tornado_history(Some((time, lon, lat)));
                true
            }
            None => false,
        }
    }

    /// The picked tornado's path on its pane, coloured by verdict, with where it is in the scan on
    /// screen; the others found are marked with their numbers where they are in that scan.
    pub(crate) fn paint_tornado_history(
        &self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        let th = &self.tornado_history;
        if !th.open || idx != self.active || th.tracks.is_empty() {
            return;
        }
        let screen = |lon: f64, lat: f64| {
            let (sx, sy) =
                cam.world_to_screen(crate::render::mercator::lonlat_to_world(lon, lat), vp);
            egui::pos2(prect.left() + sx, prect.top() + sy)
        };
        let now = self.views[idx]
            .timeline
            .current()
            .and_then(|id| id.date_time());
        let colour = |tier: Option<wxdata::tornado_id::Tier>| {
            tier.map_or(
                egui::Color32::from_rgb(150, 160, 170),
                super::detector_markers::tier_colour,
            )
        };
        let halo = egui::Color32::from_black_alpha(200);
        let font = egui::FontId::proportional(12.0);
        let selected = th.selected().map(|t| t.id);
        for t in &th.tracks {
            if Some(t.id) == selected {
                continue;
            }
            if let Some(p) = now.and_then(|n| t.at(n)) {
                let at = screen(p.lon, p.lat);
                painter.text(
                    at + egui::vec2(9.0, 9.0),
                    egui::Align2::LEFT_TOP,
                    format!("#{}", t.id),
                    font.clone(),
                    colour(p.tier),
                );
            }
        }
        let Some(t) = th.selected() else { return };
        let pts: Vec<egui::Pos2> = t.points.iter().map(|p| screen(p.lon, p.lat)).collect();
        for (i, w) in pts.windows(2).enumerate() {
            let tier = t.points[i + 1].tier;
            let width = if tier.is_some() { 3.0 } else { 1.5 };
            painter.line_segment([w[0], w[1]], egui::Stroke::new(width + 2.0, halo));
            painter.line_segment([w[0], w[1]], egui::Stroke::new(width, colour(tier)));
        }
        for (p, at) in t.points.iter().zip(&pts) {
            painter.circle_filled(*at, 4.5, halo);
            painter.circle_filled(*at, 3.0, colour(p.tier));
        }
        if th.ui.project_on_map {
            self.paint_tornado_projection(painter, now, &screen);
        }
        // Where it is in the scan on screen, or where it was last seen before it.
        let here = now.and_then(|n| t.points.iter().zip(&pts).rev().find(|(p, _)| p.time <= n));
        if let Some((p, at)) = here {
            let current = Some(p.time) == now;
            painter.circle_stroke(*at, 9.0, egui::Stroke::new(2.0, egui::Color32::WHITE));
            let label = if current {
                format!("Signature track #{}", t.id)
            } else {
                format!("Signature track #{} (last seen here)", t.id)
            };
            let g = painter.layout_no_wrap(label, font.clone(), egui::Color32::WHITE);
            let r = egui::Rect::from_min_size(
                *at + egui::vec2(12.0, -22.0),
                g.size() + egui::vec2(8.0, 4.0),
            );
            painter.rect_filled(r, 3.0, halo);
            painter.galley(r.min + egui::vec2(4.0, 2.0), g, egui::Color32::WHITE);
        }
    }
}

impl HookEchoApp {
    /// The picked tornado's projected path on the map: its cone, its centreline with times along
    /// it, and the saved markers and towns it reaches, with when.
    fn paint_tornado_projection(
        &self,
        painter: &egui::Painter,
        now: Option<DateTime<Utc>>,
        screen: &dyn Fn(f64, f64) -> egui::Pos2,
    ) {
        let th = &self.tornado_history;
        let Some((t, p)) = th.projection(now) else {
            return;
        };
        let tz = self.active_tz();
        let clock = |t: DateTime<Utc>| crate::timefmt::fmt_clock(t, tz, false);
        // An old projection (not detected for a while) is drawn fainter.
        let stale = now.is_some_and(|n| (n - p.from).num_minutes() >= 10);
        let ink =
            egui::Color32::from_rgb(255, 196, 64).gamma_multiply(if stale { 0.5 } else { 1.0 });
        let halo = egui::Color32::from_black_alpha(190);
        let ring: Vec<egui::Pos2> = p.cone().into_iter().map(|q| screen(q[0], q[1])).collect();
        painter.add(egui::Shape::convex_polygon(
            ring.clone(),
            ink.gamma_multiply(0.16),
            egui::Stroke::NONE,
        ));
        painter.add(egui::Shape::closed_line(ring, egui::Stroke::new(1.5, ink)));
        let font = egui::FontId::proportional(11.5);
        let label = |at: egui::Pos2, text: String, col: egui::Color32| {
            let g = painter.layout_no_wrap(text, font.clone(), col);
            let r = egui::Rect::from_min_size(at, g.size() + egui::vec2(6.0, 2.0));
            painter.rect_filled(r, 3.0, halo);
            painter.galley(r.min + egui::vec2(3.0, 1.0), g, col);
        };
        if !p.stationary() {
            let a = screen(p.origin[0], p.origin[1]);
            let end = p.at(p.minutes);
            let b = screen(end[0], end[1]);
            painter.add(egui::Shape::dashed_line(
                &[a, b],
                egui::Stroke::new(4.0, halo),
                8.0,
                5.0,
            ));
            painter.add(egui::Shape::dashed_line(
                &[a, b],
                egui::Stroke::new(2.0, ink),
                8.0,
                5.0,
            ));
            // A dot every 5 minutes; a time on those far enough apart on screen to read.
            let mut m = 5.0;
            let mut last_label: Option<egui::Pos2> = None;
            while m <= p.minutes + 0.01 {
                let q = p.at(m);
                let at = screen(q[0], q[1]);
                painter.circle_filled(at, 4.0, halo);
                painter.circle_filled(at, 2.5, ink);
                let room = last_label.is_none_or(|l| l.distance(at) >= 90.0);
                if room && ((m as u32).is_multiple_of(15) || p.minutes <= 30.0) {
                    label(at + egui::vec2(6.0, 2.0), clock(p.time_at(m)), ink);
                    last_label = Some(at);
                }
                m += 5.0;
            }
        }
        // The places in the cone, with when it reaches them.
        let playhead_key = th.towns_key(t.id, &p);
        let towns: &[wxdata::census::Place] = match th
            .towns_for
            .contains(&t.id)
            .then(|| self.towns.state(&playhead_key))
            .flatten()
        {
            Some(super::community_targets::TownsState::Ready(t)) => t,
            _ => &[],
        };
        let markers: Vec<(String, [f64; 2])> = self
            .settings
            .markers
            .iter()
            .map(|m| (m.name.clone(), [m.lon, m.lat]))
            .collect();
        let red = egui::Color32::from_rgb(255, 120, 100);
        for a in crate::tornado_projection::ahead(&p, &markers, towns)
            .iter()
            .filter(|a| a.arrival.in_cone)
            .take(12)
        {
            let at = screen(a.at[0], a.at[1]);
            painter.circle_filled(at, 5.0, halo);
            painter.circle_filled(at, 3.5, red);
            label(
                at + egui::vec2(-10.0, -24.0),
                format!("{} ~{}", a.name, clock(p.time_at(a.arrival.minutes))),
                red,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole app in its phone layout, with the explorer and the log in its sheet, under
    /// random taps, drags and scrolls everywhere: nothing may panic.
    #[test]
    #[ignore = "gpu + archived KTLX volumes: a monkey test of the phone app"]
    fn monkey_on_the_phone_app() {
        std::env::set_var("HOOKECHO_PHONE", "1");
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let storage = repo.join(format!("target/tornado-monkey/{}", std::process::id()));
        std::fs::create_dir_all(&storage).unwrap();
        crate::paths::set_base(storage.clone());
        let config = crate::paths::config_dir().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let settings = crate::settings::Settings {
            default_site: "KTLX".into(),
            setup_done: true,
            scan_chime: false,
            overlays_on: Some(Vec::new()),
            ..Default::default()
        };
        std::fs::write(
            config.join("settings.json"),
            serde_json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (device, queue, adapter) = crate::headless::init_gpu(&rt).unwrap();
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let renderer = eframe::egui_wgpu::Renderer::new(
            &device,
            format,
            eframe::egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let state = eframe::egui_wgpu::RenderState {
            available_adapters: vec![adapter.clone()],
            adapter,
            device,
            queue,
            target_format: format,
            renderer: std::sync::Arc::new(egui::mutex::RwLock::new(renderer)),
            surface_config: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
        };
        let ctx = egui::Context::default();
        let mut cc = eframe::CreationContext::_new_kittest(ctx.clone());
        cc.wgpu_render_state = Some(state);
        let mut app = HookEchoApp::new(&cc);
        let mut frame = eframe::Frame::_new_kittest();
        // Upright, and turned on its side now and then.
        let upright = (390.0f32, 844.0f32);
        let screen = |events: Vec<egui::Event>, t: f64, (w, h): (f32, f32)| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(w, h),
            )),
            events,
            time: Some(t),
            ..Default::default()
        };
        // A few frames first: the pane takes up its radar (and drops any loop it had) on the first.
        let started = std::time::Instant::now();
        for _ in 0..3 {
            let t = started.elapsed().as_secs_f64();
            let _ = ctx.run_ui(screen(Vec::new(), t, upright), |ui| {
                eframe::App::ui(&mut app, ui, &mut frame)
            });
        }

        let dir = std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR");
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().ends_with("_V06.gz"))
            .collect();
        files.sort();
        let ids: Vec<Identifier> = files
            .iter()
            .map(|f| Identifier::new(f.file_name().unwrap().to_string_lossy().into_owned()))
            .collect();
        for (f, id) in files.iter().zip(&ids) {
            let scan = wxdata::level2::decode_volume(std::fs::read(f).unwrap()).unwrap();
            app.scan_cache.put(id.name().to_string(), Arc::new(scan));
        }
        app.active = 0;
        let v = &mut app.views[0];
        v.site = Some("KTLX".into());
        v.timeline.frames = ids.clone();
        let day = ids[0].date_time().unwrap().date_naive();
        v.timeline.date = day;
        v.timeline.frames_key = Some(("KTLX".into(), day));
        v.timeline.following = false;
        v.timeline.playing = false;
        v.timeline.playhead = 7;
        app.tornado_log
            .hold_for_test(super::tornado_log_window::tests::sample());
        // The explorer reads its scans before the taps start, as on a phone left on it.
        app.open_tornado_history(None);
        while app.tornado_history.evidence.len() < app.tornado_history_wanted().len() {
            assert!(
                started.elapsed().as_secs() < 300,
                "the scans were not all read"
            );
            let t = started.elapsed().as_secs_f64();
            let _ = ctx.run_ui(screen(Vec::new(), t, upright), |ui| {
                eframe::App::ui(&mut app, ui, &mut frame)
            });
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(!app.tornado_history.tracks.is_empty(), "Moore is tracked");

        let mut seed = std::env::var("MONKEY_SEED")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0x51_7cc1_b727_220au64);
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let touch = |phase, p| egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase,
            pos: p,
            force: None,
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let frames: usize = std::env::var("MONKEY_FRAMES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1500);
        let mut pinch: Option<(egui::Pos2, f32)> = None;
        for n in 0..frames {
            let (w, h) = if (n / 300) % 2 == 1 {
                (upright.1, upright.0)
            } else {
                upright
            };
            // Every so often, one of the two windows to the front of the sheet, and a sheet size.
            if n % 100 == 0 {
                if (n / 100) % 2 == 0 {
                    app.open_tornado_history(None);
                } else {
                    app.open_tornado_log_at(None);
                }
                app.dock.sheet = [
                    chrome::Sheet::Half,
                    chrome::Sheet::Full,
                    chrome::Sheet::Half,
                ][(n / 200) % 3];
            }
            // Android's memory warnings, which trim the caches under whatever is going on.
            if n % 250 == 125 {
                let trim = if n % 750 == 125 {
                    super::memory_trim::Trim::Background
                } else {
                    super::memory_trim::Trim::Visible
                };
                app.trim_memory(trim);
            }
            let r = rnd();
            // Mostly in the sheet's part of the screen, sometimes the map.
            let y = if r % 4 == 0 {
                ((r >> 16) % h as u64) as f32
            } else {
                h * 0.45 + ((r >> 16) % (h as u64 / 2)) as f32
            };
            let pos = egui::pos2(((r >> 8) % w as u64) as f32, y);
            // Now and then two fingers, pinching the map or a chart.
            let finger = |id: u64, phase, p| egui::Event::Touch {
                device_id: egui::TouchDeviceId(1),
                id: egui::TouchId(id),
                phase,
                pos: p,
                force: None,
            };
            let events = if let Some((c, d)) = pinch {
                let d2: f32 = if r & 2 == 0 {
                    (d * 1.25).min(300.0)
                } else {
                    (d * 0.8).max(2.0)
                };
                let phase = if (r >> 30) % 6 == 0 {
                    pinch = None;
                    egui::TouchPhase::End
                } else {
                    pinch = Some((c, d2));
                    egui::TouchPhase::Move
                };
                vec![
                    finger(1, phase, c - egui::vec2(d2, 0.0)),
                    finger(2, phase, c + egui::vec2(d2, 0.0)),
                    egui::Event::Zoom(d2 / d),
                ]
            } else if (r >> 44) % 6 == 0 {
                pinch = Some((pos, 20.0));
                vec![
                    finger(1, egui::TouchPhase::Start, pos - egui::vec2(20.0, 0.0)),
                    finger(2, egui::TouchPhase::Start, pos + egui::vec2(20.0, 0.0)),
                ]
            } else {
                match (r >> 40) % 5 {
                    0 | 1 => vec![
                        touch(egui::TouchPhase::Start, pos),
                        egui::Event::PointerMoved(pos),
                        button(pos, true),
                    ],
                    2 => vec![
                        touch(egui::TouchPhase::End, pos),
                        egui::Event::PointerMoved(pos),
                        button(pos, false),
                        egui::Event::PointerGone,
                    ],
                    3 => vec![
                        touch(egui::TouchPhase::Move, pos),
                        egui::Event::PointerMoved(pos),
                    ],
                    _ => vec![egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, if r & 1 == 0 { 80.0 } else { -80.0 }),
                        modifiers: Default::default(),
                        phase: egui::TouchPhase::Move,
                    }],
                }
            };
            // Now and then Android's Back, which closes what is on top.
            let mut events = events;
            if (r >> 52) % 40 == 0 {
                events.push(egui::Event::Key {
                    key: egui::Key::BrowserBack,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                });
            }
            let input = screen(events, started.elapsed().as_secs_f64(), (w, h));
            let _ = ctx.run_ui(input, |ui| eframe::App::ui(&mut app, ui, &mut frame));
        }
        assert!(app.dock.phone, "drawn in the phone layout");
    }

    /// The explorer in a real app (isolated storage, network denied: run with HTTP(S)_PROXY at a
    /// closed port), on the Moore scans (`HOOKECHO_MOORE_DIR`) placed in the decode cache as a
    /// loop's downloads would be: opened from a click on Moore in the 20:16 scan, it reads all of
    /// them, picks Moore, keeps its ID when a re-read brings the scans back, and its picks take
    /// the pane to that scan.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "GPU + isolated app storage + archived KTLX volumes: run in its own process"]
    fn the_explorer_reads_the_loop_and_follows_moore_in_the_app() {
        for key in ["HTTP_PROXY", "HTTPS_PROXY"] {
            assert_eq!(std::env::var(key).as_deref(), Ok("http://127.0.0.1:9"));
        }
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let storage = repo.join(format!("target/tornado-history-app/{}", std::process::id()));
        std::fs::create_dir_all(&storage).unwrap();
        crate::paths::set_base(storage.clone());
        let config = crate::paths::config_dir().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let settings = crate::settings::Settings {
            default_site: "KTLX".into(),
            setup_done: true,
            scan_chime: false,
            overlays_on: Some(Vec::new()),
            ..Default::default()
        };
        std::fs::write(
            config.join("settings.json"),
            serde_json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (device, queue, adapter) = crate::headless::init_gpu(&rt).unwrap();
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let renderer = eframe::egui_wgpu::Renderer::new(
            &device,
            format,
            eframe::egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let state = eframe::egui_wgpu::RenderState {
            available_adapters: vec![adapter.clone()],
            adapter,
            device,
            queue,
            target_format: format,
            renderer: std::sync::Arc::new(egui::mutex::RwLock::new(renderer)),
            surface_config: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
        };
        let ctx = egui::Context::default();
        let mut cc = eframe::CreationContext::_new_kittest(ctx.clone());
        cc.wgpu_render_state = Some(state);
        let mut app = HookEchoApp::new(&cc);

        // The loop: thirteen KTLX scans, decoded into the cache as prefetch leaves them.
        let dir = std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR");
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().ends_with("_V06.gz"))
            .collect();
        files.sort();
        let ids: Vec<Identifier> = files
            .iter()
            .map(|f| Identifier::new(f.file_name().unwrap().to_string_lossy().into_owned()))
            .collect();
        for (f, id) in files.iter().zip(&ids) {
            let scan = wxdata::level2::decode_volume(std::fs::read(f).unwrap()).unwrap();
            app.scan_cache.put(id.name().to_string(), Arc::new(scan));
        }
        app.active = 0;
        let v = &mut app.views[0];
        v.site = Some("KTLX".into());
        v.timeline.frames = ids.clone();
        // The day's listing for the site, as a fetched one leaves it.
        let day = ids[0].date_time().unwrap().date_naive();
        v.timeline.date = day;
        v.timeline.frames_key = Some(("KTLX".into(), day));
        v.timeline.following = false;
        v.timeline.playing = false;
        let at = |hhmm: &str| {
            ids.iter()
                .position(|id| id.name().contains(&format!("_{hhmm}")))
                .unwrap()
        };
        v.timeline.playhead = at("2016");
        let t2016 = ids[at("2016")].date_time().unwrap();

        // Opened from Moore in the 20:16 scan, reading the whole loop.
        app.open_tornado_history(Some((t2016, -97.537, 35.320)));
        app.tornado_history.ui.span = window::Span::Loop;
        let frame = |app: &mut HookEchoApp| {
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.tornado_history_window(ui.ctx())
            });
        };
        let started = std::time::Instant::now();
        while app.tornado_history.evidence.len() < ids.len() {
            assert!(
                started.elapsed().as_secs() < 600,
                "the scans were not all read"
            );
            frame(&mut app);
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        frame(&mut app);
        let th = &app.tornado_history;
        let moore = th.selected().expect("Moore picked from the click");
        assert!(moore.points.len() >= 12, "{:?}", moore.stats());
        assert!(moore.at(t2016).is_some());
        let id = moore.id;

        // A re-read reads them all again; Moore keeps its number.
        app.tornado_history_action(Action::Reload, &ctx);
        let started = std::time::Instant::now();
        while app.tornado_history.evidence.len() < ids.len() {
            assert!(started.elapsed().as_secs() < 600);
            frame(&mut app);
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        frame(&mut app);
        assert_eq!(app.tornado_history.selected().map(|t| t.id), Some(id));

        // A pick in the window takes the pane to that scan, and Center there too.
        let t2008 = ids[at("2008")].date_time().unwrap();
        app.tornado_history_action(Action::Seek(t2008), &ctx);
        assert_eq!(app.views[0].timeline.playhead, at("2008"));
        let p = app
            .tornado_history
            .selected()
            .unwrap()
            .points
            .last()
            .unwrap()
            .clone();
        app.tornado_history_action(Action::Center(p.time, p.lon, p.lat), &ctx);
        assert_eq!(
            app.views[0].timeline.current().and_then(|f| f.date_time()),
            Some(p.time)
        );
        let (lon, lat) = crate::render::mercator::world_to_lonlat(
            app.views[0].camera.center.0,
            app.views[0].camera.center.1,
        );
        assert!((lon - p.lon).abs() < 1e-6 && (lat - p.lat).abs() < 1e-6);

        // A click on Moore's drawn position in the current scan opens it again.
        app.tornado_history.ui.selected = None;
        let prect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let vp = (800.0, 600.0);
        let cam = app.views[0].camera;
        let (sx, sy) =
            cam.world_to_screen(crate::render::mercator::lonlat_to_world(p.lon, p.lat), vp);
        assert!(app.tornado_history_click(0, egui::pos2(sx + 3.0, sy - 2.0), cam, prect, vp));
        frame(&mut app);
        assert_eq!(app.tornado_history.selected().map(|t| t.id), Some(id));
        // Somewhere empty is not taken.
        assert!(!app.tornado_history_click(0, egui::pos2(5.0, 5.0), cam, prect, vp));

        // In the workstation layouts the explorer is a dock window, open while it is.
        let docked = app.workstation_chrome();
        if docked {
            assert!(app.dock.shown(chrome::DockWin::TornadoHistory));
        }
        // Closed, a click on the marker leaves it to the marker's card, whose History & stats
        // button opens the explorer on that tornado.
        if docked {
            app.dock.tornado_history.open = false;
        }
        app.tornado_history.open = false;
        frame(&mut app);
        assert!(!app.tornado_history.open);
        assert!(!app.tornado_history_click(0, egui::pos2(sx + 3.0, sy - 2.0), cam, prect, vp));
        app.tornado_history.ui.selected = None;
        ctx.data_mut(|d| {
            d.insert_temp(
                super::detector_markers::tornado_card_request_id(),
                Some((
                    0usize,
                    super::detector_markers::TornadoCardRequest::History {
                        lon: p.lon,
                        lat: p.lat,
                    },
                )),
            )
        });
        frame(&mut app);
        frame(&mut app);
        assert!(app.tornado_history.open);
        if docked {
            assert!(app.dock.shown(chrome::DockWin::TornadoHistory));
        }
        assert_eq!(app.tornado_history.selected().map(|t| t.id), Some(id));
        // Its Log button opens the log at this radar.
        ctx.data_mut(|d| {
            d.insert_temp(
                super::detector_markers::tornado_card_request_id(),
                Some((0usize, super::detector_markers::TornadoCardRequest::Log)),
            )
        });
        frame(&mut app);
        assert!(app.tornado_log.open);
        if docked {
            assert!(app.dock.tornado_log.open);
        }

        // Back at 20:16: Moore's projection reaches a saved marker ahead of it, and the window
        // lists it.
        app.tornado_history_action(Action::Seek(t2016), &ctx);
        let (_, proj) = app.tornado_history.projection(Some(t2016)).unwrap();
        assert!((40.0..110.0).contains(&proj.heading_deg), "{proj:?}");
        let home = crate::geo::destination_point(proj.origin, proj.heading_deg, 5.0);
        app.settings.markers.push(crate::settings::Marker {
            id: "home".into(),
            name: "Home".into(),
            lon: home[0],
            lat: home[1],
            icon: None,
            alert_radius_mi: crate::settings::default_alert_radius_mi(),
            video_url: String::new(),
            home: true,
        });
        frame(&mut app);
        // Pan centres the map without changing the scan.
        app.tornado_history_action(Action::Pan(home[0], home[1]), &ctx);
        assert_eq!(app.views[0].timeline.playhead, at("2016"));
        let c = app.views[0].camera.center;
        let (lon, _) = crate::render::mercator::world_to_lonlat(c.0, c.1);
        assert!((lon - home[0]).abs() < 1e-6);
        // Towns asked for with the network denied: the lookup fails and says so.
        app.tornado_history_action(Action::FindTowns, &ctx);
        let key = app.tornado_history.towns_key(id, &proj);
        let started = std::time::Instant::now();
        loop {
            // The app takes finished lookups once a frame.
            app.sync_towns();
            frame(&mut app);
            if matches!(
                app.towns.state(&key),
                Some(super::super::community_targets::TownsState::Failed(_))
            ) {
                break;
            }
            assert!(
                started.elapsed().as_secs() < 60,
                "{:?}",
                app.towns.state(&key)
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }

        // The projection on the map, over a plain background, for review.
        let gpu = crate::headless::ui::Snapshot::new().expect("GPU adapter");
        let out = repo.join("target/ui-review");
        std::fs::create_dir_all(&out).unwrap();
        let cam = crate::render::mercator::Camera::at_lonlat(
            proj.origin[0] + 0.12,
            proj.origin[1] + 0.02,
            11.0,
        );
        gpu.save(&out.join("tornado-projection-map.png"), 900, 600, |ui| {
            let prect = ui.max_rect();
            ui.painter()
                .rect_filled(prect, 0.0, egui::Color32::from_rgb(28, 32, 38));
            let vp = (prect.width(), prect.height());
            app.paint_tornado_history(ui.painter(), prect, cam, vp, 0);
        })
        .unwrap();

        // And on a phone's map, above its sheet.
        gpu.save(
            &out.join("tornado-projection-map-phone.png"),
            390,
            520,
            |ui| {
                let prect = ui.max_rect();
                ui.painter()
                    .rect_filled(prect, 0.0, egui::Color32::from_rgb(28, 32, 38));
                let vp = (prect.width(), prect.height());
                app.paint_tornado_history(ui.painter(), prect, cam, vp, 0);
            },
        )
        .unwrap();

        // The loop's verdicts are in the Tornado ID log, Moore as one tornado of several scans.
        app.tornado_log_review_all();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.tornado_log_window(ui.ctx())
        });
        let (verdicts, tornadoes) = app.tornado_log_review_counts();
        assert!(verdicts >= 5, "{verdicts}");
        let moore = tornadoes.iter().max_by_key(|t| t.verdicts.len()).unwrap();
        assert_eq!(moore.site, "KTLX");
        assert!(moore.verdicts.len() >= 5, "{moore:?}");
        assert!(moore.path_km > 5.0, "{moore:?}");
        // Its row takes the map to its first verdict's scan.
        app.tornado_log_review_show_first(&ctx);
        assert_eq!(
            app.views[0].timeline.current().and_then(|f| f.date_time()),
            Some(moore.first)
        );
        // Its path on the map, for review.
        let cam = crate::render::mercator::Camera::at_lonlat(-97.47, 35.33, 10.5);
        gpu.save(&out.join("tornado-log-map.png"), 900, 600, |ui| {
            let prect = ui.max_rect();
            ui.painter()
                .rect_filled(prect, 0.0, egui::Color32::from_rgb(28, 32, 38));
            let vp = (prect.width(), prect.height());
            app.paint_tornado_log(ui.painter(), prect, cam, vp, 0);
        })
        .unwrap();
        gpu.save(&out.join("tornado-log-map-phone.png"), 390, 520, |ui| {
            let prect = ui.max_rect();
            ui.painter()
                .rect_filled(prect, 0.0, egui::Color32::from_rgb(28, 32, 38));
            let vp = (prect.width(), prect.height());
            app.paint_tornado_log(ui.painter(), prect, cam, vp, 0);
        })
        .unwrap();

        // Both windows as a right-hand dock draws them, at their natural width.
        app.dock.tornado_history.open = true;
        app.dock.tornado_log.open = true;
        app.tornado_history.open = true;
        for (w, name, width) in [
            (
                chrome::DockWin::TornadoHistory,
                "tornado-history-docked.png",
                560,
            ),
            (chrome::DockWin::TornadoLog, "tornado-log-docked.png", 540),
        ] {
            gpu.save(&out.join(name), width, 900, |ui| {
                let ctx = ui.ctx().clone();
                egui::Frame::NONE
                    .fill(egui::Color32::from_rgb(24, 27, 32))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        app.dock_window_for_review(w, ui, &ctx);
                    });
            })
            .unwrap();
        }
        // And in a phone's bottom sheet, half and full height, as the phone layout draws it.
        for (w, stem) in [
            (chrome::DockWin::TornadoHistory, "tornado-history"),
            (chrome::DockWin::TornadoLog, "tornado-log"),
        ] {
            for (sheet, kind, (sw, sh)) in [
                (chrome::Sheet::Half, "half", (390, 844)),
                (chrome::Sheet::Full, "full", (390, 844)),
                // The phone turned on its side.
                (chrome::Sheet::Half, "landscape-half", (844, 390)),
                (chrome::Sheet::Full, "landscape-full", (844, 390)),
            ] {
                let name = format!("{stem}-phone-app-{kind}.png");
                gpu.save(&out.join(name), sw, sh, |ui| {
                    let ctx = ui.ctx().clone();
                    ui.painter().rect_filled(
                        ui.max_rect(),
                        0.0,
                        egui::Color32::from_rgb(28, 32, 38),
                    );
                    app.phone_sheet_for_review(ui, &ctx, w, sheet);
                })
                .unwrap();
            }
        }
        // The explorer's plots in the full sheet: its projected path, then its charts.
        for (path, name) in [
            (true, "tornado-history-phone-app-path.png"),
            (false, "tornado-history-phone-app-charts.png"),
        ] {
            app.tornado_history.ui.review_tab(path);
            gpu.save(&out.join(name), 390, 844, |ui| {
                let ctx = ui.ctx().clone();
                ui.painter()
                    .rect_filled(ui.max_rect(), 0.0, egui::Color32::from_rgb(28, 32, 38));
                app.phone_sheet_for_review(
                    ui,
                    &ctx,
                    chrome::DockWin::TornadoHistory,
                    chrome::Sheet::Full,
                );
            })
            .unwrap();
        }
        app.dock.phone = false;
    }
}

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
const MAX_READING: usize = 2;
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

    /// The picked tornado, while the window is open.
    fn selected(&self) -> Option<&Track> {
        let id = self.ui.selected?;
        self.tracks.iter().find(|t| t.id == id)
    }
}

impl HookEchoApp {
    /// Open the explorer, picking the tornado at `(lon, lat)` in the scan at `time` once it is read.
    pub(crate) fn open_tornado_history(&mut self, focus: Option<(DateTime<Utc>, f64, f64)>) {
        let th = &mut self.tornado_history;
        th.open = true;
        th.focus = focus;
        if focus.is_some() {
            th.ui.selected = None;
        }
    }

    /// The active pane's frames the explorer reads: the span ending at the playhead.
    fn tornado_history_wanted(&self) -> Vec<Identifier> {
        let tl = &self.views[self.active].timeline;
        if tl.frames.is_empty() {
            return Vec::new();
        }
        // The whole loop whatever the playhead; a "last N" span ends at the playhead.
        let Some(n) = self.tornado_history.ui.span.scans() else {
            return tl.frames.clone();
        };
        let end = tl.playhead.min(tl.frames.len() - 1);
        tl.frames[(end + 1).saturating_sub(n)..=end].to_vec()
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
        let Some(site) = site else { return };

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
                _ => fetch.push(id.clone()),
            }
        }
        for id in fetch {
            if book(&self.prefetching).len() >= MAX_PREFETCH_INFLIGHT {
                break;
            }
            let name = id.name().to_string();
            let tries = self.tornado_history.requested.get(&name).map_or(0, |r| r.1);
            self.tornado_history
                .requested
                .insert(name, (wxdata::clock::Instant::now(), tries + 1));
            self.spawn_prefetch(idx, id, &site, ctx);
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

    pub(crate) fn tornado_history_window(&mut self, ctx: &egui::Context) {
        if !self.tornado_history.open {
            return;
        }
        self.tornado_history_step(ctx);
        let idx = self.active;
        let wanted = self.tornado_history_wanted();
        let playhead = self.views[idx]
            .timeline
            .current()
            .and_then(|id| id.date_time());
        let site = self.views[idx].site.clone().unwrap_or_default();
        let tz = self.active_tz();
        let metric_units = self.metric();
        let mut actions = Vec::new();
        let th = &mut self.tornado_history;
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
            failed,
            busy,
            playhead,
            tz,
            metric_units,
        };
        let open = window::show(ctx, &view, &mut th.ui, &mut actions);
        if !open {
            th.open = false;
        }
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
            }
            Action::SetSpan => {}
            Action::Reload => self.tornado_history.forget_scans(),
            Action::Copy(text) => ctx.copy_text(text),
        }
        ctx.request_repaint();
    }

    /// A click on a Tornado ID marker (or, while the explorer is open, on a drawn tornado) opens
    /// the explorer on it. True when the click was taken.
    pub(crate) fn tornado_history_click(
        &mut self,
        idx: usize,
        pos: egui::Pos2,
        cam: crate::render::mercator::Camera,
        prect: egui::Rect,
        vp: (f32, f32),
    ) -> bool {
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
            .filter(|(name, _, _)| Some(name.as_str()) == volume)
            .and_then(|(_, ids, _)| ids.iter().find(|t| near(t.lon, t.lat)))
            .map(|t| (t.lon, t.lat));
        let drawn = (self.tornado_history.open && idx == self.active)
            .then(|| {
                self.tornado_history
                    .tracks
                    .iter()
                    .filter_map(|t| t.at(time))
                    .find(|p| near(p.lon, p.lat))
                    .map(|p| (p.lon, p.lat))
            })
            .flatten();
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
        // Where it is in the scan on screen, or where it was last seen before it.
        let here = now.and_then(|n| t.points.iter().zip(&pts).rev().find(|(p, _)| p.time <= n));
        if let Some((p, at)) = here {
            let current = Some(p.time) == now;
            painter.circle_stroke(*at, 9.0, egui::Stroke::new(2.0, egui::Color32::WHITE));
            let label = if current {
                format!("Tornado #{}", t.id)
            } else {
                format!("Tornado #{} (last seen here)", t.id)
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

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}

//! Open Radar Volume in the app (`crate::open_volume` holds the import and the frame registry):
//! the picker and drag-and-drop, putting a finished import on a pane, a local pane's timeline,
//! the import/source page, and the source stamp every export of a local pane carries.

use super::*;
use crate::open_volume as ov;
use std::sync::atomic::{AtomicBool, Ordering};

/// The page is open. One page app-wide, so a flag rather than a field on the (size-capped) app.
static PAGE_OPEN: AtomicBool = AtomicBool::new(false);
/// Asked for again: come back over whatever page covers it.
static RAISE: AtomicBool = AtomicBool::new(false);

/// Page title, also its drawer key.
pub(crate) const PAGE: &str = "Open radar volume";

/// What the picker offers first. Level II archive objects often have no extension at all, so an
/// "all files" choice is always there too; the content decides, not the name.
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
const EXTENSIONS: &[&str] = &[
    "ar2v", "gz", "bz2", "h5", "hdf", "hdf5", "odim", "V06", "V03", "nc", "cdf", "netcdf", "uf",
    "RAW", "raw", "sigmet", "vol", "azi", "ele", "zip", "tar", "tgz", "l3", "nids",
];

pub(crate) fn open_page() {
    PAGE_OPEN.store(true, Ordering::Relaxed);
    RAISE.store(true, Ordering::Relaxed);
}

/// The credit line a radar network's licence asks for, or `None` for one that asks for nothing
/// (NOAA's WSR-88Ds and TDWRs are public domain). One arm per source, added as sources are.
///
/// ponytail: a function, not a NOTICE file or a licence registry. Attribution belongs on the map
/// beside the data it covers; if a distribution ever needs a bundled notice, generate it from here.
pub(crate) fn data_attribution(site_id: &str) -> Option<&'static str> {
    match wxdata::sites::network(site_id) {
        wxdata::sites::Network::Dwd => Some("Radar data © Deutscher Wetterdienst (DL-DE/BY-2.0)"),
        // ORD publishes every member's data under one licence, and the credit EUMETNET asks for
        // names the network rather than the twenty national services behind it.
        wxdata::sites::Network::Opera => {
            Some("Radar data © EUMETNET OPERA / OpenRadarData (CC BY 4.0)")
        }
        _ => None,
    }
}

/// The credit line under a pane: a local frame's source stamp, else the network's licence
/// credit. Painted on the map, so every screenshot, loop and analysis export carries it.
pub(crate) fn pane_credit(view: &crate::view::MapView) -> Option<String> {
    credit_line(
        view.site.as_deref(),
        view.volume.as_ref().map(|v| v.name.as_str()),
    )
}

fn credit_line(site: Option<&str>, frame: Option<&str>) -> Option<String> {
    frame
        .and_then(ov::stamp)
        .or_else(|| site.and_then(data_attribution).map(String::from))
}

impl HookEchoApp {
    /// Ask for files (or, `folder`, a directory) to open.
    pub(crate) fn pick_radar_files(&mut self, folder: bool, ctx: &egui::Context) {
        open_page();
        #[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
        {
            let dialog = rfd::FileDialog::new();
            let sources = if folder {
                dialog.pick_folder().map(|d| ov::folder(&d))
            } else {
                dialog
                    .add_filter(
                        "Radar volumes (Level II, Level III, ODIM_H5, CF/Radial, SIGMET, UF, DORADE, Rainbow, GAMIC)",
                        EXTENSIONS,
                    )
                    .add_filter("All files", &["*"])
                    .pick_files()
                    .map(|v| v.into_iter().map(ov::Source::path).collect())
            };
            if let Some(s) = sources.filter(|s: &Vec<ov::Source>| !s.is_empty()) {
                self.start_radar_import(s, ctx);
            }
        }
        #[cfg(any(target_os = "android", target_arch = "wasm32"))]
        {
            let _ = (folder, ctx);
            crate::dialog::request_open(crate::dialog::ImportKind::RadarVolume, "");
        }
    }

    pub(crate) fn start_radar_import(&mut self, sources: Vec<ov::Source>, ctx: &egui::Context) {
        open_page();
        let n = sources.len();
        ov::start(sources, &self.spawner, ctx.clone());
        self.toast(
            ToastKind::Info,
            format!("Opening {n} radar file{}…", if n == 1 { "" } else { "s" }),
        );
    }

    /// Files dropped on the window this frame: radar files are imported together; a GIS layer,
    /// palette, GPX track or case goes where its picker would have sent it.
    pub(crate) fn take_dropped_files(&mut self, ctx: &egui::Context) -> Vec<ov::Source> {
        use crate::dialog::ImportKind as K;
        let dropped = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
        let mut radar = Vec::new();
        for f in dropped {
            let name = f
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| f.name.clone());
            let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            let kind = match ext.as_str() {
                "geojson" | "shp" | "kml" | "kmz" => Some(K::GisFile),
                "pal" | "pal3" => Some(K::Palette),
                "gpx" => Some(K::ChaseGpx),
                _ => None,
            };
            if let Some(kind) = kind {
                self.apply_import(crate::dialog::Import {
                    kind,
                    tag: String::new(),
                    path: f.path.clone().unwrap_or_else(|| name.clone().into()),
                    bytes: f.bytes.map(|b| b.to_vec()),
                });
                continue;
            }
            match (f.path, f.bytes) {
                (Some(p), _) if p.is_dir() => radar.extend(ov::folder(&p)),
                (Some(p), _) => radar.push(ov::Source::path(p)),
                (None, Some(b)) => radar.push(ov::Source::bytes(name, b.to_vec())),
                (None, None) => {}
            }
        }
        radar
    }

    /// While files hover over the window: say what dropping them does.
    pub(crate) fn drop_hint(&self, ctx: &egui::Context) {
        let n = ctx.input(|i| i.raw.hovered_files.len());
        if n == 0 {
            return;
        }
        let rect = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("radar_drop_hint"),
        ));
        painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(150));
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            format!(
                "Drop to open {n} file{} — radar volumes (Level II, ODIM_H5, CF/Radial, SIGMET, UF, DORADE, Rainbow, GAMIC) go on the \
                 active pane's timeline",
                if n == 1 { "" } else { "s" }
            ),
            egui::FontId::proportional(18.0),
            egui::Color32::WHITE,
        );
    }

    /// A finished import goes on the active pane, once.
    pub(crate) fn apply_radar_import(&mut self) {
        let Some(job) = ov::job() else { return };
        if !job.finished.load(Ordering::Acquire) || job.applied.swap(true, Ordering::AcqRel) {
            return;
        }
        let outcomes = job.outcomes();
        let opened = outcomes
            .iter()
            .filter(|o| {
                matches!(
                    o,
                    ov::Outcome::Opened { .. } | ov::Outcome::Rhi { .. } | ov::Outcome::Grid { .. }
                )
            })
            .count();
        let failed = outcomes.len() - opened;
        if let Some(site) = job.primary() {
            let idx = self.active.min(self.views.len() - 1);
            self.views[idx].site = Some(site.to_string());
        }
        let msg = match (opened, failed) {
            (0, _) => {
                format!("No radar volume opened ({failed} not opened, see Open radar volume)")
            }
            (n, 0) => format!("Opened {n} radar file{}", if n == 1 { "" } else { "s" }),
            (n, f) => format!("Opened {n}; {f} not opened (reasons on the Open radar volume page)"),
        };
        let kind = if opened == 0 {
            ToastKind::Error
        } else {
            ToastKind::Info
        };
        self.toast(kind, msg);
    }

    /// A local radar's timeline is its opened files: list them, oldest first, and never follow
    /// "live". Runs once the pane's site change has been taken (`sync_pane`), and again whenever
    /// another import adds frames for the same radar.
    pub(crate) fn list_local_frames(&mut self, idx: usize) {
        let v = &mut self.views[idx];
        let local = v.site.as_deref().is_some_and(wxdata::sites::is_local);
        // Files have no model forecast after them; a live radar gets its tail back.
        v.timeline.forecast_hours = if local {
            0
        } else {
            crate::timeline::Timeline::default().forecast_hours
        };
        let Some(site) = v.site.clone().filter(|_| local) else {
            return;
        };
        // A saved case's stretch of them is listed as any other stretch is.
        if v.loaded_site != v.site || v.timeline.window().is_some() {
            return;
        }
        let ids = ov::identifiers(&site);
        let fresh = v.timeline.frames_key.as_ref().map(|k| k.0.as_str()) != Some(site.as_str());
        if !fresh && ids.len() == v.timeline.frames.len() {
            if v.timeline.following {
                v.timeline.following = false; // there is no live head to follow
            }
            return;
        }
        let (Some(first), Some(last)) = (
            ids.first().and_then(|i| i.date_time()),
            ids.last().and_then(|i| i.date_time()),
        ) else {
            return;
        };
        if fresh {
            // A time carried over from the previous radar means nothing here unless it falls
            // inside these files; otherwise start at the first of them.
            let slack = chrono::Duration::minutes(30);
            if v.timeline
                .seek_target
                .is_none_or(|t| t < first - slack || t > last + slack)
            {
                v.timeline.seek_target = Some(first);
            }
            v.timeline.playing = false;
        } else {
            v.timeline.seek_target = v.timeline.current().and_then(|i| i.date_time());
        }
        v.timeline.date = first.date_naive();
        v.timeline.set_frames(ids, (site, first.date_naive()));
        v.timeline.following = false;
        self.pane_shown.remove(&idx);
    }

    /// The page: open, progress and cancel, every file's outcome, the radars opened, and the
    /// active pane's source exactly as its file(s) recorded it.
    pub(crate) fn show_open_volume_page(&mut self, ctx: &egui::Context) {
        let mut open = PAGE_OPEN.load(Ordering::Relaxed);
        if !open {
            return;
        }
        if RAISE.swap(false, Ordering::Relaxed) {
            self.drawer.raise(PAGE);
        }
        let Some(window) = self.drawer.page(
            ctx,
            PAGE,
            &mut open,
            false,
            egui::Window::new(PAGE).default_width(460.0),
        ) else {
            PAGE_OPEN.store(open, Ordering::Relaxed);
            return;
        };
        let mut pick = None;
        let mut show = None;
        let mut close = None;
        let mut fetch_url = None;
        window.show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open files…").clicked() {
                    pick = Some(false);
                }
                if !cfg!(any(target_os = "android", target_arch = "wasm32"))
                    && ui.button("Open folder…").clicked()
                {
                    pick = Some(true);
                }
            });
            ui.weak(
                "NEXRAD Level II, ODIM_H5, CF/Radial, SIGMET/IRIS RAW, UF, DORADE, Rainbow 5 and GAMIC HDF5, any number at once, \
                 in any order, loose or in a zip: they play in observation order. You can also \
                 drop files on the window.",
            );
            ui.horizontal(|ui| {
                let id = ui.id().with("open-volume-url");
                let mut url: String = ui.data_mut(|d| d.get_temp(id).unwrap_or_default());
                ui.add(
                    egui::TextEdit::singleline(&mut url)
                        .hint_text("https://… radar file or zip")
                        .desired_width(300.0),
                );
                if ui
                    .add_enabled(!url.trim().is_empty(), egui::Button::new("Open URL"))
                    .on_hover_text("Download it (up to 512 MB) and open it like a local file")
                    .clicked()
                {
                    fetch_url = Some(url.trim().to_string());
                }
                ui.data_mut(|d| d.insert_temp(id, url));
            });
            if let Some(job) = ov::job() {
                ui.separator();
                let active = self.views[self.active].site.clone();
                job_ui(ui, &job, active.as_deref(), &mut show);
            }
            let radars = ov::radars();
            if !radars.is_empty() {
                ui.separator();
                ui.strong("Opened radars");
                let active = self.views[self.active].site.clone();
                for (site, n, src) in radars {
                    ui.horizontal(|ui| {
                        ui.label(format!(
                            "{site} — {n} volume{} — {src}",
                            if n == 1 { "" } else { "s" }
                        ));
                        if active.as_deref() != Some(site) && ui.small_button("Show here").clicked()
                        {
                            show = Some(site);
                        }
                        if ui
                            .small_button("Close")
                            .on_hover_text("Forget these files; panes showing them keep the volume")
                            .clicked()
                        {
                            close = Some(site);
                        }
                    });
                }
            }
            let frame = self.views[self.active]
                .volume
                .as_ref()
                .map(|v| v.name.clone())
                .and_then(|n| ov::frame(&n));
            if let Some(frame) = frame {
                ui.separator();
                if let Some(moved) = position_ui(ui, &frame) {
                    show = Some(moved);
                }
                source_ui(ui, &frame);
            }
        });
        PAGE_OPEN.store(open, Ordering::Relaxed);
        if let Some(url) = fetch_url {
            self.toast(
                ToastKind::Info,
                format!("Downloading {}…", ov::url_name(&url)),
            );
            ov::start_url(url, self.http.clone(), &self.spawner, ctx.clone());
        }
        if let Some(folder) = pick {
            self.pick_radar_files(folder, ctx);
        }
        if let Some(site) = show {
            self.views[self.active].site = Some(site.to_string());
        }
        if let Some(site) = close {
            ov::close(site);
        }
    }
}

fn job_ui(ui: &mut egui::Ui, job: &ov::Job, active: Option<&str>, show: &mut Option<&'static str>) {
    let done = job.done.load(Ordering::Relaxed);
    if !job.finished.load(Ordering::Acquire) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!(
                "Reading {} of {}: {}",
                (done + 1).min(job.total),
                job.total,
                job.current.lock().unwrap_or_else(|e| e.into_inner())
            ));
        });
        ui.add(egui::ProgressBar::new(
            done as f32 / job.total.max(1) as f32,
        ));
        if ui.button("Cancel").clicked() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        return;
    }
    let outcomes = job.outcomes();
    let opened = outcomes
        .iter()
        .filter(|o| {
            matches!(
                o,
                ov::Outcome::Opened { .. } | ov::Outcome::Rhi { .. } | ov::Outcome::Grid { .. }
            )
        })
        .count();
    ui.strong(format!("{opened} of {} file(s) opened", outcomes.len()));
    for o in &outcomes {
        match o {
            ov::Outcome::Opened { .. } => {}
            ov::Outcome::Failed { file, reason } => {
                ui.colored_label(
                    egui::Color32::from_rgb(230, 110, 100),
                    format!("Not opened: {file} — {reason}"),
                );
            }
            ov::Outcome::Duplicate { file, of } => {
                ui.weak(format!("Skipped: {file} — the same volume as {of}"));
            }
            ov::Outcome::Rhi {
                file,
                sweeps,
                profiles,
            } => {
                ui.horizontal(|ui| {
                    ui.label(match (*sweeps, *profiles) {
                        (s, 0) => format!("Native RHI: {file} — {s} sweep(s)"),
                        (0, p) => format!("Vertically pointing: {file} — {p} sweep(s)"),
                        (s, p) => format!(
                            "Native RHI and vertically pointing: {file} — {s} + {p} sweep(s)"
                        ),
                    });
                    if ui.small_button("Show").clicked() {
                        ov::request_rhi(file);
                    }
                });
            }
            ov::Outcome::Grid { file, fields, dims } => {
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "Projected grid: {file} — {fields} field(s), {} × {} × {} cells",
                        dims.0, dims.1, dims.2
                    ));
                    if ui.small_button("Show").clicked() {
                        ov::request_grid(file);
                    }
                });
            }
            ov::Outcome::NotRead { file } => {
                ui.weak(format!("Not read: {file} — the import was cancelled"));
            }
        }
    }
    if let Some(site) = job.primary().filter(|s| Some(*s) != active) {
        if ui.small_button(format!("Show {site} here")).clicked() {
            *show = Some(site);
        }
    }
}

/// What the file(s) behind the shown volume said, as written.
/// The radar position in use beside the file's own, and a way to set it by hand (a mobile radar
/// with a wrong or missing GPS fix, an archive with a truncated position). Returns the new radar
/// id when the position changed, so the pane can follow it.
fn position_ui(ui: &mut egui::Ui, frame: &ov::LocalFrame) -> Option<&'static str> {
    let r = frame.records.first()?;
    let mut out = None;
    egui::CollapsingHeader::new(match frame.position {
        Some(_) => "Position — set by hand",
        None => "Position — as the file records it",
    })
    .id_salt(("open_volume_pos", frame.site))
    .show(ui, |ui| {
        ui.label(format!(
            "File: {:.5}°, {:.5}°, {:.0} m MSL",
            r.lat, r.lon, r.height_m
        ));
        if let Some((lat, lon, h)) = frame.position {
            ui.label(format!(
                "In use: {lat:.5}°, {lon:.5}°, {h:.0} m MSL (set by hand)"
            ));
        }
        let id = ui.id().with(("pos_edit", frame.site));
        let mut v: (f64, f64, f64) = ui.data_mut(|d| {
            d.get_temp(id)
                .unwrap_or(frame.position.unwrap_or((r.lat, r.lon, r.height_m)))
        });
        ui.horizontal(|ui| {
            ui.label("Lat");
            ui.add(
                egui::DragValue::new(&mut v.0)
                    .speed(0.0001)
                    .range(-90.0..=90.0)
                    .max_decimals(5),
            );
            ui.label("Lon");
            ui.add(
                egui::DragValue::new(&mut v.1)
                    .speed(0.0001)
                    .range(-180.0..=180.0)
                    .max_decimals(5),
            );
            ui.label("m MSL");
            ui.add(
                egui::DragValue::new(&mut v.2)
                    .speed(1.0)
                    .range(-500.0..=9000.0),
            );
        });
        ui.horizontal(|ui| {
            if ui
                .button("Use this position")
                .on_hover_text(
                    "Draw every volume of this radar here. The file's position stays on record, \
                     on the pane stamp and in exports.",
                )
                .clicked()
            {
                out = ov::set_position(frame.site, Some(v));
            }
            if frame.position.is_some() && ui.button("Back to the file's position").clicked() {
                out = ov::set_position(frame.site, None);
                v = (r.lat, r.lon, r.height_m);
            }
        });
        ui.data_mut(|d| d.insert_temp(id, v));
    });
    out
}

fn source_ui(ui: &mut egui::Ui, frame: &ov::LocalFrame) {
    ui.strong(format!(
        "Source of {}",
        frame.time.format("%Y-%m-%d %H:%M:%SZ")
    ));
    for r in &frame.records {
        egui::CollapsingHeader::new(format!("{} — {}", r.file_name, r.format.label()))
            .id_salt(("open_volume_src", &r.file_name))
            .default_open(frame.records.len() == 1)
            .show(ui, |ui| {
                egui::Grid::new(("src_grid", &r.file_name))
                    .num_columns(2)
                    .show(ui, |ui| {
                        let mut row = |k: &str, v: String| {
                            ui.weak(k);
                            ui.label(v);
                            ui.end_row();
                        };
                        row("Radar (as written)", r.source_id.clone());
                        row("Shown as", frame.site.to_string());
                        row("Object", r.object.clone());
                        row(
                            "Position (as recorded)",
                            format!("{:.5}°, {:.5}°, {:.0} m MSL", r.lat, r.lon, r.height_m),
                        );
                        row("Start", r.time.to_rfc3339());
                        if let Some(e) = r.end {
                            row("End", e.to_rfc3339());
                        }
                        row("Size", format!("{:.1} MB", r.size_bytes as f64 / 1e6));
                    });
                egui::CollapsingHeader::new(format!("{} sweeps", r.sweeps.len()))
                    .id_salt(("src_sweeps", &r.file_name))
                    .show(ui, |ui| {
                        for s in &r.sweeps {
                            ui.label(format!(
                                "{:>5.2}°  {} rays × {} gates of {:.0} m from {:.0} m  {}",
                                s.elevation_deg,
                                s.rays,
                                s.gates,
                                s.gate_m,
                                s.first_gate_m,
                                s.quantities.join(" ")
                            ));
                        }
                    });
                ui.label("Missing values");
                for m in &r.missing {
                    ui.weak(format!("• {m}"));
                }
                if !r.notes.is_empty() {
                    ui.label("Conversion");
                    for n in &r.notes {
                        ui.weak(format!("• {n}"));
                    }
                }
                egui::CollapsingHeader::new("Original metadata and processing history")
                    .id_salt(("src_attrs", &r.file_name))
                    .show(ui, |ui| {
                        for (k, v) in &r.attributes {
                            ui.horizontal_wrapped(|ui| {
                                ui.weak(k);
                                ui.label(v);
                            });
                        }
                    });
            });
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod acceptance {
    use super::*;

    /// Native RHI through the whole app on a GPU: two real RHI files (Py-ART's CF/Radial and
    /// SIGMET examples) are dropped on the window. Neither has a plan view; both open as RHI,
    /// the first view opens by itself, and the second is opened from the import report.
    /// Renders `target/ui-review/native-rhi-*.png`.
    #[test]
    #[ignore = "GPU + isolated app storage: run in its own process"]
    fn gpu_native_rhi_drop_opens_its_view() {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let out = repo.join("target/ui-review");
        let storage = repo.join(format!("target/native-rhi/{}", std::process::id()));
        std::fs::create_dir_all(&storage).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        crate::paths::set_base(storage.clone());
        let config = crate::paths::config_dir().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let settings = crate::settings::Settings {
            default_site: "KTLX".into(),
            setup_done: true,
            scan_chime: false,
            overlays_on: Some(Vec::new()),
            whats_new_seen: crate::ui::help_hub::newest_release()
                .map(crate::ui::whats_new::key)
                .unwrap_or_default(),
            // Map moves land at once: the harness clock does not run a camera flight.
            reduce_motion: true,
            ..Default::default()
        };
        std::fs::write(
            config.join("settings.json"),
            serde_json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        let data = repo.join("crates/wxdata/tests/data/pyart");
        let drops = [
            data.join("example_cfradial_rhi.nc"),
            data.join("example_sigmet_rhi.sigmet"),
        ];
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
        let mut cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        cc.wgpu_render_state = Some(state.clone());
        let mut app = HookEchoApp::new(&cc);
        let mut frame = eframe::Frame::_new_kittest();
        let size = (1500, 900);
        let mut shoot = |label: &str, app: &mut HookEchoApp, drop: bool| {
            let path = out.join(format!("native-rhi{label}.png"));
            let mut first = drop;
            crate::headless::ui::save_with_state(&state, &path, size, 4, |ui| {
                if std::mem::take(&mut first) {
                    ui.ctx().input_mut(|i| {
                        i.raw.dropped_files = drops
                            .iter()
                            .map(|p| egui::DroppedFile {
                                path: Some(p.clone()),
                                ..Default::default()
                            })
                            .collect()
                    });
                }
                eframe::App::ui(app, ui, &mut frame)
            })
            .unwrap();
            path
        };
        shoot("-dropped", &mut app, true);
        let t0 = wxdata::clock::Instant::now();
        while app.rhi_view.is_none() {
            assert!(t0.elapsed().as_secs() < 60, "the RHI view never opened");
            std::thread::sleep(std::time::Duration::from_millis(100));
            shoot("-loading", &mut app, false);
        }
        let outcomes = ov::job().unwrap().outcomes();
        let rhi: Vec<_> = outcomes
            .iter()
            .filter_map(|o| match o {
                ov::Outcome::Rhi { file, sweeps, .. } => Some((file.clone(), *sweeps)),
                _ => None,
            })
            .collect();
        assert_eq!(rhi.len(), 2, "{outcomes:#?}");
        let v = app.rhi_view.as_ref().unwrap();
        assert_eq!(v.file, "example_cfradial_rhi.nc");
        assert_eq!(v.opened.record.format, wxdata::radar_file::Format::CfRadial);
        // No pane was taken over: the live pane is still following.
        assert!(app.views[app.active].timeline.following);
        shoot("-cfradial", &mut app, false);
        let path = shoot("-cfradial", &mut app, false);
        assert!(app.rhi_view.as_ref().is_some_and(|v| v.has_panel()));
        println!("{}", path.display());

        // Show on map: the active pane moves to the file's radar and draws the sweep's line.
        app.rhi_view.as_mut().unwrap().show_on_map = true;
        let (a, b) = crate::ui::rhi_window::map_line(app.rhi_view.as_ref().unwrap()).unwrap();
        let mid =
            crate::render::mercator::lonlat_to_world((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
        // With reduced motion the move lands at once; allow a few frames all the same.
        let t0 = wxdata::clock::Instant::now();
        shoot("-map", &mut app, false);
        loop {
            let cam = app.views[app.active].camera;
            if (cam.center.0 - mid.0).abs() < 1e-5 && (cam.center.1 - mid.1).abs() < 1e-5 {
                break;
            }
            assert!(
                t0.elapsed().as_secs() < 30,
                "the active pane never reached the sweep: at {:?} z{}, sweep middle {mid:?}",
                cam.center,
                cam.zoom
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
            shoot("-map", &mut app, false);
        }
        let path = shoot("-map", &mut app, false);
        assert!(app.rhi_view.as_ref().is_some_and(|v| !v.show_on_map));
        println!("{}", path.display());

        // The second file, from the import report.
        ov::request_rhi("example_sigmet_rhi.sigmet");
        shoot("-sigmet", &mut app, false);
        let path = shoot("-sigmet", &mut app, false);
        let v = app.rhi_view.as_ref().unwrap();
        assert_eq!(v.opened.record.format, wxdata::radar_file::Format::Sigmet);
        assert!(v.has_panel());
        println!("{}", path.display());
    }

    /// Open Radar Volume, first acceptance demo, through the whole app on a GPU: two real KTLX
    /// Level II volumes of the Moore case and one corrupt file are *dropped* on the window (out
    /// of time order) while the active pane of two is chosen and the other stays on live KTLX.
    /// The files play in observation order with the corrupt one reported; two scans are scrubbed;
    /// the strongest low-level gate is read in 2D and again through a cross-section across it;
    /// and an analysis export of the view carries the source stamp and the files' own record.
    /// Renders `target/ui-review/open-volume-*.png` and writes the export's
    /// `provenance.json` beside them.
    #[test]
    #[ignore = "GPU + HOOKECHO_MOORE_DIR + isolated app storage: run in its own process"]
    fn gpu_open_radar_volume_import_to_export() {
        let moore = std::path::PathBuf::from(
            std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR"),
        );
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let out = repo.join("target/ui-review");
        let storage = repo.join(format!("target/open-volume/{}", std::process::id()));
        std::fs::create_dir_all(&storage).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        crate::paths::set_base(storage.clone());
        let config = crate::paths::config_dir().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let settings = crate::settings::Settings {
            default_site: "KTLX".into(),
            setup_done: true,
            scan_chime: false,
            overlays_on: Some(Vec::new()),
            whats_new_seen: crate::ui::help_hub::newest_release()
                .map(crate::ui::whats_new::key)
                .unwrap_or_default(),
            ..Default::default()
        };
        std::fs::write(
            config.join("settings.json"),
            serde_json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        let corrupt = storage.join("KTLX20130520_201229_V06.cut");
        let mut bytes = std::fs::read(moore.join("KTLX20130520_201229_V06.gz")).unwrap();
        bytes.truncate(4096); // a real header, then the download stopped
        std::fs::write(&corrupt, bytes).unwrap();
        let drops = [
            moore.join("KTLX20130520_200356_V06.gz"),
            corrupt.clone(),
            moore.join("KTLX20130520_195941_V06.gz"),
        ];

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
        let mut cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        cc.wgpu_render_state = Some(state.clone());
        let mut app = HookEchoApp::new(&cc);
        let mut frame = eframe::Frame::_new_kittest();
        let size = (1500, 900);
        let mut drop_now = false;
        // Raw pointer events for the next capture's passes (a scripted drag), consumed by it.
        let pending: std::cell::RefCell<Vec<Vec<egui::Event>>> = Default::default();
        let mut shoot = |label: &str, app: &mut HookEchoApp, drop: bool| {
            let path = out.join(format!("open-volume{label}.png"));
            let mut first = drop;
            let mut queue = std::mem::take(&mut *pending.borrow_mut());
            let passes = queue.len().max(4);
            let input = |pass: usize| queue.get_mut(pass).map(std::mem::take).unwrap_or_default();
            crate::headless::ui::save_with_input(&state, &path, size, passes, input, |ui| {
                if std::mem::take(&mut first) {
                    ui.ctx().input_mut(|i| {
                        i.raw.dropped_files = drops
                            .iter()
                            .map(|p| egui::DroppedFile {
                                path: Some(p.clone()),
                                ..Default::default()
                            })
                            .collect()
                    });
                }
                eframe::App::ui(app, ui, &mut frame)
            })
            .unwrap();
            path
        };

        // Two panes; the second is where the files go, the first stays on live KTLX.
        app.set_pane_count(2);
        app.active = 1;
        shoot("-before", &mut app, std::mem::take(&mut drop_now));
        let live_before = (app.views[0].site.clone(), app.views[0].timeline.following);
        assert_eq!(live_before, (Some("KTLX".to_string()), true));

        shoot("-dropped", &mut app, true);
        // The import runs on the app's own worker; keep drawing until it lands on the pane.
        let t0 = wxdata::clock::Instant::now();
        while !(ov::job().is_some_and(|j| j.applied.load(Ordering::Acquire))
            && app.views[1].timeline.frames.len() == 2
            && app.views[1].volume.is_some())
        {
            assert!(t0.elapsed().as_secs() < 120, "import did not land");
            std::thread::sleep(std::time::Duration::from_millis(100));
            shoot("-loading", &mut app, false);
        }
        let outcomes = ov::job().unwrap().outcomes();
        assert!(
            outcomes.iter().any(|o| matches!(o,
                ov::Outcome::Failed { file, .. } if file == "KTLX20130520_201229_V06.cut")),
            "{outcomes:#?}"
        );
        let v = &app.views[1];
        assert_eq!(v.site.as_deref(), Some("KTLX-F"));
        assert!(!v.timeline.following, "a file timeline never follows live");
        let times: Vec<_> = v
            .timeline
            .frames
            .iter()
            .map(|f| f.date_time().unwrap())
            .collect();
        assert!(times[0] < times[1], "observation order: {times:?}");
        // The file's own volume header, not its name: the archive object is called 195941, the
        // volume it holds started at 19:59:44.
        assert_eq!(times[0].format("%H%M%S").to_string(), "195944");

        // Scrub: each scan in turn, its gate read in 2D.
        let ctx = egui::Context::default();
        let mut reads = Vec::new();
        for i in 0..2 {
            app.views[1].timeline.playhead = i;
            let want = app.views[1].timeline.frames[i].name().to_string();
            let t0 = wxdata::clock::Instant::now();
            while app.views[1].volume.as_ref().map(|v| v.name.as_str()) != Some(want.as_str()) {
                assert!(t0.elapsed().as_secs() < 60, "frame {i} never shown");
                shoot(&format!("-scan{i}"), &mut app, false);
            }
            app.views[1].moment = Moment::Reflectivity;
            app.views[1].tilt = 0;
            // The strongest gate 20–80 km out on the lowest tilt.
            let sweep = app.views[1]
                .volume
                .as_mut()
                .unwrap()
                .binned(Moment::Reflectivity, 0, false)
                .unwrap()
                .clone();
            let (mut best, mut at) = (0u8, (0usize, 0usize));
            for az in 0..sweep.az_bins {
                for g in 0..sweep.gate_count {
                    let km = sweep.first_gate_km + g as f32 * sweep.gate_interval_km;
                    let b = sweep.data[az * sweep.gate_count + g];
                    if (20.0..80.0).contains(&km) && b > best {
                        (best, at) = (b, (az, g));
                    }
                }
            }
            let az = (at.0 as f64 + 0.5) * 360.0 / sweep.az_bins as f64;
            // The middle of the gate: its leading edge can round into the one before it.
            let slant = (sweep.first_gate_km + (at.1 as f32 + 0.5) * sweep.gate_interval_km) as f64;
            let recorded =
                sweep.value_min + (best - 2) as f32 / 253.0 * (sweep.value_max - sweep.value_min);
            let ground = wxdata::xsection::ground_from_slant_km(slant, sweep.elevation_deg as f64);
            let radar = [sweep.radar_lon as f64, sweep.radar_lat as f64];
            let p = crate::geo::destination_point(radar, az, ground);
            let gate = app
                .inspect_gate(&ctx, 1, p[0], p[1], None)
                .expect("a gate under the strongest echo");
            let dbz = gate.inspection.sample.value.expect("a value, not missing");
            assert!(dbz > 50.0, "the Moore core reads {dbz} dBZ");
            assert_eq!(
                dbz, recorded,
                "the inspector reads the gate the radar recorded"
            );
            assert_eq!(gate.site.as_deref(), Some("KTLX-F"));

            // The same gate in a cross-section through it, along the beam.
            let a = crate::geo::destination_point(radar, az, ground - 15.0);
            let b = crate::geo::destination_point(radar, az, ground + 15.0);
            app.xsection_pts = vec![a, b];
            app.xsection_moment = Moment::Reflectivity;
            app.build_xsection(1, &ctx);
            let xs = app.xsection.as_ref().expect("a section");
            assert_eq!(
                app.xsection_source.as_ref().map(|s| s.volume.as_str()),
                Some(want.as_str())
            );
            let col = xs.cols / 2;
            let h = xs.beam_lines[0].height_km[col].expect("the lowest beam is on the panel");
            let row = (((xs.max_height_km - h) / xs.max_height_km) * xs.rows as f32) as usize;
            let in_section = (row.saturating_sub(1)..=(row + 1).min(xs.rows - 1))
                .filter_map(|r| xs.at(col, r))
                .fold(f32::MIN, f32::max);
            assert!(
                (in_section - dbz).abs() < 8.0,
                "2D {dbz} dBZ vs section {in_section} dBZ at ({:.4}, {:.4})",
                p[0],
                p[1]
            );
            reads.push((want, p, dbz, in_section));
        }
        assert!(reads[0].0 != reads[1].0);

        // Linked replay: the map, the section across the core and the 3D volume follow the
        // playhead together, by hand and while playing, and the live pane stays live.
        app.show_3d = true;
        assert!(app.volume3d_supported, "this adapter has 3D textures");
        let names: Vec<String> = app.views[1]
            .timeline
            .frames
            .iter()
            .map(|f| f.name().to_string())
            .collect();
        let linked = |app: &HookEchoApp| {
            [
                app.views[1].volume.as_ref().map(|v| v.name.clone()),
                app.xsection_source.as_ref().map(|s| s.volume.clone()),
                app.vol3d.frame.as_ref().map(|(l, _)| l.volume.clone()),
            ]
        };
        for i in [0usize, 1, 0] {
            app.views[1].timeline.playhead = i;
            let want = Some(names[i].clone());
            let t0 = wxdata::clock::Instant::now();
            while linked(&app).iter().any(|n| *n != want) {
                assert!(
                    t0.elapsed().as_secs() < 90,
                    "scrub to {i}: {:?}",
                    linked(&app)
                );
                shoot(&format!("-linked{i}"), &mut app, false);
            }
            assert!(app.xsection.is_some(), "the section stays open");
            assert!(!app.views[1].timeline.following);
        }
        // Playing at one frame per 10 s, which leaves the 3D build time to land on every frame.
        // At 4 fps on this CPU renderer the 3D trails the map by one frame under its own
        // label, and it catches up as soon as playback stops (checked below).
        app.views[1].timeline.speed = 0.1;
        app.views[1].timeline.playing = true;
        let mut seen = [false, false];
        let t0 = wxdata::clock::Instant::now();
        while !(seen[0] && seen[1]) {
            assert!(
                t0.elapsed().as_secs() < 120,
                "playback never lined up both frames"
            );
            shoot("-linked-play", &mut app, false);
            let now = linked(&app);
            if let Some(i) = names
                .iter()
                .position(|n| now.iter().all(|x| x.as_ref() == Some(n)))
            {
                seen[i] = true;
            }
        }
        app.views[1].timeline.speed = 4.0;
        for _ in 0..6 {
            shoot("-linked-fast", &mut app, false);
        }
        app.views[1].timeline.playing = false;
        let t0 = wxdata::clock::Instant::now();
        loop {
            let now = linked(&app);
            if now.iter().all(|n| n.is_some() && *n == now[0]) {
                break;
            }
            assert!(t0.elapsed().as_secs() < 90, "pause never lined up: {now:?}");
            shoot("-linked-paused", &mut app, false);
        }
        // The 3D view of a file volume is interactive: a real pointer drag across it orbits
        // the camera, and it still shows the file's scan.
        shoot("-3d-file", &mut app, false);
        let view = app.vol3d.view_rect.expect("the 3D view was laid out");
        let (az0, el0) = (app.vol3d.az, app.vol3d.el);
        let c = view.center();
        let press = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let (p1, p2) = (c + egui::vec2(60.0, 20.0), c + egui::vec2(120.0, 40.0));
        *pending.borrow_mut() = vec![
            vec![],
            vec![],
            vec![egui::Event::PointerMoved(c), press(c, true)],
            vec![egui::Event::PointerMoved(p1)],
            vec![egui::Event::PointerMoved(p2)],
            vec![press(p2, false)],
        ];
        shoot("-3d-orbit", &mut app, false);
        assert!(
            (app.vol3d.az - az0).abs() > 10.0 && (app.vol3d.el - el0).abs() > 5.0,
            "drag did not orbit: az {az0} → {}, el {el0} → {}",
            app.vol3d.az,
            app.vol3d.el
        );
        assert_eq!(
            app.vol3d.frame.as_ref().map(|(l, _)| l.volume.clone()),
            app.views[1].volume.as_ref().map(|v| v.name.clone()),
            "the orbited 3D still shows the pane's file scan"
        );
        // Turntable (a presentation effect): the camera keeps turning with no input.
        app.vol3d.turntable = true;
        let az1 = app.vol3d.az;
        shoot("-3d-turntable", &mut app, false);
        assert!(
            app.vol3d.az != az1,
            "turntable did not turn: {az1} → {}",
            app.vol3d.az
        );
        eprintln!(
            "turntable: az {az1:.2} → {:.2} over one capture",
            app.vol3d.az
        );
        app.vol3d.turntable = false;
        // Each capture is a fresh egui context whose windows fade in: give this one long
        // enough to settle, for a clear picture of the orbited view.
        *pending.borrow_mut() = vec![vec![]; 20];
        let orbited = shoot("-3d-orbited", &mut app, false);
        // Depth cue (a presentation effect): the same settled view, the far side darker.
        app.vol3d.depth_cue = true;
        *pending.borrow_mut() = vec![vec![]; 20];
        let cued = shoot("-3d-depth-cue", &mut app, false);
        app.vol3d.depth_cue = false;
        let light = |p: &std::path::Path| -> u64 {
            image::open(p)
                .unwrap()
                .to_rgba8()
                .pixels()
                .map(|px| u64::from(px[0]) + u64::from(px[1]) + u64::from(px[2]))
                .sum()
        };
        let (plain, darker) = (light(&orbited), light(&cued));
        assert!(
            darker < plain,
            "the depth cue did not darken anything: {plain} → {darker}"
        );
        eprintln!("depth cue: total light {plain} → {darker}");
        eprintln!(
            "3D orbit on {:?}: az {az0:.1} → {:.1}, el {el0:.1} → {:.1}",
            app.views[1].volume.as_ref().map(|v| v.name.clone()),
            app.vol3d.az,
            app.vol3d.el
        );
        assert!(
            !app.views[1].timeline.following,
            "replay never jumps to live"
        );
        assert_eq!(
            (app.views[0].site.clone(), app.views[0].timeline.following),
            live_before
        );
        app.show_3d = false;
        app.views[1].timeline.playhead = 1;
        let t0 = wxdata::clock::Instant::now();
        while app.views[1].volume.as_ref().map(|v| &v.name) != Some(&names[1]) {
            assert!(t0.elapsed().as_secs() < 60, "back to the second scan");
            shoot("-linked-done", &mut app, false);
        }

        // A source-stamped export of the view.
        let png = shoot("-export", &mut app, false);
        let stamp = pane_credit(&app.views[1]).expect("a stamp");
        assert!(
            stamp.starts_with("Source: KTLX20130520_200356_V06.gz"),
            "{stamp}"
        );
        assert!(stamp.contains("NEXRAD Level II"), "{stamp}");
        let img = image::open(&png).unwrap().to_rgba8();
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [img.width() as usize, img.height() as usize],
            img.as_raw(),
        );
        let (_, file, entries) = app.analysis_entries(&image, chrono::Utc::now());
        assert!(file.ends_with("-analysis.zip"));
        assert!(entries.iter().any(|(n, b)| n == "map.png" && !b.is_empty()));
        let prov = &entries
            .iter()
            .find(|(n, _)| n == "provenance.json")
            .unwrap()
            .1;
        let prov: serde_json::Value = serde_json::from_slice(prov).unwrap();
        let pane = &prov["panes"][1];
        assert_eq!(pane["site"], "KTLX-F");
        assert_eq!(
            pane["source_files"][0]["file"],
            "KTLX20130520_200356_V06.gz"
        );
        assert_eq!(pane["source_files"][0]["radar_as_written"], "KTLX");
        assert!(prov["panes"][0]["source_files"].is_null());
        std::fs::write(
            out.join("open-volume-provenance.json"),
            serde_json::to_vec_pretty(&prov).unwrap(),
        )
        .unwrap();
        // The page, with every file's outcome and the shown volume's source.
        open_page();
        shoot("-page", &mut app, false);
        assert_eq!(app.drawer.top(), Some(PAGE), "the page is on top");
        assert_eq!(
            app.dock.page_top.as_deref(),
            Some(PAGE),
            "in the workstation's window"
        );

        // The sibling pane never moved off live KTLX.
        assert_eq!(
            (app.views[0].site.clone(), app.views[0].timeline.following),
            live_before
        );
        for (name, p, d2, ds) in &reads {
            eprintln!(
                "{name}: gate ({:.4}, {:.4}) 2D {d2:.1} dBZ, section {ds:.1} dBZ",
                p[0], p[1]
            );
        }
    }

    /// Pane swap through the whole app on a GPU: a file pane (Moore, KTLX-F) beside a live pane
    /// is moved to the main place and back. Each pane keeps its own radar, volume and live state,
    /// and the picture moves with it: the half that showed the file shows it after the swap.
    #[test]
    #[ignore = "GPU + HOOKECHO_MOORE_DIR + isolated app storage: run in its own process"]
    fn gpu_pane_swap_moves_each_pane_with_its_content() {
        let moore = std::path::PathBuf::from(
            std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR"),
        );
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let out = repo.join("target/ui-review");
        let storage = repo.join(format!("target/pane-swap/{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        crate::paths::set_base(storage.clone());
        let config = crate::paths::config_dir().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let settings = crate::settings::Settings {
            default_site: "KTLX".into(),
            setup_done: true,
            // The harness restarts input time at every shot, so an animated camera flight would
            // never leave its start: jump instead, as with the app's own reduce-motion setting.
            reduce_motion: true,
            scan_chime: false,
            overlays_on: Some(Vec::new()),
            whats_new_seen: crate::ui::help_hub::newest_release()
                .map(crate::ui::whats_new::key)
                .unwrap_or_default(),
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
        let mut cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        cc.wgpu_render_state = Some(state.clone());
        let mut app = HookEchoApp::new(&cc);
        let mut frame = eframe::Frame::_new_kittest();
        let size = (1500u32, 900u32);
        let drop = std::cell::RefCell::new(moore.join("KTLX20130520_200356_V06.gz"));
        let mut shoot = |label: &str, app: &mut HookEchoApp, dropping: bool| {
            let path = out.join(format!("pane-swap{label}.png"));
            let mut first = dropping;
            // A figure frame is the captured one: the last of the four drawn.
            let mut frame_no = 0;
            let figure = label.ends_with("figure-frame");
            crate::headless::ui::save_with_state(&state, &path, size, 4, |ui| {
                frame_no += 1;
                if figure && frame_no == 4 {
                    super::figure::clean_next_frame();
                }
                if std::mem::take(&mut first) {
                    ui.ctx().input_mut(|i| {
                        i.raw.dropped_files = vec![egui::DroppedFile {
                            path: Some(drop.borrow().clone()),
                            ..Default::default()
                        }]
                    });
                }
                eframe::App::ui(app, ui, &mut frame)
            })
            .unwrap();
            path
        };
        app.set_pane_count(2);
        app.active = 1;
        shoot("-setup", &mut app, true);
        let t0 = wxdata::clock::Instant::now();
        while app.views[1].volume.is_none() || app.views[1].site.as_deref() != Some("KTLX-F") {
            assert!(t0.elapsed().as_secs() < 120, "import did not land");
            std::thread::sleep(std::time::Duration::from_millis(100));
            shoot("-loading", &mut app, false);
        }
        PAGE_OPEN.store(false, Ordering::Relaxed);
        let ctx = egui::Context::default();
        let volume = app.views[1].volume.as_ref().unwrap().name.clone();
        let before = shoot("-before", &mut app, false);
        let rects = |app: &HookEchoApp| {
            crate::app::placed_pane_rects(app.maps_rect, app.views.len(), app.pane_layout)
        };
        let (file_before, live_before) = (rects(&app)[1], rects(&app)[0]);

        app.apply_palette(PaletteAction::PaneToMain, &ctx);
        let after = shoot("-after", &mut app, false);
        let (file_after, live_after) = (rects(&app)[1], rects(&app)[0]);
        assert_eq!(
            (file_after, live_after),
            (live_before, file_before),
            "the places swapped"
        );
        // The panes themselves did not move: same radar, same volume, same live state.
        assert_eq!(app.views[1].site.as_deref(), Some("KTLX-F"));
        assert_eq!(
            app.views[1].volume.as_ref().map(|v| v.name.clone()),
            Some(volume.clone())
        );
        assert!(app.views[0].timeline.following && !app.views[1].timeline.following);
        assert_eq!(app.active, 1, "the moved pane stays the active one");

        // The picture moved with the pane: the file pane's pixels are where its rect now is.
        let ppp = size.0 as f32 / app.maps_rect.right().max(1.0);
        let mean = |path: &std::path::Path, r: egui::Rect| {
            let img = image::open(path).unwrap().to_rgba8();
            let (mut sum, mut n) = ([0f64; 3], 0f64);
            let (x0, y0) = ((r.left() * ppp) as u32, (r.top() * ppp) as u32);
            let (x1, y1) = ((r.right() * ppp) as u32, (r.bottom() * ppp) as u32);
            for y in (y0..y1.min(img.height())).step_by(3) {
                for x in (x0..x1.min(img.width())).step_by(3) {
                    let p = img.get_pixel(x, y);
                    for c in 0..3 {
                        sum[c] += p[c] as f64;
                    }
                    n += 1.0;
                }
            }
            sum.map(|v| v / n.max(1.0))
        };
        let dist = |a: [f64; 3], b: [f64; 3]| {
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        };
        let (fb, lb) = (mean(&before, file_before), mean(&before, live_before));
        let (fa, la) = (mean(&after, file_after), mean(&after, live_after));
        assert!(
            dist(fb, lb) > 2.0,
            "the two panes differ to begin with: {fb:?} {lb:?}"
        );
        assert!(
            dist(fa, fb) < dist(fa, lb),
            "file pane moved: {fa:?} vs {fb:?} / {lb:?}"
        );
        assert!(
            dist(la, lb) < dist(la, fb),
            "live pane moved: {la:?} vs {lb:?} / {fb:?}"
        );

        app.apply_palette(PaletteAction::SwapPaneNext, &ctx);
        shoot("-back", &mut app, false);
        assert_eq!(rects(&app)[1], file_before, "and back");
        // The frame a figure is captured from: no windows, toasts or outlines over the map.
        let back = shoot("-figure-frame", &mut app, false);

        // A publication figure of the active (file) pane from that render, through the app's
        // own figure path: cropped to the pane, sized for a column, source in the PNG.
        let img = image::open(&back).unwrap().to_rgba8();
        let shot = egui::ColorImage::from_rgba_unmultiplied(
            [img.width() as usize, img.height() as usize],
            img.as_raw(),
        );
        let fig_path = out.join("pane-swap-figure.png");
        app.save_figure(
            &shot,
            &fig_path,
            super::figure::FigurePreset::SingleColumn,
            ppp,
        );
        let bytes = std::fs::read(&fig_path).expect("figure written");
        let fig = image::load_from_memory(&bytes).unwrap();
        let pane_px = (file_before.width() * ppp).round() as u32;
        assert_eq!(
            fig.width(),
            pane_px.min(1050),
            "the pane, sized down never up"
        );
        let has = |k: &[u8]| bytes.windows(k.len()).any(|w| w == k);
        assert!(
            has(b"pHYs") && has(b"KTLX20130520_200356_V06.gz"),
            "size and source on record"
        );
        assert!(
            has(b"position_as_recorded"),
            "provenance of the files rides along"
        );

        // Radar swipe: the file pane (active) and the live pane in the file pane's place, file
        // left of the split and live right of it, one camera; the live pane's own place empty.
        app.apply_palette(PaletteAction::ToggleRadarSwipe, &ctx);
        let s = super::pane_swipe::current().expect("swiping");
        assert_eq!((s.a, s.b), (1, 0));
        shoot("-swipe", &mut app, false);
        // Measured on a clean frame: the pane's info card and toasts float over the left half.
        let swiped = shoot("-swipe-figure-frame", &mut app, false);
        assert!(super::spatial_groups::same_camera(
            app.views[0].camera,
            app.views[1].camera
        ));
        let shared = rects(&app)[1];
        let side = |r: egui::Rect, from: f32, to: f32| {
            egui::Rect::from_x_y_ranges(
                r.left() + r.width() * from..=r.left() + r.width() * to,
                r.top() + 40.0..=r.bottom() - 40.0,
            )
        };
        let (left, right) = (side(shared, 0.05, 0.45), side(shared, 0.55, 0.95));
        let (bl, br) = (mean(&back, left), mean(&back, right));
        let (sl, sr) = (mean(&swiped, left), mean(&swiped, right));
        let (ll, lr) = (
            mean(&after, side(live_after, 0.05, 0.45)),
            mean(&after, side(live_after, 0.55, 0.95)),
        );
        eprintln!("swipe: back {bl:?} {br:?} swiped {sl:?} {sr:?} live {ll:?} {lr:?}");
        assert!(
            dist(sl, bl) < 3.0,
            "the file stays left of the split: {sl:?} vs {bl:?}"
        );
        assert!(
            dist(sr, br) > dist(sr, lr),
            "right of the split is the live pane: {sr:?} file {br:?} live {lr:?}"
        );
        let vacated = mean(&swiped, side(live_before, 0.1, 0.9));
        assert!(
            dist(vacated, mean(&swiped, side(live_before, 0.3, 0.7))) < 2.0,
            "the live pane's own place is left empty: {vacated:?}"
        );
        // Dragging the split: more of the live pane shows.
        super::pane_swipe::set_fraction(0.2);
        let dragged = shoot("-swipe-dragged-figure-frame", &mut app, false);
        let mid = side(shared, 0.3, 0.45);
        assert!(
            dist(mean(&dragged, mid), mean(&swiped, mid)) > 1.0,
            "the split moved over the live pane"
        );
        app.apply_palette(PaletteAction::ToggleRadarSwipe, &ctx);
        assert_eq!(super::pane_swipe::current(), None, "and it ends");
        shoot("-swipe-ended", &mut app, false);
        assert_eq!(
            rects(&app)[0],
            live_before,
            "the live pane is back in its place"
        );

        // CAPPI as the file pane's product, at its own altitude and datum; the live pane keeps
        // its tilt. 2 km MSL is placed with the antenna height from the file's own record.
        let tilt = shoot("-cappi-before", &mut app, false);
        app.active = 1;
        app.apply_palette(PaletteAction::TogglePaneCappi, &ctx);
        app.views[1].cappi = Some(crate::view::PaneCappi {
            alt_km: 2.0,
            ..Default::default()
        });
        let cappi = shoot("-cappi-2km-msl", &mut app, false);
        let (h, from) = super::cappi_pane::antenna_height(&app.views[1]).expect("file height");
        assert_eq!(from, "from the file");
        let (arl, counts) = app.pane_cappi_built(1).expect("built");
        assert!(
            (arl - (2.0 - h / 1000.0)).abs() < 1e-6,
            "MSL placed by the antenna: {arl} {h}"
        );
        assert!(counts[0] > 0, "echo at 2 km in the Moore storm: {counts:?}");
        assert!(
            counts[2] > 0,
            "and gaps (under the lowest beam far out): {counts:?}"
        );
        assert!(app.views[0].cappi.is_none() && app.pane_cappi_built(0).is_none());
        let file_rect = rects(&app)[1];
        assert!(
            dist(mean(&cappi, file_rect), mean(&tilt, file_rect)) > 1.0,
            "the pane shows the slice, not the tilt"
        );
        // 10 km above the antenna: the cone of silence over the radar is a gap, not "no echo".
        app.views[1].cappi = Some(crate::view::PaneCappi {
            alt_km: 10.0,
            datum: wxdata::cappi::HeightDatum::AboveRadar,
            show_gaps: true,
        });
        shoot("-cappi-10km-arl", &mut app, false);
        let (arl10, counts10) = app.pane_cappi_built(1).unwrap();
        assert_eq!(arl10, 10.0);
        eprintln!("cappi counts [echo, no echo, gap]: 2 km MSL {counts:?}, 10 km ARL {counts10:?}");
        // Rebuilt for the new altitude, and still with gaps: the cone of silence over the radar
        // (far out, the lowest tilts reach 10 km, so the outer ring is covered up there).
        assert!(counts10 != counts && counts10[2] > 0, "{counts10:?}");
        app.apply_palette(PaletteAction::TogglePaneCappi, &ctx);
        assert!(app.views[1].cappi.is_none(), "back to tilts");

        // Per-tilt rain rate in the file pane: a stated relation, the reflectivity untouched and
        // read beside the rate, R(KDP) in heavy rain on request; the live pane keeps its tilt.
        app.views[1].tilt = 0;
        app.views[1].moment = Moment::Reflectivity;
        let tilt = shoot("-rain-before", &mut app, false);
        let refl = app.views[1]
            .volume
            .as_mut()
            .unwrap()
            .binned(Moment::Reflectivity, 0, false)
            .unwrap()
            .clone();
        app.apply_palette(PaletteAction::TogglePaneRain, &ctx);
        assert_eq!(app.views[1].rain, Some(wxdata::rainrate::Method::default()));
        let rain = shoot("-rain-zr", &mut app, false);
        let (counts, max) = app.pane_rain_built(1).expect("built");
        let cap = wxdata::rainrate::ZR::Convective.rate(wxdata::rainrate::HAIL_CAP_DBZ);
        assert!(
            counts[0] > 0 && counts[1] > 0,
            "R(Z) and capped gates: {counts:?}"
        );
        assert_eq!(counts[2], 0, "no R(KDP) until asked for");
        assert!((max - cap).abs() < 0.01, "held at the cap: {max} vs {cap}");
        assert!(
            dist(mean(&rain, file_rect), mean(&tilt, file_rect)) > 1.0,
            "the pane shows the rate, not the tilt"
        );
        assert!(app.views[0].rain.is_none() && app.pane_rain_built(0).is_none());
        // The strongest low-level gate, read at the pointer: its original dBZ, then the rate.
        let (mut best, mut at) = (0u8, (0usize, 0usize));
        for az in 0..refl.az_bins {
            for g in 0..refl.gate_count {
                let km = refl.first_gate_km + g as f32 * refl.gate_interval_km;
                let b = refl.data[az * refl.gate_count + g];
                if (20.0..80.0).contains(&km) && b > best {
                    (best, at) = (b, (az, g));
                }
            }
        }
        let az = (at.0 as f64 + 0.5) * 360.0 / refl.az_bins as f64;
        let slant = (refl.first_gate_km + (at.1 as f32 + 0.5) * refl.gate_interval_km) as f64;
        let ground = wxdata::xsection::ground_from_slant_km(slant, refl.elevation_deg as f64);
        let pt = crate::geo::destination_point(
            [refl.radar_lon as f64, refl.radar_lat as f64],
            az,
            ground,
        );
        let dbz = refl.value_min + (best - 2) as f32 / 253.0 * (refl.value_max - refl.value_min);
        let line = app.pane_rain_at(1, pt[1], pt[0]).unwrap();
        assert!(line.contains(&format!("{dbz:.1} dBZ")), "{line} / {dbz}");
        assert!(dbz >= 53.0 && line.contains("hail cap"), "{line}");
        // R(KDP) in heavy rain: the KDP derived from this tilt's ΦDP replaces the capped R(Z).
        app.views[1].rain = Some(wxdata::rainrate::Method {
            kdp: true,
            ..Default::default()
        });
        shoot("-rain-kdp", &mut app, false);
        let (counts_k, max_k) = app.pane_rain_built(1).unwrap();
        assert!(counts_k[2] > 0, "R(KDP) gates: {counts_k:?}");
        assert!(
            counts_k[1] < counts[1],
            "fewer capped gates: {counts_k:?} vs {counts:?}"
        );
        let line_k = app.pane_rain_at(1, pt[1], pt[0]).unwrap();
        eprintln!(
            "rain counts [R(Z), capped, R(KDP), dry, folded, beyond]: Z–R {counts:?} max {max:.1}, \
             with KDP {counts_k:?} max {max_k:.1}; {line} | {line_k}"
        );
        // The original reflectivity is exactly what it was.
        let after = app.views[1]
            .volume
            .as_mut()
            .unwrap()
            .binned(Moment::Reflectivity, 0, false)
            .unwrap()
            .data
            .clone();
        assert_eq!(after, refl.data, "the tilt is untouched");
        app.apply_palette(PaletteAction::TogglePaneRain, &ctx);
        assert!(app.views[1].rain.is_none(), "back to tilts");

        // Attenuation-corrected reflectivity from the tilt's own ΦDP: S band from Level II, the
        // coefficient stated, the original read beside it, the bytes untouched.
        app.apply_palette(PaletteAction::TogglePaneAttn, &ctx);
        let (band, from) = super::attn_pane::pane_band(&app.views[1]).expect("a band");
        assert_eq!(band, wxdata::attenuation::Band::S);
        assert!(from.contains("Level II"), "{from}");
        let attn = shoot("-attn-s", &mut app, false);
        let (rays, max_s, clipped) = app.pane_attn_built(1).expect("built");
        assert!(
            rays > 0 && max_s > 0.0,
            "corrected rays {rays}, max {max_s} dB"
        );
        assert!(max_s < 8.0, "S band losses stay small: {max_s} dB");
        assert!(
            dist(mean(&attn, file_rect), mean(&tilt, file_rect)) < 40.0,
            "the corrected field looks like the tilt, not something else"
        );
        let line_a = app.pane_attn_at(1, pt[1], pt[0]).unwrap();
        assert!(
            line_a.starts_with(&format!("At pointer: {dbz:.1} dBZ + ")),
            "{line_a}"
        );
        // The same phase at X band: seven times the correction.
        app.views[1].attn = Some(crate::view::PaneAttn {
            band_by_hand: Some(wxdata::attenuation::Band::X),
        });
        shoot("-attn-x", &mut app, false);
        let (_, max_x, _) = app.pane_attn_built(1).unwrap();
        assert!((max_x / max_s - 7.0).abs() < 0.01, "X {max_x} vs S {max_s}");
        assert_eq!(
            super::attn_pane::pane_band(&app.views[1]).unwrap().1,
            "set by hand"
        );
        // The live pane states its band from its network and carries no product.
        assert!(app.views[0].attn.is_none() && app.pane_attn_built(0).is_none());
        eprintln!("attenuation: {rays} rays, S max {max_s:.2} dB ({clipped} clipped), X max {max_x:.2} dB; {line_a}");
        let after = app.views[1]
            .volume
            .as_mut()
            .unwrap()
            .binned(Moment::Reflectivity, 0, false)
            .unwrap()
            .data
            .clone();
        assert_eq!(after, refl.data, "the tilt is untouched");
        app.apply_palette(PaletteAction::TogglePaneAttn, &ctx);
        assert!(app.views[1].attn.is_none(), "back to tilts");

        // Dual-PRF correction. Level II states no PRF pair: the pane says so and draws nothing.
        app.apply_palette(PaletteAction::TogglePaneDprf, &ctx);
        shoot("-dprf-level2", &mut app, false);
        assert!(super::dprf_pane::pane_prf(&app.views[1]).is_none());
        assert!(app.pane_dprf_built(1).is_none());
        app.apply_palette(PaletteAction::TogglePaneDprf, &ctx);
        // A real DWD dual-PRF sweep (Isen, 800/600 Hz, C band) dropped on the file pane.
        *drop.borrow_mut() = repo.join("crates/wxdata/tests/data/dwd-isn-vradh-dualprf.h5");
        shoot("-dprf-drop", &mut app, true);
        let t0 = wxdata::clock::Instant::now();
        while app.views[1].volume.as_ref().map(|v| v.name.as_str()) == Some(volume.as_str())
            || app.views[1].volume.is_none()
        {
            assert!(t0.elapsed().as_secs() < 120, "the DWD sweep did not land");
            std::thread::sleep(std::time::Duration::from_millis(100));
            shoot("-dprf-loading", &mut app, false);
        }
        let prf = super::dprf_pane::pane_prf(&app.views[1]).expect("a PRF pair");
        assert_eq!((prf.high_hz, prf.low_hz), (800.0, 600.0));
        // The pane moved to the new radar, half a world away.
        let c = app.views[1].camera.center;
        let (lon, lat) = crate::render::mercator::world_to_lonlat(c.0, c.1);
        assert!(
            (lon - 12.10).abs() < 0.05 && (lat - 48.17).abs() < 0.05,
            "{lon} {lat}"
        );
        app.views[1].tilt = 0;
        app.views[1].moment = Moment::Velocity;
        let vel = app.views[1]
            .volume
            .as_mut()
            .unwrap()
            .binned(Moment::Velocity, 0, false)
            .unwrap()
            .data
            .clone();
        let raw = shoot("-dprf-before", &mut app, false);
        app.apply_palette(PaletteAction::TogglePaneDprf, &ctx);
        let fixed = shoot("-dprf", &mut app, false);
        let (changed, before_o, after_o) = app.pane_dprf_built(1).expect("built");
        assert!(
            changed > 0 && after_o < before_o,
            "{changed} {before_o} → {after_o}"
        );
        let (_, _, line) = app.pane_dprf_first_change(1).unwrap();
        assert!(line.contains(" → ") && line.contains("Nyquist"), "{line}");
        assert!(
            dist(mean(&fixed, file_rect), mean(&raw, file_rect)) > 0.0,
            "the marked corrections show"
        );
        assert!(app.views[0].dprf.is_none() && app.pane_dprf_built(0).is_none());
        let after = app.views[1]
            .volume
            .as_mut()
            .unwrap()
            .binned(Moment::Velocity, 0, false)
            .unwrap()
            .data
            .clone();
        assert_eq!(after, vel, "the velocity tilt is untouched");
        eprintln!(
            "dual-PRF: site {:?}, {changed} gates changed, outliers {before_o} → {after_o}; {line}",
            app.views[1].site
        );
        app.apply_palette(PaletteAction::TogglePaneDprf, &ctx);
        assert!(app.views[1].dprf.is_none(), "back to tilts");
    }
}

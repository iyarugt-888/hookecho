//! Linked playback through the whole app on a real adapter: what each *painted pass* showed in
//! the map, the section and the 3D view, with its frame time and the process's memory. Every
//! pass is one `App::ui` in one egui context, rendered and waited for, as a window would.
//!
//! The rig reads real KTLX and KINX volumes of the 2013 Moore case from `HOOKECHO_MOORE_DIR` and
//! wants a dead proxy, so a scan that is not in the scan cache really is missing.
use super::*;

/// The same rig over scans that have to be loaded first.
#[path = "strict_archive_tests.rs"]
mod archive;

/// The same rig with the output window drawn beside it.
#[path = "program_output_tests.rs"]
mod program;

/// From asking for a scan to its paint, over a link of a known speed.
#[path = "playable_buffer_tests.rs"]
mod buffer;

/// How fast whole sets follow one another, and which stage they wait for.
#[path = "volume_throughput_tests.rs"]
mod throughput;

/// What stands beside an experimental tornado marker.
#[path = "marker_disclosure_tests.rs"]
mod marker_disclosure;

/// The same app as a phone draws it.
#[path = "phone_rig_tests.rs"]
mod phone;

const KTLX: [&str; 6] = [
    "KTLX20130520_195941_V06.gz",
    "KTLX20130520_200356_V06.gz",
    "KTLX20130520_200811_V06.gz",
    "KTLX20130520_201229_V06.gz",
    "KTLX20130520_201643_V06.gz",
    "KTLX20130520_202058_V06.gz",
];
const KINX: [&str; 6] = [
    "KINX20130520_200042_V06.gz",
    "KINX20130520_200459_V06.gz",
    "KINX20130520_200915_V06.gz",
    "KINX20130520_201333_V06.gz",
    "KINX20130520_201750_V06.gz",
    "KINX20130520_202124_V06.gz",
];
const SIZE: (u32, u32) = (1280, 800);

type Shown = Option<(String, u64)>;

/// One painted pass.
struct Pass {
    at: f64,
    /// `App::ui` alone, and the whole pass with tessellation and the adapter's own work.
    ui_ms: f64,
    total_ms: f64,
    playhead: usize,
    maps: Vec<Shown>,
    section: Shown,
    grid: Shown,
    /// Pane 0's own smooth volume, when its 3D map drew one.
    smooth: Shown,
    /// Every piece of text the pass painted.
    texts: Vec<String>,
}

fn gather(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<String>) {
    match shape {
        egui::Shape::Vec(v) => v.iter().for_each(|s| gather(s, clip, out)),
        egui::Shape::Text(t) if clip.intersects(t.galley.rect.translate(t.pos.to_vec2())) => {
            out.push(t.galley.text().to_string());
        }
        _ => {}
    }
}

/// `HH:MM:SS` out of a volume's name.
fn hms(name: &str) -> String {
    format!("{}:{}:{}", &name[13..15], &name[15..17], &name[17..19])
}

impl Pass {
    fn says(&self, what: &str) -> bool {
        self.texts.iter().any(|t| t.contains(what))
    }

    /// What in this pass was not on the lead map's scan and revision without the pass saying so,
    /// worked out here from the sources the views were painted from. `grid_open`: the 3D window
    /// is, so a blank one needs a word too.
    fn undisclosed(&self, grid_open: bool) -> Vec<String> {
        let mut out = Vec::new();
        let Some(map) = &self.maps[0] else {
            return out;
        };
        let both = |other: &str| format!("is {}Z, map is {}Z", hms(other), hms(&map.0));
        if let Some(s) = self.section.as_ref().filter(|s| *s != map) {
            if !self.says(&format!("Section {}", both(&s.0))) {
                out.push(format!("section {s:?} beside {map:?}"));
            }
        }
        match &self.grid {
            Some(g)
                if g != map
                    && !(self.says(&format!("3D volume {}", both(&g.0)))
                        && self.says(&format!("3D {}", both(&g.0)))) =>
            {
                out.push(format!("3D {g:?} beside {map:?}"));
            }
            None if grid_open
                && !self.says("3D volume is being prepared")
                && !self.says("the previous grid is hidden")
                && !self.says("No 3D volume for this scan")
                && !self.says(&format!("map is {}Z", hms(&map.0))) =>
            {
                out.push(format!("a blank 3D view beside {map:?}"));
            }
            _ => {}
        }
        // Each linked pane is under the time of the scan it really shows.
        if self.maps.len() > 1 {
            for m in self.maps.iter().flatten() {
                if !self.says(&format!(
                    "{}-{}-{} {}",
                    &m.0[4..8],
                    &m.0[8..10],
                    &m.0[10..12],
                    hms(&m.0)
                )) {
                    out.push(format!("a linked map of {m:?} without its time"));
                }
            }
        }
        out
    }

    /// The scans on screen in the lead pane, its section and the 3D view, blank ones left out.
    fn lead_scans(&self) -> Vec<&(String, u64)> {
        [&self.maps[0], &self.section, &self.grid, &self.smooth]
            .into_iter()
            .flatten()
            .collect()
    }

    fn mixed(&self) -> bool {
        self.lead_scans().windows(2).any(|w| w[0] != w[1])
    }
}

struct Rig {
    app: HookEchoApp,
    state: eframe::egui_wgpu::RenderState,
    frame: eframe::Frame,
    ctx: egui::Context,
    target: wgpu::Texture,
    t0: wxdata::clock::Instant,
    passes: Vec<Pass>,
    /// When the app asked for its next pass, from any thread, as a window's event loop hears it.
    wake: Arc<std::sync::Mutex<wxdata::clock::Instant>>,
    adapter: wgpu::AdapterInfo,
    /// What the last pass asked of windows other than the main one.
    commands: Vec<egui::ViewportCommand>,
}

fn out_dir() -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/linked-playback");
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// `VmRSS` or `VmHWM`, MiB.
fn mem_mib(field: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|l| l.starts_with(field))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        .unwrap()
        / 1024.0
}

fn quantile(values: &mut [f64], q: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    values[((values.len() - 1) as f64 * q).round() as usize]
}

impl Rig {
    /// Two panes when `linked`: KTLX (active) and KINX following its analysis time.
    fn new(linked: bool) -> Self {
        for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            assert_eq!(
                std::env::var(key).as_deref(),
                Ok("http://127.0.0.1:9"),
                "the rig must not reach the network"
            );
        }
        let mut rig = Self::bare(linked);
        let moore = std::path::PathBuf::from(
            std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR"),
        );
        let rt = tokio::runtime::Runtime::new().unwrap();
        for (site, names) in [("KTLX", &KTLX), ("KINX", &KINX)] {
            if site == "KINX" && !linked {
                continue;
            }
            for name in names {
                let bytes = std::fs::read(moore.join(name)).unwrap();
                let scan = rt
                    .block_on(wxdata::level2::scan_from_volume_bytes(name, bytes))
                    .unwrap();
                rig.app.scan_cache.put(name.to_string(), Arc::new(scan));
            }
        }
        rig.set_site(0, "KTLX", &KTLX);
        if linked {
            rig.set_site(1, "KINX", &KINX);
        }
        rig
    }

    /// The app on storage of its own, with nothing decoded and no radar listed.
    fn bare(linked: bool) -> Self {
        let storage = out_dir().join(format!("storage-{}", std::process::id()));
        crate::paths::set_base(storage.clone());
        let config = crate::paths::config_dir().unwrap();
        std::fs::create_dir_all(&config).unwrap();
        let settings = Settings {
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
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (device, queue, adapter) = crate::headless::init_gpu(&rt).unwrap();
        let info = adapter.get_info();
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let renderer = eframe::egui_wgpu::Renderer::new(
            &device,
            format,
            eframe::egui_wgpu::RendererOptions::PREDICTABLE,
        );
        let target = crate::headless::new_target(&device, format, SIZE.0.max(SIZE.1));
        let state = eframe::egui_wgpu::RenderState {
            available_adapters: vec![adapter.clone()],
            adapter,
            device,
            queue,
            target_format: format,
            renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
            surface_config: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
        };
        let mut cc = eframe::CreationContext::_new_kittest(egui::Context::default());
        cc.wgpu_render_state = Some(state.clone());
        let mut app = HookEchoApp::new(&cc);
        app.set_pane_count(if linked { 2 } else { 1 });
        app.active = 0;
        app.link_times = linked;
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::fonts::base());
        crate::theme::apply(&ctx, None);
        let wake = Arc::new(std::sync::Mutex::new(wxdata::clock::Instant::now()));
        let heard = Arc::clone(&wake);
        ctx.set_request_repaint_callback(move |info| {
            let at =
                wxdata::clock::Instant::now() + info.delay.min(std::time::Duration::from_secs(1));
            let mut wake = heard.lock().unwrap();
            *wake = at.min(*wake);
        });
        Self {
            app,
            state,
            frame: eframe::Frame::_new_kittest(),
            ctx,
            target,
            t0: wxdata::clock::Instant::now(),
            passes: Vec::new(),
            wake,
            adapter: info,
            commands: Vec::new(),
        }
    }

    /// Put pane `idx` on a listed archive day of `site`, at its first frame.
    fn set_site(&mut self, idx: usize, site: &str, names: &[&str]) {
        let v = &mut self.app.views[idx];
        v.site = Some(site.into());
        v.loaded_site = v.site.clone();
        v.volume = None;
        v.loading = false;
        crate::ui::site_dialog::center_on_site(&mut v.camera, site);
        let date = NaiveDate::from_ymd_opt(2013, 5, 20).unwrap();
        let tl = &mut v.timeline;
        tl.date = date;
        tl.frames = names
            .iter()
            .map(|n| Identifier::new((*n).to_string()))
            .collect();
        tl.frames_key = Some((site.into(), date));
        tl.listing = false;
        tl.seek_target = None;
        tl.following = false;
        tl.playing = false;
        tl.playhead = 0;
        tl.replay = None;
    }

    /// A section across the Moore core and the 3D window, from pane 0.
    fn open_views(&mut self) {
        self.app.show_3d = true;
        assert!(self.app.volume3d_supported, "this adapter has 3D textures");
        self.app.xsection_pts = vec![[-97.75, 35.30], [-97.25, 35.36]];
        self.app.xsection_moment = Moment::Reflectivity;
        self.until("the first scan in every view", 90, |r| {
            r.app.views[0].volume.is_some()
        });
        let ctx = self.ctx.clone();
        self.app.build_xsection(0, &ctx);
        self.until("the first set", 90, |r| r.lead_settled(KTLX[0]));
    }

    fn lead_settled(&self, name: &str) -> bool {
        self.passes.last().is_some_and(|p| {
            p.lead_scans().len() == 3 && p.lead_scans().iter().all(|s| s.0 == name)
        })
    }

    /// Wait for the repaint the app asked for (at most a tenth of a second), then paint.
    fn paced_pass(&mut self) {
        let cap = wxdata::clock::Instant::now() + std::time::Duration::from_millis(100);
        while wxdata::clock::Instant::now() < cap.min(*self.wake.lock().unwrap()) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.pass();
    }

    fn pass(&mut self) -> &Pass {
        use eframe::egui_wgpu::ScreenDescriptor;
        *self.wake.lock().unwrap() =
            wxdata::clock::Instant::now() + std::time::Duration::from_secs(1);
        self.app.vol3d.painted = None;
        let t = wxdata::clock::Instant::now();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(SIZE.0 as f32, SIZE.1 as f32),
            )),
            time: Some(self.t0.elapsed().as_secs_f64()),
            ..Default::default()
        };
        let (app, frame) = (&mut self.app, &mut self.frame);
        let output = self.ctx.run_ui(input, |ui| eframe::App::ui(app, ui, frame));
        let others = output.viewport_output.iter();
        self.commands = others
            .filter(|(id, _)| **id != egui::ViewportId::ROOT)
            .flat_map(|(_, v)| v.commands.clone())
            .collect();
        let ui_ms = t.elapsed().as_secs_f64() * 1e3;
        crate::stage_clock::note("pass: app", ui_ms);
        let (device, queue) = (&self.state.device, &self.state.queue);
        let mut renderer = self.state.renderer.write();
        for (id, delta) in &output.textures_delta.set {
            renderer.update_texture(device, queue, *id, delta);
        }
        let mut texts = Vec::new();
        for s in &output.shapes {
            gather(&s.shape, s.clip_rect, &mut texts);
        }
        let jobs = self.ctx.tessellate(output.shapes, 1.0);
        let size = SIZE.0.max(SIZE.1);
        let screen = ScreenDescriptor {
            size_in_pixels: [size, size],
            pixels_per_point: 1.0,
        };
        let encoded = wxdata::clock::Instant::now();
        let view = self.target.create_view(&Default::default());
        let mut encoder = device.create_command_encoder(&Default::default());
        let callbacks = renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("linked playback"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        queue.submit(
            callbacks
                .into_iter()
                .chain(std::iter::once(encoder.finish())),
        );
        for id in &output.textures_delta.free {
            renderer.free_texture(id);
        }
        drop(renderer);
        let ms = |t: wxdata::clock::Instant| t.elapsed().as_secs_f64() * 1e3;
        crate::stage_clock::note("pass: upload and encode", ms(encoded));
        let drawn = wxdata::clock::Instant::now();
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        crate::stage_clock::note("pass: draw", ms(drawn));
        let app = &self.app;
        self.passes.push(Pass {
            at: self.t0.elapsed().as_secs_f64(),
            ui_ms,
            total_ms: t.elapsed().as_secs_f64() * 1e3,
            playhead: app.views[0].timeline.playhead,
            maps: app
                .views
                .iter()
                .map(|v| v.volume.as_ref().map(|v| (v.name.clone(), v.revision())))
                .collect(),
            section: app
                .xsection
                .as_ref()
                .and(app.xsection_source.as_ref())
                .map(|s| (s.volume.clone(), s.revision)),
            grid: app.vol3d.painted.clone(),
            smooth: app
                .current_smooth_key(0)
                .filter(|k| app.smooth_vol_key[0].as_ref() == Some(k))
                .filter(|_| app.smooth_vol_dims[0].is_some())
                .map(|k| (k.source.name, k.source.revision)),
            texts,
        });
        self.passes.last().unwrap()
    }

    /// Paint passes until `done`, at most `secs`: the bound every wait in these tests has.
    fn until(&mut self, what: &str, secs: u64, mut done: impl FnMut(&Self) -> bool) {
        let t = wxdata::clock::Instant::now();
        loop {
            self.paced_pass();
            if done(self) {
                return;
            }
            let last = self.passes.last().unwrap();
            assert!(
                t.elapsed().as_secs() < secs,
                "{what}: not within {secs} s; playhead {}, maps {:?}, section {:?}, 3D {:?}",
                last.playhead,
                last.maps,
                last.section,
                last.grid,
            );
        }
    }

    fn play(&mut self, fps: f32) {
        let n = self.app.views[0].timeline.frames.len();
        let tl = &mut self.app.views[0].timeline;
        // A replay window wraps in place, so the archive never turns into a live loop.
        tl.replay = Some((0, n - 1));
        tl.speed = fps;
        tl.playing = true;
    }

    /// Play for `secs` and report what was painted.
    fn measure(&mut self, label: &str, secs: f64) -> serde_json::Value {
        let _ = std::fs::write("/proc/self/clear_refs", "5"); // restart VmHWM here
        let rss_before = mem_mib("VmRSS");
        let from = self.passes.len();
        let t = wxdata::clock::Instant::now();
        while t.elapsed().as_secs_f64() < secs {
            self.paced_pass();
        }
        let took = t.elapsed().as_secs_f64();
        let run = &self.passes[from..];
        let mut total: Vec<f64> = run.iter().map(|p| p.total_ms).collect();
        let mut ui: Vec<f64> = run.iter().map(|p| p.ui_ms).collect();
        let changes = |f: &dyn Fn(&Pass) -> Shown| {
            run.windows(2)
                .filter(|w| f(&w[1]).is_some() && f(&w[0]) != f(&w[1]))
                .count()
        };
        serde_json::json!({
            "label": label,
            "seconds": took,
            "passes": run.len(),
            "passes_undisclosed": run
                .iter()
                .filter(|p| !p.undisclosed(self.app.show_3d).is_empty())
                .count(),
            "passes_mixed_scans": run.iter().filter(|p| p.mixed()).count(),
            "passes_3d_blank": run.iter().filter(|p| p.grid.is_none()).count(),
            "passes_section_behind_map": run
                .iter()
                .filter(|p| p.section.is_some() && p.section != p.maps[0])
                .count(),
            "map_scan_changes": changes(&|p| p.maps[0].clone()),
            "grid_scans_painted": changes(&|p| p.grid.clone()),
            "pass_ms": {
                "median": quantile(&mut total, 0.5),
                "p95": quantile(&mut total, 0.95),
                "max": quantile(&mut total, 1.0),
            },
            "ui_ms": {
                "median": quantile(&mut ui, 0.5),
                "p95": quantile(&mut ui, 0.95),
                "max": quantile(&mut ui, 1.0),
            },
            "rss_mib": { "before": rss_before, "after": mem_mib("VmRSS"), "peak": mem_mib("VmHWM") },
        })
    }

    fn report(&self, name: &str, runs: Vec<serde_json::Value>) {
        let cpu = std::fs::read_to_string("/proc/cpuinfo").unwrap();
        let model = cpu
            .lines()
            .find(|l| l.starts_with("model name"))
            .and_then(|l| l.split(": ").nth(1))
            .unwrap_or("unknown")
            .to_string();
        let doc = serde_json::json!({
            "cpu": model,
            "threads": std::thread::available_parallelism().map_or(0, |n| n.get()),
            "adapter": self.adapter.name,
            "driver": self.adapter.driver_info,
            "adapter_type": format!("{:?}", self.adapter.device_type),
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
            "window": [SIZE.0, SIZE.1],
            "runs": runs,
        });
        let text = serde_json::to_string_pretty(&doc).unwrap();
        println!("{text}");
        std::fs::write(out_dir().join(format!("{name}.json")), text).unwrap();
    }

    /// The last pass as it was drawn, in `target/linked-playback/{name}.png`.
    fn picture(&self, name: &str) {
        let side = SIZE.0.max(SIZE.1);
        let (device, queue) = (&self.state.device, &self.state.queue);
        let rgba = crate::headless::read_target(device, queue, &self.target, side);
        let whole = image::RgbaImage::from_raw(side, side, rgba).unwrap();
        let shown = image::imageops::crop_imm(&whole, 0, 0, SIZE.0, SIZE.1).to_image();
        shown.save(out_dir().join(format!("{name}.png"))).unwrap();
    }

    /// One line per change of what is on screen.
    fn trace(&self, from: usize) -> String {
        let short = |s: &Shown| {
            s.as_ref()
                .map_or("blank ".to_string(), |(n, _)| n[13..19].to_string())
        };
        let mut out = String::new();
        let mut last = String::new();
        let mut n = 0;
        for p in &self.passes[from..] {
            let line = format!(
                "playhead {} maps {} section {} 3D {}",
                p.playhead,
                p.maps.iter().map(short).collect::<Vec<_>>().join("+"),
                short(&p.section),
                short(&p.grid),
            );
            if line != last {
                if n > 1 {
                    out.push_str(&format!("          … {n} passes\n"));
                }
                out.push_str(&format!("{:8.2} s {line}\n", p.at));
                last = line;
                n = 0;
            }
            n += 1;
        }
        out
    }
}

/// The documented lag, in fluid mode: at 4 fps on a software renderer the 3D grid is not ready
/// for the scan the map has moved to. The section goes with the map.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_fluid_playback_lags_as_documented() {
    let mut rig = Rig::new(false);
    rig.open_views();
    rig.app.vol3d.strict = false;
    let from = rig.passes.len();
    rig.play(4.0);
    let run = rig.measure("fluid 4 fps", 15.0);
    println!("{}", rig.trace(from));
    let n = |k: &str| run[k].as_u64().unwrap();
    assert_eq!(n("passes_section_behind_map"), 0, "{run}");
    assert!(n("passes_3d_blank") > 0, "{run}");
    assert_all_disclosed(&rig, from);
    rig.report("fluid-lag", vec![run]);
}

/// No pass of `rig` since `from` showed two scans, or a blank 3D view, without saying so.
fn assert_all_disclosed(rig: &Rig, from: usize) {
    for p in &rig.passes[from..] {
        let missed = p.undisclosed(rig.app.show_3d);
        assert!(
            missed.is_empty(),
            "at {:.2} s: {missed:?}\nsaid {:?}\n{}",
            p.at,
            p.texts,
            rig.trace(from)
        );
    }
}

/// Two linked radars with a section and the 3D view, first as the app starts (synchronized),
/// then fluid: played, scrubbed backward, seeks given up for others, onto a scan that is missing
/// and back to live. Whatever a pass paints from another scan than the map's, it says.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_linked_views_never_differ_without_saying_so() {
    let mut rig = Rig::new(true);
    assert!(rig.app.vol3d.strict, "linked analysis starts synchronized");
    rig.open_views();
    rig.until("the linked pane", 60, |r| r.app.views[1].volume.is_some());
    let mut runs = Vec::new();
    for strict in [true, false] {
        rig.app.vol3d.strict = strict;
        let name = if strict { "synchronized" } else { "fluid" };
        let from = rig.passes.len();
        rig.play(4.0);
        runs.push(rig.measure(&format!("{name}, played"), 10.0));
        rig.app.views[0].timeline.playing = false;

        // Backward, slower than the builds and then a step a pass.
        for (wait, i) in [(3, 5), (3, 4), (3, 3), (0, 2), (0, 1), (0, 0)] {
            rig.app.views[0].timeline.playhead = i;
            for _ in 0..=wait {
                rig.pass();
                let p = rig.passes.last().unwrap();
                if p.grid.is_some() && p.grid != p.maps[0] {
                    rig.picture(&format!("{name}-3d-behind"));
                }
            }
        }
        // Seeks given up for another before their builds are done.
        for i in 0..12 {
            rig.app.views[0].timeline.playhead = (i * 5 + 3) % 6;
            rig.pass();
        }
        rig.picture(&format!("{name}-sought"));
        rig.app.views[0].timeline.playhead = 1;
        rig.until("the scan sought last", 60, |r| r.lead_settled(KTLX[1]));

        // Onto a scan that cannot be had: what is up stays, and the map says it is not that one.
        let gap = rig.app.scan_cache.pop(KTLX[2]).unwrap();
        rig.app.views[0].forget_recent();
        rig.app.views[0].timeline.playhead = 2;
        for _ in 0..12 {
            rig.paced_pass();
        }
        let p = rig.passes.last().unwrap();
        assert_eq!(p.maps[0].as_ref().unwrap().0, KTLX[1]);
        assert!(
            p.says(&format!("{}Z", hms(KTLX[2]))) && p.says("\u{26a0}"),
            "{:?}",
            p.texts
        );
        rig.picture(&format!("{name}-missing"));
        rig.app.scan_cache.put(KTLX[2].to_string(), gap);
        rig.until("the scan that turned up", 60, |r| r.lead_settled(KTLX[2]));

        if strict {
            assert_never_mixed(&rig, from);
        }
        assert_all_disclosed(&rig, from);
        let log: Vec<_> = rig.passes[from..]
            .iter()
            .map(|p| {
                serde_json::json!({
                    "s": p.at, "playhead": p.playhead, "maps": p.maps, "section": p.section,
                    "volume": p.grid,
                    "said": p.texts.iter().find(|t| t.starts_with('\u{26a0}')),
                })
            })
            .collect();
        let differed = rig.passes[from..].iter().filter(|p| p.mixed()).count();
        println!(
            "{name}: {} passes, {differed} on two scans, all said",
            log.len()
        );
        std::fs::write(
            out_dir().join(format!("sources-{name}.json")),
            serde_json::to_string_pretty(&log).unwrap(),
        )
        .unwrap();
    }
    // Live again: nothing of the archive set is still being prepared or held.
    let from = rig.passes.len();
    for v in &mut rig.app.views {
        v.last_poll = Some(Instant::now());
    }
    rig.app.vol3d.strict = true;
    rig.app.views[0].timeline.playhead = 5;
    rig.pass();
    rig.app.views[0].timeline.go_head();
    for _ in 0..6 {
        rig.pass();
    }
    assert!(rig.app.strict.is_idle());
    assert_never_mixed(&rig, from);
    assert_all_disclosed(&rig, from);
    rig.report("disclosed", runs);
}

/// Every pass of `rig` since `from` showed one scan and revision in the lead pane's views.
fn assert_never_mixed(rig: &Rig, from: usize) {
    if let Some(p) = rig.passes[from..].iter().find(|p| p.mixed()) {
        panic!(
            "mixed at {:.2} s: map {:?}, section {:?}, 3D {:?}, smooth {:?}\n{}",
            p.at,
            p.maps[0],
            p.section,
            p.grid,
            p.smooth,
            rig.trace(from)
        );
    }
}

/// The same loop in strict mode: the map, the section and the 3D view change in the same pass,
/// the 3D view is never blank, and playback still moves.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_strict_playback_moves_every_view_together() {
    let mut rig = Rig::new(false);
    rig.open_views();
    rig.app.vol3d.strict = true;
    let from = rig.passes.len();
    rig.play(4.0);
    let run = rig.measure("strict 4 fps", 15.0);
    println!("{}", rig.trace(from));
    assert_never_mixed(&rig, from);
    let n = |k: &str| run[k].as_u64().unwrap();
    assert_eq!(n("passes_3d_blank"), 0, "{run}");
    assert!(n("map_scan_changes") >= 3, "{run}");
    assert_eq!(n("map_scan_changes"), n("grid_scans_painted"), "{run}");
    // Each view still carries its own scan's time, read from that scan.
    let v = rig.app.views[0].volume.as_ref().unwrap();
    let src = rig.app.xsection_source.as_ref().unwrap();
    assert_eq!((&src.volume, src.revision), (&v.name, v.revision()));
    assert!(src.span.is_some());
    rig.report("strict", vec![run]);
}

/// Two radars on one analysis time: both maps, the section and the 3D view move as one set, and
/// each radar shows its own nearest scan to the lead's.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_strict_linked_radars_move_together() {
    let mut rig = Rig::new(true);
    rig.open_views();
    rig.until("the linked pane", 60, |r| r.app.views[1].volume.is_some());
    let mut runs = Vec::new();
    for strict in [false, true] {
        rig.app.vol3d.strict = strict;
        let from = rig.passes.len();
        rig.play(4.0);
        let label = if strict {
            "strict linked"
        } else {
            "fluid linked"
        };
        let run = rig.measure(label, 15.0);
        println!("{label}\n{}", rig.trace(from));
        runs.push(run.clone());
        rig.app.views[0].timeline.playing = false;
        if !strict {
            rig.until("a settled pause", 60, |r| {
                let p = r.passes.last().unwrap();
                p.lead_scans().len() == 3 && !p.mixed() && p.maps[1].is_some()
            });
            continue;
        }
        assert_never_mixed(&rig, from);
        let nearest = |lead: &str| {
            let at = |n: &str| Identifier::new(n.to_string()).date_time().unwrap();
            KINX.iter()
                .min_by_key(|n| (at(n) - at(lead)).num_seconds().abs())
                .unwrap()
                .to_string()
        };
        for p in &rig.passes[from..] {
            let (Some(a), Some(b)) = (&p.maps[0], &p.maps[1]) else {
                panic!("a linked map went blank at {:.2} s", p.at);
            };
            assert_eq!(b.0, nearest(&a.0), "beside {a:?} at {:.2} s", p.at);
        }
        assert!(run["map_scan_changes"].as_u64().unwrap() >= 3, "{run}");
    }
    rig.report("linked-radars", runs);
}

/// Everything that can go wrong with a set: scrubbing faster than builds finish, a scan that
/// cannot be had, a build that dies, a new product and a new radar. Each wait is bounded by
/// `until`, and no pass on the way shows two scans at once.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_strict_playback_survives_scrubs_gaps_and_changes() {
    let mut rig = Rig::new(false);
    rig.open_views();
    rig.app.vol3d.strict = true;
    let from = rig.passes.len();

    // Rapid scrubbing: a new frame every pass, faster than any build. It lands on the last one.
    for i in 0..30 {
        rig.app.views[0].timeline.playhead = (i * 5 + 1) % 6;
        rig.pass();
    }
    rig.app.views[0].timeline.playhead = 4;
    rig.until("the last scrubbed scan", 30, |r| r.lead_settled(KTLX[4]));
    assert_never_mixed(&rig, from);

    // A build that dies: the set still moves, and the 3D view says why it is empty.
    rig.app.views[0].timeline.playhead = 1;
    rig.until("a build to cancel", 10, |r| r.app.strict_cancel_ready());
    rig.app.cancel_strict_worker();
    rig.until("the scan whose build died", 20, |r| {
        r.app.views[0].volume.as_ref().unwrap().name == KTLX[1]
    });
    assert!(rig.passes.last().unwrap().grid.is_none());
    assert!(rig.app.vol3d.error.is_some());
    rig.app.views[0].timeline.playhead = 2;
    rig.until("the scan after it", 30, |r| r.lead_settled(KTLX[2]));
    assert_never_mixed(&rig, from);

    // A scan that cannot be had. Paused on it, the last set stays up and says so.
    let gap = rig.app.scan_cache.pop(KTLX[3]).unwrap();
    let hidden: Vec<_> = rig.app.views[0].held_scan(KTLX[3]).into_iter().collect();
    assert!(hidden.is_empty(), "the pane still holds the missing scan");
    rig.app.views[0].timeline.playhead = 3;
    rig.until("word of the missing scan", 30, |r| {
        r.app
            .vol3d
            .strict_status
            .as_deref()
            .is_some_and(|s| s.contains("passed over") && s.contains("20:08:11Z"))
    });
    assert!(rig.lead_settled(KTLX[2]));
    // Playing, it is passed over.
    rig.play(4.0);
    rig.until("the scan past the gap", 60, |r| r.lead_settled(KTLX[4]));
    rig.app.views[0].timeline.playing = false;
    // It turns up: the playhead goes back to it.
    rig.app.scan_cache.put(KTLX[3].to_string(), gap);
    rig.app.views[0].timeline.playhead = 3;
    rig.until("the scan that turned up", 30, |r| r.lead_settled(KTLX[3]));
    assert_never_mixed(&rig, from);

    // Another product, on the map and along the section, while a set is being prepared.
    rig.app.views[0].timeline.playhead = 5;
    rig.pass();
    rig.app.views[0].moment = Moment::Velocity;
    rig.app.xsection_moment = Moment::Velocity;
    rig.until("the new product", 30, |r| r.lead_settled(KTLX[5]));
    assert_eq!(rig.app.views[0].moment, Moment::Velocity);
    assert_eq!(
        rig.app.xsection_source.as_ref().unwrap().moment,
        Moment::Velocity
    );
    assert_never_mixed(&rig, from);

    // Another radar, again with a set being prepared. Its list arrives as the app gets it.
    let changed = rig.passes.len();
    rig.app.views[0].timeline.playhead = 0;
    rig.pass();
    rig.app.views[0].site = Some("KINX".into());
    rig.pass();
    let bytes = std::fs::read(
        std::path::Path::new(&std::env::var("HOOKECHO_MOORE_DIR").unwrap()).join(KINX[1]),
    )
    .unwrap();
    let scan = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(wxdata::level2::scan_from_volume_bytes(KINX[1], bytes))
        .unwrap();
    rig.app.scan_cache.put(KINX[1].to_string(), Arc::new(scan));
    rig.app
        .msg_tx
        .send(DataMsg::Frames {
            view: 0,
            site: "KINX".into(),
            date: NaiveDate::from_ymd_opt(2013, 5, 20).unwrap(),
            frames: vec![Identifier::new(KINX[1].to_string())],
        })
        .unwrap();
    rig.until("the new radar", 60, |r| r.lead_settled(KINX[1]));
    assert_never_mixed(&rig, from);
    for p in &rig.passes[changed..] {
        if let Some(section) = p.section.as_ref().filter(|_| p.maps[0].is_none()) {
            panic!("a section of {section:?} beside an empty map");
        }
    }

    // Fluid again: it owns the views at once.
    rig.app.vol3d.strict = false;
    rig.until("fluid mode", 10, |r| {
        r.app.vol3d.strict_status.is_none() && r.lead_settled(KINX[1])
    });
    println!("{}", rig.trace(from));
}

/// The 3D map's own smooth volume belongs to the set too.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_strict_playback_holds_for_the_smooth_map_volume() {
    let mut rig = Rig::new(false);
    rig.open_views();
    rig.app.vol3d.strict = true;
    rig.app.views[0].map_3d.enabled = true;
    rig.app.views[0].map_3d.representation = Map3dRepresentation::SmoothVolume;
    rig.until("the first smooth volume", 60, |r| {
        r.passes.last().unwrap().smooth.is_some()
    });
    rig.play(4.0);
    // Playing asks for loop quality, a new volume of the same scan; count from when it is up.
    rig.until("the loop's first smooth volume", 60, |r| {
        r.passes.last().unwrap().smooth.is_some()
    });
    let from = rig.passes.len();
    let run = rig.measure("strict with smooth map volume", 20.0);
    println!("{}", rig.trace(from));
    assert_never_mixed(&rig, from);
    assert!(run["map_scan_changes"].as_u64().unwrap() >= 2, "{run}");
    let blank = rig.passes[from..]
        .iter()
        .filter(|p| p.smooth.is_none())
        .count();
    assert_eq!(blank, 0, "the smooth volume went blank in {blank} passes");
    rig.report("strict-smooth", vec![run]);
}

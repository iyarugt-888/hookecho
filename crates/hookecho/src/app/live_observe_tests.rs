//! Records real live revisions through the app's own loop, one JSON line per revision, so runs
//! on several sites and machines can be pooled by `scripts/certification/live_latency.py`.

use super::super::*;
use super::live_failover_tests::pump;
use crate::radar_provider_manager::PRIMARY_LABEL;
use crate::render::RenderResources;
use std::io::Write;

fn setting(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |v| {
        v.parse()
            .unwrap_or_else(|_| panic!("{name} must be a whole number"))
    })
}

/// Follows `HOOKECHO_OBSERVE_SITE` (KTLX) on the real feed until `HOOKECHO_OBSERVE_COUNT` (1000)
/// revisions are recorded or `HOOKECHO_OBSERVE_MINUTES` (480) pass. A short run still writes what
/// it saw; the pooled report states the count. No relay is configured and nothing is injected.
#[test]
#[ignore = "GPU + real network, long: run one process per site"]
fn observe_live_revisions() {
    use crate::volume::Level2LiveProvider;
    assert_eq!(
        std::env::var("HOOKECHO_LIVE_UPSTREAM").as_deref(),
        Ok("1"),
        "set HOOKECHO_LIVE_UPSTREAM=1 to run against the real feeds"
    );
    let site = std::env::var("HOOKECHO_OBSERVE_SITE").unwrap_or_else(|_| "KTLX".into());
    let wanted = setting("HOOKECHO_OBSERVE_COUNT", 1000) as usize;
    let minutes = setting("HOOKECHO_OBSERVE_MINUTES", 480);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/parity-review/live-latency");
    let run = format!("{site}-{}", Utc::now().format("%Y%m%dT%H%M%SZ"));
    let storage = dir.join(format!("storage-{run}"));
    std::fs::create_dir_all(&storage).unwrap();
    crate::paths::set_base(storage.canonicalize().unwrap());
    let config = crate::paths::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let settings = Settings {
        default_site: site.clone(),
        setup_done: true,
        scan_chime: false,
        overlays_on: Some(Vec::new()),
        ..Settings::default()
    };
    std::fs::write(
        config.join("settings.json"),
        serde_json::to_vec(&settings).unwrap(),
    )
    .unwrap();

    let rt = tokio::runtime::Runtime::new().unwrap();
    let crate::volume::LatestVolume::New { name, time, scan } = rt
        .block_on(crate::volume::UnidataLevel2Provider.latest_complete_volume(&site, None))
        .unwrap()
    else {
        unreachable!("first call")
    };
    let (device, queue, adapter) = crate::headless::init_gpu(&rt).unwrap();
    let gpu = adapter.get_info();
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
        renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
        surface_config: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
    };
    let mut cc = eframe::CreationContext::_new_kittest(egui::Context::default());
    cc.wgpu_render_state = Some(state.clone());
    let mut app = HookEchoApp::new(&cc);
    let sweep = wxdata::level2::bin_scan(&scan, Moment::Reflectivity, 0).unwrap();
    let camera = crate::render::mercator::Camera::at_lonlat(
        f64::from(sweep.radar_lon),
        f64::from(sweep.radar_lat),
        6.5,
    );
    app.views = vec![MapView::new(Some(site.clone()), camera)];
    app.views[0].live_scan.reset(Some(site.clone()));
    app.views[0].timeline.date = time.date_naive();
    app.views[0].show_volume(Arc::new(scan), name, time);
    app.active = 0;

    const SIZE: u32 = 512;
    let target = crate::headless::new_target(&state.device, format, SIZE);
    let target = target.create_view(&Default::default());
    let draw = |app: &mut HookEchoApp| {
        let table = crate::colormap::default_table(Moment::Reflectivity);
        // The renderer hooks a frame's completion from the next frame, so one frame per revision
        // would leave every completion unobserved.
        for _ in 0..2 {
            let mut callback = crate::headless::sweep_callback(&sweep, &camera, SIZE, table);
            callback.pane = 0;
            let (upload, draw) = app.pane_radar(0, 0);
            callback.radar_upload = upload;
            callback.draw_radar = draw;
            let mut renderer = state.renderer.write();
            let resources = renderer
                .callback_resources
                .get_mut::<RenderResources>()
                .unwrap();
            resources.prepare_pane(&state.device, &state.queue, &callback);
            resources.draw_pane(&state.device, &state.queue, &target, 0, wgpu::Color::BLACK);
        }
        let _ = state.device.poll(wgpu::PollType::wait_indefinitely());
    };

    let path = dir.join(format!("{run}.jsonl"));
    let mut file = std::fs::File::create(&path).unwrap();
    let header = serde_json::json!({"run": {
        "site": site,
        "started_utc": Utc::now().to_rfc3339(),
        "gpu": format!("{} ({:?}, {:?})", gpu.name, gpu.backend, gpu.device_type),
        "os": std::env::consts::OS,
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "loop": "the app's stream and message work every 40 ms, then two offscreen frames per revision",
        "presentation": "none: no window, compositor or display",
        "client_clock": "system UTC, not disciplined or checked by this run",
    }});
    writeln!(file, "{header}").unwrap();

    let mut clock = Instant::now();
    let deadline = Instant::now() + std::time::Duration::from_secs(minutes * 60);
    let mut written = 0;
    let mut seen = app.views[0].live_scan_revision;
    while written < wanted {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero()
            || !pump(
                &mut app,
                &mut clock,
                std::time::Duration::ZERO,
                left,
                |app| app.views[0].live_scan_revision != seen,
            )
        {
            break;
        }
        draw(&mut app);
        let now = app.views[0].live_scan_revision;
        for row in app.views[0].live_queue_timings.revision_traces() {
            if (seen + 1..=now).contains(&row.identity.accepted_revision) && written < wanted {
                writeln!(file, "{}", serde_json::to_string(&row).unwrap()).unwrap();
                written += 1;
            }
        }
        seen = now;
    }
    let deliveries = serde_json::json!({"deliveries": app.views[0].live_tally});
    writeln!(file, "{deliveries}").unwrap();
    println!("{written} of {wanted} revisions -> {}", path.display());
    assert!(
        written > 0,
        "{site} delivered no live revision; provider {:?} (expected {PRIMARY_LABEL})",
        app.views[0].live_scan.provider
    );
    std::fs::remove_dir_all(&storage).unwrap();
}

//! Running-app failover: the primary is cut mid-volume, the completed-volume fallback takes
//! over, the primary recovers, and late data meets an archive selection.
//!
//! Real: the app constructor, `manage_stream_at`/`sync_radar_providers`/`spawn_stream`, the
//! dual-feed health monitor, the failover manager and arbiter, the message channel, the
//! `NoaaTgftpLevel2Provider` adapter (HTTP to a loopback mirror, bzip2/Archive II decode,
//! end-of-scan admission) and the GPU upload path. Real Moore KTLX volumes from 20 May 2013.
//! Scripted: the primary chunk feed (its S3 client cannot be pointed at a loopback server), and
//! the source clock, which is set to the hour the volumes were live.
use super::delivery_fault_tests::{frame, SIZE};
use super::*;
use crate::radar_provider_manager::{test_seam, SelectedTier, DEGRADED_LABEL, PRIMARY_LABEL};
use std::sync::Mutex as StdMutex;

const SITE: &str = "KTLX";
const VOLUMES: [&str; 3] = [
    "KTLX20130520_200356_V06",
    "KTLX20130520_200811_V06",
    "KTLX20130520_201229_V06",
];

pub(super) fn moore(name: &str) -> Vec<u8> {
    let dir = std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR");
    let gz = std::fs::read(std::path::Path::new(&dir).join(format!("{name}.gz"))).unwrap();
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&gz[..]), &mut out).unwrap();
    out
}

pub(super) fn start_time(name: &str) -> DateTime<Utc> {
    Identifier::new(name.into()).date_time().unwrap()
}

/// What the scripted primary is publishing.
#[derive(Clone)]
struct Script {
    cut: bool,
    volume: Option<(String, Arc<Scan>)>,
    sweeps: usize,
}

/// The primary chunk feed, scripted: every subscription (the display's and the monitor's)
/// publishes the same sweeps, and every one fails while `cut` is set.
struct ScriptedPrimary {
    script: Arc<StdMutex<Script>>,
}

#[async_trait::async_trait]
impl crate::volume::Level2LiveProvider for ScriptedPrimary {
    fn label(&self) -> &'static str {
        PRIMARY_LABEL
    }
    fn capabilities(&self) -> wxdata::live_block::ProviderCapabilities {
        wxdata::live_block::ProviderCapabilities::unidata()
    }
    async fn subscribe(
        &self,
        _site: String,
        base: Arc<Scan>,
        active: Box<dyn Fn() -> bool + Send + Sync>,
        mut on_update: Box<dyn FnMut(wxdata::live::Update) + Send>,
        mut on_progress: Box<dyn FnMut(wxdata::live::ScanProgress) + Send>,
    ) -> anyhow::Result<()> {
        let mut merged = base;
        let mut sent: Option<(String, usize)> = None;
        while active() {
            let script = self.script.lock().unwrap().clone();
            anyhow::ensure!(
                !script.cut,
                "connection reset by peer (injected mid-volume)"
            );
            if let Some((name, volume)) = &script.volume {
                if sent.as_ref() != Some(&(name.clone(), script.sweeps)) && script.sweeps > 0 {
                    let received_at = wxdata::clock::Instant::now();
                    let k = script.sweeps.min(volume.sweeps().len());
                    let partial = Scan::new(
                        volume.coverage_pattern().clone(),
                        volume.sweeps()[..k].to_vec(),
                    );
                    let (scan, changed) = wxdata::live::merge_scan(&merged, partial);
                    merged = Arc::new(scan);
                    let progress = progress(volume, name, k - 1);
                    on_progress(progress);
                    on_update(wxdata::live::Update {
                        name: format!("{name}-{k:02}"),
                        time: start_time(name),
                        received_at: Some(received_at),
                        transfer: None,
                        radial_coverage: Some(wxdata::live::RadialCoverage {
                            progress,
                            radials: volume.sweeps()[k - 1]
                                .radials()
                                .iter()
                                .map(|r| (r.azimuth_number(), r.collection_timestamp()))
                                .collect(),
                            source_passes: None,
                            source_sequences: None,
                            source_attribution: None,
                            source_scope: None,
                        }),
                        scan: merged.clone(),
                        changed,
                        retries: 0,
                        decode_time: None,
                    });
                    sent = Some((name.clone(), script.sweeps));
                }
            }
            wxdata::task::sleep(std::time::Duration::from_millis(40)).await;
        }
        Ok(())
    }
    async fn latest_complete_volume(
        &self,
        _site: &str,
        _current_name: Option<&str>,
    ) -> anyhow::Result<crate::volume::LatestVolume> {
        anyhow::bail!("the scripted primary serves the progressive path only")
    }
}

pub(super) fn progress(scan: &Scan, name: &str, sweep_index: usize) -> wxdata::live::ScanProgress {
    let sweep = &scan.sweeps()[sweep_index];
    let cut = &scan.coverage_pattern().elevation_cuts()[usize::from(sweep.elevation_number()) - 1];
    wxdata::live::ScanProgress {
        volume_start_ms: Some(start_time(name).timestamp_millis()),
        vcp_number: Some(scan.coverage_pattern_number().number()),
        cut_kind: wxdata::live::CutKind::Standard,
        elevation_number: usize::from(sweep.elevation_number()),
        total_elevations: scan.coverage_pattern().elevation_cuts().len(),
        elevation_angle_deg: f64::from(sweep.elevation_angle_degrees().unwrap()),
        azimuth_rate_dps: cut.azimuth_rate_degrees_per_second(),
        azimuth_start_deg: f64::from(sweep.radials()[0].azimuth_angle_degrees()),
        azimuth_end_deg: f64::from(sweep.radials().last().unwrap().azimuth_angle_degrees()),
        chunk_index: 1,
        chunks_in_sweep: 1,
    }
}

/// Newest radial time in the first `k` sweeps.
pub(super) fn sweeps_clock(scan: &Scan, k: usize) -> DateTime<Utc> {
    let ms = scan.sweeps()[..k]
        .iter()
        .flat_map(|s| s.radials().iter().map(|r| r.collection_timestamp()))
        .max()
        .unwrap();
    DateTime::from_timestamp_millis(ms).unwrap()
}

/// Upload and draw the accepted revision, then repaint straight away as a running app would:
/// that second frame registers the GPU completion callback for the first. Wait for the device
/// so it fires, then capture pane 0.
pub(super) fn repaint_then_capture(
    app: &mut HookEchoApp,
    state: &eframe::egui_wgpu::RenderState,
    scan: &Scan,
    label: &str,
    dir: &std::path::Path,
    frames: &mut Vec<serde_json::Value>,
) -> Vec<u8> {
    let camera = app.views[0].camera;
    let sweep = wxdata::level2::bin_scan(scan, Moment::Reflectivity, 0).unwrap();
    let table = crate::colormap::default_table(Moment::Reflectivity);
    let target = crate::headless::new_target(&state.device, state.target_format, SIZE);
    let view = target.create_view(&Default::default());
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
        resources.draw_pane(&state.device, &state.queue, &view, 0, wgpu::Color::BLACK);
    }
    let _ = state.device.poll(wgpu::PollType::wait_indefinitely());
    frame(app, state, scan, 0, label, dir, frames)
}

pub(super) fn set_now(t: DateTime<Utc>) {
    *test_seam::NOW.lock().unwrap() = Some(t);
}

/// Run the app's own frame-time work until `done` or `real` elapses. `virtual_step` advances
/// the monotonic clock `manage_stream_at` sees on each pass, to skip retry waits.
pub(super) fn pump(
    app: &mut HookEchoApp,
    clock: &mut Instant,
    virtual_step: std::time::Duration,
    real: std::time::Duration,
    mut done: impl FnMut(&HookEchoApp) -> bool,
) -> bool {
    let ctx = egui::Context::default();
    let end = Instant::now() + real;
    while Instant::now() < end {
        app.manage_stream_at(&ctx, *clock);
        app.poll_messages();
        if done(app) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
        *clock += std::time::Duration::from_millis(40) + virtual_step;
    }
    false
}

pub(super) fn tier(app: &HookEchoApp) -> Option<SelectedTier> {
    app.views[0]
        .radar_providers
        .as_ref()
        .map(|p| p.selected_tier())
}

#[test]
#[ignore = "GPU + Moore volumes + isolated app storage/proxy: run alone in its own process"]
fn app_primary_cut_mid_volume_falls_back_recovers_and_respects_archive() {
    assert_eq!(
        std::env::var("HOOKECHO_APP_FAULT_CONTROL").as_deref(),
        Ok("1")
    );
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        assert_eq!(std::env::var(key).as_deref(), Ok("http://127.0.0.1:9"));
    }
    // The loopback mirror must bypass the deny-all proxy; nothing else may.
    assert_eq!(std::env::var("NO_PROXY").as_deref(), Ok("127.0.0.1"));
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .canonicalize()
        .unwrap();
    let dir = workspace.join("target/parity-review/live-failover");
    let storage = dir.join(format!("storage-{}", std::process::id()));
    std::fs::create_dir_all(&storage).unwrap();
    crate::paths::set_base(storage.canonicalize().unwrap());
    let config = crate::paths::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let settings = Settings {
        default_site: SITE.into(),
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

    // Real volumes, decoded once for the scripted primary and the sibling.
    let bytes: Vec<Vec<u8>> = VOLUMES.iter().map(|n| moore(n)).collect();
    let scans: Vec<Arc<Scan>> = bytes
        .iter()
        .map(|b| Arc::new(wxdata::level2::decode_volume(b.clone()).unwrap()))
        .collect();

    // The fallback: a loopback TGFTP mirror whose listing the test controls.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let listing = Arc::new(StdMutex::new(String::new()));
    let tg_name = |n: &str| format!("{}_{}_{}.bz2", &n[..4], &n[4..12], &n[13..19]);
    let mut router = axum::Router::new().route(
        "/KTLX/dir.list",
        axum::routing::get({
            let listing = listing.clone();
            move || {
                let listing = listing.clone();
                async move { listing.lock().unwrap().clone() }
            }
        }),
    );
    for (name, body) in VOLUMES.iter().zip(&bytes) {
        let body = body.clone();
        router = router.route(
            &format!("/KTLX/{}", tg_name(name)),
            axum::routing::get(move || {
                let body = body.clone();
                async move { body }
            }),
        );
    }
    let addr = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        addr
    });
    let list_line = |i: usize| format!("{} {}\n", bytes[i].len(), tg_name(VOLUMES[i]));
    *listing.lock().unwrap() = list_line(0);

    let script = Arc::new(StdMutex::new(Script {
        cut: false,
        volume: None,
        sweeps: 0,
    }));
    let degraded: Arc<dyn crate::volume::Level2LiveProvider + Send + Sync> =
        Arc::new(crate::tgftp_provider::NoaaTgftpLevel2Provider::for_test(
            format!("http://{addr}"),
            std::time::Duration::from_millis(200),
        ));
    let primary: Arc<dyn crate::volume::Level2LiveProvider + Send + Sync> =
        Arc::new(ScriptedPrimary {
            script: script.clone(),
        });
    *test_seam::FACTORY.lock().unwrap() = Some(Arc::new(move |tier| match tier {
        SelectedTier::Primary => primary.clone(),
        SelectedTier::Degraded => degraded.clone(),
        SelectedTier::Backup => unreachable!("no relay is configured"),
    }));

    // GPU and app, as in the delivery fault control.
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
    let camera = crate::render::mercator::Camera::at_lonlat(-97.28, 35.33, 6.5);
    app.views = vec![
        MapView::new(Some(SITE.into()), camera),
        MapView::new(Some(SITE.into()), camera),
    ];
    for view in &mut app.views {
        view.live_scan.reset(Some(SITE.into()));
        view.timeline.date = start_time(VOLUMES[0]).date_naive();
    }
    // Pane 0 follows live from volume N. Pane 1 is a sibling held on the same archive volume.
    app.views[0].show_volume(scans[0].clone(), VOLUMES[0].into(), start_time(VOLUMES[0]));
    app.views[1].timeline.following = false;
    app.views[1].show_volume(scans[0].clone(), VOLUMES[0].into(), start_time(VOLUMES[0]));
    app.active = 0;
    let mut frames = Vec::new();
    let mut events = Vec::new();
    let mut clock = Instant::now();
    let real = std::time::Duration::from_secs(120);
    let none = std::time::Duration::ZERO;
    let sibling = frame(
        &mut app,
        &state,
        &scans[0],
        1,
        "sibling-archive",
        &dir,
        &mut frames,
    );

    // 1. The primary publishes volume N+1 sweep by sweep.
    script.lock().unwrap().volume = Some((VOLUMES[1].into(), scans[1].clone()));
    for k in 1..=4 {
        script.lock().unwrap().sweeps = k;
        set_now(sweeps_clock(&scans[1], k) + chrono::Duration::seconds(2));
        let want = format!("{}-{k:02}", VOLUMES[1]);
        assert!(
            pump(&mut app, &mut clock, none, real, |app| app.views[0]
                .volume
                .as_ref()
                .is_some_and(|v| v.name == want)),
            "primary sweep {k} never reached the pane"
        );
        repaint_then_capture(
            &mut app,
            &state,
            &scans[1],
            &format!("primary-sweep-{k}"),
            &dir,
            &mut frames,
        );
    }
    assert_eq!(tier(&app), Some(SelectedTier::Primary));
    assert_eq!(
        app.views[0].live_scan.provider.as_deref(),
        Some(PRIMARY_LABEL)
    );
    let partial_revision = app.views[0].live_scan_revision;
    events.push(
        serde_json::json!({"step": "primary mid-volume", "volume": VOLUMES[1],
        "sweeps": 4, "revision": partial_revision}),
    );

    // 2. Cut the primary mid-volume. The display stream and the monitor both lose it.
    script.lock().unwrap().cut = true;
    let cut_at = Instant::now();
    let cut_clock = clock;
    let switched = pump(
        &mut app,
        &mut clock,
        std::time::Duration::from_secs(5),
        real,
        |app| app.views[0].live_scan.provider.as_deref() == Some(DEGRADED_LABEL),
    );
    assert!(
        switched,
        "the pane never moved to the completed-volume fallback"
    );
    let snapshot = app.views[0].radar_providers.as_ref().unwrap().snapshot();
    events.push(serde_json::json!({"step": "fallback selected",
        "real_ms_after_cut": cut_at.elapsed().as_millis() as u64,
        "app_clock_s_after_cut": (clock - cut_clock).as_secs(),
        "delivery_failures": snapshot.delivery_failures,
        "reason": snapshot.last_transition.map(|t| crate::radar_provider_manager::label_for_reason(t.1)),
        "source_mode": app.views[0].live_scan.source_mode.map(|m| m.label())}));
    assert_eq!(snapshot.selected, SelectedTier::Degraded);
    assert_eq!(
        app.views[0].live_scan.source_mode,
        Some(crate::live_scan::SourceMode::CompletedVolumes)
    );
    // The mirror only has volume N, older than what is on screen: it must not rewind the pane.
    std::thread::sleep(std::time::Duration::from_secs(3));
    pump(
        &mut app,
        &mut clock,
        none,
        std::time::Duration::from_secs(8),
        |_| false,
    );
    assert_eq!(app.views[0].live_scan_revision, partial_revision);
    assert_eq!(
        app.views[0].volume.as_ref().unwrap().name,
        format!("{}-04", VOLUMES[1])
    );
    events.push(serde_json::json!({"step": "older fallback volume refused",
        "offered": tg_name(VOLUMES[0]), "shown": app.views[0].volume.as_ref().unwrap().name}));

    // Volume N+1 finishes and the mirror lists it: the fallback delivers the whole volume.
    set_now(sweeps_clock(&scans[1], scans[1].sweeps().len()) + chrono::Duration::seconds(30));
    *listing.lock().unwrap() = list_line(0) + &list_line(1);
    let complete = tg_name(VOLUMES[1]);
    assert!(
        pump(&mut app, &mut clock, none, real, |app| app.views[0]
            .volume
            .as_ref()
            .is_some_and(|v| v.name == complete)),
        "the fallback never delivered the completed volume"
    );
    let full_sweeps = app.views[0].volume.as_ref().unwrap().scan.sweeps().len();
    assert_eq!(full_sweeps, scans[1].sweeps().len());
    repaint_then_capture(
        &mut app,
        &state,
        &scans[1],
        "fallback-complete-volume",
        &dir,
        &mut frames,
    );
    events.push(
        serde_json::json!({"step": "fallback delivered", "volume": complete,
        "sweeps": full_sweeps, "provider": app.views[0].live_scan.provider}),
    );

    // 3. The primary comes back with volume N+2. Recovery needs advancing, fresh observations.
    {
        let mut s = script.lock().unwrap();
        s.cut = false;
        s.volume = Some((VOLUMES[2].into(), scans[2].clone()));
        s.sweeps = 0;
    }
    let recovered_at = Instant::now();
    let mut k = 0;
    let recovered = pump(&mut app, &mut clock, none, real, |app| {
        // One more sweep roughly every monitor cycle; the clock follows the radar.
        let next = (recovered_at.elapsed().as_millis() / 1500) as usize + 1;
        if next != k && next <= scans[2].sweeps().len() {
            k = next;
            script.lock().unwrap().sweeps = k;
            set_now(sweeps_clock(&scans[2], k) + chrono::Duration::seconds(2));
        }
        app.views[0].live_scan.provider.as_deref() == Some(PRIMARY_LABEL)
            && app.views[0]
                .volume
                .as_ref()
                .is_some_and(|v| v.name.starts_with(VOLUMES[2]))
    });
    assert!(recovered, "the primary never took the pane back");
    let snapshot = app.views[0].radar_providers.as_ref().unwrap().snapshot();
    assert_eq!(snapshot.selected, SelectedTier::Primary);
    events.push(serde_json::json!({"step": "primary recovered",
        "real_ms_after_restore": recovered_at.elapsed().as_millis() as u64,
        "reason": snapshot.last_transition.map(|t| crate::radar_provider_manager::label_for_reason(t.1)),
        "shown": app.views[0].volume.as_ref().unwrap().name,
        "source_mode": app.views[0].live_scan.source_mode.map(|m| m.label())}));
    let recovered_frame = repaint_then_capture(
        &mut app,
        &state,
        &scans[2],
        "primary-recovered",
        &dir,
        &mut frames,
    );

    // 4. The analyst picks archive volume N on pane 0. Later sweeps must not overwrite it.
    app.views[0].timeline.following = false;
    app.views[0].show_volume(scans[0].clone(), VOLUMES[0].into(), start_time(VOLUMES[0]));
    let selected = frame(
        &mut app,
        &state,
        &scans[0],
        0,
        "archive-selected",
        &dir,
        &mut frames,
    );
    let revision = app.views[0].live_scan_revision;
    for more in 1..=2 {
        let mut s = script.lock().unwrap();
        s.sweeps = (k + more).min(scans[2].sweeps().len());
    }
    pump(
        &mut app,
        &mut clock,
        none,
        std::time::Duration::from_secs(4),
        |_| false,
    );
    assert_eq!(app.views[0].volume.as_ref().unwrap().name, VOLUMES[0]);
    assert_eq!(app.views[0].live_scan_revision, revision);
    assert_eq!(
        frame(
            &mut app,
            &state,
            &scans[0],
            0,
            "archive-after-late-data",
            &dir,
            &mut frames
        ),
        selected
    );
    assert_ne!(selected, recovered_frame);
    assert_eq!(
        frame(
            &mut app,
            &state,
            &scans[0],
            1,
            "sibling-after-all",
            &dir,
            &mut frames
        ),
        sibling
    );
    events.push(serde_json::json!({"step": "archive selection held",
        "shown": VOLUMES[0], "revision": revision}));

    // Latency, kept apart: receipt -> accept, -> queue writes, -> GPU callback. Visible
    // presentation is not observable without a window and compositor.
    let mut traces: Vec<serde_json::Value> = Vec::new();
    for t in frames
        .iter()
        .filter_map(|f| f["revision_traces"].as_array().cloned())
        .flatten()
    {
        let key = |t: &serde_json::Value| {
            (
                t["identity"]["provider"].clone(),
                t["identity"]["volume"].clone(),
                t["identity"]["accepted_revision"].clone(),
            )
        };
        match traces.iter_mut().find(|seen| key(seen) == key(&t)) {
            Some(seen) => *seen = t,
            None => traces.push(t),
        }
    }
    let observed: Vec<u64> = traces
        .iter()
        .filter_map(|t| t["receipt_to_gpu_callback_us"].as_u64())
        .collect();
    assert!(
        observed.len() >= 5,
        "GPU completion observed for {} revisions",
        observed.len()
    );
    // The next-frame bound follows the queue writes it bounds; scan-out stays unobserved.
    let bounded: Vec<(u64, u64)> = traces
        .iter()
        .filter_map(|t| {
            Some((
                t["receipt_to_queue_writes_us"].as_u64()?,
                t["receipt_to_present_returned_us"].as_u64()?,
            ))
        })
        .collect();
    assert!(!bounded.is_empty(), "a next frame bounded some revision");
    assert!(
        bounded.iter().all(|(queued, next)| next >= queued),
        "{bounded:?}"
    );
    assert!(traces
        .iter()
        .all(|t| t["receipt_to_visible_presentation_us"].is_null()));
    std::fs::write(
        dir.join("observations.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "gpu": format!("{} ({:?}, {:?})", gpu.name, gpu.backend, gpu.device_type),
            "size": SIZE,
            "volumes": VOLUMES,
            "events": events,
            "frames": frames,
            "revision_traces": traces,
            "scope": "real app loop, failover manager, monitor, TGFTP adapter over loopback HTTP and GPU upload; scripted primary chunk feed and source clock; no window, compositor or scan-out",
        }))
        .unwrap(),
    )
    .unwrap();
    *test_seam::FACTORY.lock().unwrap() = None;
    *test_seam::NOW.lock().unwrap() = None;
}

/// The newest `n` decodable volumes on the real TGFTP mirror for [`SITE`], oldest first:
/// `(tgftp file name, bytes, scan)`. A file still being written (fewer sweeps than its VCP
/// has cuts, or no decode) is skipped.
fn live_tgftp_volumes(rt: &tokio::runtime::Runtime, n: usize) -> Vec<(String, Vec<u8>, Arc<Scan>)> {
    let base = format!("https://tgftp.nws.noaa.gov/data/radar/nexrad_level2/{SITE}");
    rt.block_on(async {
        let client = reqwest::Client::new();
        let list = client
            .get(format!("{base}/dir.list"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let mut names: Vec<String> = list
            .lines()
            .filter_map(|l| l.split_whitespace().nth(1))
            .filter(|f| f.starts_with(SITE) && f.ends_with(".bz2"))
            .map(String::from)
            .collect();
        names.sort();
        names.dedup();
        let mut out = Vec::new();
        for name in names.iter().rev() {
            let bytes = client
                .get(format!("{base}/{name}"))
                .send()
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap()
                .to_vec();
            if let Ok(scan) = wxdata::level2::decode_volume(bytes.clone()) {
                // A file still being written decodes too, with fewer sweeps than its VCP has
                // cuts: only whole volumes are used.
                if scan.sweeps().len() > 4
                    && scan.sweeps().len() >= scan.coverage_pattern().elevation_cuts().len()
                {
                    out.push((name.clone(), bytes, Arc::new(scan)));
                }
            }
            if out.len() == n {
                break;
            }
        }
        out.reverse();
        out
    })
}

/// `KTLX_20261210_090649.bz2` → `KTLX20261210_090649_V06`, the primary feed's naming.
fn primary_name(tgftp: &str) -> String {
    format!("{}{}_{}_V06", &tgftp[..4], &tgftp[5..13], &tgftp[14..20])
}

/// The same failover, with the **real** TGFTP mirror as the independent fallback over the real
/// network, and real current KTLX volumes: the pane starts on volume N−1, the scripted primary
/// publishes four sweeps of volume N and is cut, the TGFTP adapter must deliver N complete, and
/// then — with the clock seam off — the next real volume as the radar finishes it.
/// Writes `target/parity-review/live-failover/observations-live-tgftp.json`.
#[test]
#[ignore = "GPU + real network (tgftp.nws.noaa.gov) + up to 15 minutes: run alone"]
fn app_primary_cut_falls_back_to_the_real_tgftp_mirror_and_follows_it() {
    assert_eq!(
        std::env::var("HOOKECHO_LIVE_UPSTREAM").as_deref(),
        Ok("1"),
        "set HOOKECHO_LIVE_UPSTREAM=1 to run against the real mirror"
    );
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = workspace.join("target/parity-review/live-failover");
    let storage = dir.join(format!("storage-live-{}", std::process::id()));
    std::fs::create_dir_all(&storage).unwrap();
    crate::paths::set_base(storage.canonicalize().unwrap());
    let config = crate::paths::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let settings = Settings {
        default_site: SITE.into(),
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
    let live = live_tgftp_volumes(&rt, 2);
    assert_eq!(live.len(), 2, "two decodable volumes on the real mirror");
    let (seed_name, _, seed) = &live[0];
    let (n_name, _, n_scan) = &live[1];
    let n_primary = primary_name(n_name);

    let script = Arc::new(StdMutex::new(Script {
        cut: false,
        volume: None,
        sweeps: 0,
    }));
    let degraded: Arc<dyn crate::volume::Level2LiveProvider + Send + Sync> =
        Arc::new(crate::tgftp_provider::NoaaTgftpLevel2Provider::for_test(
            "https://tgftp.nws.noaa.gov/data/radar/nexrad_level2",
            std::time::Duration::from_secs(15),
        ));
    let primary: Arc<dyn crate::volume::Level2LiveProvider + Send + Sync> =
        Arc::new(ScriptedPrimary {
            script: script.clone(),
        });
    *test_seam::FACTORY.lock().unwrap() = Some(Arc::new(move |tier| match tier {
        SelectedTier::Primary => primary.clone(),
        SelectedTier::Degraded => degraded.clone(),
        SelectedTier::Backup => unreachable!("no relay is configured"),
    }));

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
    let camera = crate::render::mercator::Camera::at_lonlat(-97.28, 35.33, 6.5);
    app.views = vec![MapView::new(Some(SITE.into()), camera)];
    let seed_time = start_time(&primary_name(seed_name));
    app.views[0].live_scan.reset(Some(SITE.into()));
    app.views[0].timeline.date = seed_time.date_naive();
    app.views[0].show_volume(seed.clone(), seed_name.clone(), seed_time);
    app.active = 0;
    let mut frames = Vec::new();
    let mut events = vec![serde_json::json!({"step": "seeded from the real mirror",
        "volume": seed_name, "sweeps": seed.sweeps().len()})];
    let mut clock = Instant::now();
    let real = std::time::Duration::from_secs(180);
    let none = std::time::Duration::ZERO;

    // 1. The primary publishes the first four sweeps of real volume N.
    script.lock().unwrap().volume = Some((n_primary.clone(), n_scan.clone()));
    for k in 1..=4 {
        script.lock().unwrap().sweeps = k;
        set_now(sweeps_clock(n_scan, k) + chrono::Duration::seconds(2));
        let want = format!("{n_primary}-{k:02}");
        assert!(
            pump(&mut app, &mut clock, none, real, |app| app.views[0]
                .volume
                .as_ref()
                .is_some_and(|v| v.name == want)),
            "primary sweep {k} never reached the pane"
        );
    }
    repaint_then_capture(
        &mut app,
        &state,
        n_scan,
        "live-primary-sweep-4",
        &dir,
        &mut frames,
    );
    events
        .push(serde_json::json!({"step": "primary mid-volume", "volume": n_primary, "sweeps": 4}));

    // 2. Cut it. The real mirror already lists N complete; the clock stands just past its end.
    script.lock().unwrap().cut = true;
    set_now(sweeps_clock(n_scan, n_scan.sweeps().len()) + chrono::Duration::seconds(30));
    let cut_at = Instant::now();
    let delivered = pump(
        &mut app,
        &mut clock,
        std::time::Duration::from_secs(5),
        real,
        |app| {
            app.views[0].live_scan.provider.as_deref() == Some(DEGRADED_LABEL)
                && app.views[0]
                    .volume
                    .as_ref()
                    .is_some_and(|v| v.name.as_str() >= n_name.as_str() && v.name.ends_with(".bz2"))
        },
    );
    assert!(
        delivered,
        "the real mirror never delivered volume N ({n_name}) after the cut: provider {:?}, \
         tier {:?}, shown {:?}, revision {}",
        app.views[0].live_scan.provider,
        tier(&app),
        app.views[0].volume.as_ref().map(|v| v.name.clone()),
        app.views[0].live_scan_revision
    );
    let shown = app.views[0].volume.as_ref().unwrap().name.clone();
    let snapshot = app.views[0].radar_providers.as_ref().unwrap().snapshot();
    assert_eq!(snapshot.selected, SelectedTier::Degraded);
    let shown_scan = app.views[0].volume.as_ref().unwrap().scan.clone();
    repaint_then_capture(
        &mut app,
        &state,
        &shown_scan,
        "live-fallback-volume-n",
        &dir,
        &mut frames,
    );
    events.push(serde_json::json!({"step": "real mirror delivered after the cut",
        "real_ms_after_cut": cut_at.elapsed().as_millis() as u64,
        "shown": shown, "sweeps": shown_scan.sweeps().len(),
        "reason": snapshot.last_transition.map(|t| crate::radar_provider_manager::label_for_reason(t.1)),
        "source_mode": app.views[0].live_scan.source_mode.map(|m| m.label())}));

    // 3. Clock seam off: the next volume the radar finishes arrives through the mirror alone.
    *test_seam::NOW.lock().unwrap() = None;
    let waited = Instant::now();
    let next = pump(
        &mut app,
        &mut clock,
        none,
        std::time::Duration::from_secs(15 * 60),
        |app| {
            app.views[0]
                .volume
                .as_ref()
                .is_some_and(|v| v.name.ends_with(".bz2") && v.name > shown)
        },
    );
    assert!(
        next,
        "no newer real volume arrived through the mirror in 15 minutes"
    );
    let newer = app.views[0].volume.as_ref().unwrap().name.clone();
    let newer_scan = app.views[0].volume.as_ref().unwrap().scan.clone();
    assert_eq!(
        app.views[0].live_scan.provider.as_deref(),
        Some(DEGRADED_LABEL)
    );
    repaint_then_capture(
        &mut app,
        &state,
        &newer_scan,
        "live-fallback-next-volume",
        &dir,
        &mut frames,
    );
    events.push(
        serde_json::json!({"step": "next real volume through the mirror",
        "shown": newer, "sweeps": newer_scan.sweeps().len(),
        "real_s_waited": waited.elapsed().as_secs(),
        "wall_clock_utc": Utc::now().to_rfc3339()}),
    );

    std::fs::write(
        dir.join("observations-live-tgftp.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "gpu": format!("{} ({:?}, {:?})", gpu.name, gpu.backend, gpu.device_type),
            "upstream": "https://tgftp.nws.noaa.gov/data/radar/nexrad_level2/KTLX (real, over the network)",
            "events": events,
            "frames": frames,
            "scope": "real app loop, failover manager, monitor, TGFTP adapter against the real NWS mirror, real current KTLX volumes, GPU upload; scripted primary (real volume N's sweeps) and, until the cut is served, the source clock; no window, compositor or scan-out",
        }))
        .unwrap(),
    )
    .unwrap();
    *test_seam::FACTORY.lock().unwrap() = None;
}

/// The real Unidata chunk feed behind a switch: while `cut` is set every subscription ends with
/// an injected connection reset and every completed-volume request fails, exactly at the provider
/// boundary the app calls. Nothing else is changed.
struct CuttablePrimary {
    cut: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait::async_trait]
impl crate::volume::Level2LiveProvider for CuttablePrimary {
    fn label(&self) -> &'static str {
        crate::volume::UnidataLevel2Provider.label()
    }
    fn capabilities(&self) -> wxdata::live_block::ProviderCapabilities {
        crate::volume::UnidataLevel2Provider.capabilities()
    }
    async fn inspect_topology(&self) -> wxdata::provider_topology::ProviderTopology {
        crate::volume::UnidataLevel2Provider
            .inspect_topology()
            .await
    }
    async fn subscribe(
        &self,
        site: String,
        base: Arc<Scan>,
        active: Box<dyn Fn() -> bool + Send + Sync>,
        on_update: Box<dyn FnMut(wxdata::live::Update) + Send>,
        on_progress: Box<dyn FnMut(wxdata::live::ScanProgress) + Send>,
    ) -> anyhow::Result<()> {
        use std::sync::atomic::Ordering;
        let cut = self.cut.clone();
        anyhow::ensure!(
            !cut.load(Ordering::SeqCst),
            "connection reset by peer (injected)"
        );
        let gate = cut.clone();
        let result = crate::volume::UnidataLevel2Provider
            .subscribe(
                site,
                base,
                Box::new(move || active() && !gate.load(Ordering::SeqCst)),
                on_update,
                on_progress,
            )
            .await;
        anyhow::ensure!(
            !cut.load(Ordering::SeqCst),
            "connection reset by peer (injected mid-volume)"
        );
        result
    }
    async fn latest_complete_volume(
        &self,
        site: &str,
        current_name: Option<&str>,
    ) -> anyhow::Result<crate::volume::LatestVolume> {
        anyhow::ensure!(
            !self.cut.load(std::sync::atomic::Ordering::SeqCst),
            "connection reset by peer (injected)"
        );
        crate::volume::UnidataLevel2Provider
            .latest_complete_volume(site, current_name)
            .await
    }
}

/// Fully live: the real Unidata chunk feed is the primary and the real NWS TGFTP mirror the
/// fallback, both over the network, on the real clock (no seam). The primary streams the volume
/// in progress, is cut at the provider boundary mid-volume, the mirror takes over, the cut is
/// lifted, and the app must hand the pane back to the primary on its own.
/// Writes `target/parity-review/live-failover/observations-live-both.json`.
#[test]
#[ignore = "GPU + real network (S3 chunks, TGFTP) + up to 25 minutes: run alone"]
fn app_real_primary_cut_mid_volume_falls_back_to_real_mirror_and_recovers() {
    use crate::volume::Level2LiveProvider;
    use std::sync::atomic::Ordering;
    assert_eq!(
        std::env::var("HOOKECHO_LIVE_UPSTREAM").as_deref(),
        Ok("1"),
        "set HOOKECHO_LIVE_UPSTREAM=1 to run against the real feeds"
    );
    *test_seam::NOW.lock().unwrap() = None;
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = workspace.join("target/parity-review/live-failover");
    let storage = dir.join(format!("storage-both-{}", std::process::id()));
    std::fs::create_dir_all(&storage).unwrap();
    crate::paths::set_base(storage.canonicalize().unwrap());
    let config = crate::paths::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let settings = Settings {
        default_site: SITE.into(),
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
    // The newest whole volume, from the primary's own archive path.
    let (seed_name, seed_time, seed) = match rt
        .block_on(crate::volume::UnidataLevel2Provider.latest_complete_volume(SITE, None))
        .unwrap()
    {
        crate::volume::LatestVolume::New { name, time, scan } => (name, time, Arc::new(scan)),
        crate::volume::LatestVolume::UpToDate => unreachable!("first call"),
    };

    let cut = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let degraded: Arc<dyn crate::volume::Level2LiveProvider + Send + Sync> =
        Arc::new(crate::tgftp_provider::NoaaTgftpLevel2Provider::for_test(
            "https://tgftp.nws.noaa.gov/data/radar/nexrad_level2",
            std::time::Duration::from_secs(15),
        ));
    let primary: Arc<dyn crate::volume::Level2LiveProvider + Send + Sync> =
        Arc::new(CuttablePrimary { cut: cut.clone() });
    *test_seam::FACTORY.lock().unwrap() = Some(Arc::new(move |tier| match tier {
        SelectedTier::Primary => primary.clone(),
        SelectedTier::Degraded => degraded.clone(),
        SelectedTier::Backup => unreachable!("no relay is configured"),
    }));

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
    let camera = crate::render::mercator::Camera::at_lonlat(-97.28, 35.33, 6.5);
    app.views = vec![MapView::new(Some(SITE.into()), camera)];
    app.views[0].live_scan.reset(Some(SITE.into()));
    app.views[0].timeline.date = seed_time.date_naive();
    app.views[0].show_volume(seed.clone(), seed_name.clone(), seed_time);
    app.active = 0;
    let mut frames = Vec::new();
    let mut events = vec![
        serde_json::json!({"step": "seeded from the primary's archive",
        "volume": seed_name, "sweeps": seed.sweeps().len(), "wall_clock_utc": Utc::now().to_rfc3339()}),
    ];
    let mut clock = Instant::now();
    let none = std::time::Duration::ZERO;
    let minutes = |m: u64| std::time::Duration::from_secs(m * 60);
    let shown = |app: &HookEchoApp| {
        app.views[0]
            .volume
            .as_ref()
            .map(|v| (v.name.clone(), v.scan.sweeps().len()))
    };

    // 1. The real chunk feed delivers the volume in progress; wait for two primary revisions.
    let first = app.views[0].live_scan_revision;
    assert!(
        pump(&mut app, &mut clock, none, minutes(8), |app| {
            app.views[0].live_scan.provider.as_deref() == Some(PRIMARY_LABEL)
                && app.views[0].live_scan_revision >= first + 2
        }),
        "the real chunk feed never updated the pane: provider {:?}, shown {:?}",
        app.views[0].live_scan.provider,
        shown(&app)
    );
    let (before_name, before_sweeps) = shown(&app).unwrap();
    let scan = app.views[0].volume.as_ref().unwrap().scan.clone();
    repaint_then_capture(
        &mut app,
        &state,
        &scan,
        "both-primary-live",
        &dir,
        &mut frames,
    );
    events.push(serde_json::json!({"step": "real primary streaming",
        "shown": before_name, "sweeps": before_sweeps,
        "revision": app.views[0].live_scan_revision, "wall_clock_utc": Utc::now().to_rfc3339()}));

    // 2. Cut it at the provider boundary.
    cut.store(true, Ordering::SeqCst);
    let cut_at = Instant::now();
    assert!(
        pump(&mut app, &mut clock, none, minutes(8), |app| {
            app.views[0].live_scan.provider.as_deref() == Some(DEGRADED_LABEL)
        }),
        "the pane never moved to the real mirror: tier {:?}",
        tier(&app)
    );
    let snapshot = app.views[0].radar_providers.as_ref().unwrap().snapshot();
    events.push(serde_json::json!({"step": "fallback selected",
        "real_ms_after_cut": cut_at.elapsed().as_millis() as u64,
        "delivery_failures": snapshot.delivery_failures,
        "reason": snapshot.last_transition.map(|t| crate::radar_provider_manager::label_for_reason(t.1)),
        "source_mode": app.views[0].live_scan.source_mode.map(|m| m.label()),
        "shown": shown(&app)}));
    assert_eq!(snapshot.selected, SelectedTier::Degraded);
    // Give the mirror a poll, then note what it shows.
    pump(
        &mut app,
        &mut clock,
        none,
        std::time::Duration::from_secs(40),
        |_| false,
    );
    let scan = app.views[0].volume.as_ref().unwrap().scan.clone();
    repaint_then_capture(&mut app, &state, &scan, "both-fallback", &dir, &mut frames);
    events.push(
        serde_json::json!({"step": "on the mirror", "shown": shown(&app),
        "provider": app.views[0].live_scan.provider}),
    );

    // 3. Lift the cut. The app must hand the pane back to the primary by itself.
    cut.store(false, Ordering::SeqCst);
    let restored_at = Instant::now();
    assert!(
        pump(&mut app, &mut clock, none, minutes(12), |app| {
            app.views[0].live_scan.provider.as_deref() == Some(PRIMARY_LABEL)
                && tier(app) == Some(SelectedTier::Primary)
        }),
        "the primary never took the pane back: tier {:?}, provider {:?}",
        tier(&app),
        app.views[0].live_scan.provider
    );
    let snapshot = app.views[0].radar_providers.as_ref().unwrap().snapshot();
    let scan = app.views[0].volume.as_ref().unwrap().scan.clone();
    repaint_then_capture(
        &mut app,
        &state,
        &scan,
        "both-primary-recovered",
        &dir,
        &mut frames,
    );
    events.push(serde_json::json!({"step": "primary recovered",
        "real_ms_after_restore": restored_at.elapsed().as_millis() as u64,
        "reason": snapshot.last_transition.map(|t| crate::radar_provider_manager::label_for_reason(t.1)),
        "shown": shown(&app), "wall_clock_utc": Utc::now().to_rfc3339()}));

    std::fs::write(
        dir.join("observations-live-both.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "gpu": format!("{} ({:?}, {:?})", gpu.name, gpu.backend, gpu.device_type),
            "primary": "Unidata Level II chunks on AWS S3 (real, over the network), behind a cut switch at the provider boundary",
            "fallback": "https://tgftp.nws.noaa.gov/data/radar/nexrad_level2/KTLX (real, over the network)",
            "events": events,
            "frames": frames,
            "scope": "real app loop, failover manager, monitor, both real upstreams, real clock, GPU upload; the cut is injected at the provider boundary; no window, compositor or scan-out",
        }))
        .unwrap(),
    )
    .unwrap();
    *test_seam::FACTORY.lock().unwrap() = None;
}

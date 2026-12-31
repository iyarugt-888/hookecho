//! Running-app fault matrix: dropped, late and duplicated sweeps, a stalled connection, an older
//! and then a complete fallback volume, recovery, and an archive selection while the live feed is
//! reconnecting.
//!
//! Same rig as `live_failover_tests`, with one difference that matters: the scripted primary
//! stamps its updates the way the real chunk feed does, with each chunk's *upload* time, while
//! the mirror's file name carries the volume's *start*. The earlier control used the start for
//! both, which hid that the two clocks were being compared.
use super::delivery_fault_tests::SIZE;
use super::live_failover_tests::{
    moore, progress, pump, repaint_then_capture, set_now, start_time, sweeps_clock, tier,
};
use super::*;
use crate::radar_provider_manager::{test_seam, SelectedTier, DEGRADED_LABEL, PRIMARY_LABEL};
use std::collections::BTreeMap;
use std::sync::Mutex as StdMutex;

const SITE: &str = "KTLX";
/// What the pane says while a lost subscription waits for its retry.
const LOST: &str = "live stream unavailable; completed-volume polling";
const VOLUMES: [&str; 3] = [
    "KTLX20130520_200356_V06",
    "KTLX20130520_200811_V06",
    "KTLX20130520_201229_V06",
];

#[derive(Clone, Copy, PartialEq)]
enum Link {
    Up,
    /// Connected, and nothing arrives.
    Stalled,
    /// Every subscription fails.
    Cut,
}

/// The primary's wire: `delivered` is what reaches a subscriber, in arrival order, as
/// (volume, sweep). Leave one out to drop it, repeat it to duplicate it, move it to make it late.
struct Wire {
    link: Link,
    delivered: Vec<(usize, usize)>,
}

struct FaultyPrimary {
    wire: Arc<StdMutex<Wire>>,
    scans: Vec<Arc<Scan>>,
}

/// When the chunk that ended this sweep was uploaded: a few seconds after its last radial.
fn upload_time(scan: &Scan, sweep: usize) -> DateTime<Utc> {
    let ms = scan.sweeps()[sweep]
        .radials()
        .iter()
        .map(|r| r.collection_timestamp())
        .max()
        .unwrap();
    DateTime::from_timestamp_millis(ms).unwrap() + chrono::Duration::seconds(4)
}

fn chunk_name(volume: usize, sweep: usize) -> String {
    let n = VOLUMES[volume];
    format!("{}-{}-{:03}-I", &n[4..12], &n[13..19], sweep + 2)
}

#[async_trait::async_trait]
impl crate::volume::Level2LiveProvider for FaultyPrimary {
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
        // A new subscription backfills the volume in progress, as the chunk stream does.
        let mut at = {
            let w = self.wire.lock().unwrap();
            let volume = w.delivered.last().map(|d| d.0);
            w.delivered
                .iter()
                .position(|d| Some(d.0) == volume)
                .unwrap_or(0)
        };
        while active() {
            let (link, next) = {
                let w = self.wire.lock().unwrap();
                (w.link, w.delivered.get(at).copied())
            };
            anyhow::ensure!(link != Link::Cut, "connection reset by peer (injected)");
            if let (Link::Up, Some((volume, k))) = (link, next) {
                at += 1;
                let received_at = wxdata::clock::Instant::now();
                let source = &self.scans[volume];
                let partial = Scan::new(
                    source.coverage_pattern().clone(),
                    vec![source.sweeps()[k].clone()],
                );
                let (scan, changed) = wxdata::live::merge_scan(&merged, partial);
                if changed.is_empty() {
                    continue; // as `wxdata::live::emit`: a duplicate is not an update
                }
                merged = Arc::new(scan);
                let progress = progress(source, VOLUMES[volume], k);
                on_progress(progress);
                on_update(wxdata::live::Update {
                    name: chunk_name(volume, k),
                    time: upload_time(source, k),
                    received_at: Some(received_at),
                    transfer: None,
                    radial_coverage: Some(wxdata::live::RadialCoverage {
                        progress,
                        radials: source.sweeps()[k]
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
                continue;
            }
            wxdata::task::sleep(std::time::Duration::from_millis(20)).await;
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

/// Acquisition time of every radial on screen, by (elevation number, azimuth number).
type Clocks = BTreeMap<(u8, u16), i64>;

fn clocks(app: &HookEchoApp) -> Clocks {
    app.views[0]
        .volume
        .as_ref()
        .unwrap()
        .scan
        .sweeps()
        .iter()
        .flat_map(|s| {
            s.radials().iter().map(|r| {
                (
                    (s.elevation_number(), r.azimuth_number()),
                    r.collection_timestamp(),
                )
            })
        })
        .collect()
}

/// No gate on screen was replaced by an older one, and none was lost.
fn assert_not_rewound(step: &str, before: &Clocks, after: &Clocks) {
    for (at, old) in before {
        match after.get(at) {
            Some(new) => assert!(new >= old, "{step}: radial {at:?} went back in time"),
            None => panic!("{step}: radial {at:?} disappeared"),
        }
    }
}

/// How many of `volume`'s sweeps are on screen in full.
fn sweeps_shown(shown: &Clocks, volume: &Scan) -> usize {
    volume
        .sweeps()
        .iter()
        .filter(|s| {
            s.radials().iter().all(|r| {
                shown
                    .get(&(s.elevation_number(), r.azimuth_number()))
                    .is_some_and(|t| *t >= r.collection_timestamp())
            })
        })
        .count()
}

#[test]
#[ignore = "GPU + Moore volumes + isolated app storage/proxy: run alone in its own process"]
fn app_survives_dropped_late_duplicate_and_stalled_sweeps_and_an_archive_pick_while_reconnecting() {
    assert_eq!(
        std::env::var("HOOKECHO_APP_FAULT_CONTROL").as_deref(),
        Ok("1")
    );
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        assert_eq!(std::env::var(key).as_deref(), Ok("http://127.0.0.1:9"));
    }
    assert_eq!(std::env::var("NO_PROXY").as_deref(), Ok("127.0.0.1"));
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let dir = workspace.join("target/parity-review/live-fault-matrix");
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

    let bytes: Vec<Vec<u8>> = VOLUMES.iter().map(|n| moore(n)).collect();
    let scans: Vec<Arc<Scan>> = bytes
        .iter()
        .map(|b| Arc::new(wxdata::level2::decode_volume(b.clone()).unwrap()))
        .collect();

    // The completed-volume mirror, over real loopback HTTP.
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

    let wire = Arc::new(StdMutex::new(Wire {
        link: Link::Up,
        delivered: Vec::new(),
    }));
    let degraded: Arc<dyn crate::volume::Level2LiveProvider + Send + Sync> =
        Arc::new(crate::tgftp_provider::NoaaTgftpLevel2Provider::for_test(
            format!("http://{addr}"),
            std::time::Duration::from_millis(200),
        ));
    let primary: Arc<dyn crate::volume::Level2LiveProvider + Send + Sync> =
        Arc::new(FaultyPrimary {
            wire: wire.clone(),
            scans: scans.clone(),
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
    app.views[0].live_scan.reset(Some(SITE.into()));
    app.views[0].timeline.date = start_time(VOLUMES[0]).date_naive();
    app.views[0].show_volume(scans[0].clone(), VOLUMES[0].into(), start_time(VOLUMES[0]));
    app.active = 0;
    let mut frames = Vec::new();
    let mut events: Vec<serde_json::Value> = Vec::new();
    let mut clock = Instant::now();
    let real = std::time::Duration::from_secs(60);
    let none = std::time::Duration::ZERO;
    let fast = std::time::Duration::from_secs(5);
    let secs = std::time::Duration::from_secs;
    let shown = |app: &HookEchoApp| app.views[0].volume.as_ref().unwrap().name.clone();
    // Put `sweeps` of a volume on the wire and wait for the last one to be on screen.
    let deliver = |app: &mut HookEchoApp, clock: &mut Instant, volume: usize, sweeps: &[usize]| {
        for &k in sweeps {
            set_now(upload_time(&scans[volume], k) + chrono::Duration::seconds(2));
            wire.lock().unwrap().delivered.push((volume, k));
            let want = chunk_name(volume, k);
            assert!(
                pump(app, clock, none, real, |app| shown(app) == want),
                "{want} never reached the pane; it shows {}",
                shown(app)
            );
        }
    };
    let mut before = clocks(&app);
    let mut held = |app: &HookEchoApp, step: &str| {
        let now = clocks(app);
        assert_not_rewound(step, &before, &now);
        before = now;
    };

    // 1. A duplicate is not an update.
    deliver(&mut app, &mut clock, 1, &[0, 1, 2]);
    held(&app, "first sweeps");
    let revision = app.views[0].live_scan_revision;
    wire.lock().unwrap().delivered.extend([(1, 2), (1, 0)]);
    pump(&mut app, &mut clock, none, secs(1), |_| false);
    assert_eq!(app.views[0].live_scan_revision, revision);
    events.push(serde_json::json!({"step": "duplicates ignored", "revision": revision}));

    // 2. Sweep 3 is dropped and 4 arrives. The gap keeps the previous volume's radials, with
    //    their own times: it is not filled, and not blank.
    deliver(&mut app, &mut clock, 1, &[4]);
    held(&app, "a dropped sweep");
    let gap = scans[1].sweeps()[3].elevation_number();
    let newest_in_gap = clocks(&app)
        .iter()
        .filter(|((e, _), _)| *e == gap)
        .map(|(_, t)| *t)
        .max()
        .unwrap();
    assert!(newest_in_gap < start_time(VOLUMES[1]).timestamp_millis());
    events.push(
        serde_json::json!({"step": "sweep 3 dropped", "elevation": gap,
        "newest_radial_in_gap_unix_ms": newest_in_gap}),
    );

    // 3. It arrives late, behind sweep 4. It fills its own cut without taking the clock back.
    wire.lock().unwrap().delivered.push((1, 3));
    deliver(&mut app, &mut clock, 1, &[5]);
    held(&app, "a late sweep");
    assert_eq!(sweeps_shown(&clocks(&app), &scans[1]), 6);
    assert_eq!(shown(&app), chunk_name(1, 5));
    events.push(serde_json::json!({"step": "late sweep merged", "shown": shown(&app)}));

    // 4. The connection stays up and goes silent. The mirror has only the older volume.
    wire.lock().unwrap().link = Link::Stalled;
    let revision = app.views[0].live_scan_revision;
    let partial_clock = upload_time(&scans[1], 5);
    set_now(partial_clock + chrono::Duration::seconds(240));
    let (stalled_at, stall_clock) = (Instant::now(), clock);
    assert!(
        pump(&mut app, &mut clock, fast, real, |app| {
            app.views[0].live_scan.provider.as_deref() == Some(DEGRADED_LABEL)
        }),
        "a silent primary never gave way: tier {:?}",
        tier(&app)
    );
    events.push(serde_json::json!({"step": "stall gave way to the mirror",
        "real_ms": stalled_at.elapsed().as_millis() as u64,
        "app_clock_s": (clock - stall_clock).as_secs(),
        "reason": app.views[0].radar_providers.as_ref().unwrap().snapshot()
            .last_transition.map(|t| crate::radar_provider_manager::label_for_reason(t.1))}));
    pump(&mut app, &mut clock, none, secs(6), |_| false);
    assert_eq!(app.views[0].live_scan_revision, revision);
    held(&app, "an older fallback volume");
    events.push(serde_json::json!({"step": "older fallback volume refused",
        "offered": tg_name(VOLUMES[0]), "shown": shown(&app)}));

    // 5. The mirror completes the very volume the primary was cut in. Every radial in it is as
    //    new as, or newer than, what is on screen, so the pane must take it.
    set_now(sweeps_clock(&scans[1], scans[1].sweeps().len()) + chrono::Duration::seconds(30));
    *listing.lock().unwrap() = list_line(0) + &list_line(1);
    let complete = tg_name(VOLUMES[1]);
    assert!(
        pump(&mut app, &mut clock, none, secs(30), |app| shown(app)
            == complete),
        "the completed volume was never shown: the pane keeps {} with {} of {} sweeps",
        shown(&app),
        sweeps_shown(&clocks(&app), &scans[1]),
        scans[1].sweeps().len()
    );
    held(&app, "the completed fallback volume");
    assert_eq!(
        sweeps_shown(&clocks(&app), &scans[1]),
        scans[1].sweeps().len()
    );
    repaint_then_capture(
        &mut app,
        &state,
        &scans[1],
        "completed-by-mirror",
        &dir,
        &mut frames,
    );
    events.push(
        serde_json::json!({"step": "mirror completed the interrupted volume",
        "shown": shown(&app), "sweeps": scans[1].sweeps().len()}),
    );

    // 6. The primary comes back in the next volume.
    let restored_at = Instant::now();
    wire.lock().unwrap().link = Link::Up;
    let mut k = 0;
    let recovered = pump(&mut app, &mut clock, none, real, |app| {
        if restored_at.elapsed().as_millis() / 1200 >= k as u128 && k < 12 {
            set_now(upload_time(&scans[2], k) + chrono::Duration::seconds(2));
            wire.lock().unwrap().delivered.push((2, k));
            k += 1;
        }
        app.views[0].live_scan.provider.as_deref() == Some(PRIMARY_LABEL)
            && shown(app).starts_with("20130520-201229")
    });
    assert!(recovered, "the primary never took the pane back");
    held(&app, "recovery");
    events.push(
        serde_json::json!({"step": "primary recovered", "shown": shown(&app),
        "real_ms": restored_at.elapsed().as_millis() as u64}),
    );

    // 7. Cut again, in the middle of a volume. While the app is between attempts the analyst
    //    opens an archive volume. Neither the reconnect nor the fallback may touch it.
    wire.lock().unwrap().link = Link::Cut;
    assert!(pump(&mut app, &mut clock, none, real, |app| {
        app.views[0].live_scan.poll_reason() == LOST
    }));
    app.views[0].timeline.following = false;
    app.views[0].show_volume(scans[0].clone(), VOLUMES[0].into(), start_time(VOLUMES[0]));
    let (picked, revision) = (clocks(&app), app.views[0].live_scan_revision);
    *listing.lock().unwrap() = list_line(1) + &list_line(2);
    pump(&mut app, &mut clock, fast, secs(4), |_| false);
    wire.lock().unwrap().link = Link::Up;
    wire.lock().unwrap().delivered.push((2, k));
    pump(&mut app, &mut clock, fast, secs(4), |_| false);
    assert_eq!(shown(&app), VOLUMES[0]);
    assert_eq!(app.views[0].live_scan_revision, revision);
    assert_eq!(clocks(&app), picked);
    events.push(
        serde_json::json!({"step": "archive pick held through the reconnect",
        "shown": shown(&app), "revision": revision}),
    );

    // 8. Back to live: the feed resumes at its newest sweep, over the archive volume's scan.
    app.views[0].timeline.following = true;
    set_now(upload_time(&scans[2], k) + chrono::Duration::seconds(2));
    let resumed = Instant::now();
    let want = chunk_name(2, k);
    assert!(
        pump(&mut app, &mut clock, fast, real, |app| shown(app) == want),
        "live never resumed: {}",
        shown(&app)
    );
    assert_not_rewound("back to live", &picked, &clocks(&app));
    events.push(
        serde_json::json!({"step": "back to live", "shown": shown(&app),
        "real_ms": resumed.elapsed().as_millis() as u64}),
    );

    // The export still has each source's own distribution after the failover and back, with what
    // was left out of it counted.
    let tally = app.views[0].live_tally.clone();
    let traces = app.views[0].live_revision_traces();
    let latency = crate::render::live_latency::summarise(&traces);
    for provider in [PRIMARY_LABEL, DEGRADED_LABEL] {
        assert!(
            latency
                .iter()
                .any(|s| s.provider == provider && s.stage == "receipt_to_accept" && s.samples > 0),
            "{provider} is missing from the export"
        );
    }
    assert!(latency
        .iter()
        .filter(|s| s.stage == "receipt_to_visible_presentation")
        .all(|s| s.samples == 0 && s.p50_ms.is_none()));
    assert!(tally.source_changes >= 2, "{tally:?}");
    assert_eq!(
        tally.accepted + tally.repeated,
        app.views[0].live_scan_revision
    );

    std::fs::write(
        dir.join("observations.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "deliveries": tally, "latency": latency,
            "gpu": format!("{} ({:?}, {:?})", gpu.name, gpu.backend, gpu.device_type),
            "size": SIZE, "volumes": VOLUMES, "events": events, "frames": frames,
            "scope": "real app loop, failover manager, monitor, TGFTP adapter over loopback HTTP, merge and GPU upload; scripted primary wire and source clock; no window, compositor or scan-out",
        }))
        .unwrap(),
    )
    .unwrap();
    *test_seam::FACTORY.lock().unwrap() = None;
    *test_seam::NOW.lock().unwrap() = None;
}

//! Archive selection through the real app: its message channel, its caches and a real decode. No
//! window is drawn; the intake (`poll_messages`) and the timeline (`sync_timeline`) run as they do
//! under one. Both need a Vulkan adapter (a software one will do) and the process to themselves.
//!
//! `late_archive_answers_never_reach_the_screen` uses no network. `archive_selection_timings`
//! times the real S3 archive: how long the frame a person asks for takes to reach the pane, from
//! the last move of the playhead to that volume being the one the pane shows, which leaves out the
//! sweep upload and the paint that follow.
//!
//! ```text
//! cargo test -p hookecho --lib late_archive_answers -- --ignored
//! HOOKECHO_ARCHIVE_TIMING=1 HOOKECHO_LINK_KBPS=2500 HOOKECHO_REPS=3 cargo test --release \
//!   -p hookecho --lib archive_selection_timings -- --ignored --nocapture
//! ```
//!
//! `HOOKECHO_LINK_KBPS` (kilobytes a second, shared by every connection; 0 or unset is no limit)
//! goes through a relay in this process, which is also what counts the bytes on the wire.
//!
//! Measured 2026-12-23, `838a07d` against this module's first version. KTLX, 20 May 2013 from
//! 19:00Z, volumes of about 9 MB. Release build without LTO, Linux, 4 cores, in a data centre
//! close to the bucket. Median milliseconds to show the last frame, then median MB received;
//! 5 runs each on the open link, 3 on the slow one, where both versions ran at once, each behind
//! its own relay.
//!
//! ```text
//!                                     open link                  2500 kB/s
//!                                before        after        before         after
//! not cached
//!   one jump                    256   33      327   34     13475   33     3506   34
//!   12 forward, 80 ms each      229  134      364  110     27811   71     6792   42
//!   8 forward, 5 back             7   94        7   59     11737   51     5419   32
//!   then 5 steps back *           8   68        8   82      8175   88     9676   62
//!   then 5 steps forward *        9   78        9   93     11429  110    13457   76
//! on disk, not decoded
//!   one jump                    152           148            165           167
//!   12 forward, 80 ms each        4             0              0             0
//! decoded, one step               0             0              0             0
//! asks for a missing volume,
//!   in 5 s                      307             2            309             2
//! ```
//!
//! `*` The sum of the five waits, 1.5 s after each. It leaves out the jump they start from, which
//! is where the older version spent the time it saves here: jump and steps together, by adding the
//! medians, are 21.7 s before and 13.2 s after going back, 24.9 s and 17.0 s going forward.
//!
//! What it costs: on a link fast enough to carry five volumes at once, holding prefetch until the
//! selected volume is in makes a fast scrub over volumes never seen end about 0.1 s later. The
//! open-link single jump is within the spread of the runs (240-339 and 281-411).
//!
//! Not measured: a phone, a browser, a real cellular link (the relay limits the rate, and adds
//! neither delay nor loss), the paint, or any other program.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Bytes received from the archive, TLS included.
pub(super) static WIRE: AtomicU64 = AtomicU64::new(0);

/// Read an HTTP head, up to and including the blank line.
async fn head(s: &mut tokio::net::TcpStream) -> std::io::Result<String> {
    let mut out = Vec::new();
    while !out.ends_with(b"\r\n\r\n") {
        out.push(s.read_u8().await?);
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// A CONNECT proxy that shares `kbps` between its connections, through `upstream` when there is a
/// proxy in the environment already. Returns its address.
pub(super) async fn relay(kbps: u64, upstream: Option<String>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    // When the shared link is next free.
    let link = Arc::new(tokio::sync::Mutex::new(tokio::time::Instant::now()));
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let (link, upstream) = (link.clone(), upstream.clone());
            tokio::spawn(async move {
                let asked = head(&mut client).await?;
                let target = asked.split_whitespace().nth(1).unwrap_or("").to_string();
                let mut server =
                    tokio::net::TcpStream::connect(upstream.as_deref().unwrap_or(&target)).await?;
                if upstream.is_some() {
                    server.write_all(asked.as_bytes()).await?;
                } else {
                    client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?;
                }
                let (mut cr, mut cw) = client.into_split();
                let (mut sr, mut sw) = server.into_split();
                let up = async move {
                    let r = tokio::io::copy(&mut cr, &mut sw).await;
                    let _ = sw.shutdown().await;
                    r.map(|_| ())
                };
                let down = async move {
                    let mut buf = vec![0u8; 16 << 10];
                    loop {
                        let n = sr.read(&mut buf).await?;
                        if n == 0 {
                            return std::io::Result::Ok(());
                        }
                        WIRE.fetch_add(n as u64, Ordering::Relaxed);
                        if let Some(us) = (n as u64 * 1000).checked_div(kbps) {
                            let due = {
                                let mut free = link.lock().await;
                                *free = (*free).max(tokio::time::Instant::now())
                                    + Duration::from_micros(us);
                                *free
                            };
                            tokio::time::sleep_until(due).await;
                        }
                        cw.write_all(&buf[..n]).await?;
                    }
                };
                tokio::select! { r = up => r, r = down => r }
            });
        }
    });
    format!("http://{addr}")
}

struct Rig {
    app: HookEchoApp,
    ctx: egui::Context,
    first: usize,
}

impl Rig {
    fn tick(&mut self) {
        self.app.poll_messages();
        self.app.sync_timeline(0, &self.ctx, false);
        std::thread::sleep(Duration::from_millis(16));
    }

    fn run(&mut self, d: Duration) {
        let t = Instant::now();
        while t.elapsed() < d {
            self.tick();
        }
    }

    fn go(&mut self, frame: usize) {
        self.app.views[0].timeline.playhead = self.first + frame;
    }

    /// Until the pane shows the frame at the playhead. Milliseconds.
    fn wait(&mut self) -> f64 {
        let t = Instant::now();
        loop {
            self.app.poll_messages();
            self.app.sync_timeline(0, &self.ctx, false);
            let v = &self.app.views[0];
            let want = v.timeline.current().unwrap().name();
            if v.volume.as_ref().is_some_and(|vol| vol.name == want) {
                return t.elapsed().as_secs_f64() * 1000.0;
            }
            assert!(t.elapsed().as_secs() < 180, "{want} never arrived");
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    /// Until nothing has arrived for a while.
    fn settle(&mut self) {
        let mut last = (0, 0);
        let mut since = Instant::now();
        while since.elapsed() < Duration::from_millis(900) {
            self.tick();
            let now = (WIRE.load(Ordering::Relaxed), self.app.scan_cache.len());
            if now != last {
                (last, since) = (now, Instant::now());
            }
        }
    }

    /// Forget everything decoded, and the volumes on disk as well when `disk`.
    fn forget(&mut self, disk: bool) {
        // Parked on the frame shown, far from the ones measured, so nothing here is fetched.
        self.settle();
        self.app.scan_cache.clear();
        self.app.views[0].volume = None;
        if disk {
            let _ = std::fs::remove_dir_all(crate::paths::cache_dir().unwrap().join("volumes"));
        }
    }

    /// Move through `frames`, one every `every`, then wait for the last.
    fn scrub(&mut self, frames: &[usize], every: Duration) -> f64 {
        let (last, passed) = frames.split_last().unwrap();
        for f in passed {
            self.go(*f);
            self.run(every);
        }
        self.go(*last);
        self.wait()
    }
}

/// The app on storage of its own, which the caller removes.
fn isolated_app(rt: &Runtime) -> (HookEchoApp, egui::Context, std::path::PathBuf) {
    let storage = std::env::temp_dir().join(format!("hookecho-archive-{}", std::process::id()));
    crate::paths::set_base(storage.clone());
    let config = crate::paths::config_dir().unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let settings = Settings {
        default_site: "KTLX".into(),
        setup_done: true,
        scan_chime: false,
        overlays_on: Some(Vec::new()),
        ..Settings::default()
    };
    let settings = serde_json::to_vec(&settings).unwrap();
    std::fs::write(config.join("settings.json"), settings).unwrap();
    let (device, queue, adapter) = crate::headless::init_gpu(rt).unwrap();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let options = eframe::egui_wgpu::RendererOptions::PREDICTABLE;
    let renderer = eframe::egui_wgpu::Renderer::new(&device, format, options);
    let ctx = egui::Context::default();
    let mut cc = eframe::CreationContext::_new_kittest(ctx.clone());
    cc.wgpu_render_state = Some(eframe::egui_wgpu::RenderState {
        available_adapters: vec![adapter.clone()],
        adapter,
        device,
        queue,
        target_format: format,
        renderer: Arc::new(egui::mutex::RwLock::new(renderer)),
        surface_config: eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY,
    });
    (HookEchoApp::new(&cc), ctx, storage)
}

/// Every volume here is the same small real one under different names, on disk as the cache would
/// have it, but for one the listing names and nothing has. The network is a closed port.
#[test]
#[ignore = "a Vulkan adapter and isolated app storage; run alone"]
fn late_archive_answers_never_reach_the_screen() {
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        std::env::set_var(key, "http://127.0.0.1:9");
    }
    std::env::set_var("NO_PROXY", "");
    let rt = Runtime::new().unwrap();
    let (mut app, ctx, storage) = isolated_app(&rt);
    let bytes: &[u8] =
        include_bytes!("../../../wxdata/tests/data/corpus/denver-hail-2017-first-records.ar2");
    let scan = || wxdata::level2::decode_volume(bytes.to_vec()).unwrap();
    let day = NaiveDate::from_ymd_opt(2017, 5, 8).unwrap();
    // 20:00 to 21:55, but for an hour the radar was down, and 21:30, which will not load.
    let name =
        |site: &str, m: usize| format!("{site}20170508_{:02}{:02}05_V06", 20 + m / 60, m % 60);
    let minutes: Vec<usize> = (0..24)
        .map(|i| i * 5)
        .filter(|m| !(20..80).contains(m))
        .collect();
    let volumes = crate::paths::cache_dir().unwrap().join("volumes");
    std::fs::create_dir_all(&volumes).unwrap();
    for m in minutes.iter().filter(|m| **m != 90) {
        std::fs::write(volumes.join(name("KFTG", *m)), bytes).unwrap();
    }
    let listing = |site: &str| -> Vec<Identifier> {
        minutes
            .iter()
            .map(|m| Identifier::new(name(site, *m)))
            .collect()
    };
    let at = |m: usize| minutes.iter().position(|x| *x == m).unwrap();
    app.active = 0;
    let v = &mut app.views[0];
    v.site = Some("KFTG".into());
    v.loaded_site = v.site.clone();
    v.timeline.date = day;
    v.timeline.set_frames(listing("KFTG"), ("KFTG".into(), day));
    v.timeline.following = false;
    v.timeline.playhead = 0;
    let mut rig = Rig { app, ctx, first: 0 };
    let shown = |rig: &Rig| {
        let vol = rig.app.views[0].volume.as_ref();
        vol.map(|v| (v.name.clone(), v.time.format("%H:%M:%S").to_string()))
    };
    rig.wait();

    // A fast scrub there and back across the outage ends on the frame it ends on, with that
    // frame's own time.
    let there_and_back: Vec<usize> = (0..minutes.len()).chain((2..minutes.len()).rev()).collect();
    rig.scrub(&there_and_back, Duration::from_millis(16));
    rig.settle();
    assert_eq!(shown(&rig), Some((name("KFTG", 10), "20:10:05".into())));
    rig.go(at(80));
    rig.wait();
    assert_eq!(
        shown(&rig).unwrap().1,
        "21:20:05",
        "the far side of the outage"
    );

    // A volume from an earlier selection, for this radar: cached, not shown.
    let late = |rig: &Rig, site: &str, m: usize| {
        let sent = rig.app.msg_tx.send(DataMsg::Loaded {
            view: 0,
            site: site.into(),
            name: name(site, m),
            token: 0,
            scan: scan(),
        });
        sent.unwrap();
    };
    rig.app.scan_cache.clear();
    late(&rig, "KFTG", 0);
    rig.tick();
    assert_eq!(shown(&rig).unwrap().0, name("KFTG", 80));
    assert!(rig.app.scan_cache.contains(&name("KFTG", 0)));

    // The one that will not load: the last scan stays up under its own time, the error is said,
    // and it is not hammered. Its place in the listing stays.
    let misses = || {
        let counts = wxdata::stats::snapshot();
        counts
            .iter()
            .find(|c| c.0 == "scan_cache_misses")
            .unwrap()
            .1
    };
    let before = misses();
    rig.go(at(90));
    let t = Instant::now();
    while rig.app.views[0].error.is_none() {
        assert!(t.elapsed().as_secs() < 60, "the failure was never said");
        rig.tick();
    }
    let tried = misses() - before;
    rig.run(Duration::from_millis(1000));
    assert_eq!((tried, misses() - before), (1, 1));
    assert_eq!(shown(&rig).unwrap().0, name("KFTG", 80));
    assert!(!rig.app.views[0].loading);
    assert_eq!(rig.app.views[0].timeline.frames.len(), minutes.len());
    rig.go(at(95));
    rig.wait();
    assert_eq!(rig.app.views[0].error, None, "it was about another volume");

    // A live poll that fails after the pane left live is not about this volume either.
    let failed = DataMsg::Error {
        view: 0,
        site: "KFTG".into(),
        err: "late poll".into(),
    };
    rig.app.msg_tx.send(failed).unwrap();
    rig.tick();
    assert_eq!(rig.app.views[0].error, None);

    // Back to live, with a newer volume on screen: neither a late volume nor the archive's own
    // copy of the newest one listed takes its place.
    let live = "KFTG20170508_220005_V06".to_string();
    let v = &mut rig.app.views[0];
    v.last_poll = Some(Instant::now());
    v.timeline.playhead = at(100);
    rig.app.sync_timeline(0, &rig.ctx, false);
    let v = &mut rig.app.views[0];
    v.timeline.go_head();
    let time = Identifier::new(live.clone()).date_time().unwrap();
    v.show_volume(Arc::new(scan()), live.clone(), time);
    for m in [100, 115] {
        late(&rig, "KFTG", m);
    }
    rig.tick();
    rig.settle();
    assert_eq!(shown(&rig).unwrap().0, live);

    // Another radar: the old one's answer is neither shown nor kept.
    rig.app.scan_cache.clear();
    let v = &mut rig.app.views[0];
    (v.site, v.volume) = (Some("KTLX".into()), None);
    v.loaded_site = v.site.clone();
    v.timeline.set_frames(listing("KTLX"), ("KTLX".into(), day));
    v.timeline.following = false;
    v.timeline.playhead = at(100);
    late(&rig, "KFTG", 100);
    rig.tick();
    assert_eq!(shown(&rig), None);
    assert!(rig.app.scan_cache.is_empty());
    let _ = std::fs::remove_dir_all(&storage);
}

fn row(name: &str, ms: &mut [f64], wire: &mut [f64]) {
    ms.sort_by(f64::total_cmp);
    wire.sort_by(f64::total_cmp);
    println!(
        "{name:<44} {:>7.0} ({:.0}-{:.0}) ms   {:>5.1} MB",
        ms[ms.len() / 2],
        ms[0],
        ms[ms.len() - 1],
        wire[wire.len() / 2]
    );
}

#[test]
#[ignore = "timing: network, a Vulkan adapter and isolated app storage; run alone, in release"]
fn archive_selection_timings() {
    assert_eq!(std::env::var("HOOKECHO_ARCHIVE_TIMING").as_deref(), Ok("1"));
    let var = |k: &str, d: u64| std::env::var(k).ok().map_or(d, |v| v.parse().unwrap());
    let (kbps, reps) = (
        var("HOOKECHO_LINK_KBPS", 0),
        var("HOOKECHO_REPS", 5) as usize,
    );
    let rt = tokio::runtime::Runtime::new().unwrap();
    let upstream = std::env::var("HTTPS_PROXY").ok().filter(|p| !p.is_empty());
    let upstream = upstream.map(|p| {
        let p = p.trim_start_matches("http://").trim_end_matches('/');
        assert!(
            !p.contains('@'),
            "a proxy with a login is not supported here"
        );
        p.to_string()
    });
    std::env::set_var("HTTPS_PROXY", rt.block_on(relay(kbps, upstream)));
    std::env::set_var("NO_PROXY", "");

    let (mut app, ctx, storage) = isolated_app(&rt);

    let day = NaiveDate::from_ymd_opt(2013, 5, 20).unwrap();
    let frames = rt.block_on(level2::list_volumes("KTLX", day)).unwrap();
    let first = frames
        .iter()
        .position(|id| id.name() >= "KTLX20130520_19")
        .unwrap();
    app.active = 0;
    let v = &mut app.views[0];
    v.site = Some("KTLX".into());
    v.loaded_site = v.site.clone();
    v.timeline.date = day;
    v.timeline.set_frames(frames, ("KTLX".into(), day));
    v.timeline.following = false;
    v.timeline.playhead = first;
    let mut rig = Rig { app, ctx, first };
    // The connection, the runtime and the allocator are warm before anything is timed.
    rig.wait();

    println!(
        "link {}, {reps} runs each: median (min-max) to show, median MB received",
        if kbps == 0 {
            "unlimited".into()
        } else {
            format!("{kbps} kB/s")
        }
    );
    let quick = Duration::from_millis(80);
    let forward: Vec<usize> = (0..12).collect();
    let turned: Vec<usize> = (0..8).chain((2..7).rev()).collect();
    let both_ways: [(&str, &[usize]); 3] = [
        ("one jump", &[4]),
        ("12 frames forward, 80 ms each", &forward),
        ("8 forward then 5 back, 80 ms each", &turned),
    ];
    for disk in [true, false] {
        let from = if disk { "network" } else { "disk" };
        for (what, frames) in both_ways {
            let (mut ms, mut wire) = (Vec::new(), Vec::new());
            for _ in 0..reps {
                if !disk {
                    // Every volume in reach on disk, none decoded.
                    for f in 0..15 {
                        rig.go(f);
                        rig.wait();
                    }
                }
                rig.forget(disk);
                let before = WIRE.load(Ordering::Relaxed);
                ms.push(rig.scrub(frames, quick));
                rig.settle();
                wire.push((WIRE.load(Ordering::Relaxed) - before) as f64 / 1e6);
            }
            row(&format!("{from}: {what}"), &mut ms, &mut wire);
        }
    }
    // Reading backwards through an outbreak, a look at each: what prefetch behind is for.
    for (what, step) in [("back", -1isize), ("forward", 1)] {
        let (mut ms, mut wire) = (Vec::new(), Vec::new());
        for _ in 0..reps {
            rig.forget(true);
            let before = WIRE.load(Ordering::Relaxed);
            let mut waited = 0.0;
            for i in 0..6 {
                rig.go((7 + step * i) as usize);
                let w = rig.wait();
                // The first is a cold jump, measured above.
                waited += if i > 0 { w } else { 0.0 };
                rig.run(Duration::from_millis(1500));
            }
            ms.push(waited);
            rig.settle();
            wire.push((WIRE.load(Ordering::Relaxed) - before) as f64 / 1e6);
        }
        let what = format!("network: 5 steps {what}, 1.5 s each, total");
        row(&what, &mut ms, &mut wire);
    }
    // Decoded already.
    let mut ms = Vec::new();
    rig.go(3);
    rig.wait();
    rig.settle();
    for i in 0..reps * 2 {
        rig.go(3 + i % 2);
        ms.push(rig.wait());
    }
    row("memory: one step", &mut ms, &mut [0.0]);
    // A volume the listing names and the bucket does not have.
    let bad = rig.first + 20;
    rig.app.views[0].timeline.frames[bad] = Identifier::new("KTLX20130520_250000_V06.gz".into());
    rig.go(20);
    let misses = || {
        let counts = wxdata::stats::snapshot();
        counts
            .iter()
            .find(|c| c.0 == "scan_cache_misses")
            .unwrap()
            .1
    };
    let before = misses();
    rig.run(Duration::from_secs(5));
    println!(
        "a missing volume asked for in 5 s: {} times",
        misses() - before
    );
    let _ = std::fs::remove_dir_all(&storage);
}

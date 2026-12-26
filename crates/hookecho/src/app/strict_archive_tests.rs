//! Strict linked playback over scans that still have to be loaded: the demand loader and the
//! strict stages at work on the same volumes, through the whole app on a real adapter.
//!
//! Three tests need no network: their proxy takes every connection and never answers, so a
//! download asked for stays on the link until something drops it. `gpu_strict_archive_timings`
//! reads the real bucket through the counting, rate-limited relay of `archive_app_tests`.
//!
//! ```text
//! HOOKECHO_MOORE_DIR=<dir> cargo test --release -p hookecho --lib <one test> -- --ignored --nocapture
//! HOOKECHO_ARCHIVE_TIMING=1 HOOKECHO_LINK_KBPS=2500 HOOKECHO_REPS=3 cargo test --release \
//!   -p hookecho --lib gpu_strict_archive_timings -- --ignored --nocapture
//! ```
use super::*;
use crate::app::archive_app_tests::{relay, WIRE};
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Frames of the listing past the six real ones, which nothing will ever deliver.
const NEVER: usize = 12;

/// A proxy that takes every connection and says nothing.
fn silent_link() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let held: Vec<_> = listener.incoming().collect();
        drop(held);
    });
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        std::env::set_var(key, &addr);
    }
    std::env::set_var("NO_PROXY", "");
}

fn listing(site: &str, real: &[&str]) -> Vec<String> {
    let late = (0..NEVER).map(|i| {
        format!(
            "{site}20130520_{:02}{:02}00_V06.gz",
            21 + i / 12,
            i % 12 * 5
        )
    });
    real.iter().map(|n| n.to_string()).chain(late).collect()
}

/// The rig on a listing of real scans, on disk but not decoded, followed by missing ones.
fn on_disk(linked: bool) -> Rig {
    silent_link();
    let mut rig = Rig::bare(linked);
    let moore = std::path::PathBuf::from(std::env::var("HOOKECHO_MOORE_DIR").unwrap());
    let volumes = crate::paths::cache_dir().unwrap().join("volumes");
    std::fs::create_dir_all(&volumes).unwrap();
    for (pane, site, names) in [(0, "KTLX", &KTLX), (1, "KINX", &KINX)] {
        if pane == 1 && !linked {
            continue;
        }
        for name in names {
            std::fs::copy(moore.join(name), volumes.join(name)).unwrap();
        }
        let all = listing(site, names);
        rig.set_site(
            pane,
            site,
            &all.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
    rig
}

impl Rig {
    fn go(&mut self, frame: usize) {
        self.app.views[0].timeline.playhead = frame;
    }

    fn receiving(&self) -> Vec<String> {
        book(&self.app.archive_loads).receiving()
    }

    fn frame(&self, i: usize) -> String {
        self.app.views[0].timeline.frames[i].name().into()
    }

    fn at(&self) -> String {
        self.app.views[0].timeline.current().unwrap().name().into()
    }
}

/// Scrubbing in strict mode over scans that are not here: the selected one is always on the
/// link, what was passed is off it again, the last whole set stays up and says why, a scan that
/// is here shows at once whatever is still missing, and going live leaves nothing behind.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_strict_archive_scrub_leaves_nothing_on_the_link() {
    let mut rig = on_disk(false);
    rig.open_views();
    rig.app.vol3d.strict = true;
    let from = rig.passes.len();
    for i in [1, 2] {
        rig.go(i);
        rig.until("a scan off the disk", 60, |r| r.lead_settled(KTLX[i]));
    }

    // There, back and there again over missing scans, one a pass.
    let missing: Vec<usize> = (8..18).chain((9..17).rev()).chain(10..16).collect();
    let mut most = 0;
    for f in missing {
        rig.go(f);
        rig.pass();
        let on_link = rig.receiving();
        assert!(
            on_link.contains(&rig.at()),
            "{} waits behind {on_link:?}",
            rig.at()
        );
        most = most.max(on_link.len());
        assert!(rig.lead_settled(KTLX[2]), "the last whole set stays up");
    }
    println!("most volumes on the link in one pass: {most}");
    // The selected one, and at most the two passed last, which are its neighbours again: nothing
    // from the far end of the scrub, and nothing new is started beside it.
    rig.paced_pass();
    let on_link = rig.receiving();
    let near: Vec<String> = (13..16).map(|i| rig.frame(i)).collect();
    assert!(
        on_link.contains(&rig.at()) && on_link.iter().all(|n| near.contains(n)),
        "{on_link:?}"
    );
    let said = rig.app.vol3d.strict_status.clone().unwrap();
    assert!(said.contains("downloading"), "{said}");

    // Paused on it for longer than a set waits for its scans: it says so, and what is up stays.
    rig.until("word of the missing scan", 40, |r| {
        let status = r.app.vol3d.strict_status.as_deref();
        status.is_some_and(|s| s.contains("passed over") && s.contains("did not arrive"))
    });
    assert!(rig.lead_settled(KTLX[2]));

    // A cached neighbour of the set on screen, with that download still hanging.
    rig.go(1);
    rig.until("a scan that is here", 30, |r| r.lead_settled(KTLX[1]));

    // Away and back while the strict worker is on the scan just left.
    rig.go(4);
    rig.until("a build for it", 60, |r| r.app.strict_cancel_ready());
    rig.go(12);
    rig.pass();
    assert!(rig.receiving().contains(&rig.at()), "{:?}", rig.receiving());
    rig.go(3);
    rig.until("the scan reversed to", 60, |r| r.lead_settled(KTLX[3]));
    assert_never_mixed(&rig, from);

    // Live again from a scan that never came.
    rig.go(12);
    rig.pass();
    let left = rig.at();
    rig.app.views[0].last_poll = Some(Instant::now());
    rig.app.views[0].timeline.go_head();
    rig.pass();
    rig.pass();
    assert!(!rig.receiving().contains(&left), "{left} is still loading");
    assert!(rig.app.strict.is_idle(), "a set is still being prepared");
    // It answers now: nobody shows it.
    let bytes = std::fs::read(
        std::path::Path::new(&std::env::var("HOOKECHO_MOORE_DIR").unwrap()).join(KTLX[0]),
    )
    .unwrap();
    let scan = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(wxdata::level2::scan_from_volume_bytes(KTLX[0], bytes))
        .unwrap();
    let late = DataMsg::Loaded {
        view: 0,
        site: "KTLX".into(),
        name: left.clone(),
        token: 0,
        scan,
    };
    rig.app.msg_tx.send(late).unwrap();
    for _ in 0..10 {
        rig.pass();
        let shown = rig.passes.last().unwrap().maps[0].clone();
        assert!(shown.is_none_or(|s| s.0 != left), "a late scan was shown");
    }
    assert_never_mixed(&rig, from);
    println!("{}", rig.trace(from));
}

/// Two radars: both scans of the selected set are asked for, the passed ones of both go, and a
/// set comes up whole or not at all.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_strict_archive_keeps_linked_radars_together() {
    let mut rig = on_disk(true);
    rig.app.vol3d.strict = true;
    let pair = |r: &Rig, i: usize| {
        let names = r
            .passes
            .last()
            .unwrap()
            .maps
            .iter()
            .flatten()
            .map(|m| m.0.clone());
        names.collect::<Vec<_>>() == [KTLX[i], KINX[i]]
    };
    rig.until("the first pair", 60, |r| pair(r, 0));
    let from = rig.passes.len();
    for f in (1..18).chain((3..17).rev()).chain(4..15) {
        rig.go(f);
        rig.pass();
    }
    rig.paced_pass();
    rig.paced_pass();
    let on_link = rig.receiving();
    for view in &rig.app.views {
        let tl = &view.timeline;
        let mine = |n: &&String| n[..4] == *view.site.as_deref().unwrap();
        let mine: Vec<&String> = on_link.iter().filter(mine).collect();
        let near = |n: &String| (tl.playhead - 2..=tl.playhead).any(|i| tl.frames[i].name() == n);
        assert!(
            mine.iter().any(|n| *n == tl.current().unwrap().name()),
            "{on_link:?}"
        );
        assert!(mine.iter().all(|n| near(n)), "{on_link:?}");
    }
    for i in [3, 2, 4] {
        rig.go(i);
        rig.until("a pair that is here", 60, |r| pair(r, i));
    }
    for p in &rig.passes[from..] {
        let names: Vec<&str> = p.maps.iter().flatten().map(|m| m.0.as_str()).collect();
        let whole = (0..6).any(|i| names == [KTLX[i], KINX[i]]);
        assert!(whole, "half a set at {:.2} s: {names:?}", p.at);
    }
    println!("{}", rig.trace(from));
}

/// Playing into a scan that never comes: it is passed over within its bound, the scans past it
/// are not held up by its download, and a pane's own error does not take the set down.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_strict_archive_playback_passes_a_scan_that_never_comes() {
    let mut rig = on_disk(false);
    let hole = KTLX[2];
    let _ = std::fs::remove_file(
        crate::paths::cache_dir()
            .unwrap()
            .join("volumes")
            .join(hole),
    );
    let names = rig.app.views[0].timeline.frames[..6].to_vec();
    rig.app.views[0].timeline.frames = names;
    rig.open_views();
    rig.app.vol3d.strict = true;
    let from = rig.passes.len();
    let t = Instant::now();
    rig.play(4.0);
    rig.until("the scan past the hole", 60, |r| r.lead_settled(KTLX[3]));
    let took = t.elapsed();
    println!("past the hole after {:.1} s", took.as_secs_f64());
    assert!(took >= Duration::from_secs(8), "it was given its time");
    assert_never_mixed(&rig, from);
    assert!(rig.passes[from..]
        .iter()
        .all(|p| p.lead_scans().iter().all(|s| s.0 != hole)));
    println!("{}", rig.trace(from));
}

/// Milliseconds from the last move of the playhead to the selected scan being decoded, and to the
/// whole set being painted; MB on the wire by the time nothing more arrives.
#[test]
#[ignore = "timing: network and a Vulkan adapter; run alone, in release"]
fn gpu_strict_archive_timings() {
    assert_eq!(std::env::var("HOOKECHO_ARCHIVE_TIMING").as_deref(), Ok("1"));
    let var = |k: &str, d: u64| std::env::var(k).ok().map_or(d, |v| v.parse().unwrap());
    let (kbps, reps) = (
        var("HOOKECHO_LINK_KBPS", 0),
        var("HOOKECHO_REPS", 3) as usize,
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
    let views = std::env::var("HOOKECHO_STRICT_VIEWS").unwrap_or("linked".into());
    let linked = views == "linked";
    let mut rig = Rig::bare(linked);
    let day = NaiveDate::from_ymd_opt(2013, 5, 20).unwrap();
    let mut first = 0;
    for (pane, site) in [(0, "KTLX"), (1, "KINX")] {
        if pane == 1 && !linked {
            continue;
        }
        let ids = rt.block_on(level2::list_volumes(site, day)).unwrap();
        let names: Vec<&str> = ids.iter().map(|id| id.name()).collect();
        rig.set_site(pane, site, &names);
        if pane == 0 {
            first = names.iter().position(|n| *n >= "KTLX20130520_19").unwrap();
        }
    }
    rig.go(first);
    if linked {
        rig.until("the first pair", 90, |r| {
            r.passes.last().unwrap().maps.iter().all(Option::is_some)
        });
    } else {
        rig.app.show_3d = true;
        rig.app.xsection_pts = vec![[-97.75, 35.30], [-97.25, 35.36]];
        rig.app.xsection_moment = Moment::Reflectivity;
        rig.until("the first scan", 90, |r| r.app.views[0].volume.is_some());
        let ctx = rig.ctx.clone();
        rig.app.build_xsection(0, &ctx);
        let name = rig.at();
        rig.until("the first set", 90, |r| r.lead_settled(&name));
    }
    rig.app.vol3d.strict = true;
    let settle = |rig: &mut Rig| {
        let mut last = (0, 0);
        let mut since = Instant::now();
        while since.elapsed() < Duration::from_millis(900) {
            rig.paced_pass();
            let now = (WIRE.load(Ordering::Relaxed), rig.app.scan_cache.len());
            if now != last {
                (last, since) = (now, Instant::now());
            }
        }
    };
    let whole = move |r: &Rig| {
        let p = r.passes.last().unwrap();
        if linked {
            (0..2).all(|i| {
                let want = r.app.views[i].timeline.current().unwrap();
                p.maps[i].as_ref().is_some_and(|m| m.0 == want.name())
            })
        } else {
            r.lead_settled(&r.at())
        }
    };
    let wait = |rig: &mut Rig| {
        let t = Instant::now();
        let name = rig.at();
        let mut here = None;
        while !whole(rig) {
            rig.paced_pass();
            if here.is_none() && rig.app.scan_cache.contains(&name) {
                here = Some(t.elapsed().as_secs_f64() * 1e3);
            }
            assert!(
                t.elapsed().as_secs() < 90,
                "{name} never came up: {:?}, on the link {:?}, shown {:?}, wanted {:?}, {:?}",
                rig.app.vol3d.strict_status,
                rig.receiving(),
                rig.passes.last().unwrap().maps,
                rig.app
                    .views
                    .iter()
                    .map(|v| v.timeline.current().map(|id| id.name().to_string()))
                    .collect::<Vec<_>>(),
                rig.app
                    .views
                    .iter()
                    .map(|v| (&v.error, v.loading))
                    .collect::<Vec<_>>(),
            );
        }
        (here.unwrap_or(0.0), t.elapsed().as_secs_f64() * 1e3)
    };
    println!(
        "{views}, link {}, {reps} runs: median (min-max) ms to decoded, to the whole set; MB",
        if kbps == 0 {
            "open".into()
        } else {
            format!("{kbps} kB/s")
        }
    );
    let only = std::env::var("HOOKECHO_ONLY").unwrap_or_default();
    let mut raw: Vec<serde_json::Value> = Vec::new();
    let mut run = |rig: &mut Rig, frames: &[usize], every: Duration, what: &str| {
        if !what.contains(&only) {
            return;
        }
        let (mut here, mut set, mut wire) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..reps {
            // Parked on what is on screen, with nothing decoded, on disk or on the way.
            settle(rig);
            rig.app.scan_cache.clear();
            for v in &mut rig.app.views {
                v.forget_recent();
            }
            let _ = std::fs::remove_dir_all(crate::paths::cache_dir().unwrap().join("volumes"));
            let before = WIRE.load(Ordering::Relaxed);
            book(&rig.app.archive_loads).take_journal();
            let mut stepped = Vec::new();
            let (mut h, mut s) = (0.0, 0.0);
            let steps = every >= Duration::from_secs(1);
            for (i, f) in frames.iter().enumerate() {
                rig.go(first + f);
                let asked = Instant::now();
                if steps || i + 1 == frames.len() {
                    let (a, b) = wait(rig);
                    let names = rig.app.views.iter().filter_map(|v| v.timeline.current());
                    let names: Vec<String> = names.map(|id| id.name().to_string()).collect();
                    stepped.push((asked, b, names));
                    // The jump the steps start from is a cold one, timed on its own.
                    if !steps || i > 0 {
                        (h, s) = (h + a, s + b);
                    }
                }
                let t = Instant::now();
                while i + 1 < frames.len() && t.elapsed() < every {
                    rig.paced_pass();
                }
            }
            settle(rig);
            raw.push(story(
                what,
                &stepped,
                &book(&rig.app.archive_loads).take_journal(),
            ));
            here.push(h);
            set.push(s);
            wire.push((WIRE.load(Ordering::Relaxed) - before) as f64 / 1e6);
            // Somewhere far, so the next run starts from the same place.
            rig.go(first + 30);
            wait(rig);
        }
        let mid = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            (v[v.len() / 2], v[0], v[v.len() - 1])
        };
        let (h, s, w) = (mid(&mut here), mid(&mut set), mid(&mut wire));
        println!(
            "{what:<34} {:>6.0} ({:.0}-{:.0})  {:>6.0} ({:.0}-{:.0})  {:>5.1}",
            h.0, h.1, h.2, s.0, s.1, s.2, w.0
        );
    };
    let quick = Duration::from_millis(80);
    let turned: Vec<usize> = (0..8).chain((2..7).rev()).collect();
    run(&mut rig, &[4], quick, "cold jump");
    run(
        &mut rig,
        &(0..12).collect::<Vec<_>>(),
        quick,
        "12 forward, 80 ms each",
    );
    run(&mut rig, &turned, quick, "8 forward, 5 back, 80 ms each");
    let look = Duration::from_millis(1500);
    run(
        &mut rig,
        &[7, 6, 5, 4, 3, 2],
        look,
        "5 steps back, 1.5 s each, total",
    );
    run(
        &mut rig,
        &[2, 3, 4, 5, 6, 7],
        look,
        "5 steps forward, 1.5 s, total",
    );
    std::fs::write(
        out_dir().join(format!("archive-{views}-{kbps}.json")),
        serde_json::to_string_pretty(&raw).unwrap(),
    )
    .unwrap();
}

/// One run, move by move: for each scan of the set, when its download began, when its bytes were
/// here and when it was decoded, in ms from the move (before it is negative; `null` when it was
/// already held), then when the set was painted. And what was started and thrown away.
fn story(
    what: &str,
    moves: &[(Instant, f64, Vec<String>)],
    journal: &[(Instant, String, &'static str)],
) -> serde_json::Value {
    let ms = |t: Instant, from: Instant| {
        let (a, b) = (
            t.saturating_duration_since(from),
            from.saturating_duration_since(t),
        );
        ((a.as_secs_f64() - b.as_secs_f64()) * 1e3).round()
    };
    let moves: Vec<_> = moves
        .iter()
        .map(|(asked, painted, names)| {
            let scans: Vec<_> = names
                .iter()
                .map(|name| {
                    // The try that ended in a decode: earlier ones were dropped.
                    let end = |what: &str| {
                        let hit = |e: &&(Instant, String, &str)| e.1 == *name && e.2 == what;
                        journal.iter().rfind(hit).map(|e| ms(e.0, *asked))
                    };
                    serde_json::json!({
                        "scan": name,
                        "started": end("started"),
                        "received": end("received"),
                        "decoded": end("decoded"),
                    })
                })
                .collect();
            serde_json::json!({ "scans": scans, "painted": painted.round() })
        })
        .collect();
    let count = |what: &str| journal.iter().filter(|e| e.2 == what).count();
    serde_json::json!({
        "run": what,
        "moves": moves,
        "downloads_started": count("started"),
        "downloads_dropped": count("dropped"),
    })
}

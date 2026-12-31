//! What the Station phone costs while nobody touches it, and what it keeps when Android ends it.
//! See `phone_rig_tests` for how to run these. Counted with `--features profiling`, they also say
//! how often a frame allocates.
use super::*;
use chrono::TimeZone as _;

/// How long egui was told it may sleep after the last frame.
fn sleeps(p: &Phone) -> std::time::Duration {
    let out = p.out.as_ref().unwrap();
    out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

/// The middle and the 95th hundredth of `n` frames, in milliseconds of this computer, with the
/// allocations each where those are counted.
fn cost(p: &mut Phone, n: usize) -> (f64, f64, Option<f64>) {
    #[cfg(feature = "profiling")]
    let count = &crate::profiling::counting_alloc::ALLOCS;
    #[cfg(feature = "profiling")]
    count.swap(0, std::sync::atomic::Ordering::Relaxed);
    let mut ms: Vec<f64> = (0..n)
        .map(|_| {
            let t = wxdata::clock::Instant::now();
            p.frame(Vec::new());
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    #[cfg(feature = "profiling")]
    let each = Some(count.swap(0, std::sync::atomic::Ordering::Relaxed) as f64 / n as f64);
    #[cfg(not(feature = "profiling"))]
    let each = None;
    ms.sort_by(f64::total_cmp);
    (ms[n / 2], ms[n * 95 / 100], each)
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_cost_a_screen_nobody_touches_sleeps() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    super::a11y::scans(&mut p);
    let mut busy = Vec::new();
    let mut look = |p: &mut Phone, what: &str| {
        // Past what opening it animates, and past the service notice's six seconds.
        let t = wxdata::clock::Instant::now();
        while t.elapsed().as_secs_f32() < 7.0 {
            p.rest(5);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let (mid, high, each) = cost(p, 120);
        let mut nap = std::time::Duration::MAX;
        for _ in 0..10 {
            p.rest(1);
            nap = nap.min(sleeps(p));
        }
        println!("{what}: p50 {mid:.2} ms, p95 {high:.2} ms, allocations {each:?}, sleeps {nap:?}");
        if nap < std::time::Duration::from_millis(90) {
            let why = p.rig.ctx.repaint_causes();
            busy.push(format!("{what}: {nap:?} {why:?}"));
        }
    };
    look(&mut p, "map");
    p.activate("Show the map tools");
    look(&mut p, "tools");
    p.back();
    p.activate("Settings, tools, share and help");
    look(&mut p, "menu");
    p.back();
    p.activate("Forecast models and products");
    look(&mut p, "models");
    p.activate("Close workstation windows");
    // A tool's page, in front and then behind another tab.
    p.rig.app.marker_window.open = true;
    p.rest(20);
    look(&mut p, "page in front");
    p.activate("Storms");
    assert!(p.rig.app.marker_window.open);
    look(&mut p, "page behind a tab");
    p.activate("Close workstation windows");
    look(&mut p, "page behind a folded sheet");
    assert!(p.rig.app.marker_window.open);
    assert!(busy.is_empty(), "{busy:#?}");
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_cost_nothing_is_lost_when_android_ends_the_app() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    super::a11y::scans(&mut p);
    p.rest(5);
    let at = Utc.with_ymd_and_hms(2013, 5, 20, 20, 15, 0).unwrap();
    let c = crate::render::mercator::lonlat_to_world(-97.4, 35.2);
    let v = &mut p.rig.app.views[0];
    v.camera.center = (c.0, c.1);
    v.camera.zoom = 9.5;
    v.timeline.following = false;
    v.timeline.playhead = 3;
    p.rest(3);
    // Turned on its side and back: the same map, the same scan.
    let held = |p: &Phone| {
        let v = &p.rig.app.views[0];
        let scan = v.timeline.current().and_then(|f| f.date_time());
        (v.camera.center, v.camera.zoom, scan)
    };
    let before = held(&p);
    assert_eq!(before.2, Some(at));
    p.turn(844.0, 390.0);
    assert_eq!(held(&p), before);
    p.turn(390.0, 844.0);
    assert_eq!(held(&p), before);

    // Left there a second, and gone without a word: no `on_exit`.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    p.rest(3);
    drop(p);
    let again = Rig::bare(false);
    let v = &again.app.views[0];
    assert_eq!(v.site.as_deref(), Some("KTLX"));
    let off = (v.camera.center.0 - c.0).abs() + (v.camera.center.1 - c.1).abs();
    assert!(off < 1e-9 && v.camera.zoom == 9.5, "{:?}", v.camera);
    assert_eq!(v.timeline.seek_target, Some(at));
    assert!(!v.timeline.following, "an old scan is not called live");
}

//! The storm inspector used on a phone over the Moore scans of 2013-05-20.

use super::archive::{archive_feeds, serve, settle, shown};
use super::*;
use crate::storm_scans::Link;

/// At 20:00Z, by eye on the picture: the big storm in the south, and the hook west of the radar.
pub(super) const SOUTH: [f64; 2] = [-97.75, 34.71];
pub(super) const HOOK: [f64; 2] = [-97.62, 35.33];

pub(super) fn moore_event(partner: Option<&str>) -> crate::archive_events::Event {
    let at = |t: &str| t.parse::<DateTime<Utc>>().unwrap().timestamp();
    crate::archive_events::Event {
        name: "Moore".into(),
        site: "KTLX".into(),
        partner: partner.map(Into::into),
        from: at("2013-05-20T19:40:00Z"),
        to: at("2013-05-20T20:25:00Z"),
        at: at("2013-05-20T19:59:41Z"),
        tolerance_min: 5,
        lon: -97.6,
        lat: 35.3,
        zoom: 9.0,
        offline: None,
    }
}

pub(super) fn watch(p: &Phone) -> &crate::storm_scans::Watch {
    let id = p.rig.app.storm_inspector.selected.expect("one is picked");
    p.rig.app.settings.watchlist.get(id).unwrap()
}

pub(super) fn measured(p: &Phone) -> usize {
    watch(p).rows.iter().filter(|r| r.reading.is_some()).count()
}

/// Find `name` in the half sheet, scrolled to, and tap it.
pub(super) fn press(p: &mut Phone, name: &str) {
    let mid = egui::pos2(195.0, 700.0);
    for _ in 0..12 {
        p.scroll(mid, 400.0);
    }
    for _ in 0..60 {
        let at = p.items.iter().find(|i| i.name.contains(name));
        if at.is_some_and(|i| (535.0..780.0).contains(&i.rect.center().y)) {
            return p.tap(name);
        }
        p.scroll(mid, -90.0);
    }
    p.shot("storm-x");
    panic!("{name} is not on the page: {:#?}", p.names());
}

/// Every scan near, downloading what is offered; reading one takes seconds unoptimized.
pub(super) fn read_all(p: &mut Phone) {
    // "8 scans read", not "5 of 8 scans read".
    let done = |p: &Phone| {
        p.items
            .iter()
            .any(|i| i.name.ends_with(" scans read") && !i.name.contains(" of "))
    };
    for _ in 0..12 {
        p.scroll(egui::pos2(195.0, 700.0), 400.0);
    }
    let at = Instant::now();
    while p.hears("scans read") && !done(p) && at.elapsed().as_secs() < 80 {
        if p.hears("Download ") {
            press(p, "Download ");
        }
        p.rest(5);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        at.elapsed().as_secs() < 80,
        "{}",
        p.rig.app.storm_inspector.dump()
    );
}

/// Press the map of the first pane at `ll`.
fn press_map(p: &mut Phone, ll: [f64; 2]) {
    p.rig.app.toasts.clear(); // the feeds the test does not serve
    p.rest(2);
    let r = {
        let app = &p.rig.app;
        crate::app::placed_pane_rects(app.maps_rect, app.views.len(), app.pane_layout)[0]
    };
    let w = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
    let (x, y) = p.rig.app.views[0]
        .camera
        .world_to_screen(w, (r.width(), r.height()));
    p.tap_at(egui::pos2(r.left() + x, r.top() + y));
    p.rest(5);
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_storm_inspected_through_an_archived_event() {
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    serve(&f);
    let ctx = p.rig.ctx.clone();
    p.rig.app.start_replay(moore_event(None), false, &ctx);
    settle(&mut p, "the scan");

    p.tap("Settings, tools, share and help");
    p.rest(5);
    p.tap_row("Storm inspector");
    p.rest(5);
    p.tap("Pick on map");
    p.rest(10);
    press_map(&mut p, SOUTH);
    assert!(p.rig.app.storm_inspector.open && !p.rig.app.storm_inspector.picking);
    // What is on this device is read; the rest waits for a yes.
    p.until("the scan shown", |p| measured(p) >= 1);
    assert!(!watch(&p).fixed);
    p.shot("storm-1-picked");
    read_all(&mut p);
    let rows = watch(&p).rows.clone();
    for r in &rows {
        println!("{} {:?} {:?}", r.volume, r.link, r.reading);
    }
    println!("{:?}", watch(&p).motion());
    assert!(rows.len() == 8 && rows.iter().all(|r| r.link != Link::Missing));
    let m = watch(&p).motion().unwrap();
    assert!((30.0..110.0).contains(&m.toward_deg) && (15.0..90.0).contains(&m.kmh));
    p.shot("storm-2-history");
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    p.rest(10);
    p.scroll(egui::pos2(195.0, 700.0), -480.0);
    p.shot("storm-2-trends");
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Half;
    p.rest(10);

    // A sample opens its scan, there.
    let r = rows.iter().find(|r| r.volume.contains("201229")).unwrap();
    press(&mut p, "3:12 PM");
    settle(&mut p, "that scan");
    assert_eq!(shown(&p, 0).as_deref(), Some("201229"));
    let c = p.rig.app.views[0].camera.center;
    let (lon, lat) = crate::render::mercator::world_to_lonlat(c.0, c.1);
    assert!(crate::geo::great_circle([lon, lat], r.ll).0 < 0.5);
    p.shot("storm-3-sample");

    // The hook is outside its storm's core: which storm is meant is asked, not guessed.
    press(&mut p, "2:59 PM");
    settle(&mut p, "the first scan again");
    p.rig.app.views[0].camera.center = crate::render::mercator::lonlat_to_world(HOOK[0], HOOK[1]);
    press(&mut p, "Pick on map");
    p.rest(10);
    press_map(&mut p, HOOK);
    p.until("the place", |p| measured(p) >= 1);
    assert!(watch(&p).fixed);
    press(&mut p, "Follow the storm");
    p.rest(5);
    read_all(&mut p);
    let rows = &watch(&p).rows;
    let first = &rows[0];
    assert!(
        first.volume.contains("195941"),
        "nothing left of the place: {rows:?}"
    );
    // Not found in one scan, then back, and marked as less sure for it.
    assert_eq!((rows[1].link, rows[2].link), (Link::Missing, Link::Unsure));
    p.shot("storm-4-gap");

    // One that goes for good, and is not replaced.
    let doomed = p
        .rig
        .app
        .storm_inspector
        .doomed()
        .expect("a cell that dies");
    p.rig
        .app
        .apply_palette(crate::app::PaletteAction::SeekTime(doomed.time), &ctx);
    settle(&mut p, "its scan");
    p.rig.app.inspect_storm(doomed.ll, None);
    read_all(&mut p);
    assert!(p.hears("Lost after"), "{:#?}", p.names());
    assert!(p.hears("not that the danger"));
    p.shot("storm-5-lost");

    press(&mut p, "Compare");
    p.rest(5);
    assert!(p.says("Lowest beam km"), "{:#?}", p.texts);
    p.shot("storm-6-compare");
    p.tap("Back to live");
    p.rest(10);
    assert!(!p.rig.app.replaying() && p.rig.app.views[0].timeline.following);

    // Kept for the next start.
    let kept = serde_json::to_string(&p.rig.app.settings).unwrap();
    let back: crate::settings::Settings = serde_json::from_str(&kept).unwrap();
    assert_eq!(back.watchlist.storms.len(), 3);
    assert_eq!(back.watchlist.storms[0].rows.len(), 9);
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_storm_inspected_on_a_desktop() {
    let f = archive_feeds();
    let mut p = Phone::desk(1440.0, 900.0);
    p.draws = true;
    serve(&f);
    let ctx = p.rig.ctx.clone();
    p.rig
        .app
        .start_replay(moore_event(Some("KINX")), false, &ctx);
    settle(&mut p, "the scans");
    p.rig.app.inspect_storm(SOUTH, Some("South of town".into()));
    p.until("the scan shown", |p| measured(p) >= 1);
    p.rest(10);
    assert!(p.says("MEASURED BY THE RADAR") && p.says("OFFICIAL WARNINGS"));
    p.rig.app.toasts.clear();
    p.shot("storm-desk");
}

//! Storms against places, over the Moore scans of 2013-05-20 and the warnings recorded that day
//! (`HOOKECHO_SBW_DIR`: `sbw.py` answers named by their five-minute bucket).

use super::archive::{archive_feeds, serve, settle, shown};
use super::storms::{moore_event, press, read_all, watch, SOUTH};
use super::*;
use crate::storm_impact::Withheld;
use crate::storm_scans::Link;

const MOORE: [f64; 2] = [-97.487, 35.339];

fn recorded_warnings(f: &Feeds) {
    let dir = std::env::var("HOOKECHO_SBW_DIR").expect("HOOKECHO_SBW_DIR");
    for e in std::fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().into_string().unwrap();
        let bucket: i64 = name.trim_end_matches(".json").parse().unwrap();
        let t = DateTime::from_timestamp(bucket * 300, 0).unwrap();
        let at = t.format("sbw.py?ts=2013-05-20T%H%%3A%M").to_string();
        f.on(&at, 200, std::fs::read(e.path()).unwrap());
    }
}

/// What the page would say at each scan of every storm in the first one read.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_impact_survey() {
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    serve(&f);
    recorded_warnings(&f);
    let ctx = p.rig.ctx.clone();
    p.rig.app.start_replay(moore_event(None), false, &ctx);
    settle(&mut p, "the scan");
    p.rig.app.inspect_storm(SOUTH, None);
    p.until("the scan shown", |p| !watch(p).rows.is_empty());
    read_all(&mut p);
    println!("{}", p.rig.app.storm_inspector.survey(MOORE));
}

fn board(p: &Phone) -> crate::app::storm_impact_ui::Board {
    p.rig.app.impact_board(0).expect("a scan is shown")
}

/// Press the first pane's map at `ll`.
fn press_map(p: &mut Phone, ll: [f64; 2]) {
    let app = &p.rig.app;
    let r = crate::app::placed_pane_rects(app.maps_rect, app.views.len(), app.pane_layout)[0];
    let w = crate::render::mercator::lonlat_to_world(ll[0], ll[1]);
    let cam = app.views[0].camera;
    let (x, y) = cam.world_to_screen(w, (r.width(), r.height()));
    p.tap_at(egui::pos2(r.left() + x, r.top() + y));
    p.rest(5);
}

fn at_scan(p: &mut Phone, hms: &str, clock: &str) {
    let t: DateTime<Utc> = format!("2013-05-20T{clock}Z").parse().unwrap();
    let ctx = p.rig.ctx.clone();
    let seek = crate::app::PaletteAction::SeekTime(t.timestamp());
    p.rig.app.apply_palette(seek, &ctx);
    settle(p, "the scan");
    assert_eq!(shown(p, 0).as_deref(), Some(hms));
    // Its own warnings, not the ones of the scan before.
    p.until("the warnings", |p| {
        p.rig.app.warnings_beside_markers().0.is_some()
    });
    p.rest(5);
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR + HOOKECHO_SBW_DIR: run in its own process"]
fn gpu_impact_on_a_phone_through_the_moore_storm() {
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    serve(&f);
    recorded_warnings(&f);
    p.rig.app.settings.markers.push(crate::settings::Marker {
        id: "home".into(),
        name: "Home".into(),
        lat: 35.1,
        lon: -97.3,
        icon: None,
        alert_radius_mi: 20.0,
        video_url: String::new(),
        home: true,
    });
    let ctx = p.rig.ctx.clone();
    p.rig.app.start_replay(moore_event(None), false, &ctx);
    settle(&mut p, "the scan");
    p.tap("Settings, tools, share and help");
    p.rest(5);
    p.tap_row("Storm inspector");
    p.rest(5);
    p.tap("Places");
    p.rest(5);
    p.tap("Home");
    p.rest(5);
    p.tap("Drop a point");
    p.rest(10);
    press_map(&mut p, MOORE);
    assert_eq!(board(&p).places.len(), 2);
    p.rig.app.inspect_storm(SOUTH, None);
    read_all(&mut p);
    at_scan(&mut p, "195941", "19:59:41");
    // Four scans by then; the ones after are not used.
    let b = board(&p);
    let basis = b.storms[0].basis.clone().unwrap();
    assert_eq!((basis.at, basis.scans), (b.at, 4));
    p.shot("impact-1-places");
    p.scroll(egui::pos2(195.0, 700.0), -260.0);
    p.rest(5);
    p.shot("impact-2-timeline");

    // A press on the line opens the scan there; past them all, the one the estimate is from.
    at_scan(&mut p, "201643", "20:16:43");
    for _ in 0..8 {
        if p.items
            .iter()
            .any(|i| i.name.contains("from Home over time") && i.rect.bottom() < 780.0)
        {
            break;
        }
        p.scroll(egui::pos2(195.0, 700.0), -60.0);
        p.rest(3);
    }
    let line = p.find("from Home over time").unwrap().rect;
    p.tap_at(line.left_center() + egui::vec2(12.0, 0.0));
    settle(&mut p, "the first scan");
    assert_eq!(shown(&p, 0).as_deref(), Some("194655"));
    assert_eq!(
        board(&p).storms[0].basis,
        Err(Withheld::Short { scans: 1 }),
        "nothing after it is used"
    );

    // Recorded warnings: one in force at Moore, then run out.
    at_scan(&mut p, "201229", "20:12:29");
    let ends = |p: &Phone| -> Vec<String> {
        let b = board(p);
        let at = b.at;
        let here = b
            .warnings
            .iter()
            .filter(|o| o.expires.is_some_and(|e| e <= at));
        here.map(|o| o.event.clone()).collect()
    };
    println!("{:#?}", board(&p).warnings);
    let tornado = |p: &Phone| {
        let here = board(p).warnings.into_iter();
        here.filter(|o| o.event == "Tornado Warning").count()
    };
    assert!(tornado(&p) == 2 && !ends(&p).iter().any(|e| e == "Tornado Warning"));
    at_scan(&mut p, "201643", "20:16:43");
    println!("{:#?}", board(&p).warnings);
    assert!(ends(&p).iter().any(|e| e == "Tornado Warning"));
    let seen = |p: &Phone, w: &str| {
        let on =
            |i: &super::Item| i.name.contains(w) && (560.0..770.0).contains(&i.rect.center().y);
        p.items.iter().any(on)
    };
    for _ in 0..40 {
        if seen(&p, "EXPIRED") {
            break;
        }
        p.scroll(egui::pos2(195.0, 700.0), -60.0);
        p.rest(3);
    }
    assert!(
        seen(&p, "EXPIRED") && seen(&p, "Recorded: "),
        "{:#?}",
        p.names()
    );
    p.shot("impact-3-expired");

    // One set by hand, and back.
    press(&mut p, "Set the motion by hand");
    p.rest(5);
    let id = watch(&p).id;
    p.rig.app.settings.watchlist.get_mut(id).unwrap().by_hand = Some(crate::storm_impact::ByHand {
        toward_deg: 20.0,
        kmh: 70.0,
        at: board(&p).at,
    });
    p.rest(5);
    assert!(board(&p).storms[0].basis.as_ref().unwrap().by_hand);
    press(&mut p, "Use the observed motion");
    assert!(watch(&p).by_hand.is_none());

    // A storm that dies: missing first, lost once it cannot come back.
    let doomed = p.rig.app.storm_inspector.doomed().unwrap();
    let from = DateTime::from_timestamp(doomed.time, 0).unwrap();
    let ctx = p.rig.ctx.clone();
    let seek = crate::app::PaletteAction::SeekTime(doomed.time);
    p.rig.app.apply_palette(seek, &ctx);
    settle(&mut p, "its scan");
    p.rig
        .app
        .inspect_storm(doomed.ll, Some("Short-lived".into()));
    read_all(&mut p);
    println!("dies after {from}: {:?}", watch(&p).rows.len());
    at_scan(&mut p, "202058", "20:20:58");
    let last = board(&p).storms.pop().unwrap().basis.unwrap_err();
    assert!(
        matches!(last, Withheld::Lost { .. } | Withheld::Gap { .. }),
        "{last:?}"
    );
    assert!(watch(&p).rows.iter().any(|r| r.link == Link::Missing));
    p.shot("impact-4-lost");

    press(&mut p, "Share this summary");
    assert!(p.hears("Summary copied"));
    // Nothing recorded went out as if it were live.
    assert!(p.rig.app.warning_banners.is_empty());

    let kept = serde_json::to_string(&p.rig.app.settings).unwrap();
    let back: crate::settings::Settings = serde_json::from_str(&kept).unwrap();
    assert_eq!(back.impact.places, ["home"]);
    assert!(!kept.contains("Point 1"), "a dropped point is for now only");
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR + HOOKECHO_SBW_DIR: run in its own process"]
fn gpu_impact_on_a_desktop() {
    let f = archive_feeds();
    let mut p = Phone::desk(1440.0, 900.0);
    p.draws = true;
    serve(&f);
    recorded_warnings(&f);
    let ctx = p.rig.ctx.clone();
    p.rig.app.start_replay(moore_event(None), false, &ctx);
    settle(&mut p, "the scans");
    p.rig.app.inspect_storm(SOUTH, None);
    p.rest(5);
    p.tap("Places");
    p.rest(5);
    p.rig.app.impact_drop([-97.35, 34.85]);
    p.until("the table", |p| !p.rig.app.active_storm_cells().is_empty());
    p.tap("Follow the nearest storms");
    p.rest(5);
    assert!(p.rig.app.settings.watchlist.storms.len() > 1);
    p.rig
        .app
        .storm_act(crate::app::storm_inspector::Act::Fetch(true), None, &ctx);
    p.until_long("the scans read", 90, |p| {
        let n = |w: &crate::storm_scans::Watch| w.rows.len() >= 8;
        p.rig.app.settings.watchlist.storms.iter().any(n)
    });
    p.rig.app.toasts.clear();
    p.rest(10);
    assert!(board(&p).storms.iter().any(|s| s.basis.is_ok()));
    p.shot("impact-desk");
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR + HOOKECHO_SBW_DIR: run in its own process"]
fn gpu_impact_outlines_past_and_split() {
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    serve(&f);
    recorded_warnings(&f);
    let ctx = p.rig.ctx.clone();
    p.rig.app.start_replay(moore_event(None), false, &ctx);
    settle(&mut p, "the scan");
    p.rig.app.inspect_storm(SOUTH, None);
    read_all(&mut p);
    at_scan(&mut p, "201229", "20:12:29");
    p.rig.app.impact_drop(MOORE);
    press(&mut p, "Places");
    p.rig.app.views[0].camera = crate::render::mercator::Camera::at_lonlat(-97.5, 34.75, 9.3);
    p.rest(8);
    let b = board(&p);
    let core = b.storms[0].basis.clone().unwrap();
    assert!(core.outline.threshold_dbz == 45.0 && core.outline.area_km2 > 100.0);
    // What the page says of the edge is the nearest gate of the sweep itself.
    let said = core.outline.near(core.outline.plane(MOORE));
    let by_hand = nearest_gate(&p, MOORE, core.ll);
    println!("edge {} by the gates {by_hand}", said.km);
    assert!((said.km - by_hand).abs() < 0.6);
    p.shot("outline-1-now");
    p.scroll(egui::pos2(195.0, 700.0), -200.0);
    p.rest(5);
    let told = p.says("The measured edge of its core is") || p.says("Its core is over");
    assert!(told, "{:#?}", p.texts);

    press(&mut p, "Scan before");
    p.rest(5);
    let past = p.rig.app.storm_inspector.impact.past.unwrap();
    assert!(
        past < board(&p).at,
        "an earlier scan, with the one shown kept"
    );
    assert_eq!(shown(&p, 0).as_deref(), Some("201229"));
    assert!(p.says("45 dBZ and over on the 0.5"), "{:#?}", p.texts);
    p.shot("outline-2-past");
    // A finger that scrolls over the marks picks none of them.
    let strip = p.find("Scan whose outline is shown").unwrap().rect;
    p.scroll(strip.center(), -60.0);
    p.rest(3);
    assert_eq!(p.rig.app.storm_inspector.impact.past, Some(past));
    let strip = p.find("Scan whose outline is shown").unwrap().rect;
    p.tap_at(strip.left_center() + egui::vec2(6.0, 0.0));
    p.rest(3);
    let first = watch(&p).rows[0].time;
    assert_eq!(p.rig.app.storm_inspector.impact.past, Some(first));
    press(&mut p, "Back to the scan shown");
    press(&mut p, "Scan before");
    press(&mut p, "Open that scan");
    settle(&mut p, "that scan");
    assert_eq!(shown(&p, 0).as_deref(), Some("200811"));

    // A core that split in like halves: the user says which.
    let (seed, split) = p.rig.app.storm_inspector.split().expect("one splits");
    p.rig.app.settings.watchlist.storms.clear();
    let ctx = p.rig.ctx.clone();
    let seek = crate::app::PaletteAction::SeekTime(seed.time);
    p.rig.app.apply_palette(seek, &ctx);
    settle(&mut p, "its scan");
    p.rig.app.inspect_storm(seed.ll, Some("Splits".into()));
    read_all(&mut p);
    let clock = DateTime::from_timestamp(split.time, 0).unwrap();
    let t = clock.format("%H%M%S").to_string();
    at_scan(&mut p, &t, &clock.format("%H:%M:%S").to_string());
    let why = board(&p).storms[0].basis.clone().unwrap_err();
    assert!(
        matches!(why, Withheld::Unsure { .. } | Withheld::Parted { .. }),
        "{why:?}"
    );
    let ll = split.cores[1].ll;
    p.rig.app.views[0].camera =
        crate::render::mercator::Camera::at_lonlat(ll[0], ll[1] - 0.06, 10.0);
    p.rest(8);
    if !p.says("more than one core") {
        press(&mut p, "Places");
        p.rest(5);
    }
    assert!(p.says("more than one core"), "{:#?}", p.texts);
    assert_eq!(p.rig.app.storm_inspector.impact.past, None);
    p.shot("outline-3-split");
    press(&mut p, "B: ");
    p.rest(8);
    let w = watch(&p);
    assert_eq!(w.seeds.len(), 2);
    let row = w.at(split.time, 0).unwrap();
    assert_eq!((row.ll, row.link), (ll, Link::Picked));
    let path = p.rig.app.storm_inspector.path(w.id).unwrap();
    assert!(path.choices.iter().all(|c| c.time != split.time));
    p.shot("outline-4-chosen");
}

/// From `place` to the nearest gate of 45 dBZ or more that belongs to the core around `core`,
/// from the decoded sweep, by another way than the outline: the gates flooded on a grid.
fn nearest_gate(p: &Phone, place: [f64; 2], core: [f64; 2]) -> f64 {
    let scan = &p.rig.app.views[0].volume.as_ref().unwrap().scan;
    let s = wxdata::level2::bin_scan(scan, wxdata::level2::Moment::Reflectivity, 0).unwrap();
    let radar = [f64::from(s.radar_lon), f64::from(s.radar_lat)];
    let strong = |i: usize| {
        let v = s.data[i];
        v >= 2 && s.value_min + (f32::from(v) - 2.0) / 253.0 * (s.value_max - s.value_min) >= 45.0
    };
    let ll = |i: usize| {
        let (row, g) = (i / s.gate_count, i % s.gate_count);
        let km = f64::from(s.first_gate_km + g as f32 * s.gate_interval_km);
        let az = (row as f64 + 0.5) * 360.0 / s.az_bins as f64;
        crate::geo::destination_point(radar, az, km)
    };
    let km = |i: usize, to: [f64; 2]| crate::geo::great_circle(ll(i), to).0;
    let all: Vec<usize> = (0..s.data.len()).filter(|&i| strong(i)).collect();
    // The strong gate nearest the middle, and what hangs together with it.
    let first = all
        .iter()
        .copied()
        .min_by(|a, b| km(*a, core).total_cmp(&km(*b, core)));
    let mut group = std::collections::BTreeSet::from([first.unwrap()]);
    let mut edge = vec![first.unwrap()];
    while let Some(i) = edge.pop() {
        let (n, all) = (s.gate_count, s.data.len());
        for j in [(i + n) % all, (i + all - n) % all, i + 1, i.wrapping_sub(1)] {
            if j < all && strong(j) && group.insert(j) {
                edge.push(j);
            }
        }
    }
    group.iter().map(|&i| km(i, place)).fold(f64::MAX, f64::min)
}

//! Whether everything on the Station phone can be reached without good eyes, a steady finger or a
//! drag: sizes, what a menu leaves to be read, tools by points, larger text, less motion.
//! See `phone_rig_tests` for how to run these.
use super::a11y::stops;
use super::*;

/// Sizes in points, with the zoom that makes a phone that size: 1.3 and 1.6 are larger text.
const PHONES: [(f32, f32, f32); 6] = [
    (320.0, 568.0, 1.0),
    (390.0, 844.0, 1.0),
    (480.0, 960.0, 1.0),
    (844.0, 390.0, 1.0),
    (300.0, 649.0, 1.3),
    (244.0, 528.0, 1.6),
];

/// What a finger would miss: anything pressed that is under 48 of the phone's own points across.
/// The map's own handles are not among them, and a word beside a box counts with the box.
fn small(p: &Phone, zoom: f32, what: &str) -> Vec<String> {
    let least = 48.0 / zoom - 0.6;
    stops(p)
        .iter()
        .filter(|i| p.screen().contains_rect(i.rect))
        .filter(|i| i.rect.height() < least || i.rect.width() < least)
        .map(|i| {
            let s = i.rect.size();
            format!("{what} {}: {:?} {:.0}x{:.0}", p.size.x, i.name, s.x, s.y)
        })
        .collect()
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_reach_every_control_is_a_fingers_size() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    super::a11y::scans(&mut p);
    let mut bad = Vec::new();
    for (w, h, zoom) in PHONES {
        p.turn(w, h);
        p.rest(5);
        bad.extend(small(&p, zoom, "rest"));
        p.activate("Show the map tools");
        bad.extend(small(&p, zoom, "tools"));
        p.activate("What a press on the map does: Explore the map");
        p.activate("Move or zoom the map");
        bad.extend(small(&p, zoom, "tool menu"));
        p.back();
        p.activate("Display: smoothing, colours, overlays, map");
        bad.extend(small(&p, zoom, "display"));
        p.back();
        p.back();
        p.activate("Settings, tools, share and help");
        bad.extend(small(&p, zoom, "menu"));
        p.back();
        p.activate("radar, product and tilt");
        bad.extend(small(&p, zoom, "view"));
        p.back();
        p.activate("timeline controls");
        bad.extend(small(&p, zoom, "timeline"));
        p.back();
        p.rest(5);
        p.activate("Forecast models and products");
        p.rest(20);
        if p.hears("Pick the product") {
            p.activate("Pick the product");
            bad.extend(small(&p, zoom, "models"));
            p.back();
        }
        p.back();
        p.rest(20);
    }
    assert!(bad.is_empty(), "{} of them: {bad:#?}", bad.len());
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_reach_nothing_behind_a_menu_is_read() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    super::a11y::scans(&mut p);
    p.rest(5);
    // The finger's part of the slider is the whole row, not only the line it is drawn on.
    let head = |p: &Phone| p.rig.app.views[0].timeline.playhead;
    p.tap("timeline controls");
    let r = p.find("Timeline").unwrap().rect;
    let y = r.top() + 4.0;
    p.drag(
        egui::pos2(r.right() - 6.0, y),
        egui::pos2(r.left() + 4.0, y),
        6,
    );
    assert_eq!(head(&p), 0);
    p.back();
    p.rest(5);
    let behind = "Show the map tools";
    let menu = "Settings, tools, share and help";
    assert!(p.hears(behind));
    // By keyboard: the focus goes into the menu, stays there all the way round, and comes back.
    p.activate(menu);
    p.rest(3);
    assert!(!p.hears(behind), "{:#?}", p.names());
    assert!(!p.names().iter().any(|n| n.starts_with("Map.")));
    let inside: Vec<_> = stops(&p).iter().map(|i| i.id).collect();
    assert!(inside.len() > 3);
    for _ in 0..inside.len() + 3 {
        assert!(
            p.focus.is_some_and(|f| inside.contains(&f)),
            "{:?}",
            p.focus
        );
        p.key(egui::Key::Tab);
        p.rest(2);
    }
    // A new warning is read whatever is open.
    p.rig
        .app
        .banner("Tornado Warning".into(), "Cleveland".into());
    p.rest(3);
    assert!(p.hears("New Tornado Warning"));
    p.back();
    p.rest(4);
    assert!(p.hears(behind));
    let on = p.items.iter().find(|i| Some(i.id) == p.focus);
    assert_eq!(on.map(|i| i.name.as_str()), Some(menu));

    // A window the rest waits for, and its own way out.
    p.rig.app.zone_naming = Some((vec![[-97.0, 35.0]; 3], "Home".into()));
    p.rest(4);
    assert!(!p.hears(behind) && p.hears("Save") && p.hears("Cancel"));
    p.activate("Cancel");
    p.rest(3);
    assert!(p.rig.app.zone_naming.is_none() && p.hears(behind));
    p.rig.app.toast(
        ToastKind::Error,
        "Weather alerts unavailable \u{2014} test timeout",
    );
    p.rig.app.service_details = true;
    p.rest(4);
    assert!(!p.hears(behind) && p.hears("Copy details"));
    assert!(
        p.names().iter().any(|n| n.contains("Close")),
        "{:#?}",
        p.names()
    );
    p.back();
    p.rest(3);
    assert!(p.hears(behind));
}

/// What an armed tool says is under the pill, on the screen, and said once.
fn clear_words(p: &Phone) {
    let area = |id| p.rig.ctx.memory(|m| m.area_rect(egui::Id::new(id)));
    let words = area("m_toolhint").expect("the tool's words");
    let pill = area("phone_pill").unwrap();
    assert!(!words.intersects(pill), "{words} over {pill}");
    assert!(p.screen().contains_rect(words), "{words}");
    assert!(!p.texts.iter().any(|t| t.contains("Esc cancels")));
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_reach_drawing_zones_and_motion_need_no_drag() {
    let _f = Feeds::start();
    for (w, h) in [
        (320.0, 568.0),
        (390.0, 844.0),
        (844.0, 390.0),
        (244.0, 528.0),
    ] {
        let mut p = Phone::new(w, h);
        p.draws = true;
        p.rest(5);
        let go = |p: &mut Phone, lon: f64, lat: f64| {
            let c = crate::render::mercator::lonlat_to_world(lon, lat);
            p.rig.app.views[0].camera.center = (c.0, c.1);
            p.rest(2);
        };
        let near = |a: [f64; 2], lon: f64, lat: f64| {
            assert!(
                (a[0] - lon).abs() < 1e-6 && (a[1] - lat).abs() < 1e-6,
                "{a:?}"
            );
        };

        p.rig.app.tool = MapTool::Draw;
        p.rest(5);
        p.shot(&format!("reach-draw-{w}x{h}"));
        for i in stops(&p)
            .iter()
            .filter(|i| i.name.contains("the middle of the map"))
        {
            assert!(p.screen().contains_rect(i.rect), "{w}: {}", i.rect);
        }
        assert!(p.hears("Red line"));
        clear_words(&p);
        for (lon, lat) in [(-97.6, 35.2), (-97.4, 35.3), (-97.2, 35.4)] {
            go(&mut p, lon, lat);
            p.activate("Add a point at the middle of the map");
        }
        assert!(p.hears("3 in this line"));
        assert_eq!(p.rig.app.strokes.len(), 1, "one line, not three");
        near(p.rig.app.strokes[0].points[2], -97.2, 35.4);
        p.activate("Take back the last one");
        assert_eq!(p.rig.app.strokes[0].points.len(), 2);
        p.activate("Finish the line");
        p.activate("Add a point at the middle of the map");
        assert_eq!(p.rig.app.strokes.len(), 2);
        p.activate("Put the tool away");
        assert_eq!(p.rig.app.strokes.len(), 1, "a lone point is not kept");
        assert_eq!(p.rig.app.tool, MapTool::Interrogate);
        assert!(!p.hears("Put the tool away"));

        p.rig.app.tool = MapTool::AlertZone;
        p.rest(5);
        for (i, (lon, lat)) in [(-97.6, 35.2), (-97.2, 35.2), (-97.4, 35.5)]
            .into_iter()
            .enumerate()
        {
            let done = p.find("Close the zone and name it");
            assert!(done.is_none_or(|b| b.node.is_disabled()), "{i} corners");
            go(&mut p, lon, lat);
            p.activate("Add a corner at the middle of the map");
        }
        p.shot(&format!("reach-zone-{w}x{h}"));
        p.activate("Close the zone and name it");
        let (ring, _) = p.rig.app.zone_naming.as_ref().expect("asks for its name");
        assert_eq!(ring.len(), 3);
        p.activate("Save");
        assert!(p.rig.app.zone_naming.is_none());

        p.rig.app.tool = MapTool::StormTrack;
        p.rest(5);
        go(&mut p, -97.6, 35.2);
        p.activate("The storm is at the middle of the map");
        go(&mut p, -97.0, 35.2);
        p.activate("In an hour it is at the middle of the map");
        let t = p.rig.app.storm_tracks.tracks.last().expect("a track");
        near(t.origin, -97.6, 35.2);
        assert!((t.speed_kmh - 54.5).abs() < 1.5, "{}", t.speed_kmh);
        assert!((t.bearing_deg - 90.0).abs() < 1.0, "{}", t.bearing_deg);
        p.rest(3);
        p.shot(&format!("reach-motion-{w}x{h}"));
        clear_words(&p);
        let area = |id| p.rig.ctx.memory(|m| m.area_rect(egui::Id::new(id)));
        if let Some(card) = area("storm_track_card") {
            let bar = area("point_tool").unwrap();
            assert!(!card.intersects(bar), "{w}x{h}: {card} over {bar}");
        }
    }
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_reach_the_phones_text_size_and_stillness_are_followed() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    p.rest(5);
    let ctx = p.rig.ctx.clone();
    assert_eq!(ctx.zoom_factor(), 1.0);
    crate::ui::text_size::set_system(&ctx, 1.3);
    p.rest(4);
    assert!(
        (ctx.zoom_factor() - 1.3).abs() < 1e-3,
        "{}",
        ctx.zoom_factor()
    );
    assert_eq!(
        p.rig.app.settings.ui_scale, 1.0,
        "not saved as the app's own"
    );
    p.rig.app.settings.ui_scale = 1.3;
    p.rest(4);
    assert!((ctx.zoom_factor() - 1.3).abs() < 1e-3, "once, not twice");
    crate::ui::text_size::set_system(&ctx, 1.0);
    p.rig.app.settings.ui_scale = 1.0;
    p.rest(4);
    assert_eq!(ctx.zoom_factor(), 1.0);

    let time = |p: &Phone| p.rig.ctx.style_of(p.rig.ctx.theme()).animation_time;
    p.rig.app.settings.reduce_motion = false;
    p.rest(2);
    // The rig's own frames may be slow enough for the guard, which stops motion as well.
    assert_eq!(time(&p) == 0.0, crate::ui::motion::reduced());
    p.rig.app.settings.reduce_motion = true;
    p.rest(2);
    assert_eq!(time(&p), 0.0);
}

/// "My location" says what the map was centred on: here, where you were and when, or the place set
/// by hand, and why there is nothing newer.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_reach_my_location_owns_up_to_an_old_position() {
    use crate::gps::{Fix, Report};
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    let (tx, rx) = std::sync::mpsc::channel();
    p.rig.app.gps_rx = Some(rx);
    let asked = |p: &mut Phone| {
        p.rest(2);
        p.rig.app.toasts.clear();
        p.activate("Center on my location");
        p.texts
            .iter()
            .find(|t| t.contains("location") && (t.contains("enter") || t.contains("not known")))
            .cloned()
            .unwrap_or_else(|| panic!("{:#?}", p.texts))
    };
    let fix = |ago: i64| {
        let at = crate::share::now() - ago;
        let (lon, lat) = (-97.0 - ago as f64 / 1e5, 35.0);
        tx.send(Report::Fix(Fix { lon, lat, at })).unwrap();
        crate::render::mercator::lonlat_to_world(lon, lat)
    };
    let middle = |p: &Phone| p.rig.app.views[0].camera.center;

    let there = fix(600);
    assert_eq!(asked(&mut p), "Map centered on your location, 10 min ago");
    let off = middle(&p);
    assert!((off.0 - there.0).abs() + (off.1 - there.1).abs() < 1e-9);
    p.shot("my-location-old");
    assert_eq!(p.rig.app.here_now(), None, "ten minutes ago is not now");
    fix(0);
    assert_eq!(asked(&mut p), "Map centered on your location");
    assert!(p.rig.app.here_now().is_some());
    tx.send(Report::Denied).unwrap();
    let said = asked(&mut p);
    assert!(
        said.starts_with("Map centered on your location, ")
            && said.ends_with(" s ago: location is not allowed"),
        "{said}"
    );
    p.rig.app.chase_pos = Some((-90.0, 40.0));
    let said = asked(&mut p);
    assert_eq!(
        said,
        "Map centered on the place you set: location is not allowed"
    );
    p.rig.app.chase_pos = None;
    let said = asked(&mut p);
    assert_eq!(said, "Your location is not known: location is not allowed");
}

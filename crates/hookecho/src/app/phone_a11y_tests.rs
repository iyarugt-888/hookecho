//! What a screen reader, a switch or a keyboard is given on the Station phone.
//! See `phone_rig_tests` for how to run these.
use super::*;
use egui::accesskit::{Live, Toggled};

pub(super) fn stops(p: &Phone) -> Vec<&Item> {
    p.items
        .iter()
        .filter(|i| i.clickable() || i.role == Role::Slider)
        .collect()
}

fn glyph(s: &str) -> bool {
    s.chars().any(|c| ('\u{e000}'..='\u{f8ff}').contains(&c))
}

/// What is wrong with the stops on screen: no name, a glyph read out, or cut off by an edge.
pub(super) fn faults(p: &Phone, what: &str) -> Vec<String> {
    let [l, t, r, b] = p.insets;
    let safe = egui::Rect::from_min_max(egui::pos2(l, t), egui::pos2(p.size.x - r, p.size.y - b))
        .expand(1.0);
    let mut out = Vec::new();
    for i in stops(p) {
        let why = if i.name.trim().is_empty() && i.node.value().is_none() {
            "no name"
        } else if glyph(&i.name) {
            "a glyph in its name"
        } else if i.rect.left() < safe.left() || i.rect.right() > safe.right() {
            "past the side"
        } else {
            continue;
        };
        out.push(format!(
            "{} {}x{}: {why}: {:?} {:?} {:?}",
            what, p.size.x, p.size.y, i.role, i.name, i.rect
        ));
    }
    out
}

fn is_on(p: &Phone, name: &str) -> Option<bool> {
    p.find(name)?.node.toggled().map(|t| t == Toggled::True)
}

/// Twelve scans, five minutes apart, the last one shown.
pub(super) fn scans(p: &mut Phone) {
    let day = chrono::NaiveDate::from_ymd_opt(2013, 5, 20).unwrap();
    let frames = (0..12)
        .map(|i| {
            wxdata::level2::Identifier::new(format!(
                "KTLX20130520_{:02}{:02}00_V06",
                20 + i / 12,
                i * 5
            ))
        })
        .collect();
    let tl = &mut p.rig.app.views[0].timeline;
    tl.set_frames(frames, ("KTLX".into(), day));
    tl.playhead = 11;
}

fn warning(event: &str) -> wxdata::overlay::AlertInfo {
    wxdata::overlay::AlertInfo {
        id: event.into(),
        event: event.into(),
        headline: "TORNADO EMERGENCY for Moore".into(),
        area: "Cleveland; McClain".into(),
        description: "A large tornado is on the ground.".into(),
        instruction: "Take cover now.".into(),
        expires: Some(Utc::now() + chrono::Duration::minutes(30)),
        max_hail_in: Some(1.75),
        max_wind: None,
        tornado_detection: Some("OBSERVED".into()),
        damage_threat: Some("CATASTROPHIC".into()),
        source: None,
        motion: None,
        vtec: None,
        issued: None,
        effective: None,
    }
}

pub(super) const SIZES: [(f32, f32, [f32; 4]); 8] = [
    (320.0, 568.0, [0.0, 20.0, 0.0, 0.0]),
    (360.0, 640.0, [0.0, 24.0, 0.0, 48.0]),
    (390.0, 844.0, [0.0, 47.0, 0.0, 34.0]),
    (480.0, 960.0, [0.0, 30.0, 0.0, 20.0]),
    // On its side, a cutout first on the one hand and then on the other.
    (640.0, 320.0, [0.0, 0.0, 0.0, 20.0]),
    (844.0, 390.0, [47.0, 0.0, 47.0, 21.0]),
    // The app's own text size at 1.3 and 1.6 on a 390-point phone.
    (300.0, 649.0, [0.0, 36.0, 0.0, 26.0]),
    (244.0, 528.0, [0.0, 29.0, 0.0, 21.0]),
];

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_a11y_every_stop_has_a_name_and_a_place() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    scans(&mut p);
    let mut bad = Vec::new();
    let mut seen = 0;
    for (w, h, insets) in SIZES {
        p.insets = insets;
        p.turn(w, h);
        // At rest: one row, 48 points high, nothing in it cut, and no two controls alike.
        let row: Vec<_> = stops(&p)
            .into_iter()
            .filter(|i| i.rect.top() >= h - insets[3] - 49.0)
            .map(|i| (i.name.clone(), i.rect))
            .collect();
        assert_eq!(row.len(), 5, "{w}: {row:#?}");
        assert!(
            row.iter()
                .all(|(_, r)| r.height() == 48.0 && r.width() >= 47.0),
            "{w}: {row:#?}"
        );
        let mut names: Vec<_> = stops(&p).iter().map(|i| i.name.clone()).collect();
        let all = names.len();
        names.sort();
        let twice: Vec<_> = names
            .windows(2)
            .filter(|n| n[0] == n[1])
            .map(|n| n[0].clone())
            .collect();
        names.dedup();
        assert_eq!(names.len(), all, "{w}: two stops with one name: {twice:?}");
        for name in [
            "Show the map tools",
            "Open workstation windows",
            "Center on my location",
        ] {
            assert!(p.find(name).is_some(), "{w}: {name}");
        }
        let mut look = |p: &Phone, what: &str| {
            seen += stops(p).len();
            bad.extend(faults(p, what));
        };
        look(&p, "rest");
        p.activate("Show the map tools");
        look(&p, "tools");
        p.activate("What a press on the map does: Explore the map");
        look(&p, "tool menu");
        p.back();
        p.activate("Display: smoothing, colours, overlays, map");
        look(&p, "display");
        p.back();
        p.back();
        assert!(
            p.find("Show the map tools").is_some(),
            "{w}: Back puts the tools away"
        );
        p.activate("Settings, tools, share and help");
        look(&p, "menu");
        p.back();
        p.activate("radar, product and tilt");
        look(&p, "view");
        p.back();
        p.activate("timeline controls");
        p.activate("Archive, speed and model controls");
        look(&p, "playback");
        p.back();
        p.activate("Open workstation windows");
        p.rest(20);
        for tab in ["Inspector", "Storms", "Alerts"] {
            p.activate(tab);
            p.rest(20);
            look(&p, tab);
        }
        p.back();
        p.rest(20);
        assert!(
            p.find("Open workstation windows").is_some(),
            "{w}: Back folds the panel"
        );
    }
    println!("{seen} stops looked at, {} faults", bad.len());
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_a11y_everything_a_finger_drags_a_switch_can_press() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    scans(&mut p);
    p.rest(5);
    let head = |p: &Phone| p.rig.app.views[0].timeline.playhead;

    // With a finger the row of controls goes away by itself; under a switch it waits.
    p.tap("timeline controls");
    assert!(p.find("Previous frame").is_some());
    p.rest(4 * 30);
    assert!(
        p.find("Previous frame").is_none(),
        "3 s after the last touch"
    );
    p.activate("timeline controls");
    p.rest(60 * 30);
    assert!(p.find("Previous frame").is_some(), "a minute later");
    assert_eq!(is_on(&p, "timeline controls"), Some(true));

    p.activate("Previous frame");
    assert_eq!(head(&p), 10);
    let track = p.find("Timeline").unwrap();
    assert_eq!(track.role, Role::Slider);
    assert!(
        track.node.value().unwrap().contains("frame 11 of"),
        "{:?}",
        track.node.value()
    );
    p.act("Timeline", egui::accesskit::Action::Decrement);
    assert_eq!(head(&p), 9, "one step of the slider is one frame");
    p.activate("Archive, speed and model controls");
    p.act("Track of frames", egui::accesskit::Action::Increment);
    assert_eq!(head(&p), 10);
    p.shot("a11y-playback");
    p.back();

    // The panel's third height, which only a drag reached.
    let sheet = |p: &Phone| p.rig.app.dock.sheet;
    p.activate("Open workstation windows");
    p.rest(20);
    p.activate("Make the panel taller");
    p.rest(20);
    assert_eq!(sheet(&p), crate::app::chrome::Sheet::Full);
    p.activate("Make the panel shorter");
    p.rest(20);
    assert_eq!(sheet(&p), crate::app::chrome::Sheet::Half);
    p.activate("Close workstation windows");
    p.rest(20);
    assert_eq!(sheet(&p), crate::app::chrome::Sheet::Peek);

    // The map: moved, brought nearer, and pressed in its middle.
    p.activate("Show the map tools");
    p.activate("What a press on the map does: Explore the map");
    let cam = p.rig.app.views[0].camera;
    p.activate("Move or zoom the map");
    p.activate("Zoom in");
    p.activate("North");
    p.shot("a11y-move");
    let now = p.rig.app.views[0].camera;
    assert!((now.zoom - cam.zoom - 1.0).abs() < 1e-6 && now.center.1 < cam.center.1);
    p.activate("Inspect a radar gate");
    assert_eq!(
        p.rig.app.tool,
        MapTool::GateInspector,
        "and the menu is shut"
    );
    assert!(p.find("Zoom in").is_none());
    p.rig.app.tool = MapTool::Marker;
    p.rest(2);
    let pins = p.rig.app.settings.markers.len();
    p.activate("Map. KTLX");
    assert!(
        p.rig.app.settings.markers.len() > pins || p.rig.app.marker_window.open,
        "a press by a switch lands on the map"
    );
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_a11y_by_keyboard() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    p.rest(5);
    // Tab goes over every stop once and comes round.
    let want = stops(&p).len();
    let mut order = Vec::new();
    for _ in 0..want {
        p.key(egui::Key::Tab);
        let at = p.items.iter().find(|i| Some(i.id) == p.focus);
        order.push(at.map(|i| i.name.clone()).unwrap_or_default());
    }
    println!("{order:#?}");
    let mut once = order.clone();
    once.sort();
    once.dedup();
    assert_eq!(once.len(), want, "each once, none skipped");
    p.shot("a11y-focus");
    // Enter presses; Escape leaves, and does nothing when there is nothing to leave.
    while !p
        .items
        .iter()
        .any(|i| Some(i.id) == p.focus && i.name.starts_with("Open work"))
    {
        p.key(egui::Key::Tab);
    }
    p.key(egui::Key::Enter);
    p.rest(20);
    assert!(p.find("Close workstation windows").is_some());
    p.key(egui::Key::Escape);
    p.rest(20);
    assert!(p.find("Open workstation windows").is_some());
    p.key(egui::Key::Escape);
    assert!(p.find("Open workstation windows").is_some());
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_a11y_a_warning_cuts_in_once() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    p.rest(5);
    p.rig.app.toasts.clear();
    let live = |p: &Phone, how| -> Vec<String> {
        let on = p.items.iter().filter(|i| i.node.live() == Some(how));
        on.map(|i| i.name.clone()).collect()
    };
    p.rig.app.toast(ToastKind::Info, "Copied");
    p.rig
        .app
        .banner("Tornado Warning".into(), "Cleveland".into());
    p.rest(1);
    let first = live(&p, Live::Assertive);
    assert_eq!(first, ["New Tornado Warning. Cleveland"]);
    assert_eq!(
        live(&p, Live::Polite),
        ["Copied. Activate to dismiss"],
        "waits its turn"
    );
    let id = p.find("New Tornado Warning").unwrap().id;
    // The same warning arriving again, and a minute of frames: the same node with the same
    // words, which is what a reader stays quiet for.
    for _ in 0..30 {
        p.rig
            .app
            .banner("Tornado Warning".into(), "Cleveland".into());
        p.rest(2);
        assert_eq!(live(&p, Live::Assertive), first);
        assert_eq!(p.find("New Tornado Warning").unwrap().id, id);
    }
    // Nothing else on the screen speaks by itself: the clock and the map are read when reached.
    p.rig.app.toasts.clear();
    p.rest(1);
    let on = p
        .items
        .iter()
        .filter(|i| i.node.live().is_some_and(|l| l != Live::Off));
    assert_eq!(on.count(), 1);
    let bell = p.find("Alerts in view").unwrap().rect;
    let new = p.find("New Tornado Warning").unwrap().rect;
    assert!(!new.intersects(bell), "the bell is the way to it");
    p.shot("a11y-warning");
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_a11y_an_alert_row_says_all_of_it() {
    let _f = Feeds::start();
    let mut p = Phone::new(320.0, 568.0);
    let c = crate::render::mercator::lonlat_to_world(-97.5, 35.3);
    p.rig.app.views[0].camera.center = (c.0, c.1);
    let ring = vec![[-97.8, 35.1], [-97.2, 35.1], [-97.2, 35.5], [-97.8, 35.5]];
    p.rig.app.alert_features = vec![wxdata::overlay::GeoFeature {
        rings: vec![ring],
        fill: [200, 0, 0, 60],
        stroke: [200, 0, 0, 255],
        alert: Some(warning("Tornado Warning")),
        kind: wxdata::overlay::FeatureKind::Warning,
        title: "Tornado Warning".into(),
        detail: String::new(),
    }];
    p.rest(5);
    assert!(
        p.find("Alerts in view: 1, one or more the most severe")
            .is_some(),
        "{:#?}",
        p.names()
    );
    p.activate("Alerts in view: 1");
    p.rest(20);
    let row = p.find("Tornado Warning").unwrap().name.clone();
    println!("{row}");
    for part in [
        "emergency",
        "min left",
        "1.75 in hail",
        "tornado observed",
        "Cleveland; McClain",
    ] {
        assert!(row.contains(part), "{part}: {row}");
    }
    p.shot("a11y-alerts");
}

/// What a reader opens from a menu is what it is on next, not the menu left open over it.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_a11y_a_menu_row_shuts_the_menu_and_shows_its_page() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    scans(&mut p);
    for row in ["Storm inspector", "Preferences"] {
        p.activate("Settings, tools, share and help");
        p.rest(5);
        assert!(p.hears("Archive events"));
        p.activate(row);
        p.rest(30);
        assert!(!p.hears("Archive events"), "{row}: {:#?}", p.names());
        if row == "Storm inspector" {
            assert!(p.hears("Pick on map"), "{:#?}", p.names());
        }
        p.back();
        p.rest(5);
    }
    p.activate("radar, product and tilt");
    p.rest(5);
    let m = wxdata::level2::Moment::CorrelationCoefficient;
    p.activate(crate::products::info(m).name);
    p.rest(10);
    assert_eq!(p.rig.app.views[0].moment, m);
    assert!(!p.hears("All tilts (four panes)"), "{:#?}", p.names());
}

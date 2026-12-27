//! The phone's own tray of map tools and the panel of them all, used as on a phone.

use super::a11y::{faults, scans, stops, SIZES};
use super::*;

fn tools(p: &Phone) -> Vec<String> {
    let v = serde_json::to_value(&p.rig.app.settings.phone_tools).unwrap();
    let names = v["tools"].as_array().unwrap().iter();
    names.map(|n| n.as_str().unwrap().to_owned()).collect()
}

fn row(p: &Phone, word: &str) -> egui::Rect {
    let named = |i: &&Item| i.name.starts_with(&format!("{word}, ")) && i.name.contains(" of ");
    p.items
        .iter()
        .find(named)
        .unwrap_or_else(|| panic!("{word}: {:?}", p.names()))
        .rect
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_tray_is_the_users_own() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    scans(&mut p);
    p.rig.app.toasts.clear();
    p.shot("tray-0-rest");
    p.tap("Show the map tools");
    assert!(p.find("Lower tilt").is_some() && p.find("All map tools").is_some());
    p.shot("tray-1-open");
    p.rest(7 * 30);
    assert!(p.find("Lower tilt").is_none(), "gone by itself");
    p.tap("Show the map tools");
    p.tap("All map tools");
    p.rest(10);
    p.shot("tray-2-all");

    // Scans one by one with the panel open, then a product, then a radar.
    let head = p.rig.app.views[0].timeline.playhead;
    p.tap("One scan back");
    p.tap("One scan back");
    assert_eq!(p.rig.app.views[0].timeline.playhead, head - 2);
    p.tap("Back to live radar");
    p.rest(5);
    assert!(
        p.find("Close the map tools").is_none(),
        "a tool done with closes it"
    );
    assert_eq!(p.rig.app.views[0].timeline.playhead, head);

    // The tray it was opened from is still out.
    p.tap("Change product");
    p.rest(5);
    p.tap("Wind toward/away");
    p.rest(5);
    assert_eq!(p.rig.app.views[0].moment, wxdata::level2::Moment::Velocity);
    p.tap("Change radar");
    p.rest(5);
    p.shot("tray-3-radar");
    let site = p.rig.app.views[0].site.clone();
    let other = p
        .items
        .iter()
        .find(|i| i.name.contains(" km") && !i.name.starts_with(site.as_deref().unwrap()))
        .unwrap()
        .name
        .clone();
    p.tap(&other);
    p.rest(5);
    let now = p.rig.app.views[0].site.clone().unwrap();
    assert!(other.starts_with(&now), "{other} {now}");

    // Edited: a warning coming in while a tool is dragged moves nothing from under the finger.
    p.tap("Settings, tools, share and help");
    p.tap("All map tools");
    p.rest(5);
    p.tap("Edit");
    p.rest(5);
    let was = tools(&p);
    let from = row(&p, "Layers");
    let to = row(&p, "3D map");
    let grip = |r: egui::Rect| egui::pos2(r.left() - 20.0, r.center().y);
    p.touch(egui::TouchPhase::Start, grip(from));
    for i in 1..=6 {
        let at = grip(from).lerp(grip(to) + egui::vec2(0.0, 6.0), i as f32 / 6.0);
        p.touch(egui::TouchPhase::Move, at);
        if i == 3 {
            let area = "Cleveland, McClain and Oklahoma";
            p.rig.app.banner("Tornado Warning".into(), area.into());
        }
    }
    assert!(p.hears("New Tornado Warning"));
    p.touch(egui::TouchPhase::End, grip(to));
    p.rest(5);
    let now = tools(&p);
    assert_eq!(now[2], "layers", "{now:?}");
    assert_eq!(now[..2], was[1..3]);
    p.shot("tray-4-edit");
    let banner = p.find("New Tornado Warning").unwrap().rect;
    assert!(p.find("Close the map tools").unwrap().rect.top() > banner.bottom());

    // By its buttons, and onto the map for good.
    p.tap_at(row(&p, "Display").center());
    p.rest(3);
    p.tap("Move Display down");
    p.rest(3);
    assert_eq!(tools(&p)[1], "display");
    p.tap("Take out Display");
    p.rest(3);
    assert!(!tools(&p).contains(&"display".to_owned()));
    p.tap_at(row(&p, "Layers").center());
    p.rest(3);
    p.tap("Keep Layers on the map");
    p.rest(3);
    p.back();
    assert!(p.find("Edit").is_some(), "Back is all the tools");
    p.back();
    p.rest(3);
    assert!(p.find("Close the map tools").is_none());
    p.rest(8 * 30);
    let kept = p
        .find("Layers")
        .expect("on the map with the tray folded")
        .rect;
    let banner = p.find("New Tornado Warning").unwrap().rect;
    assert!(!kept.intersects(banner));
    p.shot("tray-5-kept");

    // As a restart reads it.
    let text = serde_json::to_string(&p.rig.app.settings).unwrap();
    let again: crate::settings::Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(again.phone_tools, p.rig.app.settings.phone_tools);
    assert_eq!(again.phone_tools.pinned.len(), 1);
    p.tap("Settings, tools, share and help");
    p.tap("All map tools");
    p.rest(3);
    p.tap("Edit");
    p.rest(5);
    p.activate("Reset the tools");
    p.rest(3);
    assert_eq!(tools(&p), was);
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_tray_at_every_shape() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    scans(&mut p);
    let mut bad = Vec::new();
    for (w, h, insets) in SIZES {
        p.insets = insets;
        p.turn(w, h);
        p.activate("Settings, tools, share and help");
        p.activate("All map tools");
        p.rest(10);
        for page in ["", "Edit", "Change product", "Change radar"] {
            if !page.is_empty() {
                p.activate(page);
                p.rest(10);
            }
            bad.extend(faults(&p, &format!("{w}x{h} {page}")));
            let x = p.find("Close the map tools").unwrap().rect;
            let screen = p.screen();
            assert!(
                x.top() >= insets[1] && x.right() <= w - insets[2] && screen.contains_rect(x),
                "{w}x{h} {page}: {x:?}"
            );
            // Nothing behind it is read.
            assert!(p.find("Open workstation windows").is_none(), "{w}x{h}");
            if !page.is_empty() {
                p.back();
                p.rest(3);
            }
        }
        if w == 320.0 {
            p.shot(&format!("tray-6-{w}x{h}"));
        }
        // Turned with it open, it is still open, at the same page, and the scan is the same.
        let head = p.rig.app.views[0].timeline.playhead;
        p.activate("Edit");
        p.turn(h, w);
        assert!(p.find("Reset the tools").is_some() || p.says("Edit the tools"));
        p.turn(w, h);
        assert_eq!(p.rig.app.views[0].timeline.playhead, head);
        p.back();
        p.back();
        p.rest(3);
        assert!(p.find("Open workstation windows").is_some(), "{w}x{h}");
    }
    assert!(bad.is_empty(), "{bad:#?}");

    // A split screen with the panel up leaves the map too short for round buttons; every tool is
    // still two presses away.
    p.insets = [0.0; 4];
    p.turn(320.0, 480.0);
    p.activate("Open workstation windows");
    p.rest(20);
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    p.rest(20);
    assert!(p.find("Show the map tools").is_none());
    p.shot("tray-7-short");
    p.activate("Settings, tools, share and help");
    p.activate("All map tools");
    p.rest(10);
    p.shot("tray-8-short-tools");
    let zoom3d = p.rig.app.views[0].map_3d.enabled;
    p.activate("3D map");
    p.rest(3);
    assert_ne!(p.rig.app.views[0].map_3d.enabled, zoom3d);
    assert!(stops(&p).len() > 5);
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_tray_by_keyboard() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    scans(&mut p);
    let on = |p: &Phone| {
        let at = p.items.iter().find(|i| Some(i.id) == p.focus);
        at.map(|i| i.name.clone()).unwrap_or_default()
    };
    let to = |p: &mut Phone, name: &str| {
        for _ in 0..80 {
            if on(p).starts_with(name) {
                return;
            }
            p.key(egui::Key::Tab);
        }
        panic!("{name} is not reached: {:?}", p.names());
    };
    to(&mut p, "Show the map tools");
    p.key(egui::Key::Enter);
    p.rest(8 * 30);
    to(&mut p, "All map tools");
    p.key(egui::Key::Enter);
    p.rest(5);
    assert_eq!(on(&p), "Close the map tools", "the focus goes in");
    // Tab goes round inside it.
    let mut seen = Vec::new();
    for _ in 0..40 {
        p.key(egui::Key::Tab);
        seen.push(on(&p));
    }
    assert!(
        !seen.iter().any(|n| n.is_empty()
            || n.starts_with("Play")
            || n.contains("workstation")
            || n.starts_with("Search")),
        "{seen:?}"
    );
    to(&mut p, "Edit");
    p.key(egui::Key::Enter);
    p.rest(3);
    to(&mut p, "Layers, 1 of");
    p.key_with(egui::Key::ArrowDown, egui::Modifiers::ALT);
    p.rest(3);
    assert_eq!(tools(&p)[1], "layers");
    assert!(on(&p).starts_with("Layers, 2 of"), "{}", on(&p));
    assert!(p.hears("Layers is 2 of 11"));
    p.shot("tray-9-keys");
    p.key(egui::Key::Escape);
    p.rest(3);
    assert!(p.says("All map tools"));
    p.key(egui::Key::Escape);
    p.rest(5);
    assert!(p.find("Close the map tools").is_none());
    assert_eq!(on(&p), "All map tools", "and back to where it was");
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_station_service_status() {
    let _f = Feeds::start();
    let mut p = Phone::new(390.0, 844.0);
    scans(&mut p);
    p.rest(8);
    p.rig.app.toasts.clear();
    p.rig.app.service_failures.clear();
    for _ in 0..2 {
        p.rig
            .app
            .toast(ToastKind::Error, "Radar list unavailable — test timeout");
    }
    p.rest(3);
    let status = p
        .find("Radar list unavailable (1)")
        .expect("one grouped status");
    assert!(
        status.rect.top() >= p.rig.app.chrome_rect.top() + crate::app::chrome::PHONE_PILL_CLEAR
    );
    assert!(status.rect.bottom() <= p.rig.app.chrome_rect.bottom());
    p.shot("service-status");
    p.tap("Radar list unavailable (1)");
    assert!(p.hears("Copy details"));
    p.shot("service-details");
    p.back();
    assert!(!p.hears("Copy details"));
    p.tap("Settings, tools, share and help");
    p.tap("Recent service errors");
    p.tap("Clear history");
    assert!(!p.hears("Copy details"));
    p.tap("Forecast models and products");
    p.rig.app.dock.sheet = crate::app::chrome::Sheet::Full;
    p.rest(18);
    p.rig.app.toast(
        ToastKind::Error,
        "Weather alerts unavailable — test timeout",
    );
    p.rest(4);
    assert!(!p.hears("Alert coverage incomplete ("));
    p.shot("service-models");
    p.tap("Settings, tools, share and help");
    p.tap("Recent service errors");
    assert!(p.hears("Copy details"));
    p.tap("Clear history");
    assert!(p.rig.app.service_failures.is_empty());
}

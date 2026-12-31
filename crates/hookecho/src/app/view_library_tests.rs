//! Saved views and briefings, used as on a phone and on a desktop, over the Moore tornado's scans
//! (`HOOKECHO_MOORE_DIR`).

use super::archive::*;
use super::offline::Dir;
use super::storms::{moore_event, SOUTH};
use super::*;
use crate::library::{self, pictures, Back, Snapshot, Sort};

pub(super) fn views(p: &Phone) -> &[crate::workspace::Workspace] {
    &p.rig.app.settings.workspaces
}

pub(super) fn newest(p: &Phone) -> (String, Snapshot) {
    let w = views(p).first().unwrap();
    let c = w.card().unwrap();
    (c.id, c.snapshot.unwrap())
}

pub(super) fn open_page(p: &mut Phone) {
    crate::app::view_library::show_saved_views(&p.rig.ctx.clone());
    p.rest(5);
    assert!(
        p.says("Saved views") && p.hears("Briefing"),
        "{:#?}",
        p.texts
    );
}

pub(super) fn save(p: &mut Phone, button: &str) {
    let n = views(p).len();
    press(p, button);
    p.until("the picture", |p| !p.rig.app.library.shooting());
    assert_eq!(views(p).len(), n + 1);
    p.rest(3);
}

/// Every layer as it was, or why not.
pub(super) fn landed(p: &mut Phone) -> Vec<Back> {
    let done = |p: &Phone| p.rig.app.library.returned.as_ref().is_some_and(|r| r.done);
    p.until_long("the snapshot back", 90, done);
    let r = p.rig.app.library.returned.as_ref().unwrap();
    r.back.iter().map(|b| b.1.clone()).collect()
}

fn mark(id: &str, ll: [f64; 2]) -> crate::settings::Marker {
    crate::settings::Marker {
        id: id.into(),
        name: "Grandma's house".into(),
        lat: ll[1],
        lon: ll[0],
        icon: None,
        alert_radius_mi: 20.0,
        video_url: String::new(),
        home: true,
    }
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_views_saved_reopened_and_briefed_on_a_phone() {
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    serve(&f);
    super::offline::feeds(&f);
    // As an install from before any of this has them.
    p.rig.app.settings.workspaces = crate::workspace::starters();
    p.rig.app.library = Default::default();
    p.rest(2);
    assert!(views(&p).iter().all(|w| w.id().is_some()), "named at start");

    let ctx = p.rig.ctx.clone();
    p.rig.app.start_replay(moore_event(None), false, &ctx);
    settle(&mut p, "the scan");
    p.until("its warnings", |p| {
        p.rig.app.warnings_beside_markers().0.is_some()
    });
    p.rig.app.strokes = vec![crate::app::Stroke2d {
        points: vec![[-97.6, 35.3], [-97.4, 35.4]],
        color: egui::Color32::YELLOW,
    }];
    let c = p.rig.app.views[0].camera.center;
    let at = crate::render::mercator::world_to_lonlat(c.0, c.1);
    p.rig.app.settings.markers = vec![mark("home", [at.0, at.1])];
    p.rest(5);
    assert!(p.hears("Grandma") || p.texts.iter().any(|t| t.contains("Grandma")));

    // From the menu, as a finger finds it.
    p.tap("Settings, tools, share and help");
    p.rest(5);
    p.tap_row("Saved views and briefings");
    p.rest(10);
    assert!(p.says("Start with"), "{:#?}", p.texts);
    p.rig.app.toasts.clear();
    p.shot("views-1-list");
    save(&mut p, "Save a snapshot");
    let (id, s) = newest(&p);
    let time = p.rig.app.shown_time(0).unwrap();
    assert_eq!(
        (s.scans[0], s.live, s.strokes.len()),
        (Some(time), false, 1)
    );
    let radar = &s.facts[0];
    assert_eq!(
        (radar.site.as_deref(), radar.sort, radar.units.as_str()),
        (Some("KTLX"), Sort::Observed, "dBZ")
    );
    assert!(radar.legend.len() > 4 && (radar.time.unwrap() - time).abs() < 60);
    let official = s.facts.iter().find(|f| f.sort == Sort::Official).unwrap();
    assert!(
        official
            .legend
            .iter()
            .any(|k| k.says == "Tornado Warning: 2"),
        "{:?}",
        official.legend
    );
    // The place is not in the picture: the same one comes without it.
    let with = pictures::get(&id).unwrap();
    std::fs::write(out_dir().join("../phone-review/view.jpg"), &with).unwrap();
    p.rig.app.settings.markers.clear();
    save(&mut p, "Save a snapshot");
    let (other, _) = newest(&p);
    assert!(pictures::get(&other).unwrap() == with, "the marker shows");

    // Change it: a name, a note, a copy, its place in the list, and gone and back.
    let name = views(&p)[1].name.clone();
    press(&mut p, &format!("Change {name}"));
    p.rest(5);
    p.rig.app.settings.workspaces[1].name = "Hook over Moore".into();
    p.rest(3);
    press(&mut p, "Duplicate");
    p.rest(3);
    assert_eq!(views(&p)[2].name, "Hook over Moore copy");
    press(&mut p, "Move up");
    p.rest(3);
    assert_eq!(views(&p)[0].name, "Hook over Moore");
    p.shot("views-2-change");
    press(&mut p, "Delete");
    p.rest(3);
    assert!(library::find(views(&p), &id).is_none());
    press(&mut p, "Undo the delete");
    p.rest(3);
    assert_eq!(views(&p)[0].id(), Some(id.as_str()));
    assert!(pictures::get(&id).is_some());

    // Live again and elsewhere, then the snapshot: its own scan, storm, drawing and product.
    p.rig.app.strokes.clear();
    p.rig.app.end_replay(&ctx);
    p.rig.app.views[0].moment = Moment::Velocity;
    p.rest(5);
    open_page(&mut p);
    let own = p.rig.app.capture_workspace();
    press(&mut p, "Open Hook over Moore");
    p.rest(5);
    // First what it holds and where that will come from.
    assert!(p.says("a recorded event") && p.says("Copied into this snapshot"));
    assert!(p.rig.app.library.returned.is_none());
    p.shot("views-3-before");
    press(&mut p, "Open exactly");
    p.rest(5);
    assert!(!p.rig.app.library.open);
    let back = landed(&mut p);
    assert!(back.iter().all(|b| *b == Back::Same), "{back:#?}");
    assert_eq!(p.rig.app.shown_time(0), Some(time));
    assert_eq!(p.rig.app.views[0].moment, Moment::Reflectivity);
    assert_eq!(p.rig.app.strokes.len(), 1);
    p.rest(5);
    p.rig.app.toasts.clear();
    p.shot("views-3-back");
    assert!(p.says("Everything is as it was saved"), "{:#?}", p.texts);

    // Out of it: the screen it was opened over, live, without its drawing.
    p.tap("Exit the snapshot");
    p.rest(5);
    assert!(p.rig.app.library.returned.is_none() && p.rig.app.strokes.is_empty());
    assert!(p.rig.app.views[0].timeline.following);
    assert_eq!(p.rig.app.views[0].moment, Moment::Velocity);
    let after = p.rig.app.capture_workspace();
    assert_eq!(after.overlays_on, own.overlays_on);
    assert!(p.rig.app.settings.view_before.is_none());

    // One that also had a forecast nobody keeps any more, from a case that is not here.
    let w = &mut p.rig.app.settings.workspaces[0];
    let mut card = w.card().unwrap();
    let s = card.snapshot.as_mut().unwrap();
    let mut hrrr = s.facts[0].clone();
    hrrr.what = "Composite reflectivity".into();
    hrrr.source = "HRRR".into();
    hrrr.layer = "hrrr".into();
    hrrr.site = None;
    hrrr.sort = Sort::Forecast;
    hrrr.run = Some(1_369_072_800);
    hrrr.time = Some(1_369_080_000);
    s.facts.insert(1, hrrr);
    s.case = Some(library::CaseRef {
        id: "gone".into(),
        name: "Moore, offline".into(),
    });
    w.set_card(&card);
    p.rig.app.open_view(&id, &ctx);
    p.rest(20);
    assert!(p.hears("Loading: ") || p.texts.iter().any(|t| t.starts_with("Loading: ")));
    settle(&mut p, "the scan");
    p.now += 60.0;
    let back = landed(&mut p);
    assert_eq!(back[1], Back::Missing);
    assert!(back[0] == Back::Same && back.len() > 2);
    p.rest(5);
    p.rig.app.toasts.clear();
    let says = |p: &Phone, w: &str| p.texts.iter().any(|t| t.contains(w));
    assert!(says(
        &p,
        "Not available now: Composite reflectivity, HRRR, run of May 20, 2013"
    ));
    assert!(says(&p, "is not on this device"), "{:#?}", p.texts);
    p.shot("views-4-missing");
    p.tap("Close the snapshot's note");
    p.rest(3);

    // A briefing of two of them.
    open_page(&mut p);
    p.tap("Briefing");
    p.rest(5);
    assert!(p.hears("Add a snapshot"));
    press(&mut p, "Add Hook over Moore");
    p.rest(5);
    let name = views(&p)[1].name.clone();
    press(&mut p, &format!("Add {name}"));
    let d = &mut p.rig.app.settings.briefing;
    d.title = "Moore, May 20".into();
    d.scenes[0].note = "Hook echo <b>southwest</b> of town".into();
    p.rest(5);
    p.scroll(p.screen().center(), 2000.0);
    p.rest(5);
    p.shot("views-5-briefing");
    p.tap("Preview");
    p.rest(5);
    p.shot("views-6-preview");
    assert!(
        says(&p, "MODEL FORECAST") && says(&p, "OBSERVED"),
        "{:#?}",
        p.texts
    );
    let to = out_dir().join("../phone-review/briefing.html");
    let _ = std::fs::remove_file(&to);
    p.rig.app.library.page.to = Some(to.clone());
    press(&mut p, "Save as HTML");
    p.until("the file", |p| {
        p.texts.iter().any(|t| t.starts_with("Saved /"))
    });
    let page = std::fs::read_to_string(&to).unwrap();
    assert_eq!(page.matches("<img ").count(), 2);
    assert!(page.contains("KTLX") && page.contains("&lt;b&gt;southwest"));
    assert!(!page.contains("Grandma"));
    assert!(page.contains("Tornado Warning: 2, Severe Thunderstorm Warning: 1."));

    // The same with where it is left out.
    p.rig.app.settings.briefing.hide_where = true;
    p.rest(5);
    p.scroll(p.screen().center(), 4000.0);
    p.rest(5);
    p.rig.app.toasts.clear();
    p.shot("views-7-hidden");
    let to = out_dir().join("../phone-review/briefing-hidden.html");
    p.rig.app.library.page.to = Some(to.clone());
    press(&mut p, "Save as HTML");
    p.until("the file", |p| {
        p.texts.iter().any(|t| t.starts_with("Saved /"))
    });
    let page = std::fs::read_to_string(&to).unwrap();
    for never in ["KTLX", "<img", "CDT", "Hook over Moore"] {
        assert!(!page.contains(never), "{never}");
    }

    // The app closed and opened again, on the view picked for it.
    p.rig.app.settings.startup_view = Some(id.clone());
    p.rig.app.views[0].timeline.go_head();
    p.rig.app.library = Default::default();
    p.rest(5);
    settle(&mut p, "the scan it starts with");
    assert_eq!(p.rig.app.shown_time(0), Some(time));
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_views_link_to_a_case_saved_offline() {
    let d = Dir::new();
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    serve(&f);
    super::offline::feeds(&f);
    browse(&mut p);
    press(&mut p, "Look at the scans of Moore");
    p.until("the listing", |p| p.hears("KTLX: 9 scans"));
    press(&mut p, "Save offline");
    p.rest(5);
    press(&mut p, "Start download");
    p.until_long("the case", 60, super::offline::idle);
    let id = super::offline::case(|c| c.id.clone());
    f.on("", 503, "");
    d.restart(&mut p);
    press(&mut p, "Play saved Moore");
    settle(&mut p, "the case");
    open_page(&mut p);
    save(&mut p, "Save a snapshot");
    let (view, s) = newest(&p);
    assert_eq!(s.case.as_ref().map(|c| c.id.as_str()), Some(id.as_str()));
    assert_eq!(s.facts[0].site.as_deref(), Some("KTLX"), "its real name");
    let size = serde_json::to_string(views(&p).first().unwrap())
        .unwrap()
        .len();
    assert!(size < 40_000, "only a link to the scans: {size} bytes");
    let ctx = p.rig.ctx.clone();
    p.rig.app.end_replay(&ctx);
    d.restart(&mut p);
    f.take();

    // With no signal.
    p.rig.app.open_view(&view, &ctx);
    let back = landed(&mut p);
    assert!(back.iter().all(|b| *b == Back::Same), "{back:#?}");
    assert_eq!(p.rig.app.offline_replay(), Some(id.as_str()));
    assert_eq!(p.rig.app.views[0].site.as_deref(), Some("KTLX-F"));
    assert!(!f.take().iter().any(|u| u.contains("2013/05/20/KTLX")));
    p.rig.app.toasts.clear();
    p.shot("views-8-offline");
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_views_on_a_desktop() {
    let f = archive_feeds();
    let mut p = Phone::desk(1440.0, 900.0);
    p.draws = true;
    serve(&f);
    super::offline::feeds(&f);
    let ctx = p.rig.ctx.clone();
    p.rig
        .app
        .start_replay(moore_event(Some("KINX")), false, &ctx);
    settle(&mut p, "both radars");
    p.rig.app.views[1].moment = Moment::Velocity;
    p.rest(5);
    let times = [0, 1].map(|i| p.rig.app.shown_time(i));
    p.rig.app.inspect_storm(SOUTH, None);
    p.rest(5);
    open_page(&mut p);
    p.tap("Save a snapshot");
    p.until("the picture", |p| !p.rig.app.library.shooting());
    p.rest(5);
    p.tap("Save the layout");
    p.until("the picture", |p| !p.rig.app.library.shooting());
    p.rest(5);
    p.rig.app.toasts.clear();
    p.shot("views-desk-1-list");
    let snapshot = views(&p)[1].id().unwrap().to_string();
    assert!(!views(&p)[0].is_snapshot());
    p.rig.app.end_replay(&ctx);
    p.rest(5);
    p.rig.app.settings.watchlist = Default::default();
    p.rig.app.storm_inspector = Default::default();
    p.rig.app.open_view(&snapshot, &ctx);
    let storm = p.rig.app.settings.watchlist.storms.first().unwrap();
    assert_eq!((storm.site.as_str(), storm.seeds[0].ll), ("KTLX", SOUTH));
    assert_eq!(p.rig.app.storm_inspector.selected, Some(storm.id));
    let back = landed(&mut p);
    assert!(back.iter().all(|b| *b == Back::Same), "{back:#?}");
    assert_eq!([0, 1].map(|i| p.rig.app.shown_time(i)), times);
    let mode = p.rig.app.capture_chrome().drawer;
    assert_ne!(
        mode.as_deref(),
        Some("Saved views"),
        "the page is not part of the view"
    );
    p.rig.app.toasts.clear();
    p.rest(5);
    p.shot("views-desk-2-back");
}

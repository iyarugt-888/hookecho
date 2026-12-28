//! The map of a saved case, used as on a phone: chosen, cut off half way, gone on with, shared by
//! a second case, drawn with no signal and taken to another installation. The tiles are real ones
//! of OpenFreeMap (`HOOKECHO_OFM_DIR`, files `<z>-<x>-<y>`), the scans the Moore tornado's.

use super::super::offline_cases::Action;
use super::archive::*;
use super::offline::{case, feeds, idle, import, Dir};
use super::*;
use crate::map_pack::Area;
use crate::offline_case as store;
use crate::render::mercator::lonlat_to_world;

const JSON: &str =
    r#"{"tiles":["https://tiles.openfreemap.org/planet/20261220_080001_pt/{z}/{x}/{y}.pbf"]}"#;

fn tiles() -> Vec<(crate::render::TileId, Vec<u8>)> {
    let dir = std::env::var("HOOKECHO_OFM_DIR").expect("HOOKECHO_OFM_DIR");
    let files = std::fs::read_dir(dir).unwrap().flatten();
    let one = |f: std::fs::DirEntry| {
        let name = f.file_name().into_string().unwrap();
        let mut n = name.split('-').map(|n| n.parse::<u32>().unwrap());
        let mut n = || n.next().unwrap();
        ((n() as u8, n(), n()), std::fs::read(f.path()).unwrap())
    };
    files.map(one).collect()
}

fn missing() -> usize {
    let id = case(|c| c.id.clone());
    store::with(|l| l.map(&id).unwrap().missing().len()).unwrap()
}

fn asked_tiles(f: &Feeds) -> usize {
    f.take().iter().filter(|a| a.contains(".pbf")).count()
}

/// The map's vector tiles have come as far as they will.
fn drawn(p: &mut Phone) {
    p.rest(4);
    p.until("the map", |p| {
        let app = &p.rig.app;
        let v = app.vtiles.visible(&app.views[0].camera, app.last_viewport);
        v.iter().all(|t| app.vtiles.resident(&t.id))
    });
    p.rest(4);
}

fn look(p: &mut Phone, lon: f64, lat: f64, zoom: f64) {
    for v in &mut p.rig.app.views {
        v.camera.center = lonlat_to_world(lon, lat);
        v.camera.zoom = zoom;
    }
    drawn(p);
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR + HOOKECHO_OFM_DIR: run in its own process"]
fn gpu_offline_map_cut_off_resumed_shared_and_taken_elsewhere() {
    let d = Dir::new();
    let f = archive_feeds();
    serve(&f);
    feeds(&f);
    let tiles = tiles();
    let serve_map = |from: u8| {
        f.on("tiles.openfreemap.org/planet", 200, JSON);
        for (id, b) in tiles.iter().filter(|t| t.0 .0 >= from) {
            f.on(&format!("/{}/{}/{}.pbf", id.0, id.1, id.2), 200, b.clone());
        }
    };
    serve_map(0);
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    p.rig.app.toasts.clear();
    p.rig.app.views[0].basemap = crate::tiles::BasemapStyle::EsriImagery;

    browse(&mut p);
    press(&mut p, "Look at the scans of Moore");
    p.until("the listing", |p| p.hears("KTLX: 9 scans"));
    press(&mut p, "Save offline");
    press(&mut p, "A map that works with no signal");
    p.rest(10);
    press(&mut p, "Place names"); // off, and on again
    press(&mut p, "Place names");
    p.until("the small map", |p| p.hears("Map: about"));
    p.rest(20);
    p.shot("offline-map-0-choose");
    assert!(p.hears("left for offline cases"), "{:#?}", p.texts);

    // The connection goes once the map has got to zoom 11.
    f.on("/11/", 503, "");
    press(&mut p, "Start download");
    p.until_long("the failure", 60, idle);
    p.rest(5);
    let left = missing();
    assert!(left > 50 && case(|c| c.tally().whole()), "{left}");
    assert!(p.hears("There is no connection to the map service"));
    p.shot("offline-map-1-cut");

    // Played like that with no signal at all: what is there is drawn, what is not is marked.
    f.on("", 503, "");
    d.restart(&mut p);
    f.take();
    press(&mut p, "Play saved Moore");
    settle(&mut p, "the first scan");
    look(&mut p, -97.48, 35.33, 11.3);
    assert!(
        p.says("Part of this map is not downloaded"),
        "{:#?}",
        p.texts
    );
    p.rig.app.toasts.clear();
    p.shot("offline-map-2-part");
    assert_eq!(asked_tiles(&f), 0, "nothing of the map is asked for");
    p.tap("Return to live");
    p.rest(10);

    // Signal again: only the rest comes.
    f.on("/11/", 200, "");
    serve(&f);
    feeds(&f);
    serve_map(11);
    f.take();
    browse(&mut p);
    press(&mut p, "Try again Moore");
    p.until_long("the rest", 60, idle);
    assert_eq!(missing(), 0);
    p.rest(5);
    assert_eq!(asked_tiles(&f), left, "and nothing twice");

    // A cold start with no service.
    f.on("", 503, "");
    d.restart(&mut p);
    f.take();
    press(&mut p, "Play saved Moore");
    settle(&mut p, "the scan again");
    look(&mut p, -97.48, 35.33, 10.0);
    assert!(!p.says("Part of this map"), "{:#?}", p.texts);
    p.rig.app.toasts.clear();
    p.shot("offline-map-3-airplane");
    // Closer than it was saved, then across its edge.
    look(&mut p, -97.48, 35.33, 13.0);
    p.shot("offline-map-4-close");
    look(&mut p, -96.42, 35.33, 9.4);
    p.shot("offline-map-5-edge");
    look(&mut p, -95.6, 35.33, 9.4);
    assert!(p.says("Past the edge of the saved map"), "{:#?}", p.texts);
    assert_eq!(asked_tiles(&f), 0);

    // A second case with the same map brings its scans and none of the map.
    let ctx = p.rig.ctx.clone();
    p.tap("Return to live");
    p.rest(10);
    serve(&f);
    feeds(&f);
    let first = case(|c| c.id.clone());
    let area = store::with(|l| l.map(&first).unwrap().areas[0]).unwrap();
    let shown = store::with(|l| l.map(&first).unwrap().shown).unwrap();
    let mut second = case(|c| c.clone());
    second.id = "00112233445566ff".into();
    second.event.name = "Second case".into();
    f.take();
    p.rig
        .app
        .offline_action(Action::Save(Box::new(second), Some((area, shown))), &ctx);
    p.until_long("the second case", 40, idle);
    assert_eq!((missing(), asked_tiles(&f)), (0, 0));
    browse(&mut p);
    press(&mut p, "Map Second case");
    p.rest(10);
    p.shot("offline-map-6-two");
}

/// The page of a case that has a map, and the case on another installation.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + HOOKECHO_OFM_DIR: run in its own process"]
fn gpu_offline_map_added_exported_and_removed() {
    let d = Dir::new();
    let f = archive_feeds();
    serve(&f);
    feeds(&f);
    f.on("tiles.openfreemap.org/planet", 200, JSON);
    for (id, b) in tiles() {
        f.on(&format!("/{}/{}/{}.pbf", id.0, id.1, id.2), 200, b);
    }
    let mut p = Phone::desk(1440.0, 900.0);
    p.draws = true;
    let ctx = p.rig.ctx.clone();
    let events = crate::app::AppWindow::Events;
    p.rig
        .app
        .apply_palette(crate::app::PaletteAction::OpenWindow(events), &ctx);
    p.rest(10);
    press(&mut p, "Look at the scans of Moore");
    p.until("the listing", |p| p.hears("KTLX: 9 scans"));
    press(&mut p, "Save offline");
    press(&mut p, "Start download");
    p.until_long("the scans", 40, idle);
    let id = case(|c| c.id.clone());
    assert!(store::with(|l| l.map(&id).is_none()).unwrap(), "scans only");

    // It gets a map later.
    press(&mut p, "Add a map Moore");
    p.rest(20);
    p.shot("offline-map-desk-1");
    press(&mut p, "Download the map");
    p.until_long("the map", 60, idle);
    assert_eq!(missing(), 0);
    let area = Area::around(-97.48, 35.33, 8.0, 13);
    let shown = Default::default();
    p.rig
        .app
        .offline_action(Action::AddMap(id.clone(), area, shown), &ctx);
    p.until_long("the streets", 60, idle);
    assert_eq!(missing(), 0);

    let out = d.0.join("moore.hookcase");
    p.rig
        .app
        .export_offline(id.clone(), out.clone(), true, &ctx);
    p.until_long("the export", 40, idle);

    // Another installation, with no signal.
    f.on("", 503, "");
    store::reopen(&d.0.join("elsewhere"));
    p.rig.app.open_case(&import(&out), &ctx);
    p.until_long("the import", 60, idle);
    assert_eq!(missing(), 0);
    p.rig.app.toasts.clear();
    f.take();
    press(&mut p, "Play saved Moore");
    settle(&mut p, "the scan");
    look(&mut p, -97.48, 35.33, 10.4);
    p.rig.app.toasts.clear();
    p.shot("offline-map-desk-2");
    assert_eq!(asked_tiles(&f), 0);

    // Only its map goes, while it plays: the scans stay, and the map is the live one again.
    let used = store::with(|l| l.used()).unwrap();
    let alone = store::with(|l| l.map_alone(&id)).unwrap();
    p.rig.app.offline_action(Action::RemoveMap(id), &ctx);
    p.rest(5);
    assert_eq!(store::with(|l| l.used()), Some(used - alone));
    assert!(p.rig.app.vtiles.pack().is_none() && p.rig.app.replaying());
    assert!(case(|c| c.tally().whole()));
}

/// A terrain tile of level ground.
fn ground() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(256, 256, image::Rgb([129, 144, 0]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// What of `asked` is a request to the server of the picture maps.
fn imagery(asked: &[String]) -> usize {
    asked.iter().filter(|a| a.contains("arcgisonline")).count()
}

/// The page a chaser saves a route on: a style that may not be saved, the one that may, the app
/// killed half way, a full device, and the route driven with no signal.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR + HOOKECHO_OFM_DIR: run in its own process"]
fn gpu_offline_route_saved_within_the_rules_and_used_with_no_signal() {
    let d = Dir::new();
    let f = archive_feeds();
    serve(&f);
    f.on("tiles.openfreemap.org/planet", 200, JSON);
    let tiles = tiles();
    for (id, b) in &tiles {
        f.on(&format!("/{}/{}/{}.pbf", id.0, id.1, id.2), 200, b.clone());
    }
    f.on("terrarium", 200, ground());
    f.on("arcgisonline", 200, ground()); // or the ones in view are asked for again
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    p.rig.app.settings.archive.areas.map.width = 120.0;
    for v in &mut p.rig.app.views {
        v.basemap = crate::tiles::BasemapStyle::EsriImagery;
        v.camera.center = lonlat_to_world(-97.48, 35.33);
        v.camera.zoom = 9.0;
    }
    p.rest(30);
    let ctx = p.rig.ctx.clone();
    let maps = crate::app::PaletteAction::OpenWindow(crate::app::AppWindow::OfflineMaps);
    p.rig.app.apply_palette(maps, &ctx);
    p.rest(10);
    assert!(p.hears("On the map now: Esri"), "{:#?}", p.texts);
    p.tap("Make the panel taller");
    p.rest(10);
    f.take();
    press(&mut p, "Save an area or a route");
    p.rest(5);
    assert!(
        p.hears("The map on screen cannot be saved. Esri"),
        "{:#?}",
        p.texts
    );
    press(&mut p, "Along a route");
    p.rest(5);
    press(&mut p, "Add the middle of the map to the route");
    let map = p.find("Map area").unwrap().rect;
    p.tap_at(map.center() + egui::vec2(45.0, -25.0));
    p.rest(10);
    assert!(p.hears("2 points"), "{:#?}", p.texts);
    p.shot("offline-route-0-choose");
    assert!(p.hears("Map: about"), "{:#?}", p.texts);

    // A full device says so and asks for nothing.
    *store::TEST_FREE.lock().unwrap() = Some(store::RESERVE + 1000);
    p.rest(5);
    assert!(p.hears("This device has only"), "{:#?}", p.texts);
    *store::TEST_FREE.lock().unwrap() = None;
    p.rest(5);
    let asked = f.take();
    assert_eq!(
        imagery(&asked),
        0,
        "nothing of the picture map is asked for"
    );

    // The connection goes at zoom 11, and then the app is killed.
    f.on("/11/", 503, "");
    press(&mut p, "Save this map");
    p.until_long("the failure", 60, idle);
    p.rest(5);
    let id = store::with(|l| l.areas()[0].0.to_string()).unwrap();
    let of = |id: &str| {
        store::with(|l| {
            l.map(id)
                .map(|m| (m.missing().len(), m.missing_relief().len()))
        })
        .flatten()
        .unwrap()
    };
    let (left, ground) = of(&id);
    assert!(left > 10 && ground > 0, "{left} {ground}");
    assert!(p.hears("There is no connection to the map service"));
    p.rig.app.toasts.clear();
    p.shot("offline-route-1-cut");
    assert_eq!(imagery(&f.take()), 0);
    d.restart(&mut p);
    assert_eq!(of(&id), (left, ground));

    // Only the rest comes, never more than four at once.
    f.on("/11/", 200, "");
    for (id, b) in tiles.iter().filter(|t| t.0 .0 == 11) {
        f.on(&format!("/11/{}/{}.pbf", id.1, id.2), 200, b.clone());
    }
    f.take();
    press(&mut p, "Try again Chase area");
    p.until_long("the rest", 60, idle);
    let asked = f.take();
    let count = |what: &str| asked.iter().filter(|a| a.contains(what)).count();
    assert_eq!(
        (count("/11/"), count("terrarium")),
        (left, ground),
        "{asked:#?}"
    );
    assert_eq!((imagery(&asked), of(&id)), (0, (0, 0)));
    p.rest(5);
    assert!(p.hears("Complete"), "{:#?}", p.texts);

    // No signal at all, the app started again. The saved map is used, and says so.
    f.on("", 503, "");
    d.restart(&mut p);
    f.take();
    press(&mut p, "Use this map Chase area");
    p.rest(20);
    assert!(
        p.hears("On the map now: Chase area, saved map of 20 Dec 2026"),
        "{:#?}",
        p.texts
    );
    p.shot("offline-route-2-page");
    p.rig.app.offline_areas.open = false;
    p.tap("Close");
    look(&mut p, -97.3, 35.42, 9.0);
    p.rig.app.toasts.clear();
    p.shot("offline-route-3-map");
    assert_eq!(asked_tiles(&f), 0);
    let http = p.rig.app.http.clone();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let high = rt.block_on(crate::elevation::elevation_m(&http, 35.33, -97.48));
    assert_eq!(high, Some(400.0), "terrain from the saved map");

    // Back on the live map, the vector style draws its saved pieces, and coarser ones beside.
    p.rig.app.settings.archive.areas.used = None;
    for v in &mut p.rig.app.views {
        v.basemap = crate::tiles::BasemapStyle::Dark;
    }
    look(&mut p, -97.48, 35.33, 10.4);
    p.rig.app.offline_areas.open = true;
    p.rest(10);
    assert!(p.hears("from your saved maps"), "{:#?}", p.texts);
    look(&mut p, -97.9, 35.0, 10.4);
    assert!(p.hears("no connection: saved pieces"), "{:#?}", p.texts);

    // Removed, nothing of it is left.
    press(&mut p, "Remove Chase area");
    p.rest(5);
    press(&mut p, "Remove it");
    p.rest(5);
    assert_eq!(store::with(|l| (l.areas().len(), l.used())), Some((0, 0)));
}

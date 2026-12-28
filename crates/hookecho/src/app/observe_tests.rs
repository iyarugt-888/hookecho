//! The combined view, used as on a phone and on a desktop, on the evening of 6 May 2024 over
//! Oklahoma: KTLX's scans, GOES-16's visible and infrared and its lightning, as their public
//! stores hold them (`HOOKECHO_OBS_DIR`, a file each, `/` in its name written `~`). The sun sets
//! during it.

use super::super::observe::{Imagery, Layout, Sat, Step};
use super::archive::*;
use super::*;
use crate::render::FieldLayer as FL;
use chrono::{DateTime, TimeZone, Utc};

fn at(h: u32, m: u32, s: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, 5, 7, h, m, s).unwrap()
}

/// Every file at its own address, and the listings they are found by.
pub(super) fn evening(f: &Feeds) {
    let dir = std::env::var("HOOKECHO_OBS_DIR").expect("HOOKECHO_OBS_DIR");
    let mut files: Vec<(String, std::path::PathBuf)> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| {
            let name = e.file_name().into_string().unwrap();
            (name.replace('~', "/"), e.path())
        })
        .collect();
    files.sort();
    f.on("list-type=2", 200, "<ListBucketResult></ListBucketResult>");
    for prefix in [
        "ABI-L2-CMIPC/2024/128/00/",
        "ABI-L2-CMIPM/2024/128/00/OR_ABI-L2-CMIPM1-M",
        "GLM-L2-LCFA/2024/128/00/",
        "2024/05/07/KTLX",
    ] {
        let mine = files.iter().filter(|(n, _)| n.starts_with(prefix));
        let rows: String = mine
            .map(|(n, p)| {
                let size = p.metadata().unwrap().len();
                format!("<Contents><Key>{n}</Key><Size>{size}</Size></Contents>")
            })
            .collect();
        assert!(!rows.is_empty(), "{prefix}");
        let xml =
            format!("<ListBucketResult><IsTruncated>false</IsTruncated>{rows}</ListBucketResult>");
        f.on(&format!("prefix={prefix}"), 200, xml);
    }
    for (name, path) in files {
        f.on(&name, 200, std::fs::read(path).unwrap());
    }
}

pub(super) fn open(p: &mut Phone, time: DateTime<Utc>) {
    p.draws = true;
    let v = &mut p.rig.app.views[0];
    v.site = Some("KTLX".into());
    v.timeline.seek_to_valid_time("KTLX", time);
    v.camera.center = crate::render::mercator::lonlat_to_world(-97.6, 35.5);
    v.camera.zoom = 7.0;
    v.camera_placed = true;
    p.rig.app.settings.goes_sector = wxdata::goes_abi::Sector::Conus;
    p.rig.app.settings.blend_frames = false;
}

fn sat(p: &Phone, idx: usize, layer: FL) -> Sat {
    p.rig.app.sat_shown(idx, layer)
}

fn shown_scan(p: &Phone, idx: usize, layer: FL) -> bool {
    matches!(sat(p, idx, layer), Sat::Shown(_))
}

/// Scroll the card to `name` and press it.
fn in_card(p: &mut Phone, name: &str) {
    let card = p.find("Scans of the hour").unwrap().rect;
    let inside = egui::pos2(card.center().x, card.bottom() + 120.0);
    for _ in 0..20 {
        let low = p.screen().bottom() - 70.0;
        let there = p.items.iter().find(|i| i.name.contains(name));
        if there.is_some_and(|i| i.rect.top() > card.bottom() + 40.0 && i.rect.bottom() < low) {
            break;
        }
        p.scroll(inside, -80.0);
        p.rest(3);
    }
    p.tap(name);
    p.rest(5);
}

#[test]
#[ignore = "needs HOOKECHO_OBS_DIR"]
fn gpu_observe_phone_through_sunset() {
    let f = archive_feeds();
    evening(&f);
    // A scan that is late: the radar must not wait for it.
    f.rule(
        "C02_G16_s20241280006",
        200,
        Vec::new(),
        Duration::ZERO,
        true,
    );
    let mut p = Phone::new(390.0, 844.0);
    open(&mut p, at(0, 7, 9));
    p.until_long("the radar", 60, |p| shown(p, 0).is_some());
    p.shot("observe-0-before");
    let before = p.rig.app.capture_workspace();

    p.tap("Settings, tools, share and help");
    p.rest(5);
    press(&mut p, "Radar, satellite and lightning");
    p.until("two panes", |p| p.rig.app.views.len() == 2);
    p.until("it says so", |p| p.says("GOES-East visible: loading"));
    assert_eq!(
        shown(&p, 0).as_deref(),
        Some("000709"),
        "the radar is there"
    );
    // The late scan comes empty, then whole when it is asked for again.
    f.release("C02_G16_s20241280006");
    p.shot("observe-1-loading");
    p.tap("Next radar scan");
    p.until_long("the scan before 00:14:47", 60, |p| {
        shown_scan(p, 1, FL::GoesVisible)
    });
    p.until_long("lightning", 60, |p| p.rig.app.lightning_read().is_some());
    p.until("the radar", |p| shown(p, 0).as_deref() == Some("001447"));
    assert!(p.says("GOES-East visible"), "{:#?}", p.texts);
    let c = p.rig.app.lightning_read().unwrap();
    assert_eq!((c.files, c.missing), (31, 0));
    let (on, _) = p.rig.app.flashes_seen((-97.6, 35.5), 25.0);
    assert!(on > 10, "{on}");
    p.rest(20);
    p.shot("observe-2-side");

    // Its controls: a divider, and what each layer holds.
    p.tap("Layout, imagery and layer times");
    p.rest(5);
    p.tap("Divider");
    p.until("the divider", |_| {
        super::super::pane_swipe::current().is_some()
    });
    p.rest(20);
    assert_eq!(p.rig.app.settings.observe.layout, Layout::Divider);
    p.shot("observe-3-controls");
    p.tap("Fewer options");
    p.rest(20);
    p.shot("observe-4-divider");

    // Through sunset by the radar's own scans: the visible gives way to the infrared.
    for _ in 0..4 {
        p.tap("Next radar scan");
        p.rest(5);
        p.until_long("every layer", 60, |p| {
            shown(p, 0) == Some(selected(p, 0))
                && !matches!(sat(p, 1, p.rig.app.band_shown(1).0), Sat::Loading)
        });
    }
    assert_eq!(shown(&p, 0).as_deref(), Some("003904"));
    assert_eq!(p.rig.app.imagery_panes(), [(1, FL::GoesIr)]);
    assert_eq!(sat(&p, 1, FL::GoesIr), Sat::Shown(at(0, 42, 36)));
    p.rest(20);
    p.shot("observe-5-night");

    // Visible all the same: its scans end at 00:31, and the map says there is none.
    p.rig.app.settings.observe.imagery = Imagery::Visible;
    p.tap("Next radar scan");
    p.until_long("no scan", 60, |p| {
        matches!(sat(p, 1, FL::GoesVisible), Sat::None(Some(t)) if (t - at(0, 32, 36)).num_seconds().abs() < 2)
    });
    p.until("it is said", |p| p.says("no scan within 10 min, nearest"));
    p.rest(10);
    p.shot("observe-6-none");

    // By the satellite's own scans, one map, half see-through; kept, and closed.
    p.rig.app.settings.observe.imagery = Imagery::Auto;
    p.rig.app.settings.observe.step = Step::Satellite;
    p.tap("Layout, imagery and layer times");
    p.rest(5);
    p.tap("One map");
    p.until("one map", |p| p.rig.app.views.len() == 1);
    p.rig.app.set_imagery_opacity(0.7);
    p.tap("Previous satellite scan");
    p.until_long("a satellite time", 60, |p| {
        p.rig.app.observe_clock() == Some(at(0, 42, 36)) && shown_scan(p, 0, FL::GoesIr)
    });
    p.until("the nearest radar", |p| {
        shown(p, 0).as_deref() == Some("004540")
    });
    in_card(&mut p, "Save this view");
    p.tap("Fewer options");
    p.rest(20);
    p.shot("observe-7-one-map");
    assert_eq!(
        p.rig
            .app
            .beside_radar()
            .unwrap()
            .matches("GOES-East infrared 7:42:36")
            .count(),
        1
    );

    p.tap("Close the combined view");
    p.rest(5);
    let after = p.rig.app.capture_workspace();
    assert_eq!(after.panes.len(), before.panes.len());
    assert_eq!(after.fields_on, before.fields_on);
    assert_eq!(after.overlays_on, before.overlays_on);
    assert_eq!(after.link_times, before.link_times);

    // Opened again as it was saved.
    let ws = p.rig.app.settings.workspaces.first().unwrap().clone();
    assert_eq!(ws.name, "Radar and satellite 1");
    let ws: crate::workspace::Workspace =
        serde_json::from_str(&serde_json::to_string(&ws).unwrap()).unwrap();
    p.rig.app.settings.observe = Default::default();
    p.rig.app.set_imagery_opacity(1.0);
    let ctx = p.rig.ctx.clone();
    p.rig.app.apply_workspace(&ws, &ctx);
    p.rest(5);
    assert_eq!(p.rig.app.settings.observe.layout, Layout::OneMap);
    assert_eq!(p.rig.app.settings.observe.step, Step::Satellite);
    assert_eq!(p.rig.app.imagery_opacity(), 0.7);
    assert!(p.says("Radar") && p.rig.app.observe.on);

    // Live has nothing here to give: it says that, and stays usable.
    p.until("the scan list fails or is empty", |p| {
        p.hears("Play every layer")
    });
}

#[test]
#[ignore = "needs HOOKECHO_OBS_DIR"]
fn gpu_observe_desk_sector_play_and_panes() {
    let f = archive_feeds();
    evening(&f);
    let mut p = Phone::desk(1440.0, 900.0);
    open(&mut p, at(0, 14, 47));
    p.until_long("the radar", 60, |p| shown(p, 0).is_some());
    p.rig.app.open_observe();
    p.until_long("both", 60, |p| shown_scan(p, 1, FL::GoesVisible));
    p.tap("Layout, imagery and layer times");
    p.rest(5);
    p.tap("Three");
    p.until_long("visible and infrared", 60, |p| {
        shown_scan(p, 1, FL::GoesVisible) && shown_scan(p, 2, FL::GoesIr)
    });
    p.until_long("lightning", 60, |p| p.rig.app.lightning_read().is_some());
    p.rest(30);
    p.shot("observe-desk-0-three");

    // The box NOAA scans every minute, where its scans are.
    p.rig.app.settings.goes_sector = wxdata::goes_abi::Sector::Meso1;
    p.rig.app.set_observe_clock(Some(at(0, 12, 0)));
    p.until_long("the minute scans", 60, |p| {
        [(1, FL::GoesVisible), (2, FL::GoesIr)]
            .iter()
            .all(|(i, l)| matches!(sat(p, *i, *l), Sat::Shown(t) if (t - at(0, 12, 25)).num_seconds().abs() < 60))
    });
    p.rest(20);
    p.shot("observe-desk-1-sector");
    p.rig.app.settings.goes_sector = wxdata::goes_abi::Sector::Conus;

    // Played by the satellite: every step waits for its scan.
    p.rig.app.settings.observe.imagery = Imagery::Infrared;
    p.rig.app.settings.observe.step = Step::Satellite;
    p.rig.app.settings.observe.speed = 8.0;
    p.tap("Side by side");
    p.rest(5);
    p.tap("Play every layer");
    let mut seen = std::collections::BTreeSet::new();
    p.until_long("a pass", 60, |p| {
        if let (Some(c), Sat::Shown(t)) = (
            p.rig.app.observe_clock(),
            sat(p, 1, p.rig.app.band_shown(1).0),
        ) {
            seen.insert((c, t));
        }
        seen.iter()
            .map(|(c, _)| c)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            >= 6
    });
    assert!(
        seen.iter()
            .all(|(c, t)| (*c - *t).num_minutes().abs() <= 10),
        "{seen:?}"
    );
    p.tap("Pause");
    p.rest(5);
    assert!(!p.rig.app.observe_playing());

    // Apart, the imagery keeps its time as the radar goes on.
    p.rig.app.set_observe_clock(Some(at(0, 21, 17)));
    p.until_long("the two", 60, |p| shown(p, 0).as_deref() == Some("002026"));
    in_card(&mut p, "Every pane on one time");
    p.rest(5);
    assert!(!p.rig.app.link_times);
    let kept = p.rig.app.model_target_time(1);
    p.rig.app.active = 0;
    p.rig.app.set_observe_clock(Some(at(0, 0, 47)));
    p.until_long("the radar alone", 60, |p| {
        shown(p, 0).as_deref() == Some("000047")
    });
    assert_eq!(p.rig.app.model_target_time(1), kept);

    // Another tool's panes end it, without what it added.
    p.rig.app.set_pane_count(4);
    p.rest(5);
    assert!(!p.rig.app.observe.on);
    assert!(p.rig.app.views.iter().all(|v| v.show_radar));
}

/// Now, from the public stores themselves. Needs the network: `HOOKECHO_UPSTREAM=<proxy>`.
#[test]
#[ignore = "network"]
fn live_observe_now() {
    let f = archive_feeds();
    f.relay(std::env::var("HOOKECHO_UPSTREAM").unwrap());
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    let v = &mut p.rig.app.views[0];
    v.site = Some("KTLX".into());
    v.camera.center = crate::render::mercator::lonlat_to_world(-97.6, 35.5);
    v.camera.zoom = 6.0;
    v.camera_placed = true;
    p.rig.app.open_observe();
    let layer = |p: &Phone| p.rig.app.band_shown(1).0;
    p.until_long("the satellite", 90, |p| shown_scan(p, 1, layer(p)));
    p.until_long("lightning", 60, |p| p.rig.app.lightning_read().is_some());
    p.until_long("the scans", 60, |p| {
        !p.rig.app.ticks(Step::Satellite).is_empty()
    });
    println!("sun {:.0}", p.rig.app.band_shown(1).1);
    println!("{:?}", p.rig.app.imagery_line(1, layer(&p)));
    println!("{:?}", p.rig.app.lightning_read());
    println!("{:?}", p.rig.app.ticks(Step::Satellite));
    p.rest(10);
    p.shot("observe-live");
    // Back one scan of the satellite, and live again.
    p.rig.app.settings.observe.step = Step::Satellite;
    p.rest(2);
    p.tap("Previous satellite scan");
    p.until_long("the scan before", 90, |p| {
        p.rig.app.observe_clock().is_some() && shown_scan(p, 1, layer(p))
    });
    println!("{:?}", p.rig.app.imagery_line(1, layer(&p)));
    p.tap("Return to live");
    p.until_long("live", 90, |p| {
        p.rig.app.observe_clock().is_none() && shown_scan(p, 1, layer(p))
    });
    println!("{:?}", p.rig.app.imagery_line(1, layer(&p)));
}

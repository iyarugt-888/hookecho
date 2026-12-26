//! Inspecting a real 3D volume on a phone (the desktop build at a phone's size).
use super::super::super::volume_inspect::SavedVolumeView;
use super::super::*;
use super::Phone;
use wxdata::xsection::PointSample;

/// A phone in 3D on the first two Moore scans.
fn phone(w: f32, h: f32) -> Phone {
    let mut p = Phone::new(w, h);
    let moore = std::path::PathBuf::from(std::env::var("HOOKECHO_MOORE_DIR").unwrap());
    let rt = tokio::runtime::Runtime::new().unwrap();
    for name in &KTLX[..2] {
        let bytes = std::fs::read(moore.join(name)).unwrap();
        let scan = rt.block_on(wxdata::level2::scan_from_volume_bytes(name, bytes));
        let scan = Arc::new(scan.unwrap());
        p.rig.app.scan_cache.put(name.to_string(), scan);
    }
    p.rig.set_site(0, "KTLX", &KTLX[..2]);
    p.rig.app.views[0].camera = Camera::at_lonlat(-97.5, 35.33, 9.6);
    p.draws = true;
    p.until("the scan", |p| p.rig.app.views[0].volume.is_some());
    p
}

fn full(p: &Phone) -> bool {
    let app = &p.rig.app;
    let key = app.current_smooth_key(0);
    key.is_some() && app.smooth_vol_key[0] == key
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_volume_cut_on_a_phone() {
    let mut p = phone(390.0, 844.0);
    p.insets = [0.0, 47.0, 0.0, 34.0];
    p.rest(9);
    p.rig.app.views[0].set_map_3d(true);
    p.rest(9);
    p.shot("cut-0-before");
    p.tap("Cut and read");
    let mut quick = None;
    p.until("the full volume", |p| {
        if p.rig.app.smooth_vol_preview[0].is_some() && quick.is_none() {
            quick = p.rig.app.smooth_vol_preview[0].clone();
            assert!(p.says("Preview") || p.says("Building"), "{:#?}", p.texts);
        }
        full(p)
    });
    let quick = quick.expect("a preview came first");
    assert_eq!(quick.source.name, KTLX[0]);
    p.rest(6);
    assert!(!p.says("Preview"), "gone with the full volume");
    p.shot("cut-1-open");

    // A tap on the section reads the gates themselves.
    let panel = p.find("Section along the cut").expect("the section").rect;
    p.tap_at(panel.center() + egui::vec2(-0.2 * panel.width(), 0.36 * panel.height()));
    p.rest(4);
    let read = |p: &mut Phone| {
        let at = p.rig.app.views[0].map_3d.cut_point.expect("a cursor");
        let ll = p.rig.app.cut(0).unwrap().ground(at.along_km);
        let vol = p.rig.app.views[0].volume.as_mut().unwrap();
        let tilts = vol.moment_tilts(Moment::Reflectivity);
        wxdata::xsection::read_at(&tilts, ll[0], ll[1], f64::from(at.height_km))
    };
    let r = read(&mut p);
    println!("read {r:?}; {:?}", p.texts);
    if let PointSample::Value { value, .. } = r.sample {
        assert!(p.says(&format!("{value:.1} dBZ")), "{:#?}", p.texts);
    }
    assert!(p.says("above the radar") && p.says("scanned"));
    p.shot("cut-2-read");
    // High above every storm: no beam, said as that and not as nothing measured.
    let panel = p.find("Section along the cut").unwrap().rect;
    p.tap_at(egui::pos2(panel.center().x, panel.top() + 2.0));
    p.rest(4);
    let top = read(&mut p);
    let said = match top.sample {
        PointSample::NotScanned => "Not scanned",
        PointSample::BelowThreshold => "No echo: scanned",
        other => panic!("{other:?} at 18 km"),
    };
    assert!(p.says(said), "{said}: {:#?}", p.texts);

    // A tap on the cut in the 3D view moves the same cursor.
    let before = p.rig.app.views[0].map_3d.cut_point;
    p.tap_at(egui::pos2(215.0, 330.0));
    p.rest(4);
    let after = p.rig.app.views[0].map_3d.cut_point;
    println!("3D tap: {before:?} -> {after:?}");
    assert_ne!(before, after, "the tap landed on the cut");
    p.shot("cut-3-tap");

    // The top handle down: the volume and the section lose the altitudes above it.
    let grip = p.find("Top of the altitudes shown").expect("handle").rect;
    let from = egui::pos2(grip.center().x, grip.bottom() - 10.0);
    p.drag(from, from + egui::vec2(0.0, 60.0), 8);
    p.rest(6);
    let [.., low, high] = p.rig.app.views[0].map_3d.clip;
    assert!(low == 0.0 && (0.3..0.6).contains(&high), "{low} {high}");
    // The handle on the map slides the cut.
    let handle = p
        .find("Drag to slide the cut")
        .expect("map handle")
        .rect
        .center();
    let was = p.rig.app.views[0].map_3d.plane.unwrap().offset;
    p.drag(handle, handle + egui::vec2(0.0, -40.0), 8);
    p.rest(6);
    let now = p.rig.app.views[0].map_3d.plane.unwrap().offset;
    println!("offset {was} -> {now}");
    assert!(now > was, "pushed away from the viewer");
    assert!(full(&p), "no new volume for a moved cut");
    p.shot("cut-4-clipped");

    // Folded, only the reading stays; the bottom row never moved.
    p.tap("Fold the cut's controls");
    p.rest(6);
    assert!(p.find("Section along the cut").is_none());
    assert!(p.find("Forecast models and products").is_some());
    p.shot("cut-5-folded");
    p.tap("Show the cut's controls");

    // The view is kept: another start, and the next pane, have it.
    p.rig.app.views[0].camera.bearing = 35.0;
    p.rest(9);
    let kept = SavedVolumeView::of(&p.rig.app.views[0]);
    assert_eq!(p.rig.app.settings.volume_views[0], kept);
    let text = serde_json::to_string(&p.rig.app.settings).unwrap();
    let read: Settings = serde_json::from_str(&text).unwrap();
    let mut v = MapView::new(Some("KTLX".into()), Camera::at_lonlat(-97.5, 35.3, 8.0));
    read.volume_views[0].apply(&mut v);
    v.set_map_3d(true);
    assert_eq!(SavedVolumeView::of(&v), kept);
    let snap = crate::workspace::PaneSnap::capture(&p.rig.app.views[0]);
    let mut w = MapView::new(Some("KTLX".into()), Camera::at_lonlat(-97.5, 35.3, 8.0));
    snap.apply(&mut w);
    assert_eq!(w.map_3d.clip, p.rig.app.views[0].map_3d.clip);

    // Turned on its side it still fits, and closing puts the tilts and the whole volume back.
    p.turn(844.0, 390.0);
    p.rest(9);
    p.shot("cut-6-landscape");
    p.tap("Close the volume cut");
    p.rest(9);
    let m = &p.rig.app.views[0].map_3d;
    assert!(m.enabled && !m.inspect && m.plane.is_none());
    assert_eq!(m.representation, Map3dRepresentation::ObservedSweeps);
    assert!(p.find("Cut and read").is_some());
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_volume_cut_without_3d_textures() {
    let mut p = phone(320.0, 480.0);
    p.rig.app.volume3d_supported = false;
    p.rig.app.views[0].set_map_3d(true);
    p.rest(9);
    p.tap("Cut and read");
    p.until("the section", |p| p.find("Section along the cut").is_some());
    let m = &p.rig.app.views[0].map_3d;
    assert_eq!(m.representation, Map3dRepresentation::ObservedSweeps);
    let panel = p.find("Section along the cut").unwrap().rect;
    p.tap_at(panel.center() + egui::vec2(0.0, 0.38 * panel.height()));
    p.rest(4);
    assert!(p.says("above the radar"), "{:#?}", p.texts);
    assert!(p.says("No solid volume on this device"));
    p.shot("cut-7-small");
}

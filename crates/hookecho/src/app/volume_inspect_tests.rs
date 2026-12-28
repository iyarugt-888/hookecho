//! Inspecting a real 3D volume on a phone (the desktop build at a phone's size).
use super::super::super::volume_inspect::SavedVolumeView;
use super::super::*;
use super::Phone;
use wxdata::columns::{Gate, Place, Support};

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
        Place::new(&tilts, ll[0], ll[1]).support(at.height_km)
    };
    let r = read(&mut p);
    println!("read {r:?}; {:?}", p.texts);
    if let Support::In(b) = r {
        if let Gate::Value(value) = b.gate {
            assert!(p.says(&format!("{value:.1} dBZ")), "{:#?}", p.texts);
        }
        assert!(
            p.says(&format!("Gate {}, ", b.at.gate + 1)),
            "{:#?}",
            p.texts
        );
    }
    assert!(p.says("above the radar") && p.says("scanned"));
    p.shot("cut-2-read");
    // High above every storm: no beam, said as that and not as nothing measured.
    let panel = p.find("Section along the cut").unwrap().rect;
    p.tap_at(egui::pos2(panel.center().x, panel.top() + 2.0));
    p.rest(4);
    let top = read(&mut p);
    let said = match top {
        Support::Over => "Not measured: over the highest beam",
        Support::In(b) if b.gate == Gate::NoEcho => "No echo",
        Support::Between { .. } => "Not measured: no beam here",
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

/// The gate the texts of a reading name, `(elevation, "Gate ..." line)`.
fn gates_said(p: &Phone) -> Vec<String> {
    let lines = p.texts.iter().flat_map(|t| t.lines());
    let mut out: Vec<String> = (lines.filter(|l| l.starts_with("Gate ")))
        .map(str::to_owned)
        .collect();
    out.dedup();
    out
}

/// One gate, one value: the volume, the cut, the section page and the pin agree on the real scan,
/// while the scene is turned, the section moved and the scans stepped.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_volume_one_gate_in_every_view() {
    let mut p = phone(390.0, 844.0);
    p.insets = [0.0, 47.0, 0.0, 34.0];
    p.rig.app.views[0].set_map_3d(true);
    p.rest(5);
    p.tap("Cut and read");
    p.until_long("the full volume", 90, full);
    p.rest(5);
    p.shot("probe-0-measured");

    // Every voxel the screen's volume holds, against the gates themselves.
    let key = p.rig.app.current_smooth_key(0).unwrap();
    assert!(!key.fill);
    let frame = p.rig.app.loop3d[0].smooth.get(&key).cloned().unwrap();
    let up = &frame.upload;
    let vol = p.rig.app.views[0].volume.as_mut().unwrap();
    let tilts = vol.moment_tilts(Moment::Reflectivity);
    let radar = [f64::from(tilts[0].radar_lon), f64::from(tilts[0].radar_lat)];
    let (n, nz, dz) = (
        up.n as usize,
        up.nz as usize,
        up.top_km / (up.nz - 1) as f32,
    );
    let (mut same, mut other, mut air) = (0u32, 0u32, 0u32);
    for j in (0..n).step_by(11) {
        for i in (0..n).step_by(7) {
            let km = |i: usize| f64::from(up.half_km) * (2.0 * i as f64 / (n - 1) as f64 - 1.0);
            let (x, y) = (km(i), km(j));
            if x.hypot(y) < 1.0 {
                continue;
            }
            let ll = crate::geo::destination_point(radar, x.atan2(y).to_degrees(), x.hypot(y));
            let place = Place::new(&tilts, ll[0], ll[1]);
            for k in 0..nz {
                let got = up.data[2 * (i + n * j + n * n * k)];
                match place.support(k as f32 * dz) {
                    Support::In(b) => {
                        let s = tilts.iter().find(|s| s.elevation_deg == b.elevation_deg);
                        let s = s.unwrap();
                        let cell = usize::from(b.at.row) * s.gate_count + usize::from(b.at.gate);
                        let code = s.data[cell];
                        let same_gate = got == if code < 2 { 0 } else { code };
                        same += u32::from(same_gate);
                        other += u32::from(!same_gate);
                    }
                    _ if got >= 2 => {
                        // Only the voxel beside a beam, never the open air between two.
                        let near = wxdata::columns::nearest(&place.beams, k as f32 * dz).unwrap();
                        let off = (near.height_km - k as f32 * dz).abs() - near.half_km;
                        assert!(off <= dz / 2.0 + 1e-3, "{off} km from any beam");
                    }
                    _ => air += 1,
                }
            }
        }
    }
    println!("voxels in a beam: {same} its own gate, {other} not; {air} empty where none passed");
    // A place on the edge of two gates may go either way by its rounding.
    assert!(same > 100_000 && other * 500 < same, "{same} {other}");

    // A value on the cut, checked against the test's own beam arithmetic, then pinned.
    let core = [-97.52, 35.31];
    p.rig.app.pin_at(0, core, 2.0);
    p.rest(4);
    p.tap("Cut through the pin");
    p.rest(6);
    let height = |p: &Phone| {
        p.rig
            .app
            .pin_height(0, &p.rig.app.views[0].map_3d.pin.unwrap())
    };
    assert!((height(&p) - 2.0).abs() < 1e-3);
    let own = super::section::gate(&mut p, Moment::Reflectivity, core, 2.0).expect("a beam");
    let value = format!("{:.1} dBZ", own.1.expect("echo"));
    assert!(
        p.says(&format!("Pinned \u{b7} KTLX \u{b7} {value}")),
        "{:#?}",
        p.texts
    );
    let first = gates_said(&p);
    assert_eq!(first.len(), 1, "cursor and pin on one gate: {first:?}");
    p.shot("probe-1-pinned");

    // Turned, and the cut swung about the pin: the same gate.
    p.rig.app.views[0].camera.bearing = 60.0;
    p.rest(5);
    assert_eq!(gates_said(&p), first);
    p.tap("Cut through the pin");
    p.rest(5);
    let cut = p.rig.app.cut(0).unwrap();
    assert!(crate::geo::great_circle(cut.ground(cut.along(core)), core).0 < 0.2);
    p.shot("probe-2-turned");

    // The next scan has its own gate and time there; the one before comes back as it was.
    let step = |p: &mut Phone, i: usize| {
        p.rig.app.views[0].timeline.playhead = i;
        p.until_long("the scan", 90, |p| {
            p.rig.app.views[0]
                .volume
                .as_ref()
                .is_some_and(|v| v.name == KTLX[i])
                && full(p)
        });
        p.rest(6);
    };
    step(&mut p, 1);
    let next = super::section::gate(&mut p, Moment::Reflectivity, core, 2.0).expect("a beam");
    let said = next.1.map_or("No echo".into(), |v| format!("{v:.1} dBZ"));
    assert!(
        p.says(&format!("Pinned \u{b7} KTLX \u{b7} {said}")),
        "{said}: {:#?}",
        p.texts
    );
    assert_ne!(own.2, next.2);
    p.shot("probe-3-next");
    step(&mut p, 0);
    assert!(p.says(&format!("Pinned \u{b7} KTLX \u{b7} {value}")));
    assert_eq!(gates_said(&p), first);

    // Filled is an estimate, said so, and the reading of a measured place does not change.
    let gap = {
        let vol = p.rig.app.views[0].volume.as_mut().unwrap();
        let tilts = vol.moment_tilts(Moment::Reflectivity);
        let place = Place::new(&tilts, core[0], core[1]);
        (20..100)
            .map(|h| h as f32 / 10.0)
            .find(|h| {
                matches!(place.support(*h), Support::Between { .. }) && place.estimate(*h).is_some()
            })
            .expect("a gap over the storm")
    };
    p.rig.app.pin_at(0, core, gap);
    p.rest(3);
    p.tap("Cut through the pin");
    p.rest(5);
    assert!(
        p.says("Pinned \u{b7} KTLX \u{b7} Not measured: no beam here"),
        "{:#?}",
        p.texts
    );
    assert!(!p.says("estimate from the beams"));
    p.tap("Fill between beams");
    p.until_long("the filled volume", 90, full);
    p.rest(5);
    assert!(p.says("Not measured: no beam here"), "filled or not");
    assert!(
        p.says("estimate from the beams around it"),
        "{:#?}",
        p.texts
    );
    p.shot("probe-4-filled");
    p.tap("Fill between beams");
    p.until("measured again", full);

    // Over the radar: the cone of silence, said as that.
    p.rig.app.pin_at(0, [-97.2775, 35.36], 10.0);
    p.rest(3);
    p.tap("Cut through the pin");
    p.rest(5);
    p.shot("probe-4b-cone");
    assert!(
        p.says("Not measured: over the highest beam"),
        "{:#?}",
        p.texts
    );
    assert!(p.says("cone of silence"));

    // The section page, moved through the pin, reads the pin's gate.
    p.rig.app.pin_at(0, core, 2.0);
    p.tap("Cut through the pin");
    p.rest(3);
    p.tap("Fold the cut's controls");
    p.rig.app.views[0].camera = Camera::at_lonlat(-97.45, 35.24, 10.4);
    p.rig.app.views[0].camera.pitch = 62.0;
    p.rest(9);
    p.shot("probe-4c-face");
    p.rig.app.views[0].set_map_3d(false);
    p.rest(5);
    let ctx = p.rig.ctx.clone();
    let line = xsection_edit::SectionLine::centred([-97.7, 35.4], 70.0, 60.0);
    p.rig.app.set_xsection_line(0, line, &ctx);
    p.rest(9);
    p.activate("Through the pin");
    p.rest(9);
    p.shot("probe-5-section");
    p.tap("Make the panel taller");
    p.rest(9);
    assert!(p.says(&value), "{:#?}", p.texts);
    assert_eq!(gates_said(&p), first, "the section page and the pin");
}

/// What a device without 3D textures gets: the cut's face over the whole tilts, the same reading.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_volume_probe_without_3d_textures() {
    let mut p = phone(390.0, 844.0);
    p.rig.app.volume3d_supported = false;
    p.rig.app.views[0].set_map_3d(true);
    p.rest(5);
    p.tap("Cut and read");
    let core = [-97.52, 35.31];
    p.rig.app.pin_at(0, core, 2.0);
    p.until("the pin", |p| p.says("Pinned"));
    p.tap("Cut through the pin");
    p.rest(9);
    let own = super::section::gate(&mut p, Moment::Reflectivity, core, 2.0).expect("a beam");
    let value = format!("{:.1} dBZ", own.1.expect("echo"));
    assert!(
        p.says(&format!("Pinned \u{b7} KTLX \u{b7} {value}")),
        "{:#?}",
        p.texts
    );
    p.shot("probe-6-no-3d");
}

/// Building and drawing the volume filled and measured, over the recorded scans.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR, release: a timing"]
fn gpu_volume_measured_costs() {
    let mut p = phone(390.0, 844.0);
    p.rig.app.views[0].set_map_3d(true);
    p.rest(5);
    p.tap("Cut and read");
    p.until_long("the full volume", 120, full);
    let scan = Arc::clone(&p.rig.app.views[0].volume.as_ref().unwrap().scan);
    for lap in 0..3 {
        for measured in [false, true] {
            p.rig.app.views[0].map_3d.measured = measured;
            p.until_long("the volume", 120, full);
            p.rest(5);
            let spec = p.rig.app.smooth_spec(0, false).unwrap();
            let policy = p.rig.app.shown_volume_key(0).unwrap().policy;
            let sweeps = crate::loop3d::Sweeps::Scan(Arc::clone(&scan));
            let tilts = crate::loop3d::prepare_tilts(sweeps, &spec, policy).unwrap();
            let t = Instant::now();
            let made = crate::loop3d::resample(&tilts, &spec, &|| true).unwrap();
            let build = t.elapsed().as_millis();
            let mut frames: Vec<f64> = (0..24)
                .map(|i| {
                    p.rig.app.views[0].camera.bearing = f32::from(i as u8) * 3.0;
                    let t = Instant::now();
                    p.rest(1);
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            frames.sort_by(f64::total_cmp);
            let of = (made.upload.n, made.upload.nz);
            let mib = made.upload.data.len() as f64 / f64::from(1 << 20);
            println!(
                "lap {lap} measured {measured}: grid {of:?}, {mib:.1} MiB, build {build} ms, frame {:.1} ms",
                frames[12]
            );
        }
    }
}

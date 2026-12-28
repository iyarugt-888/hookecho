//! The section page on a phone over the Moore scans of 2013-05-20: through a storm, read, followed
//! from scan to scan and through the time-height history.

use super::super::super::section_tool::HeightRef;
use super::archive::{archive_feeds, serve, settle, shown};
use super::storms::{measured, moore_event, press, read_all, watch, HOOK, SOUTH};
use super::*;
use crate::storm_scans::Link;

/// The gate a beam of the shown scan measured at a height over a place, worked out here from the
/// decoded sweeps alone: `(elevation, value or none, ms)`.
pub(super) fn gate(
    p: &mut Phone,
    moment: Moment,
    ll: [f64; 2],
    km: f64,
) -> Option<(f32, Option<f32>, i64)> {
    const R: f64 = 6371.0;
    let vol = p.rig.app.views[0].volume.as_mut().unwrap();
    let sweeps = match moment {
        Moment::Velocity => vol.velocity_tilts_dealiased(),
        m => vol.moment_tilts(m),
    };
    let (ground, az) = {
        let s = &sweeps[0];
        let (la0, lo0) = (
            f64::from(s.radar_lat).to_radians(),
            f64::from(s.radar_lon).to_radians(),
        );
        let (la, lo) = (ll[1].to_radians(), ll[0].to_radians());
        let h = ((la - la0) / 2.0).sin().powi(2)
            + la0.cos() * la.cos() * ((lo - lo0) / 2.0).sin().powi(2);
        let y = (lo - lo0).sin() * la.cos();
        let x = la0.cos() * la.sin() - la0.sin() * la.cos() * (lo - lo0).cos();
        (
            2.0 * R * h.sqrt().asin(),
            y.atan2(x).to_degrees().rem_euclid(360.0),
        )
    };
    let re = R * 4.0 / 3.0;
    let mut best: Option<(f64, f32, Option<f32>, i64)> = None;
    for s in &sweeps {
        let e = f64::from(s.elevation_deg).to_radians();
        // Slant range to the beam over `ground`, by stepping: slow and plain.
        let over = |r: f64| re * (r * e.cos()).atan2(re + r * e.sin());
        let mut r = ground;
        for _ in 0..40 {
            r += ground - over(r);
        }
        let up = (r * r + re * re + 2.0 * r * re * e.sin()).sqrt() - re;
        if (up - km).abs() > r * 0.475f64.to_radians().tan() {
            continue;
        }
        let g = ((r - f64::from(s.first_gate_km)) / f64::from(s.gate_interval_km)).round() as usize;
        let row = (az / 360.0 * s.az_bins as f64) as usize % s.az_bins;
        if g >= s.gate_count || s.bin_time_ms[row] == 0 {
            continue;
        }
        let code = f32::from(s.data[row * s.gate_count + g]);
        let v =
            (code >= 2.0).then(|| s.value_min + (code - 2.0) / 253.0 * (s.value_max - s.value_min));
        if best.is_none_or(|b| (up - km).abs() < b.0) {
            best = Some(((up - km).abs(), s.elevation_deg, v, s.bin_time_ms[row]));
        }
    }
    best.map(|(_, e, v, t)| (e, v, t))
}

pub(super) fn panel(p: &Phone) -> egui::Rect {
    p.find("Cross-section, A at the left")
        .unwrap_or_else(|| panic!("no panel: {:#?}", p.names()))
        .rect
}

/// Tap `name`, scrolled to from the foot of the half sheet: over the panel a finger moves the cursor.
pub(super) fn reach(p: &mut Phone, name: &str) {
    for _ in 0..12 {
        let at = p.items.iter().find(|i| i.name.contains(name));
        if at.is_some_and(|i| (535.0..775.0).contains(&i.rect.center().y)) {
            return p.tap(name);
        }
        p.scroll(egui::pos2(350.0, 775.0), -90.0);
    }
    p.shot("section-x");
    panic!("{name} is not reached: {:#?}", p.names());
}

fn cursor(p: &Phone) -> ([f64; 2], f64) {
    let app = &p.rig.app;
    (
        app.section_cursor_ll().expect("a cursor"),
        app.section.kept.cursor.unwrap()[1],
    )
}

/// What is said under the panel is what the scan's own gates hold there.
fn agrees(p: &mut Phone, moment: Moment) -> bool {
    let (ll, km) = cursor(p);
    let at = gate(p, moment, ll, km);
    println!("{moment:?} at {ll:?}, {km:.2} km: {at:?}");
    match at {
        Some((e, v, t)) => {
            assert!(
                p.says(&format!("{e:.1}\u{b0} beam, centre")),
                "said {:#?}",
                p.texts
                    .iter()
                    .filter(|t| t.contains("beam") || t.contains("Not"))
                    .collect::<Vec<_>>()
            );
            let said = match v {
                Some(v) if moment == Moment::Velocity => {
                    let (factor, unit) = display_units(moment, &p.rig.app.settings);
                    format!("{:.1} {unit}", v * factor)
                }
                Some(v) => format!("{v:.1} dBZ"),
                None => "o echo".into(),
            };
            assert!(p.says(&said), "{said}: {:#?}", p.texts);
            let tz = p.rig.app.replay_tz("KTLX");
            let at = chrono::DateTime::from_timestamp_millis(t).unwrap();
            let clock = crate::timefmt::fmt_clock(at, tz, true);
            assert!(
                p.says(&format!("scanned {clock}")),
                "{clock}: {:#?}",
                p.texts
            );
            v.is_some()
        }
        None => {
            assert!(p.says("Not measured"), "{:#?}", p.texts);
            false
        }
    }
}

fn start(p: &mut Phone, f: &Feeds) -> egui::Context {
    p.draws = true;
    serve(f);
    let ctx = p.rig.ctx.clone();
    p.rig.app.start_replay(moore_event(None), false, &ctx);
    settle(p, "the scan");
    ctx
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_section_through_a_storm_and_its_history() {
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    let ctx = start(&mut p, &f);
    p.rig.app.inspect_storm(SOUTH, Some("South storm".into()));
    p.until("the scan shown", |p| measured(p) >= 1);
    read_all(&mut p);
    press(&mut p, "Section along its motion");
    p.rest(9);
    let line = p.rig.app.xsection_line().unwrap();
    let toward = watch(&p).motion().unwrap().toward_deg;
    let off = (line.bearing() - toward + 180.0).rem_euclid(360.0) - 180.0;
    assert!(off.abs() < 0.5, "along: {} {toward}", line.bearing());
    let t0 = p.rig.app.shown_time(0).unwrap();
    let here = watch(&p).at(t0, 150).unwrap().ll;
    assert!(crate::geo::great_circle(line.midpoint(), here).0 < 0.05);
    p.shot("section-1-through");

    // Dragging over the panel moves the mark on the map, and every number is the scan's own.
    let r = panel(&p);
    let at = |x: f32, y: f32| r.left_bottom() + egui::vec2(x * r.width(), -y * r.height());
    let before = cursor(&p).0;
    p.drag(at(0.5, 0.1), at(0.38, 0.35), 8);
    p.rest(4);
    let after = cursor(&p).0;
    let moved = crate::geo::great_circle(before, after).0;
    assert!((moved / line.length_km() - 0.12).abs() < 0.02, "{moved}");
    let mut values = 0;
    for (x, y) in [
        (0.5, 0.08),
        (0.45, 0.2),
        (0.55, 0.27),
        (0.5, 0.45),
        (0.7, 0.6),
        (0.4, 0.95),
    ] {
        p.tap_at(at(x, y));
        p.rest(4);
        values += usize::from(agrees(&mut p, Moment::Reflectivity));
    }
    assert!(values >= 2, "{values}");
    p.tap_at(at(0.5, 0.08));
    p.rest(5);
    p.shot("section-2-read");
    p.rig.app.xsection_moment = Moment::Velocity;
    p.rest(9);
    agrees(&mut p, Moment::Velocity);
    // Relative to the storm: its own motion taken off along the beam.
    p.rig.app.section.kept.storm_relative = true;
    p.rest(5);
    assert!(p.says("relative to a storm going"), "{:#?}", p.texts);
    p.shot("section-3-relative");
    p.rig.app.section.kept.storm_relative = false;
    p.rig.app.xsection_moment = Moment::Reflectivity;

    // Heights from the sea: the same air, the antenna's height higher up the scale.
    p.rig.app.section.kept.height = HeightRef::Sea;
    p.rest(5);
    agrees(&mut p, Moment::Reflectivity);
    p.rig.app.section.kept.height = HeightRef::Ground;
    p.rest(5);
    assert!(!p.rig.app.section_zero_known(), "no terrain is served here");
    p.rig.app.section.kept.height = HeightRef::Radar;

    // Back and on through the scans, the line goes with the storm, and map and section agree.
    let rows = watch(&p).rows.clone();
    for i in [3usize, 1, 5, 6] {
        let r = &rows[i];
        p.rig
            .app
            .apply_palette(crate::app::PaletteAction::SeekTime(r.time), &ctx);
        settle(&mut p, "that scan");
        p.rest(4);
        let app = &p.rig.app;
        let vol = app.views[0].volume.as_ref().unwrap();
        assert_eq!(app.xsection_source.as_ref().unwrap().volume, vol.name);
        let mid = app.xsection_line().unwrap().midpoint();
        assert!(crate::geo::great_circle(mid, r.ll).0 < 0.05, "{}", vol.name);
        agrees(&mut p, Moment::Reflectivity);
    }
    p.shot("section-4-followed");

    // The history: a column a scan, each from its own beams.
    p.tap("Time-height");
    p.rest(9);
    p.shot("section-5-history");
    let history = "Time and height, oldest scan";
    let r = p.find(history).expect("the history").rect;
    p.tap_at(r.left_bottom() + egui::vec2(0.07 * r.width(), -0.2 * r.height()));
    settle(&mut p, "the first scan");
    p.rest(6);
    assert_eq!(p.rig.app.shown_time(0), Some(rows[0].time));
    let (ll, km) = (rows[0].ll, f64::from(p.rig.app.section.at_km.unwrap()));
    let (e, v, _) = gate(&mut p, Moment::Reflectivity, ll, km).expect("a beam there");
    println!("column: {e} {v:?}");
    assert!(
        p.says(&format!("{e:.1}\u{b0} beam, centre")),
        "{:#?}",
        p.texts
    );
    if let Some(v) = v {
        assert!(p.says(&format!("{v:.1} dBZ")), "{v}: {:#?}", p.texts);
    }
    p.shot("section-6-column");
    p.tap("Section");
    p.rest(6);
    agrees(&mut p, Moment::Reflectivity);

    // Kept for the next start and in a workspace.
    p.rest(3);
    let ws = p.rig.app.capture_workspace();
    let kept = p.rig.app.settings.section.clone();
    assert!(kept.open && kept.anchor.is_some() && kept.line.is_some());
    p.rig.app.close_section();
    p.rest(4);
    assert!(p.find("Cross-section, A at the left").is_none());
    p.rig.app.apply_workspace(&ws, &ctx);
    p.rest(9);
    assert_eq!(p.rig.app.section.kept.anchor, kept.anchor);
    assert!(p.rig.app.section.open);
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_section_drawn_by_hand_and_a_broken_track() {
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    let ctx = start(&mut p, &f);
    p.rig
        .app
        .apply_palette(crate::app::PaletteAction::Tool(MapTool::CrossSection), &ctx);
    p.rest(5);
    p.tap_at(egui::pos2(110.0, 330.0));
    p.rest(30);
    p.tap_at(egui::pos2(260.0, 260.0));
    p.rest(12);
    let line = p.rig.app.xsection_line().expect("two points are a line");
    p.shot("section-7-by-hand");
    let r = panel(&p);
    p.tap_at(r.center_bottom() - egui::vec2(0.0, 0.1 * r.height()));
    p.rest(4);
    agrees(&mut p, Moment::Reflectivity);
    // Another radar with nothing along the line says so; it does not keep this one's picture.
    p.rig.app.xsection_moment = Moment::SpectrumWidth;
    p.rest(6);
    assert!(p.rig.app.xsection.is_some() || p.says("none of this product"));
    p.rig.app.xsection_moment = Moment::Reflectivity;
    p.rest(6);
    reach(&mut p, "Reset");
    p.rest(5);
    assert_eq!(p.rig.app.xsection_line(), Some(line));
    assert_eq!(p.rig.app.section.kept.cursor, None);

    // The place under the cursor, scan after scan.
    p.scroll(egui::pos2(350.0, 770.0), 60.0);
    p.rest(4);
    let r = panel(&p);
    p.tap_at(r.center_bottom() - egui::vec2(0.0, 0.1 * r.height()));
    p.rest(4);
    let ll = cursor(&p).0;
    reach(&mut p, "Time-height here");
    p.until("the place", |p| measured(p) >= 1);
    assert!(watch(&p).pinned && watch(&p).seeds[0].ll == ll);
    p.rest(5);
    p.shot("section-8-place");

    // A storm lost for a scan and found again as maybe another: the line does not jump to it.
    p.rig.app.inspect_storm(HOOK, None);
    p.rest(5);
    press(&mut p, "Follow the storm");
    p.rest(5);
    read_all(&mut p);
    let rows = watch(&p).rows.clone();
    let broken = rows
        .iter()
        .position(|r| matches!(r.link, Link::Missing | Link::Unsure));
    println!("{:?}", rows.iter().map(|r| r.link).collect::<Vec<_>>());
    let broken = broken.expect("this one is not followed all through");
    let id = watch(&p).id;
    p.rig
        .app
        .section_through(id, crate::app::Through::Along, &ctx);
    p.rest(9);
    let was = p.rig.app.xsection_line();
    p.rig
        .app
        .apply_palette(crate::app::PaletteAction::SeekTime(rows[broken].time), &ctx);
    settle(&mut p, "the scan without it");
    p.rest(5);
    assert!(p.says("stays where it was"), "{:#?}", p.texts);
    assert_eq!(p.rig.app.xsection_line(), was);
    p.scroll(egui::pos2(350.0, 770.0), 60.0);
    p.shot("section-9-broken");
    p.rig.app.section_history(id);
    p.rest(9);
    p.shot("section-10-gap");
    println!("{:?}", shown(&p, 0));
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_section_linked_to_the_3d_cut_on_a_desk() {
    let f = archive_feeds();
    let mut p = Phone::desk(1440.0, 900.0);
    let ctx = start(&mut p, &f);
    p.rig.app.inspect_storm(SOUTH, Some("South storm".into()));
    p.until("the scan shown", |p| measured(p) >= 1);
    let id = watch(&p).id;
    p.rig
        .app
        .section_through(id, crate::app::Through::WestEast, &ctx);
    p.rest(5);
    p.rig.app.views[0].set_map_3d(true);
    p.rest(5);
    // The 3D tab has come in front of the page's.
    let tab = |i: &&Item| i.name == "Cross-section" && i.rect.left() > 1000.0;
    let at = p.items.iter().find(tab).expect("its tab").rect.center();
    p.tap_at(at);
    p.rest(1);
    // Already in 3D, on the sweeps: the tick asks for the volume it cuts.
    if p.find("Cut the 3D view here").is_none() {
        p.activate("Heights and drawing");
        p.rest(9);
    }
    p.activate("Cut the 3D view here");
    p.until_long("the volume", 60, |p| p.rig.app.smooth_vol_dims[0].is_some());
    p.rest(9);
    let gap = |p: &Phone| {
        let app = &p.rig.app;
        let line = app.xsection_line().unwrap();
        let cut = app.cut_of(0).expect("the cut");
        let at = |ll: [f64; 2]| crate::geo::great_circle(ll, cut.ground(cut.along(ll))).0;
        // The cut is flat and the line a great circle: within the volume's own cells.
        at(line.a).max(at(line.midpoint())).max(at(line.b))
    };
    assert!(gap(&p) < 1.5, "{}", gap(&p));
    let r = panel(&p);
    p.tap_at(r.left_bottom() + egui::vec2(0.6 * r.width(), -0.3 * r.height()));
    p.rest(5);
    let (ll, km) = cursor(&p);
    let point = p.rig.app.views[0]
        .map_3d
        .cut_point
        .expect("marked in 3D too");
    let cut = p.rig.app.cut_of(0).unwrap();
    assert!(crate::geo::great_circle(ll, cut.ground(point.along_km)).0 < 1.5);
    assert!((f64::from(point.height_km) - km).abs() < 0.01);
    agrees(&mut p, Moment::Reflectivity);
    p.shot("section-11-desk");
    // The cut turned in the 3D view turns the section with it.
    let plane = p.rig.app.views[0].map_3d.plane.as_mut().unwrap();
    plane.bearing_deg = (plane.bearing_deg + 30.0).rem_euclid(360.0);
    p.rest(9);
    let b = p.rig.app.xsection_line().unwrap().bearing();
    assert!((b - 120.0).abs() < 1.5, "{b}");
    assert!(gap(&p) < 1.5, "{}", gap(&p));
}

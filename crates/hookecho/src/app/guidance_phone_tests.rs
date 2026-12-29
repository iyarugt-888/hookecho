//! From the radar into the forecast and back, as on a phone. The first test uses what KTLX and
//! the HRRR really had on the night of 6 May 2024 (`HOOKECHO_MOORE_DIR` and `HOOKECHO_HRRR_DIR`,
//! public NOAA files); the others make their own. See `phone_rig_tests`.
use super::a11y::{faults, stops};
use super::archive::archive_feeds;
use super::runs::grib;
use super::*;
use crate::app::guidance::Frame;
use crate::model_browser::BModel;
use crate::render::FieldLayer as FL;
use chrono::{TimeZone, Timelike};

pub(super) const MODELS: &str = "Forecast models and products";

fn hour_file(run: DateTime<Utc>, lead: u16) -> String {
    format!(
        "hrrr.{}/conus/hrrr.t{:02}z.wrfsfcf{lead:02}.grib2",
        run.format("%Y%m%d"),
        run.hour()
    )
}

/// The provider's listing of `run` with these hours. Before the files: the last rule wins.
pub(super) fn list(f: &Feeds, run: DateTime<Utc>, leads: &[u16]) {
    let rows: String = leads
        .iter()
        .map(|l| format!("<Contents><Key>{}.idx</Key></Contents>", hour_file(run, *l)))
        .collect();
    f.on(
        &format!(
            "prefix=hrrr.{}/conus/hrrr.t{:02}z",
            run.format("%Y%m%d"),
            run.hour()
        ),
        200,
        format!("<ListBucketResult><IsTruncated>false</IsTruncated>{rows}</ListBucketResult>"),
    );
}

fn storm(lon: f64) -> impl Fn(f64, f64) -> f64 {
    move |x, y| (55.0 - 90.0 * (x - lon).hypot(y - 35.4)).max(-10.0)
}

pub(super) fn put(f: &Feeds, run: DateTime<Utc>, lead: u16) {
    let name = hour_file(run, lead);
    let line = format!(
        "1:0:d={}:REFC:entire atmosphere:{lead} hour fcst:\n",
        run.format("%Y%m%d%H")
    );
    let lon = -98.4 + 0.2 * f64::from(lead);
    f.on(&name, 200, grib(run, u32::from(lead) * 60, storm(lon)));
    f.on(&format!("{name}.idx"), 200, line);
}

pub(super) fn ready(p: &Phone) -> bool {
    let i = p.rig.app.active;
    p.rig.app.model_timeline_active() && p.rig.app.model_field_ready_for(i, FL::Hrrr)
}

/// When what is on the map is valid.
fn valid(p: &Phone) -> DateTime<Utc> {
    let i = p.rig.app.active;
    let s = p.rig.app.field_state_for(i, FL::Hrrr).unwrap();
    s.stamp.as_ref().unwrap().valid_time
}

fn row_top(p: &Phone) -> f32 {
    p.find(MODELS).unwrap().rect.top()
}

/// The words of the line under the map.
fn said(p: &Phone) -> String {
    let i = p
        .items
        .iter()
        .find(|i| i.role == Role::Slider && i.node.value().is_some_and(|v| v.contains(", frame ")));
    i.unwrap_or_else(|| panic!("{:#?}", p.names()))
        .node
        .value()
        .unwrap()
        .to_string()
}

/// Radar scans of today every five minutes up to `mins` ago, the newest on the map.
pub(super) fn live(p: &mut Phone, mins: i64) -> DateTime<Utc> {
    let end = Utc::now() - chrono::Duration::minutes(mins);
    let day = end.date_naive();
    let frames: Vec<_> = (0..12)
        .rev()
        .map(|i| end - chrono::Duration::minutes(5 * i))
        .filter(|t| t.date_naive() == day)
        .map(|t| wxdata::level2::Identifier::new(format!("KTLX{}_V06", t.format("%Y%m%d_%H%M%S"))))
        .collect();
    let v = &mut p.rig.app.views[0];
    v.site = Some("KTLX".into());
    v.timeline.date = day;
    v.timeline.set_frames(frames, ("KTLX".into(), day));
    v.timeline.go_head();
    let c = crate::render::mercator::lonlat_to_world(-97.6, 35.3);
    v.camera.center = (c.0, c.1);
    v.timeline.newest().unwrap().date_time().unwrap()
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR + HOOKECHO_HRRR_DIR: run in its own process"]
fn gpu_guidance_from_a_real_scan_across_midnight_and_back() {
    let f = archive_feeds();
    let hrrr = std::path::PathBuf::from(std::env::var("HOOKECHO_HRRR_DIR").unwrap());
    let run = |d, h| Utc.with_ymd_and_hms(2024, 5, d, h, 0, 0).unwrap();
    for (r, leads) in [
        (run(7, 2), vec![0, 1, 2, 3, 4, 6, 7, 8]),
        (run(6, 23), vec![1, 2, 3, 4]),
    ] {
        // Five hours on is not out.
        list(&f, r, &leads);
        for l in leads {
            let at = hrrr.join(format!("{:02}-{l:02}.idx", r.hour()));
            f.on(
                &hour_file(r, l),
                200,
                std::fs::read(at.with_extension("grib2")).unwrap(),
            );
            f.on(
                &format!("{}.idx", hour_file(r, l)),
                200,
                std::fs::read(at).unwrap(),
            );
        }
    }
    let dir = std::env::var("HOOKECHO_MOORE_DIR").unwrap();
    let mut rows = String::new();
    for name in [
        "KTLX20240507_020446_V06",
        "KTLX20240507_021123_V06",
        "KTLX20240507_021815_V06",
    ] {
        let bytes = std::fs::read(std::path::Path::new(&dir).join(name)).unwrap();
        let key = format!("2024/05/07/KTLX/{name}");
        rows += &format!(
            "<Contents><Key>{key}</Key><Size>{}</Size></Contents>",
            bytes.len()
        );
        f.on(&key, 200, bytes);
    }
    f.on(
        "prefix=2024/05/07/KTLX",
        200,
        format!("<ListBucketResult><IsTruncated>false</IsTruncated>{rows}</ListBucketResult>"),
    );
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    p.insets = [0.0, 47.0, 0.0, 34.0];
    p.rest(5);
    {
        let v = &mut p.rig.app.views[0];
        v.site = Some("KTLX".into());
        v.camera_placed = true;
        let c = crate::render::mercator::lonlat_to_world(-97.6, 35.6);
        v.camera.center = (c.0, c.1);
        v.camera.zoom = 7.6;
        v.timeline
            .seek_to_valid_time("KTLX", run(7, 2) + chrono::Duration::minutes(18));
    }
    let scan = |p: &Phone, i: usize| {
        p.rig
            .app
            .views
            .get(i)?
            .volume
            .as_ref()
            .map(|v| v.time.format("%H:%M").to_string())
    };
    p.until("the 02:18Z scan", |p| {
        scan(p, 0).as_deref() == Some("02:18")
    });
    p.rest(20);
    let (camera, row) = (p.rig.app.views[0].camera, row_top(&p));
    p.shot("guide-0-scan");

    // One tap: the next hour of the run of that hour, where the map was.
    p.tap(MODELS);
    p.until("the first hour", ready);
    assert_eq!(valid(&p), run(7, 3));
    assert_eq!(p.rig.app.views[0].camera.center, camera.center);
    p.rest(20);
    p.shot("guide-1-models");
    p.tap("Close workstation windows");
    p.rest(20);
    assert_eq!(row_top(&p), row, "the row stays where it was");
    // The line: scans, the gap, then hours, one step at a time over local midnight.
    p.tap_at(p.find(MODELS).unwrap().rect.center() - egui::vec2(140.0, 0.0));
    p.rest(6);
    let mut seen = vec![said(&p)];
    assert!(
        seen[0].starts_with("Forecast HRRR 02Z F+1h \u{b7} May 6, 10:00 PM CDT"),
        "{seen:?}"
    );
    p.shot("guide-2-hour");
    p.until("the listing", |p| {
        let l = p.rig.app.guidance_line(0).unwrap();
        l.frames.iter().any(|f| {
            matches!(
                f,
                Frame::Hour {
                    out: Some(false),
                    ..
                }
            )
        })
    });
    for want in [
        "F+2h \u{b7} May 6, 11:00 PM",
        "F+3h \u{b7} May 7, 12:00 AM",
        "F+4h",
        "F+6h",
    ] {
        p.tap("Next frame");
        p.until(want, ready);
        p.rest(3);
        assert!(said(&p).contains(want), "{want}: {}", said(&p));
        seen.push(said(&p));
        if want.contains("12:00 AM") {
            p.shot("guide-3-midnight");
        }
    }
    println!("{seen:#?}");
    for _ in 0..4 {
        p.tap("Previous frame");
        p.until("back an hour", ready);
        p.rest(2);
    }
    // One more is the scan it was opened from: radar, and no forecast with it.
    p.tap("Previous frame");
    p.rest(9);
    assert!(
        said(&p).starts_with("Observed KTLX \u{b7} scan began 9:18, this tilt ended 9:"),
        "{}",
        said(&p)
    );
    assert!(!p.rig.app.views[0].fields_on.contains(&FL::Hrrr));
    assert!(!p.says("FORECAST"));
    p.shot("guide-4-back");

    // The older 23Z run at 9 PM beside what the radar saw at 9:04.
    p.tap(MODELS);
    p.rest(20);
    p.rig.app.views[0].models.model_run = Some(run(6, 23));
    p.rig.app.set_model_lead_min(180);
    p.until("the 23Z run", ready);
    p.rest(5);
    p.tap("Pick the forecast hour");
    p.rest(5);
    p.activate("Radar at 9:00 PM CDT beside it");
    p.until("the scan of that time", |p| {
        scan(p, 1).as_deref() == Some("02:04")
    });
    p.rest(5);
    let both = p.rig.app.scan_beside_words().unwrap();
    assert!(
        both.starts_with("The scan began at 9:04 PM CDT and this tilt ended at 9:1")
            && both.ends_with("It began 4 min after the time this hour is for."),
        "{both}"
    );
    p.shot("guide-5-words");
    p.tap("Close workstation windows");
    p.rest(30);
    assert_eq!(valid(&p), run(7, 2));
    let (a, b) = (&p.rig.app.views[0], &p.rig.app.views[1]);
    assert!(a.fields_on.contains(&FL::Hrrr) && !b.fields_on.contains(&FL::Hrrr));
    assert_ne!(a.time_group, b.time_group);
    p.shot("guide-5-beside");
    // The forecast moves on; the scan stays until it is told to follow.
    p.rig.app.set_model_lead_min(240);
    p.rest(9);
    assert_eq!(scan(&p, 1).as_deref(), Some("02:04"));
    p.rig.app.close_scan_beside();
    p.rest(5);
    assert_eq!(p.rig.app.views.len(), 1);
    assert!(p.rig.app.model_timeline_active());
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_guidance_live_with_a_late_run_and_a_failing_hour() {
    let f = Feeds::start();
    let runs = BModel::Hrrr.run_choices(Utc::now(), 3);
    // The newest is late; the one before it is all there but one hour, whose server fails.
    list(&f, runs[0], &[]);
    let leads: Vec<u16> = (0..=18).collect();
    list(&f, runs[1], &leads);
    for l in &leads {
        put(&f, runs[1], *l);
    }
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    p.insets = [0.0, 47.0, 0.0, 34.0];
    p.rest(5);
    let newest = live(&mut p, 4);
    p.rest(5);
    let row = row_top(&p);
    f.take();
    p.tap(MODELS);
    p.until("an hour after the scan", |p| {
        ready(p) && valid(p) > newest && valid(p) - newest <= chrono::Duration::hours(1)
    });
    p.tap("Close workstation windows");
    p.rest(20);
    assert_eq!(row_top(&p), row);
    let first = valid(&p);
    assert!(first > newest);

    // A flick over many hours: only where it stops is waited for, and little is read ahead.
    f.take();
    p.tap_at(p.find(MODELS).unwrap().rect.center() - egui::vec2(140.0, 0.0));
    p.rest(4);
    for lead in [5, 7, 9, 11] {
        p.rig.app.set_model_lead_min(lead * 60);
        p.rest(1);
    }
    p.until("the hour stopped at", ready);
    p.rest(60);
    let asked: std::collections::BTreeSet<_> = f
        .take()
        .into_iter()
        .filter(|l| l.contains("grib2") && !l.contains(".idx"))
        .map(|l| l.split("wrfsfcf").nth(1).unwrap()[..2].to_string())
        .collect();
    println!("read after a flick: {asked:?}");
    let ahead = ["09", "10", "11", "12", "13"];
    assert!(asked.iter().filter(|l| ahead.contains(&l.as_str())).count() <= 5);
    assert!(asked.len() <= 8, "{asked:?}");

    // An hour whose server fails: nothing stands in for it, and it is said with a way to retry.
    let bad = hour_file(runs[1], 15);
    f.on(&bad, 503, "");
    p.rig.app.set_model_lead_min(15 * 60);
    p.until("the failure", |p| !p.rig.app.service_failures.is_empty());
    assert!(!ready(&p));
    p.rest(5);
    p.shot("guide-late-failed");
    // Gone elsewhere since, with a run pinned; the retry goes back to that hour and leaves it.
    let reference = Some(runs[1]);
    p.rig.app.pin_run(runs[1]);
    p.rig.app.set_model_lead_min(12 * 60);
    p.until("another hour", ready);
    put(&f, runs[1], 15);
    p.tap("Settings, tools, share and help");
    p.rest(9);
    p.tap("Recent service errors");
    p.rest(9);
    p.shot("guide-errors");
    let again = p
        .names()
        .into_iter()
        .find(|n| n.starts_with("Try HRRR") && n.contains("F+15h"))
        .unwrap_or_else(|| panic!("{:#?}", p.names()));
    p.tap(&again);
    p.until("the hour asked for again", |p| {
        ready(p) && p.rig.app.model_lead_min() == 15 * 60
    });
    assert_eq!(
        p.rig.app.views[0].run_reference, reference,
        "the reference stays"
    );
    p.rest(3);
    assert!(!p.rig.app.service_failures.iter().any(|t| t.retry.is_some()));

    // And one tap back to live.
    p.tap("Return to radar");
    p.rest(5);
    assert!(p.rig.app.views[0].timeline.following && !p.rig.app.model_timeline_active());
    assert!(!p.rig.app.views[0].fields_on.contains(&FL::Hrrr));
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_guidance_presets_are_kept_ordered_and_reached() {
    let f = Feeds::start();
    // Late in an hour the newest run is offered before it is looked for.
    let leads: Vec<u16> = (0..=18).collect();
    for run in BModel::Hrrr.run_choices(Utc::now(), 2) {
        list(&f, run, &leads);
        for l in &leads {
            put(&f, run, *l);
        }
    }
    for (w, h) in [(390.0, 844.0), (320.0, 568.0), (844.0, 390.0)] {
        let mut p = Phone::new(w, h);
        p.draws = true;
        p.rest(5);
        live(&mut p, 4);
        p.rest(3);
        let presets = |p: &Phone| -> Vec<String> {
            p.rig
                .app
                .settings
                .model_presets
                .iter()
                .map(|x| x.name.clone())
                .collect()
        };
        assert_eq!(presets(&p), ["HRRR radar"], "a clean install has one");
        p.tap(MODELS);
        p.rest(20);
        if h > w {
            p.tap("All model controls");
            p.rest(20);
            // Everything is in reach at once: nothing to draw up first.
            assert!(p.says("Search layers") && p.hears("Favorites"));
            p.tap("Keep this editor open");
        }
        // What is scrolled out of a row's own sight is not a fault.
        let mine = |p: &Phone, what: &str| {
            let mut bad = faults(p, what);
            bad.retain(|b| {
                !b.contains(" run, begins ") && !b.contains("Button \"HRRR Reflectivity")
            });
            bad
        };
        let bad = mine(&p, "models");
        assert!(bad.is_empty(), "{bad:#?}");
        p.tap("HRRR radar");
        p.until("the preset", ready);
        let at = valid(&p);
        // Saved, and named in the list that opens.
        p.tap("Save what is on the map as a preset");
        p.rest(9);
        assert_eq!(presets(&p), ["HRRR radar", "HRRR Reflectivity"]);
        let all = &mut p.rig.app.settings.model_presets;
        all[1].when = crate::model_presets::When::Lead(360);
        all[1].region = Some(crate::model_presets::Region {
            lon: -97.0,
            lat: 35.0,
            zoom: 9.0,
        });
        p.shot(&format!("presets-{w}-edit"));
        let bad = mine(&p, "the list");
        assert!(bad.is_empty(), "{bad:#?}");
        p.activate("Move HRRR Reflectivity earlier");
        p.rest(3);
        assert_eq!(presets(&p), ["HRRR Reflectivity", "HRRR radar"]);
        p.activate("Delete HRRR radar");
        p.rest(3);
        assert_eq!(presets(&p), ["HRRR Reflectivity"]);
        p.activate("Undo");
        p.rest(3);
        assert_eq!(presets(&p).len(), 2);
        p.tap("Name, order and delete presets");
        p.rest(5);
        p.tap("HRRR Reflectivity");
        p.until("six hours in", |p| {
            ready(p) && p.rig.app.model_lead_min() == 360
        });
        assert_ne!(valid(&p), at);
        assert_eq!(p.rig.app.views[0].camera.zoom, 9.0);
        p.rest(9);
        assert!(!p.hears("Recent: HRRR Reflectivity") && p.hears("Recent: HRRR radar"));
        p.shot(&format!("presets-{w}"));
        assert!(stops(&p)
            .iter()
            .any(|i| i.name == MODELS && i.rect.height() >= 48.0));
        // A new start has them as they were.
        let text = serde_json::to_string(&p.rig.app.settings).unwrap();
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(read.model_presets, p.rig.app.settings.model_presets);
        assert!(read.seeded_model_presets);
    }
}

/// The low sheet on two phones: what it covers, and every choice by a press.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_guidance_low_sheet_and_its_editor() {
    let f = Feeds::start();
    let runs = BModel::Hrrr.run_choices(Utc::now(), 3);
    for (i, run) in runs.iter().enumerate() {
        // The newest is late; the next has no fifth hour.
        let leads: Vec<u16> = (0..=18).filter(|l| i > 0 && (i != 1 || *l != 5)).collect();
        list(&f, *run, &leads);
        for l in &leads {
            put(&f, *run, *l);
        }
    }
    for (w, h, top, bottom) in [
        (320.0, 568.0, 20.0, 0.0),
        (390.0, 844.0, 47.0, 34.0),
        (844.0, 390.0, 0.0, 21.0),
    ] {
        let mut p = Phone::new(w, h);
        p.draws = true;
        p.insets = [0.0, top, 0.0, bottom];
        p.rest(5);
        live(&mut p, 4);
        p.rest(5);
        let whole = w * (h - top - bottom);
        let map = |p: &Phone| p.rig.app.chrome_rect.area() / whole * 100.0;
        let sheet = |p: &Phone| 1.0 - (p.rig.app.chrome_rect.height() + 48.0) / (h - top - bottom);
        let (camera, row, first) = (p.rig.app.views[0].camera, row_top(&p), map(&p));
        let on = p.rig.app.views[0]
            .timeline
            .current()
            .map(|i| i.name().to_string());
        p.tap(MODELS);
        p.until("an hour", ready);
        p.rest(20);
        let rest = map(&p);
        if w > h {
            println!("{w}x{h}: map {first:.0}%, with Models {rest:.0}%");
            assert!(
                p.hears("Radar tab") || p.says("Layers"),
                "the panel beside the map"
            );
            p.shot("low-side");
            continue;
        }
        p.shot(&format!("low-{w}-rest"));
        assert!(sheet(&p) <= 0.35, "{}", sheet(&p));
        let bad = faults(&p, "the low sheet");
        assert!(bad.is_empty(), "{bad:#?}");
        assert_eq!(row_top(&p), row);

        // The hour: one that is not out cannot be picked, one that is shuts the control.
        p.tap("Pick the forecast hour");
        p.until("the listing", |p| p.hears("not published"));
        p.rest(5);
        let open = map(&p);
        println!("{w}x{h}: map {first:.0}%, with Models {rest:.0}%, with one open {open:.0}%");
        assert!(sheet(&p) <= 0.351, "{}", sheet(&p));
        p.shot(&format!("low-{w}-hours"));
        let gone = p
            .items
            .iter()
            .find(|i| i.name.starts_with("F+5h, "))
            .unwrap();
        assert!(gone.name.ends_with(", not published") && gone.node.is_disabled());
        let lead = p.rig.app.model_lead_min();
        p.tap("Next forecast hour");
        p.rest(5);
        assert!(p.hears("Next forecast hour"), "an arrow does not shut it");
        assert!(p.rig.app.model_lead_min() > lead);
        p.activate(
            &p.items
                .iter()
                .find(|i| i.name.starts_with("F+3h, "))
                .unwrap()
                .name
                .clone(),
        );
        p.until("three hours in", |p| {
            ready(p) && p.rig.app.model_lead_min() == 180
        });
        p.rest(20);
        assert!(!p.hears("Next forecast hour"), "a choice shuts it");
        // "Latest" takes a missing hour from the run before, and says so.
        p.rig.app.set_model_lead_min(300);
        p.until("the run before", ready);
        p.rest(20);
        let (new, old) = (runs[1].format("%HZ"), runs[2].format("%HZ"));
        assert!(
            p.says(&format!("{new} has no F+5h: this is the forecast of {old}")),
            "{:#?}",
            p.texts
        );
        // The run itself has none, and nothing stands in for it.
        p.rig.app.views[0].models.model_run = Some(runs[1]);
        p.rest(20);
        assert!(
            p.says(&format!("F+5h of {new} is not published")),
            "{:#?}",
            p.texts
        );
        assert!(!ready(&p));
        p.shot(&format!("low-{w}-missing"));

        // A run, then the newest again.
        p.tap("Pick the model run");
        p.rest(20);
        p.shot(&format!("low-{w}-runs"));
        let older = format!("{} run, begins", runs[2].format("%HZ %a %-d %b"));
        p.activate(
            &p.items
                .iter()
                .find(|i| i.name.starts_with(&older))
                .unwrap()
                .name
                .clone(),
        );
        p.until("the older run", |p| {
            ready(p) && p.rig.app.views[0].models.model_run == Some(runs[2])
        });
        p.rest(20);
        assert!(!p.hears("The newest run that is out"));
        p.tap("Pick the model run");
        p.rest(5);
        p.act("The newest run that is out", egui::accesskit::Action::Click);
        assert_eq!(p.rig.app.views[0].models.model_run, None);

        // Search with the keyboard up, which takes its height from the screen.
        p.tap("Search and pick a forecast product");
        p.rest(5);
        p.shot(&format!("low-{w}-products"));
        p.tap("Search layers, products and places");
        assert!(p.rig.ctx.text_edit_focused(), "the field has the keyboard");
        p.insets[3] = 260.0;
        p.rest(1);
        assert!(p.rig.ctx.text_edit_focused(), "with less room");
        p.rest(5);
        p.frame(vec![egui::Event::Text("cape rap".into())]);
        p.rest(10);
        p.shot(&format!("low-{w}-search"));
        let hit = p
            .find("RAP CAPE")
            .unwrap_or_else(|| panic!("{:#?}", p.names()))
            .rect;
        assert!(
            hit.bottom() <= h - 260.0 - 48.0 + 1.0,
            "seen over the keyboard: {hit}"
        );
        assert!(p.rig.app.chrome_rect.height() >= 39.0);
        p.shot(&format!("low-{w}-search"));
        // Back shuts the search and the keyboard, and nothing was changed.
        p.back();
        assert!(!p.rig.ctx.text_edit_focused() && !p.hears("RAP CAPE"));
        assert_eq!(p.rig.app.views[0].models.model_sel.model, BModel::Hrrr);
        p.tap("Search and pick a forecast product");
        p.rest(5);
        p.tap("Search layers, products and places");
        p.frame(vec![egui::Event::Text("helicity".into())]);
        p.key(egui::Key::Enter);
        p.rest(5);
        let sel = p.rig.app.views[0].models.model_sel;
        assert!(
            sel.model == BModel::Hrrr && sel.product.label().contains("elicity"),
            "{sel:?}"
        );
        assert!(!p.rig.ctx.text_edit_focused() && p.rig.app.dock.query.is_empty());
        p.insets[3] = bottom;
        p.rest(10);
        // The filter.
        p.tap("Search and pick a forecast product");
        p.rest(5);
        p.tap("Show: All");
        p.rest(5);
        p.tap("On map");
        p.rest(5);
        assert!(p.hears("Show: On map") && !p.hears("HRRR Snowfall"));
        p.back();

        // The preset: one press, and the radar's look again.
        p.tap("HRRR radar");
        p.until("the preset", ready);
        // The editor, back from it by a choice, by Back, and kept open.
        p.tap("All model controls");
        p.rest(20);
        assert!(
            p.says("Search layers") && p.hears("Keep this editor open"),
            "{:#?}",
            p.names()
        );
        p.shot(&format!("low-{w}-editor"));
        p.back();
        p.rest(20);
        assert!(p.hears("All model controls"));
        p.tap("All model controls");
        p.rest(20);
        p.tap("HRRR radar");
        p.rest(20);
        assert!(
            p.hears("All model controls"),
            "a choice goes back to the map"
        );
        p.tap("All model controls");
        p.rest(20);
        p.tap("Keep this editor open");
        p.tap("HRRR radar");
        p.rest(20);
        assert!(p.hears("Keep this editor open"));
        assert!(p.rig.app.settings.models_editor_open);
        p.tap("Keep this editor open");
        p.rest(20);
        // Radar again: the same scan, the same place.
        p.tap("Return to radar");
        p.rest(5);
        let now = p.rig.app.views[0]
            .timeline
            .current()
            .map(|i| i.name().to_string());
        assert_eq!(now, on);
        assert_eq!(p.rig.app.views[0].camera.center, camera.center);
        assert_eq!(p.rig.app.views[0].camera.zoom, camera.zoom);
        assert!(p.rig.app.views[0].timeline.following);
        p.rig.app.settings.models_editor_open = true;
        // Kept open, Models opens on it; with little height search is still there.
        p.tap(MODELS);
        p.rest(20);
        assert!(
            p.hears("Keep this editor open") && p.says("Search"),
            "{:#?}",
            p.texts
        );
        p.shot(&format!("low-{w}-kept"));
        let read: Settings =
            serde_json::from_str(&serde_json::to_string(&p.rig.app.settings).unwrap()).unwrap();
        assert!(read.models_editor_open);
    }
}

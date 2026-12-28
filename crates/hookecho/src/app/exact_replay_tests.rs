//! A snapshot opened again exactly, on the evening of 6 May 2024 over Oklahoma as the public
//! stores hold it (`HOOKECHO_OBS_DIR`): KTLX, GOES-16 and its lightning, with two HRRR files made
//! here so that one pane shows two runs. What is painted before and after is compared layer by
//! layer; then sources go missing, late or away one after another.

use super::super::exact_replay::Choice;
use super::super::observe::Sat;
use super::super::run_compare::RunView;
use super::archive::*;
use super::observing::{evening, open};
use super::runs::{file, grib, storm};
use super::views::{landed, newest, open_page, save};
use super::*;
use crate::library::{pictures, Back, Fact};
use crate::render::FieldLayer as FL;
use chrono::{DateTime, TimeZone, Utc};

fn at(d: u32, h: u32, m: u32, s: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2024, 5, d, h, m, s).unwrap()
}

/// An HRRR run with a storm of `peak` dBZ at `lon`, and smoke.
fn hrrr(f: &Feeds, run: DateTime<Utc>, lead: u32, lon: f64, peak: f64) {
    let name = file(run, lead);
    f.on(&name, 200, grib(run, lead * 60, storm(lon, peak)));
    let day = run.format("%Y%m%d%H");
    let line = |what: &str| format!("1:0:d={day}:{what}:{lead} hour fcst:\n");
    let idx = line("REFC:entire atmosphere") + &line("MASSDEN:8 m above ground");
    f.on(&format!("{name}.idx"), 200, idx);
}

fn feeds() -> Feeds {
    let f = archive_feeds();
    evening(&f);
    super::offline::feeds(&f); // warnings and reports, of another day: only their place matters
    hrrr(&f, at(6, 22, 0, 0), 2, -97.3, 55.0);
    hrrr(&f, at(6, 21, 0, 0), 3, -97.9, 45.0);
    hrrr(&f, at(6, 20, 0, 0), 4, -97.6, 35.0);
    f
}

/// A station's report of now.
fn today() -> wxdata::metar::SurfaceOb {
    let ob = r#"[{"icaoId":"KTODAY","lat":35.4,"lon":-97.5,"temp":-9.0,"obsTime":1782000000}]"#;
    wxdata::metar::parse(ob).remove(0)
}

/// A fire that burns now, in the middle of the map.
fn burning() -> GeoFeature {
    let (w, s, e, n) = (-98.0, 35.0, -97.0, 36.0);
    GeoFeature {
        rings: vec![vec![[w, s], [e, s], [e, n], [w, n], [w, s]]],
        fill: [255, 0, 0, 255],
        stroke: [255, 0, 0, 255],
        kind: wxdata::overlay::FeatureKind::Outlook,
        title: "Fire of today".into(),
        detail: String::new(),
        alert: None,
    }
}

/// One pane with the radar, the infrared, smoke of the 22Z run and reflectivity of the 21Z.
fn screen(p: &mut Phone) {
    open(p, at(7, 0, 7, 9));
    let app = &mut p.rig.app;
    app.show_glm = true;
    app.show_metar = true;
    app.metars = vec![today()];
    app.show_fires = true;
    app.fire_perims = vec![burning()];
    let v = &mut app.views[0];
    v.models.model_sel = crate::model_browser::Selection {
        model: crate::model_browser::BModel::Hrrr,
        product: crate::model_browser::Product::Reflectivity,
    };
    v.models.model_run = Some(at(6, 22, 0, 0));
    v.models.hrrr_fcst_hour = 2;
    v.models.hrrr_fcst_min = 120;
    for l in [FL::GoesIr, FL::Smoke, FL::Hrrr] {
        v.fields_on.insert(l);
    }
    app.set_run_compare(Some(at(6, 21, 0, 0)));
    let compare = app.views[0].run_compare.as_mut();
    compare.expect("comparing").view = RunView::Other;
    p.until_long("the radar", 60, |p| shown(p, 0).is_some());
    // The first of the four sweeps this file has of its lowest tilt.
    p.until_long("all of the file", 60, |p| {
        p.rig.app.views[0].timeline.visits == 4
    });
    p.rig.app.views[0].timeline.show_visit(0);
    let ready = |p: &Phone, l| p.rig.app.model_field_ready_for(0, l);
    p.until_long("two runs", 60, |p| {
        ready(p, FL::Smoke) && ready(p, FL::Hrrr)
    });
    p.until_long("the satellite", 90, |p| {
        p.rig.app.field_now(0, FL::GoesIr).0.is_some()
    });
    p.until_long("lightning", 90, |p| p.rig.app.lightning_read().is_some());
    p.rest(5);
}

fn fact<'a>(facts: &'a [Fact], layer: &str) -> &'a Fact {
    let mut of = facts.iter();
    let found = of.find(|f| f.layer == layer);
    found.unwrap_or_else(|| panic!("no {layer}: {facts:#?}"))
}

/// What tells one layer's data from any other: source, product, level, run, lead, times, sum.
fn identities(facts: &[Fact]) -> Vec<String> {
    let of = facts.iter().filter(|f| f.gap.is_none()).map(|f| {
        format!(
            "{} | {} | {:?} | {:?} | {:?} | {:?} | {:?}-{:?} | {:?} | {:?}",
            f.layer, f.source, f.site, f.level, f.run, f.lead, f.time, f.to, f.revision, f.sum
        )
    });
    of.collect()
}

/// A briefing of one snapshot, as the file would be.
fn briefed(p: &Phone, id: &str) -> String {
    use crate::briefing::{html, scene, Draft, Pick};
    let ws = crate::library::find(super::views::views(p), id).unwrap();
    let pick = Pick {
        view: id.into(),
        ..Default::default()
    };
    let s = ws.card().unwrap().snapshot.unwrap();
    let scene = scene(&pick, &ws.name, &s, p.rig.app.active_tz(), false);
    let stop = std::sync::atomic::AtomicBool::new(false);
    html(
        &Draft::default(),
        &[scene],
        1_800_000_000,
        &pictures::get,
        &stop,
    )
    .unwrap()
}

fn drawn(p: &Phone) -> (bool, Vec<FL>) {
    let (radar, mut fields) = p.rig.app.library.painted[&0].clone();
    fields.sort_by_key(|l| l.slug());
    (radar, fields)
}

fn back_of(p: &Phone, layer: &str) -> (usize, Back) {
    let r = p.rig.app.library.returned.as_ref().unwrap();
    let i = r.back.iter().position(|b| b.0.layer == layer).unwrap();
    (i, r.back[i].1.clone())
}

fn away(p: &mut Phone) {
    let ctx = p.rig.ctx.clone();
    p.rig.app.leave_snapshot(&ctx);
    p.rest(5);
}

/// The app closed and started again: its settings are kept, and nothing decoded is.
fn restart(p: Phone) -> Phone {
    let settings = p.rig.app.settings.clone();
    drop(p);
    wxdata::goes_abi::forget_listings();
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    p.rig.app.settings = settings;
    p.rest(5);
    p
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_OBS_DIR: run in its own process"]
fn gpu_exact_two_runs_in_one_pane_come_back() {
    let f = feeds();
    let mut p = Phone::new(390.0, 844.0);
    screen(&mut p);
    let mine = p.rig.app.capture_workspace();
    open_page(&mut p);
    save(&mut p, "Save a snapshot");
    let (id, s) = newest(&p);
    println!("saved {:#?}", identities(&s.facts));
    let (a, b) = (fact(&s.facts, "smoke"), fact(&s.facts, "hrrr"));
    let run = |h| Some(at(6, h, 0, 0).timestamp());
    assert_eq!((a.run, a.lead), (run(22), Some(120)));
    assert_eq!((b.run, b.lead), (run(21), Some(180)));
    assert_eq!(a.time, b.time);
    assert!(a.sum.is_some() && a.sum != b.sum);
    let light = fact(&s.facts, "lightning");
    assert!(light.time < light.to);
    // Today's observations are neither in the record's times nor in its picture.
    let metar = fact(&s.facts, "stations");
    assert!(metar.time.is_none() && metar.gap.is_some(), "{metar:#?}");
    // Not a pixel of them is in it either: the same picture comes with them all gone.
    let with = pictures::get(&id).unwrap();
    std::fs::write(out_dir().join("../phone-review/exact.jpg"), &with).unwrap();
    let today = (p.rig.app.metars.clone(), p.rig.app.fire_perims.clone());
    p.rig.app.metars.clear();
    p.rig.app.fire_perims.clear();
    save(&mut p, "Save a snapshot");
    let (other, _) = newest(&p);
    std::fs::write(
        out_dir().join("../phone-review/exact-b.jpg"),
        pictures::get(&other).unwrap(),
    )
    .unwrap();
    assert!(
        pictures::get(&other).unwrap() == with,
        "something of today shows"
    );
    (p.rig.app.metars, p.rig.app.fire_perims) = today;
    let said = briefed(&p, &id);
    assert!(!said.contains("KTODAY") && !said.contains("Fire of today"));
    assert!(said.contains("Not on this map") && said.contains("Station reports"));
    assert!(
        said.contains("May 6, 2024, 21:00:00 UTC, 3 h ahead"),
        "{said}"
    );
    std::fs::write(out_dir().join("../phone-review/exact.html"), &said).unwrap();
    p.rig.app.library.open = false;
    p.rest(5);
    let painted = drawn(&p);
    assert_eq!(painted.1.len(), 3);

    // Back live, on something else, and opened again.
    p.rig.app.views[0].models.model_run = None;
    p.rig.app.views[0].run_compare = None;
    p.rig.app.views[0].moment = Moment::Velocity;
    p.rig.app.strokes.clear();
    let c = p.rig.ctx.clone();
    p.rig.app.open_view(&id, &c);
    let back = landed(&mut p);
    assert!(
        back.iter()
            .zip(&s.facts)
            .all(|(b, f)| f.gap.is_some() || *b == Back::Same),
        "{back:#?}"
    );
    p.rest(5);
    let now = p.rig.app.summed(p.rig.app.view_facts());
    println!(
        "saved   {:#?}\nopened  {:#?}",
        identities(&s.facts),
        identities(&now)
    );
    assert_eq!(identities(&s.facts), identities(&now));
    assert_eq!(drawn(&p), painted);
    let r = p.rig.app.library.returned.as_ref().unwrap();
    assert!(r.notes.iter().all(Vec::is_empty), "{:?}", r.notes);
    // Today's stations stay off, though the snapshot had them turned on.
    assert!(p.rig.app.show_metar && !p.texts.iter().any(|t| t.contains("KTODAY")));
    let held = p.rig.app.stand_in();
    assert!(!p.rig.app.show_metar);
    p.rig.app.stand_back(held);
    p.rig.app.toasts.clear();
    p.shot("exact-1-back");

    // The table, and one layer off without touching the others.
    p.tap("Its layers");
    p.rest(8);
    p.shot("exact-2-layers");
    press(&mut p, "Off: Near-surface smoke");
    p.rest(5);
    p.tap("Close workstation windows");
    p.rest(20);
    let left: Vec<FL> = painted
        .1
        .iter()
        .copied()
        .filter(|l| *l != FL::Smoke)
        .collect();
    assert_eq!(drawn(&p), (true, left));

    // Another scan: its layers follow the clock, and one press goes back.
    p.rig.app.views[0].timeline.step(1);
    p.until("it says so", |p| p.says("The clock was moved off it"));
    p.tap("Back to its moment");
    landed(&mut p);
    p.rest(5);
    assert_eq!(drawn(&p), painted);

    // Out: the clock, the model and the product are the ones from before it.
    p.tap("Exit the snapshot");
    p.rest(5);
    let v = &p.rig.app.views[0];
    assert_eq!((v.moment, v.models.model_run), (Moment::Velocity, None));
    assert_eq!(p.rig.app.capture_workspace().overlays_on, mine.overlays_on);
    assert!(!p.rig.app.only_past() && p.rig.app.settings.view_before.is_none());

    // The model run is no longer kept: nothing is drawn for it until the nearest is asked for.
    p = restart(p);
    let gone = file(at(6, 21, 0, 0), 3);
    f.on(&gone, 404, "");
    let c = p.rig.ctx.clone();
    p.rig.app.open_view(&id, &c);
    p.rest(5);
    settle(&mut p, "the scan");
    p.until_long("the rest", 60, |p| {
        back_of(p, "smoke").1 == Back::Same && back_of(p, "goes-ir").1 == Back::Same
    });
    p.now += 60.0;
    landed(&mut p);
    let (i, b) = back_of(&p, "hrrr");
    assert_eq!(b, Back::Missing);
    assert!(!drawn(&p).1.contains(&FL::Hrrr) && drawn(&p).1.contains(&FL::Smoke));
    p.tap("Its layers");
    p.rest(5);
    assert!(
        p.texts.iter().any(|t| t.starts_with("Not on the map.")),
        "{:#?}",
        p.texts
    );
    p.shot("exact-3-expired");
    press(&mut p, "Nearest: Composite reflectivity");
    p.until_long("another run for the same hour", 60, |p| {
        drawn(p).1.contains(&FL::Hrrr) && matches!(back_of(p, "hrrr").1, Back::Other(_))
    });
    let (_, Back::Other(now)) = back_of(&p, "hrrr") else {
        panic!("not said to be another");
    };
    assert_eq!(
        (now.run, now.time),
        (run(20), s.facts[0].time.map(|_| at(7, 0, 0, 0).timestamp()))
    );
    let r = p.rig.app.library.returned.as_ref().unwrap();
    let others = r.choices.iter().enumerate().filter(|(j, _)| *j != i);
    assert!(others.into_iter().all(|(_, c)| *c == Choice::Exact));
    assert_eq!(back_of(&p, "smoke").1, Back::Same);
    p.shot("exact-4-nearest");
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_OBS_DIR: run in its own process"]
fn gpu_exact_late_satellite_missing_scan_and_no_connection() {
    let f = feeds();
    let mut p = Phone::new(390.0, 844.0);
    screen(&mut p);
    open_page(&mut p);
    save(&mut p, "Save a snapshot");
    let (id, s) = newest(&p);
    let mut painted = drawn(&p);
    p.rig.app.library.open = false;

    // The satellite's store lists only a scan 25 minutes after the one that was shown.
    let sat = fact(&s.facts, "goes-ir").time.unwrap();
    let whole = "prefix=ABI-L2-CMIPC/2024/128/00/";
    let late = "ABI-L2-CMIPC/2024/128/00/OR_ABI-L2-CMIPC-M6C13_G16_s20241280031173_e20241280033557_c20241280034061.nc";
    let xml = format!("<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>{late}</Key><Size>9</Size></Contents></ListBucketResult>");
    f.on(whole, 200, xml);
    p = restart(p);
    let c = p.rig.ctx.clone();
    p.rig.app.open_view(&id, &c);
    p.rest(5);
    settle(&mut p, "the scan");
    p.until_long("the models", 60, |p| back_of(p, "hrrr").1 == Back::Same);
    p.until_long("the sweep", 60, |p| back_of(p, "radar").1 == Back::Same);
    p.until_long("what there is instead", 30, |p| {
        matches!(p.rig.app.sat_shown(0, FL::GoesIr), Sat::None(Some(_)))
    });
    p.now += 60.0;
    landed(&mut p);
    let (_, b) = back_of(&p, "goes-ir");
    println!("satellite saved {sat}, came back {b:?}");
    assert_ne!(b, Back::Same);
    painted.1.retain(|l| *l != FL::GoesIr);
    assert_eq!(drawn(&p), painted, "off, and the rest on");
    p.rig.app.toasts.clear();
    p.shot("exact-5-late-satellite");
    p.tap("Its layers");
    p.rest(5);
    let near = |t: &String| t.contains("The nearest the satellite has is") && t.contains("00:32:3");
    assert!(p.texts.iter().any(near), "{:#?}", p.texts);
    press(&mut p, "Nearest: Satellite, infrared");
    p.until_long("the late scan, as asked", 60, |p| {
        drawn(p).1.contains(&FL::GoesIr) && matches!(back_of(p, "goes-ir").1, Back::Other(_))
    });
    p.tap("Close workstation windows");
    p.rest(5);
    away(&mut p);

    // The scan is gone from the radar's store: no other takes its place.
    evening(&f);
    let name = "2024/05/07/KTLX/KTLX20240507_001447_V06";
    let xml = format!("<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>{name}</Key><Size>9000000</Size></Contents></ListBucketResult>");
    f.on("prefix=2024/05/07/KTLX", 200, xml);
    std::thread::sleep(Duration::from_secs(21)); // a listing is reused for twenty
    p = restart(p);
    let c = p.rig.ctx.clone();
    p.rig.app.open_view(&id, &c);
    p.rest(5);
    p.until_long("lightning", 60, |p| back_of(p, "lightning").1 == Back::Same);
    p.until_long("another scan", 60, |p| {
        shown(p, 0).as_deref() == Some("001447")
    });
    p.now += 60.0;
    landed(&mut p);
    let (_, b) = back_of(&p, "radar");
    assert!(matches!(b, Back::Other(_)), "{b:?}");
    assert!(!drawn(&p).0, "no other scan is drawn");
    for l in ["goes-ir", "hrrr", "smoke", "lightning"] {
        assert_eq!(back_of(&p, l).1, Back::Same, "{l} is not the radar's");
    }
    p.rest(5);
    p.rig.app.toasts.clear();
    p.shot("exact-6-missing-scan");
    p.tap("Its layers");
    p.rest(5);
    assert!(
        p.texts
            .iter()
            .any(|t| t.starts_with("Left off. The nearest there is:")),
        "{:#?}",
        p.texts
    );
    press(&mut p, "Nearest: Rain intensity (reflectivity)");
    p.until("it is shown when asked for", |p| drawn(p).0);
    p.rig.app.library.open = false;
    away(&mut p);

    // No connection at all: every layer blank and said, nothing of today in its place.
    f.on("", 503, "");
    p = restart(p);
    let c = p.rig.ctx.clone();
    p.rig.app.open_view(&id, &c);
    p.rest(120);
    p.now += 60.0;
    let back = landed(&mut p);
    // The satellite's picture was kept on the device; the rest was not.
    println!("offline {:?} {back:?}", drawn(&p));
    assert_eq!(drawn(&p), (false, vec![FL::GoesIr]));
    assert_eq!(back.iter().filter(|b| **b == Back::Same).count(), 1);
    p.rig.app.toasts.clear();
    p.shot("exact-7-offline");
}

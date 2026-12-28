//! Two runs beside each other in the running app, on a phone: files made here, some late, some
//! missing. See `phone_rig_tests` for how to run these.
use super::*;
use crate::app::run_compare::{CompareState, RunView};
use crate::model_browser::{BModel, Product, Selection};
use crate::render::FieldLayer as FL;
use chrono::{Datelike, TimeZone, Timelike};

/// A GRIB2 message on a piece of the HRRR's own Lambert grid (3 km cells), `value(lon, lat)` over
/// central Oklahoma.
pub(super) fn grib(run: DateTime<Utc>, lead_min: u32, value: impl Fn(f64, f64) -> f64) -> Vec<u8> {
    const STEP: f64 = 3000.0;
    const R: f64 = 6_371_229.0;
    let (nx, ny) = (190usize, 150usize);
    let (lat1, lon1, lov) = (33.2f64, -100.5f64, -97.5f64);
    let (n, half) = (38.5f64.to_radians().sin(), std::f64::consts::FRAC_PI_4);
    let t = |lat: f64| (half + lat.to_radians() / 2.0).tan().powf(n);
    let f = 38.5f64.to_radians().cos() * t(38.5) / n;
    let rho = R * f / t(lat1);
    let theta = n * (lon1 - lov).to_radians();
    let (x0, y0) = (rho * theta.sin(), -rho * theta.cos());
    let values: Vec<f64> = (0..ny * nx)
        .map(|i| {
            let (x, y) = (x0 + (i % nx) as f64 * STEP, y0 + (i / nx) as f64 * STEP);
            let lat = 2.0 * (R * f / x.hypot(y)).powf(1.0 / n).atan().to_degrees() - 90.0;
            value(lov + (x.atan2(-y) / n).to_degrees(), lat)
        })
        .collect();
    let low = values.iter().copied().fold(f64::MAX, f64::min) as f32;
    let section = |n: u8, body: Vec<u8>| {
        let mut s = (body.len() as u32 + 5).to_be_bytes().to_vec();
        s.push(n);
        s.extend(body);
        s
    };
    let mut s1 = vec![0, 7, 0, 0, 2, 1, 1];
    s1.extend((run.year() as u16).to_be_bytes());
    s1.extend([
        run.month() as u8,
        run.day() as u8,
        run.hour() as u8,
        0,
        0,
        0,
        1,
    ]);
    let n = (nx * ny) as u32;
    let micro = |v: f64| ((v * 1e6).round() as u32).to_be_bytes();
    let mut s3 = vec![0];
    s3.extend(n.to_be_bytes());
    s3.extend([0, 0, 0, 30, 6]);
    s3.extend([0u8; 15]);
    s3.extend((nx as u32).to_be_bytes());
    s3.extend((ny as u32).to_be_bytes());
    s3.extend(micro(lat1));
    s3.extend(micro(lon1 + 360.0));
    s3.push(8);
    s3.extend(micro(38.5));
    s3.extend(micro(lov + 360.0));
    s3.extend(((STEP * 1000.0) as u32).to_be_bytes());
    s3.extend(((STEP * 1000.0) as u32).to_be_bytes());
    s3.extend([0, 0x40]);
    s3.extend(micro(38.5));
    s3.extend(micro(38.5));
    s3.extend([0u8; 8]);
    // Temperature stands in for the parameter: the app goes by the index beside the file.
    let mut s4 = vec![0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0];
    s4.push(u8::from(lead_min.is_multiple_of(60)));
    s4.extend(
        (if lead_min.is_multiple_of(60) {
            lead_min / 60
        } else {
            lead_min
        })
        .to_be_bytes(),
    );
    s4.extend([1, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0]);
    let mut s5 = n.to_be_bytes().to_vec();
    s5.extend([0, 0]);
    // Tenths, in sixteen bits.
    s5.extend((low * 10.0).to_be_bytes());
    s5.extend([0, 0, 0, 1, 16, 0]);
    let packed = values
        .iter()
        .flat_map(|v| (((v - f64::from(low)) * 10.0).round() as u16).to_be_bytes())
        .collect();
    let body: Vec<u8> = [
        section(1, s1),
        section(3, s3),
        section(4, s4),
        section(5, s5),
        section(6, vec![255]),
        section(7, packed),
        b"7777".to_vec(),
    ]
    .concat();
    let mut out = b"GRIB\0\0\0\x02".to_vec();
    out.extend((body.len() as u64 + 16).to_be_bytes());
    out.extend(body);
    out
}

fn at(day: u32, hour: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, hour, 0, 0).unwrap()
}

/// One storm of `peak` dBZ at `lon`, and nothing (the HRRR's -10) around it.
pub(super) fn storm(lon: f64, peak: f64) -> impl Fn(f64, f64) -> f64 {
    move |x, y| {
        let d = (((x - lon) / 0.5).powi(2) + ((y - 35.4) / 0.4).powi(2)).sqrt();
        (peak - 45.0 * d).max(-10.0)
    }
}

pub(super) fn file(run: DateTime<Utc>, lead: u32) -> String {
    format!(
        "hrrr.{}/conus/hrrr.t{:02}z.wrfsfcf{lead:02}.grib2",
        run.format("%Y%m%d"),
        run.hour()
    )
}

fn put(f: &Feeds, run: DateTime<Utc>, lead: u32, lon: f64, peak: f64) {
    let name = file(run, lead);
    let body = grib(run, lead * 60, storm(lon, peak));
    f.on(&name, 200, body);
    let line = |what: &str| {
        format!(
            "1:0:d={}:{what}:{lead} hour fcst:\n",
            run.format("%Y%m%d%H")
        )
    };
    f.on(
        &format!("{name}.idx"),
        200,
        line("REFC:entire atmosphere") + &line("ASNOW:surface") + &line("MASSDEN:8 m above ground"),
    );
}

/// The 12Z and the 11Z HRRR at 18Z: the storm is 30 miles further on in the newer one.
fn fixtures() -> Feeds {
    let f = Feeds::start();
    put(&f, at(12, 12), 6, -97.3, 55.0);
    put(&f, at(12, 11), 7, -97.9, 45.0);
    f
}

fn phone(w: f32, h: f32) -> Phone {
    let mut p = Phone::new(w, h);
    // Comparing is done in the editor, which these leave open.
    p.rig.app.settings.models_editor_open = true;
    p.draws = true;
    p
}

/// Draw the half-open sheet's list up until `name` can be pressed; how many swipes it took.
fn swipe_to(p: &mut Phone, name: &str) -> usize {
    for n in 0..6 {
        // Above the sheet's own footer and the row at the bottom.
        let low = p.screen().bottom() - p.insets[3] - 100.0;
        if p.find(name).is_some_and(|i| i.rect.bottom() < low) {
            return n;
        }
        let x = p.screen().center().x;
        p.drag(egui::pos2(x, low - 10.0), egui::pos2(x, low - 130.0), 8);
    }
    panic!("{name:?} not reached: {:#?}", p.names());
}

/// HRRR reflectivity from the 12Z run on 12 December at F+6, as picked in the panel.
fn pick(p: &mut Phone, idx: usize) {
    let v = &mut p.rig.app.views[idx];
    v.models.model_sel = Selection {
        model: BModel::Hrrr,
        product: Product::Reflectivity,
    };
    v.models.model_run = Some(at(12, 12));
    v.models.hrrr_fcst_hour = 6;
    v.models.hrrr_fcst_min = 360;
    v.fields_on.insert(FL::Hrrr);
    let c = crate::render::mercator::lonlat_to_world(-97.6, 35.2);
    v.camera.center = (c.0, c.1);
}

fn ready(p: &Phone, idx: usize) -> bool {
    p.rig.app.model_field_ready_for(idx, FL::Hrrr)
}

/// What the probe reads at a point of pane `idx`.
fn probe(p: &Phone, idx: usize, lon: f64) -> Option<String> {
    p.rig.app.grid_probe_row(idx, FL::Hrrr, lon, 35.4).value
}

/// The place of everything a finger can press in the bottom row. (What the clock and the second
/// button say follows the forecast, compared or not.)
fn bottom(p: &Phone) -> Vec<(i32, i32)> {
    let row = p.screen().bottom() - p.insets[3] - 60.0;
    let mut v: Vec<_> = p
        .items
        .iter()
        .filter(|i| i.clickable() && i.rect.center().y > row && !i.name.is_empty())
        .map(|i| (i.rect.left() as i32, i.rect.top() as i32))
        .collect();
    v.sort();
    v
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_runs_compare_in_a_few_taps() {
    let feeds = fixtures();
    let mut p = phone(390.0, 844.0);
    p.insets = [0.0, 47.0, 0.0, 34.0];
    p.rest(9);
    let resting = bottom(&p);
    pick(&mut p, 0);
    p.until("the 12Z run", |p| ready(p, 0));
    assert_eq!(bottom(&p), resting, "a model on the map adds no row");
    p.shot("runs-0-map");
    let mine = p.rig.app.views[0].models.clone();
    let pins = p.rig.app.settings.model_favorites.clone();
    feeds.take();

    // One tap opens the panel, two swipes bring the runs up, the second tap compares.
    p.tap("Forecast models and products");
    p.rest(20);
    assert!(swipe_to(&mut p, "Compare with 11Z") <= 2);
    p.shot("runs-1-panel");
    p.tap("Compare with 11Z");
    p.until("the difference", |p| {
        p.hears("Red: higher in 12Z. Blue: higher in 11Z")
    });
    p.shot("runs-2-difference");
    let (c, pair) = p.rig.app.run_compare(0).unwrap();
    assert_eq!(
        (c.view, pair.run, pair.other),
        (RunView::Difference, at(12, 12), at(12, 11))
    );
    // Only the other run's file was asked for, once: index and field. (The selected run's next
    // hour is the look-ahead of a pane that is not comparing.)
    let mut log = feeds.take();
    log.retain(|l| {
        l.contains("hrrr.") && !l.contains("list-type") && !l.contains(&file(at(12, 12), 7))
    });
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(
        log.iter().all(|l| l.contains(&file(at(12, 11), 7))),
        "{log:?}"
    );
    // 55 against no echo on the new storm, and the other way round on the old.
    let read = |p: &Phone, lon| probe(p, 0, lon).unwrap();
    let (new, old) = (read(&p, -97.3), read(&p, -97.9));
    println!("difference: {new} at the 12Z storm, {old} at the 11Z storm");
    assert!(new.starts_with('+') && new.ends_with(" dBZ"), "{new}");
    assert!(old.starts_with('-') && old.ends_with(" dBZ"), "{old}");
    assert!(
        p.rig.app.field_state_for(0, FL::Hrrr).is_none(),
        "no plain value"
    );

    // The third tap turns to the other run, and back.
    p.tap("Show the 11Z run");
    p.rest(9);
    // The reading is between cells, so a little off the storm's own peak.
    let dbz = |p: &Phone, lon| {
        read(p, lon)
            .trim_end_matches(" dBZ")
            .parse::<f32>()
            .unwrap()
    };
    let theirs = dbz(&p, -97.9);
    assert!((38.0..46.0).contains(&theirs), "{theirs}");
    p.shot("runs-3-other");
    p.tap("Show the 12Z run");
    p.rest(9);
    let own = dbz(&p, -97.3);
    assert!((50.0..56.0).contains(&own), "{own}");
    p.tap("Show 12Z minus 11Z");
    // The panel shut: the map itself says what it shows, and the bottom row is as it was.
    p.tap("Close workstation windows");
    p.rest(30);
    p.shot("runs-4-closed");
    assert!(p.says("DIFFERENCE 12Z − 11Z"), "{:#?}", p.texts);
    assert!(!p.says("HRRR …"), "not waiting for anything");
    assert_eq!(bottom(&p), resting);

    p.tap("Forecast models and products");
    p.rest(20);
    swipe_to(&mut p, "Stop comparing, back to the 12Z run");
    p.tap("Stop comparing, back to the 12Z run");
    p.rest(9);
    assert!(p.rig.app.run_compare(0).is_none());
    assert_eq!(
        p.rig.app.views[0].models, mine,
        "run, lead and product as picked"
    );
    assert_eq!(p.rig.app.settings.model_favorites, pins);
    assert!(ready(&p, 0));
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_runs_missing_or_late_are_said_and_nothing_stands_in() {
    let feeds = fixtures();
    let late = format!("{}.idx", file(at(12, 11), 7));
    let idx = "1:0:d=2026121211:REFC:entire atmosphere:7 hour fcst:\n";
    feeds.rule(&late, 200, idx, Duration::ZERO, true);
    // 10Z never came out; 09Z's server is failing.
    feeds.on(&file(at(12, 9), 9), 503, "");
    let mut p = phone(390.0, 844.0);
    p.rest(9);
    pick(&mut p, 0);
    p.until("the 12Z run", |p| ready(p, 0));
    p.tap("Forecast models and products");
    p.rest(20);
    swipe_to(&mut p, "Compare with 11Z");
    p.tap("Compare with 11Z");
    p.rest(30);
    let state = |p: &Phone| {
        let (c, pair) = p.rig.app.run_compare(0).unwrap();
        p.rig.app.compare_state(c, pair)
    };
    assert_eq!(state(&p), CompareState::Loading);
    assert!(
        !ready(&p, 0) && probe(&p, 0, -97.3).is_none(),
        "nothing in its place"
    );
    p.shot("runs-late");
    feeds.release(&late);
    p.until("the late run", |p| state(p) == CompareState::Ready);

    for (hour, why) in [
        (10, "10Z F+8h: not published (HTTP 404)"),
        (9, "09Z F+9h: "),
    ] {
        p.rig.app.set_run_compare(Some(at(12, hour)));
        p.until("the failure", |p| {
            matches!(state(p), CompareState::Unavailable(_))
        });
        assert!(
            p.hears("No comparison.") && p.hears(why),
            "{:#?}",
            p.names()
        );
        assert!(!p.hears("http"), "no address in it");
        assert!(probe(&p, 0, -97.3).is_none());
        if hour == 10 {
            p.shot("runs-missing");
        }
        p.activate("Back to 12Z");
        p.rest(5);
        assert!(ready(&p, 0) && probe(&p, 0, -97.3).is_some());
        p.activate(
            "Show 12Z minus 10Z"
                .replace("10", &format!("{hour:02}"))
                .as_str(),
        );
        p.rest(3);
    }
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_runs_keep_to_their_cycle_their_steps_and_their_hours() {
    let feeds = fixtures();
    for lead in [17, 18, 19] {
        put(&feeds, at(12, 12), lead + 1, -97.0, 50.0);
        put(&feeds, at(12, 13), lead, -97.0, 50.0);
    }
    let mut p = phone(390.0, 844.0);
    p.rest(9);
    pick(&mut p, 0);
    // The long 12Z run beside the short 13Z one, an hour before the short one ends.
    p.rig.app.views[0].models.set_lead(18 * 60, Utc::now());
    p.until("12Z F18", |p| ready(p, 0));
    p.tap("Forecast models and products");
    p.rest(20);
    p.rig.app.set_run_compare(Some(at(12, 13)));
    p.until("the difference", |p| ready(p, 0));
    assert!(p.hears("12Z F+18h · 13Z F+17h"));
    p.rig.app.views[0].models.set_lead(20 * 60, Utc::now());
    p.rest(9);
    assert!(
        p.hears("No comparison. The 13Z run ends at F+18h."),
        "{:#?}",
        p.names()
    );
    assert!(!ready(&p, 0));
    p.shot("runs-too-far");
    p.rig.app.views[0].models.set_lead(19 * 60, Utc::now());
    p.until("F19 and F18", |p| ready(p, 0));

    // Snowfall adds up from each run's start: each run can be seen, their difference cannot.
    p.rig.app.views[0].models.set_lead(19 * 60, Utc::now());
    p.rig.app.commit_model_selection(
        p.rig.app.views[0]
            .models
            .model_sel
            .with_product(Product::Snowfall),
        true,
    );
    p.rest(9);
    assert!(p.hears("the two cover different hours"), "{:#?}", p.names());
    assert!(!p.rig.app.model_field_ready_for(0, FL::Snowfall));
    p.activate("Show the 13Z run");
    p.until("13Z's own snowfall", |p| {
        p.rig.app.model_field_ready_for(0, FL::Snowfall)
    });

    // Quarter hours: 45 minutes into 12Z is an hour and 45 into 11Z.
    for (run, ff, min) in [(at(12, 12), 1, 45), (at(12, 11), 2, 105)] {
        let name = format!(
            "hrrr.20261212/conus/hrrr.t{:02}z.wrfsubhf{ff:02}.grib2",
            run.hour()
        );
        feeds.on(&name, 200, grib(run, min, storm(-97.5, 40.0)));
        let idx = format!("1:0:d=x:REFC:entire atmosphere:{min} min fcst:\n");
        feeds.on(&format!("{name}.idx"), 200, idx);
    }
    p.rig.app.views[0].models.model_run = Some(at(12, 12));
    p.rig.app.commit_model_selection(
        Selection {
            model: BModel::Hrrr15,
            product: Product::Reflectivity,
        },
        true,
    );
    assert!(
        p.rig.app.run_compare(0).is_none(),
        "another model ends the comparison"
    );
    p.rig.app.views[0].models.model_run = Some(at(12, 12));
    p.rig.app.views[0].models.set_lead(45, Utc::now());
    p.until("12Z at 45 minutes", |p| ready(p, 0));
    p.rig.app.set_run_compare(Some(at(12, 11)));
    p.until("the quarter-hour difference", |p| ready(p, 0));
    assert!(p.hears("Both valid Dec 12"), "{:#?}", p.names());
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_runs_compared_in_one_pane_leave_the_others_alone() {
    let feeds = fixtures();
    put(&feeds, at(12, 10), 8, -98.4, 60.0);
    let mut p = phone(844.0, 390.0);
    p.rest(9);
    p.rig.app.set_pane_count(3);
    p.rest(5);
    for idx in 0..3 {
        pick(&mut p, idx);
    }
    p.until("three panes", |p| (0..3).all(|i| ready(p, i)));
    feeds.take();
    for (idx, other) in [(1, 11), (2, 10)] {
        p.rig.app.active = idx;
        p.rig.app.set_run_compare(Some(at(12, other)));
    }
    p.until("both differences", |p| ready(p, 1) && ready(p, 2));
    let log: Vec<_> = feeds
        .take()
        .into_iter()
        .filter(|l| l.contains("hrrr."))
        .collect();
    assert_eq!(log.len(), 4, "two files, two requests each: {log:?}");
    p.rest(9);
    p.shot("runs-panes");
    let read: Vec<_> = (0..3).map(|i| probe(&p, i, -97.3).unwrap()).collect();
    println!("at the 12Z storm: {read:?}");
    assert!(!read[0].starts_with('+') && read[1].starts_with('+') && read[2].starts_with('+'));
    assert!(probe(&p, 2, -98.4).unwrap().starts_with('-'));
    assert_eq!(p.rig.app.run_compare(0), None);
    // Ending one leaves the other, and the plain pane never moved.
    p.rig.app.active = 1;
    p.rig.app.set_run_compare(None);
    p.rest(5);
    assert_eq!(probe(&p, 1, -97.3), probe(&p, 0, -97.3));
    assert!(probe(&p, 2, -97.3).unwrap().starts_with('+'));
}

/// What a bucket says of a run that has these hours.
fn listing(feeds: &Feeds, run: DateTime<Utc>, leads: impl IntoIterator<Item = u32>) {
    let keys: String = leads
        .into_iter()
        .map(|l| format!("<Contents><Key>{}.idx</Key></Contents>", file(run, l)))
        .collect();
    let name = file(run, 0);
    let prefix = name.trim_end_matches("00.grib2");
    feeds.on(
        &format!("prefix={prefix}"),
        200,
        format!("<ListBucketResult><IsTruncated>false</IsTruncated>{keys}</ListBucketResult>"),
    );
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_runs_strip_browses_pins_reads_and_reopens() {
    let feeds = fixtures();
    put(&feeds, at(12, 8), 10, -98.4, 50.0);
    feeds.on("list-type=2", 200, "<ListBucketResult></ListBucketResult>");
    listing(&feeds, at(12, 12), 0..=48);
    listing(&feeds, at(12, 11), 0..=18);
    // 10Z stopped at its fifth hour and 09Z's listing is failing.
    listing(&feeds, at(12, 10), 0..=5);
    feeds.on("prefix=hrrr.20261212/conus/hrrr.t09z", 503, "");
    listing(&feeds, at(12, 8), (0..=18).filter(|l| *l != 3));
    let mut p = phone(390.0, 844.0);
    p.insets = [0.0, 47.0, 0.0, 34.0];
    p.rest(9);
    let resting = bottom(&p);
    pick(&mut p, 0);
    p.until("the 12Z run", |p| ready(p, 0));
    assert!(
        !feeds.take().iter().any(|l| l.contains("prefix=hrrr")),
        "nothing is listed until the runs are looked at"
    );
    p.tap("Forecast models and products");
    p.rest(20);
    p.activate("Make the panel taller");
    p.rest(20);
    p.until("the listings", |p| {
        p.hears("12Z Sat 12 Dec run") && p.hears("published to F+48h")
    });
    p.shot("strip-0-panel");
    let state = |p: &Phone, h| p.rig.app.run_strip(0).row(at(12, h)).unwrap().clone();
    p.until("the runs around it", |p| state(p, 11).has == Some(true));
    assert_eq!(state(&p, 13).state.short(), "not out");
    assert!(state(&p, 13).refused().is_some(), "a cycle due is not out");

    // Swiped to the right, the run before it, at the same clock time.
    let name = p.find("12Z Sat 12 Dec, F+6h").expect("the run's own row");
    let c = name.rect.center();
    p.drag(c, c + egui::vec2(90.0, 0.0), 8);
    p.until("11Z", |p| {
        p.rig.app.views[0].models.model_run == Some(at(12, 11)) && ready(p, 0)
    });
    let models = |p: &Phone| p.rig.app.views[0].models.clone();
    assert_eq!(
        (models(&p).model_run, models(&p).lead_min()),
        (Some(at(12, 11)), 420)
    );
    // The buttons do the same. 10Z has not this hour and nothing is known of 09Z.
    p.until("the runs before", |p| state(p, 8).has == Some(true));
    assert!(state(&p, 10).refused().unwrap().contains("F+8h"));
    assert_eq!(state(&p, 9).state.short(), "no answer");
    p.rest(5);
    assert!(
        p.hears("Compare with 12Z"),
        "10Z has not this hour: {:#?}",
        p.names()
    );
    p.shot("strip-1-stepped");
    p.activate("Later run: 12Z Sat 12 Dec");
    p.until("12Z again", |p| ready(p, 0));
    assert_eq!(models(&p).lead_min(), 360);
    let listed = p.rig.app.run_inventory.requests;
    assert!(listed <= 14, "{listed} listings");

    // Pin it, and pick another.
    let before = models(&p);
    p.activate("Pin 12Z as reference");
    p.rest(5);
    assert!(p.rig.app.run_compare(0).is_none());
    let chip = p
        .names()
        .into_iter()
        .find(|n| n.starts_with("11Z Sat 12 Dec run"))
        .unwrap();
    p.activate(&chip);
    p.until("11Z beside 12Z", |p| {
        p.rig.app.run_compare(0).is_some() && ready(p, 0)
    });
    let (c, pair) = p.rig.app.run_compare(0).unwrap();
    assert_eq!(
        (c.view, pair.run, pair.other),
        (RunView::Difference, at(12, 11), at(12, 12))
    );
    // Another step: the reference stays.
    p.rig.app.set_model_run(Some(at(12, 8)));
    p.until("08Z beside 12Z", |p| ready(p, 0));
    assert_eq!(p.rig.app.run_compare(0).unwrap().1.other, at(12, 12));
    p.rig.app.set_model_run(Some(at(12, 11)));
    p.until("11Z beside 12Z", |p| ready(p, 0));

    // A tap on the map reads both, and the strip on the map turns between them.
    p.tap("Close workstation windows");
    p.rest(30);
    assert_eq!(bottom(&p), resting);
    let center = p.screen().center();
    p.tap_at(egui::pos2(center.x + 30.0, center.y - 60.0));
    p.rest(9);
    p.shot("strip-2-reading");
    let said = p.texts.join(" | ");
    for want in [
        "11Z F+7h: ",
        "12Z F+6h: ",
        "change ",
        " dBZ (11Z − 12Z)",
        "18:00Z",
    ] {
        assert!(said.contains(want), "{want}: {said}");
    }
    let strip = p.find("DIFFERENCE 11Z").expect("the strip on the map").rect;
    assert!(strip.height() >= 48.0 || strip.height() >= 40.0);
    p.tap_at(strip.center());
    p.rest(9);
    assert_eq!(p.rig.app.run_compare(0).unwrap().0.view, RunView::Other);
    assert!(p.says("REFERENCE RUN 12Z"), "{:#?}", p.texts);
    p.shot("strip-3-flipped");
    p.rig.app.flip_run();
    p.rest(5);
    assert!(p.says("RUN 11Z"), "{:#?}", p.texts);

    // Saved, and opened again when the reference has gone.
    p.rig.app.set_run_view(RunView::Difference);
    let snap = crate::workspace::PaneSnap::capture(&p.rig.app.views[0]);
    let text = serde_json::to_string(&snap).unwrap();
    let gone = file(at(12, 12), 6);
    feeds.on(&gone, 404, "");
    feeds.on(&format!("{gone}.idx"), 404, "");
    let mut q = phone(390.0, 844.0);
    q.rest(9);
    let snap: crate::workspace::PaneSnap = serde_json::from_str(&text).unwrap();
    snap.apply(&mut q.rig.app.views[0]);
    q.rig.app.views[0].fields_on.insert(FL::Hrrr);
    q.until("the reference is missed", |q| {
        q.rig.app.run_compare(0).is_some_and(|(c, p)| {
            matches!(q.rig.app.compare_state(c, p), CompareState::Unavailable(_))
        })
    });
    let (c, pair) = q.rig.app.run_compare(0).unwrap();
    assert_eq!(
        (c.view, pair.run, pair.other, pair.valid()),
        (RunView::Difference, at(12, 11), at(12, 12), at(12, 18))
    );
    q.rest(5);
    assert!(
        q.says("NO COMPARISON — 12Z F+6h: not published"),
        "{:#?}",
        q.texts
    );
    q.shot("strip-4-reopened");
    q.rig.app.set_run_compare(None);
    q.rest(5);
    assert_eq!(models(&q), before, "the pane as it was before the pin");
    assert!(q.rig.app.views[0].run_reference.is_none());
}

/// The last two HRRR runs that are out, from NOAA's own bucket. Needs the network:
/// `HOOKECHO_UPSTREAM=<proxy>`.
#[test]
#[ignore = "network + GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_runs_strip_with_a_public_pair() {
    let feeds = Feeds::start();
    feeds.relay(std::env::var("HOOKECHO_UPSTREAM").unwrap_or_default());
    let mut p = phone(390.0, 844.0);
    p.rest(9);
    pick(&mut p, 0);
    let newest = BModel::Hrrr.run_choices(Utc::now(), 3)[1];
    p.rig.app.views[0].models.model_run = Some(newest);
    p.until("the run", |p| ready(p, 0));
    p.tap("Forecast models and products");
    p.rest(5);
    p.activate("Make the panel taller");
    p.until("its neighbours", |p| {
        let s = p.rig.app.run_strip(0);
        s.step(false)
            .is_some_and(|r| s.row(r).unwrap().has == Some(true))
    });
    for r in &p.rig.app.run_strip(0).rows {
        println!("{} {}", r.run.format("%d %HZ"), r.state.long());
    }
    p.shot("strip-real-panel");
    p.rig.app.pin_run(newest);
    let before = p.rig.app.run_strip(0).step(false).unwrap();
    p.rig.app.set_model_run(Some(before));
    p.until("the difference", |p| {
        p.rig.app.run_compare(0).is_some() && ready(p, 0)
    });
    p.tap("Close workstation windows");
    p.rest(30);
    let c = p.screen().center();
    p.tap_at(egui::pos2(c.x, c.y));
    p.rest(9);
    p.shot("strip-real-difference");
    println!("{}", p.texts.join(" | "));
    println!("{} bytes in all, relayed", feeds.bytes());
    assert!(p.says("change "));
}

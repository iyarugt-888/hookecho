use super::*;

/// The night the clocks go back has one o'clock twice, told apart by the zone.
#[test]
fn an_hour_said_twice_is_told_apart() {
    let tz: wxdata::tz::Tz = "America/Chicago".parse().unwrap();
    let at = |t: &str| hour(t.parse().unwrap(), Some(tz));
    assert_eq!(at("2026-11-01T06:00:00Z"), "Sun Nov 1, 1:00 AM CDT");
    assert_eq!(at("2026-11-01T07:00:00Z"), "Sun Nov 1, 1:00 AM CST");
}

/// The night they go forward has no two o'clock, a day that is over in Greenwich is not over here,
/// and the same weekday a week on is another day.
#[test]
fn an_hour_is_named_by_its_own_day() {
    let tz: wxdata::tz::Tz = "America/Chicago".parse().unwrap();
    let at = |t: &str| hour(t.parse().unwrap(), Some(tz));
    assert_eq!(at("2026-03-08T07:00:00Z"), "Sun Mar 8, 1:00 AM CST");
    assert_eq!(at("2026-03-08T08:00:00Z"), "Sun Mar 8, 3:00 AM CDT");
    assert_eq!(at("2027-01-01T00:00:00Z"), "Thu Dec 31, 6:00 PM CST");
    assert_eq!(at("2026-06-01T17:00:00Z"), "Mon Jun 1, 12:00 PM CDT");
    assert_eq!(at("2026-06-08T17:00:00Z"), "Mon Jun 8, 12:00 PM CDT");
    let none = hour("2027-01-01T00:00:00Z".parse().unwrap(), None);
    assert!(none.starts_with("Fri Jan 1, "), "{none}");
}

/// Models are set against each other only at an hour they both have.
#[test]
fn models_are_compared_at_one_hour_or_not_at_all() {
    let lines = vec![
        (
            HRRR,
            vec![(t(0), Some(20.0)), (t(1), None), (t(2), Some(22.0))],
        ),
        (
            GFS,
            vec![(t(0), Some(17.5)), (t(1), Some(18.0)), (t(3), Some(19.0))],
        ),
    ];
    assert_eq!(spread(&lines, t(0)), Some((2, 17.5, 20.0)));
    assert_eq!(spread(&lines, t(1)), None, "one of them is missing");
    assert_eq!(spread(&lines, t(2)), None, "the other is an hour later");
    assert!(Product::Quick(Quick::Temp2m).instant());
    assert!(!Product::Quick(Quick::Precip).instant());
}

fn t(h: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_791_763_200 + h * 3600, 0).unwrap()
}

const POINT: (f64, f64) = (-97.5, 35.5);
const HRRR: PointModel = PointModel::Regional(Regional::Hrrr);
const GFS: PointModel = PointModel::Global(GlobalModel::Gfs);

fn models(which: &[PointModel]) -> PointModels {
    let mut pm = PointModels {
        models: which.to_vec(),
        low: Some(false),
        ..Default::default()
    };
    let cell = crate::app::point_forecast::point_key(POINT.0, POINT.1);
    pm.key = Some((cell, pm.product.clone()));
    pm
}

fn hold(pm: &mut PointModels, m: PointModel, run: i64, read: i64, leads: &[(u16, Option<f32>)]) {
    let (cell, product) = pm.key.clone().unwrap();
    let key = SetKey {
        cell,
        model: m,
        product,
        run: t(run),
        small: pm.small(m),
    };
    pm.cache.seen(key.clone(), None, t(read));
    for (l, v) in leads {
        pm.cache.put(&key, *l, *v);
    }
}

#[test]
fn a_value_is_its_own_hours_or_says_which() {
    let points = vec![
        (t(0), Some(1.0)),
        (t(1), None),
        (t(4), Some(4.0)),
        (t(12), Some(9.0)),
    ];
    assert_eq!(at(&points, t(0)), At::Value(1.0));
    assert_eq!(at(&points, t(1)), At::Gap);
    assert_eq!(at(&points, t(3)), At::Near(t(4), 4.0));
    assert_eq!(at(&points, t(8)), At::None);
}

/// The quick view is a fraction of the full one; what is held is not counted again; a size nobody
/// knows is said to be unknown rather than left out of the sum.
#[test]
fn an_estimate_counts_only_what_is_left_and_owns_up_to_the_rest() {
    let mut pm = models(&[HRRR]);
    pm.product = Product::Quick(Quick::Snow);
    pm.key = Some((pm.key.clone().unwrap().0, pm.product.clone()));
    pm.sizes.insert("hrrr/snod".into(), 1_000_000);
    let quick = pm.estimate(POINT, Span::H6, t(6));
    let day = pm.estimate(POINT, Span::H24, t(6));
    assert!(quick.leads * 3 < day.leads, "{quick:?} {day:?}");
    assert_eq!(quick.bytes, quick.leads as u64 * 1_000_000);
    // The same run, found a minute ago, with the quick view's hours in hand.
    let have: Vec<_> = (5..=12).map(|l| (l, Some(1.0))).collect();
    hold(&mut pm, HRRR, 0, 6, &have);
    assert_eq!(
        pm.estimate(POINT, Span::H6, t(6)).text(),
        "already on this device"
    );
    let rest = pm.estimate(POINT, Span::H24, t(6));
    assert_eq!(rest.leads, day.leads - have.len());
    // A gap is something to ask for again.
    hold(&mut pm, HRRR, 0, 6, &[(7, None)]);
    assert_eq!(pm.estimate(POINT, Span::H6, t(6)).leads, 1);
    // Another model nobody has read.
    let odd = Product::Field {
        var: "HLCY".into(),
        level: "3000-0 m above ground".into(),
        kind: TimingKind::Instant,
        vector: false,
    };
    let mut pm = models(&[HRRR, GFS]);
    pm.product = odd.clone();
    assert_eq!(
        pm.estimate(POINT, Span::H6, t(6)).text(),
        "size not known yet"
    );
    pm.sizes.insert(size_name(HRRR, &odd, false), 2_000_000);
    let text = pm.estimate(POINT, Span::H6, t(6)).text();
    assert!(text.ends_with("+ GFS (size not known)"), "{text}");
}

/// Values held of the run being read stay on show, and an older run only until then.
#[test]
fn the_run_on_show_has_values() {
    let mut pm = models(&[GFS]);
    hold(&mut pm, GFS, 0, 1, &[(8, Some(1.0))]);
    hold(&mut pm, GFS, 6, 7, &[]);
    assert_eq!(pm.shown_key(GFS).unwrap().run, t(0));
    hold(&mut pm, GFS, 6, 7, &[(2, Some(2.0))]);
    assert_eq!(pm.shown_key(GFS).unwrap().run, t(6));
    assert_eq!(pm.series(GFS, t(8)), vec![(t(8), Some(2.0))]);
    assert!(pm.known(GFS, t(8)).is_none(), "an hour old");
    assert!(pm.known(GFS, t(7)).is_some());
}

/// Closing stops everything out, keeps what came, and asks for nothing by itself afterwards.
#[test]
fn closing_stops_the_readings_and_keeps_what_they_sent() {
    let mut pm = models(&[HRRR]);
    pm.load(Span::H24);
    let (tx, rx) = std::sync::mpsc::channel();
    pm.lines.insert(HRRR, Line::loading(rx));
    // As the page's clock has it, so that the run is not too old to keep.
    let now = crate::app::point_forecast::clock();
    let run = DateTime::from_timestamp(now.timestamp() / 3600 * 3600, 0).unwrap();
    tx.send(LineMsg::Named(None, None)).unwrap();
    tx.send(LineMsg::Run(run, 24)).unwrap();
    tx.send(LineMsg::Points(vec![(
        run + chrono::Duration::hours(1),
        Some(5.0),
    )]))
    .unwrap();
    pm.stop();
    assert!(pm.wanted.is_none() && pm.lines.is_empty() && pm.span == Span::H6);
    assert_eq!(pm.cache.values(), 1);
    assert!(
        tx.send(LineMsg::Done).is_err(),
        "a late answer has nowhere to go"
    );
    assert_eq!(pm.series(HRRR, now).len(), 1);
}

#[test]
fn range_choices_show_cadence_and_only_uncached_samples() {
    let mut estimate = Estimate::default();
    assert_eq!(
        estimate.choice(Span::H48),
        "48 hours · hourly\nnothing to download"
    );
    estimate.leads = 1;
    estimate.bytes = 1_000_000;
    assert_eq!(
        estimate.choice(Span::D5),
        "5 days · every 3 h\n1 sample · about 1.0 MB"
    );
    estimate.leads = 2;
    estimate.unknown.push("GFS");
    let full = estimate.choice(Span::D10);
    assert!(full.starts_with("Full range · every 6 h\n2 samples"));
    assert!(full.ends_with("+ GFS (size not known)"));
}

/// Low data reads three models as a few points and none of the others by itself; each way of
/// reading has its own size, and the user's choice moves the estimate at once.
#[test]
fn low_data_costs_kilobytes_and_leaves_whole_fields_to_be_asked_for() {
    const ECMWF: PointModel = PointModel::Global(GlobalModel::Ecmwf);
    let mut pm = models(&[HRRR, GFS, ECMWF]);
    let whole = pm.estimate(POINT, Span::H6, t(6));
    pm.set_low(true);
    let low = pm.estimate(POINT, Span::H6, t(6));
    // Two of them ask which runs are out; the values themselves are a few kilobytes.
    let listings = 2 * super::super::runs::LISTING_BYTES;
    assert!(
        (listings..listings + 5_000).contains(&low.bytes) && whole.bytes > 10_000_000,
        "{low:?} {whole:?}"
    );
    assert!(
        low.unknown.is_empty() && low.text().ends_with(" kB"),
        "{}",
        low.text()
    );
    assert_eq!(pm.way(ECMWF), Way::Ask);
    // Wind is two fields, and is estimated as two.
    pm.product = Product::Quick(Quick::Wind10m);
    assert!(pm.estimate(POINT, Span::H6, t(6)).bytes > low.bytes);
    pm.product = Product::default();
    // One model's whole field, by name; the others stay small.
    pm.read_whole(HRRR);
    assert_eq!(
        (pm.way(HRRR), pm.way(GFS)),
        (Way::Whole, Way::Small(Cut::Gfs))
    );
    assert!(pm.estimate(POINT, Span::H6, t(6)).bytes > 5_000_000);
    pm.set_low(false);
    assert!(pm.whole.is_empty() && pm.wanted.is_none() && pm.changed);
}

/// The device decides until the user does.
#[test]
fn a_metered_link_is_low_data_until_told_otherwise() {
    let mut pm = PointModels {
        metered: true,
        ..Default::default()
    };
    assert!(pm.low());
    pm.restore_view(false, &BTreeMap::new(), Some(false));
    assert!(!pm.low());
}

/// Both sea-level pressures go by their own names in the files.
#[test]
fn small_reads_name_the_field_as_each_model_does() {
    let p = Product::Quick(Quick::Mslp);
    assert_eq!(small_names(&p, Cut::Hrrr).var, "MSLMA");
    assert_eq!(small_names(&p, Cut::Gfs).var, "PRMSL");
    assert_eq!(
        small_names(&Product::Quick(Quick::Height500), Cut::Rap).level,
        "500 mb"
    );
}

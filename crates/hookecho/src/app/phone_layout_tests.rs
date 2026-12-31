//! How much of a phone's screen the map keeps, at each size the Station is laid out for.
//! See `phone_rig_tests` for how to run these.
use super::a11y::faults;
use super::guidance::{list, live, put, ready, MODELS};
use super::*;
use crate::model_browser::BModel;

/// Points inside the system bars, with those bars: small to large, then on its side.
const SHAPES: [(f32, f32, [f32; 4]); 7] = [
    (320.0, 568.0, [0.0, 20.0, 0.0, 0.0]),
    (360.0, 640.0, [0.0, 24.0, 0.0, 48.0]),
    (390.0, 844.0, [0.0, 47.0, 0.0, 34.0]),
    (412.0, 915.0, [0.0, 30.0, 0.0, 24.0]),
    (480.0, 960.0, [0.0, 30.0, 0.0, 20.0]),
    (640.0, 360.0, [0.0, 0.0, 0.0, 20.0]),
    (844.0, 390.0, [0.0, 0.0, 0.0, 21.0]),
];

fn whole(p: &Phone) -> f32 {
    let [l, t, r, b] = p.insets;
    (p.size.x - l - r) * (p.size.y - t - b)
}

/// The map's share of the screen inside the system bars, in percent.
fn share(p: &Phone) -> f32 {
    p.rig.app.chrome_rect.area() / whole(p) * 100.0
}

/// The same without what floats over the map: buttons, the pill, notices.
fn clear(p: &Phone) -> f32 {
    let map = p.rig.app.chrome_rect;
    let over: Vec<_> = p
        .items
        .iter()
        .filter(|i| i.clickable() && !i.name.starts_with("Map. "))
        .map(|i| i.rect.intersect(map))
        .filter(|r| r.is_positive())
        .collect();
    let (mut free, mut y) = (0u32, map.top() + 1.0);
    while y < map.bottom() {
        let mut x = map.left() + 1.0;
        while x < map.right() {
            free += u32::from(!over.iter().any(|r| r.contains(egui::pos2(x, y))));
            x += 2.0;
        }
        y += 2.0;
    }
    free as f32 * 4.0 / whole(p) * 100.0
}

/// The share kept with Models open before the sheet was made lower, by size.
const BEFORE: [f32; 7] = [63.0, 67.0, 76.0, 78.0, 80.0, 47.0, 52.0];

#[test]
#[ignore = "GPU + HOOKECHO_PHONE: run in its own process"]
fn gpu_phone_map_share_at_every_shape() {
    let f = Feeds::start();
    for run in BModel::Hrrr.run_choices(Utc::now(), 3) {
        let leads: Vec<u16> = (0..=18).collect();
        list(&f, run, &leads);
        for l in &leads {
            put(&f, run, *l);
        }
    }
    let mut bad = Vec::new();
    println!("size: radar | timeline open | HRRR hour, Models open | hours open | folded (share, clear of buttons)");
    for ((w, h, insets), before) in SHAPES.into_iter().zip(BEFORE) {
        let mut p = Phone::new(w, h);
        p.draws = true;
        p.insets = insets;
        p.rest(5);
        // Old enough that the map must say so.
        live(&mut p, 14);
        p.rest(20);
        let mut out = Vec::new();
        let mut note = |p: &Phone, what: &str| {
            out.push(format!("{:.0}/{:.0}", share(p), clear(p)));
            // The rows of runs and hours are drawn sideways: what is out of sight is no fault.
            let rows = |b: &String| b.contains(" run, begins ") || b.contains("Button \"F+");
            bad.extend(faults(p, what).into_iter().filter(|b| !rows(b)));
        };
        note(&p, "radar");
        assert!(p.says("Aging \u{b7} newest scan 14m old"), "{:#?}", p.texts);
        p.shot(&format!("share-{w}x{h}-radar"));
        p.tap("timeline controls");
        p.rest(5);
        note(&p, "timeline");
        p.shot(&format!("share-{w}x{h}-timeline"));
        p.back();
        p.tap(MODELS);
        p.until("an hour", ready);
        p.rest(150);
        note(&p, "models");
        assert!(share(&p) >= before, "{w}x{h}: {} of {before}", share(&p));
        // What has to be read is all there: old, a forecast, not observed, for when.
        let strip = |p: &Phone| {
            let t = p.texts.iter().find(|t| t.contains("NOT OBSERVED"));
            assert!(t.is_some_and(|t| t.contains("valid ")), "{:#?}", p.texts);
            crate::app::pane_legends::forecast_strip_bottom(&p.rig.ctx).unwrap()
        };
        strip(&p);
        assert!(p.says("Aging \u{b7} newest scan"));
        let row = p
            .texts
            .iter()
            .find(|t| t.starts_with("HRRR ") && t.contains(':'));
        assert!(row.is_some_and(|t| !t.contains('\u{2026}')), "{row:?}");
        // And under nothing: neither a notice nor a new warning covers it.
        p.rig.app.toasts.clear();
        p.rig.app.service_failures.clear();
        p.rig
            .app
            .toast(ToastKind::Error, "Weather alerts unavailable \u{2014} test");
        p.rest(3);
        p.shot(&format!("share-{w}x{h}-models"));
        if let Some(i) = p.find("Alert coverage incomplete (") {
            assert!(i.rect.top() > strip(&p), "{w}x{h}: {}", i.rect);
        }
        p.rig
            .app
            .banner("Tornado Warning".into(), "Cleveland".into());
        p.rest(3);
        let new = p.find("New Tornado Warning").unwrap().rect;
        assert!(p.rig.app.phone_notice_top(&p.rig.ctx) >= new.bottom());
        assert!(strip(&p) > new.bottom());
        p.shot(&format!("share-{w}x{h}-warning"));
        p.rig.app.warning_banners.clear();
        if h > w {
            p.tap("Pick the forecast hour");
            p.until("the listing", |p| p.hears("Next forecast hour"));
            p.rest(10);
            note(&p, "hours");
            p.shot(&format!("share-{w}x{h}-hours"));
            p.back();
        }
        p.tap("Close workstation windows");
        p.rest(20);
        note(&p, "folded");
        println!("{w}x{h}: {}", out.join(" | "));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

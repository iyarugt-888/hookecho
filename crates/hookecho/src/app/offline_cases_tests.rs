//! An event taken offline and played with no signal, used as on a phone, on the real scans of the
//! Moore tornado (`HOOKECHO_MOORE_DIR`) and the warnings and reports the IEM archive has of it.

use super::super::offline_cases::Action;
use super::archive::*;
use super::*;
use crate::offline_case as store;

pub(super) struct Dir(pub std::path::PathBuf);

impl Dir {
    pub(super) fn new() -> Self {
        let name = format!("hookecho-offline-{}", std::process::id());
        let d = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&d).unwrap();
        store::reopen(&d.join("library"));
        Dir(d)
    }

    /// The app closed and started again.
    pub(super) fn restart(&self, p: &mut Phone) {
        p.rig.app.archive = Default::default();
        crate::open_volume::close("KTLX-F");
        crate::open_volume::close("KINX-F");
        store::reopen(&self.0.join("library"));
        p.rest(5);
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn feeds(f: &Feeds) {
    let warnings = include_str!("../../tests/data/iem_sbw_oun_20130520_2000.json");
    let reports = include_str!("../../tests/data/iem_lsr_ok_20130520.json");
    f.on("geojson/sbw.py", 200, warnings);
    f.on("geojson/lsr.geojson", 200, reports);
    let discussions = include_str!("../../tests/data/iem_mcd_20130520.json");
    f.on("nws/spc_mcd.geojson", 200, discussions);
}

pub(super) fn case<R>(f: impl FnOnce(&store::SavedCase) -> R) -> R {
    store::with(|l| f(&l.cases[0])).unwrap()
}

fn tally() -> store::Tally {
    case(store::SavedCase::tally)
}

pub(super) fn idle(p: &Phone) -> bool {
    p.rig.app.archive.offline.jobs.is_empty()
}

fn radar(asked: &[String]) -> Vec<&String> {
    asked
        .iter()
        .filter(|a| a.contains("nexrad-level2") || a.contains("_V06"))
        .collect()
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_offline_case_saved_played_exported_and_removed() {
    let d = Dir::new();
    let f = archive_feeds();
    serve(&f);
    feeds(&f);
    // The scans come slowly, so that there is a download to pause.
    let slow = |held| {
        for (name, b) in moore("KTLX").into_iter().skip(5) {
            f.rule(
                &format!("2013/05/20/KTLX/{name}"),
                200,
                b,
                Duration::ZERO,
                held,
            );
        }
    };
    slow(true);
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    p.rig.app.toasts.clear();
    let live_site = p.rig.app.views[0].site.clone();

    // Choose what to keep.
    browse(&mut p);
    press(&mut p, "Look at the scans of Moore");
    p.until("the listing", |p| p.hears("KTLX: 9 scans"));
    press(&mut p, "Second radar");
    p.rest(5);
    let second = |p: &Phone| p.names().into_iter().find(|n| n.starts_with("KINX  "));
    if second(&p).is_none() {
        let box_ = p.find("Second radar").unwrap().rect;
        p.tap_at(egui::pos2(box_.right() + 40.0, box_.center().y));
    }
    let kinx = second(&p).unwrap_or_else(|| panic!("{:#?}", p.names()));
    p.tap(&kinx);
    p.until("the second listing", |p| p.hears("KINX: 4 scans"));
    press(&mut p, "Save offline");
    p.rest(5);
    let mid = p.screen().center();
    p.scroll(mid, -260.0);
    p.rest(5);
    p.shot("offline-0-choose");
    assert!(
        p.hears("KTLX, 9 scans") && p.hears("About "),
        "{:#?}",
        p.texts
    );
    press(&mut p, "Not now");
    press(&mut p, "Save offline");
    press(&mut p, "Start download");
    p.until("five scans", |_| case(|c| c.scans("KTLX").0.len()) == 5);
    p.rest(5);
    press(&mut p, "Pause Moore");
    p.shot("offline-1-paused");
    let had = tally();
    assert!(idle(&p) && had.have >= 5 && !had.whole(), "{had:?}");
    assert!(p.hears("still to download"));

    // Closed there. What had come is still there, and is not asked for again.
    d.restart(&mut p);
    assert_eq!(tally().have, had.have);
    f.take();
    for (name, _) in moore("KTLX").into_iter().skip(5) {
        f.release(&format!("2013/05/20/KTLX/{name}"));
        f.on(&format!("2013/05/20/KTLX/{name}"), 503, "Slow Down");
    }
    press(&mut p, "Resume Moore");
    p.until_long("the failures", 40, idle);
    assert!(tally().failed > 0, "{:?}", tally());
    p.rest(5);
    assert!(p.hears("Try again Moore"), "{:#?}", p.names());
    p.shot("offline-2-failed");
    slow(false);
    press(&mut p, "Try again Moore");
    p.until_long("the rest", 40, idle);
    p.rest(5);
    assert!(tally().whole(), "{:?}", tally());
    let again = f.take();
    let first = moore("KTLX").remove(0).0;
    assert!(
        !again.iter().any(|a| a.contains(&first)),
        "{first} came twice"
    );
    p.rig.app.toasts.clear();
    p.shot("offline-3-saved");
    let id = case(|c| c.id.clone());

    // Airplane mode from here on, and a fresh start.
    f.on("", 503, "");
    d.restart(&mut p);
    f.take();
    press(&mut p, "Play saved Moore");
    settle(&mut p, "the first set with no signal");
    assert_eq!(
        (selected(&p, 0), shown(&p, 1)),
        ("195941".into(), Some("200042".into()))
    );
    assert!(p.says("SAVED ARCHIVE"), "{:#?}", p.texts);
    let app = &p.rig.app;
    assert_eq!(app.views[0].site.as_deref(), Some("KTLX-F"));
    assert_eq!(app.views[1].site.as_deref(), Some("KINX-F"));
    p.until("the warnings of the time", |p| {
        !p.rig.app.arch_warns.is_empty() && {
            let a = &p.rig.app;
            a.arch_warn_shown
                .and_then(|b| a.arch_warns.peek(&b))
                .is_some_and(|w| w.len() == 4)
        }
    });
    p.until("the reports of the time", |p| {
        let a = &p.rig.app;
        a.arch_lsr_shown
            .and_then(|b| a.arch_lsr.peek(&b))
            .is_some_and(|w| w.len() == 10)
    });
    p.rig.app.toasts.clear();
    p.shot("offline-4-airplane");
    // Into the hole of the second radar: it says so, and shows nothing.
    for _ in 0..3 {
        p.rig.app.views[0].timeline.step(1);
        settle(&mut p, "a step");
    }
    assert_eq!((selected(&p, 0), shown(&p, 1)), ("201229".into(), None));
    assert!(p.says("KINX unavailable, nearest is"), "{:#?}", p.texts);
    p.shot("offline-5-hole");
    let asked = f.take();
    assert!(radar(&asked).is_empty(), "{:?}", radar(&asked));

    // An analysis saved now names the radars, not this device's files.
    let analysis = p.rig.app.capture_case();
    assert_eq!(analysis.sites, ["KTLX", "KINX"]);
    assert_eq!(analysis.workspace.panes[1].site.as_deref(), Some("KINX"));

    // One saved scan goes bad: that is said, and nothing is put in its place.
    let sha = case(|c| {
        c.items
            .iter()
            .find(|i| i.name.contains("_202058"))
            .unwrap()
            .sha256
            .clone()
    });
    let sha = sha.unwrap();
    let object = store::with(|l| l.object(&sha)).unwrap();
    let good = std::fs::read(&object).unwrap();
    let mut bad = good.clone();
    bad[100_000] ^= 0x55;
    std::fs::write(&object, &bad).unwrap();
    d.restart(&mut p); // and nothing of it is left in memory
    browse(&mut p);
    press(&mut p, "Play saved Moore");
    settle(&mut p, "the first set again");
    f.take(); // the live view's, before it
    let last = p.rig.app.views[0].timeline.frames.len() as i32 - 1;
    p.rig.app.views[0].timeline.step(last);
    p.until("the damage", |p| p.says("the saved file is"));
    assert_eq!(selected(&p, 0), "202058");
    assert_ne!(shown(&p, 0).as_deref(), Some("202058"));
    p.shot("offline-6-damaged");
    let asked = f.take();
    assert!(radar(&asked).is_empty(), "{:?}", radar(&asked));

    // Back to live, and the case offers to mend itself.
    p.tap("Return to live");
    p.rest(10);
    assert_eq!(p.rig.app.views[0].site, live_site);
    browse(&mut p);
    press(&mut p, "Try again Moore");
    p.until_long("no signal", 40, idle);
    assert_eq!(tally().failed, 1, "nothing mends it with no signal");
    std::fs::write(&object, &good).unwrap();
    f.on("2013/05/20/KTLX/", 503, "");
    let all = moore("KTLX");
    for (name, b) in &all {
        f.on(&format!("2013/05/20/KTLX/{name}"), 200, b.clone());
    }
    press(&mut p, "Try again Moore");
    p.until_long("the mended scan", 40, idle);
    assert!(tally().whole());

    // Out as one file, away, and back in from it.
    let ctx = p.rig.ctx.clone();
    let out = d.0.join("moore.hookcase");
    p.rig
        .app
        .export_offline(id.clone(), out.clone(), true, &ctx);
    p.until_long("the export", 40, idle);
    let size = std::fs::metadata(&out).unwrap().len();
    assert!(size > tally().bytes && size < tally().bytes + 100_000);
    f.on("", 503, "");
    press(&mut p, "Remove Moore");
    p.rest(3);
    assert!(p.hears("Frees "), "{:#?}", p.texts);
    p.shot("offline-7-remove");
    press(&mut p, "Remove it");
    p.rest(5);
    assert_eq!(store::with(|l| (l.cases.len(), l.used())), Some((0, 0)));
    assert!(!object.exists());
    p.rig.app.open_case(&import(&out), &ctx);
    p.until_long("the import", 40, idle);
    p.rest(5);
    assert!(tally().whole() && case(|c| c.id == id));
    p.rig.app.toasts.clear();
    press(&mut p, "Play saved Moore");
    settle(&mut p, "the imported case");
    assert_eq!(shown(&p, 1).as_deref(), Some("200042"));

    // Removed while it plays: the replay ends and the live view is back.
    p.rig.app.offline_action(Action::Remove(id), &ctx);
    p.rest(10);
    assert!(!p.rig.app.replaying() && p.rig.app.views[0].site == live_site);
    assert!(crate::open_volume::identifiers("KTLX-F").is_empty());

    // A case file of the old kind, with no data in it, still opens as it did.
    let old = d.0.join("old.json");
    std::fs::write(&old, analysis.to_json()).unwrap();
    p.rig.app.open_case(&import(&old), &ctx);
    p.rest(5);
    assert_eq!(p.rig.app.views[0].site.as_deref(), Some("KTLX"));
    assert!(p.rig.app.views[0].timeline.seek_target.is_some());
}

pub(super) fn import(path: &std::path::Path) -> crate::dialog::Import {
    crate::dialog::Import {
        kind: crate::dialog::ImportKind::Case,
        tag: String::new(),
        path: path.into(),
        bytes: None,
    }
}

/// The same list and panel in a desktop window.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_offline_case_on_a_desktop() {
    let _d = Dir::new();
    let f = archive_feeds();
    serve(&f);
    feeds(&f);
    let mut p = Phone::desk(1440.0, 900.0);
    p.draws = true;
    p.rest(5);
    let ctx = p.rig.ctx.clone();
    let events = crate::app::AppWindow::Events;
    p.rig
        .app
        .apply_palette(crate::app::PaletteAction::OpenWindow(events), &ctx);
    p.rest(10);
    press(&mut p, "Look at the scans of Moore");
    p.until("the listing", |p| p.hears("KTLX: 9 scans"));
    press(&mut p, "Save offline");
    p.rest(3);
    p.shot("offline-desk-1");
    press(&mut p, "Start download");
    p.until_long("the case", 40, idle);
    p.rest(5);
    assert!(tally().whole(), "{:?}", tally());
    p.rig.app.toasts.clear();
    press(&mut p, "Check Moore");
    p.until("the check", idle);
    assert!(tally().whole());
    p.rig.app.toasts.clear();
    p.shot("offline-desk-2");
    f.on("", 503, "");
    press(&mut p, "Play saved Moore");
    settle(&mut p, "the scan");
    p.rig.app.toasts.clear();
    p.shot("offline-desk-3");
}

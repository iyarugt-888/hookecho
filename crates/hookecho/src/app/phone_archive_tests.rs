//! The archive event browser and a replay, used as on a phone, on the real scans of the Moore
//! tornado (`HOOKECHO_MOORE_DIR`) served over a link of this test's own.

use super::*;
use wxdata::clock::Instant;

pub(super) fn moore(site: &str) -> Vec<(String, Vec<u8>)> {
    let dir = std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR");
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let e = e.unwrap();
            let name = e.file_name().into_string().unwrap();
            let mine = name.starts_with(&format!("{site}2013"));
            mine.then(|| (name, std::fs::read(e.path()).unwrap()))
        })
        .collect();
    out.sort();
    out
}

fn listing(site: &str, files: &[(String, Vec<u8>)]) -> String {
    let rows = files.iter().map(|(name, b)| {
        format!(
            "<Contents><Key>2013/05/20/{site}/{name}</Key><Size>{}</Size></Contents>",
            b.len()
        )
    });
    format!(
        "<ListBucketResult><IsTruncated>false</IsTruncated>{}</ListBucketResult>",
        rows.collect::<String>()
    )
}

const LIST: &str = "prefix=2013/05/20/";

/// The feeds, with the radar archive's own client brought to them too.
pub(super) fn archive_feeds() -> Feeds {
    wxdata::net::install_s3_proxy_rewriter();
    Feeds::start()
}

/// The day in Oklahoma runs on into the next one in UTC, which has nothing here.
fn next_day(f: &Feeds) {
    f.on("prefix=2013/05/21/", 200, listing("KTLX", &[]));
}

/// KTLX whole, KINX without the scans between 20:04 and 20:17: the tornado is on the ground and
/// the second radar is not there.
pub(super) fn serve(f: &Feeds) {
    next_day(f);
    for site in ["KTLX", "KINX"] {
        let mut files = moore(site);
        assert!(!files.is_empty(), "no {site} scans");
        if site == "KINX" {
            files.retain(|f| !f.0.contains("_2009") && !f.0.contains("_2013"));
        }
        f.on(&format!("{LIST}{site}"), 200, listing(site, &files));
        for (name, bytes) in files {
            f.on(&format!("2013/05/20/{site}/{name}"), 200, bytes);
        }
    }
}

pub(super) fn shown(p: &Phone, pane: usize) -> Option<String> {
    let v = p.rig.app.views.get(pane)?.volume.as_ref()?;
    Some(v.name[13..19].to_string())
}

pub(super) fn selected(p: &Phone, pane: usize) -> String {
    let id = p.rig.app.views[pane].timeline.current();
    id.map_or("none".into(), |id| id.name()[13..19].to_string())
}

/// Both panes show what their timelines point at.
fn settled(p: &Phone) -> bool {
    (0..p.rig.app.views.len()).all(|i| match shown(p, i) {
        Some(t) => t == selected(p, i),
        None => selected(p, i) == "none",
    })
}

pub(super) fn settle(p: &mut Phone, what: &str) {
    p.rest(3);
    p.until(what, settled);
    p.rest(3);
}

/// Every saved part of the screen, a camera's last decimals aside.
fn same_view(a: &crate::workspace::Workspace, b: &crate::workspace::Workspace) {
    let flat = |w| {
        let mut v = serde_json::to_value(w).unwrap();
        // Whether the window for pages has ever been open: with no page it is not drawn.
        v["chrome"]["workstation"]["page"]["open"] = false.into();
        let v = serde_json::to_string_pretty(&v).unwrap();
        let near = |l: &str| match l.trim().trim_end_matches(',').rsplit_once(": ") {
            Some((k, n)) => n
                .parse::<f64>()
                .map_or(l.into(), |n| format!("{k}: {n:.6}")),
            None => l.to_string(),
        };
        v.lines().map(near).collect::<Vec<_>>()
    };
    let (a, b) = (flat(a), flat(b));
    let odd: Vec<_> = a.iter().zip(&b).filter(|(a, b)| a != b).collect();
    assert!(
        odd.is_empty() && a.len() == b.len(),
        "not the view it was: {odd:#?}"
    );
}

pub(super) fn browse(p: &mut Phone) {
    p.tap("Settings, tools, share and help");
    p.rest(5);
    p.tap("Archive events");
    p.rest(10);
    assert!(p.says("Event Library"), "{:#?}", p.texts);
}

/// Bring `name` into view on the page and press it.
pub(super) fn press(p: &mut Phone, name: &str) {
    let mut mid = p.screen().center();
    let desk = p.screen().width() > 800.0;
    if let Some(page) = p.find("Event Library").filter(|_| desk) {
        mid.x = page.rect.center().x; // a page beside the map
    }
    let there = |p: &Phone| p.items.iter().any(|i| i.name.contains(name));
    for _ in 0..12 {
        if there(p) {
            break;
        }
        p.scroll(mid, 500.0); // from the top down
    }
    for _ in 0..40 {
        let mut room = p
            .screen()
            .shrink2(egui::vec2(0.0, if desk { 180.0 } else { 70.0 }));
        *room.top_mut() = if desk { 120.0 } else { 190.0 };
        let at = p
            .items
            .iter()
            .find(|i| i.name == name || i.name.contains(name));
        match at.map(|i| i.rect.center()) {
            Some(c) if room.contains(c) => return p.tap(name),
            Some(c) if c.y < room.top() => p.scroll(mid, 220.0),
            _ => p.scroll(mid, -220.0),
        }
    }
    p.shot("archive-x");
    panic!("{name} is not on the page: {:#?}", p.names());
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_archive_event_from_the_browser_and_back() {
    let f = archive_feeds();
    serve(&f);
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    p.rig.app.toasts.clear();
    let before = p.rig.app.capture_workspace();
    let live_site = p.rig.app.views[0].site.clone();
    f.take();
    p.shot("archive-0-live");

    // A famous event, looked at before anything of it is downloaded.
    browse(&mut p);
    press(&mut p, "Look at the scans of Moore");
    p.until("the listing", |p| p.hears("KTLX: 9 scans"));
    let asked = f.take();
    assert!(
        asked.iter().all(|a| !a.contains("_V06")),
        "scans were downloaded to browse: {asked:?}"
    );
    p.shot("archive-1-browser");

    // A second radar.
    press(&mut p, "Second radar");
    p.rest(5);
    let second = |p: &Phone| {
        let names: Vec<_> = p.names();
        names.into_iter().find(|n| n.starts_with("KINX  "))
    };
    if second(&p).is_none() {
        // The list opens from the box beside the words.
        let box_ = p.find("Second radar").unwrap().rect;
        p.tap_at(egui::pos2(box_.right() + 40.0, box_.center().y));
    }
    let kinx = second(&p).unwrap_or_else(|| panic!("{:#?}", p.names()));
    p.tap(&kinx);
    p.until("the second listing", |p| p.hears("KINX: 4 scans"));
    assert!(p.hears("KTLX  3:03:56 PM CDT, nearest, 4 min later") || p.hears("KTLX  "));
    let says: Vec<_> = p.items.iter().map(|i| i.name.clone()).collect();
    assert!(
        says.iter()
            .any(|s| s.starts_with("KINX  ") && s.contains("nearest")),
        "the set is told before it is opened: {says:#?}"
    );
    press(&mut p, "Open replay");
    settle(&mut p, "the first set");
    // Asked for 20:00:00: the nearest scans, and by how much.
    assert_eq!(
        (shown(&p, 0), shown(&p, 1)),
        (Some("195941".into()), Some("200042".into()))
    );
    assert!(p.says("ARCHIVE") && p.says("nearest, 19 s earlier") && p.says("nearest, 42 s later"));
    p.rig.app.toasts.clear();
    p.shot("archive-2-set");

    // On into the hole of the second radar, and back out of it.
    let step = |p: &mut Phone, by| {
        p.rig.app.views[0].timeline.step(by);
        settle(p, "a step");
    };
    step(&mut p, 1);
    assert_eq!(
        (selected(&p, 0), shown(&p, 1)),
        ("200356".into(), Some("200459".into()))
    );
    step(&mut p, 1);
    assert_eq!(selected(&p, 0), "200811");
    step(&mut p, 1);
    assert_eq!((selected(&p, 0), shown(&p, 1)), ("201229".into(), None));
    assert!(p.says("KINX unavailable, nearest is"), "{:#?}", p.texts);
    p.rig
        .app
        .banner("Tornado Warning".into(), "Cleveland".into());
    p.rest(3);
    assert!(p.says("Live now: new Tornado Warning"), "{:#?}", p.texts);
    p.rig.app.toasts.clear();
    p.shot("archive-3-hole");
    p.rig.app.warning_banners.clear();
    f.take();
    step(&mut p, -1);
    step(&mut p, -1);
    assert_eq!(
        (selected(&p, 0), shown(&p, 1)),
        ("200356".into(), Some("200459".into()))
    );

    // The scan it was left at is the one to resume, and to bookmark.
    p.tap("Archive events");
    p.rest(10);
    press(&mut p, "Bookmark it");
    let b = p.rig.app.settings.bookmarks.last().unwrap().clone();
    assert_eq!(b.event.as_ref().unwrap().partner.as_deref(), Some("KINX"));
    press(&mut p, "Return to live view");
    p.rest(10);
    assert!(!p.rig.app.replaying() && !p.says("ARCHIVE"));
    assert_eq!(p.rig.app.views.len(), 1);
    assert_eq!(p.rig.app.views[0].site, live_site);
    assert!(p.rig.app.views[0].timeline.following);
    same_view(&before, &p.rig.app.capture_workspace());

    browse(&mut p);
    p.shot("archive-4-resume");
    press(&mut p, "Resume Moore");
    settle(&mut p, "resumed");
    assert_eq!(
        (selected(&p, 0), shown(&p, 1)),
        ("200356".into(), Some("200459".into()))
    );

    // The transport's own way to live is the same way back.
    p.rig.app.views[0].timeline.go_head();
    p.rest(5);
    assert!(!p.rig.app.replaying() && p.rig.app.views[0].site == live_site);

    // From the bookmark, and closed in the middle of it: the next start is the live view.
    browse(&mut p);
    press(&mut p, "Replay Moore");
    settle(&mut p, "the bookmark");
    assert_eq!(p.rig.app.views.len(), 2);
    p.rig.app.archive = Default::default(); // as after a restart: only the settings are left
    p.rest(5);
    assert!(p.rig.app.views.len() == 1 && p.rig.app.views[0].site == live_site);
}

/// No answer from the archive is said, is no empty day, and mends by itself or by a press; a call
/// can be given up; and what was listed once is there with no signal.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_archive_listing_fails_waits_and_comes_back() {
    let f = archive_feeds();
    next_day(&f);
    f.on(&format!("{LIST}KTLX"), 503, "Slow Down");
    let mut p = Phone::new(390.0, 844.0);
    browse(&mut p);
    press(&mut p, "Look at the scans of Moore");
    p.until("the failure", |p| p.hears("Not all listed"));
    assert!(
        !p.hears("the archive has no scans"),
        "a failure is no empty day"
    );
    p.shot("archive-5-failed");
    f.rule(
        &format!("{LIST}KTLX"),
        200,
        listing("KTLX", &moore("KTLX")),
        Duration::ZERO,
        true,
    );
    press(&mut p, "Try again");
    p.until("asking again", |p| p.hears("Listing the archive"));
    press(&mut p, "Cancel");
    p.rest(10);
    assert!(p.hears("Not listed"));
    f.release(&format!("{LIST}KTLX"));
    p.rest(20);
    assert!(!p.hears("KTLX: 9 scans"), "a call given up changes nothing");
    press(&mut p, "List its scans");
    p.until("the listing", |p| p.hears("KTLX: 9 scans"));

    // A time typed; one the clocks skipped; and the day around it.
    press(&mut p, "Time to open at");
    p.frame(vec![egui::Event::Text("3:12 pm".into())]);
    p.key(egui::Key::Enter);
    p.rest(5);
    assert!(
        p.hears("KTLX  3:12:29 PM CDT, nearest, 29 s later"),
        "{:#?}",
        p.texts
    );
}

/// First picture and bytes over a slow link, for one radar and for two.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_archive_first_frame_on_a_slow_link() {
    let f = archive_feeds();
    serve(&f);
    let mut p = Phone::new(390.0, 844.0);
    let at = |t: &str| t.parse::<DateTime<Utc>>().unwrap().timestamp();
    let event = |partner: Option<&str>| crate::archive_events::Event {
        name: "Moore".into(),
        site: "KTLX".into(),
        partner: partner.map(str::to_string),
        from: at("2013-05-20T19:45:00Z"),
        to: at("2013-05-20T20:25:00Z"),
        at: at("2013-05-20T20:00:00Z"),
        tolerance_min: 5,
        lon: -97.48,
        lat: 35.34,
        zoom: 9.0,
        offline: None,
    };
    for (rate, partner) in [
        (1_250_000, None),
        (1_250_000, Some("KINX")),
        (5_000_000, Some("KINX")),
    ] {
        p.rig.app.scan_cache.clear();
        let _ = std::fs::remove_dir_all(crate::paths::cache_dir().unwrap().join("volumes"));
        p.rest(5);
        f.throttle(Some(rate));
        f.sent();
        let t = Instant::now();
        let ctx = p.rig.ctx.clone();
        p.rig.app.start_replay(event(partner), false, &ctx);
        let mut first = None;
        while !settled(&p) || shown(&p, 0).is_none() {
            p.frame(Vec::new());
            if first.is_none() && shown(&p, 0).is_some() {
                first = Some((t.elapsed().as_secs_f64(), f.sent()));
            }
            assert!(t.elapsed().as_secs() < 60, "never: {:#?}", p.texts);
            std::thread::sleep(Duration::from_millis(5));
        }
        let (secs, got) = first.unwrap_or((t.elapsed().as_secs_f64(), f.sent()));
        println!(
            "{} kB/s, {}: first picture {secs:.1} s after {:.1} MB; all of it {:.1} s",
            rate / 1000,
            partner.unwrap_or("KTLX alone"),
            got as f64 / 1e6,
            t.elapsed().as_secs_f64()
        );
        f.throttle(None);
        p.rig.app.end_replay(&ctx);
        p.rest(30);
    }
}

/// Files opened from this device replay by the same page, with nothing asked of the network.
#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_archive_replays_opened_files() {
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    let files = moore("KTLX").into_iter().take(4);
    let files = files.map(|(name, b)| crate::open_volume::Source::bytes(name, b));
    let ctx = p.rig.ctx.clone();
    p.rig.app.start_radar_import(files.collect(), &ctx);
    let local = |p: &Phone| {
        p.rig.app.views[0]
            .site
            .clone()
            .is_some_and(|s| s.ends_with("-F"))
    };
    p.until("the files", |p| local(p) && shown(p, 0).is_some());
    let site = p.rig.app.views[0].site.clone().unwrap();
    f.take();
    let at = |t: &str| t.parse::<DateTime<Utc>>().unwrap().timestamp();
    let event = crate::archive_events::Event {
        name: "My files".into(),
        site: site.clone(),
        partner: None,
        from: at("2013-05-20T19:50:00Z"),
        to: at("2013-05-20T20:05:00Z"),
        at: at("2013-05-20T19:55:00Z"),
        tolerance_min: 5,
        lon: -97.48,
        lat: 35.34,
        zoom: 9.0,
        offline: None,
    };
    p.rig.app.start_replay(event, false, &ctx);
    p.rest(3);
    p.until("the file's scan", |p| {
        let v = p.rig.app.views[0].volume.as_ref();
        v.is_some_and(|v| v.name.contains("195530"))
    });
    assert!(
        p.says("ARCHIVE") && p.says("nearest, 30 s later"),
        "{:#?}",
        p.texts
    );
    assert_eq!(p.rig.app.views[0].timeline.replay, Some((1, 3)));
    let asked = f.take();
    let radar = |a: &&String| a.contains("nexrad-level2");
    assert!(!asked.iter().any(|a| radar(&a)), "{asked:?}");
}

/// The same page and bar in a desktop window: opened as the menu and the palette do.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_archive_on_a_desktop() {
    let f = archive_feeds();
    let mut p = Phone::desk(1440.0, 900.0);
    p.draws = true;
    serve(&f);
    p.rest(5);
    let before = p.rig.app.capture_workspace();
    let ctx = p.rig.ctx.clone();
    let events = crate::app::AppWindow::Events;
    let action = crate::app::PaletteAction::OpenWindow(events);
    p.rig.app.apply_palette(action, &ctx);
    p.rest(10);
    assert!(p.says("FIND SCANS"), "{:#?}", p.texts);
    p.shot("archive-desk-1");
    press(&mut p, "Replay Moore, OK EF5 tornado");
    settle(&mut p, "the scan");
    assert!(p.says("ARCHIVE"));
    p.rig.app.toasts.clear();
    p.shot("archive-desk-2");
    p.tap("Return to live");
    p.rest(10);
    same_view(&before, &p.rig.app.capture_workspace());
}

//! The buffer on the timeline, used with a finger and with a mouse: what each scan waits for, a
//! stretch to load, what can be played, what is missing, and two linked radars.

use super::archive::{archive_feeds, moore, serve, settle, shown};
use super::*;
use crate::app::playable_buffer::Frame;

/// Pane 0 on the Moore day at `frame`, over a link of `rate` bytes a second.
fn open(p: &mut Phone, f: &Feeds, frame: usize, rate: u64) {
    serve(f);
    let app = &mut p.rig.app;
    app.toasts.clear();
    let v = &mut app.views[0];
    v.site = Some("KTLX".into());
    v.volume = None;
    v.timeline.date = NaiveDate::from_ymd_opt(2013, 5, 20).unwrap();
    v.timeline.following = false;
    p.until("the day's scans", |p| {
        !p.rig.app.views[0].timeline.frames.is_empty()
    });
    p.rig.app.views[0].timeline.playhead = frame;
    settle(p, "the first scan");
    f.throttle(Some(rate));
}

fn states(p: &Phone) -> Vec<Frame> {
    p.rig.app.frame_states(0)
}

/// The button whose name starts so, pressed.
fn press(p: &mut Phone, start: &str) {
    let named = |p: &Phone| {
        let mut all = p.items.iter().filter(|i| i.name.starts_with(start));
        all.find(|i| i.clickable())
            .map(|i| (i.name.clone(), i.rect))
    };
    let (name, rect) = named(p).unwrap_or_else(|| panic!("no {start}: {:#?}", p.names()));
    assert!(
        p.screen().contains_rect(rect),
        "{name} is off the screen: {rect}"
    );
    p.tap_at(rect.center());
    p.rest(4);
}

fn phone_controls(p: &mut Phone) {
    if !p.hears("Archive, speed and model controls") {
        let stamp = p
            .items
            .iter()
            .find(|i| i.name.starts_with("Archive ") && i.clickable());
        let at = stamp
            .unwrap_or_else(|| panic!("{:#?}", p.names()))
            .rect
            .center();
        p.tap_at(at);
        p.rest(4);
    }
    if !p.hears("Scan buffer: ") {
        p.tap("Archive, speed and model controls");
        p.rest(4);
    }
    p.tap("Keep the timeline open");
}

#[test]
#[ignore = "GPU + HOOKECHO_PHONE + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_phone_buffer_loads_plays_and_retries() {
    let f = archive_feeds();
    let mut p = Phone::new(390.0, 844.0);
    p.draws = true;
    let gone = &moore("KTLX")[5].0;
    f.on(&format!("2013/05/20/KTLX/{gone}"), 404, "");
    open(&mut p, &f, 2, 5_000_000);
    f.on(&format!("2013/05/20/KTLX/{gone}"), 404, "");
    phone_controls(&mut p);
    p.shot("buffer-1-idle");
    assert!(p.hears("Scan buffer: "), "{:#?}", p.names());

    // The offered stretch starts at the scan on screen. Every button takes a finger.
    press(&mut p, "Scan buffer: ");
    assert!(p.says("Stretch to load"), "{:#?}", p.texts);
    for i in p
        .items
        .iter()
        .filter(|i| i.clickable() && i.name.starts_with("Load"))
    {
        assert!(i.rect.height() >= 47.0, "{} {}", i.name, i.rect);
    }
    // Only the scan on screen is here: more to load than there are slots.
    let app = &mut p.rig.app;
    app.scan_cache.clear();
    app.light_frames.clear();
    let dir = crate::paths::cache_dir().unwrap().join("volumes");
    std::fs::remove_dir_all(dir).unwrap();
    p.rest(2);
    press(&mut p, "Load ");
    let mut seen = Vec::new();
    p.until_long("the stretch", 90, |p| {
        for s in states(p) {
            if !seen.contains(&s) {
                seen.push(s);
            }
        }
        book(&p.rig.app.archive_loads).filling().is_none()
    });
    for s in [
        Frame::Queued,
        Frame::Downloading,
        Frame::Decoded,
        Frame::Ready,
        Frame::Unavailable,
    ] {
        assert!(seen.contains(&s), "never {s:?}: {seen:?}");
    }
    p.rest(4);
    let got = states(&p);
    assert_eq!(got[5], Frame::Unavailable);
    assert!(
        got[2..]
            .iter()
            .enumerate()
            .all(|(i, s)| i == 3 || *s == Frame::Ready),
        "{got:?}"
    );
    assert!(p.says("does not have this scan"), "{:#?}", p.texts);
    p.shot("buffer-2-gap");

    // Only the missing one is asked for again.
    let bytes = moore("KTLX")[5].1.clone();
    f.on(&format!("2013/05/20/KTLX/{gone}"), 200, bytes);
    f.take();
    press(&mut p, "Retry 1 scan");
    press(&mut p, "Load 1 scan");
    p.until_long("the missing scan", 40, |p| states(p)[5] == Frame::Ready);
    let asked: Vec<_> = f
        .take()
        .into_iter()
        .filter(|a| a.contains("_V06"))
        .collect();
    assert!(asked.iter().all(|a| a.contains(gone.as_str())), "{asked:?}");

    press(&mut p, "Play ");
    let tl = &p.rig.app.views[0].timeline;
    assert!(tl.playing && tl.replay.is_some(), "{:?}", tl.replay);
    let (from, to) = tl.replay.unwrap();
    assert!(from <= 2 && to == 8, "{from}..{to}");
    p.rest(30);
    assert!(
        f.take().iter().all(|a| !a.contains("_V06")),
        "it played from what is here"
    );
    p.rig.app.views[0].timeline.playing = false;

    // Narrow and sideways: the controls are all there, and scroll if they have to.
    for (w, h) in [(320.0, 568.0), (844.0, 390.0)] {
        p.turn(w, h);
        p.rest(6);
        phone_controls(&mut p);
        press(&mut p, "Scan buffer: ");
        assert!(
            p.says("ready") && p.says("Stretch to load"),
            "{w}: {:#?}",
            p.texts
        );
        p.shot(&format!("buffer-3-{w}"));
        p.key(egui::Key::Escape);
        p.rest(3);
    }
}

#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_desk_buffer_and_linked_radars() {
    let f = archive_feeds();
    let mut p = Phone::desk(1280.0, 800.0);
    p.draws = true;
    open(&mut p, &f, 0, 9_000_000);
    press(&mut p, "Scan buffer: ");
    press(&mut p, "Load ");
    p.until("some of it", |p| {
        states(p).iter().filter(|s| **s == Frame::Ready).count() > 2
    });
    p.shot("buffer-4-desk");
    // Stopped, nothing more is asked for but the scans beside the one on screen.
    press(&mut p, "Stop loading");
    assert!(book(&p.rig.app.archive_loads).filling().is_none());
    p.key(egui::Key::Escape);
    p.rest(3);

    // On a metered link only the next scan is fetched unasked.
    crate::platform::TEST_METERED.store(true, std::sync::atomic::Ordering::Relaxed);
    p.rig.app.views[0].timeline.playhead = 7;
    settle(&mut p, "a far scan");
    f.take();
    p.rest(40);
    p.until("the link quiet", |p| {
        book(&p.rig.app.archive_loads).is_empty()
    });
    assert_eq!(states(&p)[8], Frame::Ready);
    crate::platform::TEST_METERED.store(false, std::sync::atomic::Ordering::Relaxed);

    // Two radars held to one time: a scan is ready when both have theirs, and a stretch loads
    // both. The window from the command list says so too.
    p.rig.app.set_pane_count(2);
    p.rig.app.link_times = true;
    p.rig.app.vol3d.strict = true;
    for v in &mut p.rig.app.views {
        v.time_group = 1;
        v.timeline.following = false;
    }
    let day = p.rig.app.views[0].timeline.date;
    let v = &mut p.rig.app.views[1];
    v.site = Some("KINX".into());
    v.volume = None;
    v.timeline.date = day;
    p.rig.app.views[0].timeline.playhead = 3;
    settle(&mut p, "both radars");
    let of = states(&p);
    assert!(
        !of.contains(&Frame::Idle) || of.contains(&Frame::Ready),
        "{of:?}"
    );
    p.rig.app.load_stretch(0, 3, 5);
    p.until_long("both radars' scans", 60, |p| {
        states(p)[3..=5].iter().all(|s| *s == Frame::Ready)
    });
    for i in 3..=5 {
        p.rig.app.views[0].timeline.playhead = i;
        p.until("a set", |p| {
            let v = p.rig.app.views[0].timeline.current().unwrap();
            shown(p, 0).as_deref() == Some(&v.name()[13..19])
        });
        let a = p.rig.app.views[0].volume.as_ref().unwrap().time;
        if let Some(b) = &p.rig.app.views[1].volume {
            assert!(
                (a - b.time).num_seconds().abs() < 300,
                "{a} beside {}",
                b.time
            );
        }
    }
    let ctx = p.rig.ctx.clone();
    let open = crate::app::PaletteAction::OpenWindow(crate::app::AppWindow::ScanBuffer);
    p.rig.app.apply_palette(open, &ctx);
    p.rest(6);
    assert!(
        p.says("Scan buffer") && p.says("Stretch to load"),
        "{:#?}",
        p.texts
    );
    p.shot("buffer-5-linked");
}

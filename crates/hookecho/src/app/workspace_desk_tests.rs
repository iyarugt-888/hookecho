//! First run, the starter workspaces and the chrome on a desktop window, wide, narrow and dense.

use super::archive::*;
use super::storms::moore_event;
use super::*;

fn saved(p: &Phone) -> String {
    serde_json::to_string(&p.rig.app.settings.workspaces).unwrap()
}

fn rect(p: &Phone, name: &str) -> egui::Rect {
    let found = p.find(name);
    found
        .unwrap_or_else(|| panic!("no {name:?} among {:#?}", p.names()))
        .rect
}

#[test]
#[ignore = "GPU: run in its own process"]
fn gpu_desk_first_run_by_keyboard_and_starters_leave_saved_views_alone() {
    let _f = archive_feeds();
    let mut p = Phone::desk(1280.0, 800.0);
    p.draws = true;
    // One of the user's own has a starter's name.
    let mut mine = crate::workspace::starters().remove(3);
    mine.name = "Explore".into();
    p.rig.app.settings.workspaces[0] = mine;
    p.rest(2); // the library gives it an id
    let before = saved(&p);

    // A clean start, with the keyboard alone: a city, Enter for the best match, Enter to go.
    p.rig.app.settings.setup_done = false;
    p.rig.app.firstrun.start();
    p.rest(20);
    assert!(p.says("Opens to KTLX"), "{:#?}", p.texts);
    let row = rect(&p, "KTLX  \u{2014}");
    let list = rect(&p, "Use my location").bottom()..rect(&p, "Start with").top();
    p.shot("desk-first-run");
    assert!(
        list.contains(&row.top()) && list.contains(&row.bottom()),
        "{row} is outside {list:?}"
    );
    p.frame(vec![egui::Event::Text("tulsa".into())]);
    p.key(egui::Key::Enter);
    assert!(p.says("Opens to KINX"), "{:#?}", p.texts);
    assert_eq!(
        p.rig.app.settings.default_site, "KTLX",
        "not until it is done"
    );
    p.key(egui::Key::Enter);
    assert!(!p.rig.app.firstrun.open);
    assert_eq!(p.rig.app.settings.default_site, "KINX");
    assert_eq!(p.rig.app.views.len(), 1);

    // Again later: the panes stay unless asked, and closing it changes nothing.
    p.rig.app.set_pane_count(3);
    p.rig.app.firstrun.start();
    p.rest(5);
    assert!(p.says("Keep mine"));
    p.frame(vec![egui::Event::Text("birm".into())]);
    p.rest(2);
    p.tap("KBMX");
    assert!(p.says("Opens to KBMX"));
    // The smallest window the app opens still has the whole card.
    p.turn(800.0, 500.0);
    p.shot("desk-first-run-800x500");
    let hint = p
        .items
        .iter()
        .find(|i| i.name.starts_with("Ctrl+K searches"));
    assert!(p
        .screen()
        .contains_rect(hint.expect("the card's last line").rect));
    p.turn(1280.0, 800.0);
    p.rig.app.firstrun.open = false;
    p.rest(3);
    assert_eq!(p.rig.app.settings.default_site, "KINX");
    p.rig.app.firstrun.start();
    p.rest(5);
    p.tap("Show me the radar");
    assert_eq!(p.rig.app.views.len(), 3);

    for (choice, panes) in [("Chase", 2), ("Analyze", 4), ("Explore", 1)] {
        p.rig.app.firstrun.start();
        p.rest(5);
        p.tap(choice);
        p.tap("Show me the radar");
        assert_eq!(p.rig.app.views.len(), panes, "{choice}");
        assert!(p
            .rig
            .app
            .views
            .iter()
            .all(|v| v.site.as_deref() == Some("KINX")));
    }
    assert_eq!(saved(&p), before, "the saved workspaces are the user's");
}

#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_desk_bars_stay_clear_of_each_other_at_every_size() {
    use crate::settings::Layout;
    let f = archive_feeds();
    let mut p = Phone::desk(1440.0, 900.0);
    p.draws = true;
    serve(&f);
    let ctx = p.rig.ctx.clone();
    p.rig.app.start_replay(moore_event(None), false, &ctx);
    settle(&mut p, "the scan");
    p.rig.app.toasts.clear();
    for layout in Layout::ALL {
        p.rig.app.settings.layout = layout;
        let sizes = [
            (1440.0, 900.0, 1.0),
            (800.0, 500.0, 1.0),
            (760.0, 640.0, 1.0),
            (960.0, 600.0, 2.0),
        ];
        for (w, h, scale) in sizes {
            p.scale = scale;
            p.turn(w, h);
            p.shot(&format!("desk-{layout:?}-{w}x{h}@{scale}"));
            let at = format!("{layout:?} {w}x{h}");
            // What is shown, and that it is not live.
            assert!(p.says("ARCHIVE  May 20, 2013"), "{at}: {:#?}", p.texts);
            assert!(p.says("KTLX"), "{at}");
            let banner = rect(&p, "Return to live").union(rect(&p, "ARCHIVE"));
            let clear = |name: &str| {
                let r = rect(&p, name);
                assert!(!r.intersects(banner), "{at}: {name} {r} on {banner}");
            };
            clear("Minimize");
            clear("Close");
            match layout {
                Layout::Minimal => clear("Show or hide the panel"),
                Layout::CommandRibbon => {
                    let buttons = rect(&p, "Minimize").left();
                    for name in ["KDP", "Follow low", "Gate inspector"] {
                        if let Some(i) = p.find(name) {
                            assert!(i.rect.left() < buttons, "{at}: {name}");
                        }
                    }
                }
                Layout::Dock | Layout::Wsv3 => {
                    let speed = p.items.iter().find(|i| i.name.ends_with(" fps"));
                    let speed = speed.map(|i| i.rect).unwrap_or(egui::Rect::NOTHING);
                    let day = rect(&p, "Archive: pick a day");
                    assert!(!speed.intersects(day), "{at}: {speed} on {day}");
                    assert!(p.says("May 20, 3:00 PM CDT"), "{at}: {:#?}", p.texts);
                }
            }
        }
    }
}

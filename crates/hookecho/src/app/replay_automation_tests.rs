//! A replay drives nothing outside the app: rules, pushes, webhooks, the local API and plugins, all
//! against sinks on this machine.

use super::archive::*;
use super::storms::moore_event;
use super::*;
use crate::settings::{AlertRule, RuleTrigger};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// A webhook that keeps what it is sent.
fn sink() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    let got = Arc::new(Mutex::new(Vec::new()));
    let kept = got.clone();
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let _ = conn.set_read_timeout(Some(Duration::from_millis(300)));
            let mut all = Vec::new();
            let mut part = [0; 4096];
            while let Ok(n @ 1..) = conn.read(&mut part) {
                all.extend_from_slice(&part[..n]);
            }
            let _ = conn.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
            let text = String::from_utf8_lossy(&all).into_owned();
            kept.lock().unwrap().push(text);
        }
    });
    (url, got)
}

fn ask(port: u16, path: &str) -> serde_json::Value {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let head = format!("GET /api/v1/{path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    s.write_all(head.as_bytes()).unwrap();
    let mut all = String::new();
    s.read_to_string(&mut all).unwrap();
    serde_json::from_str(all.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR: run in its own process"]
fn gpu_a_replay_triggers_no_live_automation() {
    let f = archive_feeds();
    let mut p = Phone::desk(1280.0, 800.0);
    serve(&f);
    let (url, got) = sink();
    let port = {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        free.local_addr().unwrap().port()
    };
    let asked = std::env::temp_dir().join(format!("hookecho-asked-{}", std::process::id()));
    let _ = std::fs::remove_file(&asked);
    let s = &mut p.rig.app.settings;
    s.discord_webhook = url;
    s.local_api = true;
    s.local_api_port = port;
    for trigger in [
        RuleTrigger::Rotation,
        RuleTrigger::Tds,
        RuleTrigger::ZdrColumn,
    ] {
        s.alert_rules.push(AlertRule {
            enabled: true,
            urgent: true,
            threshold: None,
            snapshot: true,
            ..AlertRule::new(trigger)
        });
    }
    s.markers = vec![crate::settings::Marker {
        id: "home".into(),
        name: "Home".into(),
        lat: 35.33,
        lon: -97.49,
        icon: None,
        alert_radius_mi: 60.0,
        video_url: String::new(),
        home: true,
    }];
    s.plugins = vec![crate::settings::PluginConfig {
        name: "watch".into(),
        command: "sh".into(),
        args: vec![
            "-c".into(),
            format!(
                "echo \"$HOOKECHO_LIVE $HOOKECHO_TIME\" >> '{}'; \
                 printf 'Line: 2, 0\\n 35, -97\\n 36, -96\\nEnd:\\n'",
                asked.display()
            ),
        ],
        enabled: false,
        refresh_secs: 5,
    }];
    let ctx = p.rig.ctx.clone();
    p.rig.app.start_replay(moore_event(None), false, &ctx);
    settle(&mut p, "the first scan");
    p.rig.app.settings.plugins[0].enabled = true;

    let mut found = 0;
    for _ in 0..5 {
        p.rig.app.views[0].timeline.step(1);
        settle(&mut p, "the next scan");
        let seen = p.rig.app.local_api_detections();
        found += seen["rotation"].as_array().unwrap().len();
        for path in ["detections", "warnings", "frames"] {
            assert_eq!(ask(port, path)["live"], false, "{path}");
        }
        assert_eq!(ask(port, "state")["panes"][0]["live"], false);
    }
    assert!(found > 0, "the storm has rotation to find");
    p.until("the plugin", |_| asked.exists());
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(*got.lock().unwrap(), Vec::<String>::new());
    assert!(p.rig.app.rules_fired.is_empty() && p.rig.app.recent_hits.is_empty());
    assert!(p.rig.app.snapshot_push.is_none() && p.rig.app.rotation_alerted.is_empty());
    let told = std::fs::read_to_string(&asked).unwrap();
    assert!(
        told.lines().all(|l| l.starts_with("0 2013-05-20")),
        "{told}"
    );
    let _ = std::fs::remove_file(&asked);

    // The same scan, were it a minute old and not a replay: the rules and the sink do work.
    let mut scan = p.rig.app.views[0].volume.take().unwrap();
    scan.time = chrono::Utc::now() - chrono::Duration::minutes(1);
    p.rig.app.end_replay(&ctx);
    p.rig.app.views[0].volume = Some(scan);
    p.rest(3);
    p.until("a delivery", |_| !got.lock().unwrap().is_empty());
    assert!(!p.rig.app.rules_fired.is_empty());
}

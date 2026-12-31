//! Optional GPS position source, streaming each fix and when it was measured to the app over a channel
//! for chase-mode follow-me. Two implementations behind one `spawn`: `gpsd` on localhost:2947 for
//! desktop, and the browser's Geolocation API on the web. Best-effort on both — no daemon, or a
//! refused permission, means `spawn` returns `None` (or the channel simply stays quiet) and chase
//! mode stays manual.
//!
//! (Android is neither: it polls the system LocationManager over JNI in `platform.rs`, and feeds
//! the same channel shape.)
//!
//! A position is only as good as its age: a car goes two kilometres a minute. [`Health`] keeps the
//! time of the last fix, and past [`OLD_S`] nothing is worked out from it.

#[cfg(not(target_arch = "wasm32"))]
use std::io::{BufRead, BufReader, Write};
use std::sync::mpsc::{self, Receiver, Sender};

/// A position, and when it was measured (Unix seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fix {
    pub lon: f64,
    pub lat: f64,
    pub at: i64,
}

/// What a position source says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Report {
    Fix(Fix),
    /// The person, or the system, does not allow it.
    Denied,
    /// The source is gone. It says nothing more.
    Lost,
}

pub type Reports = Receiver<Report>;

/// A fix older than this is where you were, not where you are.
pub const OLD_S: i64 = 120;

/// The last fix, and why there may be no newer one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Health {
    pub last: Option<Fix>,
    pub denied: bool,
    pub lost: bool,
}

impl Health {
    /// Take a report; the fix when it is a newer one. A source may hand over what it knew long ago,
    /// and one that runs ahead of this clock is not from the future.
    pub fn take(&mut self, r: Report, now: i64) -> Option<Fix> {
        match r {
            Report::Denied => self.denied = true,
            Report::Lost => self.lost = true,
            Report::Fix(f) => {
                let f = Fix {
                    at: f.at.min(now),
                    ..f
                };
                let sound = f.lon.abs() <= 180.0 && f.lat.abs() <= 90.0;
                // One from after now was taken before the clock was set back.
                if !sound || self.last.is_some_and(|l| l.at <= now && f.at < l.at) {
                    return None;
                }
                *self = Self {
                    last: Some(f),
                    ..Self::default()
                };
                return Some(f);
            }
        }
        None
    }

    /// How old the fix at `pos` is, seconds. `None` for a position that did not come from here: one
    /// set by hand is the person's own word and has no age.
    pub fn age_s(&self, pos: (f64, f64), now: i64) -> Option<i64> {
        let f = self.last.filter(|f| (f.lon, f.lat) == pos)?;
        Some((now - f.at).max(0))
    }

    /// Whether `pos` can stand for where you are now: not once its fix is older than [`OLD_S`].
    pub fn stands_for_now(&self, pos: (f64, f64), now: i64) -> bool {
        self.age_s(pos, now).is_none_or(|s| s <= OLD_S)
    }

    /// Why nothing newer comes, for beside the age.
    pub fn why(&self) -> Option<&'static str> {
        match (self.denied, self.lost) {
            (true, _) => Some("location is not allowed"),
            (_, true) => Some("the GPS connection was lost"),
            _ => None,
        }
    }
}

/// "45 s", "4 min", "3 h".
pub fn age_words(s: i64) -> String {
    match s {
        ..=90 => format!("{} s", s.max(0)),
        91..=5400 => format!("{} min", (s + 30) / 60),
        _ => format!("{} h", (s + 1800) / 3600),
    }
}

/// Parse a gpsd JSON line, returning the fix of a TPV report with a 2D+ one.
#[cfg(not(target_arch = "wasm32"))]
fn parse_tpv(line: &str) -> Option<Fix> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v.get("class")?.as_str()? != "TPV" {
        return None;
    }
    // mode 2 = 2D fix, 3 = 3D fix; 0/1 have no usable position.
    if v.get("mode").and_then(|m| m.as_i64()).unwrap_or(0) < 2 {
        return None;
    }
    let lat = v.get("lat")?.as_f64()?;
    let lon = v.get("lon")?.as_f64()?;
    // The receiver's own time; a daemon that gives none is taken to speak of now.
    let at = v
        .get("time")
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t.as_str()?).ok())
        .map_or_else(crate::share::now, |t| t.timestamp());
    Some(Fix { lon, lat, at })
}

/// Send every fix `reader` has until it ends, and say so then.
#[cfg(not(target_arch = "wasm32"))]
fn relay(reader: impl BufRead, tx: &Sender<Report>) {
    for line in reader.lines() {
        let Ok(line) = line else { break };
        if let Some(fix) = parse_tpv(&line) {
            if tx.send(Report::Fix(fix)).is_err() {
                return; // app dropped the receiver
            }
        }
    }
    let _ = tx.send(Report::Lost);
}

/// Connect to `gpsd` and stream position fixes. Returns `None` if the daemon isn't reachable.
/// The reader thread runs for the process lifetime.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn() -> Option<Reports> {
    let stream = std::net::TcpStream::connect(("127.0.0.1", 2947)).ok()?;
    stream.set_read_timeout(None).ok()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stream = stream;
        // Enable JSON streaming.
        if stream
            .write_all(b"?WATCH={\"enable\":true,\"json\":true}\n")
            .is_err()
        {
            let _ = tx.send(Report::Lost);
            return;
        }
        relay(BufReader::new(stream), &tx);
    });
    Some(rx)
}

/// Watch the browser's own position. There is no daemon to be missing here — the thing that can
/// go wrong is the user saying no, which arrives as an error on the callback rather than as a
/// failure to start. So this returns a live receiver either way, and the refusal comes over it.
///
/// Calling `watchPosition` is what raises the permission prompt, and it is only ever called from a
/// button the user pressed — the app never asks for a location out of nowhere.
///
/// ponytail: no `clearWatch`. The watch ends with the page, and a browser tab that has the
/// permission is not spending anything meaningful to keep an idle GPS callback registered.
#[cfg(target_arch = "wasm32")]
pub fn spawn() -> Option<Reports> {
    use wasm_bindgen::prelude::*;
    use wasm_bindgen::JsCast;

    let geo = web_sys::window()?.navigator().geolocation().ok()?;
    let (tx, rx) = mpsc::channel();

    let refused = tx.clone();
    let on_fix = Closure::wrap(Box::new(move |pos: JsValue| {
        // `unchecked_into`, not `dyn_into`: web-sys still calls this interface `Position`, while
        // every current browser exposes it as `GeolocationPosition`, so an `instanceof Position`
        // check fails against a perfectly good fix. The getters underneath are plain property
        // reads and do not care what the constructor is called.
        let pos: web_sys::Position = pos.unchecked_into();
        let c = pos.coords();
        // Dropped receiver means the user disconnected GPS; nothing to do but stop sending.
        let _ = tx.send(Report::Fix(Fix {
            lon: c.longitude(),
            lat: c.latitude(),
            at: (pos.timestamp() / 1000.0) as i64,
        }));
    }) as Box<dyn FnMut(JsValue)>);

    let on_err = Closure::wrap(Box::new(move |e: JsValue| {
        // Same renaming story as the fix callback (`GeolocationPositionError` now).
        let msg: web_sys::PositionError = e.unchecked_into();
        log::warn!("geolocation: {}", msg.message());
        // The other codes, no position yet and a timeout, may pass: the watch goes on.
        if msg.code() == web_sys::PositionError::PERMISSION_DENIED {
            let _ = refused.send(Report::Denied);
            let _ = refused.send(Report::Lost);
        }
    }) as Box<dyn FnMut(JsValue)>);

    // High accuracy: this is chase follow-me, where the difference between a cell-tower fix and a
    // GPS fix is the difference between the right side of a storm and the wrong one.
    let opts = web_sys::PositionOptions::new();
    opts.set_enable_high_accuracy(true);
    let started = geo.watch_position_with_error_callback_and_options(
        on_fix.as_ref().unchecked_ref(),
        Some(on_err.as_ref().unchecked_ref()),
        &opts,
    );
    if let Err(e) = started {
        log::warn!("geolocation unavailable: {e:?}");
        return None;
    }
    // The callbacks outlive this function by design — they fire for as long as the watch runs.
    on_fix.forget();
    on_err.forget();
    Some(rx)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn parses_tpv_fix() {
        let line = r#"{"class":"TPV","mode":3,"lat":35.47,"lon":-97.5,"alt":300.0}"#;
        let f = parse_tpv(line).unwrap();
        assert_eq!((f.lon, f.lat), (-97.5, 35.47));
        assert!((crate::share::now() - f.at).abs() < 5, "no time given is now");
        let timed = r#"{"class":"TPV","mode":2,"time":"2013-05-20T20:16:00.000Z","lat":35.0,"lon":-97.0}"#;
        assert_eq!(parse_tpv(timed).unwrap().at, 1_369_080_960);
    }

    /// A drive along a saved strip with no signal: fixes, then a tunnel where the receiver answers
    /// without one, then out again, then the daemon gone.
    #[test]
    fn a_drive_with_no_signal_a_tunnel_and_a_lost_receiver() {
        use crate::map_pack::{Drawn, MapPack, Route, Shown};
        let ends = [[-97.5, 35.3], [-96.9, 35.6]];
        let route = Route {
            points: ends.into(),
            half: 10.0,
            depth: 11,
        };
        // Cut off part way: the first half of its pieces came.
        let mut pack = MapPack::along(route, Shown::default());
        let all = pack.missing();
        for id in &all[..all.len() / 2] {
            let sha = "ab".repeat(32);
            pack.tiles.insert(*id, crate::map_pack::Tile { bytes: 9, sha });
        }
        let pack = MapPack::read(&serde_json::to_vec(&pack).unwrap()).unwrap();
        assert_eq!(pack.missing().len(), all.len() - all.len() / 2, "the rest is still to come");

        let t0 = 1_369_080_960;
        let clock = |t: i64| chrono::DateTime::from_timestamp(t, 0).unwrap().to_rfc3339();
        let at = |i: i64| [0, 1].map(|k| ends[0][k] + (ends[1][k] - ends[0][k]) * i as f64 / 20.0);
        let tpv = |i: i64| {
            let ([lon, lat], time) = (at(i), clock(t0 + 60 * i));
            let mode = if (8..14).contains(&i) { 1 } else { 3 };
            format!(r#"{{"class":"TPV","mode":{mode},"time":"{time}","lat":{lat},"lon":{lon}}}"#)
        };
        let (tx, rx) = mpsc::channel();
        let mut h = Health::default();
        let mut pos = (0.0, 0.0);
        let drawn = Drawn::of("x", &pack);
        for i in 0..=20 {
            let now = t0 + 60 * i;
            relay(std::io::Cursor::new(tpv(i)), &tx);
            let mut got = 0;
            for r in rx.try_iter() {
                if let Some(f) = h.take(r, now) {
                    pos = (f.lon, f.lat);
                    got += 1;
                }
            }
            assert_eq!(got, i64::from(!(8..14).contains(&i)), "{i}");
            assert!(drawn.holds(pos.0, pos.1), "on the saved strip at {i}");
            let age = h.age_s(pos, now).unwrap();
            assert_eq!(age, if (8..14).contains(&i) { 60 * (i - 7) } else { 0 });
            assert_eq!(age > OLD_S, (10..14).contains(&i), "{i}");
        }
        // Each of those streams ended, so the last thing known is that.
        assert_eq!(h.why(), Some("the GPS connection was lost"));
        assert_eq!(h.age_s(pos, t0 + 3600), Some(2400));
        assert_eq!(h.age_s((1.0, 1.0), t0 + 3600), None, "set by hand");
    }

    #[test]
    fn a_refusal_is_said_and_an_older_or_impossible_fix_is_not_taken() {
        let mut h = Health::default();
        let fix = |lon, at| Report::Fix(Fix { lon, lat: 35.0, at });
        assert!(h.take(Report::Denied, 100).is_none());
        assert_eq!(h.why(), Some("location is not allowed"));
        assert_eq!(h.take(fix(-97.0, 500), 100).unwrap().at, 100, "not from the future");
        assert_eq!(h.why(), None, "allowed after all");
        assert!(h.take(fix(-96.0, 40), 200).is_none(), "an older one from another provider");
        assert!(h.take(fix(f64::NAN, 150), 200).is_none());
        assert!(h.take(fix(-971.0, 150), 200).is_none());
        assert_eq!(h.age_s((-97.0, 35.0), 200), Some(100));
        assert_eq!([30, 100, 5000, 7200].map(age_words), ["30 s", "2 min", "83 min", "2 h"]);
    }

    #[test]
    fn rejects_no_fix_and_other_classes() {
        assert!(parse_tpv(r#"{"class":"TPV","mode":1,"lat":35.0,"lon":-97.0}"#).is_none());
        assert!(parse_tpv(r#"{"class":"SKY","satellites":[]}"#).is_none());
        assert!(parse_tpv("not json").is_none());
    }

    #[test]
    fn a_position_stands_for_now_for_two_minutes_and_a_clock_set_back_does_not_hold_it() {
        let fix = |lon: f64, at: i64| Report::Fix(Fix { lon, lat: 35.0, at });
        let mut h = Health::default();
        assert!(h.take(fix(-97.0, 10_000), 10_000).is_some());
        let here = (-97.0, 35.0);
        assert!(h.stands_for_now(here, 10_000 + OLD_S));
        assert!(!h.stands_for_now(here, 10_001 + OLD_S));
        // One set by hand has no age.
        assert!(h.stands_for_now((-90.0, 40.0), 99_999));
        // An older one is refused, but not for being from before the clock was set back an hour.
        assert!(h.take(fix(-96.0, 9_000), 10_000).is_none());
        assert!(h.take(fix(-96.0, 6_400), 6_400).is_some());
    }
}

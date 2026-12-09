//! A tornado's story in the history explorer, as a list of what changed and when: when it was
//! first followed and first given a verdict, each step up or down in tier, debris appearing and
//! going, the column reaching down to the lowest tilt or lifting off it, its peaks, the scans it
//! was missed in, and when it was last seen.

use crate::tornado_history::{Point, Track};
use chrono::{DateTime, Utc};
use wxdata::tornado_id::Tier;

/// A gap between scans longer than this many times the track's usual interval, and at least
/// [`GAP_MIN_S`], is one where it was not found.
const GAP_FACTOR: f64 = 1.8;
const GAP_MIN_S: i64 = 6 * 60;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    FirstSeen,
    FirstVerdict(Tier),
    /// A verdict again after scans without one.
    VerdictAgain(Tier),
    TierUp(Tier, Tier),
    TierDown(Tier, Tier),
    /// The rotation is still followed but makes no verdict.
    VerdictLost(Tier),
    DebrisOn,
    DebrisOff,
    Rooted,
    Aloft,
    PeakScore(f32),
    PeakVrot(f32),
    /// Not found for this many minutes before this scan.
    Gap(i64),
    LastSeen,
}

/// One thing that happened, at the scan it was seen in.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub time: DateTime<Utc>,
    pub lon: f64,
    pub lat: f64,
    pub kind: Kind,
}

impl Kind {
    /// The tier it speaks of, for colouring it.
    pub fn tier(self) -> Option<Tier> {
        match self {
            Kind::FirstVerdict(t) | Kind::VerdictAgain(t) | Kind::TierUp(_, t) => Some(t),
            Kind::TierDown(_, t) => Some(t),
            Kind::DebrisOn => Some(Tier::Debris),
            _ => None,
        }
    }

    /// Whether it is a strengthening, a weakening, or neither.
    pub fn direction(self) -> i8 {
        match self {
            Kind::FirstVerdict(_)
            | Kind::VerdictAgain(_)
            | Kind::TierUp(..)
            | Kind::DebrisOn
            | Kind::Rooted => 1,
            Kind::TierDown(..) | Kind::VerdictLost(_) | Kind::DebrisOff | Kind::Aloft => -1,
            _ => 0,
        }
    }

    /// In words; speeds through `speed`.
    pub fn text(self, speed: impl Fn(f32) -> String) -> String {
        match self {
            Kind::FirstSeen => "First followed".into(),
            Kind::FirstVerdict(t) => format!("First verdict: {}", short(t)),
            Kind::VerdictAgain(t) => format!("Verdict again: {}", short(t)),
            Kind::TierUp(a, b) => format!("Up from {} to {}", short(a), short(b)),
            Kind::TierDown(a, b) => format!("Down from {} to {}", short(a), short(b)),
            Kind::VerdictLost(t) => format!(
                "No verdict (was {}); the rotation is still followed",
                short(t)
            ),
            Kind::DebrisOn => "Debris signature appears".into(),
            Kind::DebrisOff => "Debris signature gone".into(),
            Kind::Rooted => "Rotation reaches the lowest tilt".into(),
            Kind::Aloft => "Rotation lifts off the lowest tilt".into(),
            Kind::PeakScore(s) => format!("Peak score, {s:.2}"),
            Kind::PeakVrot(v) => format!("Strongest rotation, Vrot {}", speed(v)),
            Kind::Gap(m) => format!("Found again after {m} min unseen"),
            Kind::LastSeen => "Last followed".into(),
        }
    }
}

fn short(t: Tier) -> &'static str {
    match t {
        Tier::Possible => "Possible",
        Tier::Likely => "Likely",
        Tier::Debris => "Debris",
        Tier::Confirmed => "Confirmed",
    }
}

fn at(p: &Point, kind: Kind) -> Event {
    Event {
        time: p.time,
        lon: p.lon,
        lat: p.lat,
        kind,
    }
}

/// The track's events, in time order.
pub fn events(track: &Track) -> Vec<Event> {
    let pts = &track.points;
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else {
        return Vec::new();
    };
    let mut out = vec![at(first, Kind::FirstSeen)];
    if let Some(t) = first.tier {
        out.push(at(first, Kind::FirstVerdict(t)));
    }
    if first.debris > 0 {
        out.push(at(first, Kind::DebrisOn));
    }
    // The usual interval between its scans.
    let mut steps: Vec<i64> = pts
        .windows(2)
        .map(|w| (w[1].time - w[0].time).num_seconds())
        .collect();
    steps.sort_unstable();
    let usual = steps.get(steps.len() / 2).copied().unwrap_or(0);
    let mut had_verdict = first.tier.is_some();
    // The column's state as last reported.
    let mut rooted = first.rooted;
    for (i, w) in pts.windows(2).enumerate() {
        let (a, b) = (&w[0], &w[1]);
        // A column reaching down or lifting for one scan only is the tilts' noise, not a change.
        let lasts = pts.get(i + 2).is_none_or(|c| c.rooted == b.rooted);
        let dt = (b.time - a.time).num_seconds();
        if dt >= GAP_MIN_S && dt as f64 > GAP_FACTOR * usual as f64 {
            out.push(at(b, Kind::Gap(dt / 60)));
        }
        match (a.tier, b.tier) {
            (None, Some(t)) if had_verdict => out.push(at(b, Kind::VerdictAgain(t))),
            (None, Some(t)) => out.push(at(b, Kind::FirstVerdict(t))),
            (Some(x), Some(y)) if y > x => out.push(at(b, Kind::TierUp(x, y))),
            (Some(x), Some(y)) if y < x => out.push(at(b, Kind::TierDown(x, y))),
            (Some(x), None) => out.push(at(b, Kind::VerdictLost(x))),
            _ => {}
        }
        if b.tier.is_some() {
            had_verdict = true;
        }
        match (a.debris > 0, b.debris > 0) {
            (false, true) => out.push(at(b, Kind::DebrisOn)),
            (true, false) => out.push(at(b, Kind::DebrisOff)),
            _ => {}
        }
        if b.rooted != rooted && lasts {
            out.push(at(b, if b.rooted { Kind::Rooted } else { Kind::Aloft }));
            rooted = b.rooted;
        }
    }
    // The first scan to reach each peak (`max_by` keeps the last of equals; reversed, the first).
    if pts.len() > 2 {
        if let Some(p) = pts.iter().rev().max_by(|a, b| a.score.total_cmp(&b.score)) {
            out.push(at(p, Kind::PeakScore(p.score)));
        }
        if let Some(p) = pts
            .iter()
            .rev()
            .filter(|p| p.vrot_ms.is_some())
            .max_by(|a, b| {
                a.vrot_ms
                    .unwrap_or(0.0)
                    .total_cmp(&b.vrot_ms.unwrap_or(0.0))
            })
        {
            out.push(at(p, Kind::PeakVrot(p.vrot_ms.unwrap_or(0.0))));
        }
    }
    if pts.len() > 1 {
        out.push(at(last, Kind::LastSeen));
    }
    // Stable: what happened in one scan stays in the order above.
    out.sort_by_key(|e| e.time);
    out
}

/// The events as plain text, one line each, for pasting into a report.
pub fn text(
    track: &Track,
    events: &[Event],
    clock: impl Fn(DateTime<Utc>) -> String,
    speed: impl Fn(f32) -> String + Copy,
) -> String {
    let mut out = format!("Tornado #{}\n", track.id);
    for e in events {
        out.push_str(&format!(
            "{}  {}  ({:.3}, {:.3})\n",
            clock(e.time),
            e.kind.text(speed),
            e.lat,
            e.lon
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxdata::rotation::Sense;

    fn p(min: i64, tier: Option<Tier>, score: f32, debris: usize, rooted: bool) -> Point {
        Point {
            time: DateTime::from_timestamp(1_369_000_000 + min * 60, 0).unwrap(),
            volume: format!("V{min}"),
            lon: -97.5 + min as f64 * 0.01,
            lat: 35.3,
            tier,
            score,
            max_shear: 0.01,
            low_shear: None,
            vrot_ms: tier.map(|_| 20.0 + score * 10.0),
            depth_km: 2.0,
            tilts: 3,
            rooted,
            debris,
            min_cc: (debris > 0).then_some(0.6),
            mean_cc: None,
            motion_ms: None,
            width: None,
        }
    }

    #[test]
    fn the_story_of_a_tornado() {
        let track = Track {
            id: 7,
            sense: Sense::Cyclonic,
            points: vec![
                p(0, None, 0.2, 0, false),
                p(4, Some(Tier::Possible), 0.4, 0, true),
                p(8, Some(Tier::Likely), 0.6, 0, true),
                // Lifted for one scan only: not an event.
                p(10, Some(Tier::Likely), 0.6, 0, false),
                p(12, Some(Tier::Debris), 0.9, 1, true),
                // Missed for a while.
                p(24, Some(Tier::Likely), 0.7, 0, true),
                p(28, None, 0.3, 0, false),
            ],
        };
        let ev = events(&track);
        let kinds: Vec<Kind> = ev.iter().map(|e| e.kind).collect();
        use Kind::*;
        assert_eq!(
            kinds,
            vec![
                FirstSeen,
                FirstVerdict(Tier::Possible),
                Rooted,
                TierUp(Tier::Possible, Tier::Likely),
                TierUp(Tier::Likely, Tier::Debris),
                DebrisOn,
                PeakScore(0.9),
                PeakVrot(29.0),
                Gap(12),
                TierDown(Tier::Debris, Tier::Likely),
                DebrisOff,
                VerdictLost(Tier::Likely),
                Aloft,
                LastSeen,
            ]
        );
        assert!(ev.windows(2).all(|w| w[0].time <= w[1].time));
        // A peak held over several scans is marked where it was first reached.
        let mut flat = track.clone();
        flat.points[4].score = 0.9;
        let peak = events(&flat)
            .into_iter()
            .find(|e| matches!(e.kind, PeakScore(_)))
            .unwrap();
        assert_eq!(peak.time, track.points[4].time);
        let t = text(
            &track,
            &ev,
            |t| t.format("%H:%M").to_string(),
            |v| format!("{v:.0}"),
        );
        assert!(t.contains("Up from Likely to Debris"), "{t}");
        assert_eq!(t.lines().count(), 15);
    }
}

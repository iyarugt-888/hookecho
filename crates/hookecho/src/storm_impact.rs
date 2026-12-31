//! Where a followed storm may go, seen from a place on the ground: how near it has been, how near
//! it would come if it kept its motion, and between which times.
//!
//! The storm is the outline of its core as measured ([`wxdata::footprint`]). Its motion is its own
//! over its last few scans, and is tried many ways: with the spread its centres' scatter gives, and
//! as it was over each shorter run of those scans. Where the track or the outline cannot carry an
//! estimate, [`basis`] says why and there is none.

use crate::geo::{destination_point, great_circle};
use crate::storm_scans::{Doubt, End, Kin, Link, Path, Row, Watch};
use std::sync::Arc;
use wxdata::footprint::{hull, lonlat, Footprint, Near};

/// How far ahead anything is said.
pub const HORIZON_MIN: f64 = 120.0;
/// Scans the motion is taken over.
const FIT: usize = 6;
/// Two centres are as much jitter as motion.
const LEAST: usize = 3;
/// Faster than storms go: the centres are not of one storm.
pub const MAX_KMH: f64 = 140.0;
/// Two scans further apart than this do not show it was the same storm.
const GAP_S: i64 = 13 * 60;
/// A live scan older than this says nothing about now.
pub const OLD_S: i64 = 15 * 60;
/// The centre of a cell moves about this much by itself from scan to scan.
const JITTER_KM: f64 = 1.0;
/// Turned by more than this, the scans before the turn are left out.
const TURN_DEG: f64 = 45.0;
/// A motion set by hand is taken to be right within this much.
pub const HAND_SPREAD: f64 = 0.2;
const HAND_LEAST_KMH: f64 = 8.0;
/// Another storm joining or leaving moves the centre; by more than this, the track starts anew.
const JUMP_KM: f64 = 4.0;

/// With this much of its edge on ground not measured, the core's size is not known.
pub const MOST_OPEN: f64 = 0.3;
/// Echo with a lower median correlation coefficient than this is mostly not weather.
pub const WEATHER_CC: f32 = 0.8;
/// Steps of the band of distances to come.
pub const STEPS: usize = 24;

/// A motion set by hand, on the scan it was set at.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ByHand {
    pub toward_deg: f64,
    pub kmh: f64,
    pub at: i64,
}

/// What an estimate rests on.
#[derive(Debug, Clone, PartialEq)]
pub struct Basis {
    /// The scan the storm is in, and where.
    pub at: i64,
    pub ll: [f64; 2],
    /// Its core, as measured then.
    pub outline: Arc<Footprint>,
    pub toward_deg: f64,
    pub kmh: f64,
    /// Two standard errors of the motion, any way.
    pub spread_kmh: f64,
    /// Its motion over each shorter run of those scans up to the last, km/h on the radar's map.
    pub ways: Vec<[f64; 2]>,
    /// Scans used, from the first of them on.
    pub scans: usize,
    pub from: i64,
    pub by_hand: bool,
}

/// Why there is no estimate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Withheld {
    /// A place, not a storm.
    Place,
    /// Not followed up to the scan shown.
    NotRead,
    Short {
        scans: usize,
    },
    /// Not found in the scan shown.
    Gap {
        last: i64,
    },
    Lost {
        last: i64,
    },
    Merged {
        last: i64,
    },
    /// Which storm it was is unsure, and too few scans since.
    Unsure {
        at: i64,
        why: Option<Doubt>,
    },
    /// The core the centres lead to is another storm's.
    Parted {
        last: i64,
        at: i64,
    },
    /// It turned by this much within the scans the motion is taken over.
    Turned {
        by_deg: f64,
    },
    /// Its outline in that scan has not been read.
    NoOutline {
        at: i64,
    },
    /// This share of its edge is on ground that was not measured.
    Open {
        share: f64,
    },
    /// Its correlation coefficient is not one of rain or hail.
    NotWeather {
        cc: f32,
    },
    /// Its centre jumped as another storm joined or left it, and too few scans since.
    Jumped {
        at: i64,
    },
    Fast {
        kmh: f64,
    },
    /// The spread is as large as the motion.
    Slow {
        kmh: f64,
    },
    Old {
        at: i64,
    },
}

fn unit(deg: f64) -> [f64; 2] {
    let r = deg.to_radians();
    [r.sin(), r.cos()]
}

/// `b` from `a` on a flat map, km east and north.
fn flat(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let (km, toward) = great_circle(a, b);
    unit(toward).map(|x| x * km)
}

fn length(v: [f64; 2]) -> f64 {
    v[0].hypot(v[1])
}

/// Between two bearings, 0 to 180.
pub fn turn(a: f64, b: f64) -> f64 {
    ((a - b + 540.0).rem_euclid(360.0) - 180.0).abs()
}

/// End to end over `rows`: km/h east and north, and how far the centres are off that line, one
/// standard deviation.
fn motion(rows: &[&Row]) -> ([f64; 2], f64) {
    let (a, b) = (rows[0], rows[rows.len() - 1]);
    let hours = (b.time - a.time) as f64 / 3600.0;
    let v = flat(a.ll, b.ll).map(|x| x / hours);
    let off = |r: &&Row| {
        let t = (r.time - a.time) as f64 / 3600.0;
        let p = flat(a.ll, r.ll);
        (p[0] - v[0] * t).powi(2) + (p[1] - v[1] * t).powi(2)
    };
    // The two ends are on the line by construction.
    let free = (2 * rows.len() - 4) as f64;
    (v, (rows.iter().map(off).sum::<f64>() / free).sqrt())
}

/// How long after its last scan a storm is looked for.
fn lost_after() -> i64 {
    wxdata::storm_history::AssociationParams::default().max_gap_s
}

/// What is known of `w`'s motion at the scan at `shown`, from it and those before. `now` is the
/// clock when the radar is live, `None` over a recorded one.
pub fn basis(
    w: &Watch,
    path: Option<&Path>,
    shown: i64,
    now: Option<i64>,
) -> Result<Basis, Withheld> {
    if w.fixed || w.pinned {
        return Err(Withheld::Place);
    }
    let known: Vec<&Row> = w.rows.iter().filter(|r| r.time <= shown + 60).collect();
    let last = known.iter().rfind(|r| r.link != Link::Missing);
    let last = *last.ok_or(Withheld::NotRead)?;
    if last.time < shown - 60 {
        let ended = path.map(|p| p.end);
        return Err(match ended {
            Some(End::Merged { last: l }) if l == last.time => Withheld::Merged { last: l },
            Some(End::Parted { last: l, at }) if l == last.time => Withheld::Parted { last: l, at },
            // While the scan shown is near enough for it to come back, it has only gone missing:
            // a replay knows no more than that scan did.
            Some(End::Lost { last: l }) if l == last.time && shown - l > lost_after() => {
                Withheld::Lost { last: l }
            }
            _ if known.last().is_some_and(|r| r.time > last.time) => {
                Withheld::Gap { last: last.time }
            }
            _ => Withheld::NotRead,
        });
    }
    if now.is_some_and(|n| n - last.time > OLD_S) {
        return Err(Withheld::Old { at: last.time });
    }

    // Back from the last scan to where the track stops being plainly one storm's.
    let mut used: Vec<&Row> = vec![last];
    let mut stopped = None;
    for r in known.iter().rev().skip_while(|r| r.time >= last.time) {
        let next = used[used.len() - 1];
        let swapped = w.seeds.iter().skip(1);
        if swapped.clone().any(|s| (s.time - next.time).abs() <= 150) {
            break; // the user's own choice
        }
        if next.link == Link::Unsure {
            stopped = Some(Withheld::Unsure {
                at: next.time,
                why: next.doubt,
            });
            break;
        }
        if r.link == Link::Missing || next.time - r.time > GAP_S {
            stopped = Some(Withheld::Gap { last: r.time });
            break;
        }
        let beside = path.map_or(&[][..], |p| &p.beside);
        let met = beside.iter().any(|b| {
            matches!(b.what, Kin::Joined | Kin::Split) && r.time < b.time && b.time <= next.time
        });
        if met {
            // Off from where it was heading, or from staying put when that is not known yet.
            let from = match used.len() {
                1 => [0.0; 2],
                _ => {
                    let first = used[0];
                    let hours = (first.time - next.time) as f64 / 3600.0;
                    let hop = (next.time - r.time) as f64 / 3600.0;
                    flat(next.ll, first.ll).map(|x| x / hours * hop)
                }
            };
            let went = flat(r.ll, next.ll);
            if length([went[0] - from[0], went[1] - from[1]]) > JUMP_KM {
                stopped = Some(Withheld::Jumped { at: next.time });
                break;
            }
        }
        used.push(r);
        if used.len() == FIT {
            break;
        }
    }
    used.reverse();
    let Some(outline) = last.outline.clone() else {
        return Err(Withheld::NoOutline { at: last.time });
    };
    if let Some(cc) = outline.cc.filter(|cc| *cc < WEATHER_CC) {
        return Err(Withheld::NotWeather { cc });
    }
    if outline.open_share >= MOST_OPEN {
        let share = outline.open_share;
        return Err(Withheld::Open { share });
    }
    if let Some(m) = w.by_hand {
        if m.kmh < 1.0 {
            return Err(Withheld::Slow { kmh: m.kmh });
        }
        return Ok(Basis {
            at: last.time,
            ll: last.ll,
            outline,
            ways: Vec::new(),
            toward_deg: m.toward_deg,
            kmh: m.kmh,
            spread_kmh: (m.kmh * HAND_SPREAD).max(HAND_LEAST_KMH),
            scans: used.len(),
            from: used[0].time,
            by_hand: true,
        });
    }
    if used.len() < LEAST {
        return Err(match stopped {
            Some(Withheld::Gap { .. }) | None => Withheld::Short { scans: used.len() },
            Some(why) => why,
        });
    }
    let toward = |v: [f64; 2]| v[0].atan2(v[1]).to_degrees().rem_euclid(360.0);
    // One that is turning may go on turning, or not: a straight line says neither.
    if used.len() >= LEAST + 2 {
        let cut = used.len() - LEAST;
        let (before, _) = motion(&used[..cut + 1]);
        let (after, _) = motion(&used[cut..]);
        let by_deg = turn(toward(before), toward(after));
        if by_deg > TURN_DEG && length(before) > 15.0 && length(after) > 15.0 {
            return Err(Withheld::Turned { by_deg });
        }
    }
    let (v, off) = motion(&used);
    let kmh = length(v);
    if kmh > MAX_KMH {
        return Err(Withheld::Fast { kmh });
    }
    let hours = (used[used.len() - 1].time - used[0].time) as f64 / 3600.0;
    let spread_kmh = 2.0 * std::f64::consts::SQRT_2 * off.max(JITTER_KM) / hours;
    if spread_kmh >= kmh {
        return Err(Withheld::Slow { kmh });
    }
    let ways = (1..=used.len() - LEAST).map(|k| {
        let (v, _) = motion(&used[k..]);
        way(&outline, last.ll, toward(v), length(v))
    });
    Ok(Basis {
        at: last.time,
        ll: last.ll,
        ways: ways.collect(),
        outline,
        toward_deg: toward(v),
        kmh,
        spread_kmh,
        scans: used.len(),
        from: used[0].time,
        by_hand: false,
    })
}

/// That motion on the map around the outline's radar, where north is the radar's.
fn way(f: &Footprint, ll: [f64; 2], toward_deg: f64, kmh: f64) -> [f64; 2] {
    let (a, b) = (
        f.plane(ll),
        f.plane(destination_point(ll, toward_deg, kmh / 4.0)),
    );
    [4.0 * (b[0] - a[0]), 4.0 * (b[1] - a[1])]
}

/// What a motion means for a place. Minutes are from the basis's scan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outlook {
    /// Its core covers the place.
    Over,
    /// The core would reach it between these. `all` when every motion within the spread does.
    Reaches { from: f64, to: f64, all: bool },
    /// It would come this near, about then; a few of the motions within the spread may touch it.
    Passes { nearest_min: f64 },
    /// Further off than can be spoken of.
    Beyond,
    /// Every motion within the spread takes it away.
    Leaves,
}

/// A place against a storm's motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub outlook: Outlook,
    /// From the core's edge to the place, nearest: as it goes, and least to most over the spread.
    pub nearest_km: f64,
    pub least_km: f64,
    pub most_km: f64,
}

impl Estimate {
    /// A motion within the spread takes its core to the place.
    pub fn may_touch(&self) -> bool {
        self.least_km <= 0.0
    }
}

/// How the estimates did on the two recorded events they were tried on while being made, false
/// arrivals and missed ones together (`docs/certification/storm-footprints`).
pub const HOW_SURE: &str = "On the two recorded events this was made with, about half of the \
     places it said a storm could reach were not reached (44% and 53%), and a fifth to a quarter \
     of the places reached had not been told so (20% and 24%). Where every motion took it there, \
     7 of 42 and 19 of 88 were not reached. Other storms may do worse.";

impl Basis {
    /// The motion and those around it, two and one standard errors off, and as it lately was; km/h
    /// on the radar's map.
    pub fn motions(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        let v = way(&self.outline, self.ll, self.toward_deg, self.kmh);
        let ring = (0..32).map(move |i| {
            let r = self.spread_kmh * if i < 16 { 1.0 } else { 0.5 };
            let u = unit(f64::from(i % 16) * 22.5);
            [v[0] + u[0] * r, v[1] + u[1] * r]
        });
        std::iter::once(v)
            .chain(ring)
            .chain(self.ways.iter().copied())
    }

    pub fn estimate(&self, place: [f64; 2]) -> Estimate {
        let p = self.outline.plane(place);
        let end = HORIZON_MIN / 60.0;
        let all: Vec<_> = self
            .motions()
            .map(|v| self.outline.sweep(p, v, end))
            .collect();
        let least = all.iter().map(|a| a.1).fold(f64::MAX, f64::min);
        let most = all.iter().map(|a| a.1).fold(0.0, f64::max);
        let hits: Vec<f64> = all.iter().filter_map(|a| a.0).collect();
        let outlook = if self.outline.near(p).inside {
            Outlook::Over
        } else if all[0].0.is_some() || hits.len() * 4 >= all.len() {
            Outlook::Reaches {
                from: hits.iter().copied().fold(f64::MAX, f64::min) * 60.0,
                to: hits.iter().copied().fold(0.0, f64::max) * 60.0,
                all: hits.len() == all.len(),
            }
        } else if all.iter().all(|a| a.2 <= 0.0) {
            Outlook::Leaves
        } else if all[0].2 >= end * 0.999 {
            Outlook::Beyond
        } else {
            Outlook::Passes {
                nearest_min: all[0].2 * 60.0,
            }
        };
        Estimate {
            outlook,
            nearest_km: all[0].1,
            least_km: least,
            most_km: most,
        }
    }

    /// Its core's edge from the place after `min`, least and most over the motions.
    pub fn distance_at(&self, place: [f64; 2], min: f64) -> (f64, f64) {
        let p = self.outline.plane(place);
        let h = min / 60.0;
        let off = |v: [f64; 2]| self.outline.distance([p[0] - v[0] * h, p[1] - v[1] * h]);
        let all = self.motions().map(off);
        all.fold((f64::MAX, 0.0), |(a, b), d| (a.min(d), b.max(d)))
    }

    /// [`Self::distance_at`] in [`STEPS`] steps up to the horizon.
    pub fn band(&self, place: [f64; 2]) -> Vec<(f64, f64)> {
        let at = |i: usize| self.distance_at(place, HORIZON_MIN * i as f64 / STEPS as f64);
        (0..=STEPS).map(at).collect()
    }

    /// Its middle after `min`, as it goes.
    pub fn centre_at(&self, min: f64) -> [f64; 2] {
        destination_point(self.ll, self.toward_deg, self.kmh * min / 60.0)
    }

    /// The outline moved on by `min`, its dents left out: how it lies, not an edge anything measured.
    pub fn moved(&self, min: f64) -> Vec<[f64; 2]> {
        let v = way(&self.outline, self.ll, self.toward_deg, self.kmh);
        let h = min / 60.0;
        let on = |p: &[f32; 2]| [f64::from(p[0]) + v[0] * h, f64::from(p[1]) + v[1] * h];
        let ring = hull(self.outline.simple()[0].iter().map(on).collect());
        ring.into_iter()
            .map(|p| lonlat(self.outline.radar, p))
            .collect()
    }

    /// The ground it may cross in `minutes`, as one ring without dents.
    pub fn corridor(&self, minutes: f64) -> Vec<[f64; 2]> {
        let h = minutes / 60.0;
        let still = hull(
            self.outline.simple()[0]
                .iter()
                .map(|p| p.map(f64::from))
                .collect(),
        );
        // Moving straight, what lies between start and end is within both.
        let gone = self.motions().chain([[0.0; 2]]);
        let all = gone.flat_map(|v| {
            still
                .iter()
                .map(move |p| [p[0] + v[0] * h, p[1] + v[1] * h])
        });
        let ring = hull(all.collect());
        ring.into_iter()
            .map(|p| lonlat(self.outline.radar, p))
            .collect()
    }
}

/// The nearest the edge of `w`'s core has been to `place` in the scans up to `shown` whose outline
/// is read, by `near`.
pub fn nearest_seen(
    w: &Watch,
    shown: i64,
    near: impl Fn(&Arc<Footprint>) -> Near,
) -> Option<(&Row, Near)> {
    let rows = w.rows.iter().filter(|r| r.time <= shown + 60);
    rows.filter(|r| r.link != Link::Missing)
        .filter_map(|r| Some((r, near(r.outline.as_ref()?))))
        .min_by(|a, b| a.1.km.total_cmp(&b.1.km))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storm_scans::{Beside, Seed};

    const O: [f64; 2] = [-97.5, 35.3];
    const RADAR: [f64; 2] = [-97.28, 35.33];

    /// Seen every five minutes at these km east and north of [`O`].
    fn storm(at: &[[f64; 2]]) -> Watch {
        let rows = at.iter().enumerate().map(|(i, p)| {
            let ll = destination_point(O, p[0].atan2(p[1]).to_degrees(), length(*p));
            Row {
                time: i as i64 * 300,
                volume: format!("V{i}"),
                ll,
                link: Link::Sure,
                area_km2: Some(28.3),
                doubt: None,
                outline: Some(Arc::new(Footprint::circle(RADAR, ll, 3.0))),
                reading: None,
            }
        });
        Watch {
            id: 1,
            name: "Storm 1".into(),
            site: "KTLX".into(),
            seeds: vec![Seed { time: 0, ll: O }],
            fixed: false,
            pinned: false,
            rows: rows.collect(),
            by_hand: None,
        }
    }

    fn east(n: usize) -> Watch {
        storm(&(0..n).map(|i| [4.0 * i as f64, 0.0]).collect::<Vec<_>>())
    }

    fn at(e: f64, n: f64) -> [f64; 2] {
        destination_point(O, e.atan2(n).to_degrees(), e.hypot(n))
    }

    #[test]
    fn a_steady_storm_gives_times_and_distances() {
        let b = basis(&east(6), None, 1500, None).unwrap();
        assert!((b.kmh - 48.0).abs() < 0.1 && (b.toward_deg - 90.0).abs() < 0.5);
        assert_eq!((b.scans, b.by_hand, b.ways.len()), (6, false, 3));
        // 24 km on, less the 3 km of its core: 21 km at 48 km/h.
        let Outlook::Reaches { from, to, .. } = b.estimate(at(44.0, 0.0)).outlook else {
            panic!()
        };
        assert!(from < 26.2 && 26.2 < to && to - from < 25.0, "{from} {to}");
        let side = b.estimate(at(40.0, 30.0));
        assert!(
            matches!(side.outlook, Outlook::Passes { nearest_min } if (nearest_min - 25.0).abs() < 1.0)
        );
        assert!(side.least_km < side.nearest_km && side.nearest_km < side.most_km);
        assert!((side.nearest_km - 27.0).abs() < 0.5);
        assert_eq!(b.estimate(at(-60.0, 0.0)).outlook, Outlook::Leaves);
        assert_eq!(b.estimate(at(21.0, 1.0)).outlook, Outlook::Over);
        assert_eq!(b.estimate(at(300.0, 0.0)).outlook, Outlook::Beyond);
        // The corridor holds the place it reaches and not the one it passes.
        let ring = b.corridor(60.0);
        let inside = |p: [f64; 2]| wxdata::overlay::point_in_ring(&ring, p[0], p[1]);
        assert!(inside(at(44.0, 0.0)) && !inside(at(40.0, 30.0)));
    }

    #[test]
    fn a_ragged_track_is_less_sure() {
        let rough = [
            [0.0, 0.0],
            [4.0, 3.0],
            [8.0, -3.0],
            [12.0, 3.0],
            [16.0, 0.0],
        ];
        let rough = basis(&storm(&rough), None, 1200, None).unwrap();
        let even = basis(&east(5), None, 1200, None).unwrap();
        assert!(rough.spread_kmh > 2.0 * even.spread_kmh);
    }

    #[test]
    fn a_track_that_cannot_carry_it_says_why() {
        let why = |w: &Watch, p: Option<&Path>, t, now| basis(w, p, t, now).unwrap_err();
        assert_eq!(why(&east(2), None, 300, None), Withheld::Short { scans: 2 });
        assert_eq!(why(&east(6), None, 9000, None), Withheld::NotRead);
        assert_eq!(
            why(&east(6), None, 1500, Some(3000)),
            Withheld::Old { at: 1500 }
        );
        let quick: Vec<_> = (0..4).map(|i| [16.0 * f64::from(i), 0.0]).collect();
        assert!(
            matches!(why(&storm(&quick), None, 900, None), Withheld::Fast { kmh } if kmh > 180.0)
        );
        let still: Vec<_> = (0..4).map(|i| [0.3 * f64::from(i), 0.0]).collect();
        assert!(matches!(
            why(&storm(&still), None, 900, None),
            Withheld::Slow { .. }
        ));

        let mut unsure = east(6);
        unsure.rows[4].link = Link::Unsure;
        assert_eq!(
            why(&unsure, None, 1500, None),
            Withheld::Unsure {
                at: 1200,
                why: None
            }
        );
        // Three scans since, it can be said again, from those alone.
        unsure.rows[4].link = Link::Sure;
        unsure.rows[3].link = Link::Unsure;
        assert_eq!(basis(&unsure, None, 1500, None).unwrap().scans, 3);

        let mut gone = east(6);
        gone.rows[5].link = Link::Missing;
        assert_eq!(why(&gone, None, 1500, None), Withheld::Gap { last: 1200 });
        let mut path = Path {
            fixed: false,
            near: None,
            rows: Vec::new(),
            beside: Vec::new(),
            end: End::Merged { last: 1200 },
            choices: Vec::new(),
            read: Vec::new(),
        };
        assert_eq!(
            why(&gone, Some(&path), 1500, None),
            Withheld::Merged { last: 1200 }
        );
        path.end = End::Lost { last: 1200 };
        // The replay does not know yet that it will not come back.
        assert_eq!(
            why(&gone, Some(&path), 1500, None),
            Withheld::Gap { last: 1200 }
        );
        let later = 1200 + lost_after() + 60;
        assert_eq!(
            why(&gone, Some(&path), later, None),
            Withheld::Lost { last: 1200 }
        );
        assert!(basis(&gone, Some(&path), 1200, None).is_ok());

        // Another storm merging in moves the centre.
        let mut jump = east(6);
        jump.rows[4].ll = at(16.0, 9.0);
        jump.rows[5].ll = at(20.0, 9.0);
        path.end = End::Followed;
        path.beside.push(Beside {
            time: 1200,
            ll: O,
            what: Kin::Joined,
        });
        assert_eq!(
            why(&jump, Some(&path), 1500, None),
            Withheld::Jumped { at: 1200 }
        );
        assert_eq!(basis(&east(6), Some(&path), 1500, None).unwrap().scans, 6);
    }

    #[test]
    fn a_turn_withholds_and_a_hand_set_motion_is_marked() {
        let bent = [
            [0.0, 0.0],
            [4.0, 0.0],
            [8.0, 0.0],
            [12.0, 0.0],
            [12.0, -4.0],
            [12.0, -8.0],
        ];
        let mut w = storm(&bent);
        let why = basis(&w, None, 1500, None).unwrap_err();
        assert!(matches!(why, Withheld::Turned { by_deg } if by_deg > 60.0));
        // Holding the new way, it can be said again.
        let long = [&bent[..], &[[12.0, -12.0], [12.0, -16.0], [12.0, -20.0]]].concat();
        let b = basis(&storm(&long), None, 2400, None).unwrap();
        assert!(turn(b.toward_deg, 180.0) < 1.0);
        w.by_hand = Some(ByHand {
            toward_deg: 45.0,
            kmh: 60.0,
            at: 1500,
        });
        let b = basis(&w, None, 1500, None).unwrap();
        assert!(b.by_hand && b.kmh == 60.0 && (b.spread_kmh - 12.0).abs() < 1e-9);
        w.rows.last_mut().unwrap().link = Link::Missing;
        assert!(basis(&w, None, 1500, None).is_err(), "no place to go from");
    }
    #[test]
    fn an_outline_that_cannot_carry_it_says_why() {
        let with = |change: &dyn Fn(&mut Footprint)| {
            let mut w = east(6);
            let mut f = Footprint::circle(RADAR, w.rows[5].ll, 3.0);
            change(&mut f);
            w.rows[5].outline = Some(Arc::new(f));
            basis(&w, None, 1500, None)
        };
        assert!(with(&|_| ()).is_ok());
        assert_eq!(
            with(&|f| f.open_share = 0.4),
            Err(Withheld::Open { share: 0.4 })
        );
        assert_eq!(
            with(&|f| f.cc = Some(0.6)),
            Err(Withheld::NotWeather { cc: 0.6 })
        );
        assert!(with(&|f| f.cc = Some(0.9)).is_ok());
        let mut w = east(6);
        w.rows[5].outline = None;
        let why = basis(&w, None, 1500, None);
        assert_eq!(why, Err(Withheld::NoOutline { at: 1500 }));
        let place = at(20.0, 10.0);
        let (r, n) = nearest_seen(&w, 1500, |f| f.near(f.plane(place))).unwrap();
        assert!(r.time == 1200 && (n.km - 7.75).abs() < 0.05, "{n:?}");
    }

    #[test]
    fn a_storm_that_lately_speeds_up_widens_the_range() {
        let quicker = [
            [0.0, 0.0],
            [3.0, 0.0],
            [6.0, 0.0],
            [9.0, 0.0],
            [14.0, 0.0],
            [19.0, 0.0],
        ];
        let b = basis(&storm(&quicker), None, 1500, None).unwrap();
        let fastest = b.ways.iter().map(|w| length(*w)).fold(0.0, f64::max);
        assert!(fastest > b.kmh + 10.0, "{fastest} {}", b.kmh);
        let Outlook::Reaches { from, .. } = b.estimate(at(49.0, 0.0)).outlook else {
            panic!()
        };
        assert!(from <= 27.0 / fastest * 60.0 + 0.1);
    }
}

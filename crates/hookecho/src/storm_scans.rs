//! A storm followed through one radar's scans, for the storm inspector: which echo it is in each
//! scan and what was measured there.
//!
//! Identity is the app's own (`wxdata::storm_history` over `wxdata::celltrack`'s cells), so a
//! storm that merges ends and says into what, one that vanishes ends, and nothing is handed to a
//! neighbour. Only the user continues a track with another storm ([`Watch::continue_with`]). A
//! point with no storm cell at it stays a fixed point on the ground.

use wxdata::celltrack::Blob;
use wxdata::storm_history::{
    AssociationParams, Confidence, Lineage, ObservationRef, Source, StormHistory, StormId,
};

/// Reflectivity a cell's edge is drawn at, the same as the archive's storm table.
pub const CELL_DBZ: f32 = 45.0;
/// How far outside a cell a dropped point may be and still mean it. The cell is taken as a circle of
/// its own area: its outline is not kept.
const PICK_KM: f64 = 5.0;
/// How far a storm is still offered to a point that is in none.
const NEAR_KM: f64 = 30.0;
/// Most storms watched, and most scans kept of each.
pub const MAX_WATCHED: usize = 8;
pub const MAX_ROWS: usize = 60;

/// What one scan measured around a place. A value missing is not measured, never zero.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Reading {
    /// Strongest reflectivity on any tilt, dBZ.
    pub dbz: Option<f32>,
    /// Widest spread of velocity on one tilt, m/s, and that tilt.
    pub delta_v: Option<f32>,
    pub delta_v_tilt: Option<f32>,
    pub zdr: Option<f32>,
    pub kdp: Option<f32>,
    pub cc: Option<f32>,
    /// Beam centre above the radar over the place, lowest and highest tilt that reached it, km.
    pub low_km: Option<f32>,
    pub high_km: Option<f32>,
    /// Products the scan has nowhere, by name.
    #[serde(default)]
    pub absent: Vec<String>,
}

/// One beam over a place, in one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Over {
    pub moment: wxdata::level2::Moment,
    pub beam: wxdata::columns::Beam,
    /// The most telling value on that tilt within the storm's core around the place.
    pub strongest: Option<f32>,
}

/// What was read of one scan.
#[derive(Debug, Clone, Default)]
pub struct Record {
    pub site: String,
    pub time: i64,
    pub volume: String,
    pub cells: Vec<Blob>,
    /// Places measured. `None`: no gate of it reached there.
    pub readings: Vec<([f64; 2], Option<Reading>)>,
    /// The beams over the same places, in the same order.
    pub columns: Vec<Vec<Over>>,
}

impl Record {
    pub fn reading(&self, at: [f64; 2]) -> Option<&Option<Reading>> {
        // A place read back from the settings file can differ in its last digit.
        let same = |a: [f64; 2]| (a[0] - at[0]).abs().max((a[1] - at[1]).abs()) < 1e-9;
        self.readings.iter().find(|r| same(r.0)).map(|r| &r.1)
    }

    /// The beams over a place that was measured.
    pub fn column(&self, at: [f64; 2]) -> Option<&[Over]> {
        let same = |a: [f64; 2]| (a[0] - at[0]).abs().max((a[1] - at[1]).abs()) < 1e-9;
        let i = self.readings.iter().position(|r| same(r.0))?;
        self.columns.get(i).map(Vec::as_slice)
    }
}

/// Where a storm was picked, and at which scan.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Seed {
    pub time: i64,
    pub ll: [f64; 2],
}

/// How a row came to be this storm's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Link {
    /// The nearest storm to where it was expected, clearly.
    Sure,
    /// Another storm was nearly as near, or the gap before it was long.
    Unsure,
    /// The user picked it.
    Picked,
    /// Looked for, and no cell was where it could be.
    Missing,
}

/// One scan of a watched storm.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Row {
    pub time: i64,
    pub volume: String,
    /// Where it was; for a missing one, where it was last.
    pub ll: [f64; 2],
    pub link: Link,
    /// How much ground its cell covered.
    #[serde(default)]
    pub area_km2: Option<f64>,
    /// `None` until it has been measured, or with no gate there.
    #[serde(default)]
    pub reading: Option<Reading>,
}

/// Another storm that began or ended beside this one.
#[derive(Debug, Clone, PartialEq)]
pub struct Beside {
    pub time: i64,
    pub ll: [f64; 2],
    pub what: Kin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kin {
    /// This one began beside that one.
    CameFrom,
    /// That one began beside this one.
    Split,
    /// That one ended here.
    Joined,
    /// This one ended there.
    WentInto,
}

/// How the scans read so far leave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// In the last scan read.
    Followed,
    /// Not in the last scan or scans, which may be a gap.
    Gap {
        last: i64,
    },
    /// Not seen for longer than a storm may be missing.
    Lost {
        last: i64,
    },
    Merged {
        last: i64,
    },
    /// Nothing read has the scan it was picked in.
    Unread,
}

/// A storm through the scans read.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    /// No cell at the point: a place on the ground, not a storm.
    pub fixed: bool,
    /// For a place: the storm cell nearest it in the scan it was picked in.
    pub near: Option<Seed>,
    pub rows: Vec<Row>,
    pub beside: Vec<Beside>,
    pub end: End,
}

/// A storm or a place the user keeps.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Watch {
    pub id: u64,
    pub name: String,
    pub site: String,
    /// Where it was picked, then every time the user continued it with another storm.
    pub seeds: Vec<Seed>,
    #[serde(default)]
    pub fixed: bool,
    /// The user wants the place itself, storm cell there or not.
    #[serde(default)]
    pub pinned: bool,
    /// What was known when last read, kept for the next start.
    #[serde(default)]
    pub rows: Vec<Row>,
    /// A motion the user set in place of the one observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_hand: Option<crate::storm_impact::ByHand>,
}

/// The storms kept on this device.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Watchlist {
    pub storms: Vec<Watch>,
    pub next: u64,
}

impl Watchlist {
    /// Watch the storm at `seed`; `Err` when the list is full.
    pub fn add(&mut self, site: &str, seed: Seed, name: Option<String>) -> Result<u64, String> {
        if self.storms.len() >= MAX_WATCHED {
            return Err(format!(
                "{MAX_WATCHED} storms are watched already. Remove one first."
            ));
        }
        self.next += 1;
        self.storms.push(Watch {
            id: self.next,
            name: name.unwrap_or_else(|| format!("Storm {}", self.next)),
            site: site.to_string(),
            seeds: vec![seed],
            fixed: false,
            pinned: false,
            rows: Vec::new(),
            by_hand: None,
        });
        Ok(self.next)
    }

    pub fn get(&self, id: u64) -> Option<&Watch> {
        self.storms.iter().find(|w| w.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Watch> {
        self.storms.iter_mut().find(|w| w.id == id)
    }
}

impl Watch {
    /// From `seed` on this is the storm there: the user's choice after a split, a merger or a loss.
    pub fn continue_with(&mut self, seed: Seed) {
        self.seeds.retain(|s| s.time < seed.time);
        self.seeds.push(seed);
        // Taken over from its first scan on, nothing of what was there before is this storm's.
        let from = if self.seeds.len() == 1 {
            i64::MIN
        } else {
            seed.time
        };
        self.rows.retain(|r| r.time < from);
        self.pinned = false;
    }

    /// Take what a new reading says; scans it did not cover keep what was known of them.
    pub fn take(&mut self, path: &Path) -> bool {
        if path.end == End::Unread {
            return false;
        }
        let covered = |t: i64| path.rows.iter().any(|r| r.time == t);
        let mut rows: Vec<Row> = self
            .rows
            .iter()
            .filter(|r| !covered(r.time))
            .cloned()
            .collect();
        rows.extend(path.rows.iter().cloned());
        rows.sort_by_key(|r| r.time);
        let extra = rows.len().saturating_sub(MAX_ROWS);
        rows.drain(..extra);
        let changed = rows != self.rows || self.fixed != path.fixed;
        self.rows = rows;
        self.fixed = path.fixed;
        changed
    }

    /// The row of the scan at `time`, or the nearest one within `slack` seconds.
    pub fn at(&self, time: i64, slack: i64) -> Option<&Row> {
        let near = self.rows.iter().min_by_key(|r| (r.time - time).abs())?;
        ((near.time - time).abs() <= slack).then_some(near)
    }

    /// Motion over its last scans: toward (degrees), km/h, over how many scans, and how far the
    /// centres lie off that line (km).
    pub fn motion(&self) -> Option<Motion> {
        const FIT: usize = 6;
        if self.fixed {
            return None;
        }
        let seen: Vec<&Row> = self
            .rows
            .iter()
            .filter(|r| r.link != Link::Missing)
            .collect();
        // Not across a storm the user swapped in.
        let from = seen
            .iter()
            .rposition(|r| {
                self.seeds[1..]
                    .iter()
                    .any(|s| (s.time - r.time).abs() <= 150)
            })
            .unwrap_or(0);
        let seen = &seen[from.max(seen.len().saturating_sub(FIT))..];
        let points: Vec<_> = seen
            .iter()
            .filter_map(|r| {
                Some((
                    r.ll[0],
                    r.ll[1],
                    chrono::DateTime::from_timestamp(r.time, 0)?,
                ))
            })
            .collect();
        if points.len() < 3 {
            return None; // two centres are as much jitter as motion
        }
        let (toward, kt) = wxdata::celltrack::fit_motion(&points);
        let (first, last) = (seen[0], seen[seen.len() - 1]);
        let span = (last.time - first.time) as f64;
        let off = |r: &&Row| {
            let f = (r.time - first.time) as f64 / span;
            let on = [0, 1].map(|k| first.ll[k] + (last.ll[k] - first.ll[k]) * f);
            crate::geo::great_circle(on, r.ll).0
        };
        Some(Motion {
            toward_deg: toward,
            kmh: kt * 1.852,
            scans: seen.len(),
            off_km: seen.iter().map(off).fold(0.0, f64::max),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    pub toward_deg: f64,
    pub kmh: f64,
    pub scans: usize,
    pub off_km: f64,
}

/// The radius of a circle of this area.
pub fn radius_km(area_km2: f64) -> f64 {
    (area_km2 / std::f64::consts::PI).sqrt()
}

fn km(a: [f64; 2], b: [f64; 2]) -> f64 {
    crate::geo::great_circle(a, b).0
}

fn place(o: &ObservationRef) -> [f64; 2] {
    [o.lon, o.lat]
}

/// Follow the watch's seeds through `records`, oldest first, all of its radar.
/// `pinned` keeps to the first seed's own place.
pub fn follow(records: &[&Record], seeds: &[Seed], pinned: bool) -> Path {
    let unread = Path {
        fixed: false,
        near: None,
        rows: Vec::new(),
        beside: Vec::new(),
        end: End::Unread,
    };
    let params = AssociationParams::default();
    let mut history = StormHistory::new(params);
    let mut ids: Vec<Vec<StormId>> = Vec::new();
    for r in records {
        let obs: Vec<ObservationRef> = r
            .cells
            .iter()
            .map(|b| ObservationRef {
                source: Source::LocalCell,
                site: String::new(),
                provider_id: None,
                time: r.time,
                lon: b.lon,
                lat: b.lat,
                provider_motion_ms: None,
            })
            .collect();
        ids.push(history.update(r.time, &obs).storms);
    }
    let mut out = unread.clone();
    for (k, seed) in seeds.iter().enumerate() {
        // The same scan, whose start the two may round differently.
        let near = |r: &&Record| (r.time - seed.time).abs() <= 150;
        let i = records
            .iter()
            .enumerate()
            .filter(|(_, r)| near(r))
            .min_by_key(|(_, r)| (r.time - seed.time).abs())
            .map(|(i, _)| i);
        let Some(i) = i else {
            if k == 0 {
                return unread;
            }
            continue;
        };
        // The cell the point is in, or whose centre is nearest it.
        let picked = records[i]
            .cells
            .iter()
            .enumerate()
            .map(|(c, b)| (c, km([b.lon, b.lat], seed.ll) - radius_km(b.area_km2)))
            .filter(|(_, outside)| *outside <= PICK_KM && !pinned)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let from = if k == 0 { i64::MIN } else { records[i].time };
        out.rows.retain(|r| r.time < from);
        let Some((c, _)) = picked else {
            if k == 0 {
                out.fixed = true;
                let cells = records[i].cells.iter().map(|b| [b.lon, b.lat]);
                out.near = cells
                    .filter(|c| km(*c, seed.ll) <= NEAR_KM)
                    .min_by(|a, b| km(*a, seed.ll).total_cmp(&km(*b, seed.ll)))
                    .map(|ll| Seed {
                        time: records[i].time,
                        ll,
                    });
                out.rows = records
                    .iter()
                    .map(|r| Row {
                        time: r.time,
                        volume: r.volume.clone(),
                        ll: seed.ll,
                        link: Link::Picked,
                        area_km2: None,
                        reading: r.reading(seed.ll).cloned().flatten(),
                    })
                    .collect();
                out.end = End::Followed;
            }
            return out;
        };
        let id = ids[i][c];
        let Some(storm) = history.storm(id) else {
            continue;
        };
        out.fixed = false;
        let first = storm.observations[0].time;
        let last = storm.observations[storm.observations.len() - 1].time;
        let mut ll = place(&storm.observations[0]);
        for r in records.iter().filter(|r| r.time >= from && r.time >= first) {
            let n = storm.observations.iter().position(|o| o.time == r.time);
            let link = match n {
                _ if r.time == records[i].time => Link::Picked,
                // Its first scan has nothing before it to be tied to.
                Some(0) => Link::Sure,
                Some(n) => match storm.associations[n - 1].confidence {
                    Confidence::Confirmed => Link::Sure,
                    Confidence::Tentative => Link::Unsure,
                },
                // Looked for only while it could still come back.
                None if r.time - last > params.max_gap_s => break,
                None => Link::Missing,
            };
            if let Some(n) = n {
                ll = place(&storm.observations[n]);
            }
            let reading = match link {
                Link::Missing => None,
                _ => r.reading(ll).cloned().flatten(),
            };
            out.rows.push(Row {
                time: r.time,
                volume: r.volume.clone(),
                ll,
                link,
                area_km2: r
                    .cells
                    .iter()
                    .find(|b| link != Link::Missing && [b.lon, b.lat] == ll)
                    .map(|b| b.area_km2),
                reading,
            });
            if n.is_none() && r.time > last && merged(storm).is_some() {
                break; // it did not go missing: the end says where it went
            }
        }
        // Who began or ended beside it.
        let at = |s: StormId, t: i64| {
            let s = history.storm(s)?;
            let o = s.observations.iter().min_by_key(|o| (o.time - t).abs())?;
            Some(place(o))
        };
        out.beside.retain(|b| b.time < from);
        let mut kin = |time: i64, ll: Option<[f64; 2]>, what| {
            if let Some(ll) = ll.filter(|_| time >= from) {
                out.beside.push(Beside { time, ll, what });
            }
        };
        for l in &storm.lineage {
            if let Lineage::SplitFrom(p) = l {
                kin(first, at(*p, first), Kin::CameFrom);
            }
        }
        for other in history.storms().iter().filter(|s| s.id != id) {
            let (o0, o1) = (
                &other.observations[0],
                &other.observations[other.observations.len() - 1],
            );
            for l in &other.lineage {
                match l {
                    Lineage::SplitFrom(p) if *p == id => kin(o0.time, Some(place(o0)), Kin::Split),
                    Lineage::MergedInto(p) if *p == id => {
                        kin(o1.time, Some(place(o1)), Kin::Joined)
                    }
                    _ => {}
                }
            }
        }
        let newest = records.last().map_or(last, |r| r.time);
        out.end = match merged(storm) {
            Some(into) => {
                // Where the other one was in the next scan, which is where to pick it up.
                let next = records
                    .iter()
                    .find(|r| r.time > last)
                    .map_or(last, |r| r.time);
                kin(next, at(into, next), Kin::WentInto);
                End::Merged { last }
            }
            None if last == newest => End::Followed,
            None if newest - last > params.max_gap_s => End::Lost { last },
            None => End::Gap { last },
        };
        out.beside.sort_by_key(|b| b.time);
    }
    out
}

fn merged(s: &wxdata::storm_history::Storm) -> Option<StormId> {
    s.lineage.iter().find_map(|l| match l {
        Lineage::MergedInto(into) => Some(*into),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_369_080_000;

    /// A cell `x`, `y` km east and north of Moore.
    fn cell(x: f64, y: f64) -> Blob {
        Blob {
            lon: -97.5 + x / 90.8,
            lat: 35.3 + y / 110.57,
            dbz_max: 60.0,
            area_km2: 60.0,
        }
    }

    fn scans(cells: &[&[(f64, f64)]]) -> Vec<Record> {
        let scan = |(i, c): (usize, &&[(f64, f64)])| Record {
            site: "KTLX".into(),
            time: T0 + 270 * i as i64,
            volume: format!("V{i}"),
            cells: c.iter().map(|&(x, y)| cell(x, y)).collect(),
            readings: Vec::new(),
            columns: Vec::new(),
        };
        cells.iter().enumerate().map(scan).collect()
    }

    fn seed(i: i64, x: f64, y: f64) -> Seed {
        let b = cell(x, y);
        Seed {
            time: T0 + 270 * i,
            ll: [b.lon, b.lat],
        }
    }

    fn path(r: &[Record], seeds: &[Seed]) -> Path {
        follow(&r.iter().collect::<Vec<_>>(), seeds, false)
    }

    #[test]
    fn a_storm_is_followed_both_ways_and_a_missed_scan_stays_missed() {
        let r = scans(&[&[(0., 0.)], &[(4., 0.)], &[], &[(12., 0.)], &[(16., 0.)]]);
        let p = path(&r, &[seed(3, 12.5, 0.5)]);
        let links: Vec<Link> = p.rows.iter().map(|r| r.link).collect();
        use Link::*;
        assert_eq!(links, [Sure, Sure, Missing, Picked, Sure]);
        assert!(p.end == End::Followed && !p.fixed);
        let mut list = Watchlist::default();
        let id = list.add("KTLX", seed(3, 12., 0.), None).unwrap();
        let w = list.get_mut(id).unwrap();
        assert!(w.take(&p) && !w.take(&p), "taken once");
        let m = w.motion().unwrap();
        assert!((m.toward_deg - 90.0).abs() < 1.0 && (m.kmh - 53.3).abs() < 1.5);
        assert!(m.off_km < 0.2 && m.scans == 4, "{m:?}");
    }

    #[test]
    fn a_storm_that_goes_is_not_replaced_by_its_neighbour() {
        // The other storm stays 25 km off.
        let both: &[(f64, f64)] = &[(0., 0.), (0., 25.)];
        let one: &[(f64, f64)] = &[(0., 25.)];
        let r = scans(&[both, both, one, one]);
        let p = path(&r, &[seed(0, 0., 0.)]);
        assert_eq!(p.end, End::Gap { last: T0 + 270 });
        assert!(p.rows[2..].iter().all(|r| r.link == Link::Missing));
        let r = scans(&[both, both, one, one, one, one, one]);
        let p = path(&r, &[seed(0, 0., 0.)]);
        assert_eq!(p.end, End::Lost { last: T0 + 270 });
        assert_eq!(p.rows.len(), 5, "not looked for past what a storm may miss");
    }

    #[test]
    fn a_merger_ends_it_and_only_the_user_goes_on_with_the_other() {
        let r = scans(&[
            &[(0., 0.), (6., 0.)],
            &[(1., 0.), (5., 0.)],
            &[(4., 0.)],
            &[(4., 1.)],
        ]);
        let p = path(&r, &[seed(0, 0., 0.)]);
        assert_eq!(p.end, End::Merged { last: T0 + 270 });
        let into = p.beside.iter().find(|b| b.what == Kin::WentInto).unwrap();
        assert_eq!(into.time, T0 + 540);
        let mut w = Watch {
            id: 1,
            name: "a".into(),
            site: "KTLX".into(),
            seeds: vec![seed(0, 0., 0.)],
            fixed: false,
            pinned: false,
            rows: Vec::new(),
            by_hand: None,
        };
        w.take(&p);
        w.continue_with(Seed {
            time: into.time,
            ll: into.ll,
        });
        let p = path(&r, &w.seeds);
        w.take(&p);
        assert_eq!(p.end, End::Followed);
        assert_eq!(w.rows.len(), 4);
        assert_eq!(w.rows[2].link, Link::Picked);
        assert!(w.motion().is_none(), "not across two storms");
        // The other one says who joined it.
        let p = path(&r, &[seed(0, 6., 0.)]);
        assert!(p.beside.iter().any(|b| b.what == Kin::Joined));
    }

    #[test]
    fn a_split_is_told_and_bare_ground_stays_put() {
        let r = scans(&[&[(0., 0.)], &[(0., 1.)], &[(0., 2.), (4., 0.)]]);
        let p = path(&r, &[seed(0, 0., 0.)]);
        assert!(p.beside.iter().any(|b| b.what == Kin::Split));
        assert_eq!(p.rows[2].ll, seed(2, 0., 2.).ll);
        let spot = seed(1, 60., 60.);
        let p = path(&r, &[spot]);
        assert!(p.fixed && p.rows.iter().all(|r| r.ll == spot.ll));
        // A scan not read is not guessed at.
        assert_eq!(path(&r, &[seed(9, 0., 0.)]).end, End::Unread);
    }

    #[test]
    fn what_was_known_outlives_a_restart_and_the_list_is_bounded() {
        let mut list = Watchlist::default();
        let id = list.add("KTLX", seed(0, 0., 0.), None).unwrap();
        let r = scans(&[&[(0., 0.)], &[(1., 0.)]]);
        let w = list.get_mut(id).unwrap();
        w.take(&path(&r, &w.seeds.clone()));
        let json = serde_json::to_string(&list).unwrap();
        let mut back: Watchlist = serde_json::from_str(&json).unwrap();
        assert_eq!(back, list);
        // Nothing read yet after the restart: what was known stays.
        let w = back.get_mut(id).unwrap();
        assert!(!w.take(&path(&[], &w.seeds.clone())) && w.rows.len() == 2);
        while back.add("KTLX", seed(0, 0., 0.), None).is_ok() {}
        assert_eq!(back.storms.len(), MAX_WATCHED);
    }
}

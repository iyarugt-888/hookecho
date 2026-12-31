//! A storm followed through one radar's scans, for the storm inspector: which echo it is in each
//! scan and what was measured there.
//!
//! Identity is the app's own (`wxdata::storm_history` over `wxdata::celltrack`'s cells), so a
//! storm that merges ends and says into what, one that vanishes ends, and nothing is handed to a
//! neighbour. Only the user continues a track with another storm ([`Watch::continue_with`]). A
//! point with no storm cell at it stays a fixed point on the ground.

use std::sync::Arc;
use wxdata::celltrack::Blob;
use wxdata::footprint::Footprint;
use wxdata::storm_history::{
    AssociationParams, Confidence, Lineage, ObservationRef, Source, StormHistory, StormId,
};

/// Reflectivity a cell's edge is drawn at, the same as the archive's storm table.
pub const CELL_DBZ: f32 = 45.0;
/// How far outside a cell a dropped point may be and still mean it, where the cell has no outline
/// and is taken as a circle of its own area.
const PICK_KM: f64 = 5.0;
/// The same from its outline, which leaves less to guess.
const PICK_EDGE_KM: f64 = 2.0;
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
    /// The outline of each cell, in the same order.
    pub outlines: Vec<Option<Arc<Footprint>>>,
    /// Places measured. `None`: no gate of it reached there.
    pub readings: Vec<([f64; 2], Option<Reading>)>,
    /// The beams over the same places, in the same order.
    pub columns: Vec<Vec<Over>>,
}

impl Record {
    fn cell(&self, ll: [f64; 2]) -> Option<usize> {
        self.cells.iter().position(|b| [b.lon, b.lat] == ll)
    }

    fn outline(&self, i: usize) -> Option<&Arc<Footprint>> {
        self.outlines.get(i)?.as_ref()
    }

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

/// What the outlines say against a link that the centres alone would have taken as sure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Doubt {
    /// Two or more cores of like size now cover where it was.
    Split,
    /// A core of like size, or a larger one, ran into it.
    Merger,
    /// It lies apart from where the storm was heading.
    Apart,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doubt: Option<Doubt>,
    /// Its outline. Kept for this session only: a scan is read again for it.
    #[serde(skip)]
    pub outline: Option<Arc<Footprint>>,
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
    /// What the centres would go on with at `at` is another core; it is not followed.
    Parted {
        last: i64,
        at: i64,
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
    /// Scans in which more than one core may be this storm: for the user to say.
    pub choices: Vec<Choice>,
    /// Every scan this was looked for in, found or not.
    pub read: Vec<i64>,
}

/// The cores that may be a storm in one scan, the largest share of it first.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub time: i64,
    pub cores: Vec<Core>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Core {
    pub ll: [f64; 2],
    pub area_km2: f64,
    /// How much of the storm as it was, moved on, lies in this one; 0 to 1.
    pub share: f64,
    /// The one followed until the user says otherwise.
    pub followed: bool,
    pub outline: Arc<Footprint>,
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

    /// Take what a new reading says; scans it did not cover keep what was known of them. In one it
    /// did cover and has no row for, the storm no longer is.
    pub fn take(&mut self, path: &Path) -> bool {
        if path.end == End::Unread {
            return false;
        }
        let covered = |t: i64| path.read.contains(&t) || path.rows.iter().any(|r| r.time == t);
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
        choices: Vec::new(),
        read: Vec::new(),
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
            // From here on it is another storm, and which one is not known without that scan.
            out.rows.retain(|r| r.time < seed.time);
            out.beside.retain(|b| b.time < seed.time);
            out.choices.retain(|c| c.time < seed.time);
            out.read.retain(|t| *t < seed.time);
            if let Some(last) = out.rows.iter().rfind(|r| r.link != Link::Missing) {
                out.end = End::Gap { last: last.time };
            }
            continue;
        };
        // The cell the point is in, or whose centre is nearest it.
        let picked = records[i]
            .cells
            .iter()
            .enumerate()
            .map(|(c, b)| {
                let centre = km([b.lon, b.lat], seed.ll);
                let outside = match records[i].outline(c) {
                    // The very cell, though its middle may lie outside a bent one.
                    _ if centre < 0.05 => -1.0,
                    Some(o) => o.near(o.plane(seed.ll)).km + PICK_KM - PICK_EDGE_KM,
                    None => centre - radius_km(b.area_km2),
                };
                (c, outside)
            })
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
                        doubt: None,
                        outline: None,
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
        out.read.retain(|t| *t < from);
        out.read.extend(records.iter().map(|r| r.time).filter(|t| *t >= from));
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
            let cell = r.cell(ll).filter(|_| link != Link::Missing);
            out.rows.push(Row {
                time: r.time,
                volume: r.volume.clone(),
                ll,
                link,
                area_km2: cell.map(|c| r.cells[c].area_km2),
                doubt: None,
                outline: cell.and_then(|c| r.outline(c)).cloned(),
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
        out.choices.retain(|c| c.time < from);
        against_outlines(&mut out, records, records[i].time, from);
        out.beside.sort_by_key(|b| b.time);
    }
    out
}

/// Another core covers this much of where the storm was heading before it counts as part of it.
const PART: f64 = 0.15;
/// Of two parts, the smaller at least this much of the larger: neither is plainly the storm.
const LIKE: f64 = 0.5;
/// Cores that never touch may still be the storm, when they are this near.
const APART_KM: f64 = 3.0;

/// Look at every link again with the outlines: the centres alone let a storm's track run on into
/// the core next to it, and do not see that a core split in two halves. `picked` is the scan the
/// storm is known in; `from` starts what is being followed.
fn against_outlines(out: &mut Path, records: &[&Record], picked: i64, from: i64) {
    let at = |t: i64| records.iter().find(|r| r.time == t);
    let seen: Vec<usize> = (0..out.rows.len())
        .filter(|&i| out.rows[i].link != Link::Missing && out.rows[i].time >= from)
        .collect();
    let mut parted = None;
    let mut starts = None;
    for (n, pair) in seen.windows(2).enumerate() {
        let (a, b) = (out.rows[pair[0]].clone(), out.rows[pair[1]].clone());
        let (Some(was), Some(is)) = (a.outline.as_ref(), b.outline.as_ref()) else {
            continue;
        };
        let (Some(ra), Some(rb)) = (at(a.time), at(b.time)) else {
            continue;
        };
        let (pa, pb) = (was.plane(a.ll), was.plane(b.ll));
        // Its own motion until then; none is known of its first scan.
        let earlier = seen[..n].iter().rev().take(2).next_back();
        let known = earlier.map(|&e| {
            let e = &out.rows[e];
            let pe = was.plane(e.ll);
            let f = (b.time - a.time) as f64 / (a.time - e.time).max(1) as f64;
            [(pa[0] - pe[0]) * f, (pa[1] - pe[1]) * f]
        });
        let went = [pb[0] - pa[0], pb[1] - pa[1]];
        // As it was heading, or as it went: a core whose middle moved within it is still there.
        let shift = known.unwrap_or(went);
        let share = |f: &Footprint, o: &Footprint| {
            f.covered_by(o, shift).max(if known.is_some() {
                f.covered_by(o, [0.0; 2])
            } else {
                0.0
            })
        };
        let back = shift.map(|x| -x);
        let mut parts: Vec<Core> = rb
            .cells
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let o = rb.outline(i)?;
                let followed = [c.lon, c.lat] == b.ll;
                let share = share(was, o);
                // A piece broken off covers little of the storm, but most of it came from there.
                let piece = share > 0.0 && o.covered_by(was, back) >= 0.5;
                (followed || share >= PART || piece).then(|| Core {
                    ll: [c.lon, c.lat],
                    area_km2: c.area_km2,
                    share,
                    followed,
                    outline: Arc::clone(o),
                })
            })
            .collect();
        parts.sort_by(|x, y| y.share.total_cmp(&x.share));
        let mine = parts.iter().find(|p| p.followed).map_or(0.0, |p| p.share);
        let other = parts.iter().filter(|p| !p.followed);
        let other = other.map(|p| p.share).fold(0.0, f64::max);
        let ask = |parts: Vec<Core>| Choice {
            time: b.time,
            cores: parts,
        };
        let row = pair[1];
        let settled = b.link == Link::Picked && b.time == from;
        if mine < LIKE * other && other >= 0.3 && known.is_some() && !settled {
            // The storm is plainly in another core than the one the centres lead to.
            out.choices.push(ask(parts));
            if b.time > picked {
                parted = Some((a.time, b.time));
                break;
            }
            starts = Some(b.time);
            continue;
        }
        let mut doubt = None;
        if other >= PART && other >= LIKE * mine {
            doubt = Some(Doubt::Split);
        } else if mine == 0.0 && known.is_some() {
            let gap = |p: &[f32; 2]| {
                let q = [f64::from(p[0]) + shift[0], f64::from(p[1]) + shift[1]];
                is.distance(q)
            };
            let near = was.simple()[0].iter().map(gap).fold(f64::MAX, f64::min);
            doubt = (near > APART_KM).then_some(Doubt::Apart);
        }
        // A smaller piece left behind is told, not asked about.
        for p in parts.iter().filter(|p| !p.followed) {
            let told =
                |k: &Beside| k.what == Kin::Split && k.time == b.time && km(k.ll, p.ll) < 1.0;
            if !out.beside.iter().any(told) {
                out.beside.push(Beside {
                    time: b.time,
                    ll: p.ll,
                    what: Kin::Split,
                });
            }
        }
        // Who else is in it now that was not before.
        for (i, c) in ra.cells.iter().enumerate() {
            let ll = [c.lon, c.lat];
            let Some(o) = ra.outline(i).filter(|_| ll != a.ll) else {
                continue;
            };
            if share(o, is) < 0.5 || mine < 0.3 {
                continue;
            }
            if c.area_km2 >= LIKE * was.area_km2 {
                doubt = doubt.or(Some(Doubt::Merger));
            }
            let told = |k: &Beside| k.what == Kin::Joined && k.time == b.time;
            if !out.beside.iter().any(told) {
                out.beside.push(Beside {
                    time: b.time,
                    ll,
                    what: Kin::Joined,
                });
            }
        }
        if doubt.is_some() && !settled {
            if parts.len() > 1 && doubt == Some(Doubt::Split) {
                out.choices.push(ask(parts));
            }
            let r = &mut out.rows[row];
            r.doubt = doubt;
            if r.link == Link::Sure {
                r.link = Link::Unsure;
            }
        }
    }
    if let Some((last, at)) = parted {
        out.rows.retain(|r| r.time < at);
        out.beside.retain(|b| b.time < at);
        out.end = End::Parted { last, at };
    }
    if let Some(at) = starts {
        // Before that scan the track is another core's.
        out.rows.retain(|r| r.time >= at || r.time < from);
        out.beside.retain(|b| b.time >= at || b.time < from);
        out.choices.retain(|c| c.time > at || c.time < from);
    }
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
            outlines: Vec::new(),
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

    /// Scans whose cores have outlines: circles `(x, y, radius)` in km around Moore.
    fn drawn(scans: &[&[(f64, f64, f64)]]) -> Vec<Record> {
        let one = |(i, c): (usize, &&[(f64, f64, f64)])| {
            let cells: Vec<Blob> = c
                .iter()
                .map(|&(x, y, r)| Blob {
                    area_km2: std::f64::consts::PI * r * r,
                    ..cell(x, y)
                })
                .collect();
            let round = |(b, c): (&Blob, &(f64, f64, f64))| {
                Some(Arc::new(Footprint::circle(
                    [-97.3, 35.3],
                    [b.lon, b.lat],
                    c.2,
                )))
            };
            Record {
                site: "KTLX".into(),
                time: T0 + 270 * i as i64,
                volume: format!("V{i}"),
                outlines: cells.iter().zip(c.iter()).map(round).collect(),
                cells,
                ..Default::default()
            }
        };
        scans.iter().enumerate().map(one).collect()
    }

    #[test]
    fn a_core_that_splits_in_halves_is_asked_about_and_a_chip_is_only_told() {
        let whole = |i: f64| (4.0 * i, 0.0, 6.0);
        let before: Vec<Vec<_>> = (0..3).map(|i| vec![whole(f64::from(i))]).collect();
        let with = |next: Vec<(f64, f64, f64)>| {
            let mut all: Vec<&[_]> = before.iter().map(Vec::as_slice).collect();
            all.push(&next);
            path(&drawn(&all), &[seed(0, 0., 0.)])
        };
        let p = with(vec![(12.0, 3.4, 3.2), (12.0, -3.4, 3.2)]);
        let last = p.rows.last().unwrap();
        assert_eq!((last.link, last.doubt), (Link::Unsure, Some(Doubt::Split)));
        assert_eq!((p.choices.len(), p.choices[0].cores.len()), (1, 2));
        assert_eq!(p.choices[0].cores.iter().filter(|c| c.followed).count(), 1);
        assert!(p.choices[0].cores.iter().all(|c| c.share > 0.2));

        let p = with(vec![(12.0, 0.0, 5.5), (12.0, 7.0, 1.7)]);
        let last = p.rows.last().unwrap();
        assert_eq!((last.link, last.doubt), (Link::Sure, None));
        assert!(p.choices.is_empty() && p.beside.iter().any(|b| b.what == Kin::Split));
        // Chosen by the user, it is no longer in doubt.
        let r = drawn(&[
            &[whole(0.0)],
            &[whole(1.0)],
            &[whole(2.0)],
            &[(12.0, 3.4, 3.2), (12.0, -3.4, 3.2)],
        ]);
        let p = path(&r, &[seed(0, 0., 0.), seed(3, 12.0, -3.4)]);
        let last = p.rows.last().unwrap();
        assert_eq!((last.link, last.doubt), (Link::Picked, None));
        assert!(p.choices.is_empty());
    }

    #[test]
    fn a_neighbour_does_not_take_over_a_storm_whose_core_is_elsewhere() {
        // The storm grew to the south: its middle is now a little further from where it was
        // heading than that of a small core beside it.
        let r = drawn(&[
            &[(0., 0., 7.)],
            &[(4., 0., 7.)],
            &[(8., 0., 7.)],
            &[(12., 7.4, 0.9), (12., -7.6, 12.5)],
            &[(16., 7.4, 0.9), (16., -7.6, 12.5)],
        ]);
        let p = path(&r, &[seed(0, 0., 0.)]);
        let (last, at) = (T0 + 540, T0 + 810);
        assert_eq!(p.end, End::Parted { last, at });
        assert_eq!((p.rows.len(), p.choices.len()), (3, 1));
        assert!(!p.choices[0].cores[0].followed && p.choices[0].cores[0].share > 0.3);
        // Picked in a later scan, it is not given the other storm's past either.
        let p = path(&r, &[seed(4, 16., 7.4)]);
        assert_eq!(p.rows.iter().map(|r| r.time).min(), Some(at));
        assert!(p.end == End::Followed && p.choices.is_empty());
        // By the centres alone it went on as if nothing were wrong.
        let bare: Vec<Record> = r
            .iter()
            .map(|r| Record {
                outlines: vec![],
                ..r.clone()
            })
            .collect();
        let p = path(&bare, &[seed(0, 0., 0.)]);
        assert!(p.end == End::Followed && p.rows.len() == 5);
    }

    #[test]
    fn scans_read_later_take_back_what_was_followed_into_another_core() {
        let r = drawn(&[
            &[(0., 0., 7.)],
            &[(4., 0., 7.)],
            &[(8., 0., 7.)],
            &[(12., 7.4, 0.9), (12., -7.6, 12.5)],
            &[(16., 7.4, 0.9), (16., -7.6, 12.5)],
        ]);
        let mut list = Watchlist::default();
        let id = list.add("KTLX", seed(2, 8., 0.), None).unwrap();
        let w = list.get_mut(id).unwrap();
        // From the scan it was picked in on, nothing says where it was heading.
        w.take(&path(&r[2..], &w.seeds.clone()));
        assert_eq!(w.rows.len(), 3);
        // The scans before say so: from the split on it is not this storm.
        let p = path(&r, &w.seeds.clone());
        assert!(matches!(p.end, End::Parted { .. }));
        w.take(&p);
        let times: Vec<i64> = w.rows.iter().map(|r| (r.time - T0) / 270).collect();
        assert_eq!(times, [0, 1, 2]);
    }

    #[test]
    fn a_storm_the_user_went_on_with_stays_while_the_scan_of_that_choice_is_away() {
        // Two storms side by side. The user went on with the northern one in the third scan.
        let both = |x: f64| [(x, 0.), (x, 25.)];
        let at: Vec<_> = (0..5).map(|i| both(4.0 * f64::from(i))).collect();
        let r = scans(&at.iter().map(|c| &c[..]).collect::<Vec<_>>());
        let mut list = Watchlist::default();
        let id = list.add("KTLX", seed(0, 0., 0.), None).unwrap();
        let w = list.get_mut(id).unwrap();
        w.continue_with(seed(2, 8., 25.));
        w.take(&path(&r, &w.seeds.clone()));
        let north = |w: &Watch| w.rows.iter().map(|r| r.ll[1] > 35.4).collect::<Vec<_>>();
        assert_eq!(north(w), [false, false, true, true, true]);
        let without: Vec<Record> = r.iter().filter(|r| r.time != T0 + 540).cloned().collect();
        let p = path(&without, &w.seeds.clone());
        assert_eq!(p.end, End::Gap { last: T0 + 270 });
        w.take(&p);
        assert_eq!(north(w), [false, false, true, true, true]);
    }

    #[test]
    fn a_core_as_large_running_into_it_leaves_it_in_doubt() {
        let r = drawn(&[
            &[(0., 0., 5.), (0., 14., 5.)],
            &[(4., 0., 5.), (4., 12., 5.)],
            &[(8., 0., 5.), (8., 10.5, 5.)],
            &[(12., 4., 9.5)],
        ]);
        let p = path(&r, &[seed(0, 0., 0.)]);
        let last = p.rows.last().unwrap();
        assert_eq!((last.link, last.doubt), (Link::Unsure, Some(Doubt::Merger)));
        assert!(p.beside.iter().any(|b| b.what == Kin::Joined));
    }
}

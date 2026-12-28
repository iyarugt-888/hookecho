//! The outline of a storm's core as one tilt measured it: the edges of the gates at or over a
//! threshold that touch one another, holes and all, and which of those edges face ground nothing
//! was measured over.
//!
//! Everything is on a flat map around the radar, km east and north. The gates themselves are laid
//! out from there, so their edges are exact, and between two places within a storm's reach the
//! map is off by less than a gate.

use crate::level2::BinnedSweep;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

/// How far a corner may be off the simplified outline that is moved about, km.
const COARSE_KM: f32 = 0.3;
/// Points kept inside a core, to see how much of it another one covers.
const DOTS: usize = 64;

/// One closed line; the last point is joined to the first.
#[derive(Clone, PartialEq)]
pub struct Ring {
    pub points: Vec<[f32; 2]>,
    /// Whether the edge from each point to the next faces ground that was not measured: a missing
    /// radial, a folded gate or the end of the radar's reach. The core may go on there.
    pub open: Vec<bool>,
    pub hole: bool,
}

/// Where a place lies against an outline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Near {
    /// To the nearest edge; 0 inside.
    pub km: f64,
    pub inside: bool,
    /// Not in the core, and it goes all the way round.
    pub in_hole: bool,
    /// That edge faces ground that was not measured, so the core may be nearer.
    pub open: bool,
}

/// One core in one tilt of one scan.
#[derive(Clone)]
pub struct Footprint {
    /// Tells two apart without comparing every corner.
    pub id: u64,
    pub threshold_dbz: f32,
    pub elevation_deg: f32,
    /// Longitude and latitude of the radar.
    pub radar: [f64; 2],
    /// When the first and last radial through it were scanned, Unix ms.
    pub scanned_ms: Option<(i64, i64)>,
    pub area_km2: f64,
    /// The outer line first.
    pub rings: Vec<Ring>,
    /// The share of the outline's length that faces ground not measured, 0 to 1.
    pub open_share: f64,
    /// Median correlation coefficient in it; `None` where the scan has none.
    pub cc: Option<f32>,
    coarse: Vec<Vec<[f32; 2]>>,
    dots: Vec<[f32; 2]>,
    /// West, south, east and north of it.
    bounds: [f32; 4],
}

impl PartialEq for Footprint {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl std::fmt::Debug for Footprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let corners: usize = self.rings.iter().map(|r| r.points.len()).sum();
        write!(
            f,
            "Footprint({:.0} km2, {} rings, {corners} corners, {:.0}% open)",
            self.area_km2,
            self.rings.len(),
            100.0 * self.open_share
        )
    }
}

/// `ll` on the map around `radar`.
pub fn plane(radar: [f64; 2], ll: [f64; 2]) -> [f64; 2] {
    let (lon0, lat0) = (radar[0].to_radians(), radar[1].to_radians());
    let (lon, lat) = (ll[0].to_radians(), ll[1].to_radians());
    let d = lon - lon0;
    let y = d.sin() * lat.cos();
    let x = lat0.cos() * lat.sin() - lat0.sin() * lat.cos() * d.cos();
    let h = ((lat - lat0) / 2.0).sin().powi(2) + lat0.cos() * lat.cos() * (d / 2.0).sin().powi(2);
    let km = 2.0 * EARTH_KM * h.sqrt().min(1.0).asin();
    let az = y.atan2(x);
    [km * az.sin(), km * az.cos()]
}

/// Back from the map around `radar` to longitude and latitude.
pub fn lonlat(radar: [f64; 2], p: [f64; 2]) -> [f64; 2] {
    let ad = p[0].hypot(p[1]) / EARTH_KM;
    let az = p[0].atan2(p[1]);
    let lat0 = radar[1].to_radians();
    let lat = (lat0.sin() * ad.cos() + lat0.cos() * ad.sin() * az.cos()).asin();
    let lon = (az.sin() * ad.sin() * lat0.cos()).atan2(ad.cos() - lat0.sin() * lat.sin());
    [radar[0] + lon.to_degrees(), lat.to_degrees()]
}

const EARTH_KM: f64 = 6371.0;

/// Corner `(row, gate)`: where that row and that gate both begin.
type Corner = (usize, usize);

/// The outline around `gates` (`row * gate_count + gate`), all of them one piece side by side.
/// `cc` is the same tilt's correlation coefficient.
pub fn trace(
    s: &BinnedSweep,
    gates: &[u32],
    threshold_dbz: f32,
    cc: Option<&BinnedSweep>,
) -> Option<Footprint> {
    let (rows, count) = (s.az_bins, s.gate_count);
    if gates.is_empty() || rows < 8 {
        return None;
    }
    let mut mine = gates.to_vec();
    mine.sort_unstable();
    let has = |row: usize, g: usize| mine.binary_search(&((row * count + g) as u32)).is_ok();
    // Nothing is known of what is there.
    let unknown = |row: usize, g: usize| {
        s.data[row * count + g] == 1 || s.bin_time_ms.get(row).copied() == Some(0)
    };
    // Every side with no gate of the core across it, walked with the core on its right.
    let mut from: HashMap<Corner, Vec<(Corner, bool)>> = HashMap::new();
    for &i in &mine {
        let (row, g) = (i as usize / count, i as usize % count);
        let (next, before) = ((row + 1) % rows, (row + rows - 1) % rows);
        let mut side = |a: Corner, b: Corner, open: bool| {
            from.entry(a).or_default().push((b, open));
        };
        if g + 1 == count || !has(row, g + 1) {
            let open = g + 1 == count || unknown(row, g + 1);
            side((row, g + 1), (next, g + 1), open);
        }
        if !has(next, g) {
            side((next, g + 1), (next, g), unknown(next, g));
        }
        if g == 0 || !has(row, g - 1) {
            side((next, g), (row, g), g == 0 || unknown(row, g - 1));
        }
        if !has(before, g) {
            side((row, g), (row, g + 1), unknown(before, g));
        }
    }
    let step = std::f64::consts::TAU / rows as f64;
    // A gate's range is that of its middle.
    let first = f64::from(s.first_gate_km) - 0.5 * f64::from(s.gate_interval_km);
    let at = |(row, g): Corner| {
        let r = (first + g as f64 * f64::from(s.gate_interval_km)).max(0.0);
        let az = row as f64 * step;
        [(r * az.sin()) as f32, (r * az.cos()) as f32]
    };
    let mut starts: Vec<Corner> = from.keys().copied().collect();
    // From corners passed once first, so that a line touching itself is still walked whole.
    starts.sort_unstable_by_key(|c| (from[c].len(), *c));
    let mut rings = Vec::new();
    for start in starts {
        while from.get(&start).is_some_and(|v| !v.is_empty()) {
            let (mut here, mut way): (Corner, Option<(i64, i64)>) = (start, None);
            let mut walked: Vec<(Corner, bool)> = Vec::new();
            while let Some(out) = from.get_mut(&here).filter(|v| !v.is_empty()) {
                let turn = |to: Corner| {
                    let d = (to.0 as i64 - here.0 as i64, to.1 as i64 - here.1 as i64);
                    let row = if d.0.abs() > 1 { -d.0.signum() } else { d.0 };
                    (row, d.1)
                };
                // Where two gates touch by a corner only, turn right: that stays on this one.
                let k = match way {
                    Some(w) if out.len() > 1 => {
                        let right = |o: &(Corner, bool)| {
                            let n = turn(o.0);
                            w.1 * n.0 - w.0 * n.1
                        };
                        (0..out.len()).max_by_key(|&k| right(&out[k])).unwrap_or(0)
                    }
                    _ => 0,
                };
                let (to, open) = out.swap_remove(k);
                way = Some(turn(to));
                walked.push((here, open));
                here = to;
                if here == start {
                    break;
                }
            }
            rings.push(ring(&walked, &at));
        }
    }
    let largest = |r: &Ring| twice_area(&r.points).abs();
    rings.sort_by(|a, b| largest(b).total_cmp(&largest(a)));
    for (i, r) in rings.iter_mut().enumerate() {
        r.hole = i > 0;
    }
    let (mut long, mut open) = (0.0, 0.0);
    for r in &rings {
        for (i, is) in r.open.iter().enumerate() {
            let (a, b) = (r.points[i], r.points[(i + 1) % r.points.len()]);
            let km = f64::from((a[0] - b[0]).hypot(a[1] - b[1]));
            long += km;
            open += if *is { km } else { 0.0 };
        }
    }
    let area = |i: u32| {
        let g = f64::from(i % count as u32);
        (f64::from(s.first_gate_km) + g * f64::from(s.gate_interval_km))
            * step
            * f64::from(s.gate_interval_km)
    };
    let area_km2: f64 = mine.iter().map(|&i| area(i)).sum();
    // Middles of gates, spread evenly over the ground covered.
    let mut dots = Vec::with_capacity(DOTS);
    let mut sum = 0.0;
    for &i in &mine {
        sum += area(i);
        if sum >= (dots.len() as f64 + 0.5) * area_km2 / DOTS as f64 && dots.len() < DOTS {
            let (row, g) = (i as usize / count, i as usize % count);
            let r = f64::from(s.first_gate_km) + g as f64 * f64::from(s.gate_interval_km);
            let az = (row as f64 + 0.5) * step;
            dots.push([(r * az.sin()) as f32, (r * az.cos()) as f32]);
        }
    }
    let times = mine.iter().filter_map(|&i| {
        let t = s.bin_time_ms.get(i as usize / count).copied();
        t.filter(|t| *t != 0)
    });
    let scanned_ms = times.fold(None, |m: Option<(i64, i64)>, t| {
        Some(m.map_or((t, t), |(a, b)| (a.min(t), b.max(t))))
    });
    static NEXT: AtomicU64 = AtomicU64::new(1);
    Some(Footprint {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        threshold_dbz,
        elevation_deg: s.elevation_deg,
        radar: [f64::from(s.radar_lon), f64::from(s.radar_lat)],
        scanned_ms,
        area_km2,
        open_share: open / f64::max(long, 1e-9),
        cc: cc.and_then(|c| median(c, &dots)),
        coarse: rings.iter().map(|r| coarse(&r.points)).collect(),
        bounds: bounds(&rings[0].points),
        rings,
        dots,
    })
}

/// The corners walked as a line, those along one radial left out.
fn ring(walked: &[(Corner, bool)], at: &dyn Fn(Corner) -> [f32; 2]) -> Ring {
    let n = walked.len();
    let straight = |i: usize| {
        let (before, here, next) = (walked[(i + n - 1) % n], walked[i], walked[(i + 1) % n]);
        before.0 .0 == here.0 .0 && here.0 .0 == next.0 .0 && before.1 == here.1
    };
    let kept: Vec<usize> = (0..n).filter(|&i| !straight(i)).collect();
    Ring {
        points: kept.iter().map(|&i| at(walked[i].0)).collect(),
        open: kept.iter().map(|&i| walked[i].1).collect(),
        hole: false,
    }
}

fn bounds(p: &[[f32; 2]]) -> [f32; 4] {
    p.iter()
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, q| {
            [
                b[0].min(q[0]),
                b[1].min(q[1]),
                b[2].max(q[0]),
                b[3].max(q[1]),
            ]
        })
}

fn twice_area(p: &[[f32; 2]]) -> f64 {
    let cross = |i: usize| {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        f64::from(a[0]) * f64::from(b[1]) - f64::from(b[0]) * f64::from(a[1])
    };
    (0..p.len()).map(cross).sum()
}

fn median(cc: &BinnedSweep, dots: &[[f32; 2]]) -> Option<f32> {
    let mut v: Vec<f32> = dots
        .iter()
        .filter_map(|d| {
            let az = f64::from(d[0]).atan2(f64::from(d[1])).to_degrees();
            let ground = f64::from(d[0].hypot(d[1]));
            match crate::columns::beam_of(cc, ground, az.rem_euclid(360.0))?
                .0
                .gate
            {
                crate::columns::Gate::Value(v) => Some(v),
                _ => None,
            }
        })
        .collect();
    if v.len() * 2 < dots.len() {
        return None;
    }
    v.sort_by(f32::total_cmp);
    Some(v[v.len() / 2])
}

/// Fewer corners, none of the rest further than [`COARSE_KM`] off the line.
fn coarse(p: &[[f32; 2]]) -> Vec<[f32; 2]> {
    if p.len() <= 8 {
        return p.to_vec();
    }
    let off = |q: [f32; 2], a: [f32; 2], b: [f32; 2]| to_edge(q, a, b).0;
    // A closed line has no ends: cut it at the first corner and the one furthest from it.
    let far = |i: &usize| (p[*i][0] - p[0][0]).hypot(p[*i][1] - p[0][1]);
    let half = (1..p.len())
        .max_by(|a, b| far(a).total_cmp(&far(b)))
        .unwrap_or(1);
    let mut keep = vec![false; p.len() + 1];
    (keep[0], keep[half]) = (true, true);
    let mut todo = vec![(0, half), (half, p.len())];
    while let Some((a, b)) = todo.pop() {
        let (pa, pb) = (p[a], p[b % p.len()]);
        let worst = (a + 1..b)
            .map(|i| (off(p[i], pa, pb), i))
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((d, i)) = worst.filter(|w| w.0 > COARSE_KM) {
            debug_assert!(d > 0.0);
            keep[i] = true;
            todo.extend([(a, i), (i, b)]);
        }
    }
    let out: Vec<_> = (0..p.len()).filter(|&i| keep[i]).map(|i| p[i]).collect();
    if out.len() < 3 {
        p.to_vec()
    } else {
        out
    }
}

/// From `q` to the edge `a`-`b`, and how far along it.
fn to_edge(q: [f32; 2], a: [f32; 2], b: [f32; 2]) -> (f32, f32) {
    let (d, e) = ([b[0] - a[0], b[1] - a[1]], [q[0] - a[0], q[1] - a[1]]);
    let long = d[0] * d[0] + d[1] * d[1];
    let f = if long > 0.0 {
        ((e[0] * d[0] + e[1] * d[1]) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((e[0] - f * d[0]).hypot(e[1] - f * d[1]), f)
}

fn edges(p: &[[f32; 2]]) -> impl Iterator<Item = ([f32; 2], [f32; 2])> + '_ {
    (0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()]))
}

fn within(p: &[[f32; 2]], q: [f32; 2]) -> bool {
    let crosses = |(a, b): ([f32; 2], [f32; 2])| {
        (a[1] > q[1]) != (b[1] > q[1])
            && q[0] < (b[0] - a[0]) * (q[1] - a[1]) / (b[1] - a[1]) + a[0]
    };
    edges(p).filter(|e| crosses(*e)).count() % 2 == 1
}

fn small(p: [f64; 2]) -> [f32; 2] {
    p.map(|x| x as f32)
}

impl Footprint {
    /// A round one, for a storm of which only the size is known.
    pub fn circle(radar: [f64; 2], centre: [f64; 2], radius_km: f64) -> Self {
        let c = plane(radar, centre);
        let on = |i: usize| {
            let a = i as f64 / 72.0 * std::f64::consts::TAU;
            small([c[0] + radius_km * a.sin(), c[1] + radius_km * a.cos()])
        };
        let points: Vec<_> = (0..72).map(on).collect();
        // Turned by the golden angle each time, they lie evenly.
        let dot = |i: usize| {
            let r = radius_km * ((i as f64 + 0.5) / DOTS as f64).sqrt();
            let a = i as f64 * 2.399_963;
            small([c[0] + r * a.sin(), c[1] + r * a.cos()])
        };
        Self {
            id: 0,
            threshold_dbz: 0.0,
            elevation_deg: 0.0,
            radar,
            scanned_ms: None,
            area_km2: std::f64::consts::PI * radius_km * radius_km,
            open_share: 0.0,
            cc: None,
            coarse: vec![points.clone()],
            bounds: bounds(&points),
            dots: (0..DOTS).map(dot).collect(),
            rings: vec![Ring {
                open: vec![false; points.len()],
                points,
                hole: false,
            }],
        }
    }

    pub fn holes(&self) -> usize {
        self.rings.len() - 1
    }

    pub fn plane(&self, ll: [f64; 2]) -> [f64; 2] {
        plane(self.radar, ll)
    }

    pub fn lonlat(&self, p: [f32; 2]) -> [f64; 2] {
        lonlat(self.radar, p.map(f64::from))
    }

    /// Where `p`, on the radar's map, lies against it as measured.
    pub fn near(&self, p: [f64; 2]) -> Near {
        let q = small(p);
        let around = within(&self.rings[0].points, q);
        let in_hole = around && self.rings[1..].iter().any(|r| within(&r.points, q));
        let inside = around && !in_hole;
        let mut best = (f32::MAX, false);
        for r in &self.rings {
            for (i, (a, b)) in edges(&r.points).enumerate() {
                let km = to_edge(q, a, b).0;
                if km < best.0 {
                    best = (km, r.open[i]);
                }
            }
        }
        Near {
            km: if inside { 0.0 } else { f64::from(best.0) },
            inside,
            in_hole,
            open: best.1,
        }
    }

    /// From `p` to the simplified outline, 0 inside.
    pub fn distance(&self, p: [f64; 2]) -> f64 {
        let q = small(p);
        if self.covers(q) {
            return 0.0;
        }
        let all = self.coarse.iter().flat_map(|r| edges(r));
        let km = all
            .map(|(a, b)| to_edge(q, a, b).0)
            .fold(f32::MAX, f32::min);
        f64::from(km)
    }

    fn covers(&self, q: [f32; 2]) -> bool {
        let [w, s, e, n] = self.bounds;
        if q[0] < w || q[0] > e || q[1] < s || q[1] > n {
            return false;
        }
        self.coarse.iter().filter(|r| within(r, q)).count() % 2 == 1
    }

    /// The core moving by `way` (km an hour) for `hours`, seen from `p`: when it first touches it,
    /// and how near it comes and when.
    pub fn sweep(&self, p: [f64; 2], way: [f64; 2], hours: f64) -> (Option<f64>, f64, f64) {
        if self.covers(small(p)) {
            return (Some(0.0), 0.0, 0.0);
        }
        // The place goes the other way past a core that stands still.
        let go = [-way[0] * hours, -way[1] * hours];
        let (a, z) = (small(p), small([p[0] + go[0], p[1] + go[1]]));
        let mut touch = f64::MAX;
        let mut near = (f32::MAX, 0.0f32);
        for (b, c) in self.coarse.iter().flat_map(|r| edges(r)) {
            if let Some(f) = crossing(a, z, b, c) {
                touch = touch.min(f64::from(f));
            }
            for (km, f) in [
                (to_edge(a, b, c).0, 0.0),
                (to_edge(z, b, c).0, 1.0),
                to_edge(b, a, z),
                to_edge(c, a, z),
            ] {
                if km < near.0 {
                    near = (km, f);
                }
            }
        }
        if touch <= 1.0 {
            return (Some(touch * hours), 0.0, touch * hours);
        }
        (None, f64::from(near.0), f64::from(near.1) * hours)
    }

    /// How much of it `other` covers once this one has moved by `shift` km, 0 to 1.
    pub fn covered_by(&self, other: &Footprint, shift: [f64; 2]) -> f64 {
        let s = small(shift);
        let on = |d: &&[f32; 2]| other.covers([d[0] + s[0], d[1] + s[1]]);
        self.dots.iter().filter(on).count() as f64 / self.dots.len().max(1) as f64
    }

    /// The simplified outline's lines, the outer one first.
    pub fn simple(&self) -> &[Vec<[f32; 2]>] {
        &self.coarse
    }

    /// Bytes it takes.
    pub fn bytes(&self) -> usize {
        let rings: usize = self.rings.iter().map(|r| r.points.len() * 9).sum();
        rings + (self.coarse.iter().map(Vec::len).sum::<usize>() + self.dots.len()) * 8
    }
}

/// How far along `a`-`z` the edge `b`-`c` crosses it.
fn crossing(a: [f32; 2], z: [f32; 2], b: [f32; 2], c: [f32; 2]) -> Option<f32> {
    let (d, e) = ([z[0] - a[0], z[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
    let across = d[0] * e[1] - d[1] * e[0];
    if across == 0.0 {
        return None;
    }
    let o = [b[0] - a[0], b[1] - a[1]];
    let f = (o[0] * e[1] - o[1] * e[0]) / across;
    let g = (o[0] * d[1] - o[1] * d[0]) / across;
    ((0.0..=1.0).contains(&f) && (0.0..=1.0).contains(&g)).then_some(f)
}

/// The smallest shape without dents around `points`, as one line.
pub fn hull(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points;
    }
    let left = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.0
    };
    let half = |points: &mut dyn Iterator<Item = [f64; 2]>| {
        let mut out: Vec<[f64; 2]> = Vec::new();
        for p in points {
            while out.len() > 1 && !left(out[out.len() - 2], out[out.len() - 1], p) {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut out = half(&mut points.iter().copied());
    out.extend(half(&mut points.iter().rev().copied()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::celltrack::find_cores;
    use crate::level2::Moment;

    /// 360 rows of 100 gates, 1 km apart, all 20 dBZ but where `on` says.
    fn sweep(on: impl Fn(usize, usize) -> bool) -> BinnedSweep {
        let mut data = vec![0u8; 360 * 100];
        for row in 0..360 {
            for g in 0..100 {
                if on(row, g) {
                    data[row * 100 + g] = 202; // 50 dBZ
                }
            }
        }
        BinnedSweep {
            moment: Moment::Reflectivity,
            az_bins: 360,
            gate_count: 100,
            data,
            first_gate_km: 0.5,
            gate_interval_km: 1.0,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min: 0.0,
            value_max: 63.25,
            bin_time_ms: vec![1_000; 360],
            ..Default::default()
        }
    }

    fn only(s: &BinnedSweep) -> Footprint {
        let mut all = find_cores(s, 45.0, None);
        assert_eq!(all.len(), 1);
        all.remove(0).1.unwrap()
    }

    /// A point at this azimuth and range.
    fn at(az: f64, r: f64) -> [f64; 2] {
        let a = az.to_radians();
        [r * a.sin(), r * a.cos()]
    }

    #[test]
    fn the_outline_is_the_gates_own_edge() {
        // 40 to 50 km out, 85 to 95 degrees.
        let f = only(&sweep(|r, g| {
            (85..95).contains(&r) && (40..50).contains(&g)
        }));
        assert_eq!((f.rings.len(), f.open_share), (1, 0.0));
        let traced = twice_area(&f.rings[0].points).abs() / 2.0;
        assert!((traced - f.area_km2).abs() < 0.1, "{traced} {}", f.area_km2);
        assert!((f.area_km2 - 78.5).abs() < 0.2);
        let n = f.near(at(90.0, 45.0));
        assert!(n.inside && n.km == 0.0);
        assert!((f.near(at(90.0, 60.0)).km - 10.0).abs() < 0.02);
        assert!((f.near(at(90.0, 30.0)).km - 10.0).abs() < 0.02);
        assert!((f.distance(at(90.0, 60.0)) - 10.0).abs() < 0.35);
    }

    #[test]
    fn a_hole_stays_a_hole_and_the_north_is_no_seam() {
        let f = only(&sweep(|r, g| {
            let r = (r + 180) % 360;
            (170..190).contains(&r)
                && (40..60).contains(&g)
                && !((176..184).contains(&r) && (46..54).contains(&g))
        }));
        assert_eq!((f.rings.len(), f.holes()), (2, 1));
        let n = f.near(at(0.0, 50.0));
        assert!(!n.inside && n.in_hole && n.km > 3.0 && n.km < 4.1, "{n:?}");
        assert!(f.near(at(0.0, 43.0)).inside);
        assert!(f.distance(at(0.0, 50.0)) > 2.7);
        // All the way round the radar: what is within is a hole of it.
        let f = only(&sweep(|_, g| (20..30).contains(&g)));
        assert_eq!(f.holes(), 1);
        assert!(f.near([0.0, 0.0]).in_hole && f.near(at(200.0, 25.0)).inside);
    }

    #[test]
    fn gates_that_touch_by_a_corner_are_not_one_line() {
        // Two blocks side by side joined at the far end, touching by a corner nearer in.
        let f = only(&sweep(|r, g| {
            (80..90).contains(&r) && (40..50).contains(&g)
                || (90..100).contains(&r) && (50..60).contains(&g)
                || (85..95).contains(&r) && (58..60).contains(&g)
                || (85..87).contains(&r) && (50..58).contains(&g)
        }));
        // The gap between opens to the outside through that corner, so it is no hole.
        assert_eq!(f.rings.len(), 1);
        let traced = twice_area(&f.rings[0].points).abs() / 2.0;
        assert!((traced - f.area_km2).abs() < 0.2, "{traced}");
        assert!(!f.near(at(88.0, 54.0)).inside && f.near(at(86.0, 54.0)).inside);
    }

    #[test]
    fn an_edge_on_ground_not_measured_is_open() {
        let mut s = sweep(|r, g| (85..95).contains(&r) && (40..50).contains(&g));
        s.bin_time_ms[95..100].fill(0);
        let f = only(&s);
        // One of two radial sides: 10 km of about 35.
        assert!((f.open_share - 0.28).abs() < 0.02, "{}", f.open_share);
        assert!(f.near(at(97.0, 45.0)).open && !f.near(at(80.0, 45.0)).open);
        s.data[90 * 100 + 50] = 1; // folded
        assert!(only(&s).near(at(90.5, 50.6)).open);
        // The end of the radar's reach.
        let f = only(&sweep(|r, g| (85..95).contains(&r) && g >= 90));
        assert!(f.near(at(90.0, 105.0)).open);
    }

    #[test]
    fn a_moving_core_touches_where_its_shape_does() {
        // 20 degrees wide at 50 km and 2 km deep: 17 km north to south, 2 across.
        let f = only(&sweep(|r, g| {
            (80..100).contains(&r) && (50..52).contains(&g)
        }));
        let east = [60.0, 0.0];
        let (touch, km, _) = f.sweep(at(90.0, 82.0), east, 2.0);
        assert!((touch.unwrap() - 0.5).abs() < 0.01 && km == 0.0);
        // As a circle of its area it would pass this one by.
        let north = [75.0, 7.0];
        assert!(f.sweep(north, east, 2.0).0.is_some());
        let r = (f.area_km2 / std::f64::consts::PI).sqrt();
        let round = Footprint::circle(f.radar, lonlat(f.radar, at(90.0, 51.0)), r);
        let (touch, km, _) = round.sweep(north, east, 2.0);
        assert!(touch.is_none() && km > 3.0, "{km}");
        let (touch, km, when) = f.sweep([110.0, 20.0], east, 2.0);
        assert!(
            touch.is_none() && (km - 11.3).abs() < 0.5 && when > 0.9,
            "{km} {when}"
        );
        assert_eq!(f.sweep(at(90.0, 51.0), east, 2.0).0, Some(0.0));
    }

    #[test]
    fn how_much_one_covers_another() {
        let f = |r0: usize, g0: usize| {
            only(&sweep(|r, g| {
                (r0..r0 + 10).contains(&r) && (g0..g0 + 10).contains(&g)
            }))
        };
        let (a, b) = (f(85, 40), f(85, 50));
        assert_eq!(a.covered_by(&b, [0.0, 0.0]), 0.0);
        assert!(a.covered_by(&b, [10.0, 0.0]) > 0.95);
        let half = a.covered_by(&b, [5.0, 0.0]);
        assert!((half - 0.5).abs() < 0.1, "{half}");
        let round = lonlat(a.radar, [30.0, -40.0]);
        let back = plane(a.radar, round);
        assert!((back[0] - 30.0).abs() < 1e-6 && (back[1] + 40.0).abs() < 1e-6);
    }

    #[test]
    fn a_hull_goes_round_everything() {
        let h = hull(vec![
            [0.0, 0.0],
            [2.0, 0.0],
            [1.0, 0.5],
            [2.0, 2.0],
            [0.0, 2.0],
            [1.0, 1.0],
        ]);
        assert_eq!(h.len(), 4);
    }
}

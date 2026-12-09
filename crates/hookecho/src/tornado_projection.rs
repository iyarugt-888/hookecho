//! Where a tornado is heading: a projected path from its recent motion, with a cone that widens
//! with how steady that motion has been, arrival times at places ahead of it, and a check of the
//! projections that earlier scans would have made against where it then went.
//!
//! The motion is a weighted least-squares fit of position against time over the tornado's last
//! few detections (the newest weighted most), which steadies the scan-to-scan jitter of a
//! detection's position without lagging a turn by much. The cone's half-width starts at the
//! detection's own uncertainty and opens at the spread of the recent legs' headings; the arrival
//! window at a place comes from the spread of their speeds. It is a persistence projection: it
//! knows nothing of the storm's environment, and says so where it is shown.

use crate::tornado_history::{Point, Track};
use chrono::{DateTime, Duration, Utc};

/// The lead times offered, minutes.
pub const HORIZONS: [u32; 4] = [15, 30, 45, 60];
/// Most detections the motion is fitted to...
const MAX_BASIS: usize = 6;
/// ...and none older than this before the newest (s).
const BASIS_WINDOW_S: i64 = 30 * 60;
/// Recent detections lose half their weight in the fit for each this many minutes of age.
const HALF_LIFE_MIN: f64 = 10.0;
/// Fastest motion a projection will use (m/s): faster is a bad association, not a tornado.
const MAX_SPEED_MS: f64 = 35.0;
/// Slower than this (m/s) the tornado is taken as nearly stationary: its heading means nothing.
const STATIONARY_MS: f64 = 2.0;
/// The cone's half-width at the start (km): where a detection puts a tornado, give or take.
const START_KM: f64 = 1.5;
/// The heading spread used with only two detections, and the bounds on it (degrees).
const TWO_POINT_SPREAD: f64 = 25.0;
const MIN_SPREAD: f64 = 8.0;
const MAX_SPREAD: f64 = 40.0;

/// A projection from one scan.
#[derive(Debug, Clone, PartialEq)]
pub struct Projection {
    /// The scan it is made from, and where the tornado was in it.
    pub from: DateTime<Utc>,
    pub origin: [f64; 2],
    /// Heading toward (degrees clockwise from north) and speed (m/s).
    pub heading_deg: f64,
    pub speed_ms: f64,
    /// One standard deviation of the recent legs' headings (degrees) and speeds (m/s).
    pub heading_sd_deg: f64,
    pub speed_sd_ms: f64,
    /// How many detections the motion was fitted to.
    pub basis: usize,
    /// How far ahead it goes, minutes.
    pub minutes: f64,
}

/// When a projection reaches a place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arrival {
    /// Minutes after the projection's scan when the centreline passes closest, and the window
    /// the speed spread gives (earliest, latest).
    pub minutes: f64,
    pub early: f64,
    pub late: f64,
    /// How far the centreline passes from the place (km), and on which side: positive with the
    /// place to the right of the path.
    pub cross_km: f64,
    /// Whether the place is inside the cone.
    pub in_cone: bool,
}

/// A local flat plane around `origin`, km east and north. Fine for the tens of km a projection
/// covers.
fn plane(origin: [f64; 2]) -> impl Fn([f64; 2]) -> (f64, f64) {
    let kx = 111.32 * origin[1].to_radians().cos();
    move |p| ((p[0] - origin[0]) * kx, (p[1] - origin[1]) * 111.32)
}

fn wrap(deg: f64) -> f64 {
    (deg + 540.0).rem_euclid(360.0) - 180.0
}

impl Projection {
    pub fn stationary(&self) -> bool {
        self.speed_ms < STATIONARY_MS
    }

    /// Km per minute along the path.
    fn km_per_min(&self) -> f64 {
        self.speed_ms * 0.06
    }

    /// Where the centreline is `minutes` after the scan.
    pub fn at(&self, minutes: f64) -> [f64; 2] {
        crate::geo::destination_point(self.origin, self.heading_deg, self.km_per_min() * minutes)
    }

    /// The time `minutes` after the scan.
    pub fn time_at(&self, minutes: f64) -> DateTime<Utc> {
        self.from + Duration::seconds((minutes * 60.0).round() as i64)
    }

    /// The cone's half-width (km) `minutes` after the scan: the start's uncertainty, then the
    /// heading spread over the distance gone and the speed spread, together.
    pub fn half_width_km(&self, minutes: f64) -> f64 {
        let along = self.km_per_min() * minutes;
        let heading = along * self.heading_sd_deg.to_radians().tan();
        let speed = self.speed_sd_ms * 0.06 * minutes;
        START_KM + heading.hypot(speed)
    }

    /// The cone as a closed `[lon, lat]` ring: the left edge out, an arc round the far end, the
    /// right edge back, and an arc round the start. A nearly stationary tornado's is a circle.
    pub fn cone(&self) -> Vec<[f64; 2]> {
        let steps = (self.minutes / 2.5).ceil().max(2.0) as usize;
        let mut ring = Vec::new();
        if self.stationary() {
            let r = self.half_width_km(self.minutes);
            for k in 0..=36 {
                ring.push(crate::geo::destination_point(
                    self.origin,
                    k as f64 * 10.0,
                    r,
                ));
            }
            return ring;
        }
        let h = self.heading_deg;
        let m_at = |k: usize| self.minutes * k as f64 / steps as f64;
        for k in 0..=steps {
            let m = m_at(k);
            ring.push(crate::geo::destination_point(
                self.at(m),
                h - 90.0,
                self.half_width_km(m),
            ));
        }
        let end = self.at(self.minutes);
        let r = self.half_width_km(self.minutes);
        for a in 1..12 {
            ring.push(crate::geo::destination_point(
                end,
                h - 90.0 + a as f64 * 15.0,
                r,
            ));
        }
        for k in (0..=steps).rev() {
            let m = m_at(k);
            ring.push(crate::geo::destination_point(
                self.at(m),
                h + 90.0,
                self.half_width_km(m),
            ));
        }
        for a in 1..12 {
            ring.push(crate::geo::destination_point(
                self.origin,
                h + 90.0 + a as f64 * 15.0,
                START_KM,
            ));
        }
        ring.push(ring[0]);
        ring
    }

    /// When the projection reaches `place`: `None` behind it, beyond its lead time, or when the
    /// tornado is nearly stationary.
    pub fn arrival(&self, place: [f64; 2]) -> Option<Arrival> {
        if self.stationary() {
            return None;
        }
        let (x, y) = plane(self.origin)(place);
        let (ux, uy) = (
            self.heading_deg.to_radians().sin(),
            self.heading_deg.to_radians().cos(),
        );
        let along = x * ux + y * uy;
        // Positive to the right of the heading.
        let cross = x * uy - y * ux;
        let v = self.km_per_min();
        let minutes = along / v;
        if !(0.0..=self.minutes).contains(&minutes) {
            return None;
        }
        let spread = (self.speed_sd_ms * 0.06).min(v * 0.8);
        Some(Arrival {
            minutes,
            early: along / (v + spread),
            late: along / (v - spread),
            cross_km: cross,
            in_cone: cross.abs() <= self.half_width_km(minutes),
        })
    }
}

/// The projection from the scan at or before `time`: the tornado's motion over its detections up
/// to then. `None` with fewer than two detections in reach of each other.
pub fn project(track: &Track, time: DateTime<Utc>, minutes: f64) -> Option<Projection> {
    let upto: Vec<&Point> = track.points.iter().filter(|p| p.time <= time).collect();
    let newest = *upto.last()?;
    let mut basis: Vec<&Point> = upto
        .into_iter()
        .rev()
        .take_while(|p| (newest.time - p.time).num_seconds() <= BASIS_WINDOW_S)
        .take(MAX_BASIS)
        .collect();
    basis.reverse();
    if basis.len() < 2 || (newest.time - basis[0].time).num_seconds() < 120 {
        return None;
    }
    let origin = [newest.lon, newest.lat];
    let to_km = plane(origin);
    // (age before the newest in minutes, x, y, weight)
    let obs: Vec<(f64, f64, f64, f64)> = basis
        .iter()
        .map(|p| {
            let t = (p.time - newest.time).num_seconds() as f64 / 60.0;
            let (x, y) = to_km([p.lon, p.lat]);
            (t, x, y, 0.5f64.powf(-t / HALF_LIFE_MIN))
        })
        .collect();
    let w: f64 = obs.iter().map(|o| o.3).sum();
    let tbar = obs.iter().map(|o| o.0 * o.3).sum::<f64>() / w;
    let xbar = obs.iter().map(|o| o.1 * o.3).sum::<f64>() / w;
    let ybar = obs.iter().map(|o| o.2 * o.3).sum::<f64>() / w;
    let stt: f64 = obs.iter().map(|o| o.3 * (o.0 - tbar).powi(2)).sum();
    let vx = obs
        .iter()
        .map(|o| o.3 * (o.0 - tbar) * (o.1 - xbar))
        .sum::<f64>()
        / stt;
    let vy = obs
        .iter()
        .map(|o| o.3 * (o.0 - tbar) * (o.2 - ybar))
        .sum::<f64>()
        / stt;
    // km/min to m/s.
    let mut speed_ms = vx.hypot(vy) / 0.06;
    let heading_deg = vx.atan2(vy).to_degrees().rem_euclid(360.0);
    speed_ms = speed_ms.min(MAX_SPEED_MS);
    // The legs' spread about the fitted motion, newer legs counting more.
    let legs: Vec<(f64, f64, f64)> = obs
        .windows(2)
        .filter_map(|o| {
            let dt = o[1].0 - o[0].0;
            (dt > 0.0).then(|| {
                let (dx, dy) = (o[1].1 - o[0].1, o[1].2 - o[0].2);
                (dx.atan2(dy).to_degrees(), dx.hypot(dy) / dt / 0.06, o[1].3)
            })
        })
        .collect();
    let lw: f64 = legs.iter().map(|l| l.2).sum();
    let rms = |f: &dyn Fn(&(f64, f64, f64)) -> f64| {
        (legs.iter().map(|l| l.2 * f(l).powi(2)).sum::<f64>() / lw.max(1e-9)).sqrt()
    };
    let heading_sd_deg = if speed_ms < STATIONARY_MS {
        MAX_SPREAD
    } else if legs.len() < 2 {
        TWO_POINT_SPREAD
    } else {
        rms(&|l| wrap(l.0 - heading_deg)).clamp(MIN_SPREAD, MAX_SPREAD)
    };
    let speed_sd_ms = if legs.len() < 2 {
        (speed_ms * 0.3).max(2.0)
    } else {
        rms(&|l| l.1 - speed_ms).max(speed_ms * 0.15).max(1.5)
    };
    Some(Projection {
        from: newest.time,
        origin,
        heading_deg,
        speed_ms,
        heading_sd_deg,
        speed_sd_ms,
        basis: basis.len(),
        minutes,
    })
}

/// A place ahead of a projection: a saved marker or a town.
#[derive(Debug, Clone, PartialEq)]
pub struct Ahead {
    pub name: String,
    /// A town's 2020 population; `None` for a marker.
    pub population: Option<u64>,
    /// Where it is drawn: a marker's position, a town's centre.
    pub at: [f64; 2],
    pub arrival: Arrival,
}

/// How far to the side of the cone (km) a saved marker may be and still be listed.
const MARKER_REACH_KM: f64 = 15.0;

/// A town's name without the Census's kind suffix: "Moore city" is Moore.
pub fn town_name(name: &str) -> &str {
    ["city", "town", "village", "borough", "CDP"]
        .iter()
        .find_map(|k| name.strip_suffix(&format!(" {k}")))
        .unwrap_or(name)
}

/// The places a projection reaches within its lead time: the saved markers in or near its cone,
/// and the towns (looked up in its cone). A town counts from where the cone first reaches its
/// limits, so a large town is reached at its edge, not its centre. Those inside the cone first,
/// then soonest first.
pub fn ahead(
    p: &Projection,
    markers: &[(String, [f64; 2])],
    towns: &[wxdata::census::Place],
) -> Vec<Ahead> {
    let mut out: Vec<Ahead> = markers
        .iter()
        .filter_map(|(name, at)| {
            let a = p.arrival(*at)?;
            (a.cross_km.abs() <= p.half_width_km(a.minutes) + MARKER_REACH_KM).then(|| Ahead {
                name: name.clone(),
                population: None,
                at: *at,
                arrival: a,
            })
        })
        .collect();
    for t in towns {
        let centre = [t.lon, t.lat];
        let arrivals: Vec<Arrival> = std::iter::once(centre)
            .chain(t.boundary.iter().copied())
            .filter_map(|q| p.arrival(q))
            .collect();
        let entry = arrivals
            .iter()
            .filter(|a| a.in_cone)
            .min_by(|a, b| a.minutes.total_cmp(&b.minutes))
            .or_else(|| {
                arrivals
                    .iter()
                    .min_by(|a, b| a.cross_km.abs().total_cmp(&b.cross_km.abs()))
            });
        if let Some(a) = entry {
            out.push(Ahead {
                name: town_name(&t.name).to_string(),
                population: Some(t.population),
                at: centre,
                arrival: *a,
            });
        }
    }
    out.sort_by(|a, b| {
        b.arrival
            .in_cone
            .cmp(&a.arrival.in_cone)
            .then(a.arrival.minutes.total_cmp(&b.arrival.minutes))
    });
    out
}

/// One earlier projection checked against where the tornado went.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Check {
    pub made_at: DateTime<Utc>,
    pub at: DateTime<Utc>,
    pub lead_min: f64,
    pub error_km: f64,
    pub in_cone: bool,
}

/// Every projection the track's scans would have made, checked at each later detection within
/// `minutes` of it.
pub fn hindcast(track: &Track, minutes: f64) -> Vec<Check> {
    let mut out = Vec::new();
    for p in &track.points {
        let Some(proj) = project(track, p.time, minutes) else {
            continue;
        };
        for later in track.points.iter().filter(|q| q.time > p.time) {
            let lead = (later.time - p.time).num_seconds() as f64 / 60.0;
            if lead > minutes {
                break;
            }
            let at = proj.at(lead);
            let error_km = crate::geo::great_circle(at, [later.lon, later.lat]).0;
            out.push(Check {
                made_at: p.time,
                at: later.time,
                lead_min: lead,
                error_km,
                in_cone: error_km <= proj.half_width_km(lead),
            });
        }
    }
    out
}

/// Checks summed up over a band of lead times: how many, the mean miss (km), and the share that
/// landed inside the cone.
pub fn skill(checks: &[Check], lead: std::ops::Range<f64>) -> Option<(usize, f64, f64)> {
    let band: Vec<&Check> = checks
        .iter()
        .filter(|c| lead.contains(&c.lead_min))
        .collect();
    (!band.is_empty()).then(|| {
        let n = band.len();
        (
            n,
            band.iter().map(|c| c.error_km).sum::<f64>() / n as f64,
            band.iter().filter(|c| c.in_cone).count() as f64 / n as f64,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxdata::rotation::Sense;

    fn point(secs: i64, lon: f64, lat: f64) -> Point {
        Point {
            time: DateTime::from_timestamp(1_368_000_000 + secs, 0).unwrap(),
            volume: String::new(),
            lon,
            lat,
            tier: None,
            score: 0.5,
            max_shear: 0.01,
            low_shear: None,
            vrot_ms: None,
            depth_km: 2.0,
            tilts: 3,
            rooted: true,
            debris: 0,
            min_cc: None,
            mean_cc: None,
            motion_ms: None,
            width: None,
        }
    }

    fn track(points: Vec<Point>) -> Track {
        Track {
            id: 1,
            sense: Sense::Cyclonic,
            points,
        }
    }

    /// Due east at 0.01° of longitude a minute (at 35° N, ~0.91 km/min, ~15 m/s).
    fn eastbound(n: i64) -> Track {
        track(
            (0..n)
                .map(|k| point(k * 300, -97.5 + 0.05 * k as f64, 35.3))
                .collect(),
        )
    }

    #[test]
    fn a_steady_tornado_is_projected_along_its_motion() {
        let t = eastbound(5);
        let last = t.points.last().unwrap().time;
        let p = project(&t, last, 30.0).unwrap();
        assert_eq!(p.basis, 5);
        assert!((p.heading_deg - 90.0).abs() < 1.0, "{}", p.heading_deg);
        assert!((p.speed_ms - 15.2).abs() < 0.5, "{}", p.speed_ms);
        // A steady track's cone is as narrow as allowed.
        assert_eq!(p.heading_sd_deg, MIN_SPREAD);
        // 30 minutes on: ~27 km east.
        let end = p.at(30.0);
        assert!((end[0] - (-97.3 + 0.3)).abs() < 0.01, "{end:?}");
        assert!(p.half_width_km(30.0) > p.half_width_km(0.0));
        // A town 9 km ahead and 1 km to the south is reached in about ten minutes, inside it.
        let town = crate::geo::destination_point(
            crate::geo::destination_point(p.origin, 90.0, 9.0),
            180.0,
            1.0,
        );
        let a = p.arrival(town).unwrap();
        assert!((a.minutes - 9.85).abs() < 0.3, "{a:?}");
        assert!(a.early < a.minutes && a.minutes < a.late);
        assert!(a.in_cone && a.cross_km > 0.9, "{a:?}");
        // Behind it, or beyond the lead time: nothing.
        assert!(p.arrival([-97.4, 35.3]).is_none());
        assert!(p.arrival([-96.0, 35.3]).is_none());
        // The cone is a closed ring round the path.
        let ring = p.cone();
        assert_eq!(ring.first(), ring.last());
    }

    #[test]
    fn places_ahead_are_listed_in_the_cone_first_and_a_town_from_its_edge() {
        let t = eastbound(5);
        let p = project(&t, t.points[4].time, 30.0).unwrap();
        let east = |km: f64, south: f64| {
            crate::geo::destination_point(
                crate::geo::destination_point(p.origin, 90.0, km),
                180.0,
                south,
            )
        };
        let markers = vec![
            ("Home".to_string(), east(20.0, 0.5)),
            ("Barn".to_string(), east(5.0, 8.0)),
            ("Far".to_string(), east(10.0, 40.0)),
            ("Behind".to_string(), east(-5.0, 0.0)),
        ];
        // A town whose limits reach the path 9 km ahead, though its centre is 3 km south.
        let c = east(10.0, 3.0);
        let town = wxdata::census::Place {
            geoid: "1".into(),
            name: "Testville city".into(),
            population: 1234,
            lon: c[0],
            lat: c[1],
            boundary: vec![
                east(9.0, 0.0),
                east(11.0, 0.0),
                east(11.0, 6.0),
                east(9.0, 6.0),
            ],
        };
        let a = ahead(&p, &markers, &[town]);
        let names: Vec<&str> = a.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Testville", "Home", "Barn"]);
        assert!(a[0].arrival.in_cone && a[0].population == Some(1234));
        assert!(
            (a[0].arrival.minutes - 9.85).abs() < 0.3,
            "{:?}",
            a[0].arrival
        );
        assert!(!a[2].arrival.in_cone);
    }

    #[test]
    fn a_projection_uses_only_what_was_known_then() {
        // East for four scans, then it turns north: a projection from the fourth scan still
        // heads east, and the check of it against the turn is a miss.
        let mut pts: Vec<Point> = eastbound(4).points;
        let (lon, lat) = (pts[3].lon, pts[3].lat);
        for k in 1..=3 {
            pts.push(point((3 + k) * 300, lon, lat + 0.04 * k as f64));
        }
        let t = track(pts);
        let at4 = t.points[3].time;
        let p = project(&t, at4, 30.0).unwrap();
        assert_eq!(p.from, at4);
        assert!((p.heading_deg - 90.0).abs() < 1.0);
        let checks = hindcast(&t, 30.0);
        let from4: Vec<_> = checks.iter().filter(|c| c.made_at == at4).collect();
        assert_eq!(from4.len(), 3);
        assert!(from4.iter().all(|c| c.error_km > 4.0));
        // Ones made in the straight stretch, checked within it, were good.
        let early = checks
            .iter()
            .filter(|c| c.at <= at4)
            .map(|c| c.error_km)
            .fold(0.0, f64::max);
        assert!(early < 0.5, "{early}");
        let (n, mean, _) = skill(&checks, 0.0..20.0).unwrap();
        assert!(n > 0 && mean > 0.0);
    }

    #[test]
    fn a_turning_or_stalled_tornado_gets_a_wider_cone() {
        let steady = eastbound(5);
        let t = steady.points.last().unwrap().time;
        let narrow = project(&steady, t, 30.0).unwrap();
        // Zig-zagging east.
        let zig = track(
            (0..5)
                .map(|k| {
                    point(
                        k * 300,
                        -97.5 + 0.05 * k as f64,
                        35.3 + 0.02 * (k % 2) as f64,
                    )
                })
                .collect(),
        );
        let wide = project(&zig, t, 30.0).unwrap();
        assert!(wide.heading_sd_deg > narrow.heading_sd_deg + 5.0);
        assert!(wide.half_width_km(30.0) > narrow.half_width_km(30.0));
        // Sitting still: a circle, and no arrival times.
        let still = track((0..4).map(|k| point(k * 300, -97.5, 35.3)).collect());
        let s = project(&still, still.points[3].time, 30.0).unwrap();
        assert!(s.stationary());
        assert!(s.arrival([-97.45, 35.3]).is_none());
        // One detection, or two a minute apart: no projection.
        assert!(project(&track(vec![point(0, -97.5, 35.3)]), t, 30.0).is_none());
        assert!(project(
            &track(vec![point(0, -97.5, 35.3), point(60, -97.49, 35.3)]),
            t,
            30.0
        )
        .is_none());
    }

    /// On Moore (`HOOKECHO_MOORE_DIR`): the projections its scans would have made, checked
    /// against where it went, land near it, and mostly inside their cones.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "archived KTLX volumes"]
    fn moores_projections_were_close() {
        use crate::tornado_history::{build, moore_evidence, StableIds};
        let read = moore_evidence();
        let refs: Vec<_> = read.iter().collect();
        let tracks = StableIds::default().assign(build(
            &refs,
            |_, _, _| wxdata::confirm::Confirmation::default(),
            None,
        ));
        let moore = &tracks[0];
        let checks = hindcast(moore, 30.0);
        for band in [0.0..12.0, 12.0..22.0, 22.0..31.0] {
            let (n, mean, hit) = skill(&checks, band.clone()).unwrap();
            eprintln!(
                "{band:?}: {n} checks, mean miss {mean:.1} km, {:.0}% in cone",
                hit * 100.0
            );
        }
        let (_, near, hit) = skill(&checks, 0.0..12.0).unwrap();
        assert!(near < 3.0 && hit >= 0.6, "{near} {hit}");
        let last = moore.points.last().unwrap();
        let p = project(moore, last.time, 30.0).unwrap();
        eprintln!(
            "from {}: toward {:.0} deg at {:.1} m/s, sd {:.0} deg / {:.1} m/s, {} km wide at 30 min",
            p.from,
            p.heading_deg,
            p.speed_ms,
            p.heading_sd_deg,
            p.speed_sd_ms,
            2.0 * p.half_width_km(30.0)
        );
        // Moore went east-northeast.
        assert!((40.0..110.0).contains(&p.heading_deg), "{}", p.heading_deg);
    }
}

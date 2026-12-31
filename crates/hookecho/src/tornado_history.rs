//! Tornado ID history: one tornado followed through many radar scans, under one ID.
//!
//! The map's Tornado ID markers answer "what is here in this scan". This answers "what has this
//! tornado done": every scan it was seen in, its verdict and evidence in each, and how those
//! changed. It runs the same fused pipeline the markers use (LLSD rotation columns, tracked from
//! volume to volume by [`wxdata::rotation_tracks::Tracker`], debris classified beside them, then
//! [`wxdata::llsd_analyst`]'s verdict), over the loop's scans in time order.
//!
//! The work is split by cost. Reading a scan's sweeps into rotation columns and debris signatures
//! is the expensive part, done once per scan off the UI thread ([`evidence`]); the scan itself can
//! then leave the decode cache, which on the web and Android holds only a few. Tracking and the
//! verdicts are cheap, so they are redone over every scan's evidence whenever another one arrives
//! ([`build`]). That keeps the tracker's input in time order however the scans arrive.
//!
//! A rebuild numbers its tracks afresh, and adding an earlier scan can change that numbering.
//! [`StableIds`] keeps the ID people see: a rebuilt track that shares detections with a track
//! from the last build keeps that track's ID, and only a track with no such history gets a new one.

use chrono::{DateTime, Utc};
use wxdata::confirm::Confirmation;
use wxdata::level2::{self, Moment, Scan};
use wxdata::rotation::Sense;
use wxdata::rotation_columns::RotationColumn;
use wxdata::rotation_tracks::{TrackParams, Tracker};
use wxdata::tds::TdsHit;
use wxdata::tornado_id::Tier;

/// Velocity tilts read for rotation columns, as the live fused pipeline reads them.
const ROTATION_TILTS: usize = 4;
/// Reflectivity/CC tilts read for debris, as `compute_tds_uncached` reads them.
const DEBRIS_TILTS: usize = 4;

/// What one scan contributes: its rotation columns and its debris signatures. Small, so every
/// loaded scan's can be kept after the decoded volume itself is gone.
#[derive(Debug, Clone)]
pub struct ScanEvidence {
    pub volume: String,
    pub time: DateTime<Utc>,
    pub columns: Vec<RotationColumn>,
    pub debris: Vec<TdsHit>,
}

/// Read one decoded volume's rotation and debris evidence. Expensive (bins up to eight sweeps):
/// run it off the UI thread.
pub fn evidence(scan: &Scan, volume: String, time: DateTime<Utc>) -> ScanEvidence {
    let (mut velocity, mut dual_pol, mut zdr) = (Vec::new(), Vec::new(), Vec::new());
    for tilt in 0..level2::elevation_angles(scan).len() {
        if velocity.len() >= ROTATION_TILTS && dual_pol.len() >= DEBRIS_TILTS {
            break;
        }
        let z = level2::bin_scan(scan, Moment::Reflectivity, tilt);
        if dual_pol.len() < DEBRIS_TILTS {
            if let (Ok(z), Ok(cc)) = (
                &z,
                level2::bin_scan(scan, Moment::CorrelationCoefficient, tilt),
            ) {
                dual_pol.push((z.clone(), cc));
                if let Ok(d) = level2::bin_scan(scan, Moment::DifferentialReflectivity, tilt) {
                    zdr.push(d);
                }
            }
        }
        if velocity.len() < ROTATION_TILTS {
            if let (Ok(z), Ok(v)) = (z, level2::bin_scan_opts(scan, Moment::Velocity, tilt, true)) {
                velocity.push((v, z));
            }
        }
    }
    let columns = wxdata::rotation_columns::from_sweeps(&velocity);
    let mut debris = if dual_pol.is_empty() {
        Vec::new() // no dual-pol (TDWR, or a pre-2013 volume)
    } else {
        wxdata::tds::detect_volume(&dual_pol, 0.80, 40.0, 150.0, 4)
    };
    wxdata::tds::apply_zdr(&mut debris, &zdr);
    ScanEvidence {
        volume,
        time,
        columns,
        debris,
    }
}

/// One tornado in one scan.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    pub time: DateTime<Utc>,
    pub volume: String,
    pub lon: f64,
    pub lat: f64,
    /// The Tornado ID verdict in this scan; `None` while the rotation is being followed but falls
    /// short of one (before it formed, or after it weakened).
    pub tier: Option<Tier>,
    /// The fused evidence score, 0..1, whether or not it made a verdict.
    pub score: f32,
    /// Peak azimuthal shear in the column, s⁻¹.
    pub max_shear: f32,
    /// Lowest-tilt azimuthal shear, s⁻¹, where the column reaches that low.
    pub low_shear: Option<f32>,
    /// Rotational velocity, m/s, from the verdict.
    pub vrot_ms: Option<f32>,
    pub depth_km: f32,
    pub tilts: usize,
    /// Whether the column reaches the lowest tilt.
    pub rooted: bool,
    /// Debris signatures associated with it, and the lowest correlation coefficient among them.
    pub debris: usize,
    pub min_cc: Option<f32>,
    /// Mean correlation coefficient of the nearest debris signature: how debris-like the whole
    /// signature is. The lowest gate sits at the product's floor in most debris balls, so this is
    /// the one that moves from scan to scan.
    pub mean_cc: Option<f32>,
    /// Motion, m/s east and north, from the tracker; `None` in a track's first scan.
    pub motion_ms: Option<(f32, f32)>,
    /// How wide it may be, estimated from its debris or rotation footprint
    /// ([`crate::tornado_log::width`]).
    pub width: Option<crate::tornado_log::width::WidthEstimate>,
}

impl Point {
    /// Motion as (heading it moves toward, degrees clockwise from north; speed, m/s).
    pub fn heading_speed(&self) -> Option<(f32, f32)> {
        self.motion_ms.map(|(u, v)| {
            (
                u.atan2(v).to_degrees().rem_euclid(360.0),
                (u * u + v * v).sqrt(),
            )
        })
    }
}

/// One tornado through the scans, under its stable ID.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub id: u32,
    pub sense: Sense,
    /// Time-ordered, one per scan the rotation was followed in.
    pub points: Vec<Point>,
}

/// Whether any of `tracks` has a Likely-or-stronger verdict in the newest scan any of them was
/// read in: a tornado going on now.
pub fn current_strong(tracks: &[Track]) -> bool {
    let newest = tracks
        .iter()
        .filter_map(|t| t.points.last())
        .map(|p| p.time)
        .max();
    tracks
        .iter()
        .filter_map(|t| t.points.last())
        .any(|p| Some(p.time) == newest && p.tier.is_some_and(|t| t >= Tier::Likely))
}

/// A track's summary numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    pub first: DateTime<Utc>,
    pub last: DateTime<Utc>,
    /// First and last scan with a Tornado ID verdict.
    pub first_verdict: Option<DateTime<Utc>>,
    pub last_verdict: Option<DateTime<Utc>>,
    pub scans: usize,
    pub verdict_scans: usize,
    pub debris_scans: usize,
    pub peak_tier: Option<Tier>,
    pub peak_score: f32,
    pub peak_score_at: DateTime<Utc>,
    pub peak_shear: f32,
    pub peak_vrot_ms: Option<f32>,
    pub max_depth_km: f32,
    pub min_cc: Option<f32>,
    /// Along the track's points, km.
    pub path_km: f64,
    /// Mean motion over the whole track: heading (degrees toward) and speed (m/s), from its first
    /// and last position; `None` for a single scan.
    pub mean_motion: Option<(f32, f32)>,
    pub mean_score: f32,
    pub peak_vrot_at: Option<DateTime<Utc>>,
    /// How the score and Vrot (m/s) have been changing lately, per 10 minutes: the slope over the
    /// last few scans. `None` without enough of them.
    pub score_trend: Option<f32>,
    pub vrot_trend: Option<f32>,
    /// The most scans in a row with a verdict.
    pub longest_streak: usize,
    /// Scans whose rotation reached the lowest tilt, and the most tilts it spanned.
    pub rooted_scans: usize,
    pub max_tilts: usize,
    /// Minutes spent at each verdict (`None`: followed without one), each scan counting from
    /// halfway to the one before to halfway to the one after. Strongest first; only those seen.
    pub tier_minutes: Vec<(Option<Tier>, f64)>,
    /// The widest it was estimated to be in a scan with a verdict, and when.
    pub widest: Option<(crate::tornado_log::width::WidthEstimate, DateTime<Utc>)>,
}

/// See [`Stats::tier_minutes`]. A lone scan counts as one typical volume (5 minutes).
fn tier_minutes(p: &[Point]) -> Vec<(Option<Tier>, f64)> {
    let gap = |i: usize, j: usize| (p[j].time - p[i].time).num_seconds() as f64 / 60.0;
    let mut out: Vec<(Option<Tier>, f64)> = Vec::new();
    for i in 0..p.len() {
        // Halfway to each neighbour; an end mirrors its one neighbour's half.
        let before = (i > 0).then(|| gap(i - 1, i) / 2.0);
        let after = (i + 1 < p.len()).then(|| gap(i, i + 1) / 2.0);
        let m = match (before, after) {
            (Some(b), Some(a)) => b + a,
            (Some(h), None) | (None, Some(h)) => 2.0 * h,
            (None, None) => 5.0,
        };
        match out.iter_mut().find(|(t, _)| *t == p[i].tier) {
            Some((_, total)) => *total += m,
            None => out.push((p[i].tier, m)),
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.0));
    out
}

/// Scans a trend is fitted over.
const TREND_SCANS: usize = 4;

/// Least-squares slope of `(time, value)`, per 10 minutes; `None` with fewer than three or over
/// less than four minutes.
fn trend(points: &[(DateTime<Utc>, f32)]) -> Option<f32> {
    let pts = &points[points.len().saturating_sub(TREND_SCANS)..];
    if pts.len() < 3 || (pts[pts.len() - 1].0 - pts[0].0).num_seconds() < 240 {
        return None;
    }
    let t0 = pts[0].0;
    let xs: Vec<f64> = pts
        .iter()
        .map(|(t, _)| (*t - t0).num_seconds() as f64 / 600.0)
        .collect();
    let n = pts.len() as f64;
    let xbar = xs.iter().sum::<f64>() / n;
    let ybar = pts.iter().map(|p| p.1 as f64).sum::<f64>() / n;
    let sxx: f64 = xs.iter().map(|x| (x - xbar).powi(2)).sum();
    let sxy: f64 = xs
        .iter()
        .zip(pts)
        .map(|(x, p)| (x - xbar) * (p.1 as f64 - ybar))
        .sum();
    (sxx > 0.0).then(|| (sxy / sxx) as f32)
}

impl Track {
    pub fn stats(&self) -> Stats {
        let p = &self.points;
        let first = p.first().map_or_else(Utc::now, |p| p.time);
        let last = p.last().map_or(first, |p| p.time);
        let verdicts: Vec<&Point> = p.iter().filter(|p| p.tier.is_some()).collect();
        let peak = p
            .iter()
            .max_by(|a, b| a.score.total_cmp(&b.score))
            .expect("a track has a point");
        let path_km = p
            .windows(2)
            .map(|w| crate::geo::great_circle([w[0].lon, w[0].lat], [w[1].lon, w[1].lat]).0)
            .sum();
        let mean_motion = (p.len() > 1 && last > first).then(|| {
            let (km, bearing) = crate::geo::great_circle(
                [p[0].lon, p[0].lat],
                [p[p.len() - 1].lon, p[p.len() - 1].lat],
            );
            let secs = (last - first).num_seconds().max(1) as f64;
            (bearing as f32, (km * 1000.0 / secs) as f32)
        });
        Stats {
            first,
            last,
            first_verdict: verdicts.first().map(|p| p.time),
            last_verdict: verdicts.last().map(|p| p.time),
            scans: p.len(),
            verdict_scans: verdicts.len(),
            debris_scans: p.iter().filter(|p| p.debris > 0).count(),
            peak_tier: p.iter().filter_map(|p| p.tier).max(),
            peak_score: peak.score,
            peak_score_at: peak.time,
            peak_shear: p.iter().map(|p| p.max_shear).fold(0.0, f32::max),
            peak_vrot_ms: p.iter().filter_map(|p| p.vrot_ms).reduce(f32::max),
            max_depth_km: p.iter().map(|p| p.depth_km).fold(0.0, f32::max),
            min_cc: p.iter().filter_map(|p| p.min_cc).reduce(f32::min),
            path_km,
            mean_motion,
            mean_score: p.iter().map(|p| p.score).sum::<f32>() / p.len() as f32,
            peak_vrot_at: p
                .iter()
                .filter(|p| p.vrot_ms.is_some())
                .max_by(|a, b| a.vrot_ms.unwrap().total_cmp(&b.vrot_ms.unwrap()))
                .map(|p| p.time),
            score_trend: trend(&p.iter().map(|p| (p.time, p.score)).collect::<Vec<_>>()),
            vrot_trend: trend(
                &p.iter()
                    .filter_map(|p| p.vrot_ms.map(|v| (p.time, v)))
                    .collect::<Vec<_>>(),
            ),
            longest_streak: p
                .iter()
                .fold((0, 0), |(best, run), p| {
                    let run = if p.tier.is_some() { run + 1 } else { 0 };
                    (best.max(run), run)
                })
                .0,
            rooted_scans: p.iter().filter(|p| p.rooted).count(),
            max_tilts: p.iter().map(|p| p.tilts).max().unwrap_or(0),
            tier_minutes: tier_minutes(p),
            widest: verdicts
                .iter()
                .filter_map(|p| p.width.map(|w| (w, p.time)))
                .max_by(|a, b| a.0.mid_m().total_cmp(&b.0.mid_m())),
        }
    }

    /// The point from the scan at `time`, if the track was seen in it.
    pub fn at(&self, time: DateTime<Utc>) -> Option<&Point> {
        self.points.iter().find(|p| p.time == time)
    }

    /// The track as CSV, one row per scan.
    pub fn csv(&self) -> String {
        let mut out = String::from(
            "tornado_id,time_utc,volume,lon,lat,tier,score,max_shear_s1,low_shear_s1,vrot_ms,\
             depth_km,tilts,rooted,debris,min_cc,mean_cc,motion_heading_deg,motion_ms,\
             width_est_low_m,width_est_high_m,width_est_basis,note\n",
        );
        let opt = |v: Option<f32>, d: usize| v.map_or(String::new(), |v| format!("{v:.d$}"));
        for p in &self.points {
            let (heading, speed) = p.heading_speed().unzip();
            out.push_str(&format!(
                "{},{},{},{:.4},{:.4},{},{:.3},{:.4},{},{},{:.2},{},{},{},{},{},{},{},{},{},{},{}\n",
                self.id,
                p.time.to_rfc3339(),
                p.volume,
                p.lon,
                p.lat,
                p.tier.map_or("", |t| t.label()),
                p.score,
                p.max_shear,
                opt(p.low_shear, 4),
                opt(p.vrot_ms, 1),
                p.depth_km,
                p.tilts,
                p.rooted,
                p.debris,
                opt(p.min_cc, 3),
                opt(p.mean_cc, 3),
                opt(heading, 0),
                opt(speed, 1),
                opt(p.width.map(|w| w.low_m), 0),
                opt(p.width.map(|w| w.high_m), 0),
                p.width.map_or("", |w| w.basis.label()),
                crate::marker_words::NOT_CSV,
            ));
        }
        out
    }
}

/// Detections turning the same way this close (km) in one scan are one circulation.
const MERGE_KM: f64 = 5.0;
/// A tornado unmatched for longer than this (s) has ended: two missed scans of a fast pattern.
const MAX_GAP_S: i64 = 13 * 60;
/// How far (km) a detection may be from where a tornado was heading, or from where it was last,
/// and still continue it: this much, plus [`GATE_KM_PER_MIN`] for each minute since.
const GATE_KM: f64 = 3.0;
const GATE_KM_PER_MIN: f64 = 0.6;
/// Fastest motion (m/s) a tornado's estimate may reach; anything faster is a bad match.
const MAX_SPEED_MS: f64 = 30.0;
/// A detection this weak (fused score) belongs to no tornado...
const MIN_SCORE: f32 = 0.1;
/// ...and one needs this much, or a verdict, to start one. Weaker rotation can only continue a
/// tornado, so its lead-up and decay show without noise starting tornadoes of its own.
const SEED_SCORE: f32 = 0.3;

/// What a rebuild hands [`StableIds`]: tornadoes numbered in the order this build found them,
/// before the numbers are made stable.
#[derive(Debug, Clone)]
pub struct RawTrack {
    pub sense: Sense,
    pub points: Vec<Point>,
}

/// Track every scan's evidence in time order into tornadoes. Only tornadoes that reached a Tornado
/// ID verdict in at least one scan are returned; each keeps all of its scans, the ones short of a
/// verdict included, so the lead-up and the decay show.
///
/// Two stages, each doing one job. The verdicts come from the fused pipeline exactly as the map's
/// markers get them: the rotation tracker on its own settings, whose persistence is part of each
/// verdict's score. The tornadoes are then followed through those per-scan detections by a
/// simpler association made for this: one detection per circulation per scan, the nearest to
/// where each tornado was heading, with gates sized for tornado motion. The rotation tracker
/// follows every column, and hands a tornado's history to a satellite column a few km away often
/// enough that one tornado read as two or three.
///
/// `confirm` is the report/observed-warning corroboration at a point and time, as the markers
/// get it; `rotation_only_possible` is the user's bar for rotation alone (see
/// [`wxdata::llsd_analyst::VerdictOptions`]).
pub fn build(
    scans: &[&ScanEvidence],
    confirm: impl Fn(f64, f64, DateTime<Utc>) -> Confirmation,
    rotation_only_possible: Option<f32>,
) -> Vec<RawTrack> {
    let mut tracker = Tracker::new(TrackParams::default());
    let mut ordered: Vec<&&ScanEvidence> = scans.iter().collect();
    ordered.sort_by_key(|s| s.time);
    let mut tracks: Vec<RawTrack> = Vec::new();
    // Per tornado still going: its velocity estimate, km/s east and north.
    let mut velocity: Vec<Option<(f64, f64)>> = Vec::new();
    for scan in ordered {
        let tracked = tracker.update(scan.time.timestamp(), scan.columns.clone());
        let analysed = wxdata::llsd_analyst::analyse(tracked, &scan.debris, &[]);
        let detections: Vec<(Sense, Point)> = analysed
            .iter()
            .map(|a| {
                let c = &a.tracked.column;
                let verdict =
                    a.tornado_id_with(&confirm(c.lon, c.lat, scan.time), rotation_only_possible);
                let point = Point {
                    time: scan.time,
                    volume: scan.volume.clone(),
                    lon: c.lon,
                    lat: c.lat,
                    tier: verdict.as_ref().map(|v| v.tier),
                    score: a.fused.score,
                    max_shear: c.max_azshear,
                    low_shear: c.low_level_azshear,
                    vrot_ms: verdict.as_ref().and_then(|v| v.vrot_ms),
                    depth_km: c.depth_km,
                    tilts: c.members.len(),
                    rooted: c.rooted,
                    debris: a.debris.len(),
                    min_cc: a.debris.iter().map(|(h, _, _)| h.min_cc).reduce(f32::min),
                    mean_cc: a.debris.first().map(|(h, _, _)| h.mean_cc),
                    motion_ms: None,
                    width: crate::tornado_log::width::of_analysed(a),
                };
                (c.sense, point)
            })
            .filter(|(_, p)| p.tier.is_some() || p.score >= MIN_SCORE)
            .collect();

        // Strong detections first, then weak rotation for the tornadoes still unmatched: a
        // tornado continues with its strongest nearby evidence, not with whatever weak column is
        // nearest. Within a pass, every in-reach (tornado, detection) pair, nearest first, each
        // taken once.
        let strong = |p: &Point| p.tier.is_some() || p.score >= SEED_SCORE;
        let mut track_used = vec![false; tracks.len()];
        let mut det_used = vec![false; detections.len()];
        let mut detections: Vec<Option<(Sense, Point)>> =
            detections.into_iter().map(Some).collect();
        for strong_pass in [true, false] {
            let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
            for (ti, t) in tracks.iter().enumerate() {
                if track_used[ti] {
                    continue;
                }
                let last = t.points.last().expect("a track has a point");
                let dt = (scan.time - last.time).num_seconds();
                if dt <= 0 || dt > MAX_GAP_S {
                    continue;
                }
                let gate = GATE_KM + GATE_KM_PER_MIN * dt as f64 / 60.0;
                for (di, d) in detections.iter().enumerate() {
                    let Some((sense, p)) = d else { continue };
                    if det_used[di] || *sense != t.sense || (strong_pass && !strong(p)) {
                        continue;
                    }
                    let from_last =
                        crate::geo::great_circle([last.lon, last.lat], [p.lon, p.lat]).0;
                    let km = match velocity[ti] {
                        Some((ve, vn)) => {
                            let kx = 111.32 * last.lat.to_radians().cos();
                            let ahead = [
                                last.lon + ve * dt as f64 / kx,
                                last.lat + vn * dt as f64 / 111.32,
                            ];
                            crate::geo::great_circle(ahead, [p.lon, p.lat])
                                .0
                                .min(from_last)
                        }
                        None => from_last,
                    };
                    if km <= gate {
                        pairs.push((km, ti, di));
                    }
                }
            }
            pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, ti, di) in pairs {
                if track_used[ti] || det_used[di] {
                    continue;
                }
                track_used[ti] = true;
                det_used[di] = true;
                // The columns around the one a tornado continued with are its satellites: taken
                // by nothing else this scan, and starting nothing.
                let this = detections[di].clone().expect("a detection is taken once");
                for (dj, other) in detections.iter().enumerate() {
                    if let Some(other) = other {
                        if dj != di
                            && other.0 == this.0
                            && crate::geo::great_circle(
                                [other.1.lon, other.1.lat],
                                [this.1.lon, this.1.lat],
                            )
                            .0 <= MERGE_KM
                        {
                            det_used[dj] = true;
                        }
                    }
                }
                let (_, mut p) = detections[di].take().expect("a detection is taken once");
                let last = tracks[ti].points.last().expect("a track has a point");
                let dt = (p.time - last.time).num_seconds().max(1) as f64;
                let kx = 111.32 * last.lat.to_radians().cos();
                let step = (
                    (p.lon - last.lon) * kx / dt,
                    (p.lat - last.lat) * 111.32 / dt,
                );
                // Smoothed, so one scan's wobble does not swing the prediction, and capped.
                let (mut ve, mut vn) = match velocity[ti] {
                    Some((e, n)) => (0.5 * e + 0.5 * step.0, 0.5 * n + 0.5 * step.1),
                    None => step,
                };
                let speed = (ve * ve + vn * vn).sqrt() * 1000.0;
                if speed > MAX_SPEED_MS {
                    ve *= MAX_SPEED_MS / speed;
                    vn *= MAX_SPEED_MS / speed;
                }
                velocity[ti] = Some((ve, vn));
                p.motion_ms = Some(((ve * 1000.0) as f32, (vn * 1000.0) as f32));
                tracks[ti].points.push(p);
            }
        }
        let left: Vec<(Sense, Point)> = detections
            .into_iter()
            .zip(det_used)
            .filter_map(|(d, used)| d.filter(|_| !used))
            .collect();
        for (sense, p) in one_per_circulation(left) {
            if p.tier.is_some() || p.score >= SEED_SCORE {
                tracks.push(RawTrack {
                    sense,
                    points: vec![p],
                });
                velocity.push(None);
            }
        }
    }
    tracks.retain(|t| t.points.iter().any(|p| p.tier.is_some()));
    tracks
}

/// A scan's detections with one per circulation: of those turning the same way within
/// [`MERGE_KM`] of each other, the one with the highest verdict, then score. One tornado often
/// yields a main column and a satellite a couple of km off it.
fn one_per_circulation(mut detections: Vec<(Sense, Point)>) -> Vec<(Sense, Point)> {
    detections.sort_by(|a, b| {
        b.1.tier
            .cmp(&a.1.tier)
            .then(b.1.score.total_cmp(&a.1.score))
    });
    let mut kept: Vec<(Sense, Point)> = Vec::new();
    for (sense, p) in detections {
        let near = kept.iter().any(|(s, k)| {
            *s == sense && crate::geo::great_circle([k.lon, k.lat], [p.lon, p.lat]).0 <= MERGE_KM
        });
        if !near {
            kept.push((sense, p));
        }
    }
    kept
}

/// Keeps each tornado's ID the same from one rebuild to the next.
#[derive(Debug, Default)]
pub struct StableIds {
    next: u32,
    /// Each detection ever built into a track, with the ID of the last track it was in. A tornado
    /// that drops out of a rebuild (its scans being re-read, or the span narrowed) leaves its
    /// detections here, so it gets its number back when it returns.
    owner: std::collections::HashMap<(i64, i64, i64), u32>,
}

/// A detection's identity across rebuilds: its scan time and position (to ~10 m). The same scan's
/// evidence always yields the same columns, so a detection rebuilt is found again exactly.
fn key(p: &Point) -> (i64, i64, i64) {
    (
        p.time.timestamp(),
        (p.lon * 10_000.0).round() as i64,
        (p.lat * 10_000.0).round() as i64,
    )
}

impl StableIds {
    /// The track in `tracks` holding most of `points`' detections, if it holds more than half: where
    /// a tornado went when its ID did not survive a rebuild because it merged into another track.
    /// (A tornado only partly rebuilt, while its scans are re-read, has no successor.)
    pub fn successor<'a>(tracks: &'a [Track], points: &[Point]) -> Option<&'a Track> {
        let old: std::collections::HashSet<_> = points.iter().map(key).collect();
        tracks
            .iter()
            .map(|t| (t, t.points.iter().filter(|p| old.contains(&key(p))).count()))
            .filter(|(_, n)| 2 * n > points.len())
            .max_by_key(|(_, n)| *n)
            .map(|(t, _)| t)
    }

    /// Give each rebuilt track an ID: the ID of the earlier tornado it shares the most detections
    /// with (each earlier ID to one track at most, the biggest overlap first), else a new one.
    /// Strongest track first in the result.
    pub fn assign(&mut self, raw: Vec<RawTrack>) -> Vec<Track> {
        let keys: Vec<Vec<(i64, i64, i64)>> = raw
            .iter()
            .map(|t| t.points.iter().map(key).collect())
            .collect();
        // (overlap, new track, earlier id), largest overlap first.
        let mut pairs: Vec<(usize, usize, u32)> = Vec::new();
        for (i, k) in keys.iter().enumerate() {
            let mut count: std::collections::HashMap<u32, usize> = Default::default();
            for id in k.iter().filter_map(|x| self.owner.get(x)) {
                *count.entry(*id).or_default() += 1;
            }
            pairs.extend(count.into_iter().map(|(id, n)| (n, i, id)));
        }
        pairs.sort_by(|a, b| b.0.cmp(&a.0).then(a.2.cmp(&b.2)));
        let mut ids: Vec<Option<u32>> = vec![None; raw.len()];
        let mut taken = std::collections::HashSet::new();
        for (_, i, id) in pairs {
            if ids[i].is_none() && taken.insert(id) {
                ids[i] = Some(id);
            }
        }
        // New tracks are numbered in time order, so the earliest tornado gets the lowest number.
        let mut fresh: Vec<usize> = (0..raw.len()).filter(|i| ids[*i].is_none()).collect();
        fresh.sort_by_key(|i| raw[*i].points.first().map(|p| p.time));
        for i in fresh {
            self.next += 1;
            ids[i] = Some(self.next);
        }
        let mut out: Vec<Track> = raw
            .into_iter()
            .zip(ids)
            .map(|(t, id)| Track {
                id: id.expect("every track was given an id"),
                sense: t.sense,
                points: t.points,
            })
            .collect();
        for (t, k) in out.iter().zip(keys) {
            for x in k {
                self.owner.insert(x, t.id);
            }
        }
        out.sort_by(|a, b| {
            let (sa, sb) = (a.stats(), b.stats());
            sb.peak_tier
                .cmp(&sa.peak_tier)
                .then(sb.peak_score.total_cmp(&sa.peak_score))
                .then(a.id.cmp(&b.id))
        });
        out
    }
}

/// One archived KTLX volume of the Moore case from `HOOKECHO_MOORE_DIR`, decoded.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn moore_scan(name: &str) -> level2::Scan {
    let dir = std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR");
    let bytes = std::fs::read(std::path::Path::new(&dir).join(format!("{name}.gz"))).unwrap();
    level2::decode_volume(bytes).unwrap()
}

/// The Moore tornado's tracks from the archived KTLX volumes in `HOOKECHO_MOORE_DIR`, for the
/// tests and the window's visual review.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn moore_evidence() -> Vec<ScanEvidence> {
    let dir = std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with("_V06.gz"))
        .collect();
    files.sort();
    std::thread::scope(|s| {
        let jobs: Vec<_> = files
            .iter()
            .map(|f| {
                s.spawn(move || {
                    let name = f.file_name().unwrap().to_string_lossy().replace(".gz", "");
                    let id = wxdata::level2::Identifier::new(name.clone());
                    let scan = level2::decode_volume(std::fs::read(f).unwrap()).unwrap();
                    evidence(&scan, name, id.date_time().unwrap())
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn point(t: i64, lon: f64, tier: Option<Tier>, score: f32) -> Point {
        Point {
            time: DateTime::from_timestamp(t, 0).unwrap(),
            volume: format!("V{t}"),
            lon,
            lat: 35.0,
            tier,
            score,
            max_shear: score / 50.0,
            low_shear: None,
            vrot_ms: tier.map(|_| 20.0 + score * 10.0),
            depth_km: 2.0,
            tilts: 3,
            rooted: true,
            debris: usize::from(tier == Some(Tier::Debris)),
            min_cc: (tier == Some(Tier::Debris)).then_some(0.7),
            mean_cc: (tier == Some(Tier::Debris)).then_some(0.8),
            motion_ms: Some((10.0, 10.0)),
            width: None,
        }
    }

    fn raw(_order: u64, points: Vec<Point>) -> RawTrack {
        RawTrack {
            sense: Sense::Cyclonic,
            points,
        }
    }

    #[test]
    fn a_strong_verdict_in_the_newest_scan_is_current() {
        let track = |id, pts| Track {
            id,
            sense: Sense::Cyclonic,
            points: pts,
        };
        let ended = track(1, vec![point(0, -97.5, Some(Tier::Debris), 0.9)]);
        let weak = track(2, vec![point(300, -97.0, Some(Tier::Possible), 0.4)]);
        assert!(!current_strong(&[ended.clone(), weak.clone()]));
        let strong = track(3, vec![point(300, -96.0, Some(Tier::Likely), 0.7)]);
        assert!(current_strong(&[ended, weak, strong]));
        assert!(!current_strong(&[]));
    }

    #[test]
    fn a_tornado_keeps_its_id_when_earlier_scans_are_added_and_the_tracker_renumbers() {
        let mut ids = StableIds::default();
        // First build: two later scans of one tornado, and another tornado.
        let a = vec![
            point(600, -97.50, Some(Tier::Likely), 0.7),
            point(900, -97.48, Some(Tier::Debris), 0.9),
        ];
        let b = vec![point(900, -96.00, Some(Tier::Possible), 0.4)];
        let first = ids.assign(vec![raw(1, a.clone()), raw(2, b.clone())]);
        let id_a = first.iter().find(|t| t.points[0].lon == -97.50).unwrap().id;
        let id_b = first.iter().find(|t| t.points[0].lon == -96.00).unwrap().id;
        assert_ne!(id_a, id_b);
        // Rebuild with an earlier scan loaded: the tracker numbers the tracks the other way round,
        // and tornado A gained a scan at the front.
        let mut a2 = vec![point(300, -97.52, None, 0.3)];
        a2.extend(a);
        let second = ids.assign(vec![raw(1, b), raw(2, a2)]);
        assert_eq!(
            second.iter().find(|t| t.points.len() == 3).unwrap().id,
            id_a
        );
        assert_eq!(
            second
                .iter()
                .find(|t| t.points[0].lon == -96.00)
                .unwrap()
                .id,
            id_b
        );
        // A new tornado gets a new number.
        let third = ids.assign(vec![raw(
            9,
            vec![point(1200, -95.0, Some(Tier::Possible), 0.4)],
        )]);
        assert!(third[0].id > id_a.max(id_b));
    }

    #[test]
    fn a_tornado_that_drops_out_of_a_rebuild_gets_its_number_back() {
        let mut ids = StableIds::default();
        let a = vec![
            point(600, -97.50, Some(Tier::Likely), 0.7),
            point(900, -97.48, Some(Tier::Debris), 0.9),
        ];
        let b = vec![point(300, -96.00, Some(Tier::Possible), 0.4)];
        let first = ids.assign(vec![raw(1, a.clone()), raw(2, b.clone())]);
        let id_a = first.iter().find(|t| t.points[0].lon == -97.50).unwrap().id;
        // The scans are being re-read: only B's scan is back so far.
        let partial = ids.assign(vec![raw(1, b.clone())]);
        assert_eq!(partial.len(), 1);
        // Then A's are back too, built by the tracker under another number.
        let full = ids.assign(vec![raw(1, b), raw(2, a)]);
        assert_eq!(
            full.iter().find(|t| t.points[0].lon == -97.50).unwrap().id,
            id_a
        );
    }

    #[test]
    fn stats_sum_up_a_track() {
        let t = Track {
            id: 1,
            sense: Sense::Cyclonic,
            points: vec![
                point(0, -97.50, None, 0.3),
                point(300, -97.45, Some(Tier::Likely), 0.7),
                point(600, -97.40, Some(Tier::Debris), 0.9),
                point(900, -97.35, Some(Tier::Possible), 0.5),
            ],
        };
        let s = t.stats();
        assert_eq!(s.scans, 4);
        assert_eq!(s.verdict_scans, 3);
        assert_eq!(s.debris_scans, 1);
        assert_eq!(s.peak_tier, Some(Tier::Debris));
        assert_eq!(s.peak_score_at.timestamp(), 600);
        assert_eq!(s.first_verdict.unwrap().timestamp(), 300);
        assert_eq!(s.min_cc, Some(0.7));
        // 0.15° of longitude at 35° N is ~13.7 km, moving east over 15 minutes (~15 m/s).
        assert!((s.path_km - 13.7).abs() < 0.3, "{}", s.path_km);
        let (heading, speed) = s.mean_motion.unwrap();
        assert!(
            (heading - 90.0).abs() < 1.0 && (speed - 15.2).abs() < 0.5,
            "{heading} {speed}"
        );
        assert_eq!(s.longest_streak, 3);
        assert_eq!(
            s.tier_minutes,
            vec![
                (Some(Tier::Debris), 5.0),
                (Some(Tier::Likely), 5.0),
                (Some(Tier::Possible), 5.0),
                (None, 5.0)
            ]
        );
        assert!((s.mean_score - 0.6).abs() < 1e-6);
        // 0.3, 0.7, 0.9, 0.5 over the last four scans: up, then down; still up overall.
        assert!(s.score_trend.unwrap() > 0.0);
        let csv = t.csv();
        assert_eq!(csv.lines().count(), 5);
        assert!(csv.lines().nth(3).unwrap().contains("Tornado debris"));
        let columns = csv.lines().next().unwrap().split(',').count();
        for line in csv.lines().skip(1) {
            assert_eq!(line.split(',').count(), columns, "{line}");
            assert!(line.ends_with(crate::marker_words::NOT_CSV), "{line}");
        }
    }

    /// The real Moore volume (the scientific corpus's cached copy): one scan's evidence yields
    /// the Moore tornado as a Tornado ID track.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "cached corpus volume"]
    fn moore_is_found_in_its_own_scan() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        let bytes = std::fs::read(root.join("scientific-corpus/KTLX20130520_201229_V06.gz"))
            .expect("cached Moore volume");
        let scan = level2::decode_volume(bytes).unwrap();
        let time = "2013-05-20T20:12:29Z".parse().unwrap();
        let e = evidence(&scan, "KTLX20130520_201229_V06".into(), time);
        let tracks =
            StableIds::default().assign(build(&[&e], |_, _, _| Confirmation::default(), None));
        assert!(!tracks.is_empty());
        assert!(tracks[0].stats().peak_tier >= Some(Tier::Likely));
    }

    /// The Moore tornado (KTLX, 20 May 2013) through a real sequence of scans, read in the
    /// scrambled order a loop's scans arrive in, rebuilt after each one as the explorer does: one
    /// tornado, many scans, the same ID throughout. `HOOKECHO_MOORE_DIR` names a directory of the
    /// archive's KTLX20130520_19xx/20xx volumes.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "a directory of archived KTLX volumes (HOOKECHO_MOORE_DIR)"]
    fn moore_is_estimated_about_as_wide_as_it_was_surveyed() {
        let read = moore_evidence();
        let got: Vec<&ScanEvidence> = read.iter().collect();
        let tracks = build(&got, |_, _, _| Confirmation::default(), None);
        let moore = tracks
            .iter()
            .filter(|t| {
                t.points.iter().any(|p| {
                    crate::geo::great_circle([p.lon, p.lat], [-97.49, 35.33]).0 < 5.0
                        && p.tier.is_some()
                })
            })
            .max_by_key(|t| t.points.len())
            .expect("Moore is tracked");
        for p in &moore.points {
            println!(
                "{} {:?} {:?}",
                p.time.format("%H%M"),
                p.tier,
                p.width
                    .map(|w| (w.low_m as i32, w.high_m as i32, w.basis, w.resolved))
            );
        }
        let w = crate::tornado_log::width::widest(
            moore
                .points
                .iter()
                .filter(|p| p.tier.is_some())
                .filter_map(|p| p.width),
        )
        .expect("a width");
        // Surveyed at 1.3 mi (2.1 km) at its widest.
        assert!(
            w.low_m < 1500.0 && (2100.0..3500.0).contains(&w.high_m),
            "{w:?}"
        );
    }

    #[test]
    #[ignore = "a directory of archived KTLX volumes (HOOKECHO_MOORE_DIR)"]
    fn moore_keeps_one_id_through_its_scans_as_they_arrive() {
        let read = moore_evidence();
        // Middle first, then outwards: earlier scans arrive after later ones.
        let n = read.len();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|i| (*i as i64 - n as i64 / 2).abs());
        let mut ids = StableIds::default();
        let mut moore_id = None;
        let mut tracks = Vec::new();
        for k in 1..=n {
            let got: Vec<&ScanEvidence> = order[..k].iter().map(|i| &read[*i]).collect();
            tracks = ids.assign(build(&got, |_, _, _| Confirmation::default(), None));
            if std::env::var("HOOKECHO_DEBUG").is_ok() {
                println!("-- {k} scans");
                for t in &tracks {
                    let pts: Vec<String> = t
                        .points
                        .iter()
                        .map(|p| {
                            format!(
                                "{}{}@{:.3},{:.3}",
                                p.time.format("%H%M"),
                                p.tier.map_or("-", |t| t.glyph()),
                                p.lon,
                                p.lat
                            )
                        })
                        .collect();
                    println!("#{} {}", t.id, pts.join(" "));
                }
            }
            // Moore: in the first scan read, the verdict nearest Moore (35.33 N, 97.49 W). From
            // then on that same detection must stay under the same ID.
            let near_moore =
                |p: &Point| crate::geo::great_circle([p.lon, p.lat], [-97.49, 35.33]).0;
            match &moore_id {
                None => {
                    moore_id = tracks
                        .iter()
                        .flat_map(|t| t.points.iter().map(move |p| (t.id, p)))
                        .filter(|(_, p)| p.tier.is_some())
                        .min_by(|a, b| near_moore(a.1).total_cmp(&near_moore(b.1)))
                        .map(|(id, p)| (id, key(p)));
                }
                Some((id, k0)) => {
                    let holder = tracks
                        .iter()
                        .find(|t| t.points.iter().any(|p| key(p) == *k0))
                        .expect("the first detection is still in a track");
                    assert_eq!(holder.id, *id, "Moore changed ID after {k} scans");
                }
            }
        }
        let (id, _) = moore_id.expect("Moore found");
        let moore = tracks.iter().find(|t| t.id == id).unwrap();
        let s = moore.stats();
        for p in &moore.points {
            println!(
                "#{} {} {:>16} score {:.2} shear {:.4} depth {:.1} vrot {:?} cc {:?}",
                moore.id,
                p.time.format("%H:%M:%S"),
                p.tier.map_or("-", |t| t.label()),
                p.score,
                p.max_shear,
                p.depth_km,
                p.vrot_ms,
                p.mean_cc
            );
        }
        println!("{s:#?}");
        println!("{} tornado tracks in all", tracks.len());
        // One tornado through (nearly) every scan, not a run of fragments.
        assert!(s.scans + 1 >= n, "{s:?}");
        assert!(s.verdict_scans >= 6, "{s:?}");
        assert!(s.peak_tier >= Some(Tier::Debris), "{s:?}");
    }
}

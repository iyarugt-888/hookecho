//! Vertical cross-sections (RHI-style) sampled from a volume's stacked tilts.
//!
//! Given all elevation tilts of one moment as [`BinnedSweep`]s and a ground line A→B, this
//! reconstructs a distance×height panel: for each column (a point along the line) it samples every
//! tilt's beam that passes overhead — using the 4/3-earth beam-height model — then fills the
//! height axis by interpolating between the bracketing tilt beams.

use crate::level2::BinnedSweep;

const R_EARTH_KM: f64 = crate::beam_geometry::EARTH_RADIUS_M / 1_000.0;
/// Standard-atmosphere effective earth radius (4/3 earth) for beam propagation.
pub const R_EFF_KM: f64 = crate::beam_geometry::EFFECTIVE_EARTH_RADIUS_M / 1_000.0;

/// A reconstructed vertical cross-section. `dbz` is row-major `rows × cols`; row 0 is the top of
/// the panel (highest altitude), column 0 is endpoint A. `None` = no beam coverage.
pub struct CrossSection {
    pub cols: usize,
    pub rows: usize,
    pub max_height_km: f32,
    pub length_km: f64,
    pub dbz: Vec<Option<f32>>,
    /// Parallel to `dbz`: `true` where a cell's value came from real interpolation between two
    /// tilts' beams; `false` where `dbz` is `None` (no coverage at all) *or* where it holds a
    /// value only because [`sample_profile`] extended the nearest real beam sample up to 1.5 km
    /// past it, to avoid a hard edge at the coverage boundary. ROADMAP_NEW C3's "warn when a
    /// sampled feature is below/above sampled beam coverage": that extension reads as real data
    /// at a glance, and this is what lets a caller (the cross-section window's hover readout)
    /// say so rather than imply a beam actually passed through the point.
    pub beam_covered: Vec<bool>,
    /// suggestions.md §3.2 / ROADMAP_NEW C3: one line per tilt actually present in the volume,
    /// for a "beam-rise" overlay drawn atop the panel — the same curve a beam-vs-terrain diagram
    /// draws, so an analyst can see directly why a feature reads weaker/absent higher up the
    /// panel: the beam has climbed clear of it, not that the storm actually weakened there.
    pub beam_lines: Vec<BeamRiseLine>,
}

/// One tilt's beam-centre height (km) at each column of a [`CrossSection`]'s panel, aligned with
/// its `cols` so the two can be drawn on the same axes with no further transform.
#[derive(Debug, Clone)]
pub struct BeamRiseLine {
    pub elevation_deg: f32,
    /// `None` at a column where this tilt's beam has already climbed above the panel's
    /// `max_height_km` — nothing to draw there, not a height of zero.
    pub height_km: Vec<Option<f32>>,
}

impl CrossSection {
    pub fn at(&self, col: usize, row: usize) -> Option<f32> {
        self.dbz.get(row * self.cols + col).copied().flatten()
    }

    /// Whether `at(col, row)` (when `Some`) reflects real interpolation between two tilts' beams,
    /// as opposed to the nearest real sample held over past the true coverage boundary. Meaningless
    /// where `at` is already `None` — that's already the plainer "no coverage at all" case.
    pub fn is_covered(&self, col: usize, row: usize) -> bool {
        self.beam_covered
            .get(row * self.cols + col)
            .copied()
            .unwrap_or(false)
    }

    /// The slice as a CSV grid: a header of distances (km) along the cut, then one row per height,
    /// top down, the same order the picture is drawn in. Empty cells are gaps in beam coverage,
    /// not zero reflectivity.
    pub fn to_csv(&self) -> String {
        let mut s = String::from("height_km");
        for c in 0..self.cols {
            let km = self.length_km * c as f64 / (self.cols - 1).max(1) as f64;
            s.push_str(&format!(",{km:.2}"));
        }
        s.push('\n');
        for r in 0..self.rows {
            let h = self.max_height_km * (1.0 - r as f32 / (self.rows - 1).max(1) as f32);
            s.push_str(&format!("{h:.2}"));
            for c in 0..self.cols {
                match self.at(c, r) {
                    Some(v) => s.push_str(&format!(",{v:.1}")),
                    None => s.push(','),
                }
            }
            s.push('\n');
        }
        s
    }
}

/// 4/3-earth beam height (km) at slant range `slant_km` and elevation `elev_deg`.
pub fn beam_height_km(slant_km: f64, elev_deg: f64) -> f64 {
    crate::beam_geometry::beam_point(slant_km * 1_000.0, elev_deg, 0.0).height_above_radar_m
        / 1_000.0
}

/// Slant range (km) to the point where the `elev_deg` beam passes over a ground range of
/// `ground_km`, under the same 4/3-earth model as [`beam_height_km`].
///
/// This replaces `ground_km / cos(elev)`, which is the flat-earth answer. Under the 4/3-earth
/// model the ground arc subtends an angle at the earth's centre, and the beam climbs away from
/// the surface as it goes; the closed form falls out of the plane triangle formed by the earth's
/// centre, the radar and the target:
///
/// ```text
///     theta = ground_km / R_eff              (angle subtended at the centre)
///     slant = R_eff * sin(theta) / cos(elev + theta)
/// ```
///
/// As `R_eff` grows the angle vanishes and this collapses back to `ground_km / cos(elev)`, which
/// is why the old approximation was good close in and drifted with range.
pub fn slant_from_ground_km(ground_km: f64, elev_deg: f64) -> f64 {
    let theta = ground_km / R_EFF_KM;
    let denom = (elev_deg.to_radians() + theta).cos();
    if denom.abs() < 1e-9 {
        return ground_km;
    }
    R_EFF_KM * theta.sin() / denom
}

/// Ground range (km) under the beam at slant range `slant_km` — the inverse of
/// [`slant_from_ground_km`], used to check it.
pub fn ground_from_slant_km(slant_km: f64, elev_deg: f64) -> f64 {
    crate::beam_geometry::beam_point(slant_km * 1_000.0, elev_deg, 0.0).ground_range_m / 1_000.0
}

/// Great-circle distance (km) and initial bearing (deg from north) from `(lon0,lat0)` to `(lon,lat)`.
pub(crate) fn dist_bearing(lon0: f64, lat0: f64, lon: f64, lat: f64) -> (f64, f64) {
    let (p0, p1) = (lat0.to_radians(), lat.to_radians());
    let dl = (lon - lon0).to_radians();
    let a = (p1.sin() * p0.sin()) + (p1.cos() * p0.cos() * dl.cos());
    let dist = R_EARTH_KM * a.clamp(-1.0, 1.0).acos();
    let y = dl.sin() * p1.cos();
    let x = p0.cos() * p1.sin() - p0.sin() * p1.cos() * dl.cos();
    let brg = y.atan2(x).to_degrees().rem_euclid(360.0);
    (dist, brg)
}

/// The data index of the gate `s`'s beam passes over at ground range `ground_km`, azimuth `az`
/// (deg from north), and that gate's slant range (km) — nearest gate in range, the azimuth bin the
/// point falls in. `None` past either end of the sweep. Every vertical profile in this crate
/// (cross-sections, derived products, column user products) samples through this one rule.
/// The index into `s.data` of the gate over the ground point `ground_km` out at compass azimuth
/// `az`, or `None` beyond the sweep.
pub fn gate_index(s: &BinnedSweep, ground_km: f64, az: f64) -> Option<usize> {
    gate_over_ground(s, ground_km, az).map(|(i, _)| i)
}

pub(crate) fn gate_over_ground(s: &BinnedSweep, ground_km: f64, az: f64) -> Option<(usize, f64)> {
    if s.az_bins == 0 || s.gate_count == 0 {
        return None;
    }
    let slant = slant_from_ground_km(ground_km, s.elevation_deg as f64);
    let gate =
        ((slant - s.first_gate_km as f64) / s.gate_interval_km.max(f32::EPSILON) as f64).round();
    if gate < 0.0 || gate as usize >= s.gate_count {
        return None;
    }
    let bin = ((az / 360.0 * s.az_bins as f64) as usize) % s.az_bins;
    let cell = bin * s.gate_count + gate as usize;
    (cell < s.data.len()).then_some((cell, slant))
}

/// Sample every tilt's beam passing over one ground point, as `(height_km, value)` sorted by
/// height. `out` is cleared first so callers can reuse one buffer across a whole grid.
///
/// This is the vertical profile at a point: cross-sections walk it along a line, derived products
/// ([`crate::derived`]) integrate it over a grid.
pub(crate) fn column_samples(
    sweeps: &[BinnedSweep],
    ground_km: f64,
    az: f64,
    out: &mut Vec<(f64, f32)>,
) {
    out.clear();
    for s in sweeps {
        let Some((cell, slant)) = gate_over_ground(s, ground_km, az) else {
            continue;
        };
        let idx = s.data[cell];
        if idx < 2 {
            continue; // 0/1 = no data / below threshold
        }
        let h = beam_height_km(slant, s.elevation_deg as f64);
        let v = s.value_min + (idx as f32 - 2.0) / 253.0 * (s.value_max - s.value_min);
        out.push((h, v));
    }
    out.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
}

/// What a volume holds at one point of the air.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointSample {
    /// A measured value. `between` is true when two beams bracket the height, false when the
    /// nearest beam's value was carried up to 1.5 km past it.
    Value { value: f32, between: bool },
    /// A beam passed here and measured nothing above the radar's threshold.
    BelowThreshold,
    /// A beam passed here but the echo could not be placed in range.
    RangeFolded,
    /// No beam passed here: not scanned, so nothing is known.
    NotScanned,
}

/// The reading at a point, with the beam that decided it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointReading {
    pub sample: PointSample,
    /// Elevation, beam-centre height (km above the radar) and time (ms since 1970, `None` when
    /// the sweep has no timing) of the nearest beam over the point, if one reaches it.
    pub beam: Option<(f32, f64, Option<i64>)>,
}

/// Read the volume at `ground_km` out, compass `az`, `height_km` above the radar: the value a
/// cross-section or the 3D grid shows there, and where they show nothing, why.
pub fn read_point(sweeps: &[BinnedSweep], ground_km: f64, az: f64, height_km: f64) -> PointReading {
    /// Half of a WSR-88D's half-power beamwidth, degrees.
    const HALF_BEAM_DEG: f64 = 0.475;
    // (height, half thickness, code, elevation, time) of every beam over the point. A row no
    // radial was written to was not scanned.
    let mut beams: Vec<(f64, f64, u8, f32, Option<i64>)> = sweeps
        .iter()
        .filter_map(|s| {
            let (cell, slant) = gate_over_ground(s, ground_km, az)?;
            let time = s.bin_time_ms.get(cell / s.gate_count).copied();
            if time == Some(0) {
                return None;
            }
            let height = beam_height_km(slant, s.elevation_deg as f64);
            let half = slant * HALF_BEAM_DEG.to_radians().tan();
            Some((height, half, s.data[cell], s.elevation_deg, time))
        })
        .collect();
    beams.sort_by(|a, b| a.0.total_cmp(&b.0));
    let nearest = beams
        .iter()
        .min_by(|a, b| (a.0 - height_km).abs().total_cmp(&(b.0 - height_km).abs()));
    let beam = nearest.map(|b| (b.3, b.0, b.4));
    let mut values = Vec::with_capacity(sweeps.len());
    column_samples(sweeps, ground_km, az, &mut values);
    let sample = match sample_profile(&values, height_km) {
        (Some(value), between) => PointSample::Value { value, between },
        (None, _) => {
            // The same reach a value has: inside a beam, or between two no more than 4 km apart.
            let inside = nearest.is_some_and(|b| (b.0 - height_km).abs() <= b.1);
            let bracketed = beams
                .windows(2)
                .any(|w| w[0].0 <= height_km && height_km <= w[1].0 && w[1].0 - w[0].0 <= 4.0);
            match nearest {
                Some(b) if inside || bracketed => {
                    if b.2 == 1 {
                        PointSample::RangeFolded
                    } else {
                        PointSample::BelowThreshold
                    }
                }
                _ => PointSample::NotScanned,
            }
        }
    };
    PointReading { sample, beam }
}

/// [`read_point`] at a place, measured from the sweeps' own radar as [`build`] measures.
pub fn read_at(sweeps: &[BinnedSweep], lon: f64, lat: f64, height_km: f64) -> PointReading {
    let Some(s) = sweeps.first() else {
        return PointReading {
            sample: PointSample::NotScanned,
            beam: None,
        };
    };
    let (ground, az) = dist_bearing(s.radar_lon as f64, s.radar_lat as f64, lon, lat);
    read_point(sweeps, ground, az, height_km)
}

/// Build a cross-section along the ground line A→B (both `(lon, lat)`), sampling all `sweeps`.
/// Returns `None` if there are no sweeps.
pub fn build(
    sweeps: &[BinnedSweep],
    a: (f64, f64),
    b: (f64, f64),
    cols: usize,
    rows: usize,
    max_height_km: f32,
) -> Option<CrossSection> {
    let s0 = sweeps.first()?;
    let (rlon, rlat) = (s0.radar_lon as f64, s0.radar_lat as f64);
    let cols = cols.max(2);
    let rows = rows.max(2);
    let length_km = dist_bearing(a.0, a.1, b.0, b.1).0;
    let mut dbz = vec![None; cols * rows];
    let mut beam_covered = vec![false; cols * rows];
    let mut samples: Vec<(f64, f32)> = Vec::with_capacity(sweeps.len());

    // One beam-rise line per distinct elevation. A SAILS/MRLE volume repeats a low tilt several
    // times within one volume; those repeats share the same angle and so the same geometry, and
    // would otherwise draw the identical line on top of itself `sweeps.len()` times.
    let mut elevations: Vec<f32> = sweeps.iter().map(|s| s.elevation_deg).collect();
    elevations.sort_by(f32::total_cmp);
    elevations.dedup_by(|a, b| (*a - *b).abs() < 0.05);
    let mut beam_lines: Vec<BeamRiseLine> = elevations
        .iter()
        .map(|&elevation_deg| BeamRiseLine {
            elevation_deg,
            height_km: vec![None; cols],
        })
        .collect();

    for i in 0..cols {
        let t = i as f64 / (cols - 1) as f64;
        let plon = a.0 + (b.0 - a.0) * t;
        let plat = a.1 + (b.1 - a.1) * t;
        let (ground_km, az) = dist_bearing(rlon, rlat, plon, plat);

        // One sample per tilt whose beam reaches this ground range and has data at (az, range).
        column_samples(sweeps, ground_km, az, &mut samples);

        for r in 0..rows {
            let hr = max_height_km as f64 * (1.0 - r as f64 / (rows - 1) as f64); // row 0 = top
            let (v, covered) = sample_profile(&samples, hr);
            dbz[r * cols + i] = v;
            beam_covered[r * cols + i] = covered;
        }

        // The beam-rise line is *radar-relative* geometry — how high this tilt's beam is above
        // the ground at this column's actual ground range from the radar — which is not the same
        // axis as "distance along A→B" whenever the cut line doesn't pass through the radar. The
        // panel's own x-axis is A→B, so the line is stored per-column exactly like `dbz` is; the
        // geometry underneath still comes from `ground_km`, matching what `column_samples` above
        // used to decide which gate was sampled into this same column.
        for line in &mut beam_lines {
            let e = line.elevation_deg as f64;
            let h = beam_height_km(slant_from_ground_km(ground_km, e), e);
            line.height_km[i] = (h <= max_height_km as f64).then_some(h as f32);
        }
    }

    Some(CrossSection {
        cols,
        rows,
        max_height_km,
        length_km,
        dbz,
        beam_covered,
        beam_lines,
    })
}

/// Interpolate the vertical profile at height `hr` (km): linear between the two bracketing tilt
/// beams when the gap is reasonable (< 4 km), nearest within 1.5 km at the panel edges, else None.
///
/// The second element of the result is whether this is real coverage (linear interpolation
/// between two beams that actually bracket `hr`) as opposed to a nearest-sample extension past the
/// true boundary — `false` whenever the first element is `None` too, so a caller can match on the
/// value alone and only consult this when it wants to. See [`CrossSection::beam_covered`].
pub(crate) fn sample_profile(samples: &[(f64, f32)], hr: f64) -> (Option<f32>, bool) {
    if samples.is_empty() {
        return (None, false);
    }
    // Below the lowest / above the highest beam: use the nearest if it's close. This is a filled
    // pixel with no beam actually passing through it — never "covered".
    if hr <= samples[0].0 {
        return ((samples[0].0 - hr < 1.5).then_some(samples[0].1), false);
    }
    if hr >= samples[samples.len() - 1].0 {
        let last = samples[samples.len() - 1];
        return ((hr - last.0 < 1.5).then_some(last.1), false);
    }
    // Between two beams: linear interpolate if the vertical gap isn't a huge void.
    for w in samples.windows(2) {
        let (h0, v0) = w[0];
        let (h1, v1) = w[1];
        if hr >= h0 && hr <= h1 {
            if h1 - h0 > 4.0 {
                return (None, false);
            }
            let k = ((hr - h0) / (h1 - h0)) as f32;
            return (Some(v0 + (v1 - v0) * k), true);
        }
    }
    (None, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal binned sweep for beam-rise geometry tests, which don't care what the sweep's
    /// data actually says — only its elevation and where its radar sits.
    fn fixture_sweep(elevation_deg: f32, radar_lon: f32, radar_lat: f32) -> BinnedSweep {
        let (az_bins, gate_count) = (16usize, 4usize);
        BinnedSweep {
            moment: crate::level2::Moment::Reflectivity,
            az_bins,
            gate_count,
            data: vec![0u8; az_bins * gate_count],
            first_gate_km: 0.0,
            gate_interval_km: 1.0,
            radar_lat,
            radar_lon,
            elevation_deg,
            value_min: -30.0,
            value_max: 75.0,
            ..Default::default()
        }
    }

    #[test]
    fn a_point_says_zero_nothing_folded_or_not_scanned() {
        let sweep = |elevation: f32, code: u8, time: i64| {
            let mut s = fixture_sweep(elevation, -97.0, 35.0);
            s.gate_count = 200;
            s.data = vec![code; s.az_bins * s.gate_count];
            s.bin_time_ms = vec![time; s.az_bins];
            s
        };
        // 0 dBZ on this sweep's scale: a real measurement, not an absence.
        let zero = 2 + (30.0f32 / 105.0 * 253.0).round() as u8;
        let at = |sweeps: &[BinnedSweep], h: f64| read_point(sweeps, 60.0, 90.0, h);
        let low = beam_height_km(slant_from_ground_km(60.0, 0.5), 0.5);
        let high = beam_height_km(slant_from_ground_km(60.0, 2.4), 2.4);

        let echo = [sweep(0.5, zero, 1_000), sweep(2.4, zero, 2_000)];
        let mid = at(&echo, (low + high) / 2.0);
        let PointSample::Value { value, between } = mid.sample else {
            panic!("{mid:?}");
        };
        assert!(value.abs() < 0.3 && between, "{value}");
        assert_eq!(at(&echo, high).beam.unwrap().2, Some(2_000));

        let quiet = [sweep(0.5, 0, 1_000), sweep(2.4, 0, 2_000)];
        let quiet_mid = at(&quiet, (low + high) / 2.0).sample;
        assert_eq!(quiet_mid, PointSample::BelowThreshold);
        assert_eq!(at(&quiet, 15.0).sample, PointSample::NotScanned);
        assert_eq!(
            at(&[sweep(0.5, 1, 1)], low).sample,
            PointSample::RangeFolded
        );
        // A row no radial wrote, and ground past the last gate.
        assert_eq!(at(&[sweep(0.5, 0, 0)], low).sample, PointSample::NotScanned);
        let far = read_point(&quiet, 400.0, 90.0, 3.0);
        assert_eq!((far.sample, far.beam), (PointSample::NotScanned, None));
    }

    #[test]
    fn a_point_reads_what_the_section_draws() {
        let mut low = fixture_sweep(0.5, -97.0, 35.0);
        low.gate_count = 120;
        low.data = (0..low.az_bins * 120).map(|i| (i % 251) as u8).collect();
        let mut high = low.clone();
        high.elevation_deg = 2.4;
        let sweeps = [low, high];
        let end =
            |km: f64| crate::beam_geometry::destination_lonlat(-97.0, 35.0, 80.0, km * 1_000.0);
        let xs = build(&sweeps, end(10.0), end(90.0), 40, 30, 6.0).unwrap();
        for col in 0..40 {
            let (a, b) = (end(10.0), end(90.0));
            let t = col as f64 / 39.0;
            let (g, az) = dist_bearing(
                -97.0f32 as f64,
                35.0,
                a.0 + (b.0 - a.0) * t,
                a.1 + (b.1 - a.1) * t,
            );
            for row in 0..30 {
                let h = 6.0 * (1.0 - row as f64 / 29.0);
                let got = match read_point(&sweeps, g, az, h).sample {
                    PointSample::Value { value, .. } => Some(value),
                    _ => None,
                };
                assert_eq!(got, xs.at(col, row), "col {col} row {row}");
            }
        }
    }

    /// A SAILS/MRLE volume repeats a low tilt several times; the overlay must draw one line for
    /// that angle, not one per repeated sweep on top of itself.
    #[test]
    fn beam_lines_cover_every_distinct_elevation_once() {
        let (rlon, rlat) = (-97.0f32, 35.0f32);
        let sweeps = vec![
            fixture_sweep(0.5, rlon, rlat),
            fixture_sweep(0.5, rlon, rlat), // repeated low cut
            fixture_sweep(4.0, rlon, rlat),
        ];
        let (blon, blat) =
            crate::beam_geometry::destination_lonlat(rlon as f64, rlat as f64, 90.0, 100_000.0);
        let xs = build(
            &sweeps,
            (rlon as f64, rlat as f64),
            (blon, blat),
            10,
            10,
            15.0,
        )
        .unwrap();
        let elevs: Vec<f32> = xs.beam_lines.iter().map(|l| l.elevation_deg).collect();
        assert_eq!(elevs, vec![0.5, 4.0]);
    }

    /// The line has to be the same geometry the rest of this module already trusts — not a second,
    /// independent calculation that happens to look similar.
    #[test]
    fn beam_line_height_matches_beam_height_km() {
        let (rlon, rlat) = (-97.0f32, 35.0f32);
        let sweeps = vec![fixture_sweep(0.5, rlon, rlat)];
        let (blon, blat) =
            crate::beam_geometry::destination_lonlat(rlon as f64, rlat as f64, 90.0, 100_000.0);
        let xs = build(
            &sweeps,
            (rlon as f64, rlat as f64),
            (blon, blat),
            5,
            5,
            15.0,
        )
        .unwrap();
        let line = &xs.beam_lines[0];
        // Column 0 sits at the radar itself: zero ground range, zero beam height (up to the
        // floating-point noise `dist_bearing`'s acos(~1.0) leaves at zero distance).
        assert!(line.height_km[0].unwrap() < 1e-3, "{:?}", line.height_km[0]);
        let expected = beam_height_km(slant_from_ground_km(xs.length_km, 0.5), 0.5) as f32;
        assert!(
            (line.height_km[4].unwrap() - expected).abs() < 1e-4,
            "{:?} vs {expected}",
            line.height_km[4]
        );
    }

    /// Once a tilt's beam has climbed above the panel's own ceiling there is nothing there to
    /// draw — the line has to stop, not report a height it never actually reached inside the
    /// panel (or worse, one clamped to the ceiling, which would draw a false flat line).
    #[test]
    fn beam_line_height_is_none_once_the_beam_climbs_above_the_panel() {
        let (rlon, rlat) = (-97.0f32, 35.0f32);
        let sweeps = vec![fixture_sweep(19.5, rlon, rlat)]; // steepest common VCP tilt
        let (blon, blat) =
            crate::beam_geometry::destination_lonlat(rlon as f64, rlat as f64, 90.0, 200_000.0);
        let xs = build(&sweeps, (rlon as f64, rlat as f64), (blon, blat), 5, 5, 3.0).unwrap();
        let line = &xs.beam_lines[0];
        assert!(line.height_km[0].unwrap() < 1e-3, "{:?}", line.height_km[0]);
        assert!(
            line.height_km[4].is_none(),
            "expected a 19.5° beam to have climbed above 3 km by 200 km out, got {:?}",
            line.height_km[4]
        );
    }

    #[test]
    fn csv_grid_matches_the_slice() {
        let xs = CrossSection {
            cols: 2,
            rows: 3,
            max_height_km: 12.0,
            length_km: 40.0,
            dbz: vec![None, Some(5.0), None, None, Some(50.0), None],
            beam_covered: vec![false; 6],
            beam_lines: Vec::new(),
        };
        let csv = xs.to_csv();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "height_km,0.00,40.00");
        assert_eq!(lines[1], "12.00,,5.0", "row 0 is the top of the panel");
        assert_eq!(lines[2], "6.00,,");
        assert_eq!(lines[3], "0.00,50.0,");
    }

    #[test]
    fn beam_rises_with_range_and_elevation() {
        // Higher elevation and longer range both lift the beam.
        assert!(beam_height_km(100.0, 0.5) > beam_height_km(50.0, 0.5));
        assert!(beam_height_km(100.0, 4.0) > beam_height_km(100.0, 0.5));
        // Near the radar at low tilt the beam is near the surface.
        assert!(beam_height_km(10.0, 0.5) < 0.5);
    }

    #[test]
    fn profile_interpolates_between_beams() {
        let s = vec![(1.0, 20.0f32), (3.0, 40.0)];
        assert_eq!(sample_profile(&s, 2.0), (Some(30.0), true)); // midpoint, real coverage
        assert_eq!(sample_profile(&s, 10.0), (None, false)); // far above top beam
    }

    /// A height right at the edge of coverage still gets a value (the "nearest, if close" rule),
    /// but that value is a held-over sample rather than a beam actually passing through it —
    /// ROADMAP_NEW C3's "warn when a sampled feature is below/above sampled beam coverage" needs
    /// exactly this distinction to tell the two apart.
    #[test]
    fn a_held_over_edge_sample_is_not_marked_covered() {
        let s = vec![(1.0, 20.0f32), (3.0, 40.0)];
        // 0.2 km below the lowest beam: close enough to hold over, but no beam is actually there.
        let (value, covered) = sample_profile(&s, 0.8);
        assert_eq!(value, Some(20.0));
        assert!(
            !covered,
            "held over from the nearest beam, not real coverage"
        );
    }

    /// The slant/ground conversion has to round-trip, or the cross-section is sampling the wrong
    /// gate and drawing it at the wrong height.
    #[test]
    fn slant_and_ground_range_are_inverses() {
        for elev in [0.5_f64, 1.5, 4.3, 10.0, 19.5] {
            for ground in [1.0_f64, 10.0, 50.0, 100.0, 200.0, 300.0] {
                let slant = slant_from_ground_km(ground, elev);
                let back = ground_from_slant_km(slant, elev);
                assert!(
                    (back - ground).abs() < 0.01,
                    "elev {elev} ground {ground}: round-tripped to {back}"
                );
                // The beam never gets closer than the ground range it covers.
                assert!(slant >= ground - 1e-6, "elev {elev} ground {ground}");
            }
        }
    }

    /// What the flat-earth approximation this replaced actually cost. Close in it was right to
    /// centimetres; at long range it put the sample in the wrong gate.
    #[test]
    fn the_flat_earth_approximation_drifts_with_range() {
        let flat = |g: f64, e: f64| g / e.to_radians().cos();
        assert!((slant_from_ground_km(10.0, 0.5) - flat(10.0, 0.5)).abs() < 0.01);
        // A quarter-kilometre gate is 250 m wide. The error grows with both range and tilt: at
        // 0.5° it stays inside a gate all the way out, but the upper tilts of a VCP walk clear of
        // one — at 4.3° and 230 km the old formula was two gates out, so the cross-section read
        // the wrong gate *and* drew it at the wrong height.
        let err = (slant_from_ground_km(230.0, 4.3) - flat(230.0, 4.3)).abs();
        assert!(
            err > 0.5,
            "expected a multi-gate error at long range, got {err} km"
        );
        // And still under a gate where most interrogation happens.
        assert!((slant_from_ground_km(100.0, 0.5) - flat(100.0, 0.5)).abs() < 0.25);
    }
}

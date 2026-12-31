//! CAPPI (constant-altitude PPI) per cell, with the height datum and the coverage stated.
//!
//! A CAPPI cell is one of three things, and they are kept apart:
//!
//! - **echo**: a beam at that height saw something (dBZ);
//! - **no echo**: a beam at that height saw nothing above threshold;
//! - **no coverage**: no beam passes through that height there. This is the cone of silence above
//!   the top tilt near the radar, the space under the lowest beam far out, and the gaps between
//!   widely spaced tilts at long range. A direction a tilt recorded no radial in is not covered by it.
//!
//! The old window-only slice (`volume3d::cappi`) dropped below-threshold gates before
//! interpolating. A tilt that saw nothing between two that saw rain was skipped, and the slice
//! painted rain through the dry beam. Here a dry beam stays dry. Two echo beams bracketing the
//! height interpolate in dBZ; a dry beam and a wet one give the nearer beam's state, never an
//! invented gradient.

use crate::level2::BinnedSweep;
use crate::xsection::{beam_height_km, gate_over_ground, scanned};

/// What a CAPPI cell holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cell {
    /// Reflectivity, dBZ.
    Echo(f32),
    /// A beam passes through this height here and saw nothing above threshold.
    NoEcho,
    /// No beam passes through this height here.
    NoCoverage,
}

/// What a CAPPI altitude is measured from.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum HeightDatum {
    /// Above the radar antenna (the beam-height model's own frame).
    AboveRadar,
    /// Above mean sea level; needs the antenna's height (m MSL) to convert.
    AboveSeaLevel,
}

impl HeightDatum {
    pub fn label(self) -> &'static str {
        match self {
            HeightDatum::AboveRadar => "above radar",
            HeightDatum::AboveSeaLevel => "MSL",
        }
    }

    /// The altitude above the antenna for `alt_km` in this datum, given the antenna's height in
    /// metres MSL. `None` for MSL without an antenna height: a CAPPI never guesses its datum.
    pub fn above_radar_km(self, alt_km: f64, antenna_m_msl: Option<f64>) -> Option<f64> {
        match self {
            HeightDatum::AboveRadar => Some(alt_km),
            HeightDatum::AboveSeaLevel => antenna_m_msl.map(|h| alt_km - h / 1000.0),
        }
    }
}

/// Half-power beamwidth used for "does a beam pass through this height" (degrees). The WSR-88D
/// is specified at under 1°; 0.95° is the figure Py-ART and the NEXRAD ICD use for coverage.
pub const BEAMWIDTH_DEG: f64 = 0.95;

/// Two beams more than this far apart vertically do not bracket a height: the space between them
/// is a gap, not an interpolation (the cross-section uses the same 4 km, `xsection`).
pub const MAX_BRACKET_KM: f64 = 4.0;

/// The CAPPI cell `alt_arl_km` above the antenna over the ground point `ground_km` from the radar
/// at compass azimuth `az_deg`.
pub fn cell(sweeps: &[BinnedSweep], ground_km: f64, az_deg: f64, alt_arl_km: f64) -> Cell {
    // (beam centre height, beam half-thickness, value or None for no echo), lowest first.
    let mut beams: Vec<(f64, f64, Option<f32>)> = Vec::with_capacity(sweeps.len());
    for s in sweeps {
        let Some((idx, slant)) = gate_over_ground(s, ground_km, az_deg) else {
            continue;
        };
        let code = s.data[idx];
        if code == 1 || !scanned(s, idx) {
            continue; // range folded, or no radial here: this beam does not say what is there
        }
        let e = s.elevation_deg as f64;
        let h = beam_height_km(slant, e);
        let half = slant * (BEAMWIDTH_DEG.to_radians() / 2.0).tan();
        let v = (code >= 2)
            .then(|| s.value_min + (code as f32 - 2.0) / 253.0 * (s.value_max - s.value_min));
        beams.push((h, half, v));
    }
    if beams.is_empty() {
        return Cell::NoCoverage;
    }
    beams.sort_by(|a, b| a.0.total_cmp(&b.0));
    let state = |v: Option<f32>| v.map_or(Cell::NoEcho, Cell::Echo);

    // Inside a beam: that beam's reading (the nearest centre when beams overlap).
    if let Some(b) = beams
        .iter()
        .filter(|b| (alt_arl_km - b.0).abs() <= b.1)
        .min_by(|a, b| {
            (alt_arl_km - a.0)
                .abs()
                .total_cmp(&(alt_arl_km - b.0).abs())
        })
    {
        return state(b.2);
    }
    // Between two beams close enough to bracket it.
    let upper = beams.iter().position(|b| b.0 >= alt_arl_km);
    let (Some(u), true) = (upper, upper.is_some_and(|u| u > 0)) else {
        return Cell::NoCoverage; // under the lowest beam or over the highest
    };
    let (lo, hi) = (beams[u - 1], beams[u]);
    if hi.0 - lo.0 > MAX_BRACKET_KM {
        return Cell::NoCoverage;
    }
    match (lo.2, hi.2) {
        (Some(a), Some(b)) => {
            let k = ((alt_arl_km - lo.0) / (hi.0 - lo.0)) as f32;
            Cell::Echo(a + (b - a) * k)
        }
        (None, None) => Cell::NoEcho,
        _ => {
            if alt_arl_km - lo.0 <= hi.0 - alt_arl_km {
                state(lo.2)
            } else {
                state(hi.2)
            }
        }
    }
}

/// Great-circle ground distance (km) and initial compass bearing (degrees) from the radar at
/// (`rlat`, `rlon`) to (`lat`, `lon`).
pub fn polar_from(rlat: f64, rlon: f64, lat: f64, lon: f64) -> (f64, f64) {
    let (p1, p2) = (rlat.to_radians(), lat.to_radians());
    let dl = (lon - rlon).to_radians();
    let a = ((p2 - p1) / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    let km = 6371.0 * 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
    let y = dl.sin() * p2.cos();
    let x = p1.cos() * p2.sin() - p1.sin() * p2.cos() * dl.cos();
    (km, y.atan2(x).to_degrees().rem_euclid(360.0))
}

/// An `n × n` CAPPI over whatever points `at(col, row)` names (lat, lon), at `alt_arl_km` above
/// the antenna, with what it covered.
pub struct Grid {
    pub n: usize,
    pub alt_arl_km: f64,
    pub cells: Vec<Cell>,
    /// Cells with echo, no echo, and no coverage.
    pub counts: [usize; 3],
}

pub fn grid(
    sweeps: &[BinnedSweep],
    alt_arl_km: f64,
    n: usize,
    at: impl Fn(usize, usize) -> (f64, f64),
) -> Option<Grid> {
    let first = sweeps.first()?;
    let (rlat, rlon) = (first.radar_lat as f64, first.radar_lon as f64);
    let mut cells = Vec::with_capacity(n * n);
    let mut counts = [0; 3];
    for row in 0..n {
        for col in 0..n {
            let (lat, lon) = at(col, row);
            let (km, az) = polar_from(rlat, rlon, lat, lon);
            let c = cell(sweeps, km, az, alt_arl_km);
            counts[match c {
                Cell::Echo(_) => 0,
                Cell::NoEcho => 1,
                Cell::NoCoverage => 2,
            }] += 1;
            cells.push(c);
        }
    }
    Some(Grid {
        n,
        alt_arl_km,
        cells,
        counts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level2::Moment;

    /// A sweep at `elev` whose gates 40..60 km in the east wedge hold `code`; everything else 0.
    fn sweep(elev: f32, code: u8) -> BinnedSweep {
        let (az_bins, gate_count) = (720usize, 200usize);
        let mut data = vec![0u8; az_bins * gate_count];
        for bin in 150..210 {
            for g in 40..60 {
                data[bin * gate_count + g] = code;
            }
        }
        let (value_min, value_max) = Moment::Reflectivity.value_range();
        BinnedSweep {
            moment: Moment::Reflectivity,
            az_bins,
            gate_count,
            data,
            first_gate_km: 0.0,
            gate_interval_km: 1.0,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: elev,
            value_min,
            value_max,
            ..Default::default()
        }
    }

    fn h(km: f64, elev: f32) -> f64 {
        beam_height_km(
            crate::xsection::slant_from_ground_km(km, elev as f64),
            elev as f64,
        )
    }

    #[test]
    fn inside_a_beam_reads_that_beam_and_a_dry_beam_stays_dry() {
        let s = [sweep(0.5, 200), sweep(1.5, 0), sweep(2.4, 200)];
        // 50 km east: the 1.5° beam centre is dry; the old slice interpolated 0.5° and 2.4° rain
        // straight through it.
        let mid = h(50.0, 1.5);
        assert_eq!(cell(&s, 50.0, 90.0, mid), Cell::NoEcho);
        assert!(matches!(cell(&s, 50.0, 90.0, h(50.0, 0.5)), Cell::Echo(v) if v > 40.0));
        // West: beams pass through, nothing there.
        assert_eq!(cell(&s, 50.0, 270.0, mid), Cell::NoEcho);
    }

    #[test]
    fn between_two_wet_beams_interpolates_and_a_mixed_pair_takes_the_nearer() {
        let wet = [sweep(0.5, 100), sweep(2.4, 200)];
        let (lo, hi) = (h(50.0, 0.5), h(50.0, 2.4));
        let mid = (lo + hi) / 2.0;
        let Cell::Echo(v) = cell(&wet, 50.0, 90.0, mid) else {
            panic!("bracketed by two wet beams");
        };
        let (a, b) = (sweep(0.5, 100), sweep(2.4, 200));
        let val = |s: &BinnedSweep, c: u8| {
            s.value_min + (c as f32 - 2.0) / 253.0 * (s.value_max - s.value_min)
        };
        assert!(v > val(&a, 100) && v < val(&b, 200), "between the two: {v}");
        let mixed = [sweep(0.5, 0), sweep(2.4, 200)];
        assert_eq!(cell(&mixed, 50.0, 90.0, lo + (hi - lo) * 0.3), Cell::NoEcho);
        assert!(matches!(
            cell(&mixed, 50.0, 90.0, lo + (hi - lo) * 0.7),
            Cell::Echo(_)
        ));
    }

    #[test]
    fn the_cone_of_silence_and_beyond_the_top_and_under_the_bottom_are_gaps() {
        let s = [sweep(0.5, 200), sweep(1.5, 200), sweep(2.4, 200)];
        // 10 km out, 8 km up: above the 2.4° beam's top edge.
        assert_eq!(cell(&s, 10.0, 90.0, 8.0), Cell::NoCoverage);
        // 150 km out, 0.3 km up: under the 0.5° beam's bottom edge.
        assert!(h(150.0, 0.5) - 150.0 * (BEAMWIDTH_DEG.to_radians() / 2.0).tan() > 0.3);
        assert_eq!(cell(&s, 150.0, 90.0, 0.3), Cell::NoCoverage);
        // Beyond the gates every tilt has: no beam at all.
        assert_eq!(cell(&s, 400.0, 90.0, 3.0), Cell::NoCoverage);
        // Folded gates say nothing: a lone folded beam is no coverage, not no echo.
        assert_eq!(
            cell(&[sweep(0.5, 1)], 50.0, 90.0, h(50.0, 0.5)),
            Cell::NoCoverage
        );
    }

    /// A direction with no radial holds the same code as clear air. It is a gap: "nothing there"
    /// may only be said where a beam looked.
    #[test]
    fn a_missing_radial_is_a_gap_and_not_clear_air() {
        let mut s = [sweep(0.5, 0), sweep(1.5, 0)];
        let at = h(50.0, 1.5);
        assert_eq!(cell(&s, 50.0, 90.0, at), Cell::NoEcho);
        for s in &mut s {
            s.bin_time_ms = vec![1; s.az_bins];
            s.bin_time_ms[170..190].fill(0); // 85 to 95 degrees
        }
        assert_eq!(cell(&s, 50.0, 90.0, at), Cell::NoCoverage);
        assert_eq!(cell(&s, 50.0, 200.0, at), Cell::NoEcho);
    }

    /// Edges of the coverage at 100 km from the beam's centre and 0.95 degree width worked out by
    /// hand: 1.461 km and 0.829 km either way for the 0.5 degree tilt.
    #[test]
    fn coverage_ends_where_the_beam_does() {
        let s = [sweep(0.5, 200)];
        for (km, covered) in [(0.62, false), (0.65, true), (2.27, true), (2.31, false)] {
            let c = cell(&s, 99.9813, 270.0, km);
            assert_eq!(c != Cell::NoCoverage, covered, "{km} km: {c:?}");
        }
    }

    #[test]
    fn datums_convert_and_msl_never_guesses() {
        assert_eq!(HeightDatum::AboveRadar.above_radar_km(3.0, None), Some(3.0));
        let k = HeightDatum::AboveSeaLevel
            .above_radar_km(3.0, Some(390.0))
            .unwrap();
        assert!((k - 2.61).abs() < 1e-9);
        assert_eq!(HeightDatum::AboveSeaLevel.above_radar_km(3.0, None), None);
    }

    #[test]
    fn polar_from_points_east_and_north() {
        let (km, az) = polar_from(35.0, -97.0, 35.0, -96.0);
        assert!(
            (km - 91.1).abs() < 0.5 && (az - 89.7).abs() < 0.5,
            "{km} {az}"
        );
        let (km, az) = polar_from(35.0, -97.0, 36.0, -97.0);
        assert!((km - 111.2).abs() < 0.5 && az.abs() < 1e-6);
    }

    #[test]
    fn a_grid_counts_echo_dry_and_gaps() {
        let s = [sweep(0.5, 200), sweep(1.5, 200), sweep(2.4, 200)];
        // 21 × 21 cells, 0.02° apart, centred 50 km east.
        let g = grid(&s, h(50.0, 1.5), 21, |c, r| {
            (
                35.0 + (10.0 - r as f64) * 0.02,
                -97.0 + 0.55 + (c as f64 - 10.0) * 0.02,
            )
        })
        .unwrap();
        assert_eq!(g.cells.len(), 441);
        assert_eq!(g.counts.iter().sum::<usize>(), 441);
        assert!(g.counts[0] > 0 && g.counts[1] > 0, "{:?}", g.counts);
    }
}

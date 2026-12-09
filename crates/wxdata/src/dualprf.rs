//! Dual-PRF velocity error correction, with the original kept and every changed gate on record.
//!
//! A dual-PRF radar alternates two pulse rates. Pairing them extends the Nyquist velocity:
//! λ·PRFh·PRFl / (4 (PRFh − PRFl)), about 32 m/s for DWD's 800/600 Hz at C band. Each radial,
//! however, is still unfolded with its own rate's Nyquist. Where that goes wrong, the gate is off
//! by an even multiple of its own Nyquist, 2·k·Vh or 2·k·Vl. The result is isolated speckles of
//! the wrong sign or speed in otherwise smooth wind.
//!
//! The correction follows the median-reference method (Joe and May 2003; Holleman and Beekhuis
//! 2003). The file records which PRF a ray used only in some formats, so both candidates are
//! tried:
//! - The reference is the median of the valid neighbours within ±4 azimuth bins (±2 rays at
//!   half-degree bins) and ±2 gates, and at least 6 are required.
//! - A gate whose difference from the reference exceeds the low-PRF Nyquist is an outlier.
//! - The outlier takes the candidate v + 2·k·Vh or v + 2·k·Vl (k = ±1, ±2) nearest the
//!   reference, inside the extended Nyquist. It is changed only when that candidate lands
//!   within half the low-PRF Nyquist of the reference.
//! - Passes repeat until nothing changes (at most eight). Each pass decides every gate afresh
//!   from its original value against the latest reference, so a correction made against a
//!   reference that bad neighbours had pulled off is undone once they are fixed.
//!
//! Gates with no echo, folded gates and gates without enough neighbours are left alone. Genuine
//! shear smaller than the low-PRF Nyquist is never touched.

use crate::level2::BinnedSweep;

/// The PRFs and wavelength a correction needs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DualPrf {
    pub high_hz: f64,
    pub low_hz: f64,
    pub wavelength_cm: f64,
}

impl DualPrf {
    /// The Nyquist velocity of one PRF, m/s.
    pub fn nyquist(&self, prf_hz: f64) -> f64 {
        self.wavelength_cm / 100.0 * prf_hz / 4.0
    }

    /// The extended (paired) Nyquist velocity, m/s.
    pub fn extended(&self) -> f64 {
        self.wavelength_cm / 100.0 * self.high_hz * self.low_hz
            / (4.0 * (self.high_hz - self.low_hz))
    }

    /// From a file's attributes: ODIM `highprf`, `lowprf` and `wavelength` (cm). `None` for a
    /// single-PRF scan (`lowprf` 0 or absent) or when any is missing.
    pub fn from_attributes(attrs: &[(String, String)]) -> Option<DualPrf> {
        let find = |suffix: &str| {
            attrs
                .iter()
                .find(|(k, _)| k.ends_with(suffix))
                .and_then(|(_, v)| v.trim().parse::<f64>().ok())
        };
        let (high_hz, low_hz) = (find("highprf")?, find("lowprf")?);
        let mut wavelength_cm = find("wavelength")?;
        if wavelength_cm < 1.0 {
            wavelength_cm *= 100.0;
        }
        (low_hz > 0.0 && high_hz > low_hz).then_some(DualPrf {
            high_hz,
            low_hz,
            wavelength_cm,
        })
    }
}

/// Neighbour window half-widths (azimuth bins, gates) and the fewest valid neighbours.
pub const WINDOW_AZ: usize = 4;
pub const WINDOW_GATES: usize = 2;
pub const MIN_NEIGHBOURS: usize = 6;
/// Passes at most; each sees the corrections before it, and it stops when nothing changes.
pub const MAX_PASSES: usize = 8;

/// One changed gate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub index: usize,
    pub original: f32,
    pub corrected: f32,
    /// The Nyquist (m/s) whose multiple was added, and the multiple.
    pub nyquist: f32,
    pub k: i32,
}

pub struct Corrected {
    pub sweep: BinnedSweep,
    /// Every changed gate, in index order.
    pub changes: Vec<Change>,
    /// Outliers before and after: gates further than the low-PRF Nyquist from their reference.
    pub outliers_before: usize,
    pub outliers_after: usize,
    pub prf: DualPrf,
}

impl Corrected {
    pub fn change_at(&self, index: usize) -> Option<&Change> {
        self.changes
            .binary_search_by_key(&index, |c| c.index)
            .ok()
            .map(|i| &self.changes[i])
    }
}

fn decode(s: &BinnedSweep, c: u8) -> f32 {
    s.value_min + (c as f32 - 2.0) / 253.0 * (s.value_max - s.value_min)
}

fn encode(s: &BinnedSweep, v: f32) -> u8 {
    let span = (s.value_max - s.value_min).max(f32::EPSILON);
    (2.0 + ((v - s.value_min) / span).clamp(0.0, 1.0) * 253.0).round() as u8
}

/// The median of the valid neighbours of gate (`bin`, `g`) in `vals`.
fn reference(vals: &[Option<f32>], bins: usize, gates: usize, bin: usize, g: usize) -> Option<f32> {
    let mut w = [0f32; (2 * WINDOW_AZ + 1) * (2 * WINDOW_GATES + 1)];
    let mut n = 0;
    for db in 0..=2 * WINDOW_AZ {
        let b = (bin + bins + db - WINDOW_AZ) % bins;
        for gg in g.saturating_sub(WINDOW_GATES)..=(g + WINDOW_GATES).min(gates - 1) {
            if b == bin && gg == g {
                continue;
            }
            if let Some(v) = vals[b * gates + gg] {
                w[n] = v;
                n += 1;
            }
        }
    }
    if n < MIN_NEIGHBOURS {
        return None;
    }
    let w = &mut w[..n];
    let mid = n / 2;
    Some(*w.select_nth_unstable_by(mid, f32::total_cmp).1)
}

/// The candidate unfolding of `v` nearest `r`: (Nyquist, k, value), inside the extended Nyquist.
fn best_candidate(v: f32, r: f32, vh: f32, vl: f32, vext: f32) -> Option<(f32, i32, f32)> {
    [vh, vl]
        .into_iter()
        .flat_map(|n| [-2, -1, 1, 2].map(|k| (n, k, v + 2.0 * k as f32 * n)))
        .filter(|(_, _, c)| c.abs() <= vext)
        .min_by(|a, b| (a.2 - r).abs().total_cmp(&(b.2 - r).abs()))
}

/// Outliers in `vals` that a dual-PRF unfolding would bring back to their reference: the ones
/// this correction is for. Other outliers (clutter, edges, noise) are not its business.
pub fn correctable(sweep: &BinnedSweep, prf: DualPrf) -> usize {
    let (bins, gates) = (sweep.az_bins, sweep.gate_count);
    let (vh, vl, vext) = (
        prf.nyquist(prf.high_hz) as f32,
        prf.nyquist(prf.low_hz) as f32,
        prf.extended() as f32,
    );
    let vals: Vec<Option<f32>> = sweep
        .data
        .iter()
        .map(|&c| (c >= 2).then(|| decode(sweep, c)))
        .collect();
    (0..bins * gates)
        .filter(|&i| {
            let Some(v) = vals[i] else { return false };
            let Some(r) = reference(&vals, bins, gates, i / gates, i % gates) else {
                return false;
            };
            (v - r).abs() > vl
                && best_candidate(v, r, vh, vl, vext).is_some_and(|b| (b.2 - r).abs() <= 0.5 * vl)
        })
        .count()
}

fn outliers(vals: &[Option<f32>], bins: usize, gates: usize, limit: f32) -> usize {
    (0..bins * gates)
        .filter(|&i| {
            vals[i].is_some_and(|v| {
                reference(vals, bins, gates, i / gates, i % gates)
                    .is_some_and(|r| (v - r).abs() > limit)
            })
        })
        .count()
}

/// Correct dual-PRF unfolding errors in `vel` (m/s).
pub fn correct(vel: &BinnedSweep, prf: DualPrf) -> Corrected {
    let (bins, gates) = (vel.az_bins, vel.gate_count);
    let vh = prf.nyquist(prf.high_hz) as f32;
    let vl = prf.nyquist(prf.low_hz) as f32;
    let vext = prf.extended() as f32;
    let mut vals: Vec<Option<f32>> = vel
        .data
        .iter()
        .map(|&c| (c >= 2).then(|| decode(vel, c)))
        .collect();
    let original = vals.clone();
    let outliers_before = outliers(&vals, bins, gates, vl);
    let mut changed = std::collections::BTreeMap::new();
    for _pass in 0..MAX_PASSES {
        let snapshot = vals.clone();
        for i in 0..bins * gates {
            // Every pass decides each gate afresh from its original value against the current
            // reference, "leave it" included: a call made against a contaminated reference
            // is undone once the neighbours are fixed.
            let Some(v0) = original[i] else { continue };
            let Some(r) = reference(&snapshot, bins, gates, i / gates, i % gates) else {
                continue;
            };
            let pick = ((v0 - r).abs() > vl)
                .then(|| best_candidate(v0, r, vh, vl, vext))
                .flatten()
                .filter(|b| (b.2 - r).abs() <= 0.5 * vl);
            match pick {
                Some((n, k, c)) => {
                    vals[i] = Some(c);
                    changed.insert(
                        i,
                        Change {
                            index: i,
                            original: v0,
                            corrected: c,
                            nyquist: n,
                            k,
                        },
                    );
                }
                None => {
                    vals[i] = Some(v0);
                    changed.remove(&i);
                }
            }
        }
        if vals == snapshot {
            break;
        }
    }
    let mut sweep = vel.clone();
    for c in changed.values() {
        sweep.data[c.index] = encode(vel, c.corrected);
    }
    Corrected {
        sweep,
        changes: changed.into_values().collect(),
        outliers_after: outliers(&vals, bins, gates, vl),
        outliers_before,
        prf,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level2::Moment;

    const DWD: DualPrf = DualPrf {
        high_hz: 800.0,
        low_hz: 600.0,
        wavelength_cm: 5.328,
    };

    /// A smooth wind field: a 15 m/s flow from the west seen as V = 15 sin(az), plus range shear.
    fn field() -> BinnedSweep {
        let (az_bins, gate_count) = (360usize, 200usize);
        let (value_min, value_max) = (-63.5f32, 63.5f32);
        let mut s = BinnedSweep {
            moment: Moment::Velocity,
            az_bins,
            gate_count,
            data: vec![0; az_bins * gate_count],
            first_gate_km: 0.0,
            gate_interval_km: 0.25,
            radar_lat: 50.0,
            radar_lon: 8.0,
            elevation_deg: 0.5,
            value_min,
            value_max,
            ..BinnedSweep::default()
        };
        for b in 0..az_bins {
            for g in 10..gate_count {
                let v = 15.0 * (b as f32).to_radians().sin() + g as f32 * 0.02;
                s.data[b * gate_count + g] = encode(&s, v);
            }
        }
        s
    }

    fn v(s: &BinnedSweep, i: usize) -> f32 {
        decode(s, s.data[i])
    }

    #[test]
    fn nyquists_match_dwd() {
        assert!((DWD.nyquist(800.0) - 10.656).abs() < 0.01);
        assert!((DWD.nyquist(600.0) - 7.992).abs() < 0.01);
        assert!((DWD.extended() - 31.97).abs() < 0.05);
        let attrs = vec![
            ("dataset1/how/highprf".to_string(), "800".to_string()),
            ("dataset1/how/lowprf".to_string(), "600".to_string()),
            ("how/wavelength".to_string(), "5.328".to_string()),
        ];
        assert_eq!(DualPrf::from_attributes(&attrs), Some(DWD));
        let single = vec![
            ("dataset1/how/highprf".to_string(), "600".to_string()),
            ("dataset1/how/lowprf".to_string(), "0".to_string()),
            ("how/wavelength".to_string(), "0.05".to_string()),
        ];
        assert_eq!(DualPrf::from_attributes(&single), None);
    }

    #[test]
    fn injected_errors_are_undone_and_originals_kept() {
        let truth = field();
        let mut bad = truth.clone();
        let vh = DWD.nyquist(800.0) as f32;
        let vl = DWD.nyquist(600.0) as f32;
        // Isolated errors of ±2Vh and ±2Vl at scattered gates.
        let spots = [
            (30, 50, 2.0 * vh),
            (100, 80, -2.0 * vl),
            (200, 120, -2.0 * vh),
            (300, 150, 2.0 * vl),
        ];
        for &(b, g, e) in &spots {
            let i = b * 200 + g;
            bad.data[i] = encode(&bad, v(&truth, i) + e);
        }
        let before = bad.data.clone();
        let c = correct(&bad, DWD);
        assert_eq!(bad.data, before, "the input sweep is untouched");
        assert_eq!(c.changes.len(), spots.len(), "{:?}", c.changes);
        for &(b, g, e) in &spots {
            let i = b * 200 + g;
            let ch = c.change_at(i).expect("changed");
            assert!((ch.original - (v(&truth, i) + e)).abs() < 0.5);
            assert!((v(&c.sweep, i) - v(&truth, i)).abs() < 1.0, "{ch:?}");
        }
        assert_eq!(c.outliers_after, 0);
        assert!(c.outliers_before >= spots.len());
    }

    #[test]
    fn negative_controls_smooth_wind_and_real_shear_untouched() {
        let smooth = field();
        assert!(correct(&smooth, DWD).changes.is_empty());
        // A sharp but real 7 m/s shear line (under the low-PRF Nyquist) is not a dual-PRF error.
        let mut shear = field();
        for b in 0..360 {
            for g in 100..200 {
                let i = b * 200 + g;
                shear.data[i] = encode(&shear, v(&field(), i) + 7.0);
            }
        }
        assert!(correct(&shear, DWD).changes.is_empty());
    }

    /// A real DWD dual-PRF sweep (Isen, C band, 800/600 Hz, 0.5°): outliers fall sharply, and
    /// every change is an even multiple of one of the two Nyquists.
    #[test]
    fn real_dwd_sweep() {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/dwd-isn-vradh-dualprf.h5"
        );
        let o = crate::radar_file::open(std::fs::read(p).unwrap(), "isn.h5").unwrap();
        let prf = DualPrf::from_attributes(&o.record.attributes).expect("dual PRF");
        assert_eq!((prf.high_hz, prf.low_hz), (800.0, 600.0));
        let vel = crate::level2::bin_scan_opts_recorded(
            &o.scan,
            crate::level2::Moment::Velocity,
            0,
            false,
        )
        .unwrap();
        let c = correct(&vel, prf);
        eprintln!(
            "isn: {} changed, outliers {} → {}",
            c.changes.len(),
            c.outliers_before,
            c.outliers_after
        );
        assert!(!c.changes.is_empty());
        assert!(c.outliers_after < c.outliers_before);
        // What remains is not dual-PRF shaped, but for a handful (under 2%) that read as
        // correctable on the re-encoded sweep's 1 m/s steps.
        let left = correctable(&c.sweep, prf);
        assert!(
            left * 50 < c.changes.len(),
            "{left} correctable left of {}",
            c.changes.len()
        );
        // Changes are rare: a few percent of the echo at most.
        let echo = vel.data.iter().filter(|c| **c >= 2).count();
        assert!(c.changes.len() * 20 < echo, "{} of {echo}", c.changes.len());
    }
}

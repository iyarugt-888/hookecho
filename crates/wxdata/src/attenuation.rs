//! Rain attenuation correction of reflectivity from differential phase, per ray, with the
//! original kept and every gate's correction on record.
//!
//! Rain weakens the beam on its way out and back. Differential phase ΦDP grows through rain
//! nearly in proportion to that loss, so the two-way loss at a gate is about `α (ΦDP − Φ₀)` dB,
//! where Φ₀ is the radar's own system phase. α depends on the band. The published linear
//! coefficients are used: 0.04 dB/° at S band and 0.08 dB/° at C band (Bringi and Chandrasekar
//! 2001), and 0.28 dB/° at X band (Testud et al. 2000; Park et al. 2005).
//!
//! Quality control is applied to every ray:
//! - Only gates of at least 10 dBZ, with ρhv ≥ 0.90 (when CC is there) and a decoded ΦDP, count
//!   as rain phase.
//! - Φ₀ is the circular mean of the ray's first ten such gates. A ray with fewer has no
//!   correction.
//! - Every phase is unwrapped about Φ₀, because ΦDP is stored modulo 360°.
//! - ΦDP is median-filtered over nine gates. A window whose phase varies by more than 12°
//!   (standard deviation) is dropped as noise.
//! - The running maximum is taken, so the correction never decreases outward and a
//!   backscatter bump cannot be followed.
//! - A gate that fails QC carries the last good phase forward: once lost, power stays lost.
//!
//! Gates with no echo stay no-echo. Folded gates stay folded. A corrected value above the
//! encoding's top is counted as clipped, never wrapped.

use crate::level2::BinnedSweep;

/// Radar band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Band {
    S,
    C,
    X,
}

impl Band {
    pub const ALL: [Band; 3] = [Band::S, Band::C, Band::X];

    /// Two-way loss per degree of ΦDP, dB/°.
    pub fn alpha_db_per_deg(self) -> f32 {
        match self {
            Band::S => 0.04,
            Band::C => 0.08,
            Band::X => 0.28,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Band::S => "S band",
            Band::C => "C band",
            Band::X => "X band",
        }
    }

    /// The band of a wavelength in centimetres; `None` outside S/C/X.
    pub fn from_wavelength_cm(cm: f64) -> Option<Band> {
        match cm {
            c if (8.0..=15.0).contains(&c) => Some(Band::S),
            c if (4.0..8.0).contains(&c) => Some(Band::C),
            c if (2.5..4.0).contains(&c) => Some(Band::X),
            _ => None,
        }
    }
}

/// The band a file's own metadata states, with the attribute it came from: a wavelength (cm, or
/// metres when under one) or a frequency (Hz).
pub fn band_from_attributes(attrs: &[(String, String)]) -> Option<(Band, String)> {
    let number = |v: &str| {
        v.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == 'e' || c == 'E' || c == '-'))
            .find_map(|t| t.parse::<f64>().ok())
    };
    for (k, v) in attrs {
        let key = k.to_ascii_lowercase();
        let Some(x) = number(v) else { continue };
        let cm = if key.ends_with("wavelength") {
            if x < 1.0 {
                x * 100.0
            } else {
                x
            }
        } else if key.ends_with("frequency") && x > 1e8 {
            29_979_245_800.0 / x
        } else {
            continue;
        };
        if let Some(b) = Band::from_wavelength_cm(cm) {
            return Some((b, format!("{k} = {v}")));
        }
    }
    None
}

/// Minimum correlation coefficient for a gate to count as rain phase.
pub const MIN_RHOHV: f32 = 0.90;
/// Gates in the median filter.
pub const MEDIAN_GATES: usize = 9;
/// Gates the system phase is taken from.
pub const PHI0_GATES: usize = 10;
/// Weakest echo whose phase is used, dBZ: below it the phase is mostly noise.
pub const MIN_DBZ: f32 = 10.0;
/// Largest standard deviation of ΦDP over the median window for the window to count, degrees.
pub const MAX_TEXTURE_DEG: f32 = 12.0;

/// `p` relative to `phi0`, unwrapped into [−90°, 270°): ΦDP is stored modulo 360°, and a
/// reading a little under the system phase is noise below it, not a full turn of rain.
fn unwrap(p: f32, phi0: f32) -> f32 {
    (p - phi0 + 90.0).rem_euclid(360.0) - 90.0
}

/// Circular mean of phases in degrees: 357° and 21° average to 9°, not 189°.
fn circular_mean(v: &[f32]) -> f32 {
    let (s, c) = v.iter().fold((0f32, 0f32), |(s, c), p| {
        (s + p.to_radians().sin(), c + p.to_radians().cos())
    });
    s.atan2(c).to_degrees().rem_euclid(360.0)
}

/// A corrected tilt.
pub struct Corrected {
    /// Corrected reflectivity, on the input's geometry and encoding.
    pub sweep: BinnedSweep,
    /// Correction added at each gate, dB (0 where none), indexed like `sweep.data`.
    pub delta_db: Vec<f32>,
    /// The filtered ΦDP − Φ₀ each correction came from, degrees, indexed like `sweep.data`.
    pub phase_deg: Vec<f32>,
    /// Rays with a system phase, and rays without enough rain phase to correct.
    pub rays_corrected: usize,
    pub rays_skipped: usize,
    /// Median system phase over the corrected rays, degrees.
    pub phi0_median: Option<f32>,
    pub max_db: f32,
    /// Gates whose corrected value went past the encoding's top.
    pub clipped: usize,
    pub band: Band,
}

fn value(s: &BinnedSweep, code: u8) -> f32 {
    s.value_min + (code as f32 - 2.0) / 253.0 * (s.value_max - s.value_min)
}

/// The gate of `other` on the same ray and slant range as gate (`bin`, `gate`) of `base`.
fn same_gate(base: &BinnedSweep, other: &BinnedSweep, bin: usize, gate: usize) -> Option<u8> {
    if other.az_bins == 0 || other.gate_count == 0 {
        return None;
    }
    let ob = bin * other.az_bins / base.az_bins.max(1);
    let r = base.first_gate_km + gate as f32 * base.gate_interval_km;
    let og = ((r - other.first_gate_km) / other.gate_interval_km.max(f32::EPSILON)).round();
    if og < 0.0 || og as usize >= other.gate_count {
        return None;
    }
    other.data.get(ob * other.gate_count + og as usize).copied()
}

fn median(v: &mut [f32]) -> f32 {
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

/// Correct `refl` with `phi` (ΦDP, degrees) and, when present, `cc` for QC.
pub fn correct(
    refl: &BinnedSweep,
    phi: &BinnedSweep,
    cc: Option<&BinnedSweep>,
    band: Band,
) -> Corrected {
    let (n_bins, n_gates) = (refl.az_bins, refl.gate_count);
    let mut out = refl.clone();
    let mut delta_db = vec![0f32; refl.data.len()];
    let mut phase_deg = vec![0f32; refl.data.len()];
    let alpha = band.alpha_db_per_deg();
    let (mut rays_corrected, mut rays_skipped, mut clipped) = (0, 0, 0);
    let mut phi0s = Vec::new();
    let mut max_db = 0f32;
    let span = refl.value_max - refl.value_min;
    for bin in 0..n_bins {
        // The ray's rain phase: (gate, ΦDP) where the gate passes QC.
        let good: Vec<(usize, f32)> = (0..n_gates)
            .filter_map(|g| {
                let z = refl.data[bin * n_gates + g];
                if z < 2 || value(refl, z) < MIN_DBZ {
                    return None;
                }
                let p = same_gate(refl, phi, bin, g).filter(|c| *c >= 2)?;
                if let Some(cc) = cc {
                    let c = same_gate(refl, cc, bin, g).filter(|c| *c >= 2)?;
                    if value(cc, c) < MIN_RHOHV {
                        return None;
                    }
                }
                Some((g, value(phi, p)))
            })
            .collect();
        if good.len() < PHI0_GATES.max(MEDIAN_GATES) {
            rays_skipped += 1;
            continue;
        }
        rays_corrected += 1;
        let phi0 = circular_mean(&good[..PHI0_GATES].iter().map(|x| x.1).collect::<Vec<_>>());
        phi0s.push(phi0);
        // Unwrap about Φ₀, median-filter, drop windows with rough phase, then keep the
        // running maximum.
        let rel: Vec<(usize, f32)> = good.iter().map(|&(g, p)| (g, unwrap(p, phi0))).collect();
        let half = MEDIAN_GATES / 2;
        let mut filtered = Vec::with_capacity(rel.len());
        for i in 0..rel.len() {
            let lo = i.saturating_sub(half);
            let hi = (i + half + 1).min(rel.len());
            let mut w: Vec<f32> = rel[lo..hi].iter().map(|x| x.1).collect();
            let mean = w.iter().sum::<f32>() / w.len() as f32;
            let sd = (w.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / w.len() as f32).sqrt();
            if sd <= MAX_TEXTURE_DEG {
                filtered.push((rel[i].0, median(&mut w)));
            }
        }
        let mut k = 0;
        let mut run = 0f32;
        for g in 0..n_gates {
            while k < filtered.len() && filtered[k].0 <= g {
                run = run.max(filtered[k].1);
                k += 1;
            }
            let i = bin * n_gates + g;
            let code = refl.data[i];
            if code < 2 || run <= 0.0 {
                continue;
            }
            let d = alpha * run;
            let v = value(refl, code) + d;
            let c = 2.0 + ((v - refl.value_min) / span) * 253.0;
            if c > 255.0 {
                clipped += 1;
            }
            out.data[i] = c.round().clamp(2.0, 255.0) as u8;
            delta_db[i] = d;
            phase_deg[i] = run;
            max_db = max_db.max(d);
        }
    }
    Corrected {
        sweep: out,
        delta_db,
        phase_deg,
        rays_corrected,
        rays_skipped,
        phi0_median: (!phi0s.is_empty()).then(|| median(&mut phi0s)),
        max_db,
        clipped,
        band,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level2::Moment;

    fn sweep(moment: Moment, f: impl Fn(usize, usize) -> Option<f32>) -> BinnedSweep {
        let (az_bins, gate_count) = (8usize, 120usize);
        let (value_min, value_max) = moment.value_range();
        let mut data = vec![0u8; az_bins * gate_count];
        for b in 0..az_bins {
            for g in 0..gate_count {
                if let Some(v) = f(b, g) {
                    data[b * gate_count + g] =
                        2 + ((v - value_min) / (value_max - value_min) * 253.0).round() as u8;
                }
            }
        }
        BinnedSweep {
            moment,
            az_bins,
            gate_count,
            data,
            first_gate_km: 1.0,
            gate_interval_km: 1.0,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min,
            value_max,
            ..BinnedSweep::default()
        }
    }

    /// Rain from 10 to 90 km, ΦDP rising 1°/km from a 20° system phase.
    fn case() -> (BinnedSweep, BinnedSweep) {
        let refl = sweep(Moment::Reflectivity, |_, g| {
            (10..90).contains(&g).then_some(40.0)
        });
        let phi = sweep(Moment::DifferentialPhase, |_, g| {
            (10..90).contains(&g).then_some(20.0 + (g as f32 - 10.0))
        });
        (refl, phi)
    }

    #[test]
    fn correction_follows_phase_and_band() {
        let (refl, phi) = case();
        let before = refl.data.clone();
        let s = correct(&refl, &phi, None, Band::S);
        assert_eq!(refl.data, before, "the original is untouched");
        assert_eq!(s.rays_corrected, 8);
        assert!(
            // The mean of the first ten gates, 20°…29°.
            (s.phi0_median.unwrap() - 24.5).abs() < 0.5,
            "{:?}",
            s.phi0_median
        );
        // 60 km into the rain: 80° − 24.5° = 55.5° of phase over Φ₀ → 2.2 dB at S band.
        let i = 70;
        assert!((s.phase_deg[i] - 55.5).abs() < 1.0, "{}", s.phase_deg[i]);
        assert!((s.delta_db[i] - 0.04 * s.phase_deg[i]).abs() < 1e-5);
        let x = correct(&refl, &phi, None, Band::X);
        assert!(
            (x.delta_db[i] / s.delta_db[i] - 7.0).abs() < 1e-3,
            "X is 7× S"
        );
        // Increases outward, and nothing before the rain.
        assert!(s.delta_db[80] >= s.delta_db[40] && s.delta_db[40] > 0.0);
        assert_eq!(s.delta_db[5], 0.0);
    }

    #[test]
    fn qc_keeps_backscatter_bumps_and_bad_rhohv_out() {
        let (refl, mut phi) = case();
        // A 40° backscatter spike at one gate does not move the correction.
        let spike_g = 50;
        let (lo, hi) = Moment::DifferentialPhase.value_range();
        for b in 0..8 {
            phi.data[b * 120 + spike_g] = 2 + ((100.0 - lo) / (hi - lo) * 253.0) as u8;
        }
        let s = correct(&refl, &phi, None, Band::S);
        assert!(s.phase_deg[spike_g] < 45.0, "{}", s.phase_deg[spike_g]);
        // Low ρhv everywhere: nothing counts as rain phase, nothing is corrected.
        let cc = sweep(Moment::CorrelationCoefficient, |_, _| Some(0.7));
        let none = correct(&refl, &phi, Some(&cc), Band::S);
        assert_eq!((none.rays_corrected, none.max_db), (0, 0.0));
        assert_eq!(none.sweep.data, refl.data);
    }

    #[test]
    fn phase_wrapping_and_noise_are_not_rain() {
        // System phase 15°: noise around it wraps to 350–359°, which is not 340° of rain.
        let refl = sweep(Moment::Reflectivity, |_, g| {
            (10..90).contains(&g).then_some(35.0)
        });
        let phi = sweep(Moment::DifferentialPhase, |_, g| {
            (10..90).contains(&g).then_some(if g % 3 == 0 {
                356.0
            } else {
                15.0 + (g % 2) as f32 * 4.0
            })
        });
        let s = correct(&refl, &phi, None, Band::S);
        assert!(
            s.max_db < 0.3,
            "wrapped noise read as rain: {} dB",
            s.max_db
        );
        assert!(s.phi0_median.unwrap() < 20.0 || s.phi0_median.unwrap() > 340.0);
        assert!((unwrap(357.0, 21.0) + 24.0).abs() < 1e-4);
        assert!((circular_mean(&[357.0, 21.0]) - 9.0).abs() < 1e-3);
    }

    #[test]
    fn negative_control_no_rain_no_correction() {
        // Flat ΦDP at the system phase: no rain path, no correction anywhere.
        let refl = sweep(Moment::Reflectivity, |_, g| {
            (10..90).contains(&g).then_some(35.0)
        });
        let phi = sweep(Moment::DifferentialPhase, |_, g| {
            (10..90).contains(&g).then_some(20.0)
        });
        let s = correct(&refl, &phi, None, Band::C);
        assert!(s.max_db < 0.05, "{}", s.max_db);
    }

    #[test]
    fn band_from_file_metadata() {
        let a = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
        assert_eq!(
            band_from_attributes(&a("how/wavelength", "5.33"))
                .unwrap()
                .0,
            Band::C
        );
        assert_eq!(
            band_from_attributes(&a("Wavelength", "10.5 cm")).unwrap().0,
            Band::S
        );
        assert_eq!(
            band_from_attributes(&a("frequency", "9.41e9")).unwrap().0,
            Band::X
        );
        assert_eq!(
            band_from_attributes(&a("wavelength", "0.0532")).unwrap().0,
            Band::C
        );
        assert!(band_from_attributes(&a("how/task", "5 cm")).is_none());
    }
}

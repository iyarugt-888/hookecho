//! Per-tilt rain rate from a stated relation. The reflectivity (and KDP) it is computed from are
//! never changed. Every rate keeps the rule that made it.
//!
//! A gate's rate is one of:
//!
//! - **R(Z)** from the chosen Z–R power law `Z = a R^b`, with Z in mm⁶ m⁻³;
//! - **R(Z), capped**: reflectivity at or over the hail cap (53 dBZ, the NWS precipitation
//!   processing default) is held at the cap's rate, because hail inflates Z;
//! - **R(KDP)**: with KDP on, where Z ≥ 40 dBZ and KDP ≥ 0.3 °/km, `R = 44 |KDP|^0.822` (S band,
//!   Ryzhkov, Giangrande and Schuur 2005). KDP is not biased by hail or calibration, but it is
//!   too noisy below those thresholds. A KDP clipped at the top of its encoding is not used.
//!
//! A gate with no echo has no rain. A range-folded gate and a gate outside the sweep have no rate
//! at all. They are kept apart, so an empty area is never read as dry.

use crate::level2::BinnedSweep;
use crate::xsection::gate_over_ground;

/// The Z–R relation a rate came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ZR {
    /// Z = 200 R^1.6, Marshall and Palmer (1948): stratiform rain.
    MarshallPalmer,
    /// Z = 300 R^1.4, the WSR-88D default for convective rain.
    Convective,
    /// Z = 250 R^1.2, Rosenfeld et al. (1993): tropical rain.
    Tropical,
}

impl ZR {
    pub const ALL: [ZR; 3] = [ZR::Convective, ZR::MarshallPalmer, ZR::Tropical];

    /// `(a, b)` of `Z = a R^b`.
    pub fn coefficients(self) -> (f64, f64) {
        match self {
            ZR::MarshallPalmer => (200.0, 1.6),
            ZR::Convective => (300.0, 1.4),
            ZR::Tropical => (250.0, 1.2),
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            ZR::MarshallPalmer => "Marshall–Palmer",
            ZR::Convective => "WSR-88D convective",
            ZR::Tropical => "Tropical",
        }
    }

    /// The relation written out, for labels and provenance.
    pub fn label(self) -> String {
        let (a, b) = self.coefficients();
        format!("Z = {a:.0} R^{b} ({})", self.short())
    }

    /// Rain rate (mm/h) for `dbz`.
    pub fn rate(self, dbz: f32) -> f32 {
        let (a, b) = self.coefficients();
        let z = 10f64.powf(dbz as f64 / 10.0);
        (z / a).powf(1.0 / b) as f32
    }
}

/// Reflectivity at or over this is held here (dBZ): the NWS precipitation processing default.
pub const HAIL_CAP_DBZ: f32 = 53.0;
/// R(KDP) is used only where reflectivity reaches this (dBZ)…
pub const KDP_MIN_DBZ: f32 = 40.0;
/// …and KDP reaches this (°/km).
pub const KDP_MIN: f32 = 0.3;

/// R(KDP) at S band, mm/h.
pub fn rate_kdp(kdp: f32) -> f32 {
    44.0 * kdp.abs().powf(0.822)
}

/// How a rate is worked out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Method {
    pub zr: ZR,
    /// Use R(KDP) in heavy rain where the thresholds are met.
    pub kdp: bool,
}

impl Default for Method {
    fn default() -> Self {
        Self {
            zr: ZR::Convective,
            kdp: false,
        }
    }
}

impl Method {
    /// One line naming every rule this method can apply.
    pub fn describe(self) -> String {
        let mut s = format!("{}, held at {HAIL_CAP_DBZ:.0} dBZ", self.zr.label());
        if self.kdp {
            s.push_str(&format!(
                "; R = 44 |KDP|^0.822 where Z ≥ {KDP_MIN_DBZ:.0} dBZ and KDP ≥ {KDP_MIN} °/km"
            ));
        }
        s
    }
}

/// Which rule made a rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Zr,
    ZrCapped,
    Kdp,
}

/// One gate's rain rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gate {
    Rain {
        mm_h: f32,
        from: Source,
    },
    /// The radar saw nothing above threshold here.
    NoEcho,
    /// Range folded: the radar cannot say what is here.
    Folded,
    /// Outside the sweep.
    Beyond,
}

/// A gate value from a binned sweep's code: `Some(Some(v))`, `Some(None)` for no echo (code 0),
/// `None` for folded (code 1).
fn decode(s: &BinnedSweep, idx: usize) -> Option<Option<f32>> {
    match s.data[idx] {
        0 => Some(None),
        1 => None,
        c => Some(Some(
            s.value_min + (c as f32 - 2.0) / 253.0 * (s.value_max - s.value_min),
        )),
    }
}

/// The rate for reflectivity `dbz` (with `kdp` when known) under `m`.
pub fn rate(dbz: f32, kdp: Option<f32>, m: Method) -> (f32, Source) {
    if m.kdp && dbz >= KDP_MIN_DBZ {
        if let Some(k) = kdp.filter(|k| *k >= KDP_MIN) {
            return (rate_kdp(k), Source::Kdp);
        }
    }
    if dbz >= HAIL_CAP_DBZ {
        (m.zr.rate(HAIL_CAP_DBZ), Source::ZrCapped)
    } else {
        (m.zr.rate(dbz), Source::Zr)
    }
}

/// The gate `ground_km` out at compass azimuth `az_deg` on this tilt, with the original
/// reflectivity (and KDP) it came from.
pub fn gate(
    refl: &BinnedSweep,
    kdp: Option<&BinnedSweep>,
    ground_km: f64,
    az_deg: f64,
    m: Method,
) -> (Gate, Option<f32>, Option<f32>) {
    let Some((idx, _)) = gate_over_ground(refl, ground_km, az_deg) else {
        return (Gate::Beyond, None, None);
    };
    let Some(z) = decode(refl, idx) else {
        return (Gate::Folded, None, None);
    };
    let Some(z) = z else {
        return (Gate::NoEcho, None, None);
    };
    let k = kdp
        .filter(|_| m.kdp)
        .and_then(|s| gate_over_ground(s, ground_km, az_deg))
        // A KDP at the top of its encoding (code 255) is clipped: the real value is unknown, so
        // no R(KDP) is made from it.
        .filter(|(i, _)| kdp.is_some_and(|s| s.data[*i] < 255))
        .and_then(|(i, _)| decode(kdp.unwrap(), i).flatten());
    let (mm_h, from) = rate(z, k, m);
    (Gate::Rain { mm_h, from }, Some(z), k)
}

/// An `n × n` rain-rate grid over whatever points `at(col, row)` names (lat, lon) for one tilt.
pub struct Grid {
    pub n: usize,
    pub cells: Vec<Gate>,
    /// Gates by rule: R(Z), R(Z) capped, R(KDP), no echo, folded, beyond the sweep.
    pub counts: [usize; 6],
    /// The highest rate on the grid (mm/h).
    pub max_mm_h: f32,
}

pub fn grid(
    refl: &BinnedSweep,
    kdp: Option<&BinnedSweep>,
    m: Method,
    n: usize,
    at: impl Fn(usize, usize) -> (f64, f64),
) -> Grid {
    let (rlat, rlon) = (refl.radar_lat as f64, refl.radar_lon as f64);
    let mut cells = Vec::with_capacity(n * n);
    let mut counts = [0; 6];
    let mut max_mm_h = 0f32;
    for row in 0..n {
        for col in 0..n {
            let (lat, lon) = at(col, row);
            let (km, az) = crate::cappi::polar_from(rlat, rlon, lat, lon);
            let (g, _, _) = gate(refl, kdp, km, az, m);
            counts[match g {
                Gate::Rain { from, mm_h } => {
                    max_mm_h = max_mm_h.max(mm_h);
                    match from {
                        Source::Zr => 0,
                        Source::ZrCapped => 1,
                        Source::Kdp => 2,
                    }
                }
                Gate::NoEcho => 3,
                Gate::Folded => 4,
                Gate::Beyond => 5,
            }] += 1;
            cells.push(g);
        }
    }
    Grid {
        n,
        cells,
        counts,
        max_mm_h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level2::Moment;

    fn sweep(moment: Moment, value: Option<f32>, folded: bool) -> BinnedSweep {
        let (az_bins, gate_count) = (360usize, 100usize);
        let (value_min, value_max) = moment.value_range();
        let code = match (folded, value) {
            (true, _) => 1,
            (false, None) => 0,
            (false, Some(v)) => {
                2 + ((v - value_min) / (value_max - value_min) * 253.0).round() as u8
            }
        };
        BinnedSweep {
            moment,
            az_bins,
            gate_count,
            data: vec![code; az_bins * gate_count],
            first_gate_km: 0.0,
            gate_interval_km: 1.0,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min,
            value_max,
            ..BinnedSweep::default()
        }
    }

    #[test]
    fn relations_match_their_published_values() {
        // Marshall–Palmer: 40 dBZ → 11.5 mm/h; WSR-88D convective 40 dBZ → 12.2 mm/h.
        assert!((ZR::MarshallPalmer.rate(40.0) - 11.53).abs() < 0.05);
        assert!((ZR::Convective.rate(40.0) - 12.21).abs() < 0.05);
        // 53 dBZ under the convective law is the NWS cap of about 104 mm/h.
        assert!((ZR::Convective.rate(53.0) - 103.8).abs() < 0.5);
        assert!((rate_kdp(1.0) - 44.0).abs() < 1e-4);
        for zr in ZR::ALL {
            assert!(zr.rate(30.0) < zr.rate(40.0), "{zr:?} increases with Z");
        }
    }

    #[test]
    fn hail_cap_and_kdp_thresholds() {
        let m = Method::default();
        assert_eq!(rate(65.0, None, m), rate(53.0, None, m));
        assert_eq!(rate(65.0, None, m).1, Source::ZrCapped);
        let k = Method { kdp: true, ..m };
        // Heavy rain with real KDP: R(KDP), not capped.
        let (r, s) = rate(58.0, Some(3.0), k);
        assert_eq!(s, Source::Kdp);
        assert!((r - rate_kdp(3.0)).abs() < 1e-4);
        // Below either threshold, R(Z).
        assert_eq!(rate(35.0, Some(3.0), k).1, Source::Zr);
        assert_eq!(rate(45.0, Some(0.1), k).1, Source::Zr);
        // KDP missing: R(Z), capped as usual.
        assert_eq!(rate(58.0, None, k).1, Source::ZrCapped);
    }

    #[test]
    fn gates_keep_no_echo_and_folded_apart_and_originals_untouched() {
        let refl = sweep(Moment::Reflectivity, Some(45.0), false);
        let before = refl.data.clone();
        let (g, z, _) = gate(&refl, None, 30.0, 90.0, Method::default());
        let z = z.unwrap();
        assert!((z - 45.0).abs() < 0.3, "{z}");
        assert!(matches!(
            g,
            Gate::Rain {
                from: Source::Zr,
                ..
            }
        ));
        assert_eq!(refl.data, before);
        let dry = sweep(Moment::Reflectivity, None, false);
        assert_eq!(
            gate(&dry, None, 30.0, 90.0, Method::default()).0,
            Gate::NoEcho
        );
        let folded = sweep(Moment::Reflectivity, Some(45.0), true);
        assert_eq!(
            gate(&folded, None, 30.0, 90.0, Method::default()).0,
            Gate::Folded
        );
        // Outside the sweep's range.
        assert_eq!(
            gate(&refl, None, 500.0, 90.0, Method::default()).0,
            Gate::Beyond
        );
        // With KDP on and a KDP sweep at the same gate.
        let heavy = sweep(Moment::Reflectivity, Some(55.0), false);
        let kdp = sweep(Moment::SpecificDifferentialPhase, Some(2.0), false);
        let m = Method {
            kdp: true,
            ..Method::default()
        };
        let (g, _, k) = gate(&heavy, Some(&kdp), 30.0, 90.0, m);
        assert!(
            matches!(
                g,
                Gate::Rain {
                    from: Source::Kdp,
                    ..
                }
            ),
            "{g:?}"
        );
        assert!((k.unwrap() - 2.0).abs() < 0.05);
        // A KDP clipped at its encoding's top is not trusted: capped R(Z) instead.
        let clipped = sweep(Moment::SpecificDifferentialPhase, Some(8.0), false);
        assert_eq!(clipped.data[0], 255);
        let (g, _, k) = gate(&heavy, Some(&clipped), 30.0, 90.0, m);
        assert!(
            matches!(
                g,
                Gate::Rain {
                    from: Source::ZrCapped,
                    ..
                }
            ),
            "{g:?}"
        );
        assert_eq!(k, None);
    }
}

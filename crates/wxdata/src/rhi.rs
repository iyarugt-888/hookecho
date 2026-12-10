//! Native range–height (RHI) sweeps: the antenna holds an azimuth and tilts.
//!
//! The app's plan-position model ([`crate::level2::Scan`]) has no place for these, and a PPI
//! with one azimuth would be a lie about the geometry. An RHI keeps its own type here: every ray
//! as measured (elevation, azimuth, time) and every field as physical values with `NaN` where the
//! file has none, exactly as the decoder read them. Nothing is re-packed.
//!
//! Drawing it is sampling, not reconstruction: [`RhiSweep::section`] fills a ground-distance ×
//! height panel from the *nearest measured ray* (within half the ray spacing) and the gate under
//! the point, using the same 4/3-earth geometry as the volume cross-section. A point between rays
//! further apart than that, above the top ray or past the last gate is left empty, not
//! interpolated. [`RhiSweep::gate_at`] returns the one native gate a point falls in.

use crate::polar_build::{PolarSweep, Ray};
use crate::xsection::CrossSection;

/// One RHI sweep from a file.
#[derive(Debug, Clone)]
pub struct RhiSweep {
    /// Position among all the file's sweeps (1-based), RHI or not.
    pub number: usize,
    /// The file's fixed angle (the nominal azimuth), degrees.
    pub fixed_azimuth_deg: f32,
    /// The sweep as read.
    pub sweep: PolarSweep,
}

/// The native gate a panel point falls in.
#[derive(Debug, Clone, PartialEq)]
pub struct GateReading {
    pub ray: usize,
    pub gate: usize,
    /// Measured pointing of that ray.
    pub elevation_deg: f32,
    pub azimuth_deg: f32,
    /// Unix milliseconds.
    pub time_ms: i64,
    /// Centre of the gate along the beam, km.
    pub slant_km: f64,
    /// Ground distance and height above the antenna of the gate centre (4/3 earth), km.
    pub ground_km: f64,
    pub height_km: f64,
    /// `None` where the file has no value for this gate.
    pub value: Option<f32>,
}

impl RhiSweep {
    pub fn rays(&self) -> &[Ray] {
        &self.sweep.rays
    }

    /// Mean of the measured azimuths (circular), degrees in [0, 360).
    pub fn azimuth_deg(&self) -> f32 {
        let (s, c) = self.sweep.rays.iter().fold((0.0f64, 0.0f64), |(s, c), r| {
            let a = f64::from(r.azimuth).to_radians();
            (s + a.sin(), c + a.cos())
        });
        (s.atan2(c).to_degrees().rem_euclid(360.0)) as f32
    }

    /// Lowest and highest measured elevation, degrees.
    pub fn elevation_span(&self) -> (f32, f32) {
        self.sweep
            .rays
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), r| {
                (lo.min(r.elevation), hi.max(r.elevation))
            })
    }

    /// Range to the centre of the last gate, km.
    pub fn max_range_km(&self) -> f64 {
        (f64::from(self.sweep.first_gate_m)
            + f64::from(self.sweep.gate_m) * (self.sweep.gates.saturating_sub(1)) as f64)
            / 1000.0
    }

    /// The file's own field names, in file order.
    pub fn field_names(&self) -> Vec<&str> {
        self.sweep.fields.iter().map(|f| f.name.as_str()).collect()
    }

    /// Half the median elevation step between consecutive rays: how far from a measured ray a
    /// point may be and still read it. Kept within 0.05°–1°.
    pub fn ray_tolerance_deg(&self) -> f32 {
        let mut steps: Vec<f32> = self
            .sweep
            .rays
            .windows(2)
            .map(|w| (w[1].elevation - w[0].elevation).abs())
            .filter(|d| *d > 1e-4)
            .collect();
        if steps.is_empty() {
            return 0.5;
        }
        steps.sort_by(f32::total_cmp);
        (steps[steps.len() / 2] / 2.0).clamp(0.05, 1.0)
    }

    /// Whether any ray tilts past the zenith, so the sweep also covers the far side of the radar
    /// (azimuth + 180°). Horizon-to-horizon RHIs do.
    pub fn crosses_zenith(&self) -> bool {
        self.elevation_span().1 > 90.0
    }

    /// Where a panel of half-width `max_range_km` starts: `-max_range_km` when the sweep crosses
    /// the zenith (the far side is drawn to the left), else 0.
    pub fn panel_start_km(&self, max_range_km: f64) -> f64 {
        if self.crosses_zenith() {
            -max_range_km
        } else {
            0.0
        }
    }

    /// The native gate at signed ground distance `ground_km` (negative: the far side, azimuth +
    /// 180°) and height `height_km` above the antenna.
    pub fn gate_at(&self, field: usize, ground_km: f64, height_km: f64) -> Option<GateReading> {
        let f = self.sweep.fields.get(field)?;
        let (near, slant) = pointing(ground_km.abs(), height_km)?;
        // Past the zenith the antenna's elevation reads 180° minus the angle above the far horizon.
        let elev = if ground_km < 0.0 { 180.0 - near } else { near };
        let tol = f64::from(self.ray_tolerance_deg());
        let (ray, r) = self.sweep.rays.iter().enumerate().min_by(|a, b| {
            (f64::from(a.1.elevation) - elev)
                .abs()
                .total_cmp(&(f64::from(b.1.elevation) - elev).abs())
        })?;
        if (f64::from(r.elevation) - elev).abs() > tol {
            return None;
        }
        let first = f64::from(self.sweep.first_gate_m) / 1000.0;
        let step = f64::from(self.sweep.gate_m) / 1000.0;
        let g = ((slant - first) / step).round();
        if g < 0.0 || g >= self.sweep.gates as f64 || step <= 0.0 {
            return None;
        }
        let gate = g as usize;
        let slant_km = first + step * g;
        let e = f64::from(r.elevation);
        let (above, side) = if e > 90.0 {
            (180.0 - e, -1.0)
        } else {
            (e, 1.0)
        };
        let v = f.values.get(ray * self.sweep.gates + gate).copied()?;
        Some(GateReading {
            ray,
            gate,
            elevation_deg: r.elevation,
            azimuth_deg: r.azimuth,
            time_ms: r.time_ms,
            slant_km,
            ground_km: side * crate::xsection::ground_from_slant_km(slant_km, above),
            height_km: crate::xsection::beam_height_km(slant_km, above),
            value: v.is_finite().then_some(v),
        })
    }

    /// A `cols × rows` panel of `field` up to `max_height_km` above the antenna, from
    /// [`Self::panel_start_km`] to `max_range_km` along the ground. Each cell reads the native
    /// gate under its centre, or nothing. `length_km` is the panel's full width.
    pub fn section(
        &self,
        field: usize,
        cols: usize,
        rows: usize,
        max_range_km: f64,
        max_height_km: f32,
    ) -> Option<CrossSection> {
        self.sweep.fields.get(field)?;
        let (cols, rows) = (cols.max(2), rows.max(2));
        let start = self.panel_start_km(max_range_km);
        let width = max_range_km - start;
        let mut dbz = vec![None; cols * rows];
        for row in 0..rows {
            let h = f64::from(max_height_km) * (1.0 - row as f64 / (rows - 1) as f64);
            for col in 0..cols {
                let d = start + width * col as f64 / (cols - 1) as f64;
                dbz[row * cols + col] = self.gate_at(field, d, h).and_then(|g| g.value);
            }
        }
        let beam_covered = dbz.iter().map(Option::is_some).collect();
        Some(CrossSection {
            cols,
            rows,
            max_height_km,
            length_km: width,
            dbz,
            beam_covered,
            beam_lines: Vec::new(),
        })
    }
}

/// Elevation (degrees) and slant range (km) from the antenna to a point `ground_km` away along
/// the ground and `height_km` above the antenna, under the 4/3-earth model.
pub fn pointing(ground_km: f64, height_km: f64) -> Option<(f64, f64)> {
    if !(ground_km.is_finite() && height_km.is_finite()) || ground_km < 0.0 {
        return None;
    }
    let re = crate::xsection::R_EFF_KM;
    let a = ground_km / re;
    let x = (re + height_km) * a.sin();
    let y = (re + height_km) * a.cos() - re;
    Some((y.atan2(x).to_degrees(), x.hypot(y)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::polar_build::Field;

    fn synthetic() -> RhiSweep {
        // Rays every 1° from 0° to 20°, 100 gates of 1 km from 0.5 km; value = elevation*100+gate.
        let rays: Vec<Ray> = (0..=20)
            .map(|e| Ray {
                time_ms: 1_000 * e,
                azimuth: 90.0,
                elevation: e as f32,
            })
            .collect();
        let gates = 100;
        let mut values = Vec::new();
        for r in &rays {
            for g in 0..gates {
                values.push(if g == 50 {
                    f32::NAN
                } else {
                    r.elevation * 100.0 + g as f32
                });
            }
        }
        RhiSweep {
            number: 1,
            fixed_azimuth_deg: 90.0,
            sweep: PolarSweep {
                fixed_angle: 90.0,
                rays,
                gates,
                first_gate_m: 500.0,
                gate_m: 1000.0,
                fields: vec![Field {
                    slot: 0,
                    name: "DBZ".into(),
                    values,
                }],
                positions: Vec::new(),
                mode: Some("rhi".into()),
            },
        }
    }

    #[test]
    fn pointing_inverts_the_beam_model() {
        for (slant, elev) in [(10.0, 0.5), (60.0, 3.0), (120.0, 12.0), (30.0, 45.0)] {
            let g = crate::xsection::ground_from_slant_km(slant, elev);
            let h = crate::xsection::beam_height_km(slant, elev);
            let (e, s) = pointing(g, h).unwrap();
            assert!((e - elev).abs() < 1e-3, "{elev} -> {e}");
            assert!((s - slant).abs() < 1e-3, "{slant} -> {s}");
        }
        assert!(pointing(-1.0, 1.0).is_none());
    }

    #[test]
    fn a_point_reads_the_nearest_ray_and_its_gate_only() {
        let s = synthetic();
        assert_eq!(s.ray_tolerance_deg(), 0.5);
        let (e, slant) = (7.0, 30.5);
        let g = crate::xsection::ground_from_slant_km(slant, e);
        let h = crate::xsection::beam_height_km(slant, e);
        let r = s.gate_at(0, g, h).unwrap();
        assert_eq!((r.ray, r.gate), (7, 30));
        assert_eq!(r.value, Some(730.0));
        // The file's missing gate stays missing.
        let g50 = crate::xsection::ground_from_slant_km(50.5, e);
        let h50 = crate::xsection::beam_height_km(50.5, e);
        assert_eq!(s.gate_at(0, g50, h50).unwrap().value, None);
        // Above the top ray by more than half a step: nothing, not the top ray stretched.
        let top = crate::xsection::beam_height_km(slant, 21.0);
        let gtop = crate::xsection::ground_from_slant_km(slant, 21.0);
        assert!(s.gate_at(0, gtop, top).is_none());
        // Past the last gate: nothing.
        assert!(s.gate_at(0, 150.0, 1.0).is_none());
        assert!(s.gate_at(1, g, h).is_none(), "no such field");
    }

    #[test]
    fn past_the_zenith_the_far_side_is_negative_ground() {
        let mut s = synthetic();
        for (i, r) in s.sweep.rays.iter_mut().enumerate() {
            r.elevation = i as f32 * 9.0; // 0..180
        }
        assert!(s.crosses_zenith());
        assert_eq!(s.panel_start_km(50.0), -50.0);
        // The ray at 162° points 18° above the far horizon.
        let (g, h) = (
            crate::xsection::ground_from_slant_km(20.5, 18.0),
            crate::xsection::beam_height_km(20.5, 18.0),
        );
        let far = s.gate_at(0, -g, h).unwrap();
        assert_eq!((far.ray, far.gate), (18, 20));
        assert!(far.ground_km < 0.0 && (far.ground_km + g).abs() < 1e-6);
        let near = s.gate_at(0, g, h).unwrap();
        assert_eq!(near.ray, 2);
        let cs = s.section(0, 100, 50, 50.0, 20.0).unwrap();
        assert_eq!(cs.length_km, 100.0);
        let far_side = (0..cs.rows).any(|r| (0..cs.cols / 2).any(|c| cs.at(c, r).is_some()));
        assert!(far_side, "the far side is drawn");
        assert_eq!(s.max_range_km(), 99.5);
    }

    #[test]
    fn the_panel_samples_and_leaves_gaps_empty() {
        let s = synthetic();
        let cs = s.section(0, 120, 60, 100.0, 30.0).unwrap();
        assert_eq!((cs.cols, cs.rows), (120, 60));
        let filled = cs.dbz.iter().filter(|v| v.is_some()).count();
        assert!(filled > 0 && filled < cs.dbz.len());
        // Bottom-left corner sits on the lowest ray near the radar.
        assert!(cs.at(1, cs.rows - 1).is_some());
        // Top-right corner is far above the 20° ray at 100 km: empty.
        assert!(cs.at(cs.cols - 1, 0).is_none());
        assert!(cs.beam_lines.is_empty());
        for (v, c) in cs.dbz.iter().zip(&cs.beam_covered) {
            assert_eq!(v.is_some(), *c);
        }
    }
}

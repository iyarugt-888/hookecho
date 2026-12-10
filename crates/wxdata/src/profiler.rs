//! Vertically pointing (profiler) sweeps: the antenna stares, and time is the other axis.
//!
//! A stare has no plan view and no range–height view: every ray looks along (nearly) the same
//! line, so the picture is time × height. [`Profile`] keeps the sweep as the decoder read it —
//! every ray's time and pointing, every field as physical values with `NaN` where the file has
//! none — and [`Profile::panel`] samples a time × height grid from it: each column takes the ray
//! nearest its time (within [`Profile::ray_tolerance_ms`]), each row the gate whose centre height
//! (`range · sin(elevation)`) is under it. A gap in the rays, a time before the first ray or after
//! the last, or a height past the last gate stays empty; nothing is interpolated.

use crate::polar_build::{PolarSweep, Ray};
use crate::xsection::CrossSection;

/// One vertically pointing sweep from a file.
#[derive(Debug, Clone)]
pub struct Profile {
    /// Position among all the file's sweeps (1-based).
    pub number: usize,
    /// The sweep as read, rays in time order.
    pub sweep: PolarSweep,
}

/// The native gate a panel point falls in.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileReading {
    pub ray: usize,
    pub gate: usize,
    /// Unix milliseconds.
    pub time_ms: i64,
    pub elevation_deg: f32,
    /// Gate centre along the beam and its height above the antenna, km.
    pub range_km: f64,
    pub height_km: f64,
    pub value: Option<f32>,
}

impl Profile {
    /// A profile from a stare sweep: rays are put in time order (the files keep them so, but a
    /// file that does not would otherwise draw a jumbled panel).
    pub fn new(number: usize, mut sweep: PolarSweep) -> Self {
        let n = sweep.rays.len();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| sweep.rays[i].time_ms);
        if order.iter().enumerate().any(|(a, &b)| a != b) {
            let g = sweep.gates;
            sweep.rays = order.iter().map(|&i| sweep.rays[i]).collect();
            for f in &mut sweep.fields {
                let old = std::mem::take(&mut f.values);
                f.values = order
                    .iter()
                    .flat_map(|&i| old[i * g..(i + 1) * g].iter().copied())
                    .collect();
            }
        }
        Profile { number, sweep }
    }

    pub fn rays(&self) -> &[Ray] {
        &self.sweep.rays
    }

    /// First and last ray time, Unix milliseconds.
    pub fn time_span_ms(&self) -> (i64, i64) {
        let r = &self.sweep.rays;
        (
            r.first().map_or(0, |r| r.time_ms),
            r.last().map_or(0, |r| r.time_ms),
        )
    }

    /// Mean elevation of the rays, degrees.
    pub fn mean_elevation_deg(&self) -> f32 {
        let r = &self.sweep.rays;
        r.iter().map(|r| r.elevation).sum::<f32>() / r.len().max(1) as f32
    }

    /// Height of the last gate's centre above the antenna, km, along the mean pointing.
    pub fn top_km(&self) -> f64 {
        let s = &self.sweep;
        let range = (f64::from(s.first_gate_m)
            + f64::from(s.gate_m) * s.gates.saturating_sub(1) as f64)
            / 1000.0;
        range
            * f64::from(self.mean_elevation_deg())
                .to_radians()
                .sin()
                .abs()
    }

    /// How far from a column's time a ray may be and still fill it: one and a half times the
    /// median spacing between rays (at least one second).
    pub fn ray_tolerance_ms(&self) -> i64 {
        let mut d: Vec<i64> = self
            .sweep
            .rays
            .windows(2)
            .map(|w| w[1].time_ms - w[0].time_ms)
            .filter(|d| *d > 0)
            .collect();
        if d.is_empty() {
            return 1000;
        }
        d.sort_unstable();
        (d[d.len() / 2] * 3 / 2).max(1000)
    }

    /// The field names, in file order.
    pub fn field_names(&self) -> Vec<&str> {
        self.sweep.fields.iter().map(|f| f.name.as_str()).collect()
    }

    /// The native gate at `time_ms` and `height_km` above the antenna, or `None` where no ray is
    /// within the tolerance or the height is outside the gates.
    pub fn gate_at(&self, field: usize, time_ms: i64, height_km: f64) -> Option<ProfileReading> {
        let f = self.sweep.fields.get(field)?;
        let rays = &self.sweep.rays;
        let i = rays.partition_point(|r| r.time_ms < time_ms);
        let ray = [i.checked_sub(1), (i < rays.len()).then_some(i)]
            .into_iter()
            .flatten()
            .min_by_key(|&k| (rays[k].time_ms - time_ms).abs())?;
        if (rays[ray].time_ms - time_ms).abs() > self.ray_tolerance_ms() {
            return None;
        }
        let el = rays[ray].elevation;
        let sin = f64::from(el).to_radians().sin();
        if sin.abs() < 0.05 || !height_km.is_finite() || height_km < 0.0 {
            return None;
        }
        let range_m = height_km * 1000.0 / sin.abs();
        let s = &self.sweep;
        // A gate spans half a spacing either side of its centre.
        let g =
            ((range_m - f64::from(s.first_gate_m)) / f64::from(s.gate_m.max(1e-3)) + 0.5).floor();
        if g < 0.0 || g as usize >= s.gates {
            return None;
        }
        let gate = g as usize;
        let range_km = (f64::from(s.first_gate_m) + f64::from(s.gate_m) * gate as f64) / 1000.0;
        let v = f
            .values
            .get(ray * s.gates + gate)
            .copied()
            .unwrap_or(f32::NAN);
        Some(ProfileReading {
            ray,
            gate,
            time_ms: rays[ray].time_ms,
            elevation_deg: el,
            range_km,
            height_km: range_km * sin.abs(),
            value: v.is_finite().then_some(v),
        })
    }

    /// A time × height panel: column 0 is the first ray's time, the last column the last ray's;
    /// row 0 is `top_km`, the last row the antenna.
    pub fn panel(
        &self,
        field: usize,
        cols: usize,
        rows: usize,
        top_km: f32,
    ) -> Option<CrossSection> {
        self.sweep.fields.get(field)?;
        let (cols, rows) = (cols.max(2), rows.max(2));
        let (t0, t1) = self.time_span_ms();
        let mut dbz = vec![None; cols * rows];
        for col in 0..cols {
            let t = t0 + ((t1 - t0) as f64 * col as f64 / (cols - 1) as f64).round() as i64;
            for row in 0..rows {
                let h = f64::from(top_km) * (1.0 - row as f64 / (rows - 1) as f64);
                dbz[row * cols + col] = self.gate_at(field, t, h).and_then(|g| g.value);
            }
        }
        let beam_covered = dbz.iter().map(Option::is_some).collect();
        Some(CrossSection {
            cols,
            rows,
            max_height_km: top_km,
            length_km: (t1 - t0) as f64 / 1000.0,
            dbz,
            beam_covered,
            beam_lines: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::polar_build::Field;

    /// 60 rays, one every 2 s, at 90°; 100 gates of 30 m from 15 m. Value = ray + gate/100,
    /// with rays 20..25 missing (a gap) and gate 50 of every ray bad.
    fn stare() -> PolarSweep {
        let rays: Vec<Ray> = (0..60)
            .filter(|r| !(20..25).contains(r))
            .map(|r| Ray {
                time_ms: 1_000_000 + r * 2000,
                azimuth: 0.0,
                elevation: 90.0,
            })
            .collect();
        let values = rays
            .iter()
            .flat_map(|r| {
                let k = (r.time_ms - 1_000_000) / 2000;
                (0..100).map(move |g| {
                    if g == 50 {
                        f32::NAN
                    } else {
                        k as f32 + g as f32 / 100.0
                    }
                })
            })
            .collect();
        PolarSweep {
            fixed_angle: 90.0,
            rays,
            gates: 100,
            first_gate_m: 15.0,
            gate_m: 30.0,
            fields: vec![Field {
                slot: 0,
                name: "DBZ".into(),
                values,
            }],
            positions: Vec::new(),
            mode: Some("vertical_pointing".into()),
        }
    }

    #[test]
    fn a_point_reads_the_ray_nearest_its_time_and_the_gate_at_its_height() {
        let p = Profile::new(1, stare());
        assert_eq!(p.ray_tolerance_ms(), 3000);
        let g = p
            .gate_at(0, 1_000_000 + 10 * 2000 + 400, 0.015 + 0.030 * 7.0)
            .unwrap();
        assert_eq!((g.ray, g.gate), (10, 7));
        assert!((g.value.unwrap() - 10.07).abs() < 1e-4);
        assert!((p.top_km() - 2.985).abs() < 1e-6);
        // The gap in the rays and the bad gate stay empty; past the top is nothing.
        assert!(p.gate_at(0, 1_000_000 + 22 * 2000, 1.0).is_none());
        assert_eq!(
            p.gate_at(0, 1_000_000, 0.015 + 0.030 * 50.0).unwrap().value,
            None
        );
        assert!(p.gate_at(0, 1_000_000, 4.0).is_none());
    }

    #[test]
    fn the_panel_runs_from_the_first_ray_to_the_last_with_the_antenna_at_the_bottom() {
        let p = Profile::new(1, stare());
        let cs = p.panel(0, 60, 31, 3.0).unwrap();
        assert_eq!(cs.length_km, 118.0); // seconds, here
                                         // Bottom-left: first ray, lowest gate.
        assert!((cs.dbz[30 * 60].unwrap() - 0.0).abs() < 0.01);
        // Columns over the gap are empty.
        let gap_col = (22.0 * 59.0 / 59.0) as usize;
        assert!(cs.dbz[15 * 60 + gap_col].is_none());
    }

    #[test]
    fn rays_out_of_time_order_are_put_in_order_with_their_values() {
        let mut s = stare();
        s.rays.swap(0, 1);
        let g = s.gates;
        let (a, b) = s.fields[0].values.split_at_mut(g);
        a.swap_with_slice(&mut b[..g]);
        let p = Profile::new(1, s);
        assert!(p.rays().windows(2).all(|w| w[0].time_ms <= w[1].time_ms));
        assert_eq!(p.sweep.fields[0].values[3], 0.03);
    }
}

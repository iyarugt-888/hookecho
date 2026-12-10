//! A moving radar's track: where the platform was during each sweep, as the file recorded it
//! per ray, beside where HookEcho draws the sweep from.
//!
//! The plan-position model has one antenna position per volume, so a ship or aircraft volume is
//! drawn from its first ray's position. [`summary`] says, per sweep, where the platform started
//! and ended, how far and how fast it went and on what heading, and the farthest any of that
//! sweep's rays was from the drawn position — the error the single position puts into that
//! sweep's geolocation. Nothing is corrected; the file's positions are reported as recorded.

use crate::polar_build::PolarSweep;

/// One sweep's platform motion.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepTrack {
    /// 1-based sweep number.
    pub sweep: usize,
    pub start: (f64, f64, f64),
    pub end: (f64, f64, f64),
    /// Straight-line distance from start to end, km.
    pub moved_km: f64,
    /// Ground speed over the sweep, km/h, when its rays span time.
    pub speed_kmh: Option<f64>,
    /// Initial great-circle bearing from start to end, degrees from north.
    pub heading_deg: Option<f64>,
    /// Farthest any ray's position is from the drawn position, km.
    pub off_drawn_km: f64,
}

/// Great-circle distance, km.
pub fn distance_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (p1, p2) = (a.0.to_radians(), b.0.to_radians());
    let dp = p2 - p1;
    let dl = (b.1 - a.1).to_radians();
    let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * 6371.0088 * h.sqrt().min(1.0).asin()
}

/// Initial bearing from `a` to `b`, degrees in [0, 360).
pub fn bearing_deg(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (p1, p2) = (a.0.to_radians(), b.0.to_radians());
    let dl = (b.1 - a.1).to_radians();
    let y = dl.sin() * p2.cos();
    let x = p1.cos() * p2.sin() - p1.sin() * p2.cos() * dl.cos();
    y.atan2(x).to_degrees().rem_euclid(360.0)
}

/// The track of every sweep that records per-ray positions, against the drawn position.
pub fn summary(sweeps: &[PolarSweep], drawn: (f64, f64)) -> Vec<SweepTrack> {
    sweeps
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let pts: Vec<(usize, (f64, f64, f64))> = s
                .positions
                .iter()
                .copied()
                .enumerate()
                .filter(|(_, p)| p.0.is_finite() && p.1.is_finite())
                .collect();
            let (&(ia, start), &(ib, end)) = (pts.first()?, pts.last()?);
            let moved_km = distance_km((start.0, start.1), (end.0, end.1));
            let dt_h = s
                .rays
                .get(ib)
                .zip(s.rays.get(ia))
                .map(|(b, a)| (b.time_ms - a.time_ms) as f64 / 3_600_000.0)
                .filter(|h| *h > 0.0);
            Some(SweepTrack {
                sweep: i + 1,
                start,
                end,
                moved_km,
                speed_kmh: dt_h.map(|h| moved_km / h),
                heading_deg: (moved_km > 0.01)
                    .then(|| bearing_deg((start.0, start.1), (end.0, end.1))),
                off_drawn_km: pts
                    .iter()
                    .map(|(_, p)| distance_km(drawn, (p.0, p.1)))
                    .fold(0.0, f64::max),
            })
        })
        .collect()
}

/// One line per sweep for the source page.
pub fn lines(track: &[SweepTrack]) -> Vec<(String, String)> {
    track
        .iter()
        .map(|t| {
            (
                format!("Platform track, sweep {}", t.sweep),
                format!(
                    "({:.4}, {:.4}, {:.0} m) → ({:.4}, {:.4}, {:.0} m): {:.2} km{}{}; drawn up to \
                     {:.2} km from where its rays were measured",
                    t.start.0,
                    t.start.1,
                    t.start.2,
                    t.end.0,
                    t.end.1,
                    t.end.2,
                    t.moved_km,
                    t.heading_deg
                        .map(|h| format!(" heading {h:.0}°"))
                        .unwrap_or_default(),
                    t.speed_kmh
                        .map(|v| format!(" at {v:.0} km/h"))
                        .unwrap_or_default(),
                    t.off_drawn_km
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::polar_build::Ray;

    fn sweep(start: (f64, f64), step_deg_lat: f64, rays: usize, t0: i64) -> PolarSweep {
        PolarSweep {
            fixed_angle: 0.5,
            rays: (0..rays)
                .map(|r| Ray {
                    time_ms: t0 + r as i64 * 100,
                    azimuth: r as f32,
                    elevation: 0.5,
                })
                .collect(),
            gates: 1,
            first_gate_m: 0.0,
            gate_m: 1.0,
            fields: Vec::new(),
            mode: None,
            positions: (0..rays)
                .map(|r| (start.0 + r as f64 * step_deg_lat, start.1, 3000.0))
                .collect(),
        }
    }

    #[test]
    fn each_sweep_reports_its_motion_and_its_distance_from_the_drawn_position() {
        // Northbound: 0.001° of latitude per ray, 360 rays over 35.9 s.
        let s1 = sweep((35.0, -97.0), 0.001, 360, 0);
        let s2 = sweep((35.4, -97.0), 0.001, 360, 60_000);
        let t = summary(&[s1, s2], (35.0, -97.0));
        assert_eq!(t.len(), 2);
        assert!(
            (t[0].moved_km - 0.359 * 111.195).abs() < 0.1,
            "{}",
            t[0].moved_km
        );
        assert!(t[0].heading_deg.unwrap() < 0.5 || t[0].heading_deg.unwrap() > 359.5);
        let v = t[0].speed_kmh.unwrap();
        assert!((v - 39.92 / (35.9 / 3600.0)).abs() < 20.0, "{v}");
        assert!((t[1].off_drawn_km - 0.759 * 111.195).abs() < 0.2);
        assert!(
            lines(&t)[1].1.contains("drawn up to 84."),
            "{:?}",
            lines(&t)[1]
        );
    }

    #[test]
    fn a_fixed_radar_has_no_track() {
        let mut s = sweep((35.0, -97.0), 0.0, 10, 0);
        s.positions.clear();
        assert!(summary(&[s], (35.0, -97.0)).is_empty());
        assert!((bearing_deg((0.0, 0.0), (0.0, 1.0)) - 90.0).abs() < 1e-9);
    }
}

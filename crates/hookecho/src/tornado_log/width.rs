//! An estimate of a tornado's width from what the radar measured: the debris signature's
//! footprint where there is one, else the rotation's. Only an estimate, and always shown as one.
//!
//! Neither footprint is the damage path. A debris signature is the lofted debris cloud, which is
//! wider than the strip on the ground that was damaged, and wider the more of it the tornado
//! lofts: here the damage path is taken as a fifth to a little over half of its diameter (Moore,
//! 2013, surveyed 1.3 mi at its widest, reads 1.0 to 2.9 km at its peak). A rotation's footprint
//! is the parent circulation's core, wider still: the damage is roughly 15 to 50% of it. Both are
//! measured in beams about a degree wide, so a footprint that is no wider than a couple of beams
//! says only that the tornado is narrower than that ([`WidthEstimate::resolved`]).

use serde::{Deserialize, Serialize};

/// Beam width of a WSR-88D, radians (0.95°).
const BEAM_RAD: f32 = 0.95 * std::f32::consts::PI / 180.0;
/// A gate's length, km: nothing narrower than this is measured either.
const GATE_KM: f32 = 0.25;
/// A footprint needs to span this many beams to say how wide it is.
const RESOLVED_BEAMS: f32 = 1.5;
/// Debris footprint to damage path: the low and high ends.
const DEBRIS_SHARE: (f32, f32) = (0.2, 0.55);
/// Rotation footprint to damage path.
const ROTATION_SHARE: (f32, f32) = (0.15, 0.5);
/// The narrowest and widest an estimate can say (m): a rope, and past the widest on record.
const MIN_M: f32 = 20.0;
const MAX_M: f32 = 4500.0;

/// What the estimate was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Basis {
    Debris,
    Rotation,
}

impl Basis {
    pub fn label(self) -> &'static str {
        match self {
            Basis::Debris => "debris signature",
            Basis::Rotation => "rotation",
        }
    }
}

/// A width estimate: a range, in metres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WidthEstimate {
    pub low_m: f32,
    pub high_m: f32,
    pub basis: Basis,
    /// Whether the footprint was wider than the beam. When not, the tornado is narrower than
    /// `high_m` and nothing more can be said.
    pub resolved: bool,
}

impl WidthEstimate {
    /// Its middle, for comparing and charting.
    pub fn mid_m(&self) -> f32 {
        (self.low_m * self.high_m).sqrt()
    }

    /// "≈ 150–400 m", "≈ 0.3–0.8 mi", or "under ≈ 400 yd" when the beam could not resolve it.
    pub fn text(&self, metric: bool) -> String {
        let one = |m: f32| -> (f32, &'static str) {
            if metric {
                if m >= 1000.0 {
                    (m / 1000.0, "km")
                } else {
                    (m, "m")
                }
            } else {
                let yd = m * 1.093_613;
                if yd >= 1760.0 {
                    (yd / 1760.0, "mi")
                } else {
                    (yd, "yd")
                }
            }
        };
        let nice = |v: f32, unit: &str| -> String {
            if unit == "km" || unit == "mi" {
                format!("{v:.1}")
            } else if v >= 100.0 {
                format!("{:.0}", (v / 50.0).round() * 50.0)
            } else {
                format!("{:.0}", (v / 10.0).round().max(1.0) * 10.0)
            }
        };
        let (hi, hu) = one(self.high_m);
        if !self.resolved {
            return format!("under \u{2248}{}\u{a0}{hu}", nice(hi, hu));
        }
        let (lo, lu) = one(self.low_m);
        if lu == hu {
            format!("\u{2248}{}\u{2013}{}\u{a0}{hu}", nice(lo, lu), nice(hi, hu))
        } else {
            format!(
                "\u{2248}{}\u{a0}{lu}\u{2013}{}\u{a0}{hu}",
                nice(lo, lu),
                nice(hi, hu)
            )
        }
    }
}

/// The beam's width at `range_km`, or a gate's length where that is wider.
fn beam_km(range_km: f32) -> f32 {
    (range_km * BEAM_RAD).max(GATE_KM)
}

/// Estimate from the footprints measured: a debris signature's area (km²) and range (km), and the
/// rotation's footprint width (km) and range. The debris wins where there is one: it is the
/// tornado's own, where the rotation is its parent's.
pub fn estimate(debris: Option<(f32, f32)>, rotation: Option<(f32, f32)>) -> Option<WidthEstimate> {
    let (size_km, range_km, share, basis) = match (debris, rotation) {
        (Some((area, range)), _) if area > 0.0 => (
            2.0 * (area / std::f32::consts::PI).sqrt(),
            range,
            DEBRIS_SHARE,
            Basis::Debris,
        ),
        (_, Some((width, range))) if width > 0.0 => (width, range, ROTATION_SHARE, Basis::Rotation),
        _ => return None,
    };
    let beam = beam_km(range_km);
    let resolved = size_km > RESOLVED_BEAMS * beam;
    // An unresolved footprint is about the beam's own size: the tornado fits inside it.
    let size_km = if resolved { size_km } else { size_km.max(beam) };
    let high_m = (size_km * share.1 * 1000.0).clamp(MIN_M, MAX_M);
    let low_m = (size_km * share.0 * 1000.0).clamp(MIN_M, high_m);
    Some(WidthEstimate {
        low_m,
        high_m,
        basis,
        resolved,
    })
}

/// How far a debris signature can be from the rotation and still be its debris (km).
const DEBRIS_KM: f32 = 3.0;

/// The estimate for one analysed circulation: its nearest debris signature, else the footprint of
/// its rotation on the lowest tilt it reaches.
pub fn of_analysed(a: &wxdata::llsd_analyst::Analysed) -> Option<WidthEstimate> {
    let debris = a
        .debris
        .iter()
        .filter(|(_, _, km)| *km <= DEBRIS_KM)
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(h, _, _)| (h.area_km2, h.range_km));
    let rotation = a
        .tracked
        .column
        .members
        .first()
        .map(|m| (m.object.width_km, m.object.range_km));
    estimate(debris, rotation)
}

/// The widest of several estimates, by their middles.
pub fn widest(all: impl IntoIterator<Item = WidthEstimate>) -> Option<WidthEstimate> {
    all.into_iter()
        .max_by(|a, b| a.mid_m().total_cmp(&b.mid_m()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debris_is_read_before_rotation_and_both_are_ranges() {
        // A debris ball of 1 km² 40 km out: 1.13 km across, so about 250 to 600 m of damage.
        let d = estimate(Some((1.0, 40.0)), Some((3.0, 40.0))).unwrap();
        assert_eq!(d.basis, Basis::Debris);
        assert!(d.resolved);
        assert!(
            (d.low_m - 226.0).abs() < 5.0 && (d.high_m - 620.0).abs() < 5.0,
            "{d:?}"
        );
        assert_eq!(d.text(true), "\u{2248}250\u{2013}600\u{a0}m");
        assert_eq!(d.text(false), "\u{2248}250\u{2013}700\u{a0}yd");
        // Rotation alone: a 2 km core, damage 300 m to 1 km.
        let r = estimate(None, Some((2.0, 40.0))).unwrap();
        assert_eq!(r.basis, Basis::Rotation);
        assert_eq!(r.text(true), "\u{2248}300\u{a0}m\u{2013}1.0\u{a0}km");
        assert!(estimate(None, None).is_none());
        assert!(estimate(Some((0.0, 40.0)), None).is_none());
    }

    #[test]
    fn a_footprint_no_wider_than_the_beam_is_only_an_upper_bound() {
        // 150 km out the beam is 2.5 km across: a 1.5 km core is inside it.
        let r = estimate(None, Some((1.5, 150.0))).unwrap();
        assert!(!r.resolved);
        assert!(
            r.text(false).starts_with("under \u{2248}"),
            "{}",
            r.text(false)
        );
        // The widest of several is the one with the widest middle.
        let w = widest([r, estimate(None, Some((4.0, 30.0))).unwrap()]).unwrap();
        assert!(w.resolved);
    }
}

//! What a volume's beams measured over places on the ground, kept beam by beam.
//!
//! [`crate::xsection::build`] fills the air between beams. Here nothing is filled: a height is
//! known only inside a beam's half-power width, and its value is that beam's own gate. A section
//! is a row of these columns along a line; a time-height history is one place's column a scan.

use crate::level2::BinnedSweep;
use crate::xsection::{
    beam_height_km, dist_bearing, gate_over_ground, sample_profile, slant_from_ground_km,
    BeamRiseLine, CrossSection,
};

/// Half of a WSR-88D's half-power beamwidth, degrees.
const HALF_BEAM_DEG: f64 = 0.475;

/// What one beam found over a place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gate {
    Value(f32),
    /// Scanned, and nothing above the radar's threshold.
    NoEcho,
    /// Echo that could not be placed in range.
    Folded,
}

/// One beam over a place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beam {
    pub elevation_deg: f32,
    /// Beam centre, km above the radar, and half its width there.
    pub height_km: f32,
    pub half_km: f32,
    /// When it was scanned, ms since 1970; `None` when the scan does not say.
    pub time_ms: Option<i64>,
    pub gate: Gate,
    pub at: GateId,
}

/// Which gate of a sweep a value was read from: the same one is the same measurement, whatever
/// view shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GateId {
    /// Row of the sweep, of `rows` around the compass.
    pub row: u16,
    pub rows: u16,
    /// Gate along it, and its slant range in metres.
    pub gate: u16,
    pub range_m: u32,
}

impl GateId {
    /// Compass bearing of the middle of the row, degrees.
    pub fn azimuth_deg(self) -> f32 {
        (f32::from(self.row) + 0.5) * 360.0 / f32::from(self.rows.max(1))
    }
}

/// How a height over a place stands to the beams there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Support {
    /// Inside this beam: measured.
    In(Beam),
    /// Inside a tilt that has no radial in this direction.
    NoRadial(Beam),
    /// Between two beams, `km` of air apart.
    Between { km: f32 },
    /// Under the lowest beam.
    Under,
    /// Over the highest: the cone of silence.
    Over,
    /// Past every tilt's last gate, or none was scanned here.
    Outside,
}

/// The beams over one place: those that measured, and those a tilt should have had but no radial
/// was recorded in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Place {
    pub beams: Vec<Beam>,
    pub lost: Vec<Beam>,
}

impl Place {
    pub fn new(sweeps: &[BinnedSweep], lon: f64, lat: f64) -> Self {
        let mut out = Self::default();
        for s in sweeps {
            let (ground, az) =
                dist_bearing(f64::from(s.radar_lon), f64::from(s.radar_lat), lon, lat);
            match beam_of(s, ground, az) {
                Some((beam, true)) => out.beams.push(beam),
                Some((beam, false)) => out.lost.push(beam),
                None => {}
            }
        }
        let height = |a: &Beam, b: &Beam| a.height_km.total_cmp(&b.height_km);
        out.beams.sort_by(height);
        out.lost.sort_by(height);
        out
    }

    pub fn support(&self, height_km: f32) -> Support {
        support(&self.beams, &self.lost, height_km)
    }

    /// The value the filled display shows at a height no beam passed, worked out from beams above
    /// and below. An estimate, never a measurement: `None` inside a beam.
    pub fn estimate(&self, height_km: f32) -> Option<f32> {
        if through(&self.beams, height_km).is_some() {
            return None;
        }
        sample_profile(&known(&self.beams), f64::from(height_km)).0
    }
}

/// What [`sample_profile`] fills in from: every beam that says what is there, dry ones too.
fn known(beams: &[Beam]) -> Vec<(f64, Option<f32>)> {
    let value = |b: &Beam| match b.gate {
        Gate::Value(v) => Some((f64::from(b.height_km), Some(v))),
        Gate::NoEcho => Some((f64::from(b.height_km), None)),
        Gate::Folded => None,
    };
    beams.iter().filter_map(value).collect()
}

/// How `height_km` stands to `beams` and to the ones `lost`, each lowest first.
pub fn support(beams: &[Beam], lost: &[Beam], height_km: f32) -> Support {
    if let Some(b) = through(beams, height_km) {
        return Support::In(*b);
    }
    if let Some(b) = through(lost, height_km) {
        return Support::NoRadial(*b);
    }
    let up = beams.partition_point(|b| b.height_km < height_km);
    match (up.checked_sub(1).map(|i| &beams[i]), beams.get(up)) {
        (Some(a), Some(b)) => Support::Between {
            km: (b.height_km - b.half_km) - (a.height_km + a.half_km),
        },
        (None, Some(_)) => Support::Under,
        (Some(_), None) => Support::Over,
        (None, None) => Support::Outside,
    }
}

/// `s`'s beam over a place `ground` km out toward `az`, and whether a radial was recorded there.
/// Every view reads its gates through this.
pub(crate) fn beam_of(s: &BinnedSweep, ground: f64, az: f64) -> Option<(Beam, bool)> {
    let (cell, slant) = gate_over_ground(s, ground, az)?;
    let (row, gate) = (cell / s.gate_count, cell % s.gate_count);
    let time_ms = s.bin_time_ms.get(row).copied();
    let scanned = crate::xsection::scanned(s, cell);
    let found = match s.data[cell] {
        0 => Gate::NoEcho,
        1 => Gate::Folded,
        code => {
            Gate::Value(s.value_min + (f32::from(code) - 2.0) / 253.0 * (s.value_max - s.value_min))
        }
    };
    let beam = Beam {
        elevation_deg: s.elevation_deg,
        height_km: beam_height_km(slant, f64::from(s.elevation_deg)) as f32,
        half_km: (slant * HALF_BEAM_DEG.to_radians().tan()) as f32,
        time_ms: time_ms.filter(|_| scanned),
        gate: found,
        at: GateId {
            row: row as u16,
            rows: s.az_bins as u16,
            gate: gate as u16,
            range_m: ((s.first_gate_km + gate as f32 * s.gate_interval_km) * 1000.0).round() as u32,
        },
    };
    Some((beam, scanned))
}

/// Every beam over `(lon, lat)`, lowest first. A direction no radial was recorded in has none.
pub fn beams_at(sweeps: &[BinnedSweep], lon: f64, lat: f64) -> Vec<Beam> {
    Place::new(sweeps, lon, lat).beams
}

/// The beam whose centre is nearest `height_km`.
pub fn nearest(beams: &[Beam], height_km: f32) -> Option<&Beam> {
    let off = |b: &&Beam| (b.height_km - height_km).abs();
    beams.iter().min_by(|a, b| off(a).total_cmp(&off(b)))
}

/// The beam that measured `height_km`: the nearest, when the height is inside it.
pub fn through(beams: &[Beam], height_km: f32) -> Option<&Beam> {
    nearest(beams, height_km).filter(|b| (b.height_km - height_km).abs() <= b.half_km)
}

/// The columns along a line, evenly spaced from its first end to its last.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LineColumns {
    pub length_km: f64,
    pub columns: Vec<Vec<Beam>>,
    /// Beside each, the beams of tilts with no radial in that direction.
    pub lost: Vec<Vec<Beam>>,
    /// Compass bearing from the radar to each column, degrees.
    pub azimuths: Vec<f32>,
}

impl LineColumns {
    /// `None` without sweeps. Columns are placed as [`crate::xsection::build`] places them.
    pub fn along(sweeps: &[BinnedSweep], a: [f64; 2], b: [f64; 2], columns: usize) -> Option<Self> {
        let s = sweeps.first()?;
        let radar = (f64::from(s.radar_lon), f64::from(s.radar_lat));
        let n = columns.max(2);
        let places = (0..n).map(|i| {
            let t = i as f64 / (n - 1) as f64;
            [0, 1].map(|k| a[k] + (b[k] - a[k]) * t)
        });
        let mut out = Self {
            length_km: dist_bearing(a[0], a[1], b[0], b[1]).0,
            ..Self::default()
        };
        for p in places {
            let place = Place::new(sweeps, p[0], p[1]);
            out.columns.push(place.beams);
            out.lost.push(place.lost);
            out.azimuths
                .push(dist_bearing(radar.0, radar.1, p[0], p[1]).1 as f32);
        }
        Some(out)
    }

    /// The column nearest `along_km` from the first end.
    pub fn index(&self, along_km: f64) -> usize {
        let last = self.columns.len().saturating_sub(1);
        (along_km / self.length_km.max(1e-9) * last as f64)
            .round()
            .clamp(0.0, last as f64) as usize
    }

    /// The same columns with a motion (east, north, m/s) taken off every velocity.
    pub fn storm_relative(&self, (u, v): (f32, f32)) -> Self {
        let mut out = self.clone();
        for (beams, az) in out.columns.iter_mut().zip(&self.azimuths) {
            let (sin, cos) = az.to_radians().sin_cos();
            for b in beams {
                let along = (u * sin + v * cos) * b.elevation_deg.to_radians().cos();
                if let Gate::Value(x) = &mut b.gate {
                    *x -= along;
                }
            }
        }
        out
    }

    /// The panel these columns draw, `rows` high, from `base(column)` km above the radar to
    /// `top_km` over that. A cell is covered only inside a beam; covered without a value is
    /// scanned with no echo. With `fill`, a height between two beams gets a value worked out from
    /// both, as [`crate::xsection::build`] does, and is still not covered.
    pub fn section(
        &self,
        rows: usize,
        top_km: f32,
        base: impl Fn(usize) -> f32,
        fill: bool,
    ) -> CrossSection {
        let (cols, rows) = (self.columns.len(), rows.max(2));
        let mut dbz = vec![None; cols * rows];
        let mut beam_covered = vec![false; cols * rows];
        let mut beam_lines: Vec<BeamRiseLine> = Vec::new();
        for (c, beams) in self.columns.iter().enumerate() {
            let foot = base(c);
            let known = known(beams);
            for r in 0..rows {
                let above = top_km * (1.0 - r as f32 / (rows - 1) as f32);
                if let Some(b) = through(beams, foot + above) {
                    beam_covered[r * cols + c] = true;
                    if let Gate::Value(v) = b.gate {
                        dbz[r * cols + c] = Some(v);
                    }
                } else if fill {
                    dbz[r * cols + c] = sample_profile(&known, f64::from(foot + above)).0;
                }
            }
            for b in beams {
                let same = |l: &&mut BeamRiseLine| (l.elevation_deg - b.elevation_deg).abs() < 0.05;
                let height = Some(b.height_km - foot).filter(|h| (0.0..=top_km).contains(h));
                match beam_lines.iter_mut().find(same) {
                    Some(l) => l.height_km[c] = height,
                    None => {
                        let mut l = BeamRiseLine {
                            elevation_deg: b.elevation_deg,
                            height_km: vec![None; cols],
                        };
                        l.height_km[c] = height;
                        beam_lines.push(l);
                    }
                }
            }
        }
        beam_lines.sort_by(|a, b| a.elevation_deg.total_cmp(&b.elevation_deg));
        CrossSection {
            cols,
            rows,
            max_height_km: top_km,
            length_km: self.length_km,
            dbz,
            beam_covered,
            beam_lines,
        }
    }
}

/// How high the beam of `elevation_deg` is over a place `ground_km` from the radar, km.
pub fn beam_over_km(ground_km: f64, elevation_deg: f64) -> f64 {
    beam_height_km(
        slant_from_ground_km(ground_km, elevation_deg),
        elevation_deg,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level2::{BinnedSweep, Moment};

    /// A sweep whose every gate holds `code`, scanned at `time`.
    fn sweep(elevation_deg: f32, code: u8, time: i64) -> BinnedSweep {
        let (az_bins, gate_count) = (360, 400);
        BinnedSweep {
            moment: Moment::Velocity,
            az_bins,
            gate_count,
            data: vec![code; az_bins * gate_count],
            first_gate_km: 0.0,
            gate_interval_km: 0.5,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg,
            value_min: -50.0,
            value_max: 76.5,
            bin_time_ms: vec![time; az_bins],
            ..Default::default()
        }
    }

    const A: [f64; 2] = [-97.8, 35.4];
    const B: [f64; 2] = [-97.2, 35.4];

    #[test]
    fn a_height_belongs_to_the_beam_it_is_inside_and_to_nothing_else() {
        let mut dead = sweep(8.0, 200, 3_000);
        dead.bin_time_ms.fill(0);
        let sweeps = [sweep(5.0, 0, 2_000), sweep(0.5, 102, 1_000), dead];
        let beams = beams_at(&sweeps, A[0], A[1]);
        assert_eq!(
            beams.len(),
            2,
            "a direction no radial covered was not scanned"
        );
        assert!(beams[0].elevation_deg < 1.0 && beams[0].time_ms == Some(1_000));
        assert_eq!(beams[0].gate, Gate::Value(0.0));
        let gap = (beams[0].height_km + beams[1].height_km) / 2.0;
        assert!(through(&beams, gap).is_none(), "between the beams");
        assert_eq!(
            through(&beams, beams[1].height_km).unwrap().gate,
            Gate::NoEcho
        );
        assert!(through(&beams, beams[1].height_km + beams[1].half_km * 1.1).is_none());
        assert_eq!(nearest(&beams, 40.0).unwrap().elevation_deg, 5.0);
    }

    #[test]
    fn every_way_of_not_being_measured_is_told_apart() {
        let mut dead = sweep(3.0, 200, 3_000);
        dead.bin_time_ms.fill(0);
        let sweeps = [sweep(5.0, 1, 2_000), sweep(0.5, 102, 1_000), dead];
        let p = Place::new(&sweeps, A[0], A[1]);
        assert_eq!((p.beams.len(), p.lost.len()), (2, 1));
        let [low, high] = [p.beams[0], p.beams[1]];
        // A measured zero, and an echo of unknown place, are both measurements.
        assert!(matches!(p.support(low.height_km), Support::In(b) if b.gate == Gate::Value(0.0)));
        assert!(matches!(p.support(high.height_km), Support::In(b) if b.gate == Gate::Folded));
        let gone = p.lost[0].height_km;
        assert!(matches!(p.support(gone), Support::NoRadial(b) if b.elevation_deg == 3.0));
        assert_eq!(p.lost[0].time_ms, None);
        let gap = high.height_km - high.half_km - 0.1;
        let Support::Between { km } = p.support(gap) else {
            panic!("{:?}", p.support(gap));
        };
        let air = high.height_km - high.half_km - low.height_km - low.half_km;
        assert!((km - air).abs() < 1e-4);
        assert_eq!(p.support(0.0), Support::Under);
        assert_eq!(p.support(high.height_km * 2.0), Support::Over);
        assert_eq!(
            Place::new(&sweeps, -92.0, 35.0).support(3.0),
            Support::Outside
        );
        assert_eq!(
            p.estimate(low.height_km),
            None,
            "measured, so not worked out"
        );
        // The gate under the place, by its own number.
        let at = low.at;
        let (km, az) = dist_bearing(-97.0, 35.0, A[0], A[1]);
        assert!((f64::from(at.azimuth_deg()) - az).abs() <= 0.5);
        assert!((f64::from(at.range_m) / 1000.0 - km).abs() < 0.5);
        let s = &sweeps[1];
        let cell = usize::from(at.row) * s.gate_count + usize::from(at.gate);
        assert_eq!(s.data[cell], 102);
    }

    #[test]
    fn a_section_draws_the_columns_it_reads() {
        let sweeps = [sweep(0.5, 102, 1_000), sweep(3.0, 142, 2_000)];
        let line = LineColumns::along(&sweeps, A, B, 41).unwrap();
        let s = line.section(121, 12.0, |_| 0.0, false);
        let (mut seen, mut unseen) = (0, 0);
        assert_eq!(line.columns.len(), s.cols);
        for (c, column) in line.columns.iter().enumerate() {
            for r in 0..s.rows {
                let h = 12.0 * (1.0 - r as f32 / 120.0);
                match through(column, h) {
                    Some(b) => {
                        seen += 1;
                        assert!(s.is_covered(c, r));
                        assert_eq!(s.at(c, r).map(Gate::Value), Some(b.gate));
                    }
                    None => {
                        unseen += 1;
                        assert!(!s.is_covered(c, r) && s.at(c, r).is_none());
                    }
                }
            }
        }
        assert!(seen > 500 && unseen > 2_000, "{seen} {unseen}");
        // Above the ground the same air is lower on the panel by as much as the ground stands up.
        let raised = line.section(121, 12.0, |_| 1.0, false);
        let c = 20;
        let row = |s: &CrossSection| (0..s.rows).find(|r| s.is_covered(c, *r)).unwrap();
        assert_eq!(row(&raised) - row(&s), 10);
        assert_eq!(s.beam_lines.len(), 2);
        let filled = line.section(121, 12.0, |_| 0.0, true);
        assert_eq!(filled.beam_covered, s.beam_covered);
        assert!(filled.dbz.iter().flatten().count() > s.dbz.iter().flatten().count());
    }

    #[test]
    fn storm_motion_comes_off_along_the_beam_only() {
        // Due north of the radar a storm going north shows its whole speed, one going east none.
        let line = LineColumns::along(&[sweep(0.5, 102, 1)], [-97.0, 35.4], [-97.0, 35.6], 2);
        let line = line.unwrap();
        let north = line.storm_relative((0.0, 20.0));
        let east = line.storm_relative((20.0, 0.0));
        let of = |l: &LineColumns| match l.columns[0][0].gate {
            Gate::Value(v) => v,
            _ => panic!(),
        };
        assert!((of(&north) + 20.0).abs() < 0.01);
        assert!(of(&east).abs() < 0.01);
    }
}

//! Level 2 acquisition and sweep binning.
//!
//! Pipeline: AWS archive listing -> download an Archive II volume -> decode to a
//! [`Scan`] -> bin a chosen moment of one sweep into a dense polar grid the GPU can
//! sample. The binned grid is deliberately simple (fixed azimuth bins, `u8` values)
//! so the render side is a single texture upload.

use nexrad_model::data::{DataMoment, MomentData, MomentValue, Sweep};
use std::path::PathBuf;

#[cfg(not(target_arch = "wasm32"))]
pub mod arriving;
pub mod temporal;

/// Re-exported so the app can name decoded volumes without depending on `nexrad-model`.
pub use nexrad_model::data::Scan;

/// Which radar moment to extract from a sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Moment {
    Reflectivity,
    Velocity,
    SpectrumWidth,
    DifferentialReflectivity,
    DifferentialPhase,
    /// Specific differential phase — not transmitted; derived from [`Moment::DifferentialPhase`]
    /// at bin time by [`crate::kdp`].
    SpecificDifferentialPhase,
    CorrelationCoefficient,
}

impl Moment {
    /// All moments, in toolbox/hotkey display order (REF..RHO).
    pub const ALL: [Moment; 7] = [
        Moment::Reflectivity,
        Moment::Velocity,
        Moment::SpectrumWidth,
        Moment::DifferentialReflectivity,
        Moment::DifferentialPhase,
        Moment::SpecificDifferentialPhase,
        Moment::CorrelationCoefficient,
    ];

    /// Short product code shown on toolbox buttons and accepted on the CLI.
    pub fn short_name(&self) -> &'static str {
        match self {
            Moment::Reflectivity => "REF",
            Moment::Velocity => "VEL",
            Moment::SpectrumWidth => "SW",
            Moment::DifferentialReflectivity => "ZDR",
            Moment::DifferentialPhase => "PHI",
            Moment::SpecificDifferentialPhase => "KDP",
            Moment::CorrelationCoefficient => "CC",
        }
    }

    /// Physical units label for the legend and threshold slider.
    pub fn units(&self) -> &'static str {
        match self {
            Moment::Reflectivity => "dBZ",
            Moment::Velocity | Moment::SpectrumWidth => "m/s",
            Moment::DifferentialReflectivity => "dB",
            Moment::DifferentialPhase => "deg",
            Moment::SpecificDifferentialPhase => "deg/km",
            Moment::CorrelationCoefficient => "",
        }
    }

    /// Parse a short code (case-insensitive); `None` if unrecognized.
    pub fn from_code(code: &str) -> Option<Moment> {
        if code.eq_ignore_ascii_case("RHO") {
            return Some(Moment::CorrelationCoefficient); // legacy code, pre-CC rename
        }
        Moment::ALL
            .iter()
            .copied()
            .find(|m| m.short_name().eq_ignore_ascii_case(code))
    }

    /// Position in [`Moment::ALL`] — a stable index for per-moment arrays.
    pub fn index(self) -> usize {
        Moment::ALL.iter().position(|m| *m == self).unwrap()
    }

    pub(crate) fn select<'a>(
        &self,
        radial: &'a nexrad_model::data::Radial,
    ) -> Option<&'a MomentData> {
        match self {
            Moment::Reflectivity => radial.reflectivity(),
            Moment::Velocity => radial.velocity(),
            Moment::SpectrumWidth => radial.spectrum_width(),
            Moment::DifferentialReflectivity => radial.differential_reflectivity(),
            // KDP rides on the phase field: it is what the derivative is taken of, so sweep
            // selection and gate geometry are decided by ΦDP's presence.
            Moment::DifferentialPhase | Moment::SpecificDifferentialPhase => {
                radial.differential_phase()
            }
            Moment::CorrelationCoefficient => radial.correlation_coefficient(),
        }
    }

    /// Physical value range used to normalize gate values into the 2..=255 `u8` band.
    /// 0 = below-threshold (transparent), 1 = range-folded.
    pub fn value_range(&self) -> (f32, f32) {
        match self {
            Moment::Reflectivity => (-32.0, 95.0),            // dBZ
            Moment::Velocity => (-127.0, 127.0),              // m/s (pre-dealias)
            Moment::SpectrumWidth => (0.0, 63.0),             // m/s
            Moment::DifferentialReflectivity => (-7.9, 7.9),  // dB
            Moment::DifferentialPhase => (0.0, 360.0),        // deg
            Moment::SpecificDifferentialPhase => (-2.0, 8.0), // deg/km
            Moment::CorrelationCoefficient => (0.0, 1.05),
        }
    }
}

/// Whether a sweep has at least one radial carrying `moment` (KDP uses its transmitted PhiDP
/// input). Shared by full and incremental live bin selection so split cuts choose identically.
pub fn sweep_carries_moment(sweep: &Sweep, moment: Moment) -> bool {
    sweep
        .radials()
        .iter()
        .any(|radial| moment.select(radial).is_some())
}

/// A sweep resampled onto a fixed azimuth grid, ready for GPU upload.
///
/// `data` is row-major `[az_bin][gate]`, one `u8` per gate:
/// `0` below threshold, `1` range folded, `2..=255` linearly maps the moment's
/// [`Moment::value_range`].
#[derive(Debug, Clone)]
pub struct BinnedSweep {
    pub moment: Moment,
    pub az_bins: usize,
    pub gate_count: usize,
    pub data: Vec<u8>,
    pub first_gate_km: f32,
    pub gate_interval_km: f32,
    pub radar_lat: f32,
    pub radar_lon: f32,
    pub elevation_deg: f32,
    /// Inverse of `value_range`, for the shader/legend to recover physical units.
    pub value_min: f32,
    pub value_max: f32,
    /// Acquisition time of each azimuth bin, ms since the Unix epoch, `0` where no radial
    /// landed. Empty when the caller did not build one (every fixture and every path that
    /// predates partial-sweep rendering) — treat an empty vector as "timing unknown", never
    /// as "all bins at time zero".
    pub bin_time_ms: Vec<i64>,
    /// Exact plain-moment row writers, populated only by the display/product recording path.
    /// None for derived/dealiased rows and legacy callers. Clones share metadata, never gates.
    pub source_radials: Option<std::sync::Arc<[Option<crate::live_pass::NativeRadialKey>]>>,
    /// The azimuth wedge, `(start_deg, end_deg)` clockwise, still showing the *previous*
    /// rotation because the current one has not swept through it yet. `end < start` means the
    /// wedge crosses north. `None` when every bin came from one pass, which is the normal
    /// archive case.
    ///
    /// suggestions.md §21 asks for an explicit generation mask so retained old data are never
    /// confused with newly scanned data; this is that mask, compressed to the one contiguous
    /// wedge a mechanically rotating antenna can actually leave behind.
    pub stale_arc_deg: Option<(f32, f32)>,
    /// The Nyquist velocity (m/s) the raw radials were folded at and dealiasing unfolded with:
    /// decoded from the radial blocks when they carry a usable value, else the largest raw |v|
    /// ([`crate::dealias::sweep_nyquist`]); [`Self::nyquist_source`] says which. Set on a velocity
    /// sweep that was dealiased (dealiasing is where the raw field is at hand); `0` means unknown.
    /// A dealiased field can hold values past it, so the sweep's own value range cannot say.
    /// Detectors use it to tell a real shear from a fold that dealiasing left behind.
    pub nyquist_ms: f32,
    /// Where [`Self::nyquist_ms`] came from.
    pub nyquist_source: crate::dealias::NyquistSource,
    /// Per azimuth row, the Nyquist velocity (m/s) and unambiguous range (km) decoded from the
    /// Message 31 radial block of the radial that wrote that row — the same writer as
    /// `source_radials`. NaN where that radial carried none (a legacy Message 1, a synthesized
    /// tilt, an unset field). Empty when no row has one. Decoded metadata, never an estimate:
    /// see [`Self::estimated_nyquist_mps`] for that, which stays separate.
    pub row_nyquist_mps: Vec<f32>,
    pub row_unambiguous_km: Vec<f32>,
}

impl Default for BinnedSweep {
    fn default() -> Self {
        Self {
            moment: Moment::Reflectivity,
            az_bins: 0,
            gate_count: 0,
            data: Vec::new(),
            first_gate_km: 0.0,
            gate_interval_km: 0.0,
            radar_lat: 0.0,
            radar_lon: 0.0,
            elevation_deg: 0.0,
            value_min: 0.0,
            value_max: 0.0,
            bin_time_ms: Vec::new(),
            source_radials: None,
            stale_arc_deg: None,
            nyquist_ms: 0.0,
            nyquist_source: crate::dealias::NyquistSource::Unknown,
            row_nyquist_mps: Vec::new(),
            row_unambiguous_km: Vec::new(),
        }
    }
}

/// Two radials belong to different rotations once their acquisition times are at least this
/// far apart. A super-res 0.5-degree cut takes a few seconds per chunk, so neighbouring bins
/// within one pass are milliseconds apart; the floor keeps a slow clear-air rotation, where
/// the largest within-pass gap can still be seconds, from being split into two generations.
const PASS_GAP_FLOOR_MS: i64 = 30_000;

/// Last acquisition timestamp belonging to the older pass, if two passes are distinguishable.
/// Shared by the dimmed composite and strict-current display so both classify the same bins.
fn previous_pass_cutoff(bin_time_ms: &[i64], az_bins: usize) -> Option<i64> {
    if az_bins == 0 || bin_time_ms.len() != az_bins {
        return None;
    }
    let mut times: Vec<i64> = bin_time_ms.iter().copied().filter(|&t| t > 0).collect();
    if times.len() < 2 {
        return None;
    }
    times.sort_unstable();
    times.dedup();
    let (gap, old_side) = times
        .windows(2)
        .map(|w| (w[1] - w[0], w[0]))
        .max_by_key(|&(gap, _)| gap)?;
    (gap >= PASS_GAP_FLOOR_MS).then_some(old_side)
}

/// Clear every older-pass azimuth row in a temporary GPU upload. The cached binned sweep and
/// its per-bin timestamps remain intact for inspection and for switching back to the composite.
/// Returns the number of rows hidden; malformed or unavailable timing leaves data untouched.
pub fn mask_previous_pass_rows(s: &BinnedSweep, upload_data: &mut [u8]) -> usize {
    if s.gate_count == 0 || upload_data.len() != s.az_bins.saturating_mul(s.gate_count) {
        return 0;
    }
    let Some(cutoff) = previous_pass_cutoff(&s.bin_time_ms, s.az_bins) else {
        return 0;
    };
    let mut hidden = 0;
    for (az, row) in upload_data.chunks_exact_mut(s.gate_count).enumerate() {
        let time = s.bin_time_ms[az];
        if time <= cutoff {
            row.fill(0);
            hidden += 1;
        }
    }
    hidden
}

/// The wedge still showing the previous rotation, derived from per-bin acquisition times.
///
/// The split point is found from the data rather than fixed: sort the distinct bin times and
/// take the largest gap between consecutive ones. If that gap clears [`PASS_GAP_FLOOR_MS`] the
/// bins on its old side are the previous pass. This self-calibrates across VCPs, which differ
/// by a factor of four in rotation period, without being told which one is running.
///
/// Only the longest contiguous run is returned, so an empty bin inside the retained wedge splits
/// it and the shorter piece goes unmarked. That errs toward marking too little rather than
/// dimming data that is in fact current, which is the right way round for a display: an
/// unmarked-but-old sliver is a missed warning, an over-dimmed current sector is a wrong one.
pub fn previous_pass_arc(bin_time_ms: &[i64], az_bins: usize) -> Option<(f32, f32)> {
    let old_side = previous_pass_cutoff(bin_time_ms, az_bins)?;

    let stale = |i: usize| {
        let t = bin_time_ms[i % az_bins];
        t > 0 && t <= old_side
    };
    // Longest circular run of stale bins. Walking 2N indices lets a run that crosses north be
    // found without a special case; a run can never exceed N because at least one bin is new.
    let (mut best_len, mut best_start) = (0usize, 0usize);
    let (mut run_len, mut run_start) = (0usize, 0usize);
    for i in 0..az_bins * 2 {
        if stale(i) {
            if run_len == 0 {
                run_start = i;
            }
            run_len += 1;
            if run_len > best_len && run_len <= az_bins {
                best_len = run_len;
                best_start = run_start;
            }
        } else {
            run_len = 0;
        }
    }
    if best_len == 0 {
        return None;
    }
    let bin_deg = 360.0 / az_bins as f32;
    let start = (best_start % az_bins) as f32 * bin_deg;
    let end = ((best_start + best_len) % az_bins) as f32 * bin_deg;
    Some((start, end))
}

/// One measured radial of an [`ObservedSweep`], with the geometry the radar itself reported.
/// Nothing here comes from a regular display grid: two radials of one sweep can differ in
/// elevation, and a radial can be shorter than its neighbours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObservedRadial {
    /// Original source acquisition clock; missing/invalid clocks remain unknown.
    pub collected_ms: Option<i64>,
    pub azimuth_deg: f32,
    /// Azimuth width this radial is drawn over (the sweep's reported radial spacing).
    pub spacing_deg: f32,
    pub elevation_deg: f32,
    /// Slant range at the near edge of gate 0.
    pub first_gate_km: f32,
    /// Slant range covered by one *row cell* of [`ObservedSweep::values`] (the native gate
    /// interval unless the sweep was max-pooled, see [`ObservedSweep::pool`]).
    pub gate_interval_km: f32,
    /// Row cells this radial actually has; the rest of its row is empty padding.
    pub gate_count: u32,
}

/// One sweep's measured values, one row per radial, at native gate resolution.
#[derive(Debug, Clone)]
pub struct ObservedSweep {
    /// Original sweep index and elevation number within this decoded scan.
    pub source_cut: usize,
    pub elevation_number: u8,
    pub radials: Vec<ObservedRadial>,
    /// Row length of `values` (the widest radial).
    pub width: usize,
    /// Native gates folded into each row cell. `1` (the normal case) means every gate is its own
    /// cell; larger only when the sweep is wider than the GPU's texture limit, in which case the
    /// cell holds the *strongest* of the gates it stands for.
    pub pool: usize,
    /// `radials.len() * width` palette indices, same encoding as [`BinnedSweep::data`]
    /// (`0` no data or below threshold, `1` range-folded, `2..=255` a real value).
    pub values: Vec<u8>,
}

/// Every radial of `moment` in a volume, as measured. The 3D renderer draws each radial's gates
/// on that tilt's own beam surface and samples `values` nearest-gate, so a screen pixel shows
/// exactly one recorded gate.
#[derive(Debug, Clone)]
pub struct ObservedVolume {
    pub coverage: temporal::ObservedCoverage,
    pub sweeps: Vec<ObservedSweep>,
    pub radar_lat: f32,
    pub radar_lon: f32,
    pub sweep_count: usize,
    pub radial_count: usize,
    /// One summary per real tilt, ascending by elevation — enough to list each layer in a UI and
    /// answer "what is this" without re-walking the raw gate buffer.
    pub layers: Vec<ObservedLayer>,
}

/// Summary of one real elevation tilt within an [`ObservedVolume`].
#[derive(Debug, Clone, Copy)]
pub struct ObservedLayer {
    pub elevation_deg: f32,
    pub radial_count: usize,
    /// Gates per radial (native resolution).
    pub gate_count: usize,
    /// How many of this tilt's `radial_count * gate_count` gates actually carried a value (not
    /// below threshold or range-folded) — a coverage figure for the stats readout.
    pub coverage_gates: usize,
    /// Strongest physical value seen on this tilt, in the moment's units. `None` when every gate
    /// was below threshold (nothing at all showed up on this tilt).
    pub max_value: Option<f32>,
    /// Wall-clock span this tilt's radials were actually collected over — the radar scans one
    /// elevation at a time, so a volume's tilts do not share one instant, only one label. `None`
    /// when the source carries no per-radial timestamps.
    pub scan_start: Option<chrono::DateTime<chrono::Utc>>,
    pub scan_end: Option<chrono::DateTime<chrono::Utc>>,
}

/// A tilt's summary from its binned sweep — the same figures [`observed_volume`] reports per
/// layer, without extracting the native radials: bins as radials, gates, how many carried a
/// value, the strongest value, and the span of the bins' acquisition times when known.
pub fn layer_summary(s: &BinnedSweep) -> ObservedLayer {
    let span = (s.value_max - s.value_min).max(f32::EPSILON);
    let (mut coverage, mut max_idx) = (0usize, 0u8);
    for &b in &s.data {
        if b >= 2 {
            coverage += 1;
            max_idx = max_idx.max(b);
        }
    }
    let times = s.bin_time_ms.iter().copied().filter(|&t| t > 0);
    let (lo, hi) = times.fold((i64::MAX, i64::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
    let at = |ms: i64| chrono::DateTime::from_timestamp_millis(ms);
    ObservedLayer {
        elevation_deg: s.elevation_deg,
        radial_count: s.az_bins,
        gate_count: s.gate_count,
        coverage_gates: coverage,
        max_value: (max_idx >= 2).then(|| s.value_min + (max_idx as f32 - 2.0) / 253.0 * span),
        scan_start: (lo != i64::MAX).then(|| at(lo)).flatten(),
        scan_end: (hi != i64::MIN).then(|| at(hi)).flatten(),
    }
}

/// Extract `moment` from every sweep that carries it, keeping each radial's real azimuth, spacing,
/// elevation, first-gate range and gate spacing. No gate is dropped, decimated, interpolated or
/// copied to a synthetic elevation. The one exception is a sweep wider than `max_gates` (the
/// GPU's texture width), which is max-pooled by the smallest whole factor that fits and reports
/// it in [`ObservedSweep::pool`].
pub fn observed_volume(
    scan: &Scan,
    moment: Moment,
    max_gates: usize,
) -> anyhow::Result<ObservedVolume> {
    observed_volume_with_policy(
        scan,
        moment,
        max_gates,
        temporal::TemporalPolicy::Continuous,
    )
}

/// Native observed extraction under the same live policy as 2D. Strict selection keeps the
/// newest timed moment cut at an elevation, then excludes older rows at an inferred source-time
/// boundary. Untimed cuts are not guessed to be old when no timed choice exists. No radial
/// geometry or gate spacing is reconstructed from bins.
pub fn observed_volume_with_policy(
    scan: &Scan,
    moment: Moment,
    max_gates: usize,
    policy: temporal::TemporalPolicy,
) -> anyhow::Result<ObservedVolume> {
    observed_volume_with_passes(scan, moment, max_gates, policy, None)
}

pub fn observed_volume_with_passes(
    scan: &Scan,
    moment: Moment,
    max_gates: usize,
    policy: temporal::TemporalPolicy,
    passes: Option<&crate::live_pass::PassAttributionIndex>,
) -> anyhow::Result<ObservedVolume> {
    if moment == Moment::SpecificDifferentialPhase {
        anyhow::bail!("KDP is derived during binning and has no exact observed gates");
    }
    let site = scan
        .site()
        .ok_or_else(|| anyhow::anyhow!("scan has no site metadata"))?;
    let (value_min, value_max) = moment.value_range();
    let span = (value_max - value_min).max(f32::EPSILON);
    let normalize = |v: f32| 2 + (((v - value_min) / span).clamp(0.0, 1.0) * 253.0) as u8;

    let mut sweeps = Vec::new();
    let mut layers: Vec<ObservedLayer> = Vec::new();
    let mut radial_count = 0usize;
    let mut coverage = temporal::ObservedCoverage {
        policy,
        cuts: Vec::new(),
    };
    let source_clock = |radial: &nexrad_model::data::Radial| {
        let time = radial.collection_timestamp();
        (time > 0 && chrono::DateTime::from_timestamp_millis(time).is_some()).then_some(time)
    };
    // Anchor cut selection to the same deduplicated tilt list as 2D. Querying each raw
    // angle independently can discard a cut selected at a neighbouring displayed tilt.
    let selected_cuts: Vec<_> = elevation_angles(scan)
        .into_iter()
        .filter_map(|angle| {
            let cut = newest_moment_sweep(scan, angle, moment)?;
            let clock = cut
                .radials()
                .iter()
                .filter(|radial| moment.select(radial).is_some())
                .filter_map(source_clock)
                .max();
            Some((angle, cut, clock))
        })
        .collect();
    for (source_cut, sweep) in scan.sweeps().iter().enumerate() {
        let carrying: Vec<_> = sweep
            .radials()
            .iter()
            .filter_map(|r| moment.select(r).map(|d| (r, d)))
            .collect();
        if carrying.is_empty() {
            continue;
        }
        let width = carrying
            .iter()
            .map(|(_, d)| d.gate_count() as usize)
            .max()
            .unwrap_or(0);
        if width == 0 {
            continue;
        }
        let elevation_deg = carrying[0].0.elevation_angle_degrees();
        let source_elevation = sweep.elevation_angle_degrees().unwrap_or(elevation_deg);
        let latest_clock = selected_cuts
            .iter()
            .filter(|(angle, _, _)| (*angle - source_elevation).abs() < 0.15)
            .filter_map(|(_, _, clock)| *clock)
            .max();
        let selected = selected_cuts
            .iter()
            .any(|(_, cut, _)| std::ptr::eq(*cut, sweep));
        let unselected_cut = latest_clock.is_some() && !selected;
        let times: Vec<_> = carrying
            .iter()
            .map(|(radial, _)| source_clock(radial).unwrap_or(0))
            .collect();
        let cutoff = previous_pass_cutoff(&times, times.len());
        let strict = policy == temporal::TemporalPolicy::StrictCurrent;
        let mut cut_coverage = temporal::ObservedCutCoverage {
            source_cut,
            elevation_number: sweep.elevation_number(),
            elevation_deg,
            recorded_radials: carrying.len(),
            excluded_radials: 0,
            older_pass_radials: 0,
            unselected_cut,
            unknown_time_radials: 0,
            used_start_ms: None,
            used_end_ms: None,
            native_passes: passes.map(|_| temporal::PassContributors::default()),
        };
        // Retain the original row geometry and clock even when its gate values are excluded.
        // This leaves every missing/excluded gate transparent without synthesizing a radial.
        let excluded: Vec<_> = times
            .iter()
            .map(|&time| {
                cut_coverage.unknown_time_radials += usize::from(time == 0);
                let older = time > 0
                    && (cutoff.is_some_and(|old| time <= old)
                        || (unselected_cut && latest_clock.is_some_and(|latest| time < latest)));
                cut_coverage.older_pass_radials += usize::from(older);
                let excluded = strict && (unselected_cut || cutoff.is_some_and(|old| time <= old));
                cut_coverage.excluded_radials += usize::from(excluded);
                if !excluded && time > 0 {
                    cut_coverage.used_start_ms = Some(
                        cut_coverage
                            .used_start_ms
                            .map_or(time, |start| start.min(time)),
                    );
                    cut_coverage.used_end_ms =
                        Some(cut_coverage.used_end_ms.map_or(time, |end| end.max(time)));
                }
                excluded
            })
            .collect();
        let pool = width.div_ceil(max_gates.max(1)).max(1);
        let cells = width.div_ceil(pool);
        let mut values = vec![0u8; carrying.len() * cells];
        let mut radials = Vec::with_capacity(carrying.len());
        let mut coverage_gates = 0usize;
        let mut max_value: Option<f32> = None;
        for (row, (radial, data)) in carrying.iter().enumerate() {
            let out = &mut values[row * cells..(row + 1) * cells];
            if !excluded[row] {
                if let (Some(summary), Some(index)) = (&mut cut_coverage.native_passes, passes) {
                    summary.observe(
                        index,
                        crate::live_pass::NativeRadialKey::from_radial(
                            u16::from(sweep.elevation_number()),
                            radial,
                        ),
                    );
                }
                for (gate, value) in data.iter().enumerate() {
                    let idx = match value {
                        MomentValue::BelowThreshold => 0,
                        MomentValue::RangeFolded => 1,
                        MomentValue::Value(v) => {
                            coverage_gates += 1;
                            max_value = Some(max_value.map_or(v, |m: f32| m.max(v)));
                            normalize(v)
                        }
                    };
                    let cell = &mut out[gate / pool];
                    // `pool == 1` is a plain store. Pooled cells keep the strongest real value, and a
                    // fold only fills a cell that has nothing else.
                    if pool == 1
                        || (idx >= 2 && (*cell < 2 || idx > *cell))
                        || (*cell == 0 && idx == 1)
                    {
                        *cell = idx;
                    }
                }
            }
            radials.push(ObservedRadial {
                collected_ms: source_clock(radial),
                azimuth_deg: radial.azimuth_angle_degrees().rem_euclid(360.0),
                spacing_deg: radial.azimuth_spacing_degrees().max(0.01),
                elevation_deg: radial.elevation_angle_degrees(),
                first_gate_km: data.first_gate_range_km() as f32,
                gate_interval_km: data.gate_interval_km() as f32 * pool as f32,
                gate_count: (data.gate_count() as usize).div_ceil(pool) as u32,
            });
        }
        let scan_start = cut_coverage
            .used_start_ms
            .and_then(chrono::DateTime::from_timestamp_millis);
        let scan_end = cut_coverage
            .used_end_ms
            .and_then(chrono::DateTime::from_timestamp_millis);
        layers.push(ObservedLayer {
            elevation_deg: radials[0].elevation_deg,
            radial_count: radials.len(),
            gate_count: width,
            coverage_gates,
            max_value,
            scan_start,
            scan_end,
        });
        radial_count += radials.len();
        sweeps.push(ObservedSweep {
            source_cut,
            elevation_number: sweep.elevation_number(),
            radials,
            width: cells,
            pool,
            values,
        });
        coverage.cuts.push(cut_coverage);
    }
    layers.sort_by(|a, b| a.elevation_deg.total_cmp(&b.elevation_deg));
    Ok(ObservedVolume {
        coverage,
        sweep_count: sweeps.len(),
        sweeps,
        radar_lat: site.latitude(),
        radar_lon: site.longitude(),
        radial_count,
        layers,
    })
}

/// The first UTC day with volumes in the AWS NEXRAD archive.
///
/// Nothing before this exists to be asked for, so it is where a date picker has to stop. The
/// early years are legacy pre-dual-pol Type-1 messages, which decode but carry reflectivity
/// and velocity only.
pub const ARCHIVE_START: chrono::NaiveDate = match chrono::NaiveDate::from_ymd_opt(1991, 6, 5) {
    Some(d) => d,
    None => panic!("1991-06-05 is a real date"),
};

/// What a [`BinnedSweep`] holds at one gate, and where that gate is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateSample {
    /// Physical value in the moment's units; `None` when the gate is below threshold or the
    /// value is range-folded (see [`GateSample::folded`]).
    pub value: Option<f32>,
    /// The gate is range-folded — the radar saw a target it cannot place in range, which is a
    /// different statement from "nothing there".
    pub folded: bool,
    /// Azimuth from the radar, degrees clockwise from north.
    pub azimuth_deg: f32,
    /// Slant range from the radar along the beam, km.
    pub range_km: f32,
    /// Gate index along the radial — what a range-resolution argument is actually about.
    pub gate: usize,
    /// When the radial carrying this gate was collected, ms since the Unix epoch, or `None`
    /// when the sweep carries no timing. On a live partially-swept volume this is the gate's
    /// *own* age, which can be a full rotation older than the volume's nominal time.
    pub collected_ms: Option<i64>,
    pub source_radial: Option<crate::live_pass::NativeRadialKey>,
}

impl BinnedSweep {
    /// The gate under a ground position, or `None` when it falls outside this sweep.
    ///
    /// This is the inverse of the binning: ground distance and bearing from the radar, the
    /// slant range that ground distance implies at this tilt, and then the same azimuth-bin and
    /// gate-index arithmetic [`bin_sweep_opts`] used on the way in. Deliberately no
    /// interpolation — the question a readout answers is "what did the radar record *here*",
    /// and a blend of neighbouring gates is a number the radar never produced.
    pub fn sample_at(&self, lon: f64, lat: f64) -> Option<GateSample> {
        let (gate, bin, az, slant) = self.locate(lon, lat)?;
        let code = *self.data.get(bin * self.gate_count + gate)?;
        // 0 and 1 are the two sentinel codes the binner writes; 2..=255 is the value band.
        let value = (code >= 2).then(|| {
            let t = (code - 2) as f32 / 253.0;
            self.value_min + t * (self.value_max - self.value_min)
        });
        Some(GateSample {
            value,
            folded: code == 1,
            azimuth_deg: az as f32,
            range_km: slant as f32,
            gate,
            collected_ms: self.bin_time_ms.get(bin).copied().filter(|&t| t > 0),
            source_radial: self
                .source_radials
                .as_ref()
                .filter(|rows| rows.len() == self.az_bins)
                .and_then(|rows| rows.get(bin))
                .copied()
                .flatten(),
        })
    }

    /// The per-row metadata `rows` (laid out like `row_nyquist_mps`) for the row `(lon, lat)` falls
    /// in; `None` outside the sweep, with no rows, or where the row's value is unknown.
    pub fn row_value(&self, rows: &[f32], lon: f64, lat: f64) -> Option<f32> {
        if rows.len() != self.az_bins {
            return None;
        }
        let (_, bin, ..) = self.locate(lon, lat)?;
        rows.get(bin).copied().filter(|v| v.is_finite())
    }

    /// Index into `data` of the gate [`Self::sample_at`] reads at `(lon, lat)`, for a companion
    /// grid laid out like it (a trail's contributor times).
    pub fn index_at(&self, lon: f64, lat: f64) -> Option<usize> {
        let (gate, bin, ..) = self.locate(lon, lat)?;
        let i = bin * self.gate_count + gate;
        (i < self.data.len()).then_some(i)
    }

    /// `(gate, azimuth bin, azimuth deg, slant km)` of the gate over `(lon, lat)`.
    fn locate(&self, lon: f64, lat: f64) -> Option<(usize, usize, f64, f64)> {
        if self.az_bins == 0 {
            return None;
        }
        let (ground_km, bearing) =
            crate::xsection::dist_bearing(self.radar_lon as f64, self.radar_lat as f64, lon, lat);
        let slant = crate::xsection::slant_from_ground_km(ground_km, self.elevation_deg as f64);
        let gate =
            ((slant - self.first_gate_km as f64) / self.gate_interval_km.max(1e-6) as f64).floor();
        if gate < 0.0 || gate >= self.gate_count as f64 {
            return None;
        }
        let az = bearing.rem_euclid(360.0);
        let bin = ((az / 360.0 * self.az_bins as f64) as usize) % self.az_bins;
        Some((gate as usize, bin, az, slant))
    }

    /// Height of the beam centre above the radar at `range_km`, in feet — the number that says
    /// whether a reading is near the ground or three miles up.
    pub fn beam_height_ft(&self, range_km: f32) -> f64 {
        crate::xsection::beam_height_km(range_km as f64, self.elevation_deg as f64) * 3280.84
    }

    /// Top/bottom edges of the beam at `range_km`, in feet — the half-power-beamwidth
    /// approximation from [`crate::beam_geometry::beam_extent`] (`.0` top, `.1` bottom). Answers
    /// "how thick is the sample volume here", which the centre height alone cannot: a gate can
    /// read a real but partial-beam-filling echo whose top or bottom edge only partly overlaps
    /// the storm.
    pub fn beam_top_bottom_ft(&self, range_km: f32) -> (f64, f64) {
        const M_TO_FT: f64 = 3.28084;
        let e = crate::beam_geometry::beam_extent(
            range_km as f64 * 1_000.0,
            self.elevation_deg as f64,
            0.0,
        );
        (
            e.top.height_above_radar_m * M_TO_FT,
            e.bottom.height_above_radar_m * M_TO_FT,
        )
    }

    /// Approximate horizontal beam width at `range_km` — see
    /// [`crate::beam_geometry::horizontal_beam_width_km`] for the WSR-88D-shaped assumption this
    /// makes.
    pub fn beam_width_km(&self, range_km: f32) -> f64 {
        crate::beam_geometry::horizontal_beam_width_km(range_km as f64)
    }

    /// Estimated Nyquist velocity (m/s), for a velocity sweep only — `None` for every other
    /// moment, where the question does not apply.
    ///
    /// The vendored decoder does not surface the true unambiguous-velocity field from the raw
    /// message header, so this is the same practical proxy dealiasing itself relies on
    /// ([`crate::dealias::estimate_nyquist`]): the largest observed |v|, reconstructed from this
    /// sweep's own quantized band rather than re-reading the volume. Call it on the *raw* (not
    /// dealiased) sweep — dealiasing can push values past the true Nyquist, which would make the
    /// estimate too high.
    pub fn estimated_nyquist_mps(&self) -> Option<f32> {
        if self.moment != Moment::Velocity {
            return None;
        }
        let values: Vec<Option<f32>> = self
            .data
            .iter()
            .map(|&code| {
                (code >= 2).then(|| {
                    let t = (code - 2) as f32 / 253.0;
                    self.value_min + t * (self.value_max - self.value_min)
                })
            })
            .collect();
        Some(crate::dealias::estimate_nyquist(&values))
    }

    /// Everything a gate inspector (Phase B4) shows for the point under `(lon, lat)` on this
    /// sweep, or `None` when the point falls outside it.
    ///
    /// Call this on the *raw* (non-dealiased) sweep — its Nyquist estimate needs the raw field,
    /// and its gate value is what the radar actually measured before any unfolding. `dealiased`
    /// is the same moment's dealiased sweep, when the caller has one (velocity only); its own
    /// sample fills in [`GateInspection::dealiased_value`].
    pub fn inspect(
        &self,
        lon: f64,
        lat: f64,
        dealiased: Option<&BinnedSweep>,
    ) -> Option<GateInspection> {
        let sample = self.sample_at(lon, lat)?;
        let ground_range_km = crate::xsection::ground_from_slant_km(
            sample.range_km as f64,
            self.elevation_deg as f64,
        ) as f32;
        Some(GateInspection {
            dealiased_value: dealiased
                .and_then(|d| d.sample_at(lon, lat))
                .and_then(|s| s.value),
            ground_range_km,
            beam_height_ft: self.beam_height_ft(sample.range_km),
            beam_top_bottom_ft: self.beam_top_bottom_ft(sample.range_km),
            beam_width_km: self.beam_width_km(sample.range_km),
            gate_interval_km: self.gate_interval_km,
            elevation_deg: self.elevation_deg,
            nyquist_mps: self.estimated_nyquist_mps(),
            nyquist_decoded_mps: self.row_value(&self.row_nyquist_mps, lon, lat),
            unambiguous_range_km: self.row_value(&self.row_unambiguous_km, lon, lat),
            sample,
            encoding: None,
        })
    }
}

/// The wall-clock span this tilt's radials for `moment` were actually collected over. A repeated
/// low cut (SAILS/MRLE) has more than one sweep at the same elevation angle within one volume;
/// this spans all of them, mirroring [`ObservedLayer::scan_start`]/[`ObservedLayer::scan_end`]'s
/// own aggregate rather than picking one sweep arbitrarily. `None` when no sweep at this
/// elevation carries the moment, or the source has no per-radial timestamps.
pub fn sweep_time_range(
    scan: &Scan,
    elevation_deg: f32,
    moment: Moment,
) -> Option<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> {
    scan.sweeps_at_elevation(elevation_deg)
        .flat_map(|s| s.radials())
        .filter(|r| moment.select(r).is_some() && r.collection_timestamp() > 0)
        .filter_map(|r| chrono::DateTime::from_timestamp_millis(r.collection_timestamp()))
        .map(|t| (t, t))
        .reduce(|(a_start, a_end), (b_start, b_end)| (a_start.min(b_start), a_end.max(b_end)))
}

/// Everything the Phase B4 gate inspector shows for one clicked point, on one already-binned
/// sweep.
#[derive(Debug, Clone, Copy)]
pub struct GateInspection {
    pub sample: GateSample,
    /// The same point sampled from the moment's dealiased sweep, when the caller has one —
    /// meaningful for velocity only.
    pub dealiased_value: Option<f32>,
    pub ground_range_km: f32,
    pub beam_height_ft: f64,
    /// (top, bottom) edges of the beam at this range — see [`BinnedSweep::beam_top_bottom_ft`].
    pub beam_top_bottom_ft: (f64, f64),
    /// Approximate horizontal beam width at this range — see [`BinnedSweep::beam_width_km`].
    pub beam_width_km: f64,
    pub gate_interval_km: f32,
    pub elevation_deg: f32,
    /// See [`BinnedSweep::estimated_nyquist_mps`] — an estimate, not a decoded header value.
    pub nyquist_mps: Option<f32>,
    /// The Nyquist velocity (m/s) decoded from the radial that wrote this gate's row; `None`
    /// when the data did not carry one. Never filled from the estimate above.
    pub nyquist_decoded_mps: Option<f32>,
    /// The unambiguous range (km) decoded from the same radial; `None` when not carried.
    pub unambiguous_range_km: Option<f32>,
    /// How the radar encoded this gate in the radial that wrote it (1008.md C3), when the caller
    /// looked it up ([`gate_encoding`]); `None` otherwise, or for a derived moment.
    pub encoding: Option<GateEncoding>,
}

/// What a raw gate code means (Level II Message 31: 0 below threshold, 1 range folded).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GateCode {
    Value(f32),
    BelowThreshold,
    RangeFolded,
}

/// One gate as the radar transmitted it: the raw code in its word size, the scale and offset
/// that decode it (`(code - offset) / scale`), what the code means, and which gate of the source
/// radial it is. Read from the source radial itself, not from the app's 8-bit display binning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateEncoding {
    pub raw: u16,
    pub word_bits: u8,
    pub scale: f32,
    pub offset: f32,
    pub code: GateCode,
    pub source_gate: usize,
}

/// The source encoding of the gate `sample` came from in `binned`, found by its source radial
/// (elevation number, azimuth number and collection time) and the centre range of the binned gate
/// the app shows (not the point's own range, which can fall nearer the next gate's centre).
/// `None` when the sample has no source radial, the radial is not in `scan`, the range falls
/// outside the radial's gates, or `moment` is derived rather than transmitted (KDP).
pub fn gate_encoding(
    scan: &Scan,
    moment: Moment,
    binned: &BinnedSweep,
    sample: &GateSample,
) -> Option<GateEncoding> {
    if moment == Moment::SpecificDifferentialPhase {
        return None;
    }
    let key = sample.source_radial.as_ref()?;
    let radial = scan
        .sweeps()
        .iter()
        .filter(|s| u16::from(s.elevation_number()) == key.elevation_number)
        .flat_map(|s| s.radials())
        .find(|r| {
            r.azimuth_number() == key.azimuth_number && r.collection_timestamp() == key.collected_ms
        })?;
    let data = moment.select(radial)?;
    let interval = data.gate_interval_km();
    if interval <= 0.0 {
        return None;
    }
    let centre =
        f64::from(binned.first_gate_km) + f64::from(binned.gate_interval_km) * sample.gate as f64;
    let idx = ((centre - data.first_gate_range_km()) / interval).round();
    if idx < 0.0 || idx >= f64::from(data.gate_count()) {
        return None;
    }
    let source_gate = idx as usize;
    let raw = data.raw_gate_values().nth(source_gate)?;
    let (scale, offset) = (data.scale(), data.offset());
    let code = match raw {
        0 => GateCode::BelowThreshold,
        1 => GateCode::RangeFolded,
        r if scale == 0.0 => GateCode::Value(f32::from(r)),
        r => GateCode::Value((f32::from(r) - offset) / scale),
    };
    Some(GateEncoding {
        raw,
        word_bits: data.data_word_size(),
        scale,
        offset,
        code,
        source_gate,
    })
}

/// An AWS archive volume identifier (re-exported so callers needn't depend on `nexrad-data`).
pub use nexrad_data::aws::archive::Identifier;

/// The most recent volume identifier for `site`, checking today then yesterday.
///
/// The yesterday fallback covers the window just after 00Z when today's UTC day has
/// no volumes yet (e.g. evening in the US). `site` is the 4-letter ICAO id.
pub async fn latest_identifier(site: &str) -> anyhow::Result<Identifier> {
    Ok(latest_identifiers(site, 1).await?.remove(0))
}

/// The newest `n` volumes for `site`, newest first.
///
/// Callers want more than one because the newest volume on S3 is usually still being uploaded —
/// the radar writes it as it scans. A volume caught early enough can be missing the metadata
/// record that carries its scan strategy, and the only cure is to fall back a volume.
pub async fn latest_identifiers(site: &str, n: usize) -> anyhow::Result<Vec<Identifier>> {
    let today = chrono::Utc::now().date_naive();
    let mut out: Vec<Identifier> = Vec::new();
    for day in [today, today.pred_opt().unwrap_or(today)] {
        let mut ids = list_day(site, day).await?;
        while out.len() < n {
            match ids.pop() {
                Some(id) => out.push(id),
                None => break,
            }
        }
        if out.len() >= n {
            break;
        }
    }
    if out.is_empty() {
        anyhow::bail!("no volumes for {site} today or yesterday");
    }
    Ok(out)
}

/// Volumes ending on a specific UTC `date`, oldest first — enough of them to fill a loop.
///
/// The archive is bucketed by UTC day, so a naive listing of "today" is nearly empty just after
/// 00Z: for the first half hour of every UTC day the newest few volumes are all there is, and a
/// loop that wants the last fifteen minutes cannot be built from them. When the day is young this
/// borrows the tail of the previous day, which is where those minutes actually live.
///
/// Only for the current day, and only when it is short: a deliberate scrub back to a past date
/// should show that date, not a few hours of the one before it.
pub async fn list_volumes(site: &str, date: chrono::NaiveDate) -> anyhow::Result<Vec<Identifier>> {
    /// Roughly two hours at a severe-weather VCP — comfortably more than any loop window, and
    /// still one extra listing at most.
    const MIN_FRAMES: usize = 24;

    let ids = list_day(site, date).await?;
    if ids.len() >= MIN_FRAMES || date != chrono::Utc::now().date_naive() {
        return Ok(ids);
    }
    let Some(prev) = date.pred_opt() else {
        return Ok(ids);
    };
    // A failed listing for yesterday is not a failure: today's frames are still perfectly good.
    let Ok(older) = list_day(site, prev).await else {
        return Ok(ids);
    };
    Ok(with_previous_tail(older, ids, MIN_FRAMES))
}

/// Take just enough of `older` (oldest first) to bring `today` up to `min`, and put it in front.
fn with_previous_tail(
    mut older: Vec<Identifier>,
    today: Vec<Identifier>,
    min: usize,
) -> Vec<Identifier> {
    let keep = min.saturating_sub(today.len());
    older.drain(..older.len().saturating_sub(keep));
    older.extend(today);
    older
}

/// Recent day listings, so a site switch doesn't LIST the same S3 prefix two or three times over
/// (the head poll and the timeline listing both want today's).
///
/// ponytail: a flat map with a short TTL, swept of expired entries on insert — a session touches
/// a handful of site/day pairs at a time. Bound it by count if that ever stops being true.
type DayListCache = std::collections::HashMap<
    (String, chrono::NaiveDate),
    (crate::clock::Instant, Vec<Identifier>),
>;
static DAY_LIST_CACHE: std::sync::OnceLock<std::sync::Mutex<DayListCache>> =
    std::sync::OnceLock::new();

/// Listing TTL. Volumes land every 4-6 minutes; 20 s is short enough that the head poll still
/// sees a new one promptly and long enough to collapse the burst a site switch makes.
const DAY_LIST_TTL: std::time::Duration = std::time::Duration::from_secs(20);

/// Whether an archive object name is a radar volume rather than one of the sidecar objects the
/// bucket carries alongside them.
///
/// `..._V06_MDM` is a Metadata Message file: the volume's metadata records with none of the
/// radials. It sorts in among the volumes and, taken for one, becomes a "newest volume" that is
/// really a few minutes older and has nothing to draw — which is how a site whose feed had
/// stopped ended up showing 09:55 when its last actual volume was 10:12.
fn is_volume(name: &str) -> bool {
    !name.ends_with("_MDM")
}

async fn list_day(site: &str, date: chrono::NaiveDate) -> anyhow::Result<Vec<Identifier>> {
    use nexrad_data::aws::archive;
    let key = (site.to_string(), date);
    let cache = DAY_LIST_CACHE.get_or_init(Default::default);
    if let Ok(map) = cache.lock() {
        if let Some((at, ids)) = map.get(&key) {
            if at.elapsed() < DAY_LIST_TTL {
                crate::stats::bump(crate::stats::Counter::DayListHits);
                return Ok(ids.clone());
            }
        }
    }
    crate::stats::bump(crate::stats::Counter::DayListMisses);
    let mut ids = archive::list_files(site, &date)
        .await
        .map_err(|e| anyhow::anyhow!("list_files({site}, {date}): {e}"))?;
    ids.retain(|id| is_volume(id.name()));
    ids.sort_by_key(|id| id.date_time());
    if let Ok(mut map) = cache.lock() {
        // Scrubbing a week of dates across a few sites left every one of those listings here for
        // the life of the process; an expired entry can never be read, so drop it as we pass.
        map.retain(|_, (at, _)| at.elapsed() < DAY_LIST_TTL);
        map.insert(key, (crate::clock::Instant::now(), ids.clone()));
    }
    Ok(ids)
}

/// Decode raw Archive II bytes to a [`Scan`], decompressing first if they are bzip2-packed.
///
/// The one decode path: the download, the on-disk cache and the fuzz target all come through here,
/// so a volume that decodes in one place decodes the same way in the others.
pub fn decode_volume(data: Vec<u8>) -> anyhow::Result<Scan> {
    decode_file(nexrad_data::volume::File::new(data))
}

/// bzip2 decompression plus the message decode is tens of MB of pure CPU — callers on an async
/// worker must run this on a blocking thread, or it stalls every other fetch sharing that thread.
fn decode_file(file: nexrad_data::volume::File) -> anyhow::Result<Scan> {
    // Anything shorter than the 24-byte Archive II volume header is not a volume. The decoder
    // slices past the header unconditionally and panics on a short buffer (found by
    // fuzz/fuzz_targets/level2_decode.rs), and the live head really does serve half-written
    // objects — so this is a guard on real input, not a fuzz-only nicety.
    const VOLUME_HEADER_LEN: usize = 24;
    if file.data().len() < VOLUME_HEADER_LEN {
        anyhow::bail!("volume is {} bytes, too short to be one", file.data().len());
    }
    let file = if file.compressed() {
        file.decompress()
            .map_err(|e| anyhow::anyhow!("decompress: {e}"))?
    } else {
        file
    };
    let scan = file.scan().map_err(|e| anyhow::anyhow!("scan: {e}"))?;
    // The decoder reads a zero-filled buffer, a JSON error body or a bare header as a volume with
    // no sweeps (tests/failure_injection.rs). That is a failed fetch, not an empty radar: said
    // here, a caller retries it instead of caching it or showing nothing as current.
    if scan.sweeps().is_empty() {
        anyhow::bail!("volume has no sweeps");
    }
    Ok(scan)
}

/// Decode raw Archive II bytes and re-encode the [`Scan`] as postcard, for the Web Worker.
///
/// The worker runs a second instance of this same wasm module, so both sides agree on the format
/// by construction — there is no version to negotiate. Exported to JS by `hookecho::decode_archive2`.
#[cfg(target_arch = "wasm32")]
pub fn decode_and_encode(bytes: Vec<u8>) -> anyhow::Result<Vec<u8>> {
    let scan = decode_volume(bytes)?;
    postcard::to_allocvec(&scan).map_err(|e| anyhow::anyhow!("encode scan: {e}"))
}

/// The other half of [`decode_and_encode`], run on the main thread.
#[cfg(target_arch = "wasm32")]
pub fn scan_from_wire(bytes: &[u8]) -> anyhow::Result<Scan> {
    postcard::from_bytes(bytes).map_err(|e| anyhow::anyhow!("decode scan wire: {e}"))
}

/// Raw Archive II bytes for one volume, straight from the bucket.
pub async fn volume_bytes(id: Identifier) -> anyhow::Result<Vec<u8>> {
    let f = nexrad_data::aws::archive::download_file(id)
        .await
        .map_err(download_error)?;
    crate::stats::net(f.data().len());
    Ok(f.data().to_vec())
}

/// Decode raw Archive II bytes that came from somewhere other than the bucket — a browser's
/// offline pack, say. Same decode path (and the same Web Worker hop) `download_scan` uses.
pub async fn scan_from_volume_bytes(name: &str, bytes: Vec<u8>) -> anyhow::Result<Scan> {
    let file = nexrad_data::volume::File::new(bytes);
    #[cfg(not(target_arch = "wasm32"))]
    let scan = crate::task::blocking(move || decode_file(file)).await??;
    #[cfg(target_arch = "wasm32")]
    let scan = match crate::wasm_worker::decode_volume(file.data().to_vec()).await {
        Ok(wire) => scan_from_wire(&wire)?,
        Err(crate::wasm_worker::Error::Unavailable) => decode_file(file)?,
        Err(e) => anyhow::bail!("{e}"),
    };
    Ok(with_site_of(scan, name))
}

/// Download and decode a specific volume to a [`Scan`].
///
/// With `cache_dir` set the raw Archive II bytes are kept on disk, exactly as the bucket served
/// them: an archived volume never changes, so a scrub back through yesterday's outbreak is a file
/// read instead of a download. Raw bytes rather than a decoded scan because they're smaller, need
/// no serialization of their own, and go back through the same decode path either way. Pass `None`
/// at the live head, where the newest object may still be mid-write.
///
/// The cache is written only after a fresh download decodes successfully. A `cache_dir` caller
/// still asks for a frame the radar could be mid-upload on — the trailing edge of the loop window,
/// a scrub right up to now — and a half-written object downloads as truncated bytes that fail to
/// decode (see the "missing coverage pattern" case callers treat as transient). Caching those
/// bytes before decode used to let one unlucky poll pin a broken file to disk forever: every later
/// read of that name kept coming from the cache, decoding the same incomplete download, even
/// long after the real object had finished uploading.
/// When an archive volume in the disk cache was received (1008.md A4 item 3): kept beside it as
/// `<name>.receipt.json` when it is downloaded and cached, so reopening it later reports when it
/// actually arrived, not when it was read back. A volume cached before receipts existed, or whose
/// receipt the cache sweep removed, has none: its receipt is unknown, never "now".
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ArchiveReceipt {
    pub received_utc: chrono::DateTime<chrono::Utc>,
    pub source: String,
    pub bytes: u64,
}

/// Where a cached volume's receipt is kept.
pub fn receipt_path(cache_dir: &std::path::Path, name: &str) -> PathBuf {
    cache_dir
        .join("volumes")
        .join(format!("{name}.receipt.json"))
}

/// The volumes of `site` on `date` already in the disk cache, oldest first: what a timeline can
/// show without the network. Read from the file names alone (`KTLX20130520_201229_V06`, with or
/// without `.gz`); receipts, partial writes and other radars or days are left out.
pub fn cached_volumes(
    cache_dir: &std::path::Path,
    site: &str,
    date: chrono::NaiveDate,
) -> Vec<Identifier> {
    let prefix = format!("{}{}", site.to_ascii_uppercase(), date.format("%Y%m%d"));
    let Ok(dir) = std::fs::read_dir(cache_dir.join("volumes")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = dir
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(&prefix) && n.contains("_V"))
        .filter(|n| !n.ends_with(".json") && !n.ends_with(".tmp") && !n.ends_with(".part"))
        .collect();
    names.sort();
    names
        .into_iter()
        .map(Identifier::new)
        .filter(|id| id.date_time().is_some_and(|t| t.date_naive() == date))
        .collect()
}

/// The receipt of cached volume `name`, when one was kept.
pub fn archive_receipt(cache_dir: &std::path::Path, name: &str) -> Option<ArchiveReceipt> {
    let text = std::fs::read_to_string(receipt_path(cache_dir, name)).ok()?;
    serde_json::from_str(&text).ok()
}

pub async fn download_scan(id: Identifier, cache_dir: Option<PathBuf>) -> anyhow::Result<Scan> {
    read_volume(id, cache_dir).await?.decode().await
}

/// The archive says it has no volume of this name, which asking again will not change soon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotInArchive;

impl std::fmt::Display for NotInArchive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the archive does not have this scan")
    }
}

impl std::error::Error for NotInArchive {}

fn download_error(e: nexrad_data::result::Error) -> anyhow::Error {
    use nexrad_data::result::{aws::AWSError, Error};
    match e {
        Error::AWS(AWSError::S3ObjectNotFound) => NotInArchive.into(),
        e => anyhow::anyhow!("download_file: {e}"),
    }
}

/// A volume read from the disk cache or downloaded, not all decoded yet: the half of
/// [`download_scan`] that can be given up partway.
pub struct VolumeFile {
    name: String,
    bytes: Vec<u8>,
    /// The part of it unpacked on the way in, and how many of the bytes went into that.
    #[cfg(not(target_arch = "wasm32"))]
    begun: (arriving::Arriving, usize),
    cache_file: Option<PathBuf>,
    receipt_file: Option<PathBuf>,
    /// When a fresh download was received, which still needs writing to disk once it proves
    /// decodable; a cache hit needs no rewrite of the bytes it just read.
    fresh: Option<chrono::DateTime<chrono::Utc>>,
}

/// The first half of [`download_scan`]: the volume's bytes, from the disk cache or the bucket.
pub async fn read_volume(id: Identifier, cache_dir: Option<PathBuf>) -> anyhow::Result<VolumeFile> {
    #[cfg(not(target_arch = "wasm32"))]
    return read_volume_early(id, cache_dir, None, |_| {}).await;
    #[cfg(target_arch = "wasm32")]
    {
        let name = id.name().to_string();
        let _ = cache_dir;
        let f = nexrad_data::aws::archive::download_file(id)
            .await
            .map_err(download_error)?;
        crate::stats::net(f.data().len());
        Ok(VolumeFile {
            name,
            bytes: f.data().to_vec(),
            cache_file: None,
            receipt_file: None,
            fresh: None,
        })
    }
}

/// [`read_volume`], unpacking what is here while the rest is on its way. `early` has the volume as
/// far as it has come as soon as the picture `want`ed is whole in it
/// ([`arriving::Arriving::first_tilt`]); never when the whole volume comes as soon.
#[cfg(not(target_arch = "wasm32"))]
pub async fn read_volume_early(
    id: Identifier,
    cache_dir: Option<PathBuf>,
    want: Option<Wanted>,
    mut early: impl FnMut(Scan),
) -> anyhow::Result<VolumeFile> {
    let name = id.name().to_string();
    let receipt_file = cache_dir.as_deref().map(|d| receipt_path(d, &name));
    let cache_file = cache_dir.map(|d| d.join("volumes").join(&name));
    let held = match cache_file.clone() {
        Some(p) => crate::task::blocking(move || std::fs::read(p).ok()).await?,
        None => None,
    };
    let (bytes, begun, want, fresh) = match held {
        Some(bytes) => (bytes, Default::default(), want, None),
        None => {
            let (bytes, begun, want) = arriving::download(&id, want, &mut early).await?;
            crate::stats::net(bytes.len());
            (bytes, begun, want, Some(chrono::Utc::now()))
        }
    };
    let (bytes, begun) = match want {
        Some(want) => {
            let (bytes, begun, first) = arriving::until_first(bytes, begun, want, &name).await?;
            if let Some(scan) = first {
                early(scan);
            }
            (bytes, begun)
        }
        None => (bytes, begun),
    };
    Ok(VolumeFile {
        name,
        bytes,
        begun,
        cache_file,
        receipt_file,
        fresh,
    })
}

impl VolumeFile {
    /// Bytes in the file as the archive has it.
    pub fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Whether it was downloaded, rather than found in the disk cache.
    pub fn downloaded(&self) -> bool {
        self.fresh.is_some()
    }

    /// The second half of [`download_scan`]: decode, and keep a fresh download that is whole. A
    /// kept one found damaged is let go of, so that asking again reads the archive and not it.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn decode(self) -> anyhow::Result<Scan> {
        let VolumeFile {
            name,
            bytes,
            begun: (begun, fed),
            cache_file,
            receipt_file,
            fresh,
        } = self;
        // bzip2 decompression plus the message decode is tens of MB of pure CPU. On the async worker
        // it blocks every other fetch sharing that thread for as long as it runs; the records then
        // spread across rayon.
        let done = crate::task::blocking(move || begun.finish(bytes, fed)).await?;
        if fresh.is_none() {
            let whole = done.as_ref().ok().map(|(scan, _)| scan_complete(scan));
            let kept = receipt_file.as_ref().is_some_and(|r| r.exists());
            // Every volume with a receipt was read to its end before it was kept.
            if whole.is_none() || kept && whole == Some(false) {
                for f in cache_file.iter().chain(&receipt_file) {
                    let _ = std::fs::remove_file(f);
                }
                anyhow::bail!("the copy kept on this device was damaged and is removed: try again");
            }
        }
        let (scan, bytes) = done?;
        // Only a whole volume is kept: a truncated download is shown for what it has, and fetched
        // again next time rather than cached as if it were the real thing.
        if let (Some(p), Some(received), true) = (cache_file, fresh, scan_complete(&scan)) {
            crate::task::blocking(move || keep_volume(&p, receipt_file, received, &bytes)).await?;
        }
        Ok(with_site_of(scan, &name))
    }

    #[cfg(target_arch = "wasm32")]
    pub async fn decode(self) -> anyhow::Result<Scan> {
        scan_from_volume_bytes(&self.name, self.bytes).await
    }
}

/// Write a volume and its receipt to the disk cache. Under another name first, so that nothing
/// ever reads half of one.
#[cfg(not(target_arch = "wasm32"))]
fn keep_volume(
    path: &std::path::Path,
    receipt_file: Option<PathBuf>,
    received: chrono::DateTime<chrono::Utc>,
    bytes: &[u8],
) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let written = std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, path));
    if let Err(e) = written {
        log::debug!("{} was not kept: {e}", path.display());
        let _ = std::fs::remove_file(&part);
        return;
    }
    let receipt = ArchiveReceipt {
        received_utc: received,
        source: "AWS unidata-nexrad-level2 archive".into(),
        bytes: bytes.len() as u64,
    };
    if let (Some(r), Ok(text)) = (receipt_file, serde_json::to_string(&receipt)) {
        let _ = std::fs::write(r, text);
    }
}

/// Legacy (pre-2008) volumes carry no volume data block, so the decoder can't name the radar.
/// The volume's own filename can: "KTLX19910605_162126".
fn with_site_of(scan: Scan, name: &str) -> Scan {
    match scan.site() {
        Some(_) => scan,
        None => with_registry_site(scan, &name[..4.min(name.len())]),
    }
}

/// Whether the scan reached the radar's own end-of-volume marker (a radial flagged `ScanEnd`).
///
/// Archive II is a run of compressed records, and the decoder stops cleanly at a broken one: a
/// download cut short by a dropped connection decodes without error, as the first part of the
/// volume with its upper tilts missing (the soak runner's injection found this). Whether it ran to
/// the end is the only way to tell that from the whole. Any radial, not the last: the decoder may
/// order a sweep's radials by azimuth.
pub fn scan_complete(scan: &Scan) -> bool {
    use nexrad_model::data::RadialStatus;
    scan.sweeps().iter().rev().any(|s| {
        s.radials()
            .iter()
            .any(|r| r.radial_status() == RadialStatus::ScanEnd)
    })
}

/// Attach registry site metadata to a scan that arrived without any — everything downstream
/// (binning, cross-sections, derived products) needs the radar's position.
fn with_registry_site(scan: Scan, id: &str) -> Scan {
    match crate::sites::site_by_id(id) {
        Some(entry) => Scan::with_site(
            entry.to_site(),
            scan.coverage_pattern().clone(),
            scan.sweeps().to_vec(),
        ),
        None => scan,
    }
}

/// List and download the most recent volume for `site` on `date`, decoding it to a [`Scan`].
///
/// Retained for the headless harness and tests. `date` a UTC calendar day.
pub async fn download_latest_scan(site: &str, date: chrono::NaiveDate) -> anyhow::Result<Scan> {
    let latest = list_volumes(site, date)
        .await?
        .pop()
        .ok_or_else(|| anyhow::anyhow!("no volumes for {site} on {date}"))?;
    download_scan(latest, None).await
}

/// Sorted, deduplicated elevation angles (degrees) of a scan's sweeps.
///
/// Split cuts and SAILS revisits at (nearly) the same angle collapse to one entry, so
/// the index into this list is the tilt the toolbox selects.
pub fn elevation_angles(scan: &Scan) -> Vec<f32> {
    let mut angles: Vec<f32> = scan
        .sweeps()
        .iter()
        .filter_map(|s| s.elevation_angle_degrees())
        .collect();
    angles.sort_by(f32::total_cmp);
    angles.dedup_by(|a, b| (*a - *b).abs() < 0.15);
    angles
}

/// How many times one volume revisits [`TiltCuts::elevation_deg`], and under what scheme —
/// SAILS (Supplemental Adaptive Intra-volume Low-level Scan) and MRLE (Mid-volume Rescan of Low
/// Elevation) both insert extra passes at a low tilt partway through the volume rather than only
/// at its one "normal" place in the sequence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TiltCuts {
    pub elevation_deg: f32,
    /// Total sweeps at this angle in one volume — 1 for an ordinary tilt, more under SAILS/MRLE.
    pub cuts: usize,
    pub sails_cuts: usize,
    pub mrle_cuts: usize,
    /// Whether any pass at this angle is VCP 12/212's dedicated low-PRF "base tilt" cut.
    pub base_tilt: bool,
}

/// [`TiltCuts`] for every tilt in [`elevation_angles`] order.
///
/// Read from the scan's own [`nexrad_model::data::VolumeCoveragePattern`] — the VCP message
/// already carries a flag per elevation cut for exactly this — rather than inferred from how many
/// sweeps have actually streamed in so far: a SAILS insert a still-arriving live volume hasn't
/// reached yet is still a SAILS insert, and this says so before it arrives.
pub fn tilt_cuts(scan: &Scan) -> Vec<TiltCuts> {
    let defined = scan.coverage_pattern().elevation_cuts();
    elevation_angles(scan)
        .into_iter()
        .map(|elevation_deg| {
            let mut t = TiltCuts {
                elevation_deg,
                cuts: 0,
                sails_cuts: 0,
                mrle_cuts: 0,
                base_tilt: false,
            };
            for cut in defined
                .iter()
                .filter(|c| (c.elevation_angle_degrees() as f32 - elevation_deg).abs() < 0.15)
            {
                t.cuts += 1;
                t.sails_cuts += cut.is_sails_cut() as usize;
                t.mrle_cuts += cut.is_mrle_cut() as usize;
                t.base_tilt |= cut.is_base_tilt_cut();
            }
            t
        })
        .collect()
}

/// Which moments this volume actually carries, indexed by [`Moment::index`].
///
/// Not every radar sends everything: a TDWR has only reflectivity and velocity, and volumes from
/// before the 2011-13 dual-polarization upgrade have no ZDR/PHI/CC. The UI reads this so those
/// products are absent rather than selectable-and-blank.
pub fn available_moments(scan: &Scan) -> [bool; Moment::ALL.len()] {
    let mut got = [false; Moment::ALL.len()];
    for sweep in scan.sweeps() {
        for radial in sweep.radials() {
            for m in Moment::ALL {
                got[m.index()] |= m.select(radial).is_some();
            }
        }
        if got.iter().all(|g| *g) {
            break;
        }
    }
    got
}

/// The picture someone is waiting for: this field, at this place in the volume's list of angles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub moment: Moment,
    pub tilt: usize,
}

/// Bin the sweep at tilt index `tilt` (into [`elevation_angles`]) for `moment`.
///
/// Split-cut aware: among the sweeps at that elevation it picks the first whose radials
/// actually carry `moment` — the lowest tilt often has a reflectivity-only surveillance
/// cut alongside a Doppler cut, so naively taking the first sweep can miss VEL/SW.
pub fn bin_scan(scan: &Scan, moment: Moment, tilt: usize) -> anyhow::Result<BinnedSweep> {
    bin_scan_opts(scan, moment, tilt, false)
}

/// A copy of `scan` light enough to keep hundreds of in a loop: every sweep keeps its elevation
/// and its place in the volume (one representative radial, no data), so tilt numbering and
/// [`elevation_angles`] are unchanged, and only the sweeps at `elevation_deg` (within 0.15°, the
/// tilt tolerance [`elevation_angles`] merges at) keep their radials with `moment`'s data. What a
/// loop frame displays, at a few percent of the decoded volume.
pub fn trim_scan(scan: &Scan, moment: Moment, elevation_deg: f32) -> Scan {
    use nexrad_model::data::{Radial, Sweep};
    let keep = |r: &Radial, slot: Moment| -> Option<MomentData> {
        (moment.select(r).is_some() && slot.select(r).is_some() && same_slot(moment, slot))
            .then(|| slot.select(r).cloned())
            .flatten()
    };
    let bare = |r: &Radial, with_data: bool| {
        let m = |slot: Moment| if with_data { keep(r, slot) } else { None };
        Radial::new(
            r.collection_timestamp(),
            r.azimuth_number(),
            r.azimuth_angle_degrees(),
            r.azimuth_spacing_degrees(),
            r.radial_status(),
            r.elevation_number(),
            r.elevation_angle_degrees(),
            m(Moment::Reflectivity),
            m(Moment::Velocity),
            m(Moment::SpectrumWidth),
            m(Moment::DifferentialReflectivity),
            m(Moment::DifferentialPhase),
            m(Moment::CorrelationCoefficient),
            None,
        )
        .with_doppler_metadata_of(r)
    };
    let sweeps = scan
        .sweeps()
        .iter()
        .map(|s| {
            let at_tilt = s
                .elevation_angle_degrees()
                .is_some_and(|e| (e - elevation_deg).abs() < 0.15);
            let radials: Vec<Radial> = if at_tilt && sweep_carries_moment(s, moment) {
                s.radials().iter().map(|r| bare(r, true)).collect()
            } else {
                // The median-elevation radial, so the sweep's own angle comes out the same.
                let mut rs: Vec<&Radial> = s.radials().iter().collect();
                rs.sort_by(|a, b| {
                    a.elevation_angle_degrees()
                        .total_cmp(&b.elevation_angle_degrees())
                });
                rs.get(rs.len() / 2)
                    .map(|r| bare(r, false))
                    .into_iter()
                    .collect()
            };
            Sweep::new(s.elevation_number(), radials)
        })
        .collect();
    match scan.site() {
        Some(site) => Scan::with_site(site.clone(), scan.coverage_pattern().clone(), sweeps),
        None => Scan::new(scan.coverage_pattern().clone(), sweeps),
    }
}

/// Whether two moments read the same radial field (KDP is derived from ΦDP).
fn same_slot(a: Moment, b: Moment) -> bool {
    let slot = |m: Moment| match m {
        Moment::SpecificDifferentialPhase => Moment::DifferentialPhase,
        m => m,
    };
    slot(a) == slot(b)
}

/// Make a velocity sweep storm-relative: subtract, from every gate, the part of the storm motion
/// `(u, v)` (m/s, toward east and north) that lies along its beam, `(u·sin az + v·cos az)·cos e`.
/// What the 2D storm-relative view does in its shader, done to the data, for the 3D volume.
/// Range-folded and empty gates are left alone; values are re-encoded on the sweep's own range.
pub fn storm_relative(sweep: &mut BinnedSweep, u: f32, v: f32) {
    let (az_bins, gates) = (sweep.az_bins, sweep.gate_count);
    let span = (sweep.value_max - sweep.value_min).max(f32::EPSILON);
    let cos_e = (sweep.elevation_deg as f64).to_radians().cos() as f32;
    for a in 0..az_bins {
        let az = ((a as f64 + 0.5) / az_bins as f64 * std::f64::consts::TAU) as f32;
        let along = (u * az.sin() + v * az.cos()) * cos_e;
        for idx in &mut sweep.data[a * gates..(a + 1) * gates] {
            if *idx < 2 {
                continue;
            }
            let value = sweep.value_min + (*idx as f32 - 2.0) / 253.0 * span - along;
            *idx = 2 + (((value - sweep.value_min) / span).clamp(0.0, 1.0) * 253.0).round() as u8;
        }
    }
}

/// Correlation coefficient below which a weak echo is taken for non-weather (birds, insects,
/// ground clutter, chaff, smoke): rain and snow hold CC near 0.95-1, the melting layer rarely
/// dips under 0.85, and biological and clutter returns sit around 0.3-0.8.
pub const CLEAN_CC_MIN: f32 = 0.85;
/// Reflectivity (dBZ) at and above which a gate is always kept, whatever its CC: large hail and
/// tornado debris are strong echoes with low CC, and are the last thing to filter out.
pub const CLEAN_KEEP_DBZ: f32 = 35.0;

/// "Reflectivity X": `refl` with its non-weather echo removed using the same tilt's correlation
/// coefficient `cc`. A gate goes where CC is under [`CLEAN_CC_MIN`] and reflectivity under
/// [`CLEAN_KEEP_DBZ`]; then any gate left with fewer than two neighbours (of eight) holding echo
/// goes too, which clears the speckle the first pass leaves. A gate with no CC is kept (a
/// legacy radar, a gate past the dual-pol range): the filter only removes what it can tell is
/// not weather. The two sweeps may have different gate spacing; CC is read at the same range and
/// azimuth.
pub fn clean_reflectivity(refl: &BinnedSweep, cc: &BinnedSweep) -> BinnedSweep {
    let (az_bins, gates) = (refl.az_bins, refl.gate_count);
    let z_span = refl.value_max - refl.value_min;
    let cc_span = cc.value_max - cc.value_min;
    let keep_idx = 2.0 + (CLEAN_KEEP_DBZ - refl.value_min) / z_span.max(f32::EPSILON) * 253.0;
    let mut data = refl.data.clone();
    if cc.az_bins > 0 && cc.gate_count > 0 {
        for a in 0..az_bins {
            let ca = ((2 * a + 1) * cc.az_bins / (2 * az_bins.max(1))) % cc.az_bins;
            for g in 0..gates {
                let i = a * gates + g;
                let z = data[i];
                if z < 2 || z as f32 >= keep_idx {
                    continue;
                }
                let range = refl.first_gate_km + g as f32 * refl.gate_interval_km;
                let cg =
                    ((range - cc.first_gate_km) / cc.gate_interval_km.max(f32::EPSILON)).round();
                if cg < 0.0 || cg as usize >= cc.gate_count {
                    continue;
                }
                let c = cc.data[ca * cc.gate_count + cg as usize];
                if c < 2 {
                    continue;
                }
                let cc_value = cc.value_min + (c as f32 - 2.0) / 253.0 * cc_span;
                if cc_value < CLEAN_CC_MIN {
                    data[i] = 0;
                }
            }
        }
    }
    // Speckle: an echo gate with fewer than two echo neighbours, the azimuth wrapping round.
    let echo = |d: &[u8], a: usize, g: usize| d[(a % az_bins) * gates + g] >= 2;
    let mut out = data.clone();
    if az_bins > 0 {
        for a in 0..az_bins {
            for g in 0..gates {
                if data[a * gates + g] < 2 {
                    continue;
                }
                let mut n = 0;
                for da in [az_bins - 1, 0, 1] {
                    for dg in [-1i64, 0, 1] {
                        let gg = g as i64 + dg;
                        if (da == 0 && dg == 0) || gg < 0 || gg as usize >= gates {
                            continue;
                        }
                        n += usize::from(echo(&data, a + da, gg as usize));
                    }
                }
                if n < 2 {
                    out[a * gates + g] = 0;
                }
            }
        }
    }
    BinnedSweep {
        data: out,
        ..refl.clone()
    }
}

/// The column maximum of a volume: at every azimuth and ground range, the largest value any tilt
/// reports above that point (for reflectivity, the radar's own composite reflectivity, "max
/// reflectivity"). `sweeps` are one moment's tilts, lowest first.
///
/// The result sits on the lowest tilt's polar grid, with gates at *ground* range: each tilt is
/// read at the slant range that reaches the same ground range (`ground / cos(elevation)`), and
/// its value decoded with its own range and re-encoded on the lowest tilt's. Range-folded gates
/// count only where no tilt has a real value. `None` without sweeps.
pub fn column_max(sweeps: &[BinnedSweep]) -> Option<BinnedSweep> {
    let base = sweeps.first()?;
    let (az_bins, gates) = (base.az_bins, base.gate_count);
    let span = (base.value_max - base.value_min).max(f32::EPSILON);
    let mut best = vec![f32::NEG_INFINITY; az_bins * gates];
    let mut folded = vec![false; az_bins * gates];
    for s in sweeps {
        if s.az_bins == 0 || s.gate_count == 0 {
            continue;
        }
        let cos_e = (s.elevation_deg as f64).to_radians().cos().max(0.05);
        let s_span = s.value_max - s.value_min;
        for g in 0..gates {
            let ground = base.first_gate_km as f64 + g as f64 * base.gate_interval_km as f64;
            let slant = ground / cos_e;
            let sg = ((slant - s.first_gate_km as f64)
                / s.gate_interval_km.max(f32::EPSILON) as f64)
                .round();
            if sg < 0.0 || sg as usize >= s.gate_count {
                continue;
            }
            let sg = sg as usize;
            for a in 0..az_bins {
                // Same azimuth, whatever each tilt's own azimuth resolution.
                let sa = (2 * a + 1) * s.az_bins / (2 * az_bins);
                let idx = s.data[(sa % s.az_bins) * s.gate_count + sg];
                let cell = a * gates + g;
                if idx >= 2 {
                    let v = s.value_min + (idx as f32 - 2.0) / 253.0 * s_span;
                    if v > best[cell] {
                        best[cell] = v;
                    }
                } else if idx == 1 {
                    folded[cell] = true;
                }
            }
        }
    }
    let data = best
        .iter()
        .zip(&folded)
        .map(|(&v, &f)| {
            if v.is_finite() {
                2 + (((v - base.value_min) / span).clamp(0.0, 1.0) * 253.0) as u8
            } else {
                u8::from(f)
            }
        })
        .collect();
    Some(BinnedSweep {
        moment: base.moment,
        az_bins,
        gate_count: gates,
        data,
        first_gate_km: base.first_gate_km,
        gate_interval_km: base.gate_interval_km,
        radar_lat: base.radar_lat,
        radar_lon: base.radar_lon,
        elevation_deg: base.elevation_deg,
        value_min: base.value_min,
        value_max: base.value_max,
        ..Default::default()
    })
}

/// Like [`bin_scan`] but `dealias` unfolds aliased Doppler velocity (ignored for other moments).
pub fn bin_scan_opts(
    scan: &Scan,
    moment: Moment,
    tilt: usize,
    dealias: bool,
) -> anyhow::Result<BinnedSweep> {
    bin_scan_opts_inner(scan, moment, tilt, dealias, false, false)
}

/// Display/product binning with exact plain-moment row identity; gates and clocks are unchanged.
pub fn bin_scan_opts_recorded(
    scan: &Scan,
    moment: Moment,
    tilt: usize,
    dealias: bool,
) -> anyhow::Result<BinnedSweep> {
    bin_scan_opts_inner(scan, moment, tilt, dealias, true, false)
}

/// [`bin_scan_opts_recorded`] for several tilts, one result each in the order asked. A tilt is
/// binned from its own radials alone, so on native each takes a thread that is free.
pub fn bin_tilts_recorded(
    scan: &Scan,
    moment: Moment,
    tilts: &[usize],
    dealias: bool,
) -> Vec<anyhow::Result<BinnedSweep>> {
    let bin = |&tilt: &usize| bin_scan_opts_recorded(scan, moment, tilt, dealias);
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        tilts.par_iter().map(bin).collect()
    }
    #[cfg(target_arch = "wasm32")]
    tilts.iter().map(bin).collect()
}

/// Dealiased velocity at `tilt` unfolded at the largest raw |v| even where the radials carry a
/// decoded Nyquist: the behaviour before [`crate::dealias::sweep_nyquist`], kept only so the
/// backtest can compare the two on the same raw field. Not for display.
#[doc(hidden)]
pub fn bin_scan_dealiased_by_estimate(scan: &Scan, tilt: usize) -> anyhow::Result<BinnedSweep> {
    bin_scan_opts_inner(scan, Moment::Velocity, tilt, true, false, true)
}

fn bin_scan_opts_inner(
    scan: &Scan,
    moment: Moment,
    tilt: usize,
    dealias: bool,
    record: bool,
    estimate_only: bool,
) -> anyhow::Result<BinnedSweep> {
    crate::stats::bump(crate::stats::Counter::SweepsBinned);
    let target = *elevation_angles(scan)
        .get(tilt)
        .ok_or_else(|| anyhow::anyhow!("tilt {tilt} out of range"))?;

    let sweep = newest_moment_sweep(scan, target, moment).ok_or_else(|| {
        anyhow::anyhow!(
            "no sweep at tilt {tilt} ({target:.2}deg) carries {}",
            moment.short_name()
        )
    })?;

    let (lat, lon) = scan
        .site()
        .map(|s| (s.latitude(), s.longitude()))
        .ok_or_else(|| anyhow::anyhow!("scan has no site metadata"))?;

    bin_sweep_opts_inner(sweep, moment, lat, lon, dealias, record, estimate_only)
}

/// Select a repeated cut by acquisition time, preserving the first match for sources without
/// timestamps. Both full binning and progressive cache updates must select the same cut.
pub fn newest_moment_sweep(scan: &Scan, elevation_deg: f32, moment: Moment) -> Option<&Sweep> {
    scan.sweeps()
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            s.elevation_angle_degrees()
                .is_some_and(|e| (e - elevation_deg).abs() < 0.15)
                && sweep_carries_moment(s, moment)
        })
        .max_by_key(|(i, s)| {
            (
                s.radials()
                    .iter()
                    .filter(|r| moment.select(r).is_some())
                    .map(|r| r.collection_timestamp())
                    .max()
                    .unwrap_or(0),
                std::cmp::Reverse(*i),
            )
        })
        .map(|(_, s)| s)
}

/// Bin `moment` at `tilt` from the cut [`bin_scan`] reads `cut_of` from, rather than from
/// `moment`'s own newest cut. At split-cut tilts the surveillance cut carries reflectivity and the
/// dual-pol moments and the Doppler cut a rotation later carries reflectivity and velocity, so
/// `bin_scan` pairs CC with reflectivity scanned about 17 seconds after it; this gives the
/// reflectivity scanned with the CC. An error when that cut does not carry `moment`; the caller
/// decides what to read instead.
pub fn bin_scan_from_cut_of(
    scan: &Scan,
    moment: Moment,
    cut_of: Moment,
    tilt: usize,
) -> anyhow::Result<BinnedSweep> {
    let target = *elevation_angles(scan)
        .get(tilt)
        .ok_or_else(|| anyhow::anyhow!("tilt {tilt} out of range"))?;
    let cut = newest_moment_sweep(scan, target, cut_of).ok_or_else(|| {
        anyhow::anyhow!(
            "no sweep at tilt {tilt} ({target:.2}deg) carries {}",
            cut_of.short_name()
        )
    })?;
    let index = scan
        .sweeps()
        .iter()
        .position(|s| std::ptr::eq(s, cut))
        .expect("the cut is one of the scan's sweeps");
    bin_sweep_index(scan, moment, index, false)
}

/// Every sweep at `tilt` that carries `moment`, oldest first, with when it finished (its latest
/// radial's collection time, ms since the epoch; 0 for a source without timestamps). One for an
/// ordinary tilt. Under SAILS or MRLE the lowest tilt is revisited partway through the volume, a
/// median 1.8 minutes apart in the backtest's volumes, and each revisit is a pass of its own;
/// [`bin_scan`] reads the newest, the last here.
pub fn moment_cuts(scan: &Scan, moment: Moment, tilt: usize) -> Vec<(usize, i64)> {
    let Some(&target) = elevation_angles(scan).get(tilt) else {
        return Vec::new();
    };
    let mut cuts: Vec<(usize, i64)> = scan
        .sweeps()
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            s.elevation_angle_degrees()
                .is_some_and(|e| (e - target).abs() < 0.15)
                && sweep_carries_moment(s, moment)
        })
        .map(|(i, s)| {
            let done = s
                .radials()
                .iter()
                .filter(|r| moment.select(r).is_some())
                .map(|r| r.collection_timestamp())
                .max()
                .unwrap_or(0);
            (i, done)
        })
        .collect();
    // Ties the way `newest_moment_sweep` breaks them, so the last pass is the one it reads.
    cuts.sort_by_key(|&(i, done)| (done, std::cmp::Reverse(i)));
    cuts
}

/// Passes of one moment at one tilt that finish closer together than this are one visit to the
/// tilt: a split cut's surveillance and Doppler rotations, 17 to 25 s apart. SAILS revisits come
/// minutes apart (a median 1.8 minutes in the backtest's volumes), MRLE's as little as 59 s
/// (KTLX, 7 May 2024 00:07).
pub const VISIT_GAP_MS: i64 = 45_000;

/// One pass per visit to `tilt` ([`moment_cuts`] grouped by [`VISIT_GAP_MS`]), oldest first,
/// each the newest pass of its visit, as [`bin_scan`] reads the newest of the last. Two or more
/// at the lowest tilt under SAILS or MRLE; one for an ordinary or split-cut tilt, and one for a
/// source without timestamps. These are the frames the timeline steps through (1010.md V6).
pub fn moment_visits(scan: &Scan, moment: Moment, tilt: usize) -> Vec<(usize, i64)> {
    let mut visits: Vec<(usize, i64)> = Vec::new();
    for cut in moment_cuts(scan, moment, tilt) {
        match visits.last_mut() {
            Some(last) if cut.1 - last.1 < VISIT_GAP_MS => *last = cut,
            _ => visits.push(cut),
        }
    }
    visits
}

/// The pass of `moment` at `tilt` that finished nearest `ms` ([`moment_cuts`]): the reflectivity
/// to read beside one velocity pass.
pub fn nearest_cut(scan: &Scan, moment: Moment, tilt: usize, ms: i64) -> Option<usize> {
    moment_cuts(scan, moment, tilt)
        .into_iter()
        .min_by_key(|&(_, done)| (done - ms).abs())
        .map(|(i, _)| i)
}

/// Bin `scan.sweeps()[index]` for `moment`, as [`bin_scan_opts`] bins a tilt's newest pass: one
/// pass of a repeated low cut ([`moment_cuts`]).
pub fn bin_sweep_index(
    scan: &Scan,
    moment: Moment,
    index: usize,
    dealias: bool,
) -> anyhow::Result<BinnedSweep> {
    crate::stats::bump(crate::stats::Counter::SweepsBinned);
    let sweep = scan
        .sweeps()
        .get(index)
        .filter(|s| sweep_carries_moment(s, moment))
        .ok_or_else(|| anyhow::anyhow!("sweep {index} carries no {}", moment.short_name()))?;
    let (lat, lon) = scan
        .site()
        .map(|s| (s.latitude(), s.longitude()))
        .ok_or_else(|| anyhow::anyhow!("scan has no site metadata"))?;
    bin_sweep_opts_inner(sweep, moment, lat, lon, dealias, false, false)
}

/// Bin the lowest-elevation sweep of `scan` for `moment`.
pub fn bin_lowest_sweep(scan: &Scan, moment: Moment) -> anyhow::Result<BinnedSweep> {
    bin_scan(scan, moment, 0)
}

/// Which sweep a dealias continuity reference belongs to. The site is in the key so two panes on
/// two radars never hand each other a reference; the gate count is in it because a reference of a
/// different shape is unusable.
#[derive(PartialEq, Eq, Clone, Copy)]
struct DealiasKey {
    lat_e2: i32,
    lon_e2: i32,
    elevation_number: u8,
    gate_count: usize,
}

/// How far back a reference may be. A volume lands every 4-6 minutes; past about three of them
/// the wind field has moved on and anchoring to it is worse than anchoring to zero.
const DEALIAS_REF_MAX_AGE_MS: i64 = 15 * 60 * 1000;

/// ponytail: exactly one reference is kept, not one per tilt. The dealiased view is a tilt at a
/// time, so the entry that matters is nearly always the one that is here; changing tilt just
/// costs the first frame its reference, which is what the code did everywhere before. It is a
/// ~7 MB field, and one of them is cheap where six would not be. Key it into a small map if
/// flipping tilts on a folded storm turns out to matter.
#[allow(clippy::type_complexity)]
// The field is shared, never edited: an `Arc` so keeping it and handing it back both cost a
// pointer instead of a ~10 MB copy each.
static DEALIAS_REF: std::sync::Mutex<Option<(DealiasKey, i64, DealiasField)>> =
    std::sync::Mutex::new(None);

type DealiasField = std::sync::Arc<Vec<Option<f32>>>;

/// The previous pass over this tilt, if there is one and it is recent enough to mean anything.
/// A reference from *later* than this sweep is a scrub backwards through the timeline: skipped,
/// because "previous" is the only relationship the dealiaser can use.
fn take_dealias_reference(key: &DealiasKey, at: i64) -> Option<DealiasField> {
    let guard = DEALIAS_REF.lock().ok()?;
    let (k, t, field) = guard.as_ref()?;
    (k == key && at > *t && at - *t <= DEALIAS_REF_MAX_AGE_MS).then(|| field.clone())
}

fn put_dealias_reference(key: DealiasKey, at: i64, field: DealiasField) {
    if let Ok(mut guard) = DEALIAS_REF.lock() {
        *guard = Some((key, at, field));
    }
}

/// The azimuth bins (of `az_bins`, each `bin_deg` wide, bin 0 starting at north) a radial centred
/// at `az_deg` and `spacing_deg` wide fills: the bins whose centres lie inside its beam,
/// `(az − spacing/2, az + spacing/2]`, so neighbouring radials tile the circle with no bin written
/// twice and none skipped. At least the bin under the centre, whatever the spacing says. (A
/// one-bin beam centred exactly on a bin edge lands in the bin that starts there.)
///
/// Anchoring on the bin under the centre and reaching back instead skipped or doubled a bin
/// wherever a real 1-degree radial's centre wandered across the half-degree line, as WSR-88D upper
/// tilts' do (279.506°, 280.495°, 281.486°, …): 82–89 of 720 rows stayed empty on every 1-degree
/// tilt of the cached corpus, drawn as transparent stripes, and the empty rows cut the field into
/// wedges no dealiasing region could cross.
pub(crate) fn beam_bins(
    az_deg: f32,
    spacing_deg: f32,
    bin_deg: f32,
    az_bins: usize,
) -> impl Iterator<Item = usize> {
    let az = f64::from(az_deg).rem_euclid(360.0);
    let bin = f64::from(bin_deg);
    let half = f64::from(spacing_deg).max(0.0) / 2.0;
    // Bin k's centre is (k + ½)·bin; the beam holds it when az − half < (k + ½)·bin ≤ az + half.
    let first = ((az - half) / bin - 0.5).floor() as i64 + 1;
    let end = ((az + half) / bin - 0.5).floor() as i64 + 1;
    let (first, end) = if end > first {
        (first, end)
    } else {
        let under = (az / bin).floor() as i64;
        (under, under + 1)
    };
    let n = az_bins as i64;
    (first..end.min(first + n)).map(move |k| k.rem_euclid(n) as usize)
}

/// The bins (of `az_bins`, each `bin_deg` wide) that no beam in `beams` (`(azimuth, spacing)`,
/// degrees) covers by [`beam_bins`] but that lie *between* two radials — one on each side, each
/// within its own spacing of the bin's centre — each with the index of the nearer of the two.
///
/// Radials are not perfectly regular: KLZK's 0.5° cut of 28 April 2014 has two radials 0.766°
/// apart, and the bin between them is in neither nominal beam although the ~0.9° antenna beam
/// saw it. That bin takes the nearer radial. A bin with a radial on one side only — the edge of a
/// sector the radar did not scan, or the end of a partial live pass — stays empty.
pub(crate) fn orphan_bins(
    beams: &[(f32, f32)],
    bin_deg: f32,
    az_bins: usize,
) -> Vec<(usize, usize)> {
    if beams.is_empty() {
        return Vec::new();
    }
    let mut covered = vec![false; az_bins];
    for &(az, spacing) in beams {
        for bin in beam_bins(az, spacing, bin_deg, az_bins) {
            covered[bin] = true;
        }
    }
    let mut out = Vec::new();
    for bin in (0..az_bins).filter(|&b| !covered[b]) {
        let centre = (bin as f64 + 0.5) * f64::from(bin_deg);
        // Nearest radial counter-clockwise and clockwise of the centre, each within its spacing.
        // (distance, beam index)
        let mut before: Option<(f64, usize)> = None;
        let mut after: Option<(f64, usize)> = None;
        for (i, &(az, spacing)) in beams.iter().enumerate() {
            let delta = (f64::from(az) - centre + 180.0).rem_euclid(360.0) - 180.0;
            if delta.abs() >= f64::from(spacing) {
                continue;
            }
            let side = if delta < 0.0 { &mut before } else { &mut after };
            if side.is_none_or(|(d, _)| delta.abs() < d) {
                *side = Some((delta.abs(), i));
            }
        }
        if let (Some(b), Some(a)) = (before, after) {
            out.push((bin, if a.0 < b.0 { a.1 } else { b.1 }));
        }
    }
    out
}

/// Bin one sweep's `moment` into a fixed azimuth grid.
pub fn bin_sweep(
    sweep: &Sweep,
    moment: Moment,
    radar_lat: f32,
    radar_lon: f32,
) -> anyhow::Result<BinnedSweep> {
    bin_sweep_opts(sweep, moment, radar_lat, radar_lon, false)
}

/// Refresh an existing plain-moment polar grid from a stitched live sweep, touching only bins
/// whose newest radial timestamp advanced. Derived KDP and dealiased velocity require whole-field
/// context and deliberately stay on the full re-bin path.
pub fn update_binned_sweep_live(
    binned: &mut BinnedSweep,
    sweep: &Sweep,
) -> anyhow::Result<Vec<std::ops::Range<usize>>> {
    if binned.moment == Moment::SpecificDifferentialPhase {
        anyhow::bail!("KDP requires a full sweep re-bin");
    }
    if binned.az_bins == 0
        || binned.gate_count == 0
        || binned.data.len() != binned.az_bins * binned.gate_count
        || binned.bin_time_ms.len() != binned.az_bins
    {
        anyhow::bail!("existing polar grid has incompatible dimensions");
    }
    let bin_deg = 360.0 / binned.az_bins as f32;
    let span = (binned.value_max - binned.value_min).max(f32::EPSILON);
    let normalize = |v: f32| 2 + (((v - binned.value_min) / span).clamp(0.0, 1.0) * 253.0) as u8;
    let mut changed = vec![false; binned.az_bins];
    let mut carrying = Vec::new();
    for radial in sweep.radials() {
        let Some(moment) = binned.moment.select(radial) else {
            continue;
        };
        if moment.gate_count() as usize != binned.gate_count
            || (moment.first_gate_range_km() as f32 - binned.first_gate_km).abs() > 0.001
            || (moment.gate_interval_km() as f32 - binned.gate_interval_km).abs() > 0.001
        {
            anyhow::bail!("live radial geometry changed");
        }
        carrying.push((radial, moment));
    }
    // The same rows a full re-bin gives each radial: its beam's, then the bins no beam covers.
    let mut writes: Vec<(usize, usize)> = Vec::new();
    for (i, (radial, _)) in carrying.iter().enumerate() {
        for row_index in beam_bins(
            radial.azimuth_angle_degrees(),
            radial.azimuth_spacing_degrees(),
            bin_deg,
            binned.az_bins,
        ) {
            writes.push((row_index, i));
        }
    }
    let beams: Vec<(f32, f32)> = carrying
        .iter()
        .map(|(r, _)| (r.azimuth_angle_degrees(), r.azimuth_spacing_degrees()))
        .collect();
    writes.extend(orphan_bins(&beams, bin_deg, binned.az_bins));
    for (row_index, i) in writes {
        let (radial, moment) = &carrying[i];
        let timestamp = radial.collection_timestamp();
        {
            if timestamp <= binned.bin_time_ms[row_index] {
                continue;
            }
            let row = &mut binned.data
                [row_index * binned.gate_count..(row_index + 1) * binned.gate_count];
            row.fill(0);
            for (gate, value) in moment.iter().enumerate().take(binned.gate_count) {
                row[gate] = match value {
                    MomentValue::BelowThreshold => 0,
                    MomentValue::RangeFolded => 1,
                    MomentValue::Value(v) => normalize(v),
                };
            }
            binned.bin_time_ms[row_index] = timestamp;
            if let Some(rows) = &mut binned.source_radials {
                if rows.len() == binned.az_bins {
                    std::sync::Arc::make_mut(rows)[row_index] =
                        Some(crate::live_pass::NativeRadialKey::from_radial(
                            u16::from(sweep.elevation_number()),
                            radial,
                        ));
                } else {
                    binned.source_radials = None;
                }
            }
            changed[row_index] = true;
        }
    }
    binned.stale_arc_deg = previous_pass_arc(&binned.bin_time_ms, binned.az_bins);
    let mut ranges = Vec::new();
    let mut start = None;
    for (index, &is_changed) in changed.iter().enumerate() {
        match (start, is_changed) {
            (None, true) => start = Some(index),
            (Some(from), false) => {
                ranges.push(from..index);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        ranges.push(from..changed.len());
    }
    Ok(ranges)
}

/// Like [`bin_sweep`] but `dealias` unfolds aliased Doppler velocity (ignored for other moments).
pub fn bin_sweep_opts(
    sweep: &Sweep,
    moment: Moment,
    radar_lat: f32,
    radar_lon: f32,
    dealias: bool,
) -> anyhow::Result<BinnedSweep> {
    bin_sweep_opts_inner(sweep, moment, radar_lat, radar_lon, dealias, false, false)
}

/// Record exact plain-moment writers; derived KDP and dealiased velocity remain unavailable.
pub fn bin_sweep_opts_recorded(
    sweep: &Sweep,
    moment: Moment,
    radar_lat: f32,
    radar_lon: f32,
    dealias: bool,
) -> anyhow::Result<BinnedSweep> {
    bin_sweep_opts_inner(sweep, moment, radar_lat, radar_lon, dealias, true, false)
}

fn bin_sweep_opts_inner(
    sweep: &Sweep,
    moment: Moment,
    radar_lat: f32,
    radar_lon: f32,
    dealias: bool,
    record: bool,
    estimate_only: bool,
) -> anyhow::Result<BinnedSweep> {
    let radials = sweep.radials();
    // Azimuth resolution: 0.5-degree (720 bins) covers both super-res and legacy;
    // legacy 1-degree radials fill the two adjacent bins they span.
    const AZ_BINS: usize = 720;
    const BIN_DEG: f32 = 360.0 / AZ_BINS as f32;

    // Gate geometry from the first radial that carries this moment.
    let sample = radials
        .iter()
        .find_map(|r| moment.select(r))
        .ok_or_else(|| anyhow::anyhow!("no radial carries the requested moment"))?;
    let gate_count = sample.gate_count() as usize;
    let first_gate_km = sample.first_gate_range_km() as f32;
    let gate_interval_km = sample.gate_interval_km() as f32;

    let (value_min, value_max) = moment.value_range();
    let span = (value_max - value_min).max(f32::EPSILON);

    let normalize = |v: f32| -> u8 {
        let t = ((v - value_min) / span).clamp(0.0, 1.0);
        2 + (t * 253.0) as u8
    };

    // Bucket the radials by azimuth bin first so each bin's output row can be filled
    // independently. Radials stay in scan order within a bin, so overlapping radials still
    // overwrite in the same order the single serial pass used — identical output.
    // ponytail: cache-miss fill now N-cores faster, but it still runs on the UI thread; async
    // fill via task::blocking is the upgrade path if hitches persist.
    let mut by_bin: Vec<Vec<&_>> = vec![Vec::new(); AZ_BINS];
    let mut binned_radials = Vec::new();
    for radial in radials {
        let Some(m) = moment.select(radial) else {
            continue;
        };
        // Skip radials with mismatched geometry (rare split-cut edge).
        if m.gate_count() as usize != gate_count {
            continue;
        }
        // A radial covers its azimuth spacing, not a point: at 720 bins a 0.5-degree super-res
        // radial lands in one bin, a 1-degree legacy, ODIM or upper-tilt WSR-88D radial in two.
        for bin in beam_bins(
            radial.azimuth_angle_degrees(),
            radial.azimuth_spacing_degrees(),
            BIN_DEG,
            AZ_BINS,
        ) {
            by_bin[bin].push(radial);
        }
        binned_radials.push(radial);
    }
    let beams: Vec<(f32, f32)> = binned_radials
        .iter()
        .map(|r| (r.azimuth_angle_degrees(), r.azimuth_spacing_degrees()))
        .collect();
    for (bin, i) in orphan_bins(&beams, BIN_DEG, AZ_BINS) {
        by_bin[bin].push(binned_radials[i]);
    }

    // Gather one radial's worth of raw f32 values into `row`. Below-threshold and range-folded
    // gates stay `None` — derived moments must not read them as measurements.
    let gather_row = |bin: usize, row: &mut [Option<f32>], by_bin: &Vec<Vec<&_>>| {
        for radial in &by_bin[bin] {
            let Some(m) = moment.select(radial) else {
                continue;
            };
            for (g, value) in m.iter().enumerate().take(gate_count) {
                if let MomentValue::Value(v) = value {
                    row[g] = Some(v);
                }
            }
        }
    };

    // The decoded Doppler metadata of each row's writer (the bucket's last radial, the same one
    // `fill_row` lets win and `source_radials` records).
    use nexrad_model::data::Radial;
    let row_meta = |f: fn(&Radial) -> Option<f32>| -> Vec<f32> {
        let rows: Vec<f32> = by_bin
            .iter()
            .map(|bucket| bucket.last().and_then(|r| f(r)).unwrap_or(f32::NAN))
            .collect();
        if rows.iter().all(|v| v.is_nan()) {
            Vec::new()
        } else {
            rows
        }
    };
    let row_nyquist_mps = row_meta(Radial::nyquist_velocity_mps);
    let row_unambiguous_km = row_meta(Radial::unambiguous_range_km);

    let mut data = vec![0u8; AZ_BINS * gate_count];
    let mut nyquist_ms = 0.0f32;
    let mut nyquist_source = crate::dealias::NyquistSource::Unknown;
    if moment == Moment::SpecificDifferentialPhase {
        // KDP is the range derivative of ΦDP, so it has to be taken on the physical field:
        // the u8 band quantizes 0..360 deg into 253 steps (~1.4 deg), which is the same order
        // as the per-gate phase change being measured. Differentiating that reads mostly
        // quantization staircase.
        let mut phi = vec![None; AZ_BINS * gate_count];
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            phi.par_chunks_mut(gate_count)
                .enumerate()
                .for_each(|(bin, row)| gather_row(bin, row, &by_bin));
        }
        #[cfg(target_arch = "wasm32")]
        for (bin, row) in phi.chunks_mut(gate_count).enumerate() {
            gather_row(bin, row, &by_bin);
        }
        let kdp = crate::kdp::from_differential_phase(&phi, AZ_BINS, gate_count, gate_interval_km);
        for (i, v) in kdp.iter().enumerate() {
            if let Some(v) = v {
                data[i] = normalize(*v);
            }
        }
    } else if dealias && moment == Moment::Velocity {
        // Gather the raw velocity field (m/s) into the az×gate grid, unfold it region-based,
        // then normalize. Below-threshold/range-folded gates stay None → code 0.
        let mut vel = vec![None; AZ_BINS * gate_count];
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            vel.par_chunks_mut(gate_count)
                .enumerate()
                .for_each(|(bin, row)| gather_row(bin, row, &by_bin));
        }
        #[cfg(target_arch = "wasm32")]
        for (bin, row) in vel.chunks_mut(gate_count).enumerate() {
            gather_row(bin, row, &by_bin);
        }
        // The decoded Nyquist when the radials carry a usable one, the largest |v| otherwise.
        let decoded: &[f32] = if estimate_only { &[] } else { &row_nyquist_mps };
        let (nyq, source) = crate::dealias::sweep_nyquist(decoded, &vel);
        // A sweep sent at different PRFs by sector unfolds each row at its own value.
        let rows = (source == crate::dealias::NyquistSource::EstimatedVaries)
            .then(|| crate::dealias::sector_nyquist(decoded, &vel, gate_count))
            .flatten();
        (nyquist_ms, nyquist_source) = match &rows {
            Some(r) => (
                r.iter().copied().fold(0.0, f32::max),
                crate::dealias::NyquistSource::DecodedPerSector,
            ),
            None => (nyq, source),
        };
        // Continuity: hand the previous pass over this same tilt to the dealiaser, so a storm
        // whose fastest air genuinely sits past the Nyquist velocity stays unfolded from volume
        // to volume instead of snapping to zero whenever the fast region becomes the biggest one.
        let key = DealiasKey {
            lat_e2: (radar_lat * 100.0) as i32,
            lon_e2: (radar_lon * 100.0) as i32,
            elevation_number: sweep.elevation_number(),
            gate_count,
        };
        let at = radials
            .iter()
            .map(|r| r.collection_timestamp())
            .min()
            .unwrap_or(0);
        let reference = take_dealias_reference(&key, at);
        let reference = reference.as_ref().map(|r| r.as_slice());
        let unfolded = match &rows {
            Some(r) => crate::dealias::dealias_rows(&vel, AZ_BINS, gate_count, r, reference),
            None => {
                crate::dealias::dealias_with_reference(&vel, AZ_BINS, gate_count, nyq, reference)
            }
        };
        let unfolded: DealiasField = std::sync::Arc::new(unfolded);
        put_dealias_reference(key, at, unfolded.clone());
        for (i, v) in unfolded.iter().enumerate() {
            if let Some(v) = v {
                data[i] = normalize(*v);
            }
        }
    } else {
        let fill_row = |bin: usize, row: &mut [u8]| {
            for radial in &by_bin[bin] {
                let Some(m) = moment.select(radial) else {
                    continue;
                };
                for (g, value) in m.iter().enumerate().take(gate_count) {
                    row[g] = match value {
                        MomentValue::BelowThreshold => 0,
                        MomentValue::RangeFolded => 1,
                        MomentValue::Value(v) => normalize(v),
                    };
                }
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            data.par_chunks_mut(gate_count)
                .enumerate()
                .for_each(|(bin, row)| fill_row(bin, row));
        }
        #[cfg(target_arch = "wasm32")]
        for (bin, row) in data.chunks_mut(gate_count).enumerate() {
            fill_row(bin, row);
        }
    }

    // Per-bin acquisition time, taken from the same buckets that filled the rows so it cannot
    // drift out of step with what is drawn. Where radials overlap, the newest wins: that is the
    // one whose gates survived `fill_row`'s last write.
    let bin_time_ms: Vec<i64> = by_bin
        .iter()
        .map(|bucket| {
            bucket
                .iter()
                .map(|r| r.collection_timestamp())
                .max()
                .unwrap_or(0)
        })
        .collect();
    // No radial with a clock at all (Level 3 tilts synthesized into a scan, such as a TDWR's):
    // timing is unknown, which the field's contract spells as an empty vector. All zeros would
    // instead read as "no radial landed in any row", and every neighbour check
    // (`rotation::scanned_together`) would then refuse every kernel and pairing on the sweep.
    let bin_time_ms = if bin_time_ms.iter().all(|&t| t <= 0) {
        Vec::new()
    } else {
        bin_time_ms
    };
    let stale_arc_deg = previous_pass_arc(&bin_time_ms, AZ_BINS);
    // Plain fill_row overwrites every gate from the last eligible radial in each bucket.
    // Clock maxima are intentionally untouched: detector calculations retain their existing inputs.
    // KDP/dealiasing combine measurements and cannot claim one exact native row writer.
    let source_radials = (record
        && moment != Moment::SpecificDifferentialPhase
        && !(dealias && moment == Moment::Velocity))
        .then(|| {
            by_bin
                .iter()
                .map(|bucket| {
                    bucket.last().map(|radial| {
                        crate::live_pass::NativeRadialKey::from_radial(
                            u16::from(sweep.elevation_number()),
                            radial,
                        )
                    })
                })
                .collect::<Vec<_>>()
                .into()
        });

    Ok(BinnedSweep {
        moment,
        az_bins: AZ_BINS,
        gate_count,
        data,
        first_gate_km,
        gate_interval_km,
        radar_lat,
        radar_lon,
        elevation_deg: sweep.elevation_angle_degrees().unwrap_or(0.0),
        value_min,
        value_max,
        bin_time_ms,
        source_radials,
        stale_arc_deg,
        nyquist_ms,
        nyquist_source,
        row_nyquist_mps,
        row_unambiguous_km,
    })
}

#[cfg(test)]
mod cached_volume_tests {
    use super::*;

    /// The cache's volumes of one radar and day, oldest first, read from their names; receipts,
    /// partial writes, other radars, other days and junk are left out.
    #[test]
    fn a_days_cached_volumes_are_listed_from_their_names() {
        let dir =
            std::env::temp_dir().join(format!("hookecho-cached-volumes-{}", std::process::id()));
        let vols = dir.join("volumes");
        std::fs::create_dir_all(&vols).unwrap();
        for name in [
            "KTLX20130520_201229_V06",
            "KTLX20130520_195111_V06.gz",
            "KTLX20130520_201229_V06.receipt.json",
            "KTLX20130520_203346_V06.tmp",
            "KINX20130520_201229_V06",
            "KTLX20130521_000100_V06",
            "notes.txt",
        ] {
            std::fs::write(vols.join(name), b"x").unwrap();
        }
        std::fs::create_dir_all(vols.join("KTLX20130520_210000_V06")).unwrap();
        let date = chrono::NaiveDate::from_ymd_opt(2013, 5, 20).unwrap();
        let got: Vec<String> = cached_volumes(&dir, "ktlx", date)
            .iter()
            .map(|id| id.name().to_string())
            .collect();
        assert_eq!(
            got,
            ["KTLX20130520_195111_V06.gz", "KTLX20130520_201229_V06"]
        );
        assert!(cached_volumes(&dir.join("missing"), "KTLX", date).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexrad_model::data::{MomentData, Radial};

    /// Build per-bin times for a rotation that has swept `new_bins` bins past north: those
    /// carry the new pass, the rest still carry the one before it.
    fn two_pass_times(az_bins: usize, new_bins: usize, gap_ms: i64) -> Vec<i64> {
        (0..az_bins)
            .map(|i| {
                // Within a pass, bins are milliseconds apart — a real rotation is continuous.
                if i < new_bins {
                    1_000_000 + gap_ms + i as i64 * 20
                } else {
                    1_000_000 + i as i64 * 20
                }
            })
            .collect()
    }

    /// The whole point of the generation mask: a live sweep that is part new and part carried
    /// over must report exactly the carried-over wedge, so the display can mark it as old
    /// rather than pass it off as just-scanned.
    #[test]
    fn the_arc_covers_the_bins_the_new_pass_has_not_reached() {
        let times = two_pass_times(720, 120, 300_000);
        let (start, end) = previous_pass_arc(&times, 720).expect("two passes present");
        // Bins 120..720 are the old pass: 60 degrees through 0 degrees.
        assert_eq!((start, end), (60.0, 0.0));
    }

    #[test]
    fn strict_current_masks_all_old_rows_without_mutating_the_sweep() {
        let times = two_pass_times(720, 120, 300_000);
        let sweep = BinnedSweep {
            az_bins: 720,
            gate_count: 2,
            data: vec![7; 720 * 2],
            bin_time_ms: times,
            ..Default::default()
        };
        let mut upload = sweep.data.clone();
        assert_eq!(mask_previous_pass_rows(&sweep, &mut upload), 600);
        assert_eq!(&upload[..120 * 2], &sweep.data[..120 * 2]);
        assert!(upload[120 * 2..].iter().all(|&value| value == 0));
        assert!(sweep.data.iter().all(|&value| value == 7));
    }

    #[test]
    fn strict_current_clears_disjoint_old_sectors_the_arc_cannot_describe() {
        let mut times = two_pass_times(12, 3, 300_000);
        times[6] = 0; // an acquisition gap splits the older pass into two arcs
        let sweep = BinnedSweep {
            az_bins: 12,
            gate_count: 1,
            data: vec![7; 12],
            bin_time_ms: times,
            ..Default::default()
        };
        let mut upload = sweep.data.clone();
        assert_eq!(mask_previous_pass_rows(&sweep, &mut upload), 9);
        assert_eq!(&upload[..3], &[7, 7, 7]);
        assert_eq!(upload[4], 0);
        assert_eq!(upload[10], 0);
        assert_eq!(upload[6], 0); // unknown timing cannot be shown as current
    }

    /// A completed archive sweep is one pass end to end. Marking any of it stale would dim
    /// data that is not stale, so the mask has to stay silent.
    /// A real volume, trimmed to one tilt of one moment: the same tilts, the same binned sweep,
    /// and a small share of the gates.
    /// `cargo test -p wxdata trim_scan_live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "network"]
    async fn trim_scan_live() {
        use nexrad_model::data::DataMoment;
        let scan = download_latest_scan("KTLX", chrono::Utc::now().date_naive())
            .await
            .unwrap();
        let elevs = elevation_angles(&scan);
        let gates = |s: &Scan| -> usize {
            s.sweeps()
                .iter()
                .flat_map(|w| w.radials())
                .map(|r| {
                    Moment::ALL
                        .iter()
                        .filter(|m| **m != Moment::SpecificDifferentialPhase)
                        .filter_map(|m| m.select(r))
                        .map(|d| d.gate_count() as usize)
                        .sum::<usize>()
                })
                .sum()
        };
        for (moment, tilt) in [(Moment::Reflectivity, 0), (Moment::Velocity, 1)] {
            let light = trim_scan(&scan, moment, elevs[tilt]);
            assert_eq!(elevation_angles(&light), elevs, "tilts unchanged");
            let a = bin_scan_opts(&scan, moment, tilt, false).unwrap();
            let b = bin_scan_opts(&light, moment, tilt, false).unwrap();
            assert_eq!(a.data, b.data, "{moment:?} tilt {tilt} bins the same");
            println!(
                "{moment:?} tilt {tilt}: {} of {} gates kept ({:.1}%)",
                gates(&light),
                gates(&scan),
                100.0 * gates(&light) as f64 / gates(&scan) as f64
            );
        }
    }

    #[test]
    fn storm_relative_takes_the_storm_motion_off_each_beam() {
        let (lo, hi) = Moment::Velocity.value_range();
        let enc = |v: f32| 2 + (((v - lo) / (hi - lo)) * 253.0).round() as u8;
        let dec = |i: u8| lo + (i as f32 - 2.0) / 253.0 * (hi - lo);
        // Four azimuths (N, E, S, W centres at 45° steps is fine: 8 bins), all reading the
        // storm's own motion of 20 m/s toward the east: storm-relative, nothing is left.
        let az_bins = 8;
        let mut data = Vec::new();
        for a in 0..az_bins {
            let az = ((a as f32 + 0.5) / az_bins as f32) * std::f32::consts::TAU;
            data.push(enc(20.0 * az.sin()));
        }
        data.push(0); // an empty gate stays empty
        let mut s = BinnedSweep {
            moment: Moment::Velocity,
            az_bins,
            gate_count: 1,
            data: data[..az_bins].to_vec(),
            value_min: lo,
            value_max: hi,
            ..Default::default()
        };
        storm_relative(&mut s, 20.0, 0.0);
        for (a, i) in s.data.iter().enumerate() {
            assert!(dec(*i).abs() < 1.1, "bin {a}: {}", dec(*i));
        }
        let mut empty = BinnedSweep {
            data: vec![0, 1],
            az_bins: 1,
            gate_count: 2,
            value_min: lo,
            value_max: hi,
            ..Default::default()
        };
        storm_relative(&mut empty, 20.0, 0.0);
        assert_eq!(empty.data, vec![0, 1]);
    }

    #[test]
    fn clean_reflectivity_drops_non_weather_and_keeps_strong_cores() {
        let (zl, zh) = Moment::Reflectivity.value_range();
        let (cl, ch) = Moment::CorrelationCoefficient.value_range();
        let z = |v: f32| 2 + (((v - zl) / (zh - zl)) * 253.0) as u8;
        let c = |v: f32| 2 + (((v - cl) / (ch - cl)) * 253.0) as u8;
        let (az, gates) = (8usize, 10usize);
        let mut zd = vec![0u8; az * gates];
        let mut cd = vec![0u8; az * gates];
        let mut set = |a: usize, g: usize, zv: f32, cv: Option<f32>| {
            zd[a * gates + g] = z(zv);
            if let Some(cv) = cv {
                cd[a * gates + g] = c(cv);
            }
        };
        for a in 0..4 {
            for g in 2..6 {
                set(a, g, 30.0, Some(0.98)); // rain
            }
        }
        for a in 4..8 {
            for g in 2..6 {
                set(a, g, 10.0, Some(0.5)); // birds and insects
            }
        }
        for (a, g) in [(5, 3), (5, 4), (6, 3), (6, 4)] {
            set(a, g, 55.0, Some(0.7)); // a hail core: strong, low CC
        }
        set(0, 9, 30.0, Some(0.98)); // one lone gate: speckle
        set(1, 3, 10.0, None); // weak echo with no CC: kept
        let sweep = |moment, data, lo, hi| BinnedSweep {
            moment,
            az_bins: az,
            gate_count: gates,
            data,
            first_gate_km: 1.0,
            gate_interval_km: 1.0,
            value_min: lo,
            value_max: hi,
            ..Default::default()
        };
        let out = clean_reflectivity(
            &sweep(Moment::Reflectivity, zd, zl, zh),
            &sweep(Moment::CorrelationCoefficient, cd, cl, ch),
        );
        let at = |a: usize, g: usize| out.data[a * gates + g];
        assert!(at(2, 3) >= 2, "rain stays");
        assert_eq!(at(7, 2), 0, "low-CC weak echo goes");
        assert!(at(5, 3) >= 2 && at(6, 4) >= 2, "the hail core stays");
        assert_eq!(at(0, 9), 0, "a lone gate goes");
        assert!(at(1, 3) >= 2, "no CC, no verdict");
    }

    #[test]
    fn column_max_takes_the_strongest_tilt_above_each_point() {
        let (lo, hi) = Moment::Reflectivity.value_range();
        let enc = |v: f32| 2 + (((v - lo) / (hi - lo)) * 253.0) as u8;
        let sweep = |elev: f32, data: Vec<u8>| BinnedSweep {
            moment: Moment::Reflectivity,
            az_bins: 4,
            gate_count: 4,
            data,
            first_gate_km: 10.0,
            gate_interval_km: 10.0,
            elevation_deg: elev,
            value_min: lo,
            value_max: hi,
            ..Default::default()
        };
        // Low tilt: 20 dBZ everywhere, one range-folded gate. High tilt: a 55 dBZ core aloft
        // at azimuth bin 1, gate 1 — which, at 10°, is the slant range above ground gate 1.
        let mut low = vec![enc(20.0); 16];
        low[2 * 4 + 3] = 1;
        let mut high = vec![0u8; 16];
        high[4 + 1] = enc(55.0);
        let cm = column_max(&[sweep(0.5, low), sweep(10.0, high)]).unwrap();
        let at = |a: usize, g: usize| lo + (cm.data[a * 4 + g] as f32 - 2.0) / 253.0 * (hi - lo);
        assert!(
            (at(1, 1) - 55.0).abs() < 0.6,
            "the core aloft wins: {}",
            at(1, 1)
        );
        assert!(
            (at(0, 0) - 20.0).abs() < 0.6,
            "elsewhere the low tilt's value"
        );
        assert_eq!(cm.data[2 * 4 + 3], 1, "folded where no tilt has a value");
        // Each tilt decodes with its own range: a tilt on a different scale still compares.
        let mut other = sweep(10.0, vec![0u8; 16]);
        other.value_min = 0.0;
        other.value_max = 100.0;
        other.data[4 + 1] = 2 + (60.0 / 100.0 * 253.0) as u8;
        let cm = column_max(&[sweep(0.5, vec![enc(20.0); 16]), other]).unwrap();
        let v = lo + (cm.data[4 + 1] as f32 - 2.0) / 253.0 * (hi - lo);
        assert!((v - 60.0).abs() < 0.8, "{v}");
    }

    #[test]
    fn a_sweep_from_a_single_pass_has_no_stale_arc() {
        let times: Vec<i64> = (0..720).map(|i| 1_000_000 + i as i64 * 20).collect();
        assert_eq!(previous_pass_arc(&times, 720), None);
    }

    /// A clear-air VCP rotates in about a minute, so neighbouring bins can legitimately be
    /// seconds apart. Splitting on the largest gap alone would carve such a sweep into two
    /// generations and dim half of it for no reason; the floor is what stops that.
    #[test]
    fn a_slow_rotation_is_not_split_into_two_generations() {
        // Largest within-pass step is 10 s, well under PASS_GAP_FLOOR_MS.
        let times: Vec<i64> = (0..720)
            .map(|i| 1_000_000 + i as i64 * 80 + if i == 400 { 10_000 } else { 0 })
            .collect();
        assert_eq!(previous_pass_arc(&times, 720), None);
    }

    /// The carried-over wedge usually straddles north, because the antenna restarts there.
    /// A run-finder that stopped at the end of the array would report only the fragment after
    /// the wrap and leave the rest of the old data unmarked.
    #[test]
    fn a_stale_wedge_crossing_north_is_reported_as_one_arc() {
        // New pass covers bins 60..500; the old pass is 500..720 plus 0..60, across north.
        let times: Vec<i64> = (0..720)
            .map(|i| {
                if (60..500).contains(&i) {
                    1_400_000 + i as i64 * 20
                } else {
                    1_000_000 + i as i64 * 20
                }
            })
            .collect();
        let (start, end) = previous_pass_arc(&times, 720).expect("two passes present");
        assert_eq!((start, end), (250.0, 30.0));
    }

    /// Bins nothing has landed in yet carry time 0. Reading those as "the oldest data here"
    /// would anchor the split at epoch and mark the entire sweep stale.
    #[test]
    fn bins_with_no_radial_do_not_anchor_the_split() {
        let mut times = two_pass_times(720, 120, 300_000);
        for t in times.iter_mut().take(20) {
            *t = 0;
        }
        let (start, end) = previous_pass_arc(&times, 720).expect("two passes present");
        assert_eq!((start, end), (60.0, 0.0));
    }

    /// End to end through the real binner, not just the arc helper: a stitched live sweep whose
    /// azimuths carry two generations of radials must come out of `bin_sweep_opts` with the
    /// carried-over wedge already marked, because that is the only thing the renderer reads.
    /// A helper that works on a hand-built time array proves nothing if the binner never fills
    /// one.
    #[test]
    fn binning_a_two_generation_sweep_marks_the_carried_over_wedge() {
        use nexrad_model::data::RadialStatus;
        let radials: Vec<Radial> = (0..720u16)
            .map(|az| {
                let data = MomentData::from_fixed_point(1, 2125, 250, 8, 2.0, 66.0, vec![80]);
                // The new pass has swept bins 0..120; the rest is still the previous rotation.
                let t_ms = if az < 120 {
                    1_300_000 + az as i64 * 20
                } else {
                    1_000_000 + az as i64 * 20
                };
                Radial::new(
                    t_ms,
                    az,
                    az as f32 * 0.5,
                    0.5,
                    RadialStatus::ScanStart,
                    1,
                    0.5,
                    Some(data),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            })
            .collect();
        let sweep = Sweep::new(1, radials);
        let binned = bin_sweep_opts(&sweep, Moment::Reflectivity, 35.0, -97.0, false).unwrap();
        assert_eq!(binned.bin_time_ms.len(), 720);
        assert_eq!(binned.stale_arc_deg, Some((60.0, 0.0)));
        // And the per-gate age the inspector shows has to come from that same table: a point
        // due west sits at azimuth 270, deep inside the carried-over wedge, so it must report
        // the old pass's time rather than the volume's.
        // The fixture carries a single gate spanning 2.125..2.375 km, so the sample point has
        // to land inside it.
        let west = -97.0 - 2.25 / (111.32 * (35.0f64).to_radians().cos());
        let sample = binned.sample_at(west, 35.0).expect("a gate due west");
        assert!((sample.azimuth_deg - 270.0).abs() < 1.0, "{sample:?}");
        assert_eq!(sample.collected_ms, Some(1_000_000 + 540 * 20));
    }

    #[test]
    fn live_incremental_binning_only_rewrites_newer_radial_rows() {
        use nexrad_model::data::RadialStatus;
        let radial = |timestamp, number, angle, raw| {
            Radial::new(
                timestamp,
                number,
                angle,
                0.5,
                RadialStatus::ScanStart,
                1,
                0.5,
                Some(MomentData::from_fixed_point(
                    2,
                    2125,
                    250,
                    8,
                    2.0,
                    66.0,
                    vec![raw, raw + 2],
                )),
                None,
                None,
                None,
                None,
                None,
                None,
            )
        };
        let first = radial(1_000_000, 20, 10.0, 80);
        let mut binned = bin_sweep(
            &Sweep::new(1, vec![first.clone()]),
            Moment::Reflectivity,
            35.0,
            -97.0,
        )
        .unwrap();
        let old_row = binned.data[20 * 2..21 * 2].to_vec();
        let second = radial(1_000_100, 40, 20.0, 100);
        let ranges =
            update_binned_sweep_live(&mut binned, &Sweep::new(1, vec![first, second])).unwrap();
        assert_eq!(ranges, vec![40..41]);
        assert_eq!(&binned.data[20 * 2..21 * 2], old_row.as_slice());
        assert_ne!(&binned.data[40 * 2..41 * 2], &[0, 0]);
        assert_eq!(binned.bin_time_ms[40], 1_000_100);
    }

    /// The bucket carries a metadata-message sidecar next to the volumes. It parses as an
    /// identifier and sorts in among them, so nothing downstream notices it is not a volume.
    /// A sweep sampled at a point built from a known azimuth and range must hand back that
    /// azimuth, that range, and the value written into that gate. This is the whole inspector:
    /// if the inverse mapping is off, every number it shows is off with it.
    #[test]
    fn sampling_a_gate_inverts_the_binning() {
        let (az_bins, gate_count) = (720, 200);
        let mut sweep = BinnedSweep {
            moment: Moment::Reflectivity,
            az_bins,
            gate_count,
            data: vec![0u8; az_bins * gate_count],
            first_gate_km: 0.0,
            gate_interval_km: 0.25,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min: -32.0,
            value_max: 95.0,
            ..Default::default()
        };
        // Write a known value into one gate: azimuth bin 180 (= 90 deg, due east), gate 100.
        let (want_az, want_gate) = (90.0_f64, 100usize);
        let code = 200u8;
        sweep.data[(want_az / 360.0 * az_bins as f64) as usize * gate_count + want_gate] = code;

        // Where is that gate on the ground? Slant range of its centre, converted back to ground.
        let slant = (want_gate as f64 + 0.5) * 0.25;
        let ground = crate::xsection::ground_from_slant_km(slant, 0.5);
        let (lon, lat) = destination(-97.0, 35.0, want_az, ground);

        let got = sweep
            .sample_at(lon, lat)
            .expect("point is inside the sweep");
        assert_eq!(got.gate, want_gate, "gate index");
        assert!(
            (got.azimuth_deg as f64 - want_az).abs() < 0.5,
            "azimuth {got:?}"
        );
        let want_value = -32.0 + (code - 2) as f32 / 253.0 * (95.0 - -32.0);
        assert!(
            (got.value.unwrap() - want_value).abs() < 0.01,
            "value {got:?}"
        );
    }

    /// The two sentinel codes are not values, and must not be reported as one.
    #[test]
    fn below_threshold_and_range_folded_are_not_values() {
        let mut sweep = BinnedSweep {
            moment: Moment::Velocity,
            az_bins: 720,
            gate_count: 10,
            data: vec![0u8; 720 * 10],
            first_gate_km: 0.0,
            gate_interval_km: 1.0,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min: -127.0,
            value_max: 127.0,
            ..Default::default()
        };
        sweep.data[1] = 1; // range folded, due north, gate 1
        let (lon, lat) = destination(-97.0, 35.0, 0.0, 1.5);
        let got = sweep.sample_at(lon, lat).unwrap();
        assert!(got.folded && got.value.is_none());

        let (lon, lat) = destination(-97.0, 35.0, 0.0, 3.5);
        let got = sweep.sample_at(lon, lat).unwrap();
        assert!(
            !got.folded && got.value.is_none(),
            "below threshold is not folded"
        );
    }

    /// Past the last gate there is no reading — not a clamped one at the edge of the sweep.
    #[test]
    fn a_point_beyond_the_last_gate_has_no_sample() {
        let sweep = BinnedSweep {
            moment: Moment::Reflectivity,
            az_bins: 720,
            gate_count: 10,
            data: vec![9u8; 720 * 10],
            first_gate_km: 0.0,
            gate_interval_km: 1.0,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min: -32.0,
            value_max: 95.0,
            ..Default::default()
        };
        let (lon, lat) = destination(-97.0, 35.0, 45.0, 400.0);
        assert!(sweep.sample_at(lon, lat).is_none());
    }

    /// Reflectivity has no Nyquist velocity to estimate — the question does not apply to it.
    #[test]
    fn estimated_nyquist_is_none_for_a_non_velocity_moment() {
        let sweep = BinnedSweep {
            moment: Moment::Reflectivity,
            az_bins: 1,
            gate_count: 1,
            data: vec![255u8],
            first_gate_km: 0.0,
            gate_interval_km: 1.0,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min: -32.0,
            value_max: 95.0,
            ..Default::default()
        };
        assert!(sweep.estimated_nyquist_mps().is_none());
    }

    /// The estimate is the largest observed |v| in the sweep — code 255 (the top of the band)
    /// decodes to `value_max`, so that must be what comes back.
    #[test]
    fn estimated_nyquist_reads_the_largest_observed_speed() {
        let mut sweep = BinnedSweep {
            moment: Moment::Velocity,
            az_bins: 2,
            gate_count: 1,
            data: vec![0u8; 2],
            first_gate_km: 0.0,
            gate_interval_km: 1.0,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min: -30.0,
            value_max: 30.0,
            ..Default::default()
        };
        sweep.data[0] = 255; // decodes to +30.0
        sweep.data[1] = 2; // decodes to -30.0; |v| ties, must not double-count as 60
        assert_eq!(sweep.estimated_nyquist_mps(), Some(30.0));
    }

    /// `inspect` must combine geometry (ground range strictly less than slant range off nadir,
    /// beam height positive), the dealiased sweep's own value at the same point, and the raw
    /// sweep's Nyquist estimate — one call standing in for the whole gate inspector.
    #[test]
    fn inspect_combines_geometry_dealiasing_and_nyquist() {
        let (az_bins, gate_count) = (720, 200);
        let raw = BinnedSweep {
            moment: Moment::Velocity,
            az_bins,
            gate_count,
            data: {
                let mut d = vec![0u8; az_bins * gate_count];
                d[100] = 255; // az bin 0 (due north), gate 100: +Nyquist
                d
            },
            first_gate_km: 0.0,
            gate_interval_km: 0.25,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min: -30.0,
            value_max: 30.0,
            ..Default::default()
        };
        let mut dealiased = raw.clone();
        dealiased.data[100] = 253; // a different, unfolded reading at the same gate

        let slant = 100.5 * 0.25;
        let ground = crate::xsection::ground_from_slant_km(slant, 0.5);
        let (lon, lat) = destination(-97.0, 35.0, 0.0, ground);

        let got = raw
            .inspect(lon, lat, Some(&dealiased))
            .expect("point is inside the sweep");
        assert_eq!(got.sample.gate, 100);
        assert!(got.ground_range_km > 0.0 && got.ground_range_km <= got.sample.range_km);
        assert!(got.beam_height_ft > 0.0, "a beam above the horizon climbs");
        assert_eq!(got.gate_interval_km, 0.25);
        assert_eq!(got.elevation_deg, 0.5);
        assert_eq!(got.nyquist_mps, Some(30.0), "estimated from the raw sweep");
        assert_ne!(
            got.sample.value, got.dealiased_value,
            "raw and dealiased disagree at this gate by construction"
        );
    }

    /// No dealiased sweep in hand (a non-velocity moment, or the caller simply has only the raw
    /// one) must not be an error — just no dealiased reading.
    #[test]
    fn inspect_without_a_dealiased_sweep_leaves_that_field_empty() {
        let sweep = BinnedSweep {
            moment: Moment::Reflectivity,
            az_bins: 1,
            gate_count: 1,
            data: vec![200u8],
            first_gate_km: 0.0,
            gate_interval_km: 1.0,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min: -32.0,
            value_max: 95.0,
            ..Default::default()
        };
        let (lon, lat) = destination(-97.0, 35.0, 180.0, 0.5);
        let got = sweep.inspect(lon, lat, None).unwrap();
        assert!(got.dealiased_value.is_none());
        assert!(got.nyquist_mps.is_none(), "not a velocity sweep");
    }

    /// A repeated low cut (SAILS/MRLE) puts more than one sweep at the same elevation in one
    /// volume; the timestamp must span all of them, not just whichever the lookup happens to hit
    /// first.
    #[test]
    fn sweep_time_range_spans_every_sweep_at_that_elevation() {
        let refl_at = |ts: i64| {
            let raw = vec![106u8];
            let data = MomentData::from_fixed_point(1, 2125, 250, 8, 2.0, 66.0, raw);
            Radial::new(
                ts,
                0,
                0.0,
                0.5,
                nexrad_model::data::RadialStatus::ScanStart,
                1,
                0.5,
                Some(data),
                None,
                None,
                None,
                None,
                None,
                None,
            )
        };
        let first_cut = Sweep::new(1, vec![refl_at(0), refl_at(1_000), refl_at(1_010)]);
        let without_moment = Radial::new(
            9_000,
            0,
            0.0,
            0.5,
            nexrad_model::data::RadialStatus::ScanStart,
            1,
            0.5,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let sails_cut = Sweep::new(1, vec![refl_at(2_000), refl_at(2_010), without_moment]);
        let site = nexrad_model::meta::Site::new(*b"KTLX", 35.33, -97.28, 380, 0);
        let scan = Scan::with_site(site, minimal_vcp(), vec![first_cut, sails_cut]);

        let (start, end) = sweep_time_range(&scan, 0.5, Moment::Reflectivity)
            .expect("both sweeps carry reflectivity at 0.5 deg");
        assert_eq!(start.timestamp_millis(), 1_000);
        assert_eq!(end.timestamp_millis(), 2_010);
    }

    /// Each pass of a repeated low cut is listed oldest first, and the last is the one `bin_scan`
    /// reads; a pass is found by time.
    #[test]
    fn a_repeated_low_cut_lists_each_pass_in_time_order() {
        let refl_at = |ts: i64| {
            let data = MomentData::from_fixed_point(1, 2125, 250, 8, 2.0, 66.0, vec![106u8]);
            Radial::new(
                ts,
                0,
                0.0,
                0.5,
                nexrad_model::data::RadialStatus::ScanStart,
                1,
                0.5,
                Some(data),
                None,
                None,
                None,
                None,
                None,
                None,
            )
        };
        // The SAILS revisit is stored first here, to show the order is by time, not by place.
        let sails_cut = Sweep::new(1, vec![refl_at(90_000), refl_at(90_500)]);
        let first_cut = Sweep::new(1, vec![refl_at(1_000), refl_at(1_500)]);
        let site = nexrad_model::meta::Site::new(*b"KTLX", 35.33, -97.28, 380, 0);
        let scan = Scan::with_site(site, minimal_vcp(), vec![sails_cut, first_cut]);
        let cuts = moment_cuts(&scan, Moment::Reflectivity, 0);
        assert_eq!(cuts, vec![(1, 1_500), (0, 90_500)]);
        let newest = newest_moment_sweep(&scan, 0.5, Moment::Reflectivity).unwrap();
        assert!(std::ptr::eq(newest, &scan.sweeps()[cuts[1].0]));
        assert_eq!(nearest_cut(&scan, Moment::Reflectivity, 0, 2_000), Some(1));
        assert_eq!(nearest_cut(&scan, Moment::Reflectivity, 0, 80_000), Some(0));
        assert!(moment_cuts(&scan, Moment::Velocity, 0).is_empty());
        assert!(moment_cuts(&scan, Moment::Reflectivity, 5).is_empty());
        assert!(bin_sweep_index(&scan, Moment::Velocity, 0, false).is_err());
    }

    /// A split cut's two rotations are one visit; a SAILS revisit minutes later is another. Each
    /// visit is its newest pass, so the last visit is what `bin_scan` draws.
    #[test]
    fn split_cuts_are_one_visit_and_a_sails_revisit_is_another() {
        let refl_at = |ts: i64| {
            let data = MomentData::from_fixed_point(1, 2125, 250, 8, 2.0, 66.0, vec![106u8]);
            Radial::new(
                ts,
                0,
                0.0,
                0.5,
                nexrad_model::data::RadialStatus::ScanStart,
                1,
                0.5,
                Some(data),
                None,
                None,
                None,
                None,
                None,
                None,
            )
        };
        let sweeps = vec![
            Sweep::new(1, vec![refl_at(1_000)]),   // surveillance
            Sweep::new(2, vec![refl_at(25_000)]),  // Doppler, same visit
            Sweep::new(3, vec![refl_at(130_000)]), // SAILS surveillance
            Sweep::new(4, vec![refl_at(152_000)]), // SAILS Doppler
        ];
        let site = nexrad_model::meta::Site::new(*b"KTLX", 35.33, -97.28, 380, 0);
        let scan = Scan::with_site(site.clone(), minimal_vcp(), sweeps);
        assert_eq!(moment_cuts(&scan, Moment::Reflectivity, 0).len(), 4);
        let visits = moment_visits(&scan, Moment::Reflectivity, 0);
        assert_eq!(visits, vec![(1, 25_000), (3, 152_000)]);
        let newest = newest_moment_sweep(&scan, 0.5, Moment::Reflectivity).unwrap();
        assert!(std::ptr::eq(newest, &scan.sweeps()[visits[1].0]));
        // No timestamps: one visit, the newest pass.
        let bare = Scan::with_site(
            site,
            minimal_vcp(),
            vec![
                Sweep::new(1, vec![refl_at(0)]),
                Sweep::new(2, vec![refl_at(0)]),
            ],
        );
        assert_eq!(moment_visits(&bare, Moment::Reflectivity, 0).len(), 1);
    }

    /// At a split cut, `bin_scan` reads reflectivity from the later Doppler cut, while
    /// `bin_scan_from_cut_of` reads it from the surveillance cut its CC came from (1008.md G1). A
    /// cut that does not carry the moment asked for is an error, not another cut's data.
    #[test]
    fn reflectivity_can_be_read_from_the_cc_cut() {
        let radial = |ts: i64, z: u8, cc: bool, vel: bool| {
            let m = |code: u8| MomentData::from_fixed_point(1, 2125, 250, 8, 2.0, 66.0, vec![code]);
            Radial::new(
                ts,
                0,
                0.0,
                0.5,
                nexrad_model::data::RadialStatus::ScanStart,
                1,
                0.5,
                Some(m(z)),
                vel.then(|| m(129)),
                None,
                None,
                None,
                cc.then(|| m(200)),
                None,
            )
        };
        let surveillance = Sweep::new(1, vec![radial(1_000, 100, true, false)]);
        let doppler = Sweep::new(2, vec![radial(18_000, 140, false, true)]);
        let site = nexrad_model::meta::Site::new(*b"KTLX", 35.33, -97.28, 380, 0);
        let scan = Scan::with_site(site, minimal_vcp(), vec![surveillance, doppler]);
        let code = |b: &BinnedSweep| b.data.iter().copied().find(|&c| c > 1);
        let newest = bin_scan(&scan, Moment::Reflectivity, 0).unwrap();
        let with_cc = bin_scan_from_cut_of(
            &scan,
            Moment::Reflectivity,
            Moment::CorrelationCoefficient,
            0,
        )
        .unwrap();
        let direct = |i| bin_sweep_index(&scan, Moment::Reflectivity, i, false).unwrap();
        assert_eq!(code(&newest), code(&direct(1)));
        assert_eq!(code(&with_cc), code(&direct(0)));
        assert_ne!(code(&with_cc), code(&newest));
        assert!(
            bin_scan_from_cut_of(&scan, Moment::CorrelationCoefficient, Moment::Velocity, 0)
                .is_err()
        );
        assert!(bin_scan_from_cut_of(&scan, Moment::Reflectivity, Moment::Velocity, 3).is_err());
    }

    /// Asking for a moment nothing at that elevation carries (velocity, on an all-reflectivity
    /// scan) must come back empty rather than panic or hand back an unrelated sweep's time.
    #[test]
    fn sweep_time_range_is_none_when_nothing_carries_the_moment() {
        assert!(sweep_time_range(&two_tilt_scan(), 0.5, Moment::Velocity).is_none());
    }

    /// Walk `km` from a point along `bearing`, for placing test points at a known gate.
    fn destination(lon: f64, lat: f64, bearing_deg: f64, km: f64) -> (f64, f64) {
        let r = 6371.0088_f64;
        let (b, d) = (bearing_deg.to_radians(), km / r);
        let (p0, l0) = (lat.to_radians(), lon.to_radians());
        let p = (p0.sin() * d.cos() + p0.cos() * d.sin() * b.cos()).asin();
        let l = l0 + (b.sin() * d.sin() * p0.cos()).atan2(d.cos() - p0.sin() * p.sin());
        (l.to_degrees(), p.to_degrees())
    }

    #[test]
    fn a_metadata_sidecar_is_not_a_volume() {
        assert!(is_volume("KTLH20260819_101257_V06"));
        assert!(!is_volume("KTLH20260819_095548_V06_MDM"));
        // The newest object for a site whose feed had stopped was the sidecar, so "latest"
        // resolved to 09:55 while the last real volume was 10:12.
        let newest = ["KTLH20260819_095548_V06_MDM", "KTLH20260819_101257_V06"]
            .into_iter()
            .filter(|n| is_volume(n))
            .max();
        assert_eq!(newest, Some("KTLH20260819_101257_V06"));
    }

    /// Just after 00Z the current UTC day holds only a volume or two, which is not a loop. The
    /// missing minutes are at the end of yesterday, so they get borrowed — but only as many as
    /// are needed, and only ever in front.
    #[test]
    fn short_day_borrows_the_previous_evening() {
        let ids = |names: &[&str]| -> Vec<Identifier> {
            names
                .iter()
                .map(|n| Identifier::new(n.to_string()))
                .collect()
        };
        let older = ids(&["a1", "a2", "a3", "a4"]);
        let today = ids(&["b1", "b2"]);

        let merged = with_previous_tail(older.clone(), today.clone(), 4);
        let names: Vec<&str> = merged.iter().map(|i| i.name()).collect();
        assert_eq!(
            names,
            ["a3", "a4", "b1", "b2"],
            "newest of yesterday, then today"
        );

        // Enough frames already: yesterday contributes nothing.
        let merged = with_previous_tail(older, today, 2);
        let names: Vec<&str> = merged.iter().map(|i| i.name()).collect();
        assert_eq!(names, ["b1", "b2"]);
    }

    /// The live head serves half-written objects, and anything shorter than the 24-byte volume
    /// header used to panic inside the decoder rather than come back as an error (found by
    /// fuzzing).
    #[test]
    fn a_volume_too_short_to_be_one_is_an_error_not_a_panic() {
        assert!(decode_volume(Vec::new()).is_err());
        assert!(decode_volume(vec![0u8; 23]).is_err());
        assert!(decode_volume(b"AR2V0006.".to_vec()).is_err());
    }

    // Build a one-radial sweep with a known reflectivity ramp and confirm binning
    // places it in the right azimuth row and normalizes values as documented.
    #[test]
    fn bins_reflectivity_into_correct_azimuth_row() {
        // 3 gates: below-threshold, range-folded, then a numeric 20 dBZ value.
        // from_fixed_point stores raw u8 and decodes as (raw - offset)/scale.
        // Pick scale/offset so raw 2..? map cleanly: value = (raw - offset)/scale.
        // offset=66, scale=2 -> raw=106 => (106-66)/2 = 20 dBZ.
        let raw = vec![0u8, 1u8, 106u8];
        let moment = MomentData::from_fixed_point(3, 2125, 250, 8, 2.0, 66.0, raw);
        let radial = Radial::new(
            0,    // collection_timestamp
            90,   // azimuth_number
            90.0, // azimuth_angle_degrees -> bin 180
            0.5,  // azimuth_spacing_degrees
            nexrad_model::data::RadialStatus::ScanStart,
            1,   // elevation_number
            0.5, // elevation_angle_degrees
            Some(moment),
            None,
            None,
            None,
            None,
            None,
            None,
        );
        let sweep = Sweep::new(1, vec![radial]);
        let binned = bin_sweep(&sweep, Moment::Reflectivity, 35.33, -97.28).unwrap();

        assert_eq!(binned.az_bins, 720);
        assert_eq!(binned.gate_count, 3);
        let row = 180 * 3; // az 90deg -> bin 180
        assert_eq!(binned.data[row], 0, "below threshold -> 0");
        assert_eq!(binned.data[row + 1], 1, "range folded -> 1");
        // 20 dBZ in range [-32, 95]: t = (20+32)/127 = 0.409 -> 2 + 0.409*253 = 105
        let expected = 2 + (((20.0f32 + 32.0) / 127.0) * 253.0) as u8;
        assert_eq!(binned.data[row + 2], expected, "20 dBZ normalization");
    }

    /// A 1-degree sweep (ODIM, and legacy WSR-88D cuts) must fill all 720 bins, not every other
    /// one. Half-empty azimuth rows drew DWD volumes as a spiral of stripes.
    #[test]
    fn one_degree_radials_leave_no_empty_azimuth_rows() {
        let radials = (0..360)
            .map(|i| {
                let raw = vec![106u8];
                let data = MomentData::from_fixed_point(1, 2125, 250, 8, 2.0, 66.0, raw);
                Radial::new(
                    0,
                    i as u16,
                    (i as f32 + 0.5) * 1.0,
                    1.0,
                    nexrad_model::data::RadialStatus::ScanStart,
                    1,
                    0.5,
                    Some(data),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            })
            .collect();
        let binned =
            bin_sweep(&Sweep::new(1, radials), Moment::Reflectivity, 35.33, -97.28).unwrap();
        assert_eq!(binned.gate_count, 1);
        let empty = binned.data.iter().filter(|&&c| c == 0).count();
        assert_eq!(empty, 0, "every azimuth bin should carry the 20 dBZ value");
    }

    /// Real 1-degree centres wander across the half-degree line (these are KTLX's 8.0° tilt of
    /// 31 May 2013). Each 0.5° row must be written by the radial whose beam covers its centre,
    /// with no row left empty and none written by a neighbour.
    #[test]
    fn jittered_one_degree_radials_tile_the_rows_their_beams_cover() {
        let centres = [
            278.503_4_f32,
            279.505_9,
            280.494_7,
            281.486_2,
            282.505_2,
            283.494,
            284.518_4,
            285.499,
            286.504_2,
            287.495_7,
        ];
        let radials = centres
            .iter()
            .enumerate()
            .map(|(i, &az)| {
                // A distinct value per radial, so the row says which radial wrote it.
                let data = MomentData::from_fixed_point(
                    1,
                    2125,
                    250,
                    8,
                    2.0,
                    66.0,
                    vec![100 + i as u8 * 10],
                );
                Radial::new(
                    0,
                    i as u16,
                    az,
                    1.0,
                    nexrad_model::data::RadialStatus::IntermediateRadialData,
                    1,
                    8.0,
                    Some(data),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            })
            .collect();
        let b = bin_sweep(&Sweep::new(1, radials), Moment::Reflectivity, 35.33, -97.28).unwrap();
        let row = |bin: usize| b.data[bin];
        // Bins 556..=575 span 278.0°..288.0°; each radial owns the two whose centres it covers.
        for (i, &az) in centres.iter().enumerate() {
            let owned: Vec<usize> = (0..720)
                .filter(|&k| {
                    let c = (k as f32 + 0.5) * 0.5;
                    c > az - 0.5 && c <= az + 0.5
                })
                .collect();
            assert_eq!(owned.len(), 2, "radial at {az}°");
            let mine = row(owned[0]);
            assert!(mine >= 2, "radial at {az}° left bin {} empty", owned[0]);
            assert_eq!(
                row(owned[1]),
                mine,
                "radial at {az}° split across a neighbour"
            );
            if i > 0 {
                let before = (0..720)
                    .filter(|&k| {
                        let c = (k as f32 + 0.5) * 0.5;
                        c > centres[i - 1] - 0.5 && c <= centres[i - 1] + 0.5
                    })
                    .max()
                    .unwrap();
                assert_eq!(
                    before + 1,
                    owned[0],
                    "a row between {}° and {az}°",
                    centres[i - 1]
                );
                assert_ne!(row(before), mine, "rows written by the wrong radial");
            }
        }
        assert_eq!(
            (556..=575).filter(|&k| row(k) == 0).count(),
            0,
            "no row inside the run is empty"
        );
    }

    /// KLZK's 0.5° cut of 28 April 2014 leaves the bin centred on 29.75° between two radials
    /// 0.766° apart; it takes the nearer one, on a full bin and a live update alike. The edges of
    /// a sector with no radials stay empty.
    #[test]
    fn a_bin_between_two_irregular_radials_takes_the_nearer() {
        let radial = |i: u16, az: f32, t: i64| {
            let data =
                MomentData::from_fixed_point(1, 2125, 250, 8, 2.0, 66.0, vec![100 + i as u8]);
            Radial::new(
                t,
                i,
                az,
                0.5,
                nexrad_model::data::RadialStatus::IntermediateRadialData,
                1,
                0.5,
                Some(data),
                None,
                None,
                None,
                None,
                None,
                None,
            )
        };
        let radials = vec![
            radial(0, 28.753, 1_000),
            radial(1, 29.254, 1_001),
            radial(2, 30.020, 1_002),
            radial(3, 30.512, 1_003),
        ];
        let full = bin_sweep(
            &Sweep::new(1, radials.clone()),
            Moment::Reflectivity,
            34.8,
            -92.26,
        )
        .unwrap();
        // Bins 57 (28.75°), 58 (29.25°), 59 (29.75°, the gap), 60 (30.25°), 61 (30.75°); each
        // radial's own value and clock say which wrote a row.
        assert_eq!(
            full.bin_time_ms[57..62],
            [1_000, 1_001, 1_002, 1_002, 1_003]
        );
        assert_eq!(
            full.data[59], full.data[60],
            "the gap takes the radial 0.27° away"
        );
        assert_ne!(full.data[59], full.data[58], "not the one 0.50° away");
        // Nothing past the last radial or before the first is invented.
        assert_eq!((full.data[56], full.bin_time_ms[56]), (0, 0));
        assert_eq!((full.data[62], full.bin_time_ms[62]), (0, 0));

        let mut live = BinnedSweep {
            data: vec![0; full.data.len()],
            bin_time_ms: vec![0; full.az_bins],
            source_radials: None,
            ..full.clone()
        };
        update_binned_sweep_live(&mut live, &Sweep::new(1, radials)).unwrap();
        assert_eq!(
            live.data, full.data,
            "live and full binning fill the same rows"
        );
        assert_eq!(live.bin_time_ms, full.bin_time_ms);
    }

    #[test]
    fn a_beam_fills_the_bins_whose_centres_it_covers() {
        let bins = |az: f32, w: f32| beam_bins(az, w, 0.5, 720).collect::<Vec<_>>();
        assert_eq!(bins(280.25, 0.5), vec![560]);
        // Centred on an edge, a one-bin beam takes the bin that starts there.
        assert_eq!(bins(280.0, 0.5), vec![560]);
        assert_eq!(bins(280.5, 1.0), vec![560, 561]);
        assert_eq!(bins(280.49, 1.0), vec![560, 561]);
        assert_eq!(bins(279.51, 1.0), vec![558, 559]);
        // Across north, both ways.
        assert_eq!(bins(0.1, 1.0), vec![719, 0]);
        assert_eq!(bins(359.9, 1.0), vec![719, 0]);
        // An unknown or zero spacing still lands the radial in the bin under its centre.
        assert_eq!(bins(280.3, 0.0), vec![560]);
        assert_eq!(bins(-0.2, 0.0), vec![719]);
        // A spacing past the whole circle cannot write a bin twice.
        assert_eq!(bins(10.0, 400.0).len(), 720);
    }

    // A radial carrying only the given moment (others None).
    fn radial_with(moment: Moment, elevation: f32) -> Radial {
        let raw = vec![106u8];
        let data = MomentData::from_fixed_point(1, 2125, 250, 8, 2.0, 66.0, raw);
        let (refl, vel) = match moment {
            Moment::Reflectivity => (Some(data), None),
            Moment::Velocity => (None, Some(data)),
            _ => (Some(data), None),
        };
        Radial::new(
            0,
            0,
            0.0,
            0.5,
            nexrad_model::data::RadialStatus::ScanStart,
            1,
            elevation,
            refl,
            vel,
            None,
            None,
            None,
            None,
            None,
        )
    }

    fn minimal_vcp() -> nexrad_model::data::VolumeCoveragePattern {
        use nexrad_model::data::{PulseWidth, VolumeCoveragePattern};
        VolumeCoveragePattern::new(
            212,
            0,
            0.5,
            PulseWidth::Short,
            false,
            0,
            false,
            0,
            false,
            false,
            0,
            false,
            false,
            Vec::new(),
        )
    }

    // One elevation cut at `elevation_deg`, otherwise a plausible-but-arbitrary configuration —
    // `tilt_cuts` only reads the angle and the SAILS/MRLE/base-tilt flags.
    fn elevation_cut(
        elevation_deg: f64,
        sails: bool,
        mrle: bool,
        base_tilt: bool,
    ) -> nexrad_model::data::ElevationCut {
        use nexrad_model::data::{ChannelConfiguration, ElevationCut, WaveformType};
        ElevationCut::new(
            elevation_deg,
            ChannelConfiguration::ConstantPhase,
            WaveformType::CS,
            18.0,
            false,
            false,
            false,
            false,
            0,
            0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            sails,
            0,
            mrle,
            0,
            false,
            base_tilt,
        )
    }

    // A VCP 212-shaped strategy: 0.5deg scanned three times (a base tilt plus two SAILS
    // inserts), 0.9deg scanned twice (one MRLE insert), 1.3deg scanned once, plain.
    fn sails_mrle_vcp() -> nexrad_model::data::VolumeCoveragePattern {
        use nexrad_model::data::{PulseWidth, VolumeCoveragePattern};
        VolumeCoveragePattern::new(
            212,
            0,
            0.5,
            PulseWidth::Short,
            true,
            2,
            true,
            1,
            false,
            true,
            1,
            false,
            false,
            vec![
                elevation_cut(0.5, false, false, true),
                elevation_cut(0.9, false, false, false),
                elevation_cut(1.3, false, false, false),
                elevation_cut(0.5, true, false, false),
                elevation_cut(0.9, false, true, false),
                elevation_cut(0.5, true, false, false),
            ],
        )
    }

    fn sails_mrle_scan() -> Scan {
        let sweep_at =
            |elevation: f32| Sweep::new(1, vec![radial_with(Moment::Reflectivity, elevation)]);
        let site = nexrad_model::meta::Site::new(*b"KTLX", 35.33, -97.28, 380, 0);
        Scan::with_site(
            site,
            sails_mrle_vcp(),
            vec![
                sweep_at(0.5),
                sweep_at(0.9),
                sweep_at(1.3),
                sweep_at(0.5),
                sweep_at(0.9),
                sweep_at(0.5),
            ],
        )
    }

    #[test]
    fn tilt_cuts_counts_sails_and_mrle_revisits_per_tilt() {
        let cuts = tilt_cuts(&sails_mrle_scan());
        assert_eq!(
            cuts.iter().map(|t| t.elevation_deg).collect::<Vec<_>>(),
            vec![0.5, 0.9, 1.3],
            "one entry per deduped tilt, same order as elevation_angles"
        );

        let low = cuts[0];
        assert_eq!(low.cuts, 3, "base tilt plus two SAILS inserts");
        assert_eq!(low.sails_cuts, 2);
        assert_eq!(low.mrle_cuts, 0);
        assert!(low.base_tilt);

        let mid = cuts[1];
        assert_eq!(mid.cuts, 2, "the normal pass plus one MRLE insert");
        assert_eq!(mid.sails_cuts, 0);
        assert_eq!(mid.mrle_cuts, 1);
        assert!(!mid.base_tilt);

        let high = cuts[2];
        assert_eq!(high.cuts, 1, "scanned once, no supplemental cuts");
        assert_eq!(high.sails_cuts, 0);
        assert_eq!(high.mrle_cuts, 0);
        assert!(!high.base_tilt);
    }

    #[test]
    fn tilt_cuts_is_empty_for_a_vcp_with_no_declared_elevation_cuts() {
        // minimal_vcp's elevation_cuts is empty even though the scan has real sweeps — a scan
        // whose VCP message hasn't been decoded yet (or a synthetic one, as in other tests here)
        // should report zero cuts everywhere rather than panicking or guessing.
        let cuts = tilt_cuts(&two_tilt_scan());
        assert_eq!(
            cuts.len(),
            2,
            "still one entry per tilt, just with no cut detail"
        );
        assert!(cuts.iter().all(|t| t.cuts == 0 && !t.base_tilt));
    }

    // Two sweeps at ~0.5deg: a reflectivity-only surveillance cut and a velocity-only
    // Doppler cut (the classic split cut). elevation_angles collapses them to one tilt,
    // and bin_scan for VEL must pick the Doppler cut, not error on the surveillance cut.
    #[test]
    fn bin_scan_picks_split_cut_sweep_carrying_moment() {
        let surveillance = Sweep::new(1, vec![radial_with(Moment::Reflectivity, 0.48)]);
        let doppler = Sweep::new(1, vec![radial_with(Moment::Velocity, 0.52)]);
        let site = nexrad_model::meta::Site::new(*b"KTLX", 35.33, -97.28, 380, 0);
        let scan = Scan::with_site(site, minimal_vcp(), vec![surveillance, doppler]);

        assert_eq!(
            elevation_angles(&scan),
            vec![0.48],
            "split cut collapses to one tilt"
        );
        assert!(
            bin_scan(&scan, Moment::Velocity, 0).is_ok(),
            "VEL found on Doppler cut"
        );
        assert!(
            bin_scan(&scan, Moment::Reflectivity, 0).is_ok(),
            "REF found on surveillance cut"
        );
    }

    fn two_tilt_scan() -> Scan {
        let low = Sweep::new(1, vec![radial_with(Moment::Reflectivity, 0.5)]);
        let high = Sweep::new(2, vec![radial_with(Moment::Reflectivity, 1.5)]);
        let site = nexrad_model::meta::Site::new(*b"KTLX", 35.33, -97.28, 380, 0);
        Scan::with_site(site, minimal_vcp(), vec![low, high])
    }

    #[test]
    fn observed_volume_reports_one_layer_per_tilt_with_real_stats() {
        let observed = observed_volume(&two_tilt_scan(), Moment::Reflectivity, 4096).unwrap();
        assert_eq!(observed.layers.len(), 2, "one summary per tilt");
        assert_eq!(
            observed.layers[0].elevation_deg, 0.5,
            "ascending by elevation"
        );
        assert_eq!(observed.layers[1].elevation_deg, 1.5);
        assert_eq!(observed.layers[0].coverage_gates, 1);
        assert!(
            observed.layers[0].max_value.is_some(),
            "the one gate carried a value"
        );
    }

    #[test]
    fn observed_volume_keeps_every_gate_and_adds_no_synthetic_tilt() {
        let observed = observed_volume(&two_tilt_scan(), Moment::Reflectivity, 4096).unwrap();
        assert_eq!(observed.sweeps.len(), 2);
        // Only the two measured elevations exist: nothing at a midpoint.
        let elevs: Vec<f32> = observed
            .sweeps
            .iter()
            .flat_map(|s| s.radials.iter().map(|r| r.elevation_deg))
            .collect();
        assert_eq!(elevs, vec![0.5, 1.5]);
        for s in &observed.sweeps {
            assert_eq!(s.pool, 1, "no pooling below the texture limit");
            assert_eq!(s.values.len(), s.radials.len() * s.width);
            assert_eq!(s.radials[0].gate_count as usize, s.width);
        }
    }

    #[test]
    fn a_sweep_wider_than_the_texture_is_max_pooled_and_says_so() {
        let full = observed_volume(&two_tilt_scan(), Moment::Reflectivity, 4096).unwrap();
        let native = full.sweeps[0].width;
        if native < 2 {
            return; // fixture too narrow to pool
        }
        let pooled = observed_volume(&two_tilt_scan(), Moment::Reflectivity, native / 2).unwrap();
        let s = &pooled.sweeps[0];
        assert!(s.pool >= 2);
        assert!(s.width <= native.div_ceil(s.pool));
        assert_eq!(
            s.radials[0].gate_interval_km,
            full.sweeps[0].radials[0].gate_interval_km * s.pool as f32
        );
        // The strongest value survives pooling.
        let max = |v: &[u8]| v.iter().copied().max().unwrap_or(0);
        assert_eq!(max(&s.values), max(&full.sweeps[0].values));
    }

    fn observed_radial(
        time: i64,
        azimuth: f32,
        elevation: f32,
        number: u8,
        moment: Moment,
        raw: Vec<u8>,
    ) -> Radial {
        let data = MomentData::from_fixed_point(raw.len() as u16, 500, 250, 8, 2.0, 66.0, raw);
        let (reflectivity, velocity) = if moment == Moment::Reflectivity {
            (Some(data), None)
        } else {
            (None, Some(data))
        };
        Radial::new(
            time,
            1,
            azimuth,
            0.5,
            nexrad_model::data::RadialStatus::ScanStart,
            number,
            elevation,
            reflectivity,
            velocity,
            None,
            None,
            None,
            None,
            None,
        )
    }

    fn observed_scan(sweeps: Vec<Sweep>) -> Scan {
        Scan::with_site(
            nexrad_model::meta::Site::new(*b"KTLX", 35.33, -97.28, 380, 0),
            minimal_vcp(),
            sweeps,
        )
    }

    #[test]
    fn observed_policy_masks_native_rows_without_replacing_geometry_or_source_clocks() {
        use temporal::TemporalPolicy as P;
        let old = 1_700_000_000_000;
        let new = old + 120_000;
        let radial = |time, az, elev, number, raw| {
            observed_radial(time, az, elev, number, Moment::Reflectivity, raw)
        };
        let scan = observed_scan(vec![
            Sweep::new(1, vec![radial(old, 7.0, 0.5, 1, vec![246, 1, 0, 106])]),
            Sweep::new(
                3,
                vec![
                    radial(new, 31.0, 0.5, 3, vec![106, 1, 0, 126]),
                    radial(old + 1_000, 44.0, 0.5, 3, vec![246, 246]),
                    radial(0, 55.0, 0.5, 3, vec![246]),
                ],
            ),
            Sweep::new(2, vec![radial(old + 2_000, 70.0, 1.5, 2, vec![116])]),
        ]);
        let full = observed_volume(&scan, Moment::Reflectivity, 4096).unwrap();
        let continuous =
            observed_volume_with_policy(&scan, Moment::Reflectivity, 4096, P::Continuous).unwrap();
        let strict =
            observed_volume_with_policy(&scan, Moment::Reflectivity, 4096, P::StrictCurrent)
                .unwrap();
        for ((default, continuous), strict) in full
            .sweeps
            .iter()
            .zip(&continuous.sweeps)
            .zip(&strict.sweeps)
        {
            assert_eq!(
                default.values, continuous.values,
                "default byte-for-byte native gates"
            );
            assert_eq!(
                continuous.radials, strict.radials,
                "native clocks and geometry survive masking"
            );
            assert_eq!(
                (continuous.source_cut, continuous.elevation_number),
                (strict.source_cut, strict.elevation_number)
            );
        }
        assert!(strict.sweeps[0].values.iter().all(|&v| v == 0));
        let width = strict.sweeps[1].width;
        assert_eq!(
            &strict.sweeps[1].values[..width],
            &continuous.sweeps[1].values[..width]
        );
        assert_eq!(strict.sweeps[1].values[1], 1, "fold stays a fold");
        assert_eq!(strict.sweeps[1].values[2], 0, "missing stays missing");
        assert!(strict.sweeps[1].values[width..].iter().all(|&v| v == 0));
        assert_eq!(
            strict.sweeps[2].values, continuous.sweeps[2].values,
            "older upper cut is not a newer low cut"
        );
        assert_eq!(continuous.coverage.retained_older_radials(), 2);
        assert_eq!(strict.coverage.excluded_radials(), 3);
        assert_eq!(strict.coverage.unknown_time_radials(), 1);
        assert_eq!(
            strict.coverage.acquisition_range_ms(),
            Some((old + 2_000, new))
        );
        assert_eq!(strict.coverage.cuts[0].used_start_ms, None);
        assert_eq!(strict.coverage.cuts[1].used_start_ms, Some(new));
        assert_eq!(strict.layers[0].coverage_gates, 0);
        assert_eq!(
            strict.layers[1].max_value,
            Some(30.0),
            "excluded stronger echoes do not enter summary"
        );
        let pooled =
            observed_volume_with_policy(&scan, Moment::Reflectivity, 2, P::StrictCurrent).unwrap();
        assert_eq!(pooled.sweeps[1].pool, 2);
        assert!(
            pooled.sweeps[1].values[2..].iter().all(|&v| v == 0),
            "mask precedes pooling"
        );
        assert_eq!(pooled.layers[1].max_value, strict.layers[1].max_value);
    }

    #[test]
    fn observed_policy_chooses_the_newest_cut_carrying_the_moment_not_scan_order() {
        use temporal::TemporalPolicy as P;
        let old = 1_700_000_000_000;
        let radial = |time, number, moment| {
            observed_radial(time, number as f32, 0.5, number, moment, vec![106])
        };
        let scan = observed_scan(vec![
            Sweep::new(4, vec![radial(old + 120_000, 4, Moment::Reflectivity)]),
            Sweep::new(5, vec![radial(old + 240_000, 5, Moment::Velocity)]),
            Sweep::new(1, vec![radial(old, 1, Moment::Reflectivity)]),
        ]);
        let strict =
            observed_volume_with_policy(&scan, Moment::Reflectivity, 4096, P::StrictCurrent)
                .unwrap();
        assert_eq!(strict.coverage.cuts.len(), 2);
        assert!(!strict.coverage.cuts[0].unselected_cut);
        assert!(strict.coverage.cuts[1].unselected_cut);
        assert_eq!(
            strict.sweeps[1].source_cut, 2,
            "original cut index includes omitted Doppler cut"
        );
        assert_eq!(
            strict.coverage.acquisition_range_ms(),
            Some((old + 120_000, old + 120_000))
        );
        assert_eq!(strict.coverage.excluded_radials(), 1);
        assert!(strict.sweeps[0].values[0] >= 2);
        assert_eq!(strict.sweeps[1].values[0], 0);
    }

    #[test]
    fn observed_policy_preserves_every_cut_selected_by_the_2d_tilt_list() {
        use temporal::TemporalPolicy as P;
        let clock = 1_700_000_000_000;
        let scan = observed_scan(
            [0.5, 0.64, 0.78]
                .into_iter()
                .enumerate()
                .map(|(i, angle)| {
                    Sweep::new(
                        (i + 1) as u8,
                        vec![observed_radial(
                            clock + i as i64 * 120_000,
                            1.0,
                            angle,
                            (i + 1) as u8,
                            Moment::Reflectivity,
                            vec![106],
                        )],
                    )
                })
                .collect(),
        );
        assert_eq!(elevation_angles(&scan), vec![0.5, 0.78]);
        let strict =
            observed_volume_with_policy(&scan, Moment::Reflectivity, 4096, P::StrictCurrent)
                .unwrap();
        assert_eq!(strict.sweeps[0].values, vec![0]);
        assert!(
            strict.sweeps[1].values[0] >= 2,
            "2D's selected lower cut remains observed"
        );
        assert!(
            strict.sweeps[2].values[0] >= 2,
            "2D's selected upper cut remains observed"
        );
        assert_eq!(strict.coverage.excluded_radials(), 1);
    }

    #[test]
    fn observed_policy_never_assigns_a_clock_or_pass_to_untimed_cuts() {
        use temporal::TemporalPolicy as P;
        let scan = observed_scan(vec![
            Sweep::new(
                1,
                vec![observed_radial(
                    0,
                    1.0,
                    0.5,
                    1,
                    Moment::Reflectivity,
                    vec![106],
                )],
            ),
            Sweep::new(
                3,
                vec![observed_radial(
                    -1,
                    2.0,
                    0.5,
                    3,
                    Moment::Reflectivity,
                    vec![126],
                )],
            ),
        ]);
        let strict =
            observed_volume_with_policy(&scan, Moment::Reflectivity, 4096, P::StrictCurrent)
                .unwrap();
        assert_eq!(strict.coverage.unknown_time_radials(), 2);
        assert_eq!(strict.coverage.excluded_radials(), 0);
        assert_eq!(strict.coverage.acquisition_range_ms(), None);
        assert!(strict.coverage.cuts.iter().all(|cut| !cut.unselected_cut));
        assert!(strict
            .sweeps
            .iter()
            .all(|s| s.values[0] >= 2 && s.radials[0].collected_ms.is_none()));
        assert!(strict
            .layers
            .iter()
            .all(|l| l.scan_start.is_none() && l.scan_end.is_none()));
    }

    #[test]
    fn observed_policy_source_span_ignores_radials_without_the_selected_moment() {
        use temporal::TemporalPolicy as P;
        let clock = 1_700_000_000_000;
        let scan = observed_scan(vec![Sweep::new(
            1,
            vec![
                observed_radial(clock, 1.0, 0.5, 1, Moment::Reflectivity, vec![106]),
                observed_radial(clock + 120_000, 2.0, 0.5, 1, Moment::Velocity, vec![126]),
            ],
        )]);
        let volume =
            observed_volume_with_policy(&scan, Moment::Reflectivity, 4096, P::Continuous).unwrap();
        assert_eq!(volume.coverage.acquisition_range_ms(), Some((clock, clock)));
        assert_eq!(volume.layers[0].scan_end.unwrap().timestamp_millis(), clock);
        assert_eq!(volume.radial_count, 1);
        assert!(observed_volume_with_policy(
            &scan,
            Moment::SpecificDifferentialPhase,
            4096,
            P::StrictCurrent
        )
        .is_err());
    }

    #[test]
    fn observed_policy_preserves_pinned_partial_scan_clocks_and_real_cut_inventory() {
        use temporal::TemporalPolicy as P;
        let scan = decode_volume(
            include_bytes!("../tests/data/corpus/mayfield-2021-first-records.ar2").to_vec(),
        )
        .unwrap();
        for policy in [P::Continuous, P::StrictCurrent] {
            let volume =
                observed_volume_with_policy(&scan, Moment::Reflectivity, 4096, policy).unwrap();
            assert!(!volume.sweeps.is_empty());
            for (sweep, coverage) in volume.sweeps.iter().zip(&volume.coverage.cuts) {
                let source = &scan.sweeps()[sweep.source_cut];
                let carrying: Vec<_> = source
                    .radials()
                    .iter()
                    .filter(|r| Moment::Reflectivity.select(r).is_some())
                    .collect();
                assert_eq!(sweep.radials.len(), carrying.len());
                assert_eq!(coverage.recorded_radials, carrying.len());
                assert_eq!(sweep.elevation_number, source.elevation_number());
                for (observed, original) in sweep.radials.iter().zip(carrying) {
                    assert_eq!(observed.collected_ms, Some(original.collection_timestamp()));
                    assert_eq!(observed.elevation_deg, original.elevation_angle_degrees());
                    assert_eq!(
                        observed.azimuth_deg,
                        original.azimuth_angle_degrees().rem_euclid(360.0)
                    );
                }
            }
            assert!(volume.coverage.acquisition_range_ms().is_some());
        }
    }

    /// A volume cached before receipts existed, or whose receipt is unreadable, has no receipt:
    /// unknown, never "now" (1008.md A4).
    #[test]
    fn a_missing_or_broken_receipt_is_unknown() {
        let dir = std::env::temp_dir().join(format!("hookecho-receipt-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("volumes")).unwrap();
        assert_eq!(archive_receipt(&dir, "KTLX20130520_201229_V06"), None);
        std::fs::write(receipt_path(&dir, "KTLX20130520_201229_V06"), "{not json").unwrap();
        assert_eq!(archive_receipt(&dir, "KTLX20130520_201229_V06"), None);
        let r = ArchiveReceipt {
            received_utc: "2026-10-09T05:00:00Z".parse().unwrap(),
            source: "AWS unidata-nexrad-level2 archive".into(),
            bytes: 12,
        };
        std::fs::write(
            receipt_path(&dir, "KTLX20130520_201229_V06"),
            serde_json::to_string(&r).unwrap(),
        )
        .unwrap();
        assert_eq!(archive_receipt(&dir, "KTLX20130520_201229_V06"), Some(r));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A volume that went bad in the disk cache is dropped and said to be, not shown for what is
    /// left of it each time it is asked for.
    #[tokio::test]
    async fn a_damaged_cached_volume_is_let_go_of() {
        const WHOLE: &[u8] =
            include_bytes!("../../hookecho/tests/data/tgftp/KFTG_20261013_002258.bz2");
        let dir = std::env::temp_dir().join(format!("hookecho-damaged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("volumes")).unwrap();
        let name = "KFTG20261013_002258_V06";
        let (path, receipt) = (dir.join("volumes").join(name), receipt_path(&dir, name));
        let keep = |bytes: &[u8]| {
            keep_volume(&path, Some(receipt.clone()), chrono::Utc::now(), bytes);
        };
        let read = || download_scan(Identifier::new(name.into()), Some(dir.clone()));

        keep(WHOLE);
        assert!(scan_complete(&read().await.unwrap()));
        assert!(path.exists() && receipt.exists());

        // Cut short, it still decodes, as a scan without its end.
        let cut = &WHOLE[..WHOLE.len() * 2 / 3];
        assert!(!scan_complete(&decode_volume(cut.to_vec()).unwrap()));
        keep(cut);
        let why = read().await.err().expect("damaged").to_string();
        assert!(why.contains("damaged"), "{why}");
        assert!(!path.exists() && !receipt.exists());

        // Nothing says this one was ever whole: it is shown for what it has, and stays.
        std::fs::write(&path, cut).unwrap();
        assert!(!scan_complete(&read().await.unwrap()));
        assert!(path.exists());

        std::fs::write(&path, b"no radar volume at all").unwrap();
        assert!(read().await.is_err());
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The AWS archive reaches back to June 1991 — a decade earlier than the app used to claim.
    /// Those volumes are gzip files of legacy (pre-2008, pre-dual-pol) Type-1 messages, so this
    /// is really a test that the whole legacy path still decodes.
    #[tokio::test]
    #[ignore = "network"]
    async fn caches_a_volume_to_disk_and_reads_it_back() {
        let dir = std::env::temp_dir().join(format!("hookecho-vol-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let day = chrono::NaiveDate::from_ymd_opt(2013, 5, 20).unwrap();
        let id = list_volumes("KTLX", day).await.unwrap().pop().unwrap();
        let name = id.name().to_string();

        let before = chrono::Utc::now();
        let first = download_scan(id.clone(), Some(dir.clone())).await.unwrap();
        let path = dir.join("volumes").join(&name);
        assert!(path.exists(), "the raw volume lands on disk");
        // Its receipt beside it (1008.md A4): when it arrived, from where, how many bytes.
        let receipt = archive_receipt(&dir, &name).expect("a receipt for the cached volume");
        assert!(receipt.received_utc >= before && receipt.received_utc <= chrono::Utc::now());
        assert_eq!(receipt.bytes, std::fs::metadata(&path).unwrap().len());

        // Second time through must decode the same scan from the file; unplug the network by
        // trusting the byte count — a re-download would have to write the same bytes anyway, so
        // the real check is that the cached path produces an identical scan.
        let second = download_scan(id, Some(dir.clone())).await.unwrap();
        assert_eq!(
            archive_receipt(&dir, &name),
            Some(receipt),
            "a cache hit keeps the original receipt"
        );
        assert_eq!(first.sweeps().len(), second.sweeps().len());
        assert_eq!(elevation_angles(&first), elevation_angles(&second));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    #[ignore = "network"]
    async fn decodes_a_1990s_legacy_volume() {
        let day = chrono::NaiveDate::from_ymd_opt(1991, 6, 5).unwrap();
        let scan = download_latest_scan("KTLX", day)
            .await
            .expect("1991 volume");
        let tilts = elevation_angles(&scan);
        assert!(!tilts.is_empty(), "legacy volume has tilts");
        let have = available_moments(&scan);
        assert!(have[Moment::Reflectivity.index()], "legacy REF");
        // Dual-polarization did not exist yet; the UI hides those products via available_moments.
        assert!(
            !have[Moment::CorrelationCoefficient.index()],
            "no dual-pol in 1991"
        );
        assert!(bin_scan_opts(&scan, Moment::Reflectivity, 0, false).is_ok());
    }

    /// The continuity reference is only handed back for the same tilt of the same radar, moving
    /// forward in time, within the age limit. Every other case has to come back `None` — a
    /// reference from the wrong sweep is worse than no reference at all.
    #[test]
    fn a_dealias_reference_is_only_reused_for_the_next_pass_over_the_same_tilt() {
        let key = DealiasKey {
            lat_e2: 3_552,
            lon_e2: -9_727,
            elevation_number: 1,
            gate_count: 2,
        };
        let field = vec![Some(1.0), Some(2.0)];
        let field = std::sync::Arc::new(field);
        put_dealias_reference(key, 100_000, field.clone());

        assert_eq!(take_dealias_reference(&key, 400_000), Some(field.clone()));
        assert_eq!(take_dealias_reference(&key, 100_000), None, "same instant");
        assert_eq!(take_dealias_reference(&key, 50_000), None, "scrubbed back");
        assert_eq!(
            take_dealias_reference(&key, 100_000 + DEALIAS_REF_MAX_AGE_MS + 1),
            None,
            "too old to mean anything"
        );
        let other_tilt = DealiasKey {
            elevation_number: 2,
            ..key
        };
        assert_eq!(take_dealias_reference(&other_tilt, 400_000), None);
        let other_site = DealiasKey {
            lat_e2: 4_100,
            ..key
        };
        assert_eq!(take_dealias_reference(&other_site, 400_000), None);
    }
    #[test]
    fn recorded_rows_follow_gate_writers_instead_of_bucket_clock_and_update_without_mutating_clones(
    ) {
        use crate::live_pass::{NativeRadialKey, PassKey, PassTracker, RowPass};
        let radial = |t, raw| observed_radial(t, 90.0, 0.5, 1, Moment::Reflectivity, vec![raw; 4]);
        let newer = radial(2000, 180);
        let older = radial(1000, 100);
        let scan = observed_scan(vec![Sweep::new(1, vec![newer, older.clone()])]);
        let legacy = bin_scan_opts(&scan, Moment::Reflectivity, 0, false).unwrap();
        let mut recorded = bin_scan_opts_recorded(&scan, Moment::Reflectivity, 0, false).unwrap();
        assert!(
            legacy.source_radials.is_none(),
            "scientific/default path allocates no lineage"
        );
        assert_eq!(recorded.data, legacy.data);
        assert_eq!(recorded.bin_time_ms, legacy.bin_time_ms);
        assert_eq!(recorded.stale_arc_deg, legacy.stale_arc_deg);
        let (lon, lat) = destination(
            f64::from(recorded.radar_lon),
            f64::from(recorded.radar_lat),
            90.25,
            0.625,
        );
        let sample = recorded.sample_at(lon, lat).unwrap();
        assert_eq!(
            sample.collected_ms,
            Some(2000),
            "existing maximum clock stays unchanged"
        );
        assert_eq!(
            sample.source_radial,
            Some(NativeRadialKey::from_radial(1, &older))
        );
        let old_only = bin_sweep(
            &Sweep::new(1, vec![older]),
            Moment::Reflectivity,
            35.33,
            -97.28,
        )
        .unwrap();
        assert_eq!(sample.value, old_only.sample_at(lon, lat).unwrap().value);
        let mut tracker = PassTracker::default();
        tracker.observe(&scan, false);
        let index = tracker.attribution_for_scan(&scan);
        assert_eq!(
            index.resolve(sample.source_radial.unwrap()),
            RowPass::Anchored(PassKey {
                elevation_number: 1,
                start_ms: 1000
            })
        );
        let frozen = recorded.clone();
        let fresh = radial(3000, 200);
        update_binned_sweep_live(&mut recorded, &Sweep::new(1, vec![fresh.clone()])).unwrap();
        assert_eq!(
            recorded.sample_at(lon, lat).unwrap().source_radial,
            Some(NativeRadialKey::from_radial(1, &fresh))
        );
        assert_eq!(
            frozen.sample_at(lon, lat).unwrap().source_radial,
            sample.source_radial
        );
        let velocity = observed_scan(vec![Sweep::new(
            1,
            vec![observed_radial(
                2000,
                90.0,
                0.5,
                1,
                Moment::Velocity,
                vec![100; 4],
            )],
        )]);
        assert!(bin_scan_opts_recorded(&velocity, Moment::Velocity, 0, true)
            .unwrap()
            .source_radials
            .is_none());
    }

    #[test]
    fn retained_native_pass_contributors_follow_policy_without_changing_scientific_masks_or_values()
    {
        use crate::live_pass::{PassKey, PassTracker};
        use temporal::{prepare, prepare_with_passes, TemporalPolicy as P};
        let old = 1_700_000_000_000;
        let new = old + 120_000;
        let scan = observed_scan(vec![Sweep::new(
            1,
            vec![
                observed_radial(old, 180.0, 0.5, 1, Moment::Reflectivity, vec![100; 4]),
                observed_radial(new, 90.0, 0.5, 1, Moment::Reflectivity, vec![180; 4]),
            ],
        )]);
        let mut tracker = PassTracker::default();
        tracker.observe(&scan, false);
        let index = tracker.attribution_for_scan(&scan);
        for policy in [P::Continuous, P::StrictCurrent] {
            let mut recorded =
                [bin_scan_opts_recorded(&scan, Moment::Reflectivity, 0, false).unwrap()];
            let mut legacy = [bin_scan_opts(&scan, Moment::Reflectivity, 0, false).unwrap()];
            let original = prepare(&mut legacy, policy).unwrap();
            let exact = prepare_with_passes(&mut recorded, policy, Some(&index)).unwrap();
            assert_eq!(recorded[0].data, legacy[0].data);
            assert_eq!(recorded[0].bin_time_ms, legacy[0].bin_time_ms);
            assert_eq!(exact.excluded_rows(), original.excluded_rows());
            let passes = &exact.contributors[0].native_passes.as_ref().unwrap().passes;
            assert_eq!(passes.len(), if policy == P::Continuous { 2 } else { 1 });
            assert!(passes.contains(&(
                PassKey {
                    elevation_number: 1,
                    start_ms: new
                },
                1
            )));
            let legacy_native =
                observed_volume_with_policy(&scan, Moment::Reflectivity, 4096, policy).unwrap();
            let native = observed_volume_with_passes(
                &scan,
                Moment::Reflectivity,
                4096,
                policy,
                Some(&index),
            )
            .unwrap();
            assert_eq!(native.sweeps[0].values, legacy_native.sweeps[0].values);
            assert_eq!(
                native.coverage.cuts[0]
                    .native_passes
                    .as_ref()
                    .unwrap()
                    .passes,
                *passes
            );
            let unavailable = prepare_with_passes(&mut legacy, policy, Some(&index)).unwrap();
            assert!(unavailable.contributors[0].native_passes.is_none());
        }
    }
}

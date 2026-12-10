//! Building the app's plan-position model ([`Scan`] of [`Sweep`]s of [`Radial`]s) from per-ray
//! arrays, for every file format that is not Level II or ODIM: CF/Radial, SIGMET/IRIS, UF.
//!
//! A decoder fills in [`PolarSweep`]s with physical values (`NaN` for a missing gate) and the
//! geometry the file records — ray times, azimuths and elevations as measured, gate centres —
//! and [`scan`] packs them. Values are re-encoded as 16-bit fixed point per field per sweep, with
//! a step no coarser than 0.01 of the unit (and finer when the field's span allows), so a value
//! read back differs from the file's by at most half a step; [`Packing::step`] is reported.
//!
//! The model is plan-position only: a sweep whose azimuth barely moves while its elevation does
//! (an RHI) has no plan view, and [`kind`] says so before anything is packed.

use crate::level2::Scan;
use crate::radar_file::SweepRecord;
use chrono::{DateTime, Utc};
use nexrad_model::data::{
    MomentData, PulseWidth, Radial, RadialStatus, Sweep, VolumeCoveragePattern,
};
use nexrad_model::meta::Site;

/// The model's six moment slots, in [`Radial::new`]'s order.
pub const SLOTS: [&str; 6] = ["REF", "VEL", "SW", "ZDR", "PHI", "RHO"];

/// One ray's measured pointing and time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    /// Unix milliseconds.
    pub time_ms: i64,
    pub azimuth: f32,
    pub elevation: f32,
}

/// One field of a sweep: `values` is `rays × gates`, row-major, `NaN` where the file has none.
#[derive(Debug, Clone)]
pub struct Field {
    /// Index into [`SLOTS`].
    pub slot: usize,
    /// The file's own name for it.
    pub name: String,
    pub values: Vec<f32>,
}

/// One sweep as a decoder read it.
#[derive(Debug, Clone)]
pub struct PolarSweep {
    /// Nominal (fixed) angle: elevation for a PPI, azimuth for an RHI.
    pub fixed_angle: f32,
    pub rays: Vec<Ray>,
    pub gates: usize,
    /// Range to the centre of the first gate, metres.
    pub first_gate_m: f32,
    pub gate_m: f32,
    pub fields: Vec<Field>,
    /// The scan mode the file declares (`ppi`, `rhi`, `vertical_pointing`…), if it does.
    pub mode: Option<String>,
    /// A moving platform's position at each ray, `(lat, lon, metres above sea level)`, parallel
    /// to `rays`; empty for a fixed radar.
    pub positions: Vec<(f64, f64, f64)>,
}

/// What a sweep is: the mode the file declares when it declares one, else its pointing.
pub fn sweep_kind(s: &PolarSweep) -> Kind {
    let m = s.mode.as_deref().unwrap_or_default().to_ascii_lowercase();
    if m.contains("rhi") {
        Kind::Rhi
    } else if m.contains("vertical") || m.contains("pointing") || m.contains("idle") || m == "vpt" {
        Kind::Stare
    } else if m.contains("ppi") || m.contains("surveillance") || m.contains("sector") {
        Kind::Ppi
    } else {
        kind(&s.rays)
    }
}

/// What a sweep's pointing says it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Azimuth turning at a near-constant elevation.
    Ppi,
    /// Elevation moving at a near-constant azimuth.
    Rhi,
    /// Neither turning nor tilting: a vertically pointing or fixed-beam dwell.
    Stare,
}

/// Classify a sweep by how far its azimuth and elevation travel.
pub fn kind(rays: &[Ray]) -> Kind {
    let span = |f: fn(&Ray) -> f32| {
        let (lo, hi) = rays
            .iter()
            .map(f)
            .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        if rays.is_empty() {
            0.0
        } else {
            hi - lo
        }
    };
    let az = azimuth_travel(rays);
    let el = span(|r| r.elevation);
    if az >= 20.0 && az >= el {
        Kind::Ppi
    } else if el >= 5.0 {
        Kind::Rhi
    } else if az >= 2.0 {
        Kind::Ppi
    } else {
        Kind::Stare
    }
}

/// Total azimuth turned, following the shortest step between consecutive rays.
fn azimuth_travel(rays: &[Ray]) -> f32 {
    rays.windows(2)
        .map(|w| wrap(w[1].azimuth - w[0].azimuth).abs())
        .sum()
}

fn wrap(d: f32) -> f32 {
    (d + 540.0).rem_euclid(360.0) - 180.0
}

/// The typical azimuth step between rays: the median of the shortest steps, or 360/n.
pub fn azimuth_spacing(rays: &[Ray]) -> f32 {
    let mut d: Vec<f32> = rays
        .windows(2)
        .map(|w| wrap(w[1].azimuth - w[0].azimuth).abs())
        .filter(|d| *d > 0.0)
        .collect();
    if d.is_empty() {
        return 360.0 / rays.len().max(1) as f32;
    }
    d.sort_by(f32::total_cmp);
    d[d.len() / 2]
}

/// How a field was packed into the model's 16-bit gates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Packing {
    pub scale: f32,
    pub offset: f32,
    /// Value difference between adjacent codes.
    pub step: f32,
}

/// Pack physical values as big-endian 16-bit codes: missing → 0 (the model's below-threshold),
/// the minimum → 2 (1 is the model's range-folded), `value = (code − offset) / scale`.
pub fn pack(values: &[f32]) -> (Vec<u8>, Packing) {
    let (lo, hi) = values
        .iter()
        .filter(|v| v.is_finite())
        .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let scale = if hi > lo {
        (65_000.0 / (hi - lo)).min(100.0)
    } else {
        100.0
    };
    let lo = if lo <= hi { lo } else { 0.0 };
    let offset = 2.0 - lo * scale;
    let mut raw = Vec::with_capacity(values.len() * 2);
    for &v in values {
        let code = if v.is_finite() {
            (((v - lo) * scale).round() + 2.0).clamp(2.0, 65_535.0) as u16
        } else {
            0
        };
        raw.extend_from_slice(&code.to_be_bytes());
    }
    (
        raw,
        Packing {
            scale,
            offset,
            step: 1.0 / scale,
        },
    )
}

/// Build one model sweep, numbered `number` (1-based). Returns the packing of each field, in
/// `fields` order. Only plan-position sweeps belong here; see [`kind`].
pub fn sweep(s: &PolarSweep, number: u8) -> anyhow::Result<(Sweep, Vec<Packing>)> {
    let n = s.rays.len();
    if n == 0 || s.gates == 0 {
        anyhow::bail!("sweep {number}: {n} rays × {} gates", s.gates);
    }
    if s.gates > u16::MAX as usize {
        anyhow::bail!(
            "sweep {number}: {} gates is more than the model holds",
            s.gates
        );
    }
    if s.gate_m.is_nan() || s.gate_m <= 0.0 || s.gate_m > u16::MAX as f32 {
        anyhow::bail!("sweep {number}: gate spacing {} m", s.gate_m);
    }
    let first = s.first_gate_m.clamp(0.0, u16::MAX as f32).round() as u16;
    let gate = s.gate_m.round().max(1.0) as u16;
    let mut packed = Vec::new();
    for f in &s.fields {
        if f.values.len() < n * s.gates {
            anyhow::bail!(
                "sweep {number}: {} has {} values for {n} rays × {} gates",
                f.name,
                f.values.len(),
                s.gates
            );
        }
        packed.push((f.slot, pack(&f.values[..n * s.gates])));
    }
    let spacing = azimuth_spacing(&s.rays);
    let stride = s.gates * 2;
    let radials = s
        .rays
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mut slots: [Option<MomentData>; 6] = Default::default();
            for (slot, (raw, p)) in &packed {
                if slots[*slot].is_none() {
                    slots[*slot] = Some(MomentData::from_fixed_point(
                        s.gates as u16,
                        first,
                        gate,
                        16,
                        p.scale,
                        p.offset,
                        raw[i * stride..(i + 1) * stride].to_vec(),
                    ));
                }
            }
            let [refl, vel, sw, zdr, phi, rho] = slots;
            Radial::new(
                r.time_ms,
                i as u16,
                r.azimuth.rem_euclid(360.0),
                spacing,
                if i == 0 {
                    RadialStatus::ElevationStart
                } else if i + 1 == n {
                    RadialStatus::ElevationEnd
                } else {
                    RadialStatus::IntermediateRadialData
                },
                number,
                r.elevation,
                refl,
                vel,
                sw,
                zdr,
                phi,
                rho,
                None,
            )
        })
        .collect();
    Ok((
        Sweep::new(number, radials),
        packed.into_iter().map(|(_, (_, p))| p).collect(),
    ))
}

/// The record of a sweep as read: its own field names, geometry and times.
pub fn record(s: &PolarSweep) -> SweepRecord {
    let t = |ms: Option<i64>| ms.and_then(DateTime::<Utc>::from_timestamp_millis);
    SweepRecord {
        elevation_deg: s.fixed_angle,
        rays: s.rays.len(),
        gates: s.gates,
        gate_m: s.gate_m,
        first_gate_m: s.first_gate_m,
        quantities: s.fields.iter().map(|f| f.name.clone()).collect(),
        start: t(s.rays.iter().map(|r| r.time_ms).min()),
        end: t(s.rays.iter().map(|r| r.time_ms).max()),
    }
}

/// A four-character model identifier from a free-text instrument name: its first four letters
/// or digits, upper-cased (`xsapr-sgp` → `XSAP`). Lossy; the full name stays in the record.
pub fn site_code(name: &str) -> [u8; 4] {
    let mut out = [b'?'; 4];
    for (o, c) in out
        .iter_mut()
        .zip(name.bytes().filter(u8::is_ascii_alphanumeric))
    {
        *o = c.to_ascii_uppercase();
    }
    out
}

/// A scan at a position with no NEXRAD scan strategy: pattern 0, as ODIM volumes carry.
pub fn scan(code: [u8; 4], lat: f64, lon: f64, height_m: f64, sweeps: Vec<Sweep>) -> Scan {
    let site = Site::new(
        code,
        lat as f32,
        lon as f32,
        height_m.clamp(i16::MIN as f64, i16::MAX as f64) as i16,
        0,
    );
    let vcp = VolumeCoveragePattern::new(
        0,
        1,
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
    );
    Scan::with_site(site, vcp, sweeps)
}

/// The slot a field belongs in, from its CF `standard_name` or, failing that, its name as
/// CF/Radial, Py-ART, SIGMET and UF commonly spell it. `None` for anything the model has no
/// slot for. KDP is offered for the PHI slot; a caller prefers a real PHIDP when there is one.
pub fn slot_for(standard_name: Option<&str>, name: &str) -> Option<usize> {
    if let Some(s) = standard_name {
        let slot = match s {
            "equivalent_reflectivity_factor" => Some(0),
            "radial_velocity_of_scatterers_away_from_instrument" => Some(1),
            "doppler_spectrum_width" => Some(2),
            "log_differential_reflectivity_hv" => Some(3),
            "differential_phase_hv" | "specific_differential_phase_hv" => Some(4),
            "cross_correlation_ratio_hv" => Some(5),
            _ => None,
        };
        if slot.is_some() {
            return slot;
        }
    }
    let n = name.to_ascii_uppercase();
    Some(match n.as_str() {
        "DBZ"
        | "DBZH"
        | "DZ"
        | "REF"
        | "REFLECTIVITY"
        | "REFLECTIVITY_HORIZONTAL"
        | "CZ"
        | "DBZ_TOTAL"
        | "TH"
        | "DBT"
        | "DBT2"
        | "DBZ2" => 0,
        "VEL" | "VR" | "VELOCITY" | "VRADH" | "VEL2" | "VT" | "VE" => 1,
        "WIDTH" | "SW" | "SPECTRUM_WIDTH" | "WRADH" | "WIDTH2" => 2,
        "ZDR" | "DR" | "ZD" | "DIFFERENTIAL_REFLECTIVITY" | "ZDR2" => 3,
        "PHIDP"
        | "PH"
        | "PHI"
        | "DIFFERENTIAL_PHASE"
        | "PHIDP2"
        | "KDP"
        | "KD"
        | "SPECIFIC_DIFFERENTIAL_PHASE"
        | "KDP2" => 4,
        "RHOHV" | "RH" | "RHO" | "CROSS_CORRELATION_RATIO" | "COPOL_COEFF" | "RHOHV2" => 5,
        _ => return None,
    })
}

/// One field per slot from a file's field names, in file order: the first that maps to a slot
/// wins, except that a PHIDP displaces a KDP in the phase slot. Returns `(index, slot)` for each
/// chosen field and the names of the rest.
pub fn choose(names: &[&str]) -> (Vec<(usize, usize)>, Vec<String>) {
    let mut chosen: Vec<(usize, usize, bool)> = Vec::new();
    let mut dropped = Vec::new();
    for (i, n) in names.iter().enumerate() {
        let Some(slot) = slot_for(None, n) else {
            dropped.push(n.to_string());
            continue;
        };
        let kdp = is_kdp(None, n);
        match chosen.iter().position(|c| c.1 == slot) {
            None => chosen.push((i, slot, kdp)),
            Some(j) if chosen[j].2 && !kdp => {
                dropped.push(names[chosen[j].0].to_string());
                chosen[j] = (i, slot, kdp);
            }
            Some(_) => dropped.push(n.to_string()),
        }
    }
    (
        chosen.into_iter().map(|(i, s, _)| (i, s)).collect(),
        dropped,
    )
}

/// Whether a name or standard name is KDP rather than PHIDP (both offer slot 4).
pub fn is_kdp(standard_name: Option<&str>, name: &str) -> bool {
    standard_name == Some("specific_differential_phase_hv")
        || matches!(
            name.to_ascii_uppercase().as_str(),
            "KDP" | "KD" | "SPECIFIC_DIFFERENTIAL_PHASE" | "KDP2"
        )
}

/// A whole file as a decoder read it, before packing.
#[derive(Debug, Clone)]
pub struct Volume {
    /// The identifier exactly as the file carries it.
    pub source_id: String,
    pub lat: f64,
    pub lon: f64,
    pub height_m: f64,
    /// Nominal volume start.
    pub time: DateTime<Utc>,
    /// What the file calls itself (`VOLUME`, `PPI`, `RHI`, a task name…).
    pub object: String,
    pub sweeps: Vec<PolarSweep>,
    pub attributes: Vec<(String, String)>,
    /// The file's missing-value conventions and what each became.
    pub missing: Vec<String>,
    pub notes: Vec<String>,
}

/// A packed volume and everything said about it.
pub struct Decoded {
    pub scan: Scan,
    pub source_id: String,
    pub site_code: String,
    pub lat: f64,
    pub lon: f64,
    pub height_m: f64,
    pub time: DateTime<Utc>,
    pub end: Option<DateTime<Utc>>,
    pub object: String,
    /// Every sweep in the file, drawn or not.
    pub sweeps: Vec<SweepRecord>,
    pub attributes: Vec<(String, String)>,
    pub missing: Vec<String>,
    pub notes: Vec<String>,
}

/// The start of [`assemble`]'s refusal for a file with no plan-position sweep, so a caller can
/// offer the file's native RHI view instead.
pub const NO_PLAN_POSITION: &str = "no plan-position sweep to draw";

/// Pack a volume's plan-position sweeps into a [`Scan`]. A sweep that is an RHI or a stare is
/// recorded and named in the notes but not drawn; a file with no plan-position sweep at all is
/// refused with the reason, because nothing here can show it yet.
pub fn assemble(mut v: Volume) -> anyhow::Result<Decoded> {
    if !(v.lat.is_finite() && v.lon.is_finite()) || v.lat.abs() > 90.0 || v.lon.abs() > 360.0 {
        anyhow::bail!(
            "the file's radar position ({}, {}) is not a place on a map",
            v.lat,
            v.lon
        );
    }
    let records: Vec<SweepRecord> = v.sweeps.iter().map(record).collect();
    let mut sweeps = Vec::new();
    let mut skipped = Vec::new();
    let mut coarsest: Option<(f32, String)> = None;
    let mut counts: Vec<(String, usize, usize)> = Vec::new();
    for (i, s) in v.sweeps.iter().enumerate() {
        let k = sweep_kind(s);
        if k != Kind::Ppi {
            let (lo, hi) = s.rays.iter().fold((f32::MAX, f32::MIN), |(lo, hi), r| {
                (lo.min(r.elevation), hi.max(r.elevation))
            });
            skipped.push(format!(
                "sweep {} ({}, fixed angle {:.1}°, elevation {lo:.1}–{hi:.1}°)",
                i + 1,
                if k == Kind::Rhi { "RHI" } else { "fixed beam" },
                s.fixed_angle
            ));
            continue;
        }
        let number =
            u8::try_from(sweeps.len() + 1).map_err(|_| anyhow::anyhow!("more than 255 sweeps"))?;
        let (sweep, packing) = sweep(s, number)?;
        for (f, p) in s.fields.iter().zip(&packing) {
            if coarsest.as_ref().is_none_or(|(step, _)| p.step > *step) {
                coarsest = Some((p.step, f.name.clone()));
            }
            let n = s.rays.len() * s.gates;
            let gone = f.values[..n].iter().filter(|x| !x.is_finite()).count();
            match counts.iter_mut().find(|c| c.0 == f.name) {
                Some(c) => {
                    c.1 += gone;
                    c.2 += n;
                }
                None => counts.push((f.name.clone(), gone, n)),
            }
        }
        if (s.gate_m - s.gate_m.round()).abs() > 0.01
            || (s.first_gate_m - s.first_gate_m.round()).abs() > 0.01
        {
            v.notes.push(format!(
                "Sweep {}: gate spacing {} m and first gate {} m are held to the whole metre ({} m, {} m).",
                i + 1,
                s.gate_m,
                s.first_gate_m,
                s.gate_m.round(),
                s.first_gate_m.round()
            ));
        }
        sweeps.push(sweep);
    }
    if sweeps.is_empty() {
        anyhow::bail!(
            "{NO_PLAN_POSITION}: {}. The map, timeline and volume views are plan-position (PPI); \
             an RHI sweep opens in the native RHI view, a vertically pointing one as time × height",
            if skipped.is_empty() {
                "the file holds no sweeps".to_string()
            } else {
                skipped.join("; ")
            }
        );
    }
    let track = crate::platform::summary(&v.sweeps, (v.lat, v.lon));
    if let Some(worst) = track.iter().map(|t| t.off_drawn_km).reduce(f64::max) {
        v.notes.push(format!(
            "Moving platform: every sweep is drawn from one position ({:.4}, {:.4}); the rays \
             were measured up to {worst:.2} km from it. Each sweep's track is listed with the \
             file's metadata.",
            v.lat, v.lon
        ));
        v.attributes.extend(crate::platform::lines(&track));
    }
    if !skipped.is_empty() {
        v.notes.push(format!(
            "Not drawn (plan-position views only): {}.",
            skipped.join("; ")
        ));
    }
    if let Some((step, name)) = coarsest {
        v.notes.push(format!(
            "Gate values are re-packed as 16-bit fixed point per field and sweep; the coarsest step \
             is {step:.4} ({name}), so a value read back is within {:.4} of the file's.",
            step / 2.0
        ));
    }
    for (name, gone, n) in counts {
        v.missing.push(format!(
            "{name}: {gone} of {n} gates missing → below threshold."
        ));
    }
    let end = records.iter().filter_map(|r| r.end).max();
    let code = site_code(&v.source_id);
    Ok(Decoded {
        scan: scan(code, v.lat, v.lon, v.height_m, sweeps),
        site_code: String::from_utf8_lossy(&code).to_string(),
        source_id: v.source_id,
        lat: v.lat,
        lon: v.lon,
        height_m: v.height_m,
        time: v.time,
        end,
        object: v.object,
        sweeps: records,
        attributes: v.attributes,
        missing: v.missing,
        notes: v.notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexrad_model::data::{DataMoment, MomentValue};

    fn rays(az: impl Fn(usize) -> f32, el: impl Fn(usize) -> f32, n: usize) -> Vec<Ray> {
        (0..n)
            .map(|i| Ray {
                time_ms: 1_700_000_000_000 + i as i64 * 100,
                azimuth: az(i),
                elevation: el(i),
            })
            .collect()
    }

    #[test]
    fn packing_round_trips_values_within_half_a_step_and_keeps_missing_missing() {
        let v = [-31.5f32, f32::NAN, 0.0, 12.34, 75.0, -0.01];
        let (raw, p) = pack(&v);
        assert!(p.step <= 0.01);
        for (i, &x) in v.iter().enumerate() {
            let code = u16::from_be_bytes([raw[2 * i], raw[2 * i + 1]]);
            if x.is_nan() {
                assert_eq!(code, 0);
            } else {
                assert!(code >= 2);
                let back = (code as f32 - p.offset) / p.scale;
                assert!((back - x).abs() <= p.step / 2.0 + 1e-4, "{x} → {back}");
            }
        }
        // A wide span still fits: the step coarsens rather than overflowing.
        let (_, wide) = pack(&[0.0, 1.0e6]);
        assert!(wide.step > 1.0 && 1.0e6 * wide.scale <= 65_533.0 + 1.0);
    }

    #[test]
    fn a_sweep_reads_back_its_values_azimuths_and_gate_geometry() {
        let n = 36;
        let s = PolarSweep {
            fixed_angle: 0.5,
            rays: rays(|i| (i as f32 * 10.0 + 355.0) % 360.0, |_| 0.48, n),
            gates: 3,
            first_gate_m: 1500.0,
            gate_m: 250.0,
            fields: vec![Field {
                slot: 0,
                name: "DBZ".into(),
                values: (0..n * 3)
                    .map(|k| if k % 7 == 0 { f32::NAN } else { k as f32 * 0.5 })
                    .collect(),
            }],
            positions: Vec::new(),
            mode: None,
        };
        assert_eq!(kind(&s.rays), Kind::Ppi);
        let (sw, _) = sweep(&s, 1).unwrap();
        let r = &sw.radials()[1];
        assert!((r.azimuth_angle_degrees() - 5.0).abs() < 1e-3);
        assert!((r.azimuth_spacing_degrees() - 10.0).abs() < 1e-3);
        let m = r.reflectivity().unwrap();
        assert_eq!(m.gate_count(), 3);
        assert!((m.first_gate_range_km() - 1.5).abs() < 1e-6);
        let vals = m.values();
        assert!(matches!(vals[0], MomentValue::Value(v) if (v - 1.5).abs() < 0.01));
        // Gate 7 (ray 2, gate 1) was missing.
        let m2 = sw.radials()[2].reflectivity().unwrap().values();
        assert!(matches!(m2[1], MomentValue::BelowThreshold));
        assert_eq!(record(&s).quantities, vec!["DBZ"]);
    }

    #[test]
    fn pointing_tells_ppi_from_rhi_from_a_stare() {
        assert_eq!(kind(&rays(|i| i as f32, |_| 1.0, 360)), Kind::Ppi);
        assert_eq!(kind(&rays(|_| 37.2, |i| i as f32 * 0.5, 180)), Kind::Rhi);
        assert_eq!(kind(&rays(|_| 0.0, |_| 90.0, 50)), Kind::Stare);
        // A sector PPI across north is still a PPI.
        assert_eq!(
            kind(&rays(|i| (350.0 + i as f32) % 360.0, |_| 2.0, 40)),
            Kind::Ppi
        );
    }

    #[test]
    fn names_map_to_slots_and_kdp_is_known_apart() {
        assert_eq!(
            slot_for(Some("equivalent_reflectivity_factor"), "x"),
            Some(0)
        );
        assert_eq!(slot_for(None, "reflectivity_horizontal"), Some(0));
        assert_eq!(slot_for(None, "VR"), Some(1));
        assert_eq!(slot_for(None, "NCP"), None);
        assert!(is_kdp(None, "KDP") && !is_kdp(None, "PHIDP"));
        assert_eq!(&site_code("xsapr-sgp"), b"XSAP");
        assert_eq!(&site_code("ab"), b"AB??");
    }
}

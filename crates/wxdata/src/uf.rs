//! Universal Format (UF) radar files: one record per ray, big-endian 16-bit words, with an
//! optional 2- or 4-byte Fortran record length around each record.
//!
//! The layout follows the format as LROSE documents it (`UfDoc.txt`) and as Py-ART's `uffile.py`
//! reads it: a 45-word mandatory header (position as degrees/minutes/seconds × 64, time, angles
//! × 64, sweep mode, the missing-data value), an optional header, a data header listing each
//! field's two-letter name and header offset, and per field a header (scale, first-gate range,
//! spacing, gate count…) followed by its gates. Offsets are 1-based word positions.

use crate::polar_build::{self, Field, PolarSweep, Ray, Volume};
use chrono::{DateTime, NaiveDate, Utc};

/// Whether a file starts like UF: `UF` at byte 0, 2 or 4.
pub fn sniff(head: &[u8]) -> bool {
    [0usize, 2, 4]
        .iter()
        .any(|&o| head.get(o..o + 2) == Some(b"UF"))
}

fn word(b: &[u8], at: usize) -> anyhow::Result<i16> {
    b.get(at..at + 2)
        .map(|w| i16::from_be_bytes([w[0], w[1]]))
        .ok_or_else(|| anyhow::anyhow!("UF record ends at byte {} before byte {at}", b.len()))
}

fn text(b: &[u8], at: usize, n: usize) -> String {
    b.get(at..at + n)
        .map(|s| {
            String::from_utf8_lossy(s)
                .trim_matches(['\0', ' '])
                .to_string()
        })
        .unwrap_or_default()
}

/// One field of one ray.
struct RayField {
    name: String,
    scale: f32,
    first_gate_m: f32,
    gate_m: f32,
    raw: Vec<i16>,
}

/// One ray (one UF record).
struct UfRay {
    sweep: i16,
    radar: String,
    site: String,
    lat: f64,
    lon: f64,
    height_m: f64,
    time: Option<DateTime<Utc>>,
    azimuth: f32,
    elevation: f32,
    mode: i16,
    fixed: f32,
    missing: i16,
    facility: String,
    fields: Vec<RayField>,
}

fn ray(r: &[u8]) -> anyhow::Result<UfRay> {
    let w = |i: usize| word(r, 2 * i);
    // Degrees, minutes and seconds × 64 (all carrying the sign for a southern or western value).
    let dms = |d: i16, m: i16, s: i16| d as f64 + (m as f64 + s as f64 / 64.0 / 60.0) / 60.0;
    let mut year = w(25)? as i32;
    if year < 1900 {
        year += 2000;
    }
    let (mo, day, h, mi, se) = (w(26)?, w(27)?, w(28)?, w(29)?, w(30)?);
    // Some writers spell midnight as 24:00:00.
    let time = NaiveDate::from_ymd_opt(year, mo as u32, day as u32)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|t| {
            t.and_utc() + chrono::Duration::seconds(h as i64 * 3600 + mi as i64 * 60 + se as i64)
        });
    let data_header = (w(4)? as usize).saturating_sub(1) * 2;
    let nfields = word(r, data_header + 4)?.max(0) as usize;
    let mut fields = Vec::with_capacity(nfields);
    for i in 0..nfields {
        let at = data_header + 6 + i * 4;
        let name = text(r, at, 2);
        let fh = (word(r, at + 2)? as usize).saturating_sub(1) * 2;
        let f = |k: usize| word(r, fh + 2 * k);
        let data = (f(0)? as usize).saturating_sub(1) * 2;
        let scale = f(1)? as f32;
        let first = f(2)? as f32 * 1000.0 + f(3)? as f32;
        let (spacing, n) = (f(4)? as f32, f(5)?.max(0) as usize);
        let raw = (0..n)
            .map(|g| word(r, data + 2 * g))
            .collect::<anyhow::Result<Vec<_>>>()?;
        fields.push(RayField {
            name,
            scale: if scale == 0.0 { 1.0 } else { scale },
            // UF gives the range to the first gate's near edge; the model wants its centre.
            first_gate_m: first + spacing / 2.0,
            gate_m: spacing,
            raw,
        });
    }
    Ok(UfRay {
        sweep: w(9)?,
        radar: text(r, 20, 8),
        site: text(r, 28, 8),
        lat: dms(w(18)?, w(19)?, w(20)?),
        lon: dms(w(21)?, w(22)?, w(23)?),
        height_m: w(24)? as f64,
        time,
        azimuth: w(32)? as f32 / 64.0,
        elevation: w(33)? as f32 / 64.0,
        mode: w(34)?,
        fixed: w(35)? as f32 / 64.0,
        missing: w(44)?,
        facility: text(r, 80, 8),
        fields,
    })
}

/// Split a file into records, with or without Fortran record-length padding.
fn records(b: &[u8]) -> anyhow::Result<Vec<&[u8]>> {
    let pad = [0usize, 2, 4]
        .into_iter()
        .find(|&o| b.get(o..o + 2) == Some(b"UF"))
        .ok_or_else(|| anyhow::anyhow!("no UF record at the start of the file"))?;
    let mut out = Vec::new();
    let mut at = 0;
    while at + pad + 4 <= b.len() {
        let start = at + pad;
        if &b[start..start + 2] != b"UF" {
            anyhow::bail!(
                "record {} at byte {start} does not start with “UF”",
                out.len() + 1
            );
        }
        let len = word(b, start + 2)?.max(0) as usize * 2;
        if len < 90 {
            anyhow::bail!(
                "record {} is {len} bytes, shorter than its header",
                out.len() + 1
            );
        }
        let rec = b.get(start..start + len).ok_or_else(|| {
            anyhow::anyhow!(
                "record {} needs {len} bytes from byte {start}; the file ends at {}",
                out.len() + 1,
                b.len()
            )
        })?;
        out.push(rec);
        at = start + len + pad;
    }
    Ok(out)
}

const MODES: [&str; 9] = [
    "calibration",
    "ppi",
    "coplane",
    "rhi",
    "vpt",
    "target",
    "manual",
    "idle",
    "ppi",
];

/// Decode a UF file.
pub fn read(bytes: &[u8]) -> anyhow::Result<Volume> {
    let rays = records(bytes)?
        .into_iter()
        .enumerate()
        .map(|(i, r)| ray(r).map_err(|e| anyhow::anyhow!("record {}: {e}", i + 1)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let first = rays.first().ok_or_else(|| anyhow::anyhow!("no rays"))?;
    let names: Vec<String> = first.fields.iter().map(|f| f.name.clone()).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let (chosen, dropped) = polar_build::choose(&refs);
    if chosen.is_empty() {
        anyhow::bail!(
            "no field HookEcho can draw; the file holds {}",
            names.join(", ")
        );
    }

    // Rays of one sweep share a sweep number; sweeps keep file order.
    let mut sweeps: Vec<(i16, Vec<&UfRay>)> = Vec::new();
    for r in &rays {
        match sweeps.last_mut() {
            Some((n, v)) if *n == r.sweep => v.push(r),
            _ => sweeps.push((r.sweep, vec![r])),
        }
    }
    let mut out = Vec::new();
    for (_, sr) in &sweeps {
        let f0 = &sr[0].fields[chosen[0].0];
        let gates = sr
            .iter()
            .flat_map(|r| r.fields.iter().map(|f| f.raw.len()))
            .max()
            .unwrap_or(0);
        let fields = chosen
            .iter()
            .map(|&(i, slot)| {
                let mut values = Vec::with_capacity(sr.len() * gates);
                for r in sr {
                    let f = r.fields.iter().find(|f| f.name == names[i]);
                    for g in 0..gates {
                        values.push(match f.and_then(|f| f.raw.get(g).map(|&v| (v, f.scale))) {
                            Some((v, s)) if v != r.missing => v as f32 / s,
                            _ => f32::NAN,
                        });
                    }
                }
                Field {
                    slot,
                    name: names[i].clone(),
                    values,
                }
            })
            .collect();
        out.push(PolarSweep {
            fixed_angle: sr[0].fixed,
            rays: sr
                .iter()
                .map(|r| Ray {
                    time_ms: r.time.map(|t| t.timestamp_millis()).unwrap_or(0),
                    azimuth: r.azimuth,
                    elevation: r.elevation,
                })
                .collect(),
            gates,
            first_gate_m: f0.first_gate_m,
            gate_m: f0.gate_m,
            fields,
            positions: Vec::new(),
            mode: MODES.get(sr[0].mode.max(0) as usize).map(|m| m.to_string()),
        });
    }

    let time = rays
        .iter()
        .filter_map(|r| r.time)
        .min()
        .ok_or_else(|| anyhow::anyhow!("no ray carries a valid date"))?;
    let source_id = [first.radar.as_str(), first.site.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" / ");
    let mut attributes = vec![
        ("Radar name".to_string(), first.radar.clone()),
        ("Site name".to_string(), first.site.clone()),
        ("Generating facility".to_string(), first.facility.clone()),
        ("Records (rays)".to_string(), rays.len().to_string()),
        ("Fields".to_string(), names.join(", ")),
        (
            "Sweep modes".to_string(),
            out.iter()
                .map(|s| s.mode.clone().unwrap_or_else(|| "unknown".into()))
                .collect::<Vec<_>>()
                .join(", "),
        ),
    ];
    for f in &first.fields {
        attributes.push((
            format!("Field {}", f.name),
            format!(
                "scale {} · first gate centre {} m · spacing {} m · {} gates",
                f.scale,
                f.first_gate_m,
                f.gate_m,
                f.raw.len()
            ),
        ));
    }
    let mut notes = Vec::new();
    if !dropped.is_empty() {
        notes.push(format!(
            "Not drawn (no matching display slot, or a second field for one): {}.",
            dropped.join(", ")
        ));
    }
    notes.push("UF stores whole seconds per ray; ray times are to the second.".into());
    Ok(Volume {
        source_id: if source_id.is_empty() {
            "UF".into()
        } else {
            source_id
        },
        lat: first.lat,
        lon: first.lon,
        height_m: first.height_m,
        time,
        object: "UF".into(),
        sweeps: out,
        attributes,
        missing: vec![format!(
            "Missing-data value {} → below threshold (UF has one missing state).",
            first.missing
        )],
        notes,
    })
}

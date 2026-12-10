//! Reading CF/Radial files — version 1.x (one `time × range` array per field, sweeps as ray
//! index ranges) and version 2 (one group per sweep) — in either NetCDF container.
//!
//! What a file says is kept as written: its global attributes (including `history`, the
//! processing record CF/Radial asks writers to keep), each field's units and standard name, the
//! sweep modes and fixed angles, and the fill convention. What the app's plan-position model
//! changes is listed in the notes; see [`crate::polar_build`].

use crate::ncread::{text, Nc};
use crate::polar_build::{self, Field, PolarSweep, Ray, Volume};
use chrono::{DateTime, NaiveDateTime, Utc};
use hdf5lite::Value;

/// Whether an open NetCDF file is CF/Radial: by its `Conventions`, or by the variables only
/// CF/Radial has (some writers leave `Conventions` as just `CF-1.x`).
pub fn is_cfradial(nc: &Nc) -> bool {
    let conv = nc
        .global_text("Conventions")
        .unwrap_or_default()
        .to_ascii_lowercase();
    conv.contains("radial") || nc.has("sweep_start_ray_index") || !sweep_groups(nc).is_empty()
}

/// CF/Radial 2 sweep groups: root children holding an `azimuth` variable, in name order.
fn sweep_groups(nc: &Nc) -> Vec<String> {
    let Nc::Hdf(f) = nc else { return Vec::new() };
    if f.dataset("azimuth").is_ok() {
        return Vec::new();
    }
    f.children("")
        .unwrap_or_default()
        .into_iter()
        .filter(|g| f.dataset(&format!("{g}/azimuth")).is_ok())
        .collect()
}

/// Parse a CF time `units` string: `seconds since 2011-05-20T10:54:16Z` and its variants.
pub fn time_base(units: &str) -> Option<(f64, DateTime<Utc>)> {
    let (unit, since) = units.split_once(" since ")?;
    let per = match unit.trim().to_ascii_lowercase().as_str() {
        "seconds" | "second" | "secs" | "sec" | "s" => 1.0,
        "milliseconds" | "millisecond" | "ms" => 1e-3,
        "minutes" | "minute" | "min" => 60.0,
        "hours" | "hour" | "h" => 3600.0,
        "days" | "day" | "d" => 86_400.0,
        _ => return None,
    };
    Some((per, parse_time(since)?))
}

/// An ISO-8601-ish time as CF/Radial files write it (`T` or space, optional `Z`, optional
/// fraction, or a bare date).
pub fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    let s = s
        .trim()
        .trim_end_matches("UTC")
        .trim()
        .trim_end_matches('Z');
    if let Ok(t) = DateTime::parse_from_rfc3339(&format!("{s}Z")) {
        return Some(t.with_timezone(&Utc));
    }
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ] {
        if let Ok(t) = NaiveDateTime::parse_from_str(s, f) {
            return Some(t.and_utc());
        }
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|t| t.and_utc())
}

fn attr_text(nc: &Nc, var: &str, key: &str) -> Option<String> {
    nc.attrs(var).get(key).map(text)
}

/// Read a CF/Radial file into a [`Volume`].
pub fn read(nc: &Nc) -> anyhow::Result<Volume> {
    let groups = sweep_groups(nc);
    let version = if groups.is_empty() { "1" } else { "2" };
    let mut attributes: Vec<(String, String)> = vec![
        ("Container".into(), nc.container().into()),
        (
            "CF/Radial layout".into(),
            format!("version {version} (as read)"),
        ),
    ];
    for (k, v) in nc.globals() {
        let mut t = text(&v);
        if t.len() > 400 {
            t.truncate(400);
            t.push('…');
        }
        attributes.push((k, t));
    }

    // Position: a scalar for a fixed radar, one per ray for a moving platform.
    let lat = nc.f64s("latitude")?;
    let lon = nc.f64s("longitude")?;
    let alt = nc.f64s("altitude").unwrap_or_default();
    let mut notes = Vec::new();
    let first = |v: &[f64]| v.iter().copied().find(|x| x.is_finite());
    let (la, lo) = (
        first(&lat).ok_or_else(|| anyhow::anyhow!("no latitude"))?,
        first(&lon).ok_or_else(|| anyhow::anyhow!("no longitude"))?,
    );
    if lat.len() > 1 || lon.len() > 1 {
        let spread = |v: &[f64]| {
            let f: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
            f.iter().cloned().fold(f64::MIN, f64::max) - f.iter().cloned().fold(f64::MAX, f64::min)
        };
        let km = (spread(&lat) * 111.0).hypot(spread(&lon) * 111.0 * la.to_radians().cos());
        notes.push(format!(
            "Moving platform: the position is recorded per ray and moves {km:.2} km over the \
             volume; every gate is drawn from the first ray's position ({la:.4}, {lo:.4})."
        ));
    }
    let height = first(&alt).unwrap_or(0.0);
    // Per-ray positions go with each sweep when there is one per ray (altitude may be scalar).
    let moving = lat.len() > 1 && lat.len() == lon.len();
    let alt: Vec<f64> = if alt.len() == lat.len() {
        alt
    } else {
        vec![height; lat.len()]
    };

    let mut sweeps = Vec::new();
    let mut fields_seen: Vec<String> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    if groups.is_empty() {
        let (base_per, base) = time_units(nc, "time")?;
        let t = nc.f64s("time")?;
        let az = nc.f64s("azimuth")?;
        let el = nc.f64s("elevation")?;
        let range = nc.f64s("range")?;
        let starts = nc.f64s("sweep_start_ray_index")?;
        let ends = nc.f64s("sweep_end_ray_index")?;
        let fixed = nc.f64s("fixed_angle").unwrap_or_default();
        let modes = nc.strings("sweep_mode").unwrap_or_default();
        let fields = fields(nc, "", t.len(), range.len(), &mut dropped, &mut attributes)?;
        let ragged = ragged(nc, t.len())?;
        for (i, (&s, &e)) in starts.iter().zip(&ends).enumerate() {
            let (s, e) = (s as usize, e as usize);
            if e < s || e >= t.len() {
                anyhow::bail!("sweep {}: rays {s}–{e} of {}", i + 1, t.len());
            }
            sweeps.push(build(
                &(s..=e).collect::<Vec<_>>(),
                &t,
                (base_per, base),
                &az,
                &el,
                &range,
                fixed.get(i).copied(),
                modes.get(i).map(String::as_str),
                &fields,
                ragged.as_ref(),
                &mut fields_seen,
                moving.then_some((&lat[..], &lon[..], &alt[..])),
            )?);
        }
    } else {
        for g in &groups {
            let p = format!("{g}/");
            let (base_per, base) = time_units(nc, &format!("{p}time"))?;
            let t = nc.f64s(&format!("{p}time"))?;
            let range = nc.f64s(&format!("{p}range"))?;
            let fields = fields(nc, &p, t.len(), range.len(), &mut dropped, &mut attributes)?;
            sweeps.push(build(
                &(0..t.len()).collect::<Vec<_>>(),
                &t,
                (base_per, base),
                &nc.f64s(&format!("{p}azimuth"))?,
                &nc.f64s(&format!("{p}elevation"))?,
                &range,
                nc.f64s(&format!("{p}fixed_angle"))
                    .ok()
                    .and_then(|v| v.first().copied()),
                nc.strings(&format!("{p}sweep_mode"))
                    .ok()
                    .and_then(|v| v.into_iter().next())
                    .as_deref(),
                &fields,
                None,
                &mut fields_seen,
                None,
            )?);
        }
    }
    if sweeps.is_empty() {
        anyhow::bail!("the file lists no sweeps");
    }
    if fields_seen.is_empty() {
        anyhow::bail!(
            "no field HookEcho can draw (reflectivity, velocity, width, ZDR, PHIDP/KDP, RHOHV){}",
            if dropped.is_empty() {
                String::new()
            } else {
                format!("; the file holds {}", dropped.join(", "))
            }
        );
    }
    if !dropped.is_empty() {
        notes.push(format!(
            "Not drawn (no matching display slot): {}.",
            dropped.join(", ")
        ));
    }

    let time = nc
        .global_text("time_coverage_start")
        .or_else(|| {
            nc.strings("time_coverage_start")
                .ok()
                .and_then(|v| v.into_iter().next())
        })
        .as_deref()
        .and_then(parse_time)
        .or_else(|| {
            sweeps
                .iter()
                .flat_map(|s| s.rays.iter().map(|r| r.time_ms))
                .min()
                .and_then(DateTime::<Utc>::from_timestamp_millis)
        })
        .ok_or_else(|| anyhow::anyhow!("no volume time"))?;
    let source_id = nc
        .global_text("instrument_name")
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            nc.strings("instrument_name")
                .ok()
                .and_then(|v| v.into_iter().next())
        })
        .or_else(|| nc.global_text("site_name"))
        .unwrap_or_else(|| "CFRAD".into());
    Ok(Volume {
        source_id,
        lat: la,
        lon: lo,
        height_m: height,
        time,
        object: format!("CF/Radial {version}"),
        sweeps,
        attributes,
        missing: vec![
            "_FillValue / missing_value gates → below threshold. CF/Radial has one missing \
             state, so “no echo” and “not measured” are not told apart."
                .into(),
        ],
        notes,
    })
}

fn time_units(nc: &Nc, var: &str) -> anyhow::Result<(f64, DateTime<Utc>)> {
    let units = attr_text(nc, var, "units").unwrap_or_default();
    time_base(&units)
        .ok_or_else(|| anyhow::anyhow!("{var}: time units {units:?} are not “<unit> since <time>”"))
}

/// A drawable field: its slot, name and values.
struct Source {
    slot: usize,
    name: String,
    values: Vec<f64>,
}

/// The fields of a (group of a) file worth drawing, one per slot: the first in file order, with
/// a real PHIDP preferred to KDP in the phase slot. Others are named in `dropped`.
fn fields(
    nc: &Nc,
    prefix: &str,
    rays: usize,
    gates: usize,
    dropped: &mut Vec<String>,
    attributes: &mut Vec<(String, String)>,
) -> anyhow::Result<Vec<Source>> {
    let points = nc
        .f64s("ray_n_gates")
        .ok()
        .map(|v| v.iter().sum::<f64>() as usize);
    let mut chosen: Vec<(usize, bool, String)> = Vec::new();
    for name in nc.variables(prefix) {
        let path = format!("{prefix}{name}");
        let Some(shape) = nc.shape(&path) else {
            continue;
        };
        let is_field =
            shape == [rays, gates] || (points.is_some_and(|p| shape == [p]) && shape != [rays]);
        if !is_field || matches!(name.as_str(), "azimuth" | "elevation" | "time" | "range") {
            continue;
        }
        let a = nc.attrs(&path);
        let std = a
            .get("standard_name")
            .and_then(Value::as_str)
            .map(str::to_string);
        if !dropped.contains(&name) && !chosen.iter().any(|c| c.2 == name) {
            attributes.push((
                format!("Field {name}"),
                [
                    a.get("units").map(|u| format!("units {}", text(u))),
                    std.clone().map(|s| format!("standard_name {s}")),
                    a.get("long_name").map(text),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            ));
        }
        match polar_build::slot_for(std.as_deref(), &name) {
            Some(slot) => {
                let kdp = polar_build::is_kdp(std.as_deref(), &name);
                match chosen.iter().position(|c| c.0 == slot) {
                    None => chosen.push((slot, kdp, name)),
                    // A PHIDP displaces a KDP that got there first.
                    Some(i) if chosen[i].1 && !kdp => {
                        let old = std::mem::replace(&mut chosen[i], (slot, kdp, name));
                        if !dropped.contains(&old.2) {
                            dropped.push(old.2);
                        }
                    }
                    Some(_) => {
                        if !dropped.contains(&name) {
                            dropped.push(name)
                        }
                    }
                }
            }
            None => {
                if !dropped.contains(&name) {
                    dropped.push(name)
                }
            }
        }
    }
    chosen
        .into_iter()
        .map(|(slot, _, name)| {
            Ok(Source {
                slot,
                values: nc.f64s(&format!("{prefix}{name}"))?,
                name,
            })
        })
        .collect()
}

/// For a CF/Radial 1 file with `n_gates_vary`, each ray's start in the packed `n_points` arrays
/// and its gate count.
fn ragged(nc: &Nc, rays: usize) -> anyhow::Result<Option<Vec<(usize, usize)>>> {
    if !nc.has("ray_n_gates") {
        return Ok(None);
    }
    let n = nc.f64s("ray_n_gates")?;
    let s = nc.f64s("ray_start_index")?;
    if n.len() != rays || s.len() != rays {
        anyhow::bail!("ray_n_gates/ray_start_index do not have one entry per ray");
    }
    Ok(Some(
        s.iter()
            .zip(&n)
            .map(|(&s, &n)| (s as usize, n as usize))
            .collect(),
    ))
}

#[allow(clippy::too_many_arguments)]
fn build(
    rays: &[usize],
    t: &[f64],
    (per, base): (f64, DateTime<Utc>),
    az: &[f64],
    el: &[f64],
    range: &[f64],
    fixed: Option<f64>,
    mode: Option<&str>,
    fields: &[Source],
    ragged: Option<&Vec<(usize, usize)>>,
    seen: &mut Vec<String>,
    platform: Option<(&[f64], &[f64], &[f64])>,
) -> anyhow::Result<PolarSweep> {
    let gates = range.len();
    if gates == 0 {
        anyhow::bail!("no range gates");
    }
    let gate_m = if gates > 1 {
        ((range[gates - 1] - range[0]) / (gates - 1) as f64) as f32
    } else {
        1.0
    };
    let base_ms = base.timestamp_millis();
    let mut out_rays = Vec::with_capacity(rays.len());
    let mut positions = Vec::new();
    let mut kept = Vec::with_capacity(rays.len());
    for &i in rays {
        let (Some(&a), Some(&e)) = (az.get(i), el.get(i)) else {
            anyhow::bail!("ray {i} has no pointing");
        };
        if !(a.is_finite() && e.is_finite()) {
            continue;
        }
        let dt = t.get(i).copied().filter(|x| x.is_finite()).unwrap_or(0.0);
        out_rays.push(Ray {
            time_ms: base_ms + (dt * per * 1000.0).round() as i64,
            azimuth: a as f32,
            elevation: e as f32,
        });
        if let Some((la, lo, al)) = platform {
            positions.push((
                la.get(i).copied().unwrap_or(f64::NAN),
                lo.get(i).copied().unwrap_or(f64::NAN),
                al.get(i).copied().unwrap_or(0.0),
            ));
        }
        kept.push(i);
    }
    let mut out_fields = Vec::new();
    for f in fields {
        let mut v = Vec::with_capacity(kept.len() * gates);
        for &i in &kept {
            let (start, n) = match ragged {
                Some(r) => r[i],
                None => (i * gates, gates),
            };
            for g in 0..gates {
                let x = if g < n {
                    f.values.get(start + g).copied()
                } else {
                    None
                };
                v.push(x.unwrap_or(f64::NAN) as f32);
            }
        }
        if !seen.contains(&f.name) {
            seen.push(f.name.clone());
        }
        out_fields.push(Field {
            slot: f.slot,
            name: f.name.clone(),
            values: v,
        });
    }
    Ok(PolarSweep {
        fixed_angle: fixed.unwrap_or_else(|| out_rays.first().map_or(0.0, |r| r.elevation as f64))
            as f32,
        rays: out_rays,
        gates,
        first_gate_m: range[0] as f32,
        gate_m,
        fields: out_fields,
        positions,
        mode: mode.map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_units_in_the_spellings_files_use() {
        let (per, t) = time_base("seconds since 2011-05-20T10:54:16Z").unwrap();
        assert_eq!(per, 1.0);
        assert_eq!(t.to_rfc3339(), "2011-05-20T10:54:16+00:00");
        assert!(time_base("seconds since 2011-05-20 10:54:16.5 UTC").is_some());
        assert!(time_base("days since 1970-01-01").is_some());
        assert!(time_base("furlongs since 2011-05-20").is_none());
        assert!(time_base("seconds").is_none());
    }
}

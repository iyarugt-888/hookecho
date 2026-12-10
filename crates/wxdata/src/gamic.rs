//! GAMIC HDF5 volumes (MURAN / ENIGMA software): `/where` (position), `/what` (date), and one
//! `/scanN` group per sweep with its settings in `/scanN/how` and one `/scanN/moment_K` dataset
//! per moment.
//!
//! The layout follows the format as wradlib's GAMIC reader and xradar's GAMIC backend read it:
//!
//! * `/scanN/how`: `elevation` (PPI) or `azimuth` (RHI), `scan_type`, `ray_count`, `bin_count`,
//!   `range_step` × `range_samples` (gate spacing, m), `timestamp` (ISO time of the sweep),
//!   `angle_step`;
//! * `/scanN/moment_K` (`ray_count × bin_count` codes) with attributes `moment` (`Z`, `UZ`, `V`,
//!   `W`, `ZDR`, `PHIDP`, `RHOHV`, `KDP`…), `format` (`UV8`, `UV16`, `F`), `dyn_range_min` and
//!   `dyn_range_max`; a code of 0 is no data, otherwise
//!   `value = min + (code − 1) · (max − min) / (2^bits − 2)`.
//!
//! GAMIC keeps each ray's measured angles and time in `/scanN/ray_header`, a compound dataset
//! this build's HDF5 reader does not read: rays are placed evenly from 0° (or the scan's
//! `azi_start`/`ele_start` when given) by `angle_step`, and every ray takes the sweep's time.
//! Both are stated in the notes. Read from those descriptions without a real file to prove it.

use crate::polar_build::{self, Field, PolarSweep, Ray, Volume};
use chrono::{DateTime, Utc};
use hdf5lite::Value;
use std::collections::HashMap;

/// What the reader needs from an HDF5 file.
pub trait Source {
    fn attrs(&self, path: &str) -> HashMap<String, Value>;
    fn children(&self, path: &str) -> Vec<String>;
    fn read(&self, path: &str) -> anyhow::Result<Vec<f64>>;
    fn shape(&self, path: &str) -> Option<Vec<usize>>;
}

impl Source for hdf5lite::File {
    fn attrs(&self, path: &str) -> HashMap<String, Value> {
        self.attributes(path).unwrap_or_default()
    }
    fn children(&self, path: &str) -> Vec<String> {
        hdf5lite::File::children(self, path).unwrap_or_default()
    }
    fn read(&self, path: &str) -> anyhow::Result<Vec<f64>> {
        // hdf5lite turns `_FillValue` into NaN; GAMIC codes have no fill value, so raw codes
        // come back as written.
        self.read_f64(path)
            .map_err(|e| anyhow::anyhow!("{path}: {e}"))
    }
    fn shape(&self, path: &str) -> Option<Vec<usize>> {
        self.dataset(path)
            .ok()
            .map(|d| d.dims.iter().map(|&n| n as usize).collect())
    }
}

/// Whether an HDF5 file is laid out as GAMIC: a `scan0` group holding a `moment_0`.
pub fn is_gamic(f: &dyn Source) -> bool {
    f.children("").iter().any(|c| c == "scan0")
        && f.children("scan0").iter().any(|c| c.starts_with("moment_"))
}

fn num(a: &HashMap<String, Value>, k: &str) -> Option<f64> {
    a.get(k).and_then(Value::as_f64)
}

fn txt(a: &HashMap<String, Value>, k: &str) -> Option<String> {
    a.get(k)
        .and_then(|v| v.as_str())
        .map(|s| s.trim_end_matches('\0').trim().to_string())
}

fn when(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim().trim_end_matches('Z');
    for f in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S%.f",
    ] {
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s, f) {
            return Some(t.and_utc());
        }
    }
    None
}

/// The display name HookEcho's slots know for a GAMIC moment.
fn moment_name(m: &str) -> String {
    match m {
        "Z" | "UZ" | "Zh" | "UZh" => "DBZ".into(),
        "V" | "UV" | "Vh" | "UVh" => "VEL".into(),
        "W" | "UW" | "Wh" | "UWh" => "WIDTH".into(),
        "ZDR" | "UZDR" => "ZDR".into(),
        "PHIDP" | "UPHIDP" => "PHIDP".into(),
        "KDP" | "UKDP" => "KDP".into(),
        "RHOHV" | "URHOHV" => "RHOHV".into(),
        other => other.to_string(),
    }
}

/// Decode a GAMIC volume.
pub fn read(f: &dyn Source) -> anyhow::Result<Volume> {
    let wh = f.attrs("where");
    let lat = num(&wh, "lat").ok_or_else(|| anyhow::anyhow!("no /where lat"))?;
    let lon = num(&wh, "lon").ok_or_else(|| anyhow::anyhow!("no /where lon"))?;
    let height = num(&wh, "height").unwrap_or(0.0);
    let what = f.attrs("what");
    let file_time = txt(&what, "date").and_then(|d| when(&d));

    let mut scans: Vec<(usize, String)> = f
        .children("")
        .into_iter()
        .filter_map(|c| c.strip_prefix("scan")?.parse().ok().map(|n| (n, c.clone())))
        .collect();
    scans.sort();
    if scans.is_empty() {
        anyhow::bail!("no scanN groups");
    }
    let mut sweeps = Vec::new();
    let mut fields_seen: Vec<String> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    let mut attributes: Vec<(String, String)> = Vec::new();
    for (k, v) in what.iter().chain(f.attrs("how").iter()) {
        attributes.push((k.clone(), crate::ncread::text(v)));
    }
    attributes.sort();
    for (_, scan) in &scans {
        let how = f.attrs(&format!("{scan}/how"));
        let rhi = txt(&how, "scan_type").is_some_and(|t| t.eq_ignore_ascii_case("RHI"));
        let moments: Vec<String> = {
            let mut m: Vec<String> = f
                .children(scan)
                .into_iter()
                .filter(|c| c.starts_with("moment_"))
                .collect();
            m.sort_by_key(|c| c[7..].parse::<usize>().unwrap_or(usize::MAX));
            m
        };
        let first = moments
            .first()
            .ok_or_else(|| anyhow::anyhow!("{scan} holds no moment"))?;
        let shape = f
            .shape(&format!("{scan}/{first}"))
            .filter(|s| s.len() == 2)
            .ok_or_else(|| anyhow::anyhow!("{scan}/{first} is not rays × bins"))?;
        let (rays, bins) = (shape[0], shape[1]);
        let step =
            num(&how, "range_step").unwrap_or(0.0) * num(&how, "range_samples").unwrap_or(1.0);
        if step.is_nan() || step <= 0.0 {
            anyhow::bail!("{scan}: no range_step");
        }
        let fixed = if rhi {
            num(&how, "azimuth")
        } else {
            num(&how, "elevation")
        }
        .unwrap_or(0.0) as f32;
        let angle_step = num(&how, "angle_step")
            .filter(|s| *s > 0.0)
            .unwrap_or(if rhi { 90.0 } else { 360.0 } / rays.max(1) as f64);
        let start = num(&how, if rhi { "ele_start" } else { "azi_start" }).unwrap_or(0.0);
        let time = txt(&how, "timestamp").and_then(|t| when(&t)).or(file_time);

        let mut fields = Vec::new();
        let mut names = Vec::new();
        for m in &moments {
            let a = f.attrs(&format!("{scan}/{m}"));
            let name = moment_name(&txt(&a, "moment").unwrap_or_else(|| m.clone()));
            names.push((m.clone(), name, a));
        }
        let refs: Vec<&str> = names.iter().map(|n| n.1.as_str()).collect();
        let (chosen, drop) = polar_build::choose(&refs);
        for d in drop {
            if !dropped.contains(&d) {
                dropped.push(d);
            }
        }
        for (i, slot) in chosen {
            let (m, name, a) = &names[i];
            let raw = f.read(&format!("{scan}/{m}"))?;
            if raw.len() < rays * bins {
                anyhow::bail!("{scan}/{m} holds {} values, not {rays} × {bins}", raw.len());
            }
            let fmt = txt(a, "format").unwrap_or_else(|| "UV8".into());
            let values: Vec<f32> = if let Some(bits) = fmt.strip_prefix("UV") {
                let bits: i32 = bits.parse().unwrap_or(8);
                let lo = num(a, "dyn_range_min").unwrap_or(0.0);
                let hi = num(a, "dyn_range_max").unwrap_or(0.0);
                let div = 2f64.powi(bits) - 2.0;
                raw.iter()
                    .take(rays * bins)
                    .map(|&c| {
                        if c == 0.0 || !c.is_finite() {
                            f32::NAN
                        } else {
                            (lo + (c - 1.0) * (hi - lo) / div) as f32
                        }
                    })
                    .collect()
            } else {
                raw.iter()
                    .take(rays * bins)
                    .map(|&v| if v.is_finite() { v as f32 } else { f32::NAN })
                    .collect()
            };
            if !fields_seen.contains(name) {
                fields_seen.push(name.clone());
            }
            attributes.push((
                format!("{scan}/{m}"),
                format!(
                    "{} · format {fmt} · {}..{} {}",
                    txt(a, "moment").unwrap_or_default(),
                    num(a, "dyn_range_min").unwrap_or(f64::NAN),
                    num(a, "dyn_range_max").unwrap_or(f64::NAN),
                    txt(a, "unit").unwrap_or_default()
                ),
            ));
            fields.push(Field {
                slot,
                name: name.clone(),
                values,
            });
        }
        if fields.is_empty() {
            continue;
        }
        let rays_v = (0..rays)
            .map(|r| {
                let a = (start + (r as f64 + 0.5) * angle_step) as f32;
                Ray {
                    time_ms: time.map(|t| t.timestamp_millis()).unwrap_or(0),
                    azimuth: if rhi { fixed } else { a.rem_euclid(360.0) },
                    elevation: if rhi { a } else { fixed },
                }
            })
            .collect();
        attributes.push((
            format!("{scan}/how"),
            format!(
                "{} {fixed}° · {rays} rays × {bins} bins of {step} m · angle step {angle_step}° · {}",
                if rhi { "RHI at azimuth" } else { "PPI at" },
                txt(&how, "timestamp").unwrap_or_default()
            ),
        ));
        sweeps.push(PolarSweep {
            fixed_angle: fixed,
            rays: rays_v,
            gates: bins,
            first_gate_m: (step / 2.0) as f32,
            gate_m: step as f32,
            fields,
            positions: Vec::new(),
            mode: Some(if rhi { "rhi" } else { "ppi" }.into()),
        });
    }
    if sweeps.is_empty() {
        anyhow::bail!("no moment HookEcho can draw in any scan");
    }
    let time = sweeps
        .iter()
        .flat_map(|s| s.rays.first())
        .map(|r| r.time_ms)
        .filter(|&t| t != 0)
        .min()
        .and_then(DateTime::from_timestamp_millis)
        .or(file_time)
        .ok_or_else(|| anyhow::anyhow!("no scan timestamp and no /what date"))?;
    let mut notes = vec![
        "Ray angles are placed evenly by the scan's angle_step and every ray takes the scan's \
         time: GAMIC keeps the measured ones in ray_header, a compound dataset this build does \
         not read."
            .to_string(),
        "Read from the GAMIC descriptions (wradlib, xradar); no real GAMIC file has been checked \
         against this reader yet."
            .to_string(),
    ];
    if !dropped.is_empty() {
        notes.push(format!(
            "Not drawn (no matching display slot, or a second field for one): {}.",
            dropped.join(", ")
        ));
    }
    let source_id = txt(&wh, "site_name")
        .or_else(|| txt(&f.attrs("how"), "host_name"))
        .unwrap_or_else(|| "GAMIC".into());
    Ok(Volume {
        source_id,
        lat,
        lon,
        height_m: height,
        time,
        object: txt(&what, "object").unwrap_or_else(|| "PVOL".into()),
        sweeps,
        attributes,
        missing: vec!["Code 0 → below threshold (no data).".into()],
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An in-memory GAMIC layout.
    #[derive(Default)]
    struct Mem {
        attrs: HashMap<String, HashMap<String, Value>>,
        data: HashMap<String, (Vec<usize>, Vec<f64>)>,
    }

    impl Source for Mem {
        fn attrs(&self, path: &str) -> HashMap<String, Value> {
            self.attrs.get(path).cloned().unwrap_or_default()
        }
        fn children(&self, path: &str) -> Vec<String> {
            let prefix = if path.is_empty() {
                String::new()
            } else {
                format!("{path}/")
            };
            let mut out: Vec<String> = self
                .attrs
                .keys()
                .chain(self.data.keys())
                .filter_map(|k| k.strip_prefix(&prefix))
                .filter(|k| !k.is_empty())
                .map(|k| k.split('/').next().unwrap_or_default().to_string())
                .collect();
            out.sort();
            out.dedup();
            out
        }
        fn read(&self, path: &str) -> anyhow::Result<Vec<f64>> {
            self.data
                .get(path)
                .map(|d| d.1.clone())
                .ok_or_else(|| anyhow::anyhow!("no {path}"))
        }
        fn shape(&self, path: &str) -> Option<Vec<usize>> {
            self.data.get(path).map(|d| d.0.clone())
        }
    }

    fn put(m: &mut Mem, path: &str, kv: &[(&str, Value)]) {
        m.attrs.insert(
            path.into(),
            kv.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        );
    }

    fn s(v: &str) -> Value {
        Value::Str(v.into())
    }
    fn n(v: f64) -> Value {
        Value::Num(v)
    }

    /// Two PPI scans, 360 rays × 100 bins of 150 m: Z in UV8 over −32..95.5 and V in UV16.
    fn volume(scan_type: &str) -> Mem {
        let mut m = Mem::default();
        put(
            &mut m,
            "where",
            &[("lat", n(50.1)), ("lon", n(7.2)), ("height", n(310.0))],
        );
        put(
            &mut m,
            "what",
            &[("date", s("2026-12-10T02:00:00Z")), ("object", s("PVOL"))],
        );
        put(&mut m, "how", &[("host_name", s("TESTGAMIC"))]);
        for (k, el) in [(0usize, 0.5), (1, 1.5)] {
            let scan = format!("scan{k}");
            put(
                &mut m,
                &format!("{scan}/how"),
                &[
                    ("elevation", n(el)),
                    ("azimuth", n(270.0)),
                    ("scan_type", s(scan_type)),
                    ("range_step", n(75.0)),
                    ("range_samples", n(2.0)),
                    ("angle_step", n(1.0)),
                    (
                        "timestamp",
                        s(&format!("2026-12-10T02:00:{:02}.000Z", k * 20)),
                    ),
                ],
            );
            put(
                &mut m,
                &format!("{scan}/moment_0"),
                &[
                    ("moment", s("Z")),
                    ("format", s("UV8")),
                    ("dyn_range_min", n(-32.0)),
                    ("dyn_range_max", n(95.5)),
                    ("unit", s("dBZ")),
                ],
            );
            put(
                &mut m,
                &format!("{scan}/moment_1"),
                &[
                    ("moment", s("V")),
                    ("format", s("UV16")),
                    ("dyn_range_min", n(-50.0)),
                    ("dyn_range_max", n(50.0)),
                ],
            );
            let z: Vec<f64> = (0..36_000)
                .map(|i| {
                    if i % 100 == 9 {
                        0.0
                    } else {
                        (i % 254 + 1) as f64
                    }
                })
                .collect();
            let v: Vec<f64> = (0..36_000).map(|i| (i % 65534 + 1) as f64).collect();
            m.data
                .insert(format!("{scan}/moment_0"), (vec![360, 100], z));
            m.data
                .insert(format!("{scan}/moment_1"), (vec![360, 100], v));
        }
        m
    }

    #[test]
    fn a_gamic_volume_reads_its_scans_moments_and_place() {
        let m = volume("PPI");
        assert!(is_gamic(&m));
        let v = read(&m).unwrap();
        assert_eq!(v.source_id, "TESTGAMIC");
        assert_eq!((v.lat, v.lon, v.height_m), (50.1, 7.2, 310.0));
        assert_eq!(v.sweeps.len(), 2);
        let sw = &v.sweeps[1];
        assert_eq!(
            (sw.fixed_angle, sw.gate_m, sw.first_gate_m),
            (1.5, 150.0, 75.0)
        );
        assert_eq!(sw.rays[10].azimuth, 10.5);
        assert_eq!(sw.rays[0].time_ms - v.sweeps[0].rays[0].time_ms, 20_000);
        let z = sw.fields.iter().find(|f| f.name == "DBZ").unwrap();
        // Code 6 (i = 5): −32 + 5 · 127.5 / 254.
        assert!((z.values[5] - (-32.0 + 5.0 * 127.5 / 254.0)).abs() < 1e-4);
        assert!(z.values[9].is_nan());
        let vel = sw.fields.iter().find(|f| f.name == "VEL").unwrap();
        assert_eq!(vel.slot, 1);
        assert!((vel.values[0] - -50.0).abs() < 1e-4);
        assert!(v.notes[0].contains("ray_header"));
    }

    #[test]
    fn an_rhi_scan_holds_its_azimuth_and_tilts() {
        let v = read(&volume("RHI")).unwrap();
        let sw = &v.sweeps[0];
        assert_eq!(sw.fixed_angle, 270.0);
        assert_eq!(sw.rays[3].azimuth, 270.0);
        assert_eq!(sw.rays[3].elevation, 3.5);
        assert_eq!(polar_build::sweep_kind(sw), polar_build::Kind::Rhi);
    }

    #[test]
    fn a_layout_that_is_not_gamic_is_not_taken_for_it() {
        let mut m = Mem::default();
        put(&mut m, "dataset1/what", &[("product", s("SCAN"))]);
        assert!(!is_gamic(&m));
        let mut m = volume("PPI");
        m.data.remove("scan0/moment_0");
        m.data.remove("scan0/moment_1");
        m.attrs.remove("scan0/moment_0");
        m.attrs.remove("scan0/moment_1");
        assert!(!is_gamic(&m));
    }
}

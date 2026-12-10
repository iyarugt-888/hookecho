//! SIGMET/IRIS RAW product files (Vaisala): 6144-byte little-endian records — a `product_hdr`,
//! an `ingest_header`, then per sweep a lead record of ingest data headers and run-length
//! compressed rays that continue across records.
//!
//! The structure offsets are those of the IRIS Programmer's Manual as Py-ART's `_sigmetfile.pyx`
//! transcribes them (section 4 of M21131EN), and the per-type conversions are the manual's
//! (1-byte `DBZ` is `(N − 64)/2`, 2-byte `DBZ2` is `(N − 32768)/100`, …). Velocity and width in the
//! 1-byte forms are fractions of the Nyquist velocity, worked out from the file's wavelength and
//! PRF (and the dual-PRF multiplier); 1-byte KDP is divided by the wavelength in centimetres.

use crate::polar_build::{self, Field, PolarSweep, Ray, Volume};
use chrono::{DateTime, NaiveDate, Utc};

const RECORD: usize = 6144;
const WORDS: usize = RECORD / 2;

/// Whether a file starts with a SIGMET `product_hdr` (structure 27) holding a
/// `product_configuration` (structure 26).
pub fn sniff(head: &[u8]) -> bool {
    head.len() >= 14 && i16_at(head, 0) == 27 && i16_at(head, 12) == 26
}

fn i16_at(b: &[u8], at: usize) -> i16 {
    b.get(at..at + 2)
        .map(|w| i16::from_le_bytes([w[0], w[1]]))
        .unwrap_or(0)
}
fn u16_at(b: &[u8], at: usize) -> u16 {
    i16_at(b, at) as u16
}
fn i32_at(b: &[u8], at: usize) -> i32 {
    b.get(at..at + 4)
        .map(|w| i32::from_le_bytes([w[0], w[1], w[2], w[3]]))
        .unwrap_or(0)
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    i32_at(b, at) as u32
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
fn bin2(v: u16) -> f32 {
    360.0 * v as f32 / 65536.0
}
fn bin4(v: u32) -> f64 {
    360.0 * v as f64 / 4_294_967_296.0
}
fn signed(a: f64) -> f64 {
    if a > 180.0 {
        a - 360.0
    } else {
        a
    }
}

/// A `ymds_time`: seconds of day, milliseconds (low 10 bits), year, month, day.
fn ymds(b: &[u8], at: usize) -> Option<DateTime<Utc>> {
    let d = NaiveDate::from_ymd_opt(
        i16_at(b, at + 6) as i32,
        i16_at(b, at + 8) as u32,
        i16_at(b, at + 10) as u32,
    )?;
    let ms = (u16_at(b, at + 4) & 0x3ff) as i64;
    Some(
        d.and_hms_opt(0, 0, 0)?.and_utc()
            + chrono::Duration::seconds(i32_at(b, at) as i64)
            + chrono::Duration::milliseconds(ms),
    )
}

/// The data type names, by IRIS number; `None` where this reader has no conversion.
fn type_name(t: u32) -> &'static str {
    match t {
        0 => "XHDR",
        1 => "DBT",
        2 => "DBZ",
        3 => "VEL",
        4 => "WIDTH",
        5 => "ZDR",
        7 => "DBZC",
        8 => "DBT2",
        9 => "DBZ2",
        10 => "VEL2",
        11 => "WIDTH2",
        12 => "ZDR2",
        13 => "RAINRATE2",
        14 => "KDP",
        15 => "KDP2",
        16 => "PHIDP",
        17 => "VELC",
        18 => "SQI",
        19 => "RHOHV",
        20 => "RHOHV2",
        21 => "DBZC2",
        22 => "VELC2",
        23 => "SQI2",
        24 => "PHIDP2",
        25 => "LDRH",
        26 => "LDRH2",
        27 => "LDRV",
        28 => "LDRV2",
        55 => "HCLASS",
        56 => "HCLASS2",
        57 => "ZDRC",
        58 => "ZDRC2",
        _ => "OTHER",
    }
}

/// Physical value of gate `n` (the stored 1- or 2-byte level) for a type, or `None` for no data.
fn convert(name: &str, n: u32, nyq_vel: f32, nyq: f32, wavelength_cm: f32) -> Option<f32> {
    let two = name.ends_with('2');
    if n == 0 {
        return None;
    }
    let n = n as f32;
    Some(match name {
        "DBT2" | "DBZ2" | "VEL2" | "ZDR2" | "KDP2" | "DBZC2" | "VELC2" | "LDRH2" | "LDRV2"
        | "ZDRC2" => (n - 32768.0) / 100.0,
        "RHOHV2" | "SQI2" => (n - 1.0) / 65533.0,
        "WIDTH2" => n / 100.0,
        "PHIDP2" => 360.0 * (n - 1.0) / 65534.0,
        _ if two => return None,
        "DBT" | "DBZ" | "DBZC" => (n - 64.0) / 2.0,
        "VEL" => (n - 128.0) / 127.0 * nyq_vel,
        "WIDTH" => n / 256.0 * nyq,
        "ZDR" => (n - 128.0) / 16.0,
        "RHOHV" | "SQI" if n < 255.0 => ((n - 1.0) / 253.0).sqrt(),
        "PHIDP" if n < 255.0 => 180.0 * (n - 1.0) / 254.0,
        "KDP" if n < 255.0 => {
            let k = if n > 128.0 {
                0.25 * 600f32.powf((n - 129.0) / 126.0)
            } else if n < 128.0 {
                -0.25 * 600f32.powf((127.0 - n) / 126.0)
            } else {
                0.0
            };
            k / wavelength_cm
        }
        _ => return None,
    })
}

/// Words of a sweep's records, skipping each continuation record's 12-byte block header.
struct Words<'a> {
    b: &'a [u8],
    rec: usize,
    pos: usize,
}

impl Words<'_> {
    fn next(&mut self) -> anyhow::Result<u16> {
        if self.pos >= WORDS {
            self.rec += 1;
            self.pos = 6;
        }
        let at = self.rec * RECORD + self.pos * 2;
        if at + 2 > self.b.len() {
            anyhow::bail!(
                "the file ends inside record {} (byte {}, file {} bytes)",
                self.rec + 1,
                at,
                self.b.len()
            );
        }
        self.pos += 1;
        Ok(u16_at(self.b, at))
    }
}

/// One decompressed ray: six header words then data words. Empty for a ray not collected.
fn ray(w: &mut Words, max: usize) -> anyhow::Result<Vec<u16>> {
    let mut out = Vec::new();
    let mut code = w.next()?;
    while code != 1 {
        if code & 0x8000 != 0 {
            let n = (code & 0x7fff) as usize;
            for _ in 0..n {
                out.push(w.next()?);
            }
        } else {
            out.resize(out.len() + code as usize, 0);
        }
        if out.len() > max {
            anyhow::bail!("a ray decompresses past its {max} words; the file is corrupt");
        }
        code = w.next()?;
    }
    Ok(out)
}

/// Decode a SIGMET/IRIS RAW file.
pub fn read(b: &[u8]) -> anyhow::Result<Volume> {
    if b.len() < 2 * RECORD {
        anyhow::bail!("{} bytes is shorter than the two header records", b.len());
    }
    let pe = 332; // product_end within product_hdr
    let ic = RECORD + 12; // ingest_configuration
    let tc = RECORD + 492; // task_configuration
    let (dsp, range, scan, misc) = (tc + 132, tc + 772, tc + 932, tc + 1252);
    let mask = [
        u32_at(b, dsp + 4),
        u32_at(b, dsp + 12),
        u32_at(b, dsp + 16),
        u32_at(b, dsp + 20),
    ];
    let types: Vec<u32> = (0..128u32)
        .filter(|&t| mask[(t / 32) as usize] >> (t % 32) & 1 == 1)
        .collect();
    if types.is_empty() {
        anyhow::bail!("the task's data-type mask is empty");
    }
    let names: Vec<&str> = types.iter().map(|&t| type_name(t)).collect();
    let nsweeps = i16_at(b, scan + 6).max(0) as usize;
    let nbins = i32_at(b, pe + 164).max(0) as usize;
    let first_cm = i32_at(b, range);
    let last_cm = i32_at(b, range + 4);
    let gate_m = ((last_cm - first_cm) as f32 / 100.0 / nbins.max(1) as f32).round();
    let wavelength = i32_at(b, pe + 148) as f32; // 1/100 cm
    let prf = i32_at(b, pe + 120).max(1) as f32;
    let multi = match u16_at(b, dsp + 144) {
        f @ 0..=3 => f as f32 + 1.0,
        _ => 1.0,
    };
    let nyq = wavelength / (10_000.0 * 4.0 / prf);
    let scan_mode = u16_at(b, scan);
    let mode = match scan_mode {
        1 | 4 => Some("ppi"),
        2 => Some("rhi"),
        _ => None,
    };

    // Field order for drawing: a filtered reflectivity before total power.
    let mut order: Vec<usize> = (0..names.len()).collect();
    order.sort_by_key(|&i| names[i].starts_with("DBT"));
    let ordered: Vec<&str> = order.iter().map(|&i| names[i]).collect();
    let (chosen, dropped) = polar_build::choose(&ordered);
    let chosen: Vec<(usize, usize)> = chosen.into_iter().map(|(i, s)| (order[i], s)).collect();
    if chosen.is_empty() {
        anyhow::bail!(
            "no field HookEcho can draw; the file holds {}",
            names.join(", ")
        );
    }

    let mut sweeps = Vec::new();
    let mut rec = 2;
    let mut truncated = None;
    for s in 0..nsweeps {
        let lead = rec * RECORD;
        if lead + RECORD > b.len() {
            truncated = Some(s);
            break;
        }
        let idh = |k: usize| lead + 12 + 76 * k;
        if (0..types.len()).any(|k| i16_at(b, idh(k)) != 24) {
            anyhow::bail!(
                "sweep {}: record {} holds no ingest data headers",
                s + 1,
                rec + 1
            );
        }
        let start = ymds(b, idh(0) + 12);
        let fixed = bin2(u16_at(b, idh(0) + 34));
        let rays: usize = (0..types.len())
            .map(|k| i16_at(b, idh(k) + 30).max(0) as usize)
            .sum();
        let mut w = Words {
            b,
            rec,
            pos: (12 + 76 * types.len()) / 2,
        };
        let mut raw: Vec<Vec<u16>> = Vec::with_capacity(rays);
        let mut cut = false;
        for _ in 0..rays {
            match ray(&mut w, nbins + 6) {
                Ok(r) => raw.push(r),
                Err(e) if e.to_string().contains("file ends") => {
                    cut = true;
                    break;
                }
                Err(e) => return Err(e.context(format!("sweep {}", s + 1))),
            }
        }
        if cut {
            truncated = Some(s);
            break;
        }
        rec = w.rec + 1;

        let nt = types.len();
        let mut out_rays = Vec::new();
        let mut fields: Vec<Field> = chosen
            .iter()
            .map(|&(i, slot)| Field {
                slot,
                name: names[i].to_string(),
                values: Vec::new(),
            })
            .collect();
        for r in 0..raw.len() / nt {
            let lead_ray = &raw[r * nt + chosen[0].0];
            if lead_ray.len() < 6 {
                continue; // not collected
            }
            let h = |k: usize| lead_ray[k];
            let az = {
                let (a0, a1) = (bin2(h(0)), bin2(h(2)));
                let d = (a1 - a0 + 540.0).rem_euclid(360.0) - 180.0;
                (a0 + d / 2.0).rem_euclid(360.0)
            };
            let el = {
                let e = |v: u16| signed(bin2(v) as f64) as f32;
                (e(h(1)) + e(h(3))) / 2.0
            };
            out_rays.push(Ray {
                time_ms: start
                    .map(|t| (t + chrono::Duration::seconds(h(5) as i64)).timestamp_millis())
                    .unwrap_or(0),
                azimuth: az,
                elevation: el,
            });
            for (f, &(i, _)) in fields.iter_mut().zip(&chosen) {
                let words = &raw[r * nt + i];
                let n = if words.len() >= 6 {
                    (words[4] as i16).max(0) as usize
                } else {
                    0
                };
                let data = words.get(6..).unwrap_or(&[]);
                let name = names[i];
                for g in 0..nbins {
                    let level = if g >= n {
                        None
                    } else if name.ends_with('2') {
                        data.get(g).map(|&v| v as u32)
                    } else {
                        data.get(g / 2)
                            .map(|&v| ((v >> (8 * (g % 2))) & 0xff) as u32)
                    };
                    f.values.push(
                        level
                            .and_then(|l| convert(name, l, nyq * multi, nyq, wavelength / 100.0))
                            .unwrap_or(f32::NAN),
                    );
                }
            }
        }
        sweeps.push(PolarSweep {
            fixed_angle: fixed,
            rays: out_rays,
            gates: nbins,
            first_gate_m: first_cm as f32 / 100.0,
            gate_m,
            fields,
            positions: Vec::new(),
            mode: mode.map(str::to_string),
        });
    }
    if sweeps.is_empty() {
        anyhow::bail!("the file ends before its first sweep is complete");
    }

    let lat = signed(bin4(u32_at(b, ic + 168)));
    let lon = signed(bin4(u32_at(b, ic + 172)));
    let ground = i16_at(b, pe + 116) as f64;
    let above = i16_at(b, pe + 118) as f64;
    let site = text(b, pe, 16);
    let time = ymds(b, ic + 88)
        .or_else(|| {
            sweeps[0]
                .rays
                .iter()
                .map(|r| r.time_ms)
                .min()
                .and_then(DateTime::from_timestamp_millis)
        })
        .ok_or_else(|| anyhow::anyhow!("no volume start time"))?;
    let attributes = vec![
        ("Site name".to_string(), site.clone()),
        ("Ingest site name".to_string(), text(b, ic + 150, 16)),
        ("Hardware name".to_string(), text(b, pe + 74, 16)),
        ("IRIS version".to_string(), text(b, pe + 16, 8)),
        ("Task configuration".to_string(), text(b, ic + 236, 16)),
        ("Data types".to_string(), names.join(", ")),
        (
            "Antenna scan mode".to_string(),
            format!("{scan_mode} ({})", mode.unwrap_or("other")),
        ),
        ("Ground height".to_string(), format!("{ground} m")),
        (
            "Radar height above ground".to_string(),
            format!("{above} m"),
        ),
        (
            "Wavelength".to_string(),
            format!("{} cm", wavelength / 100.0),
        ),
        (
            "PRF".to_string(),
            format!("{prf} Hz (dual-PRF flag {})", u16_at(b, dsp + 144)),
        ),
        (
            "Nyquist (from wavelength and PRF)".to_string(),
            format!("{nyq:.2} m/s"),
        ),
        (
            "Range".to_string(),
            format!(
                "first bin {} m, last {} m, {nbins} bins",
                first_cm as f32 / 100.0,
                last_cm as f32 / 100.0
            ),
        ),
        (
            "Task misc wavelength".to_string(),
            format!("{}", i32_at(b, misc) as f32 / 100.0),
        ),
    ];
    let mut notes = vec![
        "Ray azimuth and elevation are the mean of the start and end angles IRIS records."
            .to_string(),
        "Ray times are the sweep start plus the ray header's whole-second offset.".to_string(),
    ];
    if !dropped.is_empty() {
        notes.push(format!(
            "Not drawn (no matching display slot, or a second field for one): {}.",
            dropped.join(", ")
        ));
    }
    if let Some(s) = truncated {
        notes.push(format!(
            "The file ends partway: {s} of {nsweeps} sweeps are complete and only those are drawn."
        ));
    }
    Ok(Volume {
        source_id: if site.is_empty() {
            "SIGMET".into()
        } else {
            site
        },
        lat,
        lon,
        height_m: ground + above,
        time,
        object: format!(
            "RAW product, {} sweep{}",
            nsweeps,
            if nsweeps == 1 { "" } else { "s" }
        ),
        sweeps,
        attributes,
        missing: vec![
            "Level 0 (no data) and, for 1-byte RHOHV, SQI, PHIDP and KDP, level 255 → below \
             threshold; gates past a ray's recorded bin count → below threshold."
                .into(),
        ],
        notes,
    })
}

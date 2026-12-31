//! DORADE sweep files (NCAR's "Doppler Radar Data Exchange"): one sweep per file, as a run of
//! descriptor blocks, each a four-character id and a 32-bit byte count that includes the
//! eight-byte header.
//!
//! The layout follows the format as NCAR documents it (the DORADE format description and LROSE's
//! `DoradeData.hh`) and as Py-ART and RSL read it:
//!
//! * `SSWB` super sweep header, `VOLD` volume (date), `RADD` radar (position, scan mode,
//!   compression), one `PARM` per field (name, units, binary format, scale, bias, bad value),
//!   `CELV` (one range per cell) or `CSFD` (cell spacing in segments), `CFAC` corrections;
//! * `SWIB` sweep (number, ray count, fixed angle), then per ray `RYIB` (day of year, time,
//!   azimuth, elevation), `ASIB` (platform position and attitude) and one `RDAT` or `QDAT` per
//!   field; `NULL`, `RKTB` and `SEDS` close the file.
//!
//! Byte order is big-endian as written by the classic tools, little-endian from some newer ones;
//! it is decided from the first block's byte count. A value is `stored / scale − bias`; the
//! `bad_data` code is missing. With `data_compress` 1 a 16-bit field is HRD run-length coded:
//! a word with the top bit set is a count of literal words that follow, any other word above 1
//! a count of bad values, and the word 1 ends the ray.
//!
//! Read from the specification without a real file to prove it against: the round-trip tests
//! below write files the same way and read them back.

use crate::polar_build::{self, Field, PolarSweep, Ray, Volume};
use chrono::{DateTime, Duration, NaiveDate, Utc};

/// What a DORADE sweep file's conventional name says:
/// `swp.YYYMMDDhhmmss.RADAR.millis.fixed_MODE_vN`, where `YYY` is years since 1900.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepFileName {
    /// `YYYMMDDhhmmss` and the milliseconds, as digits, so they sort as time.
    pub time: (String, u32),
    pub radar: String,
    /// The `vN` volume tag, when the name carries one.
    pub volume: Option<String>,
}

/// Parse a sweep file name, or `None` when it does not follow the convention.
pub fn sweep_file_name(name: &str) -> Option<SweepFileName> {
    let base = name.rsplit(['/', '\\']).next()?;
    let rest = base.strip_prefix("swp.")?;
    let mut it = rest.splitn(4, '.');
    let time = it.next()?;
    let radar = it.next()?;
    let millis = it.next()?;
    let tail = it.next().unwrap_or_default();
    if !(12..=13).contains(&time.len()) || !time.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if radar.is_empty() {
        return None;
    }
    let volume = tail
        .rsplit('_')
        .next()
        .filter(|v| v.len() > 1 && v.starts_with('v') && v[1..].bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string);
    Some(SweepFileName {
        time: (format!("{time:0>13}"), millis.parse().unwrap_or(0)),
        radar: radar.to_string(),
        volume,
    })
}

/// Ids a DORADE file can start with.
const FIRST: [&[u8; 4]; 3] = [b"SSWB", b"VOLD", b"COMM"];

/// Whether a file starts like DORADE: a known first block id and a plausible byte count.
pub fn sniff(head: &[u8]) -> bool {
    head.len() >= 8 && FIRST.iter().any(|id| &head[..4] == *id) && order(head).is_some()
}

/// The byte order whose first block length is sane, preferring big-endian.
fn order(head: &[u8]) -> Option<bool> {
    let n: [u8; 4] = head.get(4..8)?.try_into().ok()?;
    let sane = |v: i32| (8..=1 << 20).contains(&v);
    if sane(i32::from_be_bytes(n)) {
        Some(true)
    } else if sane(i32::from_le_bytes(n)) {
        Some(false)
    } else {
        None
    }
}

/// A block's bytes (header included) and a reader in the file's byte order.
#[derive(Clone, Copy)]
struct Block<'a> {
    id: [u8; 4],
    b: &'a [u8],
    be: bool,
}

impl Block<'_> {
    fn bytes<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
        self.b.get(at..at + N)?.try_into().ok()
    }
    fn i16(&self, at: usize) -> Option<i16> {
        let v = self.bytes::<2>(at)?;
        Some(if self.be {
            i16::from_be_bytes(v)
        } else {
            i16::from_le_bytes(v)
        })
    }
    fn i32(&self, at: usize) -> Option<i32> {
        let v = self.bytes::<4>(at)?;
        Some(if self.be {
            i32::from_be_bytes(v)
        } else {
            i32::from_le_bytes(v)
        })
    }
    fn f32(&self, at: usize) -> Option<f32> {
        self.i32(at).map(|v| f32::from_bits(v as u32))
    }
    fn text(&self, at: usize, n: usize) -> String {
        self.b
            .get(at..at + n)
            .map(|s| {
                String::from_utf8_lossy(s)
                    .trim_matches(['\0', ' '])
                    .to_string()
            })
            .unwrap_or_default()
    }
    fn name(&self) -> String {
        String::from_utf8_lossy(&self.id).into_owned()
    }
}

/// Split a file into blocks. Stops cleanly at the end of the bytes; a block whose count runs
/// past the end, or is too small to hold its own header, is an error naming its offset.
fn blocks(bytes: &[u8]) -> anyhow::Result<Vec<Block<'_>>> {
    let be = order(bytes).ok_or_else(|| anyhow::anyhow!("the first block's length is not sane"))?;
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 8 <= bytes.len() {
        let id: [u8; 4] = bytes[at..at + 4].try_into()?;
        let n: [u8; 4] = bytes[at + 4..at + 8].try_into()?;
        let n = if be {
            i32::from_be_bytes(n)
        } else {
            i32::from_le_bytes(n)
        };
        if !id.iter().all(|c| c.is_ascii_graphic()) {
            anyhow::bail!("byte {at}: not a block id ({id:02x?})");
        }
        if n < 8 {
            anyhow::bail!(
                "byte {at}: {} block claims {n} bytes",
                String::from_utf8_lossy(&id)
            );
        }
        let end = at + n as usize;
        if end > bytes.len() {
            anyhow::bail!(
                "byte {at}: {} block of {n} bytes runs past the end of the file ({} bytes) — \
                 the file is cut short",
                String::from_utf8_lossy(&id),
                bytes.len()
            );
        }
        out.push(Block {
            id,
            b: &bytes[at..end],
            be,
        });
        at = end;
        // Sweep files of one volume can be given end to end: a block after SEDS starts the next.
    }
    Ok(out)
}

/// What one `PARM` says about a field.
#[derive(Debug, Clone)]
struct Param {
    name: String,
    description: String,
    units: String,
    format: i16,
    scale: f32,
    bias: f32,
    bad: i32,
    /// Extended PARM: offset of the data inside an RDAT/QDAT, when it says one.
    offset: Option<usize>,
}

fn param(p: Block) -> anyhow::Result<Param> {
    fn need<T>(v: Option<T>) -> anyhow::Result<T> {
        v.ok_or_else(|| anyhow::anyhow!("PARM block is too short"))
    }
    let scale = need(p.f32(92))?;
    Ok(Param {
        name: p.text(8, 8),
        description: p.text(16, 40),
        units: p.text(56, 8),
        format: need(p.i16(78))?,
        scale: if scale == 0.0 || !scale.is_finite() {
            1.0
        } else {
            scale
        },
        bias: need(p.f32(96))?,
        bad: need(p.i32(100))?,
        offset: p.i32(120).filter(|&o| o > 0).map(|o| o as usize),
    })
}

/// Cell ranges (metres to each cell centre) from a `CELV` or `CSFD`.
fn cells(b: Block) -> anyhow::Result<Vec<f32>> {
    match &b.id {
        b"CELV" => {
            let n = b.i32(8).unwrap_or(0).max(0) as usize;
            (0..n)
                .map(|i| {
                    b.f32(12 + 4 * i)
                        .ok_or_else(|| anyhow::anyhow!("CELV lists {n} cells but holds {i}"))
                })
                .collect()
        }
        _ => {
            let segs = b.i32(8).unwrap_or(0).clamp(0, 8) as usize;
            let mut r = b.f32(12).unwrap_or(0.0);
            let mut out = Vec::new();
            for s in 0..segs {
                let spacing = b.f32(16 + 4 * s).unwrap_or(0.0);
                let n = b.i16(48 + 2 * s).unwrap_or(0).max(0);
                for _ in 0..n {
                    out.push(r);
                    r += spacing;
                }
            }
            Ok(out)
        }
    }
}

/// Undo HRD run-length coding into `cells` values, filling runs with `bad`. `words` are the
/// raw codes as unsigned integers of `bits` width (16, or 8 for byte fields): a code with the top
/// bit set counts literal codes that follow, any other code above 1 counts bad values, and 1
/// (or 0) ends the ray.
fn unpack_hrd(words: &[u32], bits: u32, cells: usize, bad: i32) -> Vec<i32> {
    let top = 1u32 << (bits - 1);
    let signed = |w: u32| ((w << (32 - bits)) as i32) >> (32 - bits);
    let mut out = Vec::with_capacity(cells);
    let mut i = 0;
    while i < words.len() && out.len() < cells {
        let w = words[i];
        i += 1;
        if w <= 1 {
            break;
        }
        let n = (w & (top - 1)) as usize;
        if w & top != 0 {
            let end = (i + n).min(words.len());
            out.extend(words[i..end].iter().map(|&w| signed(w)));
            i = end;
        } else {
            out.extend(std::iter::repeat_n(bad, n));
        }
    }
    out.truncate(cells);
    out.resize(cells, bad);
    out
}

/// HRD run-length coding (the inverse of [`unpack_hrd`]), as the writing tools do it: runs of
/// two or more `bad` values become counts (a run of one would read as the end code), everything
/// else literal runs, then the end code 1.
#[cfg(test)]
fn pack_hrd(v: &[i32], bits: u32, bad: i32) -> Vec<u32> {
    let top = 1u32 << (bits - 1);
    let mask = if bits == 32 {
        u32::MAX
    } else {
        (1u32 << bits) - 1
    };
    let max = (top - 1) as usize;
    let mut out = Vec::new();
    let mut i = 0;
    let bad_run = |i: usize| v.get(i) == Some(&bad) && v.get(i + 1) == Some(&bad);
    while i < v.len() {
        let start = i;
        if bad_run(i) {
            while i < v.len() && v[i] == bad && i - start < max {
                i += 1;
            }
            out.push((i - start) as u32);
        } else {
            while i < v.len() && !bad_run(i) && i - start < max {
                i += 1;
            }
            out.push((i - start) as u32 | top);
            out.extend(v[start..i].iter().map(|&x| x as u32 & mask));
        }
    }
    out.push(1);
    out
}

/// Half-precision to single.
fn f16(h: u16) -> f32 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = (h >> 10) & 0x1f;
    let m = (h & 0x3ff) as f32;
    s * match e {
        0 => m * 2f32.powi(-24),
        31 if m == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + m / 1024.0) * 2f32.powi(e as i32 - 15),
    }
}

/// Decode one field's gates from the bytes after an RDAT/QDAT header.
fn values(
    d: Block,
    start: usize,
    p: &Param,
    n: usize,
    compressed: bool,
) -> anyhow::Result<Vec<f32>> {
    let data = d.b.get(start..).unwrap_or_default();
    let phys = |raw: f32| raw / p.scale - p.bias;
    let be = d.be;
    let w16 = |c: &[u8]| {
        let a = [c[0], c[1]];
        if be {
            i16::from_be_bytes(a)
        } else {
            i16::from_le_bytes(a)
        }
    };
    Ok(match p.format {
        1 => {
            let raw: Vec<i32> = if compressed {
                let w: Vec<u32> = data.iter().map(|&b| b as u32).collect();
                unpack_hrd(&w, 8, n, p.bad)
            } else {
                (0..n)
                    .map(|g| data.get(g).map_or(p.bad, |&b| b as i8 as i32))
                    .collect()
            };
            raw.into_iter()
                .map(|r| if r == p.bad { f32::NAN } else { phys(r as f32) })
                .collect()
        }
        2 => {
            let words = data.as_chunks::<2>().0.iter().map(|w| w16(w));
            let raw: Vec<i32> = if compressed {
                let w: Vec<u32> = words.map(|w| w as u16 as u32).collect();
                unpack_hrd(&w, 16, n, p.bad)
            } else {
                let mut w: Vec<i32> = words.take(n).map(i32::from).collect();
                w.resize(n, p.bad);
                w
            };
            raw.into_iter()
                .map(|r| if r == p.bad { f32::NAN } else { phys(r as f32) })
                .collect()
        }
        3 => (0..n)
            .map(|g| match data.get(3 * g..3 * g + 3) {
                Some(c) => {
                    let (hi, mid, lo) = if be {
                        (c[0], c[1], c[2])
                    } else {
                        (c[2], c[1], c[0])
                    };
                    let v = (i32::from_be_bytes([hi, mid, lo, 0])) >> 8;
                    if v == p.bad {
                        f32::NAN
                    } else {
                        phys(v as f32)
                    }
                }
                None => f32::NAN,
            })
            .collect(),
        4 => (0..n)
            .map(|g| match data.get(4 * g..4 * g + 4) {
                Some(c) => {
                    let a = [c[0], c[1], c[2], c[3]];
                    let v = f32::from_bits(if be {
                        u32::from_be_bytes(a)
                    } else {
                        u32::from_le_bytes(a)
                    });
                    if v == p.bad as f32 || !v.is_finite() {
                        f32::NAN
                    } else {
                        phys(v)
                    }
                }
                None => f32::NAN,
            })
            .collect(),
        5 => (0..n)
            .map(|g| match data.get(2 * g..2 * g + 2) {
                Some(c) => {
                    let h = w16(c) as u16;
                    let v = f16(h);
                    if h as i16 as i32 == p.bad || !v.is_finite() {
                        f32::NAN
                    } else {
                        phys(v)
                    }
                }
                None => f32::NAN,
            })
            .collect(),
        f => anyhow::bail!(
            "field {}: binary format {f} is not one DORADE defines",
            p.name
        ),
    })
}

/// One ray as read.
struct DRay {
    time: Option<DateTime<Utc>>,
    azimuth: f32,
    elevation: f32,
    /// Platform position from the ASIB, when there is one: (lat, lon, metres MSL).
    at: Option<(f64, f64, f64)>,
    fields: Vec<Option<Vec<f32>>>,
}

struct DSweep {
    number: i32,
    fixed: f32,
    rays: Vec<DRay>,
}

const SCAN_MODES: [&str; 12] = [
    "calibration",
    "ppi",
    "coplane",
    "rhi",
    "vertical_pointing",
    "target",
    "manual",
    "idle",
    "surveillance",
    "airborne",
    "horizontal",
    "suncal",
];

const RADAR_TYPES: [&str; 6] = [
    "ground",
    "airborne fore",
    "airborne aft",
    "airborne tail",
    "airborne lower fuselage",
    "shipborne",
];

/// Decode a DORADE sweep file.
pub fn read(bytes: &[u8]) -> anyhow::Result<Volume> {
    let blocks = blocks(bytes)?;
    let find = |id: &[u8; 4]| blocks.iter().find(|b| &b.id == id).copied();
    let vold = find(b"VOLD").ok_or_else(|| anyhow::anyhow!("no VOLD (volume) block"))?;
    let radd = find(b"RADD").ok_or_else(|| anyhow::anyhow!("no RADD (radar) block"))?;
    let params: Vec<Param> = blocks
        .iter()
        .filter(|b| &b.id == b"PARM")
        .map(|b| param(*b))
        .collect::<anyhow::Result<_>>()?;
    if params.is_empty() {
        anyhow::bail!("no PARM (field) blocks");
    }
    let ranges = blocks
        .iter()
        .find(|b| &b.id == b"CELV" || &b.id == b"CSFD")
        .ok_or_else(|| anyhow::anyhow!("no CELV or CSFD (cell range) block"))
        .and_then(|b| cells(*b))?;
    if ranges.is_empty() {
        anyhow::bail!("the cell range block lists no cells");
    }

    let year = vold.i16(36).unwrap_or(0) as i32;
    let vol_start = NaiveDate::from_ymd_opt(
        year,
        vold.i16(38).unwrap_or(1).max(1) as u32,
        vold.i16(40).unwrap_or(1).max(1) as u32,
    )
    .and_then(|d| {
        d.and_hms_opt(
            vold.i16(42).unwrap_or(0) as u32,
            vold.i16(44).unwrap_or(0) as u32,
            vold.i16(46).unwrap_or(0) as u32,
        )
    })
    .map(|t| t.and_utc());
    let radar = radd.text(8, 8);
    let radar_type = radd.i16(48).unwrap_or(0);
    let scan_mode = radd.i16(50).unwrap_or(-1);
    let compress = radd.i16(68).unwrap_or(0) == 1;
    let lon = radd.f32(80).unwrap_or(f32::NAN) as f64;
    let lat = radd.f32(84).unwrap_or(f32::NAN) as f64;
    let alt_km = radd.f32(88).unwrap_or(0.0) as f64;
    let nyquist = radd.f32(92).unwrap_or(f32::NAN);
    let unamb_km = radd.f32(96).unwrap_or(f32::NAN);

    // Rays, grouped by the SWIB before them.
    let ray_time = |b: Block| -> Option<DateTime<Utc>> {
        let jd = b.i32(12)?;
        let (h, m, s, ms) = (b.i16(16)?, b.i16(18)?, b.i16(20)?, b.i16(22)?);
        let start_doy = vol_start.map(|t| t.ordinal() as i32).unwrap_or(1);
        // A sweep that crosses New Year's Eve has rays with a smaller day of year.
        let y = if jd + 300 < start_doy { year + 1 } else { year };
        let day = NaiveDate::from_yo_opt(y, jd.clamp(1, 366) as u32)?;
        Some(
            day.and_hms_opt(0, 0, 0)?.and_utc()
                + Duration::milliseconds(
                    h as i64 * 3_600_000 + m as i64 * 60_000 + s as i64 * 1000 + ms as i64,
                ),
        )
    };
    use chrono::Datelike;
    let mut sweeps: Vec<DSweep> = Vec::new();
    let mut moving_seen = false;
    for b in &blocks {
        match &b.id {
            b"SWIB" => sweeps.push(DSweep {
                number: b.i32(16).unwrap_or(sweeps.len() as i32),
                fixed: b.f32(32).unwrap_or(f32::NAN),
                rays: Vec::new(),
            }),
            b"RYIB" => {
                if sweeps.is_empty() {
                    sweeps.push(DSweep {
                        number: b.i32(8).unwrap_or(0),
                        fixed: f32::NAN,
                        rays: Vec::new(),
                    });
                }
                let s = sweeps.last_mut().expect("pushed above");
                s.rays.push(DRay {
                    time: ray_time(*b),
                    azimuth: b.f32(24).unwrap_or(f32::NAN),
                    elevation: b.f32(28).unwrap_or(f32::NAN),
                    at: None,
                    fields: vec![None; params.len()],
                });
            }
            b"ASIB" => {
                if let Some(r) = sweeps.last_mut().and_then(|s| s.rays.last_mut()) {
                    let (lo, la, alt) = (b.f32(8), b.f32(12), b.f32(16));
                    if let (Some(lo), Some(la)) = (lo, la) {
                        if lo.is_finite() && la.is_finite() && (lo != 0.0 || la != 0.0) {
                            r.at = Some((la as f64, lo as f64, alt.unwrap_or(0.0) as f64 * 1000.0));
                            moving_seen = true;
                        }
                    }
                }
            }
            b"RDAT" | b"QDAT" => {
                let ray_no = sweeps_ray_count(&sweeps);
                let Some(r) = sweeps.last_mut().and_then(|s| s.rays.last_mut()) else {
                    continue;
                };
                let name = b.text(8, 8);
                let Some(i) = params.iter().position(|p| p.name == name) else {
                    continue;
                };
                let p = &params[i];
                let header = if &b.id == b"QDAT" { 56 } else { 16 };
                let start = p.offset.filter(|&o| o >= header).unwrap_or(header);
                r.fields[i] = Some(
                    values(*b, start, p, ranges.len(), compress)
                        .map_err(|e| anyhow::anyhow!("ray {ray_no}: {e}"))?,
                );
            }
            _ => {}
        }
    }
    sweeps.retain(|s| !s.rays.is_empty());
    if sweeps.is_empty() {
        anyhow::bail!("no rays (no RYIB blocks)");
    }

    let names: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let (chosen, dropped) = polar_build::choose(&refs);
    if chosen.is_empty() {
        anyhow::bail!(
            "no field HookEcho can draw; the file holds {}",
            names.join(", ")
        );
    }

    // Gate geometry: the model wants evenly spaced gates. CELV may space them unevenly; the
    // median spacing is used and each gate takes its nearest cell.
    let mut steps: Vec<f32> = ranges.windows(2).map(|w| w[1] - w[0]).collect();
    steps.sort_by(f32::total_cmp);
    let gate_m = steps
        .get(steps.len() / 2)
        .copied()
        .unwrap_or(250.0)
        .max(1.0);
    let first_gate_m = ranges[0];
    let uneven = steps
        .first()
        .zip(steps.last())
        .is_some_and(|(lo, hi)| hi - lo > gate_m * 0.01);
    let last = *ranges.last().expect("non-empty");
    let gates = if uneven {
        ((last - first_gate_m) / gate_m).round() as usize + 1
    } else {
        ranges.len()
    };
    let pick: Vec<usize> = (0..gates)
        .map(|g| {
            if !uneven {
                return g;
            }
            let r = first_gate_m + g as f32 * gate_m;
            let i = ranges.partition_point(|&c| c < r);
            match (i.checked_sub(1), ranges.get(i)) {
                (Some(a), Some(&b)) if (r - ranges[a]).abs() <= (b - r).abs() => a,
                (Some(a), None) => a,
                _ => i.min(ranges.len() - 1),
            }
        })
        .collect();

    let mode = SCAN_MODES
        .get(scan_mode.max(0) as usize)
        .map(|m| m.to_string());
    let moving = radar_type != 0 && moving_seen;
    let out: Vec<PolarSweep> = sweeps
        .iter()
        .map(|s| PolarSweep {
            fixed_angle: s.fixed,
            rays: s
                .rays
                .iter()
                .map(|r| Ray {
                    time_ms: r.time.map(|t| t.timestamp_millis()).unwrap_or(0),
                    azimuth: r.azimuth,
                    elevation: r.elevation,
                })
                .collect(),
            gates,
            first_gate_m,
            gate_m,
            fields: chosen
                .iter()
                .map(|&(i, slot)| {
                    let mut v = Vec::with_capacity(s.rays.len() * gates);
                    for r in &s.rays {
                        match &r.fields[i] {
                            Some(f) => v.extend(pick.iter().map(|&c| f[c])),
                            None => v.extend(std::iter::repeat_n(f32::NAN, gates)),
                        }
                    }
                    Field {
                        slot,
                        name: names[i].clone(),
                        values: v,
                    }
                })
                .collect(),
            // "airborne" and "surveillance" are turning scans; let the pointing decide those.
            positions: if moving {
                s.rays
                    .iter()
                    .map(|r| r.at.unwrap_or((f64::NAN, f64::NAN, 0.0)))
                    .collect()
            } else {
                Vec::new()
            },
            mode: mode
                .clone()
                .filter(|m| m != "airborne" && m != "surveillance" && m != "calibration"),
        })
        .collect();

    let time = sweeps
        .iter()
        .flat_map(|s| s.rays.iter().filter_map(|r| r.time))
        .min()
        .or(vol_start)
        .ok_or_else(|| anyhow::anyhow!("no ray carries a valid date"))?;

    // Position: RADD for a ground radar; a moving platform's ASIB per ray.
    let track: Vec<(f64, f64, f64)> = sweeps
        .iter()
        .flat_map(|s| s.rays.iter().filter_map(|r| r.at))
        .collect();
    let (plat, plon, palt) = match (moving, track.first()) {
        (true, Some(&p)) => p,
        _ => (lat, lon, alt_km * 1000.0),
    };
    if !plat.is_finite() || !plon.is_finite() {
        anyhow::bail!("the radar position is not recorded");
    }

    let mut notes = Vec::new();
    if moving {
        let (la0, lo0, _) = track[0];
        let km = track
            .iter()
            .map(|&(la, lo, _)| {
                ((la - la0) * 111.0).hypot((lo - lo0) * 111.0 * la0.to_radians().cos())
            })
            .fold(0.0, f64::max);
        notes.push(format!(
            "Moving platform ({}): the position is recorded per ray (ASIB) and moves up to \
             {km:.2} km from the first ray; every gate is drawn from the first ray's position \
             ({plat:.4}, {plon:.4}). RADD gives ({lat:.4}, {lon:.4}).",
            RADAR_TYPES
                .get(radar_type as usize)
                .copied()
                .unwrap_or("not ground")
        ));
    }
    if uneven {
        notes.push(format!(
            "Cells are unevenly spaced ({:.0}–{:.0} m); gates are drawn at the median {gate_m:.0} m \
             spacing, each from its nearest cell.",
            steps[0],
            steps[steps.len() - 1]
        ));
    }
    if !dropped.is_empty() {
        notes.push(format!(
            "Not drawn (no matching display slot, or a second field for one): {}.",
            dropped.join(", ")
        ));
    }
    if compress {
        notes.push("Fields are HRD run-length coded; runs were expanded as read.".into());
    }
    notes.push(
        "Read from the DORADE specification; no real DORADE file has been checked against this \
         reader yet."
            .into(),
    );

    let mut attributes = vec![
        ("Radar name".to_string(), radar.clone()),
        ("Project".to_string(), vold.text(16, 20)),
        ("Flight / run".to_string(), vold.text(48, 8)),
        ("Generating facility".to_string(), vold.text(56, 8)),
        (
            "Format version".to_string(),
            vold.i16(8).unwrap_or(0).to_string(),
        ),
        (
            "Radar type".to_string(),
            RADAR_TYPES
                .get(radar_type.max(0) as usize)
                .map(|s| s.to_string())
                .unwrap_or_else(|| radar_type.to_string()),
        ),
        (
            "Scan mode".to_string(),
            mode.clone().unwrap_or_else(|| scan_mode.to_string()),
        ),
        (
            "Sweeps".to_string(),
            sweeps
                .iter()
                .map(|s| format!("#{} at {:.2}°, {} rays", s.number, s.fixed, s.rays.len()))
                .collect::<Vec<_>>()
                .join("; "),
        ),
        ("Cells".to_string(), ranges.len().to_string()),
        (
            "Byte order".to_string(),
            if vold.be {
                "big-endian"
            } else {
                "little-endian"
            }
            .into(),
        ),
    ];
    if nyquist.is_finite() && nyquist > 0.0 {
        attributes.push(("Unambiguous velocity".into(), format!("{nyquist} m/s")));
    }
    if unamb_km.is_finite() && unamb_km > 0.0 {
        attributes.push(("Unambiguous range".into(), format!("{unamb_km} km")));
    }
    for p in &params {
        attributes.push((
            format!("Field {}", p.name),
            format!(
                "{} [{}] · format {} · scale {} · bias {} · bad {}",
                p.description, p.units, p.format, p.scale, p.bias, p.bad
            ),
        ));
    }
    let present: Vec<String> = blocks.iter().map(Block::name).fold(Vec::new(), |mut v, n| {
        if !v.contains(&n) {
            v.push(n);
        }
        v
    });
    attributes.push(("Blocks".into(), present.join(" ")));
    if find(b"CFAC").is_some() {
        attributes.push((
            "Corrections (CFAC)".into(),
            "present; recorded, not applied by this reader".into(),
        ));
    }

    Ok(Volume {
        source_id: if radar.is_empty() {
            "DORADE".into()
        } else {
            radar
        },
        lat: plat,
        lon: plon,
        height_m: palt,
        time,
        object: mode.unwrap_or_else(|| "DORADE".into()).to_ascii_uppercase(),
        sweeps: out,
        attributes,
        missing: params
            .iter()
            .map(|p| format!("{}: bad-data code {} → below threshold.", p.name, p.bad))
            .collect(),
        notes,
    })
}

fn sweeps_ray_count(s: &[DSweep]) -> usize {
    s.iter().map(|s| s.rays.len()).sum()
}

#[cfg(test)]
pub(crate) mod write {
    //! A small DORADE writer for tests, following the same block layouts.

    pub struct W {
        pub be: bool,
        pub out: Vec<u8>,
    }

    pub struct Blk {
        be: bool,
        b: Vec<u8>,
    }

    impl Blk {
        pub fn i16(&mut self, at: usize, v: i16) -> &mut Self {
            self.put(
                at,
                &if self.be {
                    v.to_be_bytes()
                } else {
                    v.to_le_bytes()
                },
            )
        }
        pub fn i32(&mut self, at: usize, v: i32) -> &mut Self {
            self.put(
                at,
                &if self.be {
                    v.to_be_bytes()
                } else {
                    v.to_le_bytes()
                },
            )
        }
        pub fn f32(&mut self, at: usize, v: f32) -> &mut Self {
            self.i32(at, v.to_bits() as i32)
        }
        pub fn text(&mut self, at: usize, s: &str) -> &mut Self {
            self.put(at, s.as_bytes())
        }
        pub fn put(&mut self, at: usize, v: &[u8]) -> &mut Self {
            if self.b.len() < at + v.len() {
                self.b.resize(at + v.len(), 0);
            }
            self.b[at..at + v.len()].copy_from_slice(v);
            self
        }
    }

    impl W {
        pub fn new(be: bool) -> Self {
            W {
                be,
                out: Vec::new(),
            }
        }
        pub fn block(&mut self, id: &[u8; 4], size: usize, f: impl FnOnce(&mut Blk)) {
            let mut b = Blk {
                be: self.be,
                b: vec![0; size],
            };
            b.put(0, id);
            f(&mut b);
            let n = b.b.len() as i32;
            b.i32(4, n);
            self.out.extend_from_slice(&b.b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::write::W;
    use super::*;

    struct Spec {
        be: bool,
        compress: bool,
        radar_type: i16,
        scan_mode: i16,
        rays: usize,
        cells: Vec<f32>,
    }

    /// A one-sweep file: DBZ (16-bit, scale 100, bias 0) and VR (8-bit, scale 2, bias 0).
    /// DBZ at ray r, cell c is r + c/10, except every third cell, which is bad.
    fn file(s: &Spec) -> Vec<u8> {
        let mut w = W::new(s.be);
        w.block(b"SSWB", 196, |b| {
            b.text(36, "TESTRAD");
        });
        w.block(b"VOLD", 72, |b| {
            b.i16(8, 1)
                .text(16, "PROJ")
                .i16(36, 2026)
                .i16(38, 12)
                .i16(40, 10)
                .i16(42, 2)
                .i16(44, 3)
                .i16(46, 4)
                .text(48, "RF07")
                .text(56, "NCAR");
        });
        w.block(b"RADD", 144, |b| {
            b.text(8, "TESTRAD")
                .i16(48, s.radar_type)
                .i16(50, s.scan_mode)
                .i16(64, 2)
                .i16(68, s.compress as i16)
                .f32(80, -97.5)
                .f32(84, 35.25)
                .f32(88, 0.4)
                .f32(92, 25.0)
                .f32(96, 150.0);
        });
        for (name, units, fmt, scale) in [("DBZ", "dBZ", 2i16, 100.0f32), ("VR", "m/s", 1, 2.0)] {
            w.block(b"PARM", 104, |b| {
                b.text(8, name)
                    .text(16, "test field")
                    .text(56, units)
                    .i16(78, fmt)
                    .f32(92, scale)
                    .f32(96, 0.0)
                    .i32(100, if fmt == 1 { -128 } else { -32768 });
            });
        }
        w.block(b"CELV", 12 + 4 * s.cells.len(), |b| {
            b.i32(8, s.cells.len() as i32);
            for (i, c) in s.cells.iter().enumerate() {
                b.f32(12 + 4 * i, *c);
            }
        });
        w.block(b"SWIB", 40, |b| {
            b.text(8, "TESTRAD")
                .i32(16, 3)
                .i32(20, s.rays as i32)
                .f32(32, if s.scan_mode == 3 { 90.0 } else { 0.5 });
        });
        let n = s.cells.len();
        for r in 0..s.rays {
            let (az, el) = if s.scan_mode == 3 {
                (90.0, r as f32 * 45.0 / s.rays as f32)
            } else if s.scan_mode == 4 {
                (0.0, 90.0)
            } else {
                (r as f32 * 360.0 / s.rays as f32, 0.5)
            };
            w.block(b"RYIB", 44, |b| {
                b.i32(8, 3)
                    .i32(12, 344) // 10 December 2026
                    .i16(16, 2)
                    .i16(18, 3)
                    .i16(20, (r / 10) as i16)
                    .i16(22, (r % 10) as i16 * 100)
                    .f32(24, az)
                    .f32(28, el);
            });
            w.block(b"ASIB", 80, |b| {
                b.f32(8, -97.5 + r as f32 * 0.01)
                    .f32(12, 35.25)
                    .f32(16, 3.0);
            });
            let dbz: Vec<i16> = (0..n)
                .map(|c| {
                    if c % 3 == 2 {
                        -32768
                    } else {
                        ((r as f32 + c as f32 / 10.0) * 100.0).round() as i16
                    }
                })
                .collect();
            let words: Vec<i16> = if s.compress {
                let d: Vec<i32> = dbz.iter().map(|&v| v as i32).collect();
                pack_hrd(&d, 16, -32768)
                    .into_iter()
                    .map(|w| w as u16 as i16)
                    .collect()
            } else {
                dbz
            };
            let mut data = Vec::new();
            for v in words {
                data.extend_from_slice(&if s.be {
                    v.to_be_bytes()
                } else {
                    v.to_le_bytes()
                });
            }
            w.block(b"RDAT", 16, |b| {
                b.text(8, "DBZ").put(16, &data);
            });
            // Cells 30 and 31 are a bad run, so the coding has a count as well as literals.
            let vr: Vec<i32> = (0..n)
                .map(|c| {
                    if c == 30 || c == 31 {
                        -128
                    } else {
                        (c as i32 % 20) - 10
                    }
                })
                .collect();
            let vr: Vec<u8> = if s.compress {
                pack_hrd(&vr, 8, -128)
                    .into_iter()
                    .map(|w| w as u8)
                    .collect()
            } else {
                vr.iter().map(|&v| v as i8 as u8).collect()
            };
            w.block(b"RDAT", 16, |b| {
                b.text(8, "VR").put(16, &vr);
            });
        }
        w.block(b"NULL", 8, |_| {});
        w.out
    }

    fn spec() -> Spec {
        Spec {
            be: true,
            compress: false,
            radar_type: 0,
            scan_mode: 1,
            rays: 36,
            cells: (0..40).map(|c| 150.0 + 250.0 * c as f32).collect(),
        }
    }

    fn check(v: &Volume, s: &Spec) {
        assert_eq!(v.source_id, "TESTRAD");
        let sw = &v.sweeps[0];
        assert_eq!(sw.rays.len(), s.rays);
        assert_eq!(sw.gates, s.cells.len());
        assert_eq!(sw.first_gate_m, 150.0);
        assert_eq!(sw.gate_m, 250.0);
        let dbz = sw.fields.iter().find(|f| f.name == "DBZ").unwrap();
        assert_eq!(dbz.slot, 0);
        let g = sw.gates;
        assert!((dbz.values[5 * g + 4] - 5.4).abs() < 1e-4);
        assert!(dbz.values[5 * g + 2].is_nan());
        let vr = sw.fields.iter().find(|f| f.name == "VR").unwrap();
        assert_eq!(vr.slot, 1);
        assert_eq!(vr.values[7], -1.5);
        assert!(vr.values[30].is_nan() && vr.values[31].is_nan());
        // 2026-12-10 02:03:00 + ray 0.
        assert_eq!(
            v.time,
            NaiveDate::from_ymd_opt(2026, 12, 10)
                .unwrap()
                .and_hms_opt(2, 3, 0)
                .unwrap()
                .and_utc()
        );
        assert_eq!(sw.rays[13].time_ms - sw.rays[0].time_ms, 1300);
    }

    #[test]
    fn a_dorade_sweep_reads_back_its_values_times_and_geometry() {
        let s = spec();
        let b = file(&s);
        assert!(sniff(&b));
        let v = read(&b).unwrap();
        check(&v, &s);
        assert_eq!(v.lat, 35.25);
        assert_eq!(v.lon, -97.5);
        assert!((v.height_m - 400.0).abs() < 0.01);
        assert_eq!(v.sweeps[0].mode.as_deref(), Some("ppi"));
        assert_eq!(
            polar_build::sweep_kind(&v.sweeps[0]),
            polar_build::Kind::Ppi
        );
    }

    #[test]
    fn little_endian_and_run_length_coded_files_read_the_same() {
        for (be, compress) in [(false, false), (true, true), (false, true)] {
            let s = Spec {
                be,
                compress,
                ..spec()
            };
            let v = read(&file(&s)).unwrap_or_else(|e| panic!("be={be} rle={compress}: {e}"));
            check(&v, &s);
        }
    }

    #[test]
    fn hrd_coding_round_trips() {
        let v: Vec<i32> = vec![-32768, -32768, 5, 6, 7, -32768, 9, -32768, -32768, -32768];
        assert_eq!(
            unpack_hrd(&pack_hrd(&v, 16, -32768), 16, v.len(), -32768),
            v
        );
        let b: Vec<i32> = vec![-128, 3, -128, -128, -5, 0, 1, -128];
        assert_eq!(unpack_hrd(&pack_hrd(&b, 8, -128), 8, b.len(), -128), b);
        // A ray that ends early is padded with bad values.
        assert_eq!(
            unpack_hrd(&[0x8002, 3, 4, 1], 16, 4, -1),
            vec![3, 4, -1, -1]
        );
    }

    #[test]
    fn an_rhi_sweep_is_declared_rhi() {
        let s = Spec {
            scan_mode: 3,
            ..spec()
        };
        let v = read(&file(&s)).unwrap();
        assert_eq!(
            polar_build::sweep_kind(&v.sweeps[0]),
            polar_build::Kind::Rhi
        );
        assert_eq!(v.sweeps[0].fixed_angle, 90.0);
    }

    #[test]
    fn a_moving_platform_takes_its_first_ray_position_and_says_so() {
        let s = Spec {
            radar_type: 2,
            scan_mode: 9,
            ..spec()
        };
        let v = read(&file(&s)).unwrap();
        assert_eq!(v.lat, 35.25);
        assert_eq!(v.lon, -97.5);
        assert!((v.height_m - 3000.0).abs() < 0.01);
        assert!(
            v.notes.iter().any(|n| n.starts_with("Moving platform")),
            "{:?}",
            v.notes
        );
        assert_eq!(v.sweeps[0].mode, None);
        assert_eq!(v.sweeps[0].positions.len(), 36);
        // Through the common path, the source record lists the sweep's track.
        let o = crate::radar_file::open(file(&s), "swp.air").unwrap();
        let track = o
            .record
            .attributes
            .iter()
            .find(|(k, _)| k == "Platform track, sweep 1")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        assert!(track.contains("heading 90°"), "{track}");
        assert!(track.contains("drawn up to 31.7"), "{track}");
    }

    #[test]
    fn uneven_cells_are_resampled_to_the_median_spacing() {
        let mut cells: Vec<f32> = (0..30).map(|c| 150.0 + 250.0 * c as f32).collect();
        let last = *cells.last().unwrap();
        cells.extend((1..=5).map(|i| last + 1000.0 * i as f32));
        let s = Spec { cells, ..spec() };
        let v = read(&file(&s)).unwrap();
        let sw = &v.sweeps[0];
        assert_eq!(sw.gate_m, 250.0);
        assert_eq!(sw.gates, 30 + 20);
        assert!(v.notes.iter().any(|n| n.contains("unevenly")));
    }

    #[test]
    fn sweep_file_names_parse_and_sweeps_given_end_to_end_read_as_one_volume() {
        let n = sweep_file_name("/data/swp.1261210020300.SPOL.123.0.5_SUR_v41").unwrap();
        assert_eq!(n.radar, "SPOL");
        assert_eq!(n.volume.as_deref(), Some("v41"));
        assert_eq!(n.time, ("1261210020300".into(), 123));
        assert_eq!(sweep_file_name("swp.12612.SPOL.0.x"), None);
        assert_eq!(sweep_file_name("KTLX20261210_020300_V06"), None);
        let mut two = file(&spec());
        two.extend(file(&spec()));
        let v = read(&two).unwrap();
        assert_eq!(v.sweeps.len(), 2);
    }

    #[test]
    fn a_dorade_file_opens_through_the_common_path() {
        let o =
            crate::radar_file::open(file(&spec()), "swp.1261210020300.TESTRAD.0.5_PPI_v3").unwrap();
        assert_eq!(o.record.format, crate::radar_file::Format::Dorade);
        let o = crate::radar_file::open_rhi(
            file(&Spec {
                scan_mode: 3,
                ..spec()
            }),
            "swp.rhi",
        )
        .unwrap();
        assert_eq!(o.sweeps.len(), 1);
        assert!(o.profiles.is_empty());
        // A vertically pointing file has no plan view and opens as time × height.
        let ver = file(&Spec {
            scan_mode: 4,
            ..spec()
        });
        let e = crate::radar_file::open(ver.clone(), "swp.ver")
            .err()
            .unwrap();
        assert!(
            e.to_string().contains(crate::polar_build::NO_PLAN_POSITION),
            "{e}"
        );
        let o = crate::radar_file::open_rhi(ver, "swp.ver").unwrap();
        assert!(o.sweeps.is_empty());
        assert_eq!(o.profiles.len(), 1);
        assert_eq!(o.profiles[0].rays().len(), 36);
    }

    #[test]
    fn a_cut_file_names_the_block_that_runs_past_the_end() {
        let b = file(&spec());
        let e = read(&b[..b.len() - 30]).unwrap_err().to_string();
        assert!(e.contains("runs past the end"), "{e}");
        assert!(!sniff(b"SSWB\xff\xff\xff\xff"));
        assert!(!sniff(b"AR2V0006"));
    }
}

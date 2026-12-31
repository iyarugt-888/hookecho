//! Gematronik / Leonardo Rainbow 5 volume files (`*.vol`, `*.azi`, `*.ele`): an XML header,
//! then binary blobs.
//!
//! The layout follows the format as wradlib's `io/rainbow.py` and xradar's Rainbow backend read
//! it. The header is a `<volume>` element: `sensorinfo` (name, `lon`, `lat`, `alt`), and a
//! `scan` whose `slice`s are the sweeps. A slice names its fixed angle (`posangle`), gate
//! spacing (`rangestep`, km), first range (`start_range`, km) and, under `slicedata` (with the
//! slice's `date` and `time`), a `rayinfo` blob of ray angles (`refid="startangle"`, optionally
//! `"stopangle"`, 16-bit fractions of 360°) and a `rawdata` blob of `rays × bins` codes of
//! `depth` bits with the value range `min`..`max`. Slices after the first inherit what they do
//! not repeat from the first. One file holds one moment (`rawdata type`).
//!
//! Each blob is `<BLOB blobid="N" size="S" compression="qt">`, a newline, `S` bytes and
//! `</BLOB>`; `qt` compression is a 4-byte big-endian uncompressed length then a zlib stream.
//! A code of 0 is no data; otherwise `value = min + code · (max − min) / 2^depth`, wradlib's
//! convention.
//!
//! Read from those descriptions without a real file to prove it against: the round-trip tests
//! write files the same way and read them back.

use crate::polar_build::{self, Field, PolarSweep, Ray, Volume};
use chrono::{NaiveDate, NaiveTime};
use std::io::Read;

/// Whether a file starts like Rainbow 5: a `<volume` element first (after any XML declaration
/// or whitespace).
pub fn sniff(head: &[u8]) -> bool {
    let mut s = head;
    loop {
        while let [b' ' | b'\t' | b'\r' | b'\n', rest @ ..] = s {
            s = rest;
        }
        if s.starts_with(b"<?") {
            match s.windows(2).position(|w| w == b"?>") {
                Some(i) => s = &s[i + 2..],
                None => return false,
            }
        } else {
            return s.starts_with(b"<volume");
        }
    }
}

/// One XML element.
#[derive(Debug, Clone, Default)]
pub(crate) struct El {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<El>,
    pub text: String,
}

impl El {
    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
    pub fn child(&self, k: &str) -> Option<&El> {
        self.children.iter().find(|c| c.name == k)
    }
    pub fn all<'a>(&'a self, k: &'a str) -> impl Iterator<Item = &'a El> + 'a {
        self.children.iter().filter(move |c| c.name == k)
    }
    /// A child's text, or this element's attribute of that name.
    pub fn value(&self, k: &str) -> Option<String> {
        self.child(k)
            .map(|c| c.text.trim().to_string())
            .or_else(|| self.attr(k).map(str::to_string))
            .filter(|s| !s.is_empty())
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Parse the XML header (up to the end of its root element) into a tree. Returns the root and
/// the byte offset just past it.
pub(crate) fn parse_xml(b: &[u8]) -> anyhow::Result<(El, usize)> {
    let mut stack: Vec<El> = Vec::new();
    let mut i = 0usize;
    let find = |from: usize, pat: &[u8]| -> Option<usize> {
        b.get(from..)?
            .windows(pat.len())
            .position(|w| w == pat)
            .map(|p| p + from)
    };
    while i < b.len() {
        if b[i] != b'<' {
            let end = find(i, b"<").unwrap_or(b.len());
            if let Some(top) = stack.last_mut() {
                top.text
                    .push_str(&unescape(&String::from_utf8_lossy(&b[i..end])));
            }
            i = end;
            continue;
        }
        if b[i..].starts_with(b"<?") {
            i = find(i, b"?>").ok_or_else(|| anyhow::anyhow!("unclosed <? at byte {i}"))? + 2;
        } else if b[i..].starts_with(b"<!--") {
            i = find(i, b"-->").ok_or_else(|| anyhow::anyhow!("unclosed comment at byte {i}"))? + 3;
        } else if b[i..].starts_with(b"</") {
            let end = find(i, b">").ok_or_else(|| anyhow::anyhow!("unclosed tag at byte {i}"))?;
            let name = String::from_utf8_lossy(&b[i + 2..end]).trim().to_string();
            let el = stack
                .pop()
                .ok_or_else(|| anyhow::anyhow!("</{name}> with nothing open at byte {i}"))?;
            if el.name != name {
                anyhow::bail!("</{name}> closes <{}> at byte {i}", el.name);
            }
            i = end + 1;
            match stack.last_mut() {
                Some(parent) => parent.children.push(el),
                None => return Ok((el, i)),
            }
        } else {
            let end = find(i, b">").ok_or_else(|| anyhow::anyhow!("unclosed tag at byte {i}"))?;
            let raw = String::from_utf8_lossy(&b[i + 1..end]).into_owned();
            let self_closing = raw.ends_with('/');
            let raw = raw.trim_end_matches('/');
            let (name, rest) = raw
                .split_once(|c: char| c.is_whitespace())
                .unwrap_or((raw, ""));
            let mut attrs = Vec::new();
            let mut r = rest.trim();
            while let Some(eq) = r.find('=') {
                let k = r[..eq].trim().to_string();
                let after = r[eq + 1..].trim_start();
                let q = after.chars().next().unwrap_or('"');
                if q != '"' && q != '\'' {
                    anyhow::bail!("attribute {k} without quotes at byte {i}");
                }
                let close = after[1..]
                    .find(q)
                    .ok_or_else(|| anyhow::anyhow!("unclosed attribute {k} at byte {i}"))?;
                attrs.push((k, unescape(&after[1..1 + close])));
                r = after[close + 2..].trim_start();
            }
            let el = El {
                name: name.to_string(),
                attrs,
                ..Default::default()
            };
            i = end + 1;
            if self_closing {
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => return Ok((el, i)),
                }
            } else {
                stack.push(el);
            }
        }
    }
    anyhow::bail!(
        "the XML header ends before its <{}> is closed",
        stack.first().map_or("volume", |e| e.name.as_str())
    )
}

/// The blobs after the header: id → decoded bytes.
fn blobs(b: &[u8]) -> anyhow::Result<Vec<(u32, Vec<u8>)>> {
    let mut out = Vec::new();
    let mut i = 0;
    let open = b"<BLOB";
    while let Some(p) = b[i..].windows(open.len()).position(|w| w == open) {
        let start = i + p;
        let tag_end = b[start..]
            .iter()
            .position(|&c| c == b'>')
            .map(|q| start + q)
            .ok_or_else(|| anyhow::anyhow!("blob tag at byte {start} never closes"))?;
        let (tag, _) = parse_xml(
            &b[start..=tag_end]
                .iter()
                .copied()
                .chain(*b"</BLOB>")
                .collect::<Vec<u8>>(),
        )?;
        let id: u32 = tag
            .attr("blobid")
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| anyhow::anyhow!("blob at byte {start} has no blobid"))?;
        let size: Option<usize> = tag.attr("size").and_then(|v| v.parse().ok());
        let mut from = tag_end + 1;
        if b.get(from) == Some(&b'\r') {
            from += 1;
        }
        if b.get(from) == Some(&b'\n') {
            from += 1;
        }
        let end = match size {
            Some(n) if from + n <= b.len() => from + n,
            Some(n) => anyhow::bail!(
                "blob {id} claims {n} bytes but the file ends {} bytes after it starts — the file \
                 is cut short",
                b.len() - from
            ),
            None => {
                let close = b"</BLOB>";
                from + b[from..]
                    .windows(close.len())
                    .position(|w| w == close)
                    .ok_or_else(|| anyhow::anyhow!("blob {id} never closes"))?
            }
        };
        let raw = &b[from..end];
        let data = match tag.attr("compression") {
            Some("qt") => {
                if raw.len() < 4 {
                    anyhow::bail!("blob {id} is too short for its compression header");
                }
                let n = u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
                if n > 256 << 20 {
                    anyhow::bail!("blob {id} claims {n} bytes uncompressed");
                }
                let mut out = Vec::with_capacity(n);
                flate2::read::ZlibDecoder::new(&raw[4..])
                    .take(n as u64)
                    .read_to_end(&mut out)
                    .map_err(|e| anyhow::anyhow!("blob {id}: {e}"))?;
                out
            }
            None | Some("") | Some("none") => raw.to_vec(),
            Some(c) => anyhow::bail!("blob {id}: compression {c:?} is not one Rainbow uses"),
        };
        out.push((id, data));
        i = end;
    }
    Ok(out)
}

/// Codes of `depth` bits, big-endian.
fn codes(b: &[u8], depth: u32, n: usize) -> Vec<u32> {
    match depth {
        8 => b.iter().take(n).map(|&v| u32::from(v)).collect(),
        16 => b
            .as_chunks::<2>()
            .0
            .iter()
            .take(n)
            .map(|c| u32::from(u16::from_be_bytes(*c)))
            .collect(),
        32 => b
            .as_chunks::<4>()
            .0
            .iter()
            .take(n)
            .map(|c| u32::from_be_bytes(*c))
            .collect(),
        _ => Vec::new(),
    }
}

/// The display name HookEcho's slots know for a Rainbow moment type.
fn moment_name(t: &str) -> &str {
    match t {
        "dBZ" | "dBuZ" | "dBZv" => "DBZ",
        "V" | "Vu" | "Vv" => "VEL",
        "W" | "Wu" | "Wv" => "WIDTH",
        "ZDR" | "ZDRu" => "ZDR",
        "PhiDP" | "uPhiDP" => "PHIDP",
        "KDP" | "uKDP" => "KDP",
        "RhoHV" | "uRhoHV" => "RHOHV",
        other => other,
    }
}

fn num(s: Option<String>) -> Option<f64> {
    s?.trim().parse().ok()
}

/// Decode a Rainbow 5 file.
pub fn read(bytes: &[u8]) -> anyhow::Result<Volume> {
    let (vol, xml_end) = parse_xml(bytes)?;
    if vol.name != "volume" {
        anyhow::bail!("the header's root is <{}>, not <volume>", vol.name);
    }
    let blobs = blobs(&bytes[xml_end..])?;
    let blob = |id: Option<&str>| -> anyhow::Result<&[u8]> {
        let id: u32 = id
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| anyhow::anyhow!("a data element names no blobid"))?;
        blobs
            .iter()
            .find(|(b, _)| *b == id)
            .map(|(_, d)| d.as_slice())
            .ok_or_else(|| anyhow::anyhow!("blob {id} is named but not in the file"))
    };
    let scan = vol
        .child("scan")
        .ok_or_else(|| anyhow::anyhow!("no <scan> in the header"))?;
    let sensor = vol
        .child("sensorinfo")
        .or_else(|| scan.child("pargroup").and_then(|p| p.child("sensorinfo")))
        .or_else(|| vol.child("radarinfo"));
    let sv = |k: &str| sensor.and_then(|s| s.value(k));
    let lat = num(sv("lat")).ok_or_else(|| anyhow::anyhow!("no sensor latitude"))?;
    let lon = num(sv("lon")).ok_or_else(|| anyhow::anyhow!("no sensor longitude"))?;
    let alt = num(sv("alt")).unwrap_or(0.0);
    let name = sv("name").or_else(|| sv("id")).unwrap_or_default();
    let kind = vol.attr("type").unwrap_or("vol").to_string();

    let slices: Vec<&El> = scan.all("slice").collect();
    let first = *slices
        .first()
        .ok_or_else(|| anyhow::anyhow!("the scan has no slices"))?;
    // A slice's setting, or the first slice's when it does not repeat it.
    let get = |s: &El, k: &str| s.value(k).or_else(|| first.value(k));
    let mut moment = String::new();
    let mut sweeps = Vec::new();
    for (n, s) in slices.iter().enumerate() {
        let n = n + 1;
        let data = s
            .child("slicedata")
            .ok_or_else(|| anyhow::anyhow!("slice {n} has no slicedata"))?;
        let raw = data
            .child("rawdata")
            .ok_or_else(|| anyhow::anyhow!("slice {n} has no rawdata"))?;
        let rays: usize = raw
            .attr("rays")
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| anyhow::anyhow!("slice {n}: rawdata has no ray count"))?;
        let bins: usize = raw
            .attr("bins")
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| anyhow::anyhow!("slice {n}: rawdata has no bin count"))?;
        let depth: u32 = raw.attr("depth").and_then(|v| v.parse().ok()).unwrap_or(8);
        let vmin: f64 = raw.attr("min").and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let vmax: f64 = raw.attr("max").and_then(|v| v.parse().ok()).unwrap_or(0.0);
        if ![8, 16, 32].contains(&depth) {
            anyhow::bail!("slice {n}: rawdata depth {depth} is not 8, 16 or 32 bits");
        }
        moment = raw.attr("type").unwrap_or("dBZ").to_string();
        let c = codes(blob(raw.attr("blobid"))?, depth, rays * bins);
        if c.len() < rays * bins {
            anyhow::bail!(
                "slice {n}: rawdata holds {} codes, not {rays} rays × {bins} bins",
                c.len()
            );
        }
        let step = (vmax - vmin) / f64::from(depth).exp2();
        let values: Vec<f32> = c
            .iter()
            .map(|&v| {
                if v == 0 {
                    f32::NAN
                } else {
                    (vmin + f64::from(v) * step) as f32
                }
            })
            .collect();

        // Ray angles: the start angles, and the mean with the stop angles when given.
        let angles = |refid: &str| -> anyhow::Result<Option<Vec<f32>>> {
            let Some(ri) = data.all("rayinfo").find(|r| r.attr("refid") == Some(refid)) else {
                return Ok(None);
            };
            let d: u32 = ri.attr("depth").and_then(|v| v.parse().ok()).unwrap_or(16);
            let full = f64::from(d).exp2();
            Ok(Some(
                codes(blob(ri.attr("blobid"))?, d, rays)
                    .into_iter()
                    .map(|v| (f64::from(v) * 360.0 / full) as f32)
                    .collect(),
            ))
        };
        let start = angles("startangle")?;
        let stop = angles("stopangle")?;
        let posangle = num(get(s, "posangle")).unwrap_or(0.0) as f32;
        let moving: Vec<f32> = match (start, stop) {
            (Some(a), Some(b)) if a.len() == rays && b.len() == rays => a
                .iter()
                .zip(&b)
                .map(|(a, b)| {
                    let d = (b - a + 540.0).rem_euclid(360.0) - 180.0;
                    (a + d / 2.0).rem_euclid(360.0)
                })
                .collect(),
            (Some(a), _) if a.len() == rays => {
                // Start angles only: the centre is half a step on.
                let half = 180.0 / rays as f32;
                a.iter().map(|a| (a + half).rem_euclid(360.0)).collect()
            }
            _ => (0..rays)
                .map(|r| (r as f32 + 0.5) * 360.0 / rays as f32)
                .collect(),
        };
        let rhi = kind == "ele";
        let time = data
            .attr("date")
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .zip(
                data.attr("time")
                    .and_then(|t| NaiveTime::parse_from_str(t, "%H:%M:%S").ok()),
            )
            .or_else(|| {
                scan.attr("date")
                    .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                    .zip(
                        scan.attr("time")
                            .and_then(|t| NaiveTime::parse_from_str(t, "%H:%M:%S").ok()),
                    )
            })
            .map(|(d, t)| d.and_time(t).and_utc());
        let step_m = num(get(s, "rangestep")).unwrap_or(1.0) * 1000.0;
        let start_m = num(get(s, "start_range")).unwrap_or(0.0) * 1000.0;
        sweeps.push((
            time,
            PolarSweep {
                fixed_angle: posangle,
                rays: moving
                    .iter()
                    .map(|&a| Ray {
                        time_ms: time.map(|t| t.timestamp_millis()).unwrap_or(0),
                        azimuth: if rhi { posangle } else { a },
                        elevation: if rhi {
                            if a > 180.0 {
                                a - 360.0
                            } else {
                                a
                            }
                        } else {
                            posangle
                        },
                    })
                    .collect(),
                gates: bins,
                first_gate_m: (start_m + step_m / 2.0) as f32,
                gate_m: step_m as f32,
                fields: vec![Field {
                    slot: 0,
                    name: moment_name(&moment).to_string(),
                    values,
                }],
                positions: Vec::new(),
                mode: Some(if rhi { "rhi" } else { "ppi" }.into()),
            },
        ));
    }
    let shown = moment_name(&moment).to_string();
    let (chosen, _) = polar_build::choose(&[shown.as_str()]);
    let slot = chosen
        .first()
        .map(|c| c.1)
        .ok_or_else(|| anyhow::anyhow!("moment {moment} has no display slot here"))?;
    let time = sweeps
        .iter()
        .filter_map(|s| s.0)
        .min()
        .ok_or_else(|| anyhow::anyhow!("no slice carries a valid date and time"))?;
    let out: Vec<PolarSweep> = sweeps
        .into_iter()
        .map(|(_, mut s)| {
            s.fields[0].slot = slot;
            s
        })
        .collect();
    let mut attributes = vec![
        (
            "Rainbow version".to_string(),
            vol.attr("version").unwrap_or_default().to_string(),
        ),
        (
            "Datetime".to_string(),
            vol.attr("datetime").unwrap_or_default().to_string(),
        ),
        ("Volume type".to_string(), kind.clone()),
        (
            "Scan name".to_string(),
            scan.attr("name").unwrap_or_default().to_string(),
        ),
        ("Sensor".to_string(), name.clone()),
        ("Moment".to_string(), moment.clone()),
        ("Slices".to_string(), out.len().to_string()),
    ];
    for k in ["wavelen", "beamwidth"] {
        if let Some(v) = sv(k) {
            attributes.push((format!("Sensor {k}"), v));
        }
    }
    for (i, s) in slices.iter().enumerate() {
        let raw = s.child("slicedata").and_then(|d| d.child("rawdata"));
        attributes.push((
            format!("Slice {}", i + 1),
            format!(
                "posangle {} · rangestep {} km · {} rays × {} bins · depth {} · {}..{}",
                get(s, "posangle").unwrap_or_default(),
                get(s, "rangestep").unwrap_or_default(),
                raw.and_then(|r| r.attr("rays")).unwrap_or("?"),
                raw.and_then(|r| r.attr("bins")).unwrap_or("?"),
                raw.and_then(|r| r.attr("depth")).unwrap_or("?"),
                raw.and_then(|r| r.attr("min")).unwrap_or("?"),
                raw.and_then(|r| r.attr("max")).unwrap_or("?"),
            ),
        ));
    }
    Ok(Volume {
        source_id: if name.is_empty() {
            "Rainbow".into()
        } else {
            name
        },
        lat,
        lon,
        height_m: alt,
        time,
        object: kind.to_ascii_uppercase(),
        sweeps: out,
        attributes,
        missing: vec![format!("{moment}: code 0 → below threshold (no data).")],
        notes: vec![
            "Rainbow keeps one moment per file; open the other moments' files beside it to see \
             them as their own frames."
                .into(),
            "Ray times are the slice's start time (Rainbow records one time per slice here)."
                .into(),
            "Read from the Rainbow 5 descriptions (wradlib, xradar); no real Rainbow file has \
             been checked against this reader yet. Values use value = min + code·(max−min)/2^depth."
                .into(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn qt(data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(data).unwrap();
        out.extend(z.finish().unwrap());
        out
    }

    /// Two PPI slices (0.5° and 1.5°), 360 rays × 50 bins, 8-bit dBZ in −31.5..95.5:
    /// code = (ray + bin) % 200 + 1, bin 7 of every ray 0 (no data). Angles as start/stop.
    fn file(kind: &str) -> Vec<u8> {
        let (rays, bins) = (360usize, 50usize);
        let mut xml = format!(
            "<?xml version=\"1.0\"?>\n<volume version=\"5.34.16\" datetime=\"2026-12-10T02:00:00\" \
             type=\"{kind}\">\n<sensorinfo type=\"gdrx\" id=\"ASB\" name=\"Testberg\">\
             <lon>8.25</lon><lat>50.5</lat><alt>350.0</alt><wavelen>0.0531</wavelen>\
             <beamwidth>1</beamwidth></sensorinfo>\n<scan name=\"vol.vol\" time=\"02:00:00\" \
             date=\"2026-12-10\">\n"
        );
        let mut blobs: Vec<Vec<u8>> = Vec::new();
        for (n, pos) in [(0usize, 0.5f32), (1, 1.5)] {
            let ids = (blobs.len(), blobs.len() + 1, blobs.len() + 2);
            let start: Vec<u8> = (0..rays)
                .flat_map(|r| {
                    (((r as f64 - 0.5) * 65536.0 / 360.0).rem_euclid(65536.0) as u16).to_be_bytes()
                })
                .collect();
            let stop: Vec<u8> = (0..rays)
                .flat_map(|r| {
                    ((((r as f64 + 0.5) * 65536.0 / 360.0).rem_euclid(65536.0)) as u16)
                        .to_be_bytes()
                })
                .collect();
            let data: Vec<u8> = (0..rays)
                .flat_map(|r| {
                    (0..bins).map(move |b| if b == 7 { 0 } else { ((r + b) % 200 + 1) as u8 })
                })
                .collect();
            blobs.push(qt(&start));
            blobs.push(qt(&stop));
            blobs.push(qt(&data));
            let settings = if n == 0 {
                "<rangestep>0.25</rangestep><start_range>0</start_range>"
            } else {
                ""
            };
            xml += &format!(
                "<slice refid=\"{n}\"><posangle>{pos}</posangle>{settings}\
                 <slicedata time=\"02:00:{:02}\" date=\"2026-12-10\">\
                 <rayinfo refid=\"startangle\" blobid=\"{}\" rays=\"{rays}\" depth=\"16\"/>\
                 <rayinfo refid=\"stopangle\" blobid=\"{}\" rays=\"{rays}\" depth=\"16\"/>\
                 <rawdata blobid=\"{}\" rays=\"{rays}\" type=\"dBZ\" bins=\"{bins}\" min=\"-31.5\" \
                 max=\"95.5\" depth=\"8\"/></slicedata></slice>\n",
                n * 30,
                ids.0,
                ids.1,
                ids.2
            );
        }
        xml += "</scan>\n</volume>\n<!-- END XML -->\n";
        let mut out = xml.into_bytes();
        for (i, b) in blobs.iter().enumerate() {
            out.extend(
                format!(
                    "<BLOB blobid=\"{i}\" size=\"{}\" compression=\"qt\">\n",
                    b.len()
                )
                .bytes(),
            );
            out.extend(b);
            out.extend(b"\n</BLOB>\n");
        }
        out
    }

    #[test]
    fn a_rainbow_volume_reads_back_its_slices_values_and_place() {
        let b = file("vol");
        assert!(sniff(&b));
        let v = read(&b).unwrap();
        assert_eq!(v.source_id, "Testberg");
        assert_eq!((v.lat, v.lon, v.height_m), (50.5, 8.25, 350.0));
        assert_eq!(v.sweeps.len(), 2);
        let s = &v.sweeps[1];
        // The second slice inherits the first's range settings.
        assert_eq!((s.gate_m, s.first_gate_m), (250.0, 125.0));
        assert_eq!(s.fixed_angle, 1.5);
        assert_eq!(s.rays.len(), 360);
        assert!(
            (s.rays[10].azimuth - 10.0).abs() < 0.01,
            "{}",
            s.rays[10].azimuth
        );
        assert!(s.rays[0].azimuth.abs() < 0.01 || (s.rays[0].azimuth - 360.0).abs() < 0.01);
        let f = &s.fields[0];
        assert_eq!((f.slot, f.name.as_str()), (0, "DBZ"));
        let step = 127.0 / 256.0;
        let code = 10 + 3 + 1;
        assert!((f.values[10 * 50 + 3] - (-31.5 + code as f32 * step)).abs() < 1e-4);
        assert!(f.values[10 * 50 + 7].is_nan());
        assert_eq!(s.rays[0].time_ms - v.sweeps[0].rays[0].time_ms, 30_000);
        assert_eq!(v.time.to_rfc3339(), "2026-12-10T02:00:00+00:00");
    }

    #[test]
    fn an_ele_file_is_rhi_and_opens_in_the_rhi_view() {
        let b = file("ele");
        let v = read(&b).unwrap();
        assert_eq!(
            polar_build::sweep_kind(&v.sweeps[0]),
            polar_build::Kind::Rhi
        );
        assert_eq!(v.sweeps[0].rays[0].azimuth, 0.5);
        let o = crate::radar_file::open_rhi(b, "x.ele").unwrap();
        assert_eq!(o.sweeps.len(), 2);
        assert_eq!(o.record.format, crate::radar_file::Format::Rainbow);
    }

    #[test]
    fn a_rainbow_file_opens_through_the_common_path_and_a_cut_one_says_so() {
        let b = file("vol");
        let o = crate::radar_file::open(b.clone(), "2026121002000000dBZ.vol").unwrap();
        assert_eq!(o.record.format, crate::radar_file::Format::Rainbow);
        let e = crate::radar_file::open(b[..b.len() - 500].to_vec(), "cut.vol")
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("cut short") || e.contains("never closes"), "{e}");
        assert!(!sniff(b"<html>"));
        assert!(sniff(b"  <?xml version=\"1.0\"?>\n<volume version=\"5\">"));
    }

    #[test]
    fn the_xml_reader_handles_attributes_text_comments_and_nesting() {
        let doc: &[u8] = b"<a x=\"1\" y='two &amp; three'><!-- c --><b>hi</b><c/></a>tail";
        let (e, end) = parse_xml(doc).unwrap();
        assert_eq!(e.attr("y"), Some("two & three"));
        assert_eq!(e.value("b").as_deref(), Some("hi"));
        assert!(e.child("c").is_some());
        assert_eq!(&doc[end..], b"tail");
        assert!(parse_xml(b"<a><b></a>").is_err());
    }
}

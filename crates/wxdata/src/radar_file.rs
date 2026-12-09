//! Opening a radar file someone hands the app: a local NEXRAD Level II archive or an ODIM_H5
//! polar volume/scan (Open Radar Volume).
//!
//! The decoders already exist ([`crate::level2::decode_volume`], [`crate::odim::decode`]); this
//! is what sits in front of them for a file of unknown origin:
//!
//! - [`sniff`] tells the formats apart by content, never by name — a Level II file arrives as
//!   `.gz`, `.ar2v`, `_V06` or no extension at all, and an ODIM file as `.h5`, `.hdf` or `.odim`.
//! - [`open`] decodes it and, beside the [`Scan`] every display path already reads, keeps a
//!   [`SourceRecord`]: the file's own metadata as written (identifiers, position, times, sweep
//!   geometry, packing and the `how` processing attributes), what each missing-value convention
//!   became, and what the conversion into the app's model changes. Nothing here rewrites the
//!   source; the record is what lets an analyst see what the file said next to what is drawn.
//! - [`group`] puts single-sweep files of one volume (DWD publishes one file per elevation) back
//!   into one volume, and orders everything by observation time, which is never file order.

use crate::level2::Scan;
use chrono::{DateTime, Utc};
use nexrad_model::data::{DataMoment, MomentData, MomentValue, Radial, Sweep};
use std::collections::BTreeMap;

/// The formats this build opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    /// NEXRAD Archive II (`AR2V…`), raw or gzip-wrapped as NCEI and the AWS archive serve it.
    NexradLevel2,
    /// ODIM_H5 (OPERA's HDF5 profile): `PVOL`, `SCAN` or `AZIM` objects.
    OdimH5,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Format::NexradLevel2 => "NEXRAD Level II",
            Format::OdimH5 => "ODIM_H5",
        }
    }
}

/// The HDF5 signature. It may sit at 0, 512, 1024, 2048… (a user block can precede it).
const HDF5_MAGIC: &[u8] = b"\x89HDF\r\n\x1a\n";

/// Which format `head` (the first few KB of a file) is, or `None` for one this build does not
/// read. Content only: a renamed file still opens, and a `.h5` that is not HDF5 is refused here
/// with a clear reason instead of failing somewhere inside a decoder.
pub fn sniff(head: &[u8]) -> Option<Format> {
    if [0usize, 512, 1024, 2048]
        .iter()
        .any(|&o| head.get(o..o + HDF5_MAGIC.len()) == Some(HDF5_MAGIC))
    {
        return Some(Format::OdimH5);
    }
    if head.starts_with(b"AR2V") || head.starts_with(b"ARCHIVE2") {
        return Some(Format::NexradLevel2);
    }
    if head.starts_with(&[0x1f, 0x8b]) {
        // A gzip member: look inside for the Archive II header.
        let mut out = [0u8; 8];
        let mut dec = flate2::read::GzDecoder::new(head);
        if std::io::Read::read_exact(&mut dec, &mut out).is_ok()
            && (out.starts_with(b"AR2V") || out.starts_with(b"ARCHIVE2"))
        {
            return Some(Format::NexradLevel2);
        }
    }
    None
}

/// One sweep as the file describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepRecord {
    /// Fixed (nominal) elevation, degrees.
    pub elevation_deg: f32,
    pub rays: usize,
    /// The longest moment's gate count.
    pub gates: usize,
    /// Gate spacing and centre range of the first gate, metres.
    pub gate_m: f32,
    pub first_gate_m: f32,
    /// The file's own quantity names (`DBZH`, `VRADH`…) or, for Level II, the moment names.
    pub quantities: Vec<String>,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
}

/// What a file said, as written, beside the scan decoded from it.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceRecord {
    pub format: Format,
    pub file_name: String,
    pub size_bytes: u64,
    /// The identifier exactly as the file carries it: an ICAO, or an ODIM `source` string
    /// (`WMO:06477,NOD:bewid,…`).
    pub source_id: String,
    /// The four-character code the model keeps (lossy for ODIM's five-letter `NOD`).
    pub site_code: String,
    pub lat: f64,
    pub lon: f64,
    /// Antenna height above mean sea level, metres, as recorded.
    pub height_m: f64,
    /// Nominal start of the volume or scan.
    pub time: DateTime<Utc>,
    /// End of the last sweep, where the file records it.
    pub end: Option<DateTime<Utc>>,
    /// ODIM `object` (`PVOL`, `SCAN`…), or `VOLUME` for Level II.
    pub object: String,
    pub sweeps: Vec<SweepRecord>,
    /// Original metadata and processing history, `(key, value)` in file order: Level II's volume
    /// header and VCP; ODIM's root and first-dataset `what`/`where`/`how` attributes.
    pub attributes: Vec<(String, String)>,
    /// Missing-value conventions and what each became, with gate counts where the file
    /// distinguishes states the model does not.
    pub missing: Vec<String>,
    /// What the conversion into the app's model changes or drops.
    pub notes: Vec<String>,
}

impl SourceRecord {
    /// The volume's time span: start, and end when known.
    pub fn span(&self) -> (DateTime<Utc>, Option<DateTime<Utc>>) {
        (self.time, self.end)
    }
}

/// A decoded file.
pub struct Opened {
    pub scan: Scan,
    pub record: SourceRecord,
}

/// Decode `bytes` (from a file called `file_name`) as whichever supported format it is.
pub fn open(bytes: Vec<u8>, file_name: &str) -> anyhow::Result<Opened> {
    let size = bytes.len() as u64;
    let format = sniff(&bytes[..bytes.len().min(4096)]).ok_or_else(|| {
        anyhow::anyhow!(
            "not a radar file this build reads (looked for NEXRAD Level II and ODIM_H5){}",
            if bytes.is_empty() {
                " — the file is empty"
            } else {
                ""
            }
        )
    })?;
    match format {
        Format::NexradLevel2 => level2(bytes, file_name, size),
        Format::OdimH5 => odim(bytes, file_name, size),
    }
}

fn level2(bytes: Vec<u8>, file_name: &str, size: u64) -> anyhow::Result<Opened> {
    let header = level2_header(&bytes);
    let scan = crate::level2::decode_volume(bytes)
        .map_err(|e| anyhow::anyhow!("Level II decode failed: {e}"))?;
    let site = scan.site();
    let site_code = site
        .map(|s| s.identifier_string())
        .or_else(|| header.as_ref().map(|h| h.icao.clone()))
        .unwrap_or_default();
    let (lat, lon, height) = match site {
        Some(s) => (
            s.latitude() as f64,
            s.longitude() as f64,
            s.height_meters() as f64 + s.tower_height_meters() as f64,
        ),
        // A truncated file can stop before the volume data message that carries the position;
        // the registry knows every WSR-88D's.
        None => crate::sites::site_by_id(&site_code)
            .map(|e| (e.latitude as f64, e.longitude as f64, e.elevation_meters as f64))
            .ok_or_else(|| {
                anyhow::anyhow!("{site_code}: the file carries no radar position and the id is not a known radar")
            })?,
    };
    let range = scan.time_range();
    let time = header
        .as_ref()
        .and_then(|h| h.time)
        .or(range.map(|r| r.0))
        .ok_or_else(|| anyhow::anyhow!("no volume time in the header or the radials"))?;
    let mut attributes = Vec::new();
    if let Some(h) = &header {
        attributes.push(("Volume header".to_string(), h.tape.clone()));
        attributes.push(("ICAO".to_string(), h.icao.clone()));
        if let Some(t) = h.time {
            attributes.push(("Header time".to_string(), t.to_rfc3339()));
        }
    }
    attributes.push((
        "VCP".to_string(),
        scan.coverage_pattern_number().to_string(),
    ));
    if site.is_none() {
        attributes.push((
            "Position".to_string(),
            "not in the file; taken from the WSR-88D registry".to_string(),
        ));
    }
    let sweeps = scan.sweeps().iter().map(level2_sweep).collect();
    Ok(Opened {
        record: SourceRecord {
            format: Format::NexradLevel2,
            file_name: file_name.to_string(),
            size_bytes: size,
            source_id: header.map(|h| h.icao).unwrap_or_else(|| site_code.clone()),
            site_code,
            lat,
            lon,
            height_m: height,
            time,
            end: range.map(|r| r.1),
            object: "VOLUME".to_string(),
            sweeps,
            attributes,
            missing: vec![
                "Below threshold and range folded are kept as their own gate states.".to_string(),
            ],
            notes: Vec::new(),
        },
        scan,
    })
}

struct Level2Header {
    tape: String,
    icao: String,
    time: Option<DateTime<Utc>>,
}

/// The 24-byte Archive II volume header: `AR2V00nn.` + volume number, then the Julian date and
/// milliseconds of the volume, then the ICAO.
fn level2_header(bytes: &[u8]) -> Option<Level2Header> {
    let mut head = [0u8; 24];
    if bytes.starts_with(&[0x1f, 0x8b]) {
        std::io::Read::read_exact(&mut flate2::read::GzDecoder::new(bytes), &mut head).ok()?;
    } else {
        head.copy_from_slice(bytes.get(..24)?);
    }
    let tape = String::from_utf8_lossy(&head[..12]).trim().to_string();
    let days = u32::from_be_bytes(head[12..16].try_into().ok()?);
    let ms = u32::from_be_bytes(head[16..20].try_into().ok()?);
    let icao = String::from_utf8_lossy(&head[20..24])
        .trim_matches(char::from(0))
        .trim()
        .to_string();
    // Modified Julian: day 1 is 1970-01-01.
    let time = (days > 0)
        .then(|| {
            DateTime::from_timestamp((days as i64 - 1) * 86_400, 0)
                .map(|d| d + chrono::Duration::milliseconds(ms as i64))
        })
        .flatten();
    Some(Level2Header { tape, icao, time })
}

fn moment_of(r: &Radial) -> [(&'static str, Option<&MomentData>); 6] {
    [
        ("REF", r.reflectivity()),
        ("VEL", r.velocity()),
        ("SW", r.spectrum_width()),
        ("ZDR", r.differential_reflectivity()),
        ("PHI", r.differential_phase()),
        ("RHO", r.correlation_coefficient()),
    ]
}

fn level2_sweep(s: &Sweep) -> SweepRecord {
    let mut quantities: Vec<String> = Vec::new();
    let (mut gates, mut gate_m, mut first_m) = (0usize, 0f32, 0f32);
    for r in s.radials() {
        for (name, m) in moment_of(r) {
            if let Some(m) = m {
                if !quantities.iter().any(|q| q == name) {
                    quantities.push(name.to_string());
                }
                if m.gate_count() as usize > gates {
                    gates = m.gate_count() as usize;
                    gate_m = (m.gate_interval_km() * 1000.0) as f32;
                    first_m = (m.first_gate_range_km() * 1000.0) as f32;
                }
            }
        }
    }
    let range = s.time_range();
    SweepRecord {
        elevation_deg: s.elevation_angle_degrees().unwrap_or(0.0),
        rays: s.radials().len(),
        gates,
        gate_m,
        first_gate_m: first_m,
        quantities,
        start: range.map(|r| r.0),
        end: range.map(|r| r.1),
    }
}

fn odim(bytes: Vec<u8>, file_name: &str, size: u64) -> anyhow::Result<Opened> {
    let described = crate::odim::describe(&bytes);
    let (time, scan) =
        crate::odim::decode(bytes).map_err(|e| anyhow::anyhow!("ODIM_H5 decode failed: {e}"))?;
    let d = described.map_err(|e| anyhow::anyhow!("ODIM_H5 metadata: {e}"))?;
    let site = scan
        .site()
        .ok_or_else(|| anyhow::anyhow!("no radar position"))?;
    if d.lat.is_none() || d.lon.is_none() {
        anyhow::bail!("the file has no /where/lat and /where/lon; nowhere to put it on a map");
    }
    Ok(Opened {
        record: SourceRecord {
            format: Format::OdimH5,
            file_name: file_name.to_string(),
            size_bytes: size,
            source_id: d.source,
            site_code: site.identifier_string(),
            lat: d.lat.unwrap_or_default(),
            lon: d.lon.unwrap_or_default(),
            height_m: d.height.unwrap_or_default(),
            time,
            end: d.sweeps.iter().filter_map(|s| s.end).max(),
            object: d.object,
            sweeps: d.sweeps,
            attributes: d.attributes,
            missing: d.missing,
            notes: d.notes,
        },
        scan,
    })
}

/// How a file joins others in one timeline frame.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupKey {
    pub site_code: String,
    /// Position to ~100 m, so two radars that share a four-letter code stay apart.
    pub lat_e3: i64,
    pub lon_e3: i64,
}

impl GroupKey {
    pub fn of(r: &SourceRecord) -> Self {
        GroupKey {
            site_code: r.site_code.clone(),
            lat_e3: (r.lat * 1000.0).round() as i64,
            lon_e3: (r.lon * 1000.0).round() as i64,
        }
    }
}

/// One frame of a local timeline: indices into the opened list that make it up.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub key: GroupKey,
    pub time: DateTime<Utc>,
    pub members: Vec<usize>,
}

/// What [`group`] could not use.
#[derive(Debug, Clone, PartialEq)]
pub struct Duplicate {
    pub index: usize,
    pub same_as: usize,
}

/// Arrange decoded files into frames: one per radar per volume time, oldest first.
///
/// Single-sweep ODIM `SCAN` files that share a radar and a volume start are one volume, as DWD
/// publishes them. Any other second file with the same radar and time is the same volume twice
/// and is reported, not stacked.
pub fn group(records: &[&SourceRecord]) -> (Vec<Frame>, Vec<Duplicate>) {
    let mut frames: BTreeMap<(DateTime<Utc>, GroupKey), Vec<usize>> = BTreeMap::new();
    let mut dups = Vec::new();
    for (i, r) in records.iter().enumerate() {
        let slot = frames.entry((r.time, GroupKey::of(r))).or_default();
        let single = |r: &SourceRecord| r.object == "SCAN";
        match slot.first() {
            Some(&first) if !(single(r) && single(records[first])) => {
                dups.push(Duplicate {
                    index: i,
                    same_as: first,
                });
            }
            // Two copies of one elevation are one elevation.
            Some(_)
                if slot.iter().any(|&j| {
                    records[j].sweeps.first().map(|s| s.elevation_deg)
                        == r.sweeps.first().map(|s| s.elevation_deg)
                        && records[j].sweeps.first().map(|s| &s.quantities)
                            == r.sweeps.first().map(|s| &s.quantities)
                }) =>
            {
                dups.push(Duplicate {
                    index: i,
                    same_as: slot[0],
                });
            }
            _ => slot.push(i),
        }
    }
    let frames = frames
        .into_iter()
        .map(|((time, key), members)| Frame { key, time, members })
        .collect();
    (frames, dups)
}

/// Join single-sweep scans of one volume, lowest elevation first. Two files of the same
/// elevation (different moments, as DWD splits them) become one sweep.
pub fn merge(mut scans: Vec<Scan>) -> anyhow::Result<Scan> {
    if scans.len() == 1 {
        return Ok(scans.pop().expect("one"));
    }
    let site = scans
        .iter()
        .find_map(|s| s.site().cloned())
        .ok_or_else(|| anyhow::anyhow!("no radar position"))?;
    let vcp = scans
        .first()
        .ok_or_else(|| anyhow::anyhow!("nothing to merge"))?
        .coverage_pattern()
        .clone();
    let mut by_elev: Vec<(f32, Vec<Sweep>)> = Vec::new();
    for scan in &scans {
        for s in scan.sweeps() {
            let e = s.elevation_angle_degrees().unwrap_or(0.0);
            match by_elev
                .iter_mut()
                .find(|(x, v)| (x - e).abs() < 0.05 && v[0].radials().len() == s.radials().len())
            {
                Some((_, v)) => v.push(s.clone()),
                None => by_elev.push((e, vec![s.clone()])),
            }
        }
    }
    let parts = by_elev
        .into_iter()
        .map(|(e, v)| (e, crate::dwd::merge(&v[0], &v[1..])))
        .collect();
    Ok(Scan::with_site(site, vcp, crate::dwd::assemble(parts)))
}

/// Count each gate state in a moment, for a record's missing-value line.
pub fn gate_states(m: &MomentData) -> (usize, usize, usize) {
    let (mut below, mut folded, mut value) = (0, 0, 0);
    for v in m.iter() {
        match v {
            MomentValue::BelowThreshold => below += 1,
            MomentValue::RangeFolded => folded += 1,
            MomentValue::Value(_) => value += 1,
        }
    }
    (below, folded, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(rel: &str) -> Vec<u8> {
        std::fs::read(format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"))).expect(rel)
    }

    #[test]
    fn formats_are_told_apart_by_content_not_name() {
        assert_eq!(
            sniff(&read("../hdf5lite/tests/data/bewid.h5")),
            Some(Format::OdimH5)
        );
        assert_eq!(
            sniff(&read("tests/data/corpus/mayfield-2021-first-records.ar2")),
            Some(Format::NexradLevel2)
        );
        assert_eq!(sniff(b"{\"type\":\"FeatureCollection\"}"), None);
        assert_eq!(sniff(&[]), None);
        // A gzip of something that is not Archive II is not Level II.
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, b"hello, not a radar").unwrap();
        assert_eq!(sniff(&gz.finish().unwrap()), None);
    }

    #[test]
    fn an_odim_volume_keeps_what_the_file_said() {
        let o = open(read("../hdf5lite/tests/data/bewid.h5"), "bewid.h5").expect("open");
        let r = &o.record;
        assert_eq!(r.format, Format::OdimH5);
        assert_eq!(r.object, "PVOL");
        // The full source string survives the four-letter truncation the model needs.
        assert!(r.source_id.contains("bewid"), "{}", r.source_id);
        assert_eq!(r.site_code, "BEWI");
        assert!((r.lat - 49.9143).abs() < 1e-3);
        assert_eq!(r.time.to_rfc3339(), "2013-04-29T04:30:00+00:00");
        let elev: Vec<f32> = r.sweeps.iter().map(|s| s.elevation_deg).collect();
        assert_eq!(elev, vec![0.3, 0.9, 1.8, 3.3, 6.0]);
        assert_eq!(r.sweeps[0].rays, 360);
        assert_eq!(r.sweeps[0].gates, 960);
        assert_eq!(r.sweeps[0].gate_m, 250.0);
        assert!(r.sweeps[0].quantities.contains(&"DBZH".to_string()));
        // Packing and both reserved levels are on record, with their gate counts.
        assert!(
            r.missing.iter().any(|m| m.contains("undetect")),
            "{:?}",
            r.missing
        );
        assert!(
            r.missing.iter().any(|m| m.contains("nodata")),
            "{:?}",
            r.missing
        );
        assert!(
            r.attributes.iter().any(|(k, _)| k.starts_with("what/")),
            "{:?}",
            r.attributes
        );
        assert_eq!(o.scan.sweeps().len(), 5);
    }

    #[test]
    fn a_truncated_level_ii_file_opens_with_its_header_and_position() {
        let o = open(
            read("tests/data/corpus/mayfield-2021-first-records.ar2"),
            "mayfield.ar2",
        )
        .expect("open");
        let r = &o.record;
        assert_eq!(r.format, Format::NexradLevel2);
        assert_eq!(r.source_id, "KPAH");
        assert!(r
            .attributes
            .iter()
            .any(|(k, v)| k == "Volume header" && v.starts_with("AR2V")));
        assert_eq!(r.time.date_naive().to_string(), "2021-12-11");
        assert!(!r.sweeps.is_empty());
        assert!(r.sweeps[0].quantities.contains(&"REF".to_string()));
        assert!(r.lat > 36.0 && r.lat < 38.0, "{}", r.lat);
    }

    #[test]
    fn corrupt_and_foreign_files_fail_with_a_reason_not_a_panic() {
        let e = open(Vec::new(), "empty.h5").err().unwrap().to_string();
        assert!(e.contains("empty"), "{e}");
        assert!(open(b"not radar".to_vec(), "x.ar2v").is_err());
        // Valid magic, then garbage.
        let mut h5 = read("../hdf5lite/tests/data/bewid.h5");
        h5.truncate(3000);
        assert!(open(h5, "cut.h5").is_err());
        let mut l2 = read("tests/data/corpus/mayfield-2021-first-records.ar2");
        l2.truncate(30);
        assert!(open(l2, "cut.ar2").is_err());
        let mut flipped = read("../hdf5lite/tests/data/bewid.h5");
        for b in flipped.iter_mut().skip(600).step_by(97) {
            *b ^= 0x5a;
        }
        let _ = open(flipped, "flipped.h5"); // any answer but a panic
    }

    #[test]
    fn single_sweep_files_of_one_volume_become_one_frame_in_elevation_order() {
        let a = open(read("tests/data/dwd-boo-tilt05.h5"), "t05.h5").expect("t05");
        let b = open(read("tests/data/dwd-boo-tilt00.h5"), "t00.h5").expect("t00");
        assert_eq!(a.record.object, "SCAN");
        let (frames, dups) = group(&[&a.record, &b.record]);
        assert!(dups.is_empty(), "{dups:?}");
        assert_eq!(frames.len(), 1, "{frames:?}");
        assert_eq!(frames[0].members, vec![0, 1]);
        let merged = merge(vec![a.scan, b.scan]).expect("merge");
        let e: Vec<f32> = merged
            .sweeps()
            .iter()
            .map(|s| s.elevation_angle_degrees().unwrap())
            .collect();
        assert_eq!(e.len(), 2);
        assert!(e[0] < e[1], "{e:?}");
    }

    #[test]
    fn frames_run_in_observation_time_whatever_order_files_arrive_in() {
        let mk = |site: &str, secs: i64, object: &str| SourceRecord {
            format: Format::NexradLevel2,
            file_name: format!("{site}{secs}"),
            size_bytes: 0,
            source_id: site.into(),
            site_code: site.into(),
            lat: 35.3,
            lon: -97.3,
            height_m: 400.0,
            time: DateTime::from_timestamp(secs, 0).unwrap(),
            end: None,
            object: object.into(),
            sweeps: Vec::new(),
            attributes: Vec::new(),
            missing: Vec::new(),
            notes: Vec::new(),
        };
        let late = mk("KTLX", 2000, "VOLUME");
        let early = mk("KTLX", 1000, "VOLUME");
        let again = mk("KTLX", 1000, "VOLUME");
        let (frames, dups) = group(&[&late, &early, &again]);
        assert_eq!(
            frames.iter().map(|f| f.members[0]).collect::<Vec<_>>(),
            vec![1, 0]
        );
        assert_eq!(
            dups,
            vec![Duplicate {
                index: 2,
                same_as: 1
            }]
        );
    }

    #[test]
    fn a_file_radar_never_borrows_a_live_radars_identity() {
        use crate::sites::{network, register_local, site_by_id, Network};
        let id = register_local("KTLX", "file", 35.333, -97.278, 384.0);
        assert_eq!(id, "KTLX-F");
        assert_eq!(network(id), Network::Local);
        assert_eq!(
            network("KTLX"),
            Network::Nexrad,
            "the live radar is untouched"
        );
        assert_eq!(register_local("ktlx", "again", 35.333, -97.278, 384.0), id);
        // Same code, elsewhere: a different radar.
        let other = register_local("KTLX", "moved", 36.0, -97.0, 384.0);
        assert_eq!(other, "KTLX-F2");
        assert!((site_by_id(other).unwrap().latitude - 36.0).abs() < 1e-4);
    }
}

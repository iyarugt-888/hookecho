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
    /// CF/Radial 1.x or 2, NetCDF classic or NetCDF-4.
    CfRadial,
    /// Universal Format, with or without Fortran record padding.
    Uf,
    /// Vaisala SIGMET/IRIS RAW product.
    Sigmet,
    /// NCAR DORADE sweep file.
    Dorade,
    /// Gematronik / Leonardo Rainbow 5 (`.vol`, `.azi`, `.ele`).
    Rainbow,
    /// GAMIC HDF5 (MURAN / ENIGMA).
    Gamic,
    /// A NEXRAD Level III digital radial product (one tilt of one moment).
    NexradLevel3,
}

impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Format::NexradLevel2 => "NEXRAD Level II",
            Format::OdimH5 => "ODIM_H5",
            Format::CfRadial => "CF/Radial",
            Format::Uf => "UF",
            Format::Sigmet => "SIGMET/IRIS RAW",
            Format::Dorade => "DORADE",
            Format::Rainbow => "Rainbow 5",
            Format::Gamic => "GAMIC HDF5",
            Format::NexradLevel3 => "NEXRAD Level III",
        }
    }
}

/// Which format `head` (the first few KB of a file) is, or `None` for one this build does not
/// read. Content only: a renamed file still opens, and a `.h5` that is not HDF5 is refused here
/// with a clear reason instead of failing somewhere inside a decoder.
///
/// An HDF5 file is reported as ODIM_H5 here; [`open`] reads its attributes to tell a NetCDF-4
/// CF/Radial file apart. A classic NetCDF file is CF/Radial.
pub fn sniff(head: &[u8]) -> Option<Format> {
    if crate::ncread::is_hdf5(head) {
        return Some(Format::OdimH5);
    }
    if crate::ncread::is_classic(head) {
        return Some(Format::CfRadial);
    }
    if head.starts_with(b"AR2V") || head.starts_with(b"ARCHIVE2") {
        return Some(Format::NexradLevel2);
    }
    if crate::uf::sniff(head) {
        return Some(Format::Uf);
    }
    if crate::sigmet::sniff(head) {
        return Some(Format::Sigmet);
    }
    if crate::dorade::sniff(head) {
        return Some(Format::Dorade);
    }
    if crate::rainbow::sniff(head) {
        return Some(Format::Rainbow);
    }
    if crate::level3_file::sniff(head) {
        return Some(Format::NexradLevel3);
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

/// A NEXRAD real-time chunk as the Unidata chunks bucket names it: `YYYYMMDD-HHMMSS-NNN-T`, where
/// the date and time are the volume's start, `NNN` the chunk's place in it and `T` its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkName {
    /// `YYYYMMDD-HHMMSS`: the same for every chunk of one volume.
    pub volume: String,
    pub sequence: u16,
    /// `S` (start, with the Archive II header), `I` (intermediate) or `E` (end).
    pub kind: char,
}

/// Read a chunk's name (the last path part of `name`); `None` for any other file.
pub fn chunk_name(name: &str) -> Option<ChunkName> {
    let leaf = name.rsplit(['/', '\\']).next()?;
    let b = leaf.as_bytes();
    if b.len() != 21 || b[8] != b'-' || b[15] != b'-' || b[19] != b'-' {
        return None;
    }
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if !(digits(0..8) && digits(9..15) && digits(16..19)) {
        return None;
    }
    let kind = b[20] as char;
    if !matches!(kind, 'S' | 'I' | 'E') {
        return None;
    }
    Some(ChunkName {
        volume: leaf[..15].to_string(),
        sequence: leaf[16..19].parse().ok()?,
        kind,
    })
}

/// Whether bytes begin like an intermediate or end chunk: an LDM record's size, then bzip2.
pub fn is_level2_record(head: &[u8]) -> bool {
    head.len() >= 7 && &head[4..7] == b"BZh"
}

/// What joining one volume's chunks found, for the file's notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkJoin {
    pub first: u16,
    pub last: u16,
    pub count: usize,
    /// Sequence numbers between the first and last that were not given.
    pub missing: Vec<u16>,
    /// Whether the end chunk was among them.
    pub ended: bool,
}

impl ChunkJoin {
    /// The note a joined volume carries: what it was made from, and what is absent.
    pub fn notes(&self) -> Vec<String> {
        let mut out = vec![format!(
            "joined from {} NEXRAD real-time chunks ({:03}–{:03}) in sequence order; \
             concatenated chunks are the Archive II volume byte for byte",
            self.count, self.first, self.last
        )];
        if !self.missing.is_empty() {
            out.push(format!(
                "chunks missing: {} — the sweeps they carried are absent or cut short",
                runs(&self.missing)
            ));
        }
        if !self.ended {
            out.push(
                "no end chunk: the volume was still being written, or the rest was not given"
                    .into(),
            );
        }
        out
    }
}

/// "2, 5–9": sequence numbers as runs.
fn runs(n: &[u16]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < n.len() {
        let mut j = i;
        while j + 1 < n.len() && n[j + 1] == n[j] + 1 {
            j += 1;
        }
        out.push(if i == j {
            format!("{:03}", n[i])
        } else {
            format!("{:03}–{:03}", n[i], n[j])
        });
        i = j + 1;
    }
    out.join(", ")
}

/// Check one volume's chunks (`(name, head)` in any order) and say in which order to join them.
/// Refused when there is no start chunk (it carries the volume header and site), when two
/// chunks claim one place, or when one is not shaped like its kind.
pub fn plan_chunks(parts: &[(ChunkName, &[u8])]) -> anyhow::Result<(Vec<usize>, ChunkJoin)> {
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by_key(|&i| parts[i].0.sequence);
    for w in order.windows(2) {
        if parts[w[0]].0.sequence == parts[w[1]].0.sequence {
            anyhow::bail!("chunk {:03} given twice", parts[w[0]].0.sequence);
        }
    }
    let first = *order.first().ok_or_else(|| anyhow::anyhow!("no chunks"))?;
    if parts[first].0.kind != 'S' {
        anyhow::bail!(
            "no start chunk ({:03}-S): it holds the volume header and the radar's identity, so \
             the other {} chunk(s) cannot be placed",
            1,
            parts.len()
        );
    }
    for &i in &order {
        let (n, head) = &parts[i];
        let ok = if n.kind == 'S' {
            head.starts_with(b"AR2")
        } else {
            is_level2_record(head)
        };
        if !ok {
            anyhow::bail!(
                "chunk {:03}-{} is not a NEXRAD real-time chunk inside",
                n.sequence,
                n.kind
            );
        }
    }
    let seqs: Vec<u16> = order.iter().map(|&i| parts[i].0.sequence).collect();
    let (lo, hi) = (seqs[0], *seqs.last().expect("one"));
    let missing = (lo..=hi).filter(|s| !seqs.contains(s)).collect();
    let ended = order.iter().any(|&i| parts[i].0.kind == 'E');
    Ok((
        order,
        ChunkJoin {
            first: lo,
            last: hi,
            count: seqs.len(),
            missing,
            ended,
        },
    ))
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
            "not a radar file this build reads (looked for NEXRAD Level II and Level III, ODIM_H5, CF/Radial, SIGMET/IRIS, UF, DORADE, Rainbow 5 and GAMIC HDF5){}",
            if bytes.is_empty() {
                " — the file is empty"
            } else {
                ""
            }
        )
    })?;
    match format {
        Format::NexradLevel2 => level2(bytes, file_name, size),
        // `sniff` reports every HDF5 file as ODIM; the content decides.
        Format::Gamic | Format::OdimH5 if is_gamic(&bytes) => {
            let v = gamic_volume(bytes)?;
            polar(Format::Gamic, v, file_name, size)
        }
        Format::OdimH5 if !is_odim(&bytes) => cfradial(bytes, file_name, size),
        Format::OdimH5 => odim(bytes, file_name, size),
        Format::Gamic => anyhow::bail!("an HDF5 file, but not laid out as GAMIC"),
        Format::CfRadial => cfradial(bytes, file_name, size),
        Format::Uf => {
            let v = crate::uf::read(&bytes).map_err(|e| anyhow::anyhow!("UF: {e}"))?;
            drop(bytes);
            polar(Format::Uf, v, file_name, size)
        }
        Format::Sigmet => {
            let v = crate::sigmet::read(&bytes).map_err(|e| anyhow::anyhow!("SIGMET: {e:#}"))?;
            drop(bytes);
            polar(Format::Sigmet, v, file_name, size)
        }
        Format::Dorade => {
            let v = crate::dorade::read(&bytes).map_err(|e| anyhow::anyhow!("DORADE: {e:#}"))?;
            drop(bytes);
            polar(Format::Dorade, v, file_name, size)
        }
        Format::NexradLevel3 => {
            let v = crate::level3_file::read(&bytes)
                .map_err(|e| anyhow::anyhow!("NEXRAD Level III: {e:#}"))?;
            drop(bytes);
            polar(Format::NexradLevel3, v, file_name, size)
        }
        Format::Rainbow => {
            let v =
                crate::rainbow::read(&bytes).map_err(|e| anyhow::anyhow!("Rainbow 5: {e:#}"))?;
            drop(bytes);
            polar(Format::Rainbow, v, file_name, size)
        }
    }
}

/// The start of [`open`]'s refusal for a NetCDF projected grid, so a caller can offer
/// [`open_grid`] instead.
pub const IS_GRID: &str = "a projected radar grid";

/// A projected grid beside what the file said.
#[derive(Debug, Clone)]
pub struct OpenedGrid {
    pub record: SourceRecord,
    pub grid: crate::grid::Grid,
}

/// Read a NetCDF (classic or NetCDF-4) projected radar grid: Py-ART `write_grid`, Radx2Grid
/// and other CF gridded radar files. Refused, with the reason, for anything else.
pub fn open_grid(bytes: Vec<u8>, file_name: &str) -> anyhow::Result<OpenedGrid> {
    let size = bytes.len() as u64;
    let nc = crate::ncread::Nc::open(bytes).map_err(|e| anyhow::anyhow!("NetCDF: {e}"))?;
    let grid = crate::grid::read(&nc)?;
    drop(nc);
    let (nx, ny, nz) = grid.dims();
    let mut notes = grid.notes.clone();
    notes.push(format!(
        "Heights (z) are measured from: {}{}.",
        grid.z_datum,
        grid.origin_alt_m
            .map(|a| format!("; origin altitude {a:.0} m MSL"))
            .unwrap_or_default()
    ));

    Ok(OpenedGrid {
        record: SourceRecord {
            format: Format::CfRadial,
            file_name: file_name.to_string(),
            size_bytes: size,
            source_id: grid
                .attributes
                .iter()
                .find(|(k, _)| k == "radar_name" || k == "instrument_name" || k == "title")
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| "grid".into()),
            site_code: String::new(),
            lat: grid.origin_lat,
            lon: grid.origin_lon,
            height_m: grid.origin_alt_m.unwrap_or(0.0),
            time: grid.time,
            end: None,
            object: format!("GRID {nx} × {ny} × {nz}"),
            sweeps: Vec::new(),
            attributes: grid.attributes.clone(),
            missing: vec!["NaN, _FillValue and missing_value cells → no value.".into()],
            notes,
        },
        grid,
    })
}

/// A file's native RHI and vertically pointing sweeps beside what the file said: the sweeps
/// the plan-position views cannot show, each kept as measured in a type of its own.
#[derive(Debug, Clone)]
pub struct OpenedRhi {
    pub record: SourceRecord,
    pub sweeps: Vec<crate::rhi::RhiSweep>,
    /// Vertically pointing (stare) sweeps, drawn as time × height.
    pub profiles: Vec<crate::profiler::Profile>,
}

/// The RHI sweeps of a CF/Radial, SIGMET/IRIS or UF file, as measured. Refused, with the reason,
/// for a file that holds none or for a format whose readers here are plan-position only
/// (Level II and ODIM).
pub fn open_rhi(bytes: Vec<u8>, file_name: &str) -> anyhow::Result<OpenedRhi> {
    let size = bytes.len() as u64;
    let format = sniff(&bytes[..bytes.len().min(4096)])
        .ok_or_else(|| anyhow::anyhow!("not a radar file this build reads"))?;
    let (format, volume) = match format {
        Format::CfRadial => (Format::CfRadial, cfradial_volume(bytes)?),
        Format::Gamic | Format::OdimH5 if is_gamic(&bytes) => {
            (Format::Gamic, gamic_volume(bytes)?)
        }
        Format::OdimH5 if !is_odim(&bytes) => (Format::CfRadial, cfradial_volume(bytes)?),
        Format::Uf => (
            Format::Uf,
            crate::uf::read(&bytes).map_err(|e| anyhow::anyhow!("UF: {e}"))?,
        ),
        Format::Sigmet => (
            Format::Sigmet,
            crate::sigmet::read(&bytes).map_err(|e| anyhow::anyhow!("SIGMET: {e:#}"))?,
        ),
        Format::Dorade => (
            Format::Dorade,
            crate::dorade::read(&bytes).map_err(|e| anyhow::anyhow!("DORADE: {e:#}"))?,
        ),
        Format::Rainbow => (
            Format::Rainbow,
            crate::rainbow::read(&bytes).map_err(|e| anyhow::anyhow!("Rainbow 5: {e:#}"))?,
        ),
        Format::NexradLevel2 | Format::NexradLevel3 | Format::OdimH5 | Format::Gamic => anyhow::bail!(
            "{}: RHI sweeps are read from CF/Radial, SIGMET/IRIS, UF, DORADE, Rainbow 5 and GAMIC files",
            format.label()
        ),
    };
    let records: Vec<SweepRecord> = volume
        .sweeps
        .iter()
        .map(crate::polar_build::record)
        .collect();
    let sweeps: Vec<crate::rhi::RhiSweep> = volume
        .sweeps
        .iter()
        .enumerate()
        .filter(|(_, s)| crate::polar_build::sweep_kind(s) == crate::polar_build::Kind::Rhi)
        .map(|(i, s)| crate::rhi::RhiSweep {
            number: i + 1,
            fixed_azimuth_deg: s.fixed_angle,
            sweep: s.clone(),
        })
        .collect();
    let profiles: Vec<crate::profiler::Profile> = volume
        .sweeps
        .iter()
        .enumerate()
        .filter(|(_, s)| crate::polar_build::sweep_kind(s) == crate::polar_build::Kind::Stare)
        .filter(|(_, s)| !s.rays.is_empty() && s.gates > 0)
        .map(|(i, s)| crate::profiler::Profile::new(i + 1, s.clone()))
        .collect();
    if sweeps.is_empty() && profiles.is_empty() {
        anyhow::bail!(
            "{}: the file holds no RHI or vertically pointing sweep",
            format.label()
        );
    }
    let code = crate::polar_build::site_code(&volume.source_id);
    let mut notes = volume.notes;
    if !profiles.is_empty() {
        notes.push(format!(
            "{} vertically pointing sweep(s) shown as time × height: each column reads the ray \
             nearest its time, each row the gate whose centre height is under it; gaps between \
             rays stay empty.",
            profiles.len()
        ));
    }
    if !sweeps.is_empty() {
        notes.push(format!(
        "{} RHI sweep(s) shown as measured: each panel cell reads the nearest ray within half          the ray spacing and the gate under it; nothing is interpolated or re-packed.",
        sweeps.len()
    ));
    }
    Ok(OpenedRhi {
        record: SourceRecord {
            format,
            file_name: file_name.to_string(),
            size_bytes: size,
            site_code: String::from_utf8_lossy(&code).to_string(),
            source_id: volume.source_id,
            lat: volume.lat,
            lon: volume.lon,
            height_m: volume.height_m,
            time: volume.time,
            end: records.iter().filter_map(|r| r.end).max(),
            object: volume.object,
            sweeps: records,
            attributes: volume.attributes,
            missing: volume.missing,
            notes,
        },
        sweeps,
        profiles,
    })
}

fn cfradial_volume(bytes: Vec<u8>) -> anyhow::Result<crate::polar_build::Volume> {
    let nc = crate::ncread::Nc::open(bytes).map_err(|e| anyhow::anyhow!("NetCDF: {e}"))?;
    if !crate::cfradial_read::is_cfradial(&nc) {
        anyhow::bail!("a NetCDF file, but not CF/Radial");
    }
    crate::cfradial_read::read(&nc).map_err(|e| anyhow::anyhow!("CF/Radial: {e}"))
}

/// An HDF5 file is ODIM unless its root says CF/Radial (or its layout does).
fn is_gamic(bytes: &[u8]) -> bool {
    hdf5lite::File::open(bytes.to_vec()).is_ok_and(|f| crate::gamic::is_gamic(&f))
}

fn gamic_volume(bytes: Vec<u8>) -> anyhow::Result<crate::polar_build::Volume> {
    let f = hdf5lite::File::open(bytes).map_err(|e| anyhow::anyhow!("HDF5: {e}"))?;
    crate::gamic::read(&f).map_err(|e| anyhow::anyhow!("GAMIC HDF5: {e:#}"))
}

fn is_odim(bytes: &[u8]) -> bool {
    let Ok(f) = hdf5lite::File::open(bytes.to_vec()) else {
        return true;
    };
    let conv = f
        .attributes("")
        .ok()
        .and_then(|a| {
            a.get("Conventions")
                .and_then(|v| v.as_str().map(str::to_string))
        })
        .unwrap_or_default();
    if conv.contains("ODIM") {
        return true;
    }
    !crate::cfradial_read::is_cfradial(&crate::ncread::Nc::Hdf(f))
}

fn cfradial(bytes: Vec<u8>, file_name: &str, size: u64) -> anyhow::Result<Opened> {
    let nc = crate::ncread::Nc::open(bytes).map_err(|e| anyhow::anyhow!("NetCDF: {e}"))?;
    if !crate::cfradial_read::is_cfradial(&nc) {
        if crate::grid::is_grid(&nc) {
            anyhow::bail!(
                "{IS_GRID}: no rays to put on the timeline; it opens in the projected grid view"
            );
        }
        anyhow::bail!(
            "a NetCDF file, but not CF/Radial (Conventions {:?}) nor a projected radar grid",
            nc.global_text("Conventions").unwrap_or_default()
        );
    }
    let volume = crate::cfradial_read::read(&nc).map_err(|e| anyhow::anyhow!("CF/Radial: {e}"))?;
    drop(nc);
    polar(Format::CfRadial, volume, file_name, size)
}

/// A decoded non-Level-II, non-ODIM file: pack it and keep its record.
fn polar(
    format: Format,
    volume: crate::polar_build::Volume,
    file_name: &str,
    size: u64,
) -> anyhow::Result<Opened> {
    let d = crate::polar_build::assemble(volume)
        .map_err(|e| anyhow::anyhow!("{}: {e}", format.label()))?;
    Ok(Opened {
        record: SourceRecord {
            format,
            file_name: file_name.to_string(),
            size_bytes: size,
            source_id: d.source_id,
            site_code: d.site_code,
            lat: d.lat,
            lon: d.lon,
            height_m: d.height_m,
            time: d.time,
            end: d.end,
            object: d.object,
            sweeps: d.sweeps,
            attributes: d.attributes,
            missing: d.missing,
            notes: d.notes,
        },
        scan: d.scan,
    })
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

/// The same scan at another radar position (a position set by hand); identifier, scan strategy
/// and sweeps unchanged.
pub fn with_position(scan: Scan, lat: f64, lon: f64, height_m: f64) -> Scan {
    let code = scan.site().map(|s| *s.identifier()).unwrap_or(*b"????");
    Scan::with_site(
        nexrad_model::meta::Site::new(
            code,
            lat as f32,
            lon as f32,
            height_m.clamp(i16::MIN as f64, i16::MAX as f64).round() as i16,
            0,
        ),
        scan.coverage_pattern().clone(),
        scan.sweeps().to_vec(),
    )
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

    #[test]
    fn a_cfradial_ppi_from_another_tool_opens_with_its_metadata() {
        let o = open(
            read("tests/data/pyart/example_cfradial_ppi.nc"),
            "example_cfradial_ppi.nc",
        )
        .expect("open");
        let r = &o.record;
        assert_eq!(r.format, Format::CfRadial);
        assert_eq!(r.source_id, "xsapr-sgp");
        assert_eq!(r.site_code, "XSAP");
        assert!((r.lat - 36.4908).abs() < 1e-3 && (r.lon + 97.5942).abs() < 1e-3);
        assert_eq!(r.height_m, 214.0);
        assert_eq!(r.sweeps.len(), 1);
        assert_eq!((r.sweeps[0].rays, r.sweeps[0].gates), (40, 42));
        assert_eq!(r.sweeps[0].gate_m, 960.0);
        assert_eq!(r.sweeps[0].quantities, vec!["reflectivity_horizontal"]);
        assert!(r
            .attributes
            .iter()
            .any(|(k, v)| k == "history" && v.contains("jhelmus")));
        assert!(r
            .attributes
            .iter()
            .any(|(k, v)| k == "Field reflectivity_horizontal" && v.contains("dBZ")));
        assert!(r.missing.iter().any(|m| m.contains("_FillValue")));
        // The first ray's first gates are the file's values (−6.05, 17.45, 30.85 dBZ).
        let ray = &o.scan.sweeps()[0].radials()[0];
        assert!((ray.azimuth_angle_degrees() - 359.9368).abs() < 1e-3);
        let v = ray.reflectivity().unwrap().values();
        for (i, want) in [-6.05f32, 17.45, 30.85].into_iter().enumerate() {
            assert!(
                matches!(v[i], MomentValue::Value(x) if (x - want).abs() < 0.006),
                "gate {i}: {:?}",
                v[i]
            );
        }
    }

    #[test]
    fn a_native_rhi_is_refused_with_the_reason_until_an_rhi_view_exists() {
        let e = open(
            read("tests/data/pyart/example_cfradial_rhi.nc"),
            "example_cfradial_rhi.nc",
        )
        .err()
        .expect("an RHI-only file has nothing to draw in plan view")
        .to_string();
        assert!(e.contains("RHI") && e.contains("plan-position"), "{e}");
    }

    #[test]
    fn a_cfradial_rhi_opens_as_native_rhi_sweeps() {
        let o = open_rhi(
            read("tests/data/pyart/example_cfradial_rhi.nc"),
            "example_cfradial_rhi.nc",
        )
        .unwrap();
        assert_eq!(o.record.format, Format::CfRadial);
        assert!(!o.sweeps.is_empty());
        for s in &o.sweeps {
            let (lo, hi) = s.elevation_span();
            println!(
                "sweep {} az {:.1} (fixed {:.1}) el {lo:.1}–{hi:.1} rays {} gates {} gate {} m fields {:?}",
                s.number,
                s.azimuth_deg(),
                s.fixed_azimuth_deg,
                s.rays().len(),
                s.sweep.gates,
                s.sweep.gate_m,
                s.field_names()
            );
            assert!(hi - lo >= 5.0, "an RHI tilts");
            assert!((s.max_range_km() - 39.6).abs() < 1e-6);
            assert!((s.fixed_azimuth_deg - 37.3).abs() < 0.1);
            assert!(s.crosses_zenith(), "this file scans horizon to horizon");
            let cs = s.section(0, 200, 100, s.max_range_km(), 12.0).unwrap();
            assert!(cs.dbz.iter().any(Option::is_some));
        }
        assert!(o.record.notes.iter().any(|n| n.contains("nearest ray")));
        // Level II and ODIM are plan-position only here.
        assert!(open_rhi(b"AR2V0006.".to_vec(), "x").is_err());
    }

    #[test]
    fn a_sigmet_rhi_opens_as_native_rhi_sweeps() {
        let o = open_rhi(
            read("tests/data/pyart/example_sigmet_rhi.sigmet"),
            "rhi.sigmet",
        )
        .unwrap();
        assert_eq!(o.record.format, Format::Sigmet);
        for s in &o.sweeps {
            let (lo, hi) = s.elevation_span();
            println!(
                "sigmet sweep {} az {:.1} el {lo:.1}–{hi:.1} rays {} gates {} fields {:?}",
                s.number,
                s.azimuth_deg(),
                s.rays().len(),
                s.sweep.gates,
                s.field_names()
            );
            assert!(hi - lo >= 5.0);
            assert!(
                (s.azimuth_deg() - 37.3).abs() < 0.5,
                "same radar azimuth as the CF/Radial example"
            );
            // Py-ART's example carries 0 dBZ in every gate: read as values, not as missing.
            let v = &s.sweep.fields[0].values;
            assert_eq!(v.len(), 20 * 25);
            assert!(v.iter().all(|x| *x == 0.0));
        }
        // A PPI file has no RHI sweep and says so.
        let e = open_rhi(
            read("tests/data/pyart/example_sigmet_ppi.sigmet"),
            "ppi.sigmet",
        )
        .unwrap_err()
        .to_string();
        assert!(e.contains("no RHI or vertically pointing sweep"), "{e}");
    }

    #[test]
    fn a_netcdf_that_is_not_cfradial_is_refused_by_name() {
        let grid = crate::mrms::MrmsField {
            values: vec![1.0; 4],
            nx: 2,
            ny: 2,
            lon_west: -98.0,
            lon_east: -97.0,
            lat_north: 36.0,
            lat_south: 35.0,
            time: "2013-05-20T20:08:00Z".parse().unwrap(),
        };
        let bytes = crate::netcdf::write(&grid, "x", "x", None, "").unwrap();
        let e = open(bytes, "grid.nc").err().expect("not radar").to_string();
        assert!(e.contains("not CF/Radial"), "{e}");
    }

    #[test]
    fn a_projected_grid_is_refused_from_the_timeline_and_opens_as_a_grid() {
        let b = crate::grid::tests::pyart_grid();
        let e = open(b.clone(), "grid.nc").err().unwrap().to_string();
        assert!(e.contains(IS_GRID), "{e}");
        let g = open_grid(b, "grid.nc").unwrap();
        assert_eq!(g.record.object, "GRID 31 × 21 × 3");
        assert_eq!(g.record.lat, 35.0);
        assert!(g
            .record
            .notes
            .iter()
            .any(|n| n.contains("origin altitude 370 m")));
        assert!(open_grid(read("tests/data/pyart/example_uf_ppi.uf"), "x.uf").is_err());
    }

    #[test]
    fn a_uf_file_opens_with_its_header_values() {
        let o = open(
            read("tests/data/pyart/example_uf_ppi.uf"),
            "example_uf_ppi.uf",
        )
        .expect("open");
        let r = &o.record;
        assert_eq!(r.format, Format::Uf);
        assert!(
            (r.lat - 36.49).abs() < 0.01 && (r.lon + 97.59).abs() < 0.01,
            "{} {}",
            r.lat,
            r.lon
        );
        assert_eq!(r.height_m, 214.0);
        assert_eq!(r.time.to_rfc3339(), "2011-05-20T10:54:16+00:00");
        let s = &r.sweeps[0];
        assert_eq!((s.rays, s.gates), (1, 667));
        assert_eq!((s.first_gate_m, s.gate_m), (30.0, 60.0));
        assert_eq!(s.elevation_deg, 0.5);
        let ray = &o.scan.sweeps()[0].radials()[0];
        assert!((ray.azimuth_angle_degrees() - 359.9375).abs() < 1e-4);
        assert!((ray.elevation_angle_degrees() - 0.484375).abs() < 1e-4);
        let v = ray.reflectivity().unwrap().values();
        assert!(
            matches!(v[0], MomentValue::Value(x) if (x + 6.05).abs() < 0.006),
            "{:?}",
            v[0]
        );
        let phi = ray.differential_phase().unwrap().values();
        assert!(
            matches!(phi[0], MomentValue::Value(x) if (x - 90.0).abs() < 0.006),
            "PH, not KD"
        );
        assert!(
            r.notes.iter().any(|n| n.contains("Not drawn")),
            "{:?}",
            r.notes
        );
    }

    #[test]
    fn a_cut_uf_file_names_the_record_that_ends_early() {
        let b = read("tests/data/pyart/example_uf_ppi.uf");
        let e = open(b[..b.len() / 2].to_vec(), "cut.uf")
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("record 1") && e.contains("file ends"), "{e}");
    }

    #[test]
    fn a_sigmet_ppi_opens_with_its_geometry_and_short_rays_masked() {
        let o = open(
            read("tests/data/pyart/example_sigmet_ppi.sigmet"),
            "x.sigmet",
        )
        .expect("open");
        let r = &o.record;
        assert_eq!(r.format, Format::Sigmet);
        assert!(
            (r.lat - 36.0).abs() < 1.0 && (r.lon + 98.0).abs() < 1.0,
            "{} {}",
            r.lat,
            r.lon
        );
        assert!(
            r.attributes
                .iter()
                .any(|(k, v)| k == "Ground height" && v == "214 m"),
            "{:?}",
            r.attributes
        );
        let s = &r.sweeps[0];
        assert_eq!((s.rays, s.gates), (20, 25));
        assert!((s.elevation_deg - 0.5).abs() < 0.01);
        assert_eq!(r.time.date_naive().to_string(), "2011-05-20");
        let sw = &o.scan.sweeps()[0];
        let near = |az: f32| {
            sw.radials()
                .iter()
                .any(|ray| ((ray.azimuth_angle_degrees() - az + 540.0) % 360.0 - 180.0).abs() < 1.0)
        };
        assert!(near(0.0) && near(180.0));
        // Py-ART's test: the last ray has 15 collected bins; gate 14 is 0 dBZ and 15 on missing.
        let last = sw
            .radials()
            .iter()
            .max_by_key(|r| r.collection_timestamp())
            .unwrap();
        let v = last.reflectivity().unwrap().values();
        assert!(matches!(v[15], MomentValue::BelowThreshold), "{:?}", v[15]);
        assert!(
            r.sweeps[0].quantities.iter().any(|q| q.starts_with("DBZ")),
            "{:?}",
            r.sweeps[0].quantities
        );
    }

    #[test]
    fn a_sigmet_rhi_is_refused_until_an_rhi_view_exists() {
        let e = open(
            read("tests/data/pyart/example_sigmet_rhi.sigmet"),
            "rhi.sigmet",
        )
        .err()
        .unwrap()
        .to_string();
        assert!(e.contains("RHI"), "{e}");
    }

    #[test]
    fn a_cut_sigmet_file_is_refused_with_a_reason() {
        let b = read("tests/data/pyart/example_sigmet_ppi.sigmet");
        let e = open(b[..7000].to_vec(), "cut.sigmet")
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("SIGMET"), "{e}");
    }

    fn chunks() -> Vec<(String, Vec<u8>)> {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/chunks/KTLX-370");
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .expect("chunks")
            .map(|e| e.expect("entry").path())
            .map(|p| {
                (
                    p.file_name().unwrap().to_string_lossy().into_owned(),
                    std::fs::read(p).unwrap(),
                )
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn chunk_names_are_read_and_others_are_not() {
        assert_eq!(
            chunk_name("KTLX/370/20261208-020320-001-S"),
            Some(ChunkName {
                volume: "20261208-020320".into(),
                sequence: 1,
                kind: 'S'
            })
        );
        assert_eq!(
            chunk_name("C:\\x\\20261208-020320-055-E").map(|c| c.sequence),
            Some(55)
        );
        assert_eq!(chunk_name("20261208-020320-055-X"), None);
        assert_eq!(chunk_name("KTLX20261208_020320_V06"), None);
        assert_eq!(chunk_name("20261208-020320-55-E"), None);
    }

    /// Real KTLX chunks of volume 370 (2026-12-08 02:03:20Z, Unidata chunks bucket): the start
    /// chunk and 049–055. Joined, they are an Archive II file with the start's header and the
    /// top sweeps; the missing middle and its meaning are in the notes.
    #[test]
    fn real_chunks_join_into_a_volume_and_say_what_is_missing() {
        let all = chunks();
        assert_eq!(all.len(), 8);
        // Given in reverse, still planned in sequence order.
        let parts: Vec<(ChunkName, &[u8])> = all
            .iter()
            .rev()
            .map(|(n, b)| (chunk_name(n).unwrap(), b.as_slice()))
            .collect();
        let (order, join) = plan_chunks(&parts).expect("plan");
        assert_eq!(parts[order[0]].0.kind, 'S');
        assert_eq!(join.first, 1);
        assert_eq!(join.last, 55);
        assert_eq!(join.count, 8);
        assert_eq!(join.missing, (2..=48).collect::<Vec<u16>>());
        assert!(join.ended);
        let notes = join.notes();
        assert!(notes[1].contains("002–048"), "{notes:?}");
        let joined: Vec<u8> = order.iter().flat_map(|&i| parts[i].1.to_vec()).collect();
        let o = open(joined, "KTLX 20261208-020320").expect("joined volume opens");
        assert_eq!(o.record.format, Format::NexradLevel2);
        assert_eq!(o.record.site_code, "KTLX");
        assert_eq!(
            o.record.time.format("%Y%m%d-%H%M%S").to_string(),
            "20261208-020320"
        );
        assert!(!o.scan.sweeps().is_empty());
        // Only the top of the volume came: the 0.5–3 degree tilts are in the missing chunks.
        let lowest = o
            .scan
            .sweeps()
            .iter()
            .filter_map(|s| s.elevation_angle_degrees())
            .fold(f32::MAX, f32::min);
        assert!(lowest > 3.0, "lowest {lowest}");
    }

    #[test]
    fn chunks_without_a_start_or_twice_over_are_refused() {
        let all = chunks();
        let no_start: Vec<(ChunkName, &[u8])> = all[1..]
            .iter()
            .map(|(n, b)| (chunk_name(n).unwrap(), b.as_slice()))
            .collect();
        let e = plan_chunks(&no_start).unwrap_err().to_string();
        assert!(e.contains("no start chunk"), "{e}");
        let twice: Vec<(ChunkName, &[u8])> = [&all[0], &all[1], &all[1]]
            .iter()
            .map(|(n, b)| (chunk_name(n).unwrap(), b.as_slice()))
            .collect();
        assert!(plan_chunks(&twice)
            .unwrap_err()
            .to_string()
            .contains("given twice"));
        // An intermediate chunk's name on bytes that are not one.
        let fake: Vec<(ChunkName, &[u8])> = vec![
            (chunk_name(&all[0].0).unwrap(), all[0].1.as_slice()),
            (
                chunk_name("20261208-020320-002-I").unwrap(),
                b"not bzip2 at all".as_slice(),
            ),
        ];
        assert!(plan_chunks(&fake)
            .unwrap_err()
            .to_string()
            .contains("not a NEXRAD real-time chunk"));
        assert_eq!(runs(&[2, 3, 4, 7, 9, 10]), "002–004, 007, 009–010");
    }

    #[test]
    fn a_level_iii_file_opens_as_a_one_tilt_volume_with_its_record() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../nexrad-level3/tests/data/n0g_tlx.l3"
        ))
        .unwrap();
        let o = open(bytes, "TLX_N0G_2026_08_27_18_30_40").unwrap();
        assert_eq!(o.record.format, Format::NexradLevel3);
        assert_eq!(o.record.site_code, "KTLX");
        assert_eq!(o.record.sweeps.len(), 1);
        assert!(o
            .record
            .notes
            .iter()
            .any(|n| n.contains("no per-radial time")));
        assert!(o.record.missing.iter().any(|m| m.contains("range folded")));
        assert_eq!(o.scan.sweeps().len(), 1);
        let nst = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../nexrad-level3/tests/data/nst_tlx.l3"
        ))
        .unwrap();
        let e = open(nst, "nst").err().unwrap().to_string();
        assert!(
            e.starts_with("NEXRAD Level III:") && e.contains("storm-attribute"),
            "{e}"
        );
    }
}

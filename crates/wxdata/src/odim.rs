//! ODIM_H5 polar volumes — the format every European weather service speaks.
//!
//! ODIM_H5 is OPERA's exchange format: an HDF5 file with one group per elevation (`dataset1`,
//! `dataset2`, …), one group per moment inside it (`data1`, `data2`, …), and all the metadata in
//! `what`/`where`/`how` group attributes. Gates are stored packed, `value = gain × raw + offset`,
//! with two reserved raw levels: `undetect` for "looked, saw nothing" and `nodata` for "didn't
//! look". Decoding it lands on the same [`Scan`] the NEXRAD path produces, so rendering, palettes,
//! SRV and thresholds treat a European radar exactly like a WSR-88D.
//!
//! [`crate::dwd`] is the live consumer: `opendata.dwd.de` publishes single-sweep ODIM files
//! without registration, one per elevation, and hands the bytes here. Other European volumes are
//! harder to reach — Environment Canada publishes only rendered GIF/CAPPI imagery on Datamart and
//! keeps its ODIM volumes behind HTTP basic auth, and OPERA's own archive is licensed.
//!
//! # Azimuth registration
//!
//! Rays are decoded in file order, azimuth `(i + 0.5) × 360/nrays`, and `a1gate` is deliberately
//! ignored. ODIM's `a1gate` names the ray radiated *first in time*, not the ray pointing north:
//! DWD files carry values like 55 or 247 while `/dataset<n>/how/startazA[0]` is ~0.01°, so ray 0
//! already starts at north. Rotating the sweep by `a1gate` would misregister it by that many
//! degrees. Verified against live DWD volumes; do not "fix" this without checking `startazA`.

use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use hdf5lite::Value;
use nexrad_model::data::{
    MomentData, PulseWidth, Radial, RadialStatus, Scan, Sweep, VolumeCoveragePattern,
};
use nexrad_model::meta::Site;
use std::collections::HashMap;

/// Attributes of one HDF5 group, the shape ODIM metadata always arrives in.
type Attrs = HashMap<String, Value>;

fn num(a: &Attrs, key: &str) -> Option<f64> {
    a.get(key).and_then(Value::as_f64)
}

fn text<'a>(a: &'a Attrs, key: &str) -> Option<&'a str> {
    a.get(key).and_then(Value::as_str)
}

/// Parse ODIM's split date and time attributes (`20130429`, `043000`) into one instant.
fn timestamp(a: &Attrs, date_key: &str, time_key: &str) -> Option<DateTime<Utc>> {
    let d = NaiveDate::parse_from_str(text(a, date_key)?, "%Y%m%d").ok()?;
    let t = NaiveTime::parse_from_str(text(a, time_key)?, "%H%M%S").ok()?;
    Utc.from_utc_datetime(&d.and_time(t)).into()
}

/// Which [`Radial`] slot an ODIM `quantity` belongs in.
///
/// Unlisted quantities (`SQI`, `SNR`, the quality layers, dual-PRF diagnostics) are dropped: the
/// model has nowhere to put them and carrying them as a wrong moment would be worse than nothing.
fn moment_slot(quantity: &str) -> Option<usize> {
    Some(match quantity {
        "DBZH" | "DBZ" | "TH" | "DBZV" | "TV" => 0,
        "VRAD" | "VRADH" | "VRADV" | "VRADDH" => 1,
        "WRAD" | "WRADH" => 2,
        // The `U` forms are the same quantity before clutter filtering, which is how DWD
        // publishes its dual-pol products.
        "ZDR" | "UZDR" => 3,
        "PHIDP" | "UPHIDP" | "KDP" => 4,
        "RHOHV" | "URHOHV" => 5,
        _ => return None,
    })
}

/// One moment of one sweep, already packed into the byte layout [`MomentData`] wants.
struct Moment {
    slot: usize,
    /// `nrays × nbins` gates, big-endian when `word_bits` is 16.
    raw: Vec<u8>,
    scale: f32,
    offset: f32,
    word_bits: u8,
}

/// The `enddate`/`endtime` of the first sweep group, as `YYYYMMDDhhmmss00` — the stamp a DWD
/// filename carries.
///
/// It reads the header only, which is what makes it worth a second open of bytes already decoded:
/// a moment with no `-LATEST-` symlink is otherwise reachable only by downloading a megabyte of
/// directory index to learn one name.
pub fn end_stamp(bytes: Vec<u8>) -> Option<String> {
    stamp_of(&hdf5lite::File::open(bytes).ok()?)
}

/// The sweep end stamp from an already-open file, so a caller that is decoding anyway does not
/// open and parse the same ~190 KB a second time to read two attributes.
fn stamp_of(f: &hdf5lite::File) -> Option<String> {
    let what = f.attributes("dataset1/what").ok()?;
    let (d, t) = (text(&what, "enddate")?, text(&what, "endtime")?);
    // Anything else would name a file that cannot exist; better no velocity than a wild URL.
    (d.len() == 8 && t.len() == 6 && d.bytes().chain(t.bytes()).all(|c| c.is_ascii_digit()))
        .then(|| format!("{d}{t}00"))
}

/// Decode an ODIM_H5 polar volume into a [`Scan`], with the volume's nominal start time.
///
/// Sweeps come out in file order, which ODIM requires to be ascending elevation.
pub fn decode(bytes: Vec<u8>) -> anyhow::Result<(DateTime<Utc>, Scan)> {
    let (time, scan, _) = decode_with_stamp(bytes)?;
    Ok((time, scan))
}

/// The volume's nominal start time, without decoding a single ray.
///
/// The DWD probe only wants to know *which* volume a file belongs to; reading the root `what`
/// group answers that for the cost of an open, where a full decode allocates a `Vec` per ray per
/// moment for a scan it is about to throw away.
pub fn start_time(bytes: Vec<u8>) -> anyhow::Result<DateTime<Utc>> {
    let f = hdf5lite::File::open(bytes).map_err(|e| anyhow::anyhow!("odim: {e}"))?;
    let root_what = f.attributes("what").map_err(|e| anyhow::anyhow!("{e}"))?;
    timestamp(&root_what, "date", "time")
        .ok_or_else(|| anyhow::anyhow!("odim: no usable /what/date and /what/time"))
}

/// [`decode`], plus the sweep end stamp the DWD feed names its dual-pol files by.
pub fn decode_with_stamp(bytes: Vec<u8>) -> anyhow::Result<(DateTime<Utc>, Scan, Option<String>)> {
    let f = hdf5lite::File::open(bytes).map_err(|e| anyhow::anyhow!("odim: {e}"))?;
    let stamp = stamp_of(&f);

    let root_what = f.attributes("what").map_err(|e| anyhow::anyhow!("{e}"))?;
    let object = text(&root_what, "object").unwrap_or_default();
    if object != "PVOL" && object != "SCAN" && object != "AZIM" {
        anyhow::bail!("odim: {object:?} is not a polar volume");
    }
    let time = timestamp(&root_what, "date", "time")
        .ok_or_else(|| anyhow::anyhow!("odim: no usable /what/date and /what/time"))?;
    let root_where = f.attributes("where").map_err(|e| anyhow::anyhow!("{e}"))?;

    // Sweep groups are `dataset<n>`, and `dataset10` must not sort before `dataset2`.
    let mut groups: Vec<(u32, String)> = f
        .names()
        .iter()
        .filter_map(|n| Some((n.strip_prefix("dataset")?.parse().ok()?, n.to_string())))
        .collect();
    groups.sort_unstable();

    let mut sweeps = Vec::new();
    for (i, (_, group)) in groups.iter().enumerate() {
        match sweep(&f, group, i as u8 + 1) {
            Ok(Some(s)) => sweeps.push(s),
            Ok(None) => {}
            // One unreadable elevation shouldn't cost the whole volume.
            Err(e) => log::warn!("odim: skipping {group}: {e}"),
        }
    }
    if sweeps.is_empty() {
        anyhow::bail!("odim: no decodable sweeps");
    }

    let site = Site::new(
        site_identifier(text(&root_what, "source").unwrap_or_default()),
        num(&root_where, "lat").unwrap_or(0.0) as f32,
        num(&root_where, "lon").unwrap_or(0.0) as f32,
        num(&root_where, "height").unwrap_or(0.0) as i16,
        // ODIM's `height` is already the antenna height above sea level; there is no separate
        // tower figure to report.
        0,
    );
    // ODIM carries no VCP: the scan strategy is a free-text `how/task`. Pattern 0 says so rather
    // than borrowing a NEXRAD number that would imply elevations this radar never scanned.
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
    Ok((time, Scan::with_site(site, vcp, sweeps), stamp))
}

/// The four-letter id from an ODIM `source` string, which is comma-separated `KEY:value` pairs.
///
/// The model's identifier is four bytes, so the five-character `NOD` code (`bewid`) is truncated
/// to `BEWI`. That is lossy but stable and legible; the full source string stays in the file.
fn site_identifier(source: &str) -> [u8; 4] {
    let pick = |key: &str| {
        source
            .split(',')
            .find_map(|p| p.strip_prefix(key))
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let id = pick("NOD:").or_else(|| pick("RAD:")).unwrap_or("????");
    let mut out = [b'?'; 4];
    for (o, c) in out.iter_mut().zip(id.bytes()) {
        *o = c.to_ascii_uppercase();
    }
    out
}

/// Build one sweep from a `dataset<n>` group, or `None` when it holds no moment we can use.
fn sweep(f: &hdf5lite::File, group: &str, elevation_number: u8) -> anyhow::Result<Option<Sweep>> {
    let attrs = |p: String| f.attributes(&p).map_err(|e| anyhow::anyhow!("{e}"));
    let w = attrs(format!("{group}/where"))?;
    let (nrays, nbins) = (
        num(&w, "nrays").unwrap_or(0.0) as usize,
        num(&w, "nbins").unwrap_or(0.0) as usize,
    );
    let elevation = num(&w, "elangle").unwrap_or(0.0) as f32;
    let rscale = num(&w, "rscale").unwrap_or(0.0);
    // `rstart` is the one ODIM range field in kilometres, not metres.
    let rstart_m = num(&w, "rstart").unwrap_or(0.0) * 1000.0;
    if nrays == 0 || nbins == 0 || rscale <= 0.0 {
        anyhow::bail!("{group}: nrays={nrays} nbins={nbins} rscale={rscale}");
    }
    // Gate ranges in the model are to the gate's centre; ODIM's are to its near edge.
    let first_gate = (rstart_m + rscale / 2.0) as u16;
    let gate_interval = rscale as u16;

    let what = attrs(format!("{group}/what")).unwrap_or_default();
    let start = timestamp(&what, "startdate", "starttime");

    let mut moments: Vec<Moment> = Vec::new();
    for child in f.children(group).map_err(|e| anyhow::anyhow!("{e}"))? {
        if !child.starts_with("data") || child.starts_with("dataset") {
            continue;
        }
        match moment(f, &format!("{group}/{child}"), nrays * nbins) {
            Ok(Some(m)) => moments.push(m),
            Ok(None) => {}
            Err(e) => log::warn!("odim: skipping {group}/{child}: {e}"),
        }
    }
    if moments.is_empty() {
        return Ok(None);
    }

    let spacing = 360.0 / nrays as f32;
    let radials = (0..nrays)
        .map(|i| {
            let mut slots: [Option<MomentData>; 6] = Default::default();
            for m in &moments {
                let stride = nbins * (m.word_bits as usize / 8);
                let Some(gates) = m.raw.get(i * stride..(i + 1) * stride) else {
                    continue;
                };
                slots[m.slot] = Some(MomentData::from_fixed_point(
                    nbins as u16,
                    first_gate,
                    gate_interval,
                    m.word_bits,
                    m.scale,
                    m.offset,
                    gates.to_vec(),
                ));
            }
            let [refl, vel, sw, zdr, phi, rho] = slots;
            Radial::new(
                start.map(|t| t.timestamp_millis()).unwrap_or(0),
                i as u16,
                // Ray `i` spans one azimuth step starting at `i × spacing`; the model wants its
                // centre.
                (i as f32 + 0.5) * spacing,
                spacing,
                RadialStatus::ScanStart,
                elevation_number,
                elevation,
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
    Ok(Some(Sweep::new(elevation_number, radials)))
}

/// Read one `data<n>` group into packed gate bytes plus the scale and offset that invert
/// ODIM's packing.
fn moment(f: &hdf5lite::File, path: &str, gates: usize) -> anyhow::Result<Option<Moment>> {
    let what = f
        .attributes(&format!("{path}/what"))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let quantity = text(&what, "quantity").unwrap_or_default();
    let Some(slot) = moment_slot(quantity) else {
        return Ok(None);
    };

    let data = format!("{path}/data");
    let ds = f.dataset(&data).map_err(|e| anyhow::anyhow!("{e}"))?;
    let word_bits = match ds.dtype.size_of() {
        1 => 8u8,
        2 => 16,
        n => anyhow::bail!("{path}: {n}-byte gates"),
    };
    let values = f.read_f64(&data).map_err(|e| anyhow::anyhow!("{e}"))?;
    if values.len() < gates {
        anyhow::bail!("{path}: {} gates, expected {gates}", values.len());
    }

    // The model decodes a gate as `(raw − offset) / scale`; ODIM packs it as `gain × raw + off`.
    // Equating the two gives `scale = 1/gain` and `offset = −off/gain`.
    let gain = num(&what, "gain").unwrap_or(1.0);
    if gain == 0.0 {
        anyhow::bail!("{path}: zero gain");
    }
    let (scale, offset) = (1.0 / gain, -num(&what, "offset").unwrap_or(0.0) / gain);

    // Raw 0 means below threshold to the model, which is exactly ODIM's `undetect`. `nodata` has
    // no separate representation, so it collapses onto the same level.
    //
    // ponytail: this also claims raw 1 as "range folded" for every moment, so a genuine gate at
    // level 1 reads as folded. At the usual DBZH packing that level is −31.5 dBZ, below anything
    // that renders. Give ODIM its own gate status if a quantity ever needs level 1 back.
    let undetect = num(&what, "undetect");
    let nodata = num(&what, "nodata");
    let mut raw = Vec::with_capacity(gates * word_bits as usize / 8);
    for &v in &values[..gates] {
        let v = if Some(v) == undetect || Some(v) == nodata || v.is_nan() {
            0
        } else {
            v as u32
        };
        if word_bits == 8 {
            raw.push(v as u8);
        } else {
            raw.extend_from_slice(&(v as u16).to_be_bytes());
        }
    }
    Ok(Some(Moment {
        slot,
        raw,
        scale: scale as f32,
        offset: offset as f32,
        word_bits,
    }))
}

/// An ODIM file's metadata as written, for [`crate::radar_file::SourceRecord`].
pub struct Description {
    pub source: String,
    pub object: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub height: Option<f64>,
    pub sweeps: Vec<crate::radar_file::SweepRecord>,
    pub attributes: Vec<(String, String)>,
    pub missing: Vec<String>,
    pub notes: Vec<String>,
}

fn shown(v: &Value) -> String {
    match v {
        Value::Str(s) => s.clone(),
        Value::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", *n as i64),
        Value::Num(n) => format!("{n}"),
    }
}

/// Read what an ODIM file says about itself without building a scan: identifiers, position,
/// root and first-dataset `what`/`where`/`how`, every sweep's geometry and quantities, and how
/// many gates each reserved level (`undetect`, `nodata`) holds — the decode folds those two onto
/// one state, so this is where the difference survives.
pub fn describe(bytes: &[u8]) -> anyhow::Result<Description> {
    let f = hdf5lite::File::open(bytes.to_vec()).map_err(|e| anyhow::anyhow!("odim: {e}"))?;
    let root = |g: &str| f.attributes(g).unwrap_or_default();
    let (what, wher) = (root("what"), root("where"));
    let mut attributes = Vec::new();
    for g in ["what", "where", "how"] {
        let a = root(g);
        let mut keys: Vec<&String> = a.keys().collect();
        keys.sort();
        for k in keys {
            attributes.push((format!("{g}/{k}"), shown(&a[k])));
        }
    }
    let mut groups: Vec<(u32, String)> = f
        .names()
        .iter()
        .filter_map(|n| Some((n.strip_prefix("dataset")?.parse().ok()?, n.to_string())))
        .collect();
    groups.sort_unstable();
    // Processing attributes of the first sweep (dual-PRF, pulse width, filters…); later sweeps
    // usually repeat them.
    if let Some((_, g)) = groups.first() {
        let a = root(&format!("{g}/how"));
        let mut keys: Vec<&String> = a.keys().collect();
        keys.sort();
        for k in keys {
            attributes.push((format!("{g}/how/{k}"), shown(&a[k])));
        }
    }
    /// quantity, undetect level, nodata level, undetect gates, nodata gates
    type Missing = (String, Option<f64>, Option<f64>, usize, usize);
    let mut missing: Vec<Missing> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut note = |n: String| {
        if !notes.contains(&n) {
            notes.push(n);
        }
    };
    let mut sweeps = Vec::new();
    for (_, g) in &groups {
        let w = root(&format!("{g}/where"));
        let gw = root(&format!("{g}/what"));
        let rscale = num(&w, "rscale").unwrap_or(0.0);
        let mut quantities = Vec::new();
        let mut slots: [Vec<String>; 6] = Default::default();
        for child in f.children(g).unwrap_or_default() {
            if !child.starts_with("data") || child.starts_with("dataset") {
                continue;
            }
            let path = format!("{g}/{child}");
            let dw = root(&format!("{path}/what"));
            let q = text(&dw, "quantity").unwrap_or("?").to_string();
            match moment_slot(&q) {
                Some(s) => slots[s].push(q.clone()),
                None => note(format!(
                    "{q} is kept in the file but not drawn: no matching moment"
                )),
            }
            if q.starts_with('U') && moment_slot(&q).is_some() {
                note(format!(
                    "{q} is the unfiltered (before clutter removal) quantity"
                ));
            }
            if q == "KDP" {
                note("KDP is carried in the differential-phase slot".to_string());
            }
            let (u, n) = (num(&dw, "undetect"), num(&dw, "nodata"));
            let (mut cu, mut cn) = (0, 0);
            if let Ok(vals) = f.read_f64(&format!("{path}/data")) {
                for v in vals {
                    if Some(v) == u {
                        cu += 1;
                    } else if Some(v) == n {
                        cn += 1;
                    }
                }
            }
            match missing.iter_mut().find(|m| m.0 == q) {
                Some(m) => {
                    m.3 += cu;
                    m.4 += cn;
                }
                None => missing.push((q.clone(), u, n, cu, cn)),
            }
            quantities.push(q);
        }
        for s in slots.iter().filter(|s| s.len() > 1) {
            note(format!(
                "{} all read as one moment; {} (listed last) is the one drawn",
                s.join(", "),
                s.last().expect("len > 1")
            ));
        }
        sweeps.push(crate::radar_file::SweepRecord {
            elevation_deg: num(&w, "elangle").unwrap_or(0.0) as f32,
            rays: num(&w, "nrays").unwrap_or(0.0) as usize,
            gates: num(&w, "nbins").unwrap_or(0.0) as usize,
            gate_m: rscale as f32,
            first_gate_m: (num(&w, "rstart").unwrap_or(0.0) * 1000.0 + rscale / 2.0) as f32,
            quantities,
            start: timestamp(&gw, "startdate", "starttime"),
            end: timestamp(&gw, "enddate", "endtime"),
        });
    }
    note(
        "Rays are placed in file order from north; a1gate (first ray in time) is not a rotation"
            .to_string(),
    );
    let lvl = |v: Option<f64>| v.map_or_else(|| "not set".to_string(), |v| format!("{v}"));
    let missing = missing
        .into_iter()
        .map(|(q, u, n, cu, cn)| {
            format!(
                "{q}: undetect = {} ({cu} gates, drawn as no echo); nodata = {} ({cn} gates, \
                 not scanned — also drawn as no echo)",
                lvl(u),
                lvl(n)
            )
        })
        .chain(std::iter::once(
            "Raw level 1 of every quantity reads as range folded (ODIM has no folded level)"
                .to_string(),
        ))
        .collect();
    Ok(Description {
        source: text(&what, "source").unwrap_or_default().to_string(),
        object: text(&what, "object").unwrap_or_default().to_string(),
        lat: num(&wher, "lat"),
        lon: num(&wher, "lon"),
        height: num(&wher, "height"),
        sweeps,
        attributes,
        missing,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexrad_model::data::{DataMoment, MomentValue};

    /// The same Belgian volume hdf5lite's goldens are built from — five sweeps of DBZH.
    fn fixture() -> Vec<u8> {
        let p = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../hdf5lite/tests/data/bewid.h5"
        );
        std::fs::read(p).expect("bewid.h5 fixture")
    }

    #[test]
    fn a_real_volume_decodes_to_a_scan() {
        let (time, scan) = decode(fixture()).expect("decode");
        assert_eq!(time.to_rfc3339(), "2013-04-29T04:30:00+00:00");
        assert_eq!(scan.site().unwrap().identifier_string(), "BEWI");
        assert!((scan.site().unwrap().latitude() - 49.9143).abs() < 1e-4);

        // Five elevations, ascending, exactly as the file lists them.
        let elevations: Vec<f32> = scan
            .sweeps()
            .iter()
            .map(|s| s.radials()[0].elevation_angle_degrees())
            .collect();
        assert_eq!(elevations, vec![0.3, 0.9, 1.8, 3.3, 6.0]);

        let sweep = &scan.sweeps()[0];
        assert_eq!(sweep.radials().len(), 360);
        let r = &sweep.radials()[0];
        assert_eq!(r.azimuth_angle_degrees(), 0.5);
        assert_eq!(r.azimuth_spacing_degrees(), 1.0);
        assert_eq!(r.collection_timestamp(), 1_367_209_800_000);
        assert!(r.velocity().is_none(), "the file carries DBZH only");
    }

    /// gain 0.5 / offset −32 must come back out as dBZ, and the reserved levels as gate status.
    #[test]
    fn gain_and_offset_invert_to_the_original_dbz() {
        let (_, scan) = decode(fixture()).expect("decode");
        let refl = scan.sweeps()[0].radials()[0]
            .reflectivity()
            .expect("reflectivity");
        assert_eq!(refl.gate_count(), 960);
        assert_eq!(refl.gate_interval_km(), 0.25);
        assert_eq!(refl.first_gate_range_km(), 0.125);

        // Raw gates 0,0,0,0,0,0,42,40 from the file: undetect, then 0.5×42−32 and 0.5×40−32.
        let v = refl.values();
        assert_eq!(v[0], MomentValue::BelowThreshold);
        assert_eq!(v[6], MomentValue::Value(-11.0));
        assert_eq!(v[7], MomentValue::Value(-12.0));

        // No gate may decode above the 95 dBZ the packing tops out at, which is what a scale or
        // offset applied the wrong way round would produce.
        for sweep in scan.sweeps() {
            for radial in sweep.radials() {
                for value in radial.reflectivity().unwrap().iter() {
                    if let MomentValue::Value(dbz) = value {
                        assert!((-32.0..=96.0).contains(&dbz), "{dbz} dBZ out of range");
                    }
                }
            }
        }
    }

    #[test]
    fn junk_is_rejected_rather_than_guessed_at() {
        assert!(decode(Vec::new()).is_err());
        assert!(decode(vec![0u8; 4096]).is_err());
        let mut truncated = fixture();
        truncated.truncate(2048);
        assert!(decode(truncated).is_err());
    }
}

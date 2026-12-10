//! Local NEXRAD Level III radial products for Open Radar Volume: the digital single-tilt
//! products a forecaster or a researcher saves from the NWS or the Unidata bucket (N0B, N0G,
//! N0C…), read with the same [`nexrad_level3`] decoder as the live feed.
//!
//! A Level III file is one tilt of one moment, already quantised by the RPG: the reader keeps
//! the RPG's own levels-to-values rule (the product's threshold halfwords) and says so. It has no
//! per-radial time, so every ray carries the product's volume start.

use crate::polar_build::{Field, PolarSweep, Ray, Volume};
use anyhow::{anyhow, bail};
use chrono::{DateTime, Utc};

/// The radial products read here: code, the product's short name, the slot it fills, the
/// moment's name in the file's terms, range-bin length (m), and how its levels decode.
struct Product {
    code: i16,
    name: &'static str,
    slot: usize,
    moment: &'static str,
    gate_m: f32,
    decode: fn(u8, &[i16; 16]) -> Option<f32>,
}

const PRODUCTS: [Product; 10] = [
    Product {
        code: 94,
        name: "DR (N0Q)",
        slot: 0,
        moment: "reflectivity (dBZ)",
        gate_m: 1000.0,
        decode: nexrad_level3::n0b_value,
    },
    Product {
        code: 99,
        name: "DV (N0U)",
        slot: 1,
        moment: "radial velocity (m/s)",
        gate_m: 250.0,
        decode: nexrad_level3::n0g_value,
    },
    Product {
        code: 153,
        name: "Super-res reflectivity (N0B)",
        slot: 0,
        moment: "reflectivity (dBZ)",
        gate_m: 250.0,
        decode: nexrad_level3::n0b_value,
    },
    Product {
        code: 154,
        name: "Super-res velocity (N0G)",
        slot: 1,
        moment: "radial velocity (m/s)",
        gate_m: 250.0,
        decode: nexrad_level3::n0g_value,
    },
    Product {
        code: 159,
        name: "Differential reflectivity (N0X)",
        slot: 3,
        moment: "differential reflectivity (dB)",
        gate_m: 250.0,
        decode: nexrad_level3::scaled_value,
    },
    Product {
        code: 161,
        name: "Correlation coefficient (N0C)",
        slot: 5,
        moment: "correlation coefficient",
        gate_m: 250.0,
        decode: nexrad_level3::scaled_value,
    },
    Product {
        code: 163,
        name: "Specific differential phase (N0K)",
        slot: 4,
        moment: "specific differential phase (°/km)",
        gate_m: 250.0,
        decode: nexrad_level3::scaled_value,
    },
    // TDWR terminal radars: the same tenths layout as N0B/N0G, 150 m bins (300 m long-range).
    Product {
        code: 180,
        name: "TDWR reflectivity (TZ0)",
        slot: 0,
        moment: "reflectivity (dBZ)",
        gate_m: 150.0,
        decode: nexrad_level3::n0b_value,
    },
    Product {
        code: 182,
        name: "TDWR velocity (TV0)",
        slot: 1,
        moment: "radial velocity (m/s)",
        gate_m: 150.0,
        decode: nexrad_level3::n0g_value,
    },
    Product {
        code: 186,
        name: "TDWR long-range reflectivity (TZL)",
        slot: 0,
        moment: "reflectivity (dBZ)",
        gate_m: 300.0,
        decode: nexrad_level3::n0b_value,
    },
];

/// Past an optional SOH/sequence line, the WMO heading of a radar product: `SDUSnn CCCC …`.
fn wmo_start(head: &[u8]) -> Option<usize> {
    let skip = if head.first() == Some(&0x01) {
        // `\x01\r\r\n` + a sequence number + `\r\r\n`.
        let mut ends = head
            .windows(4)
            .enumerate()
            .filter(|(_, w)| w == b"\r\r\n\x00" || w[..3] == *b"\r\r\n")
            .map(|(i, _)| i + 3);
        ends.nth(1)?
    } else {
        0
    };
    let h = head.get(skip..skip + 11)?;
    (h.starts_with(b"SDUS")
        && h[4].is_ascii_digit()
        && h[5].is_ascii_digit()
        && h[6] == b' '
        && h[7..11].iter().all(u8::is_ascii_alphanumeric))
    .then_some(skip)
}

/// Whether `head` starts like a NEXRAD Level III product.
pub fn sniff(head: &[u8]) -> bool {
    wmo_start(head).is_some()
}

/// The AWIPS line after the WMO heading (`N0GTLX`): product mnemonic and radar id.
fn awips(bytes: &[u8]) -> Option<(String, String)> {
    let start = wmo_start(bytes)?;
    let rest = bytes.get(start..start + 64)?;
    let line_start = rest.windows(3).position(|w| w == b"\r\r\n")? + 3;
    let line = rest.get(line_start..line_start + 6)?;
    if !line.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let s = String::from_utf8_lossy(line).to_string();
    Some((s[..3].to_string(), s[3..].to_string()))
}

/// The radar's ICAO id for a three-letter Level III id at (`lat`, `lon`): the registry's site
/// whose id ends in it and that sits within 0.1° of the product's position, else the id as given.
fn icao(three: &str, lat: f64, lon: f64) -> String {
    crate::sites::all()
        .find(|s| {
            s.id.len() == 4
                && s.id.ends_with(three)
                && (s.latitude as f64 - lat).abs() < 0.1
                && (s.longitude as f64 - lon).abs() < 0.1
        })
        .map(|s| s.id.to_string())
        .unwrap_or_else(|| three.to_string())
}

/// Read a Level III radial product as a one-sweep volume.
pub fn read(bytes: &[u8]) -> anyhow::Result<Volume> {
    let p = nexrad_level3::decode(bytes).map_err(|e| anyhow!("{e}"))?;
    let Some(product) = PRODUCTS.iter().find(|x| x.code == p.code) else {
        let kind = match p.code {
            58 | 59 | 141 => "a storm-attribute product (cells, hail or rotation), not radial data",
            134 | 135 => "a volume-derived grid (VIL or echo tops), not one tilt",
            _ => "a product this build does not read as radar data",
        };
        bail!(
            "Level III product {} is {kind}; the radial products read are 94, 99, 153, 154, 159, 161, 163 and TDWR 180, 182 and 186",
            p.code
        );
    };
    let radial = p
        .radial
        .as_ref()
        .ok_or_else(|| anyhow!("product {} carries no digital radial array", p.code))?;
    if radial.radials.is_empty() || radial.nbins == 0 {
        bail!("product {} has no radials", p.code);
    }
    let unix = p
        .times
        .data_start_unix
        .or(p.times.generation_unix)
        .ok_or_else(|| anyhow!("product {} carries no valid volume time", p.code))?;
    let time: DateTime<Utc> =
        DateTime::from_timestamp(unix, 0).ok_or_else(|| anyhow!("volume time out of range"))?;
    let elevation = p.elevation_deg.unwrap_or(0.5);
    let gates = radial.nbins as usize;
    let mut values = vec![f32::NAN; radial.radials.len() * gates];
    let (mut below, mut folded, mut set) = (0usize, 0usize, 0usize);
    let mut rays = Vec::with_capacity(radial.radials.len());
    for (i, r) in radial.radials.iter().enumerate() {
        rays.push(Ray {
            time_ms: unix * 1000,
            azimuth: (r.start_deg + r.delta_deg / 2.0).rem_euclid(360.0),
            elevation,
        });
        for (g, &level) in r.levels.iter().take(gates).enumerate() {
            match level {
                0 => below += 1,
                1 => folded += 1,
                _ => {
                    if let Some(v) = (product.decode)(level, &p.thresholds) {
                        values[i * gates + g] = v;
                        set += 1;
                    }
                }
            }
        }
    }
    let (mnemonic, three) = awips(bytes).unwrap_or_else(|| ("".into(), "".into()));
    let (lat, lon) = (p.lat as f64, p.lon as f64);
    let source_id = if three.is_empty() {
        format!("L3-{}", p.code)
    } else {
        icao(&three, lat, lon)
    };
    let sweep = PolarSweep {
        fixed_angle: elevation,
        rays,
        gates,
        first_gate_m: (radial.first_bin as f32 + 0.5) * product.gate_m,
        gate_m: product.gate_m,
        fields: vec![Field {
            slot: product.slot,
            name: if mnemonic.is_empty() {
                product.name.to_string()
            } else {
                mnemonic.clone()
            },
            values,
        }],
        mode: Some("ppi".into()),
        positions: Vec::new(),
    };
    let mut attributes = vec![
        (
            "Level III product".into(),
            format!("{} — code {}", product.name, p.code),
        ),
        ("Moment".into(), product.moment.into()),
        ("Elevation".into(), format!("{elevation:.1}°")),
        (
            "Range bins".into(),
            format!("{gates} × {:.0} m", product.gate_m),
        ),
        (
            "Thresholds (HW31–34)".into(),
            format!("{:?}", &p.thresholds[..4]),
        ),
    ];
    if !three.is_empty() {
        attributes.push(("AWIPS id".into(), format!("{mnemonic}{three}")));
    }
    if let Some(g) = p.times.generation_unix {
        if let Some(t) = DateTime::<Utc>::from_timestamp(g, 0) {
            attributes.push((
                "Generated".into(),
                t.format("%Y-%m-%d %H:%M:%SZ").to_string(),
            ));
        }
    }
    let mut notes = vec![
        "Level III: one tilt, already quantised by the RPG; values follow the product's own threshold halfwords".to_string(),
        "Level III carries no per-radial time: every ray is stamped with the volume start".to_string(),
    ];
    if product.slot == 4 {
        notes.push("KDP is carried in the PHI slot (no PHIDP in a Level III product)".into());
    }
    Ok(Volume {
        source_id,
        lat,
        lon,
        height_m: p.height_ft as f64 * 0.3048,
        time,
        object: format!(
            "Level III {}",
            if mnemonic.is_empty() {
                product.name.to_string()
            } else {
                mnemonic
            }
        ),
        sweeps: vec![sweep],
        attributes,
        missing: vec![
            format!("level 0 (below threshold): {below} gates → missing"),
            format!("level 1 (range folded): {folded} gates → missing"),
            format!("{set} gates carry a value"),
        ],
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/../nexrad-level3/tests/data/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn a_real_n0g_reads_as_one_velocity_sweep_at_its_tilt() {
        let bytes = data("n0g_tlx.l3");
        assert!(sniff(&bytes[..64]));
        let v = read(&bytes).unwrap();
        assert_eq!(v.source_id, "KTLX");
        assert!((v.lat - 35.333).abs() < 0.01 && (v.lon + 97.278).abs() < 0.01);
        let s = &v.sweeps[0];
        assert!((s.fixed_angle - 0.5).abs() < 0.2, "{}", s.fixed_angle);
        assert_eq!(s.fields[0].slot, 1);
        assert_eq!(s.fields[0].name, "N0G");
        assert!(s.rays.len() >= 360, "{}", s.rays.len());
        assert_eq!(s.gate_m, 250.0);
        let vals: Vec<f32> = s.fields[0]
            .values
            .iter()
            .copied()
            .filter(|v| !v.is_nan())
            .collect();
        assert!(vals.len() > 1000);
        assert!(vals.iter().all(|v| (-64.0..=64.0).contains(v)));
        assert!(
            vals.iter().any(|v| *v < 0.0) && vals.iter().any(|v| *v > 0.0),
            "both directions"
        );
        assert!(v
            .missing
            .iter()
            .any(|m| m.starts_with("level 1 (range folded)")));
        // Every ray is one time: the volume start.
        assert!(s.rays.iter().all(|r| r.time_ms == s.rays[0].time_ms));
        assert_eq!(s.rays[0].time_ms, v.time.timestamp_millis());
    }

    #[test]
    fn a_real_n0c_reads_into_the_correlation_slot_in_range() {
        let v = read(&data("n0c_tlx.l3")).unwrap();
        assert_eq!(v.source_id, "KTLX");
        let f = &v.sweeps[0].fields[0];
        assert_eq!(f.slot, 5);
        let vals: Vec<f32> = f.values.iter().copied().filter(|v| !v.is_nan()).collect();
        assert!(vals.len() > 1000);
        assert!(vals.iter().all(|v| (0.2..=1.06).contains(v)), "CC in range");
        // The bucket key says 07:30:23Z; the product's volume start is that scan or just before.
        let key = DateTime::parse_from_rfc3339("2026-12-10T07:30:23Z").unwrap();
        let lag = key.timestamp() - v.time.timestamp();
        assert!(
            (0..600).contains(&lag),
            "volume start {} vs key {key}",
            v.time
        );
    }

    #[test]
    fn a_real_tdwr_tz0_reads_at_the_terminal_radar_with_its_own_gate() {
        let v = read(&data("tz0_okc.l3")).unwrap();
        assert_eq!(v.source_id, "TOKC");
        assert!((v.lat - 35.276).abs() < 0.01 && (v.lon + 97.51).abs() < 0.01);
        let s = &v.sweeps[0];
        assert_eq!((s.gates, s.gate_m), (592, 150.0));
        assert_eq!(s.rays.len(), 360);
        let f = &s.fields[0];
        assert_eq!((f.slot, f.name.as_str()), (0, "TZ0"));
        // The golden gate: radial 221, bin 1 reads level 144 → 39 dBZ.
        assert_eq!(f.values[221 * 592 + 1], 39.0);
        let vals: Vec<f32> = f.values.iter().copied().filter(|v| !v.is_nan()).collect();
        assert!(vals.iter().all(|v| (-32.0..=95.0).contains(v)));
    }

    #[test]
    fn storm_products_and_junk_are_refused_with_a_reason() {
        let e = read(&data("nst_tlx.l3")).unwrap_err().to_string();
        assert!(e.contains("58") && e.contains("storm-attribute"), "{e}");
        let e = read(&data("eet_tlx.l3")).unwrap_err().to_string();
        assert!(e.contains("135") && e.contains("not one tilt"), "{e}");
        assert!(
            sniff(&data("nst_tlx.l3")[..64]),
            "the SOH-prefixed heading is still a Level III file"
        );
        assert!(!sniff(b"AR2V0006.501"));
        assert!(read(b"SDUS54 KOUN 262359\r\r\nN0GTLX\r\r\njunk").is_err());
    }
}

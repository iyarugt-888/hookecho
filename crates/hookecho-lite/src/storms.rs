//! Storm cells from the NST (Storm Tracking Information) product for the watch and the car: each
//! SCIT cell's position, where it is heading and how fast, and its 15–60 minute forecast track,
//! as latitude/longitude. The same table parser as the desktop (`nexrad_level3::scit`).
//!
//! The JNI side hands Kotlin [`encode`]'s text (one cell per line) rather than a Java object
//! graph: it is a handful of lines every few minutes, and text keeps the binding trivial.

use nexrad_level3::decimal::fixed;
use nexrad_level3::scit::parse_position_forecast;

const KM_PER_NM: f64 = 1.852;
const EARTH_KM: f64 = 6371.0;

/// One tracked storm cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Storm {
    pub id: String,
    pub lat: f64,
    pub lon: f64,
    /// The bearing it moves toward (degrees, 0 = north) and its speed (knots); `None` for a
    /// cell SCIT has only just found ("NEW").
    pub motion: Option<(f32, f32)>,
    /// Forecast positions: minutes ahead, latitude, longitude.
    pub track: Vec<(u16, f64, f64)>,
}

/// A rotation detection from the NMD (mesocyclone) product: "TVS", "Mesocyclone", "MDA"…
#[derive(Debug, Clone, PartialEq)]
pub struct Rotation {
    pub kind: String,
    pub lat: f64,
    pub lon: f64,
}

/// Everything one product says about storms: NST carries [`Storm`]s, NMD carries
/// [`Rotation`]s; a caller fetching both merges them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Detections {
    /// The product's volume time, Unix seconds, when it has one.
    pub time: Option<i64>,
    pub cells: Vec<Storm>,
    pub rotations: Vec<Rotation>,
}

/// The point `km` from (`lat`, `lon`) along `bearing_deg` on a sphere.
fn destination(lat: f64, lon: f64, bearing_deg: f64, km: f64) -> (f64, f64) {
    let (p1, l1, b, d) = (
        lat.to_radians(),
        lon.to_radians(),
        bearing_deg.to_radians(),
        km / EARTH_KM,
    );
    let p2 = (p1.sin() * d.cos() + p1.cos() * d.sin() * b.cos()).asin();
    let l2 = l1 + (b.sin() * d.sin() * p1.cos()).atan2(d.cos() - p1.sin() * p2.sin());
    (
        p2.to_degrees(),
        (l2.to_degrees() + 540.0).rem_euclid(360.0) - 180.0,
    )
}

/// A product's storm cells and rotation detections, or `None` when `bytes` are not a decodable
/// Level 3 product.
pub fn detections(bytes: &[u8]) -> Option<Detections> {
    let p = nexrad_level3::decode(bytes).ok()?;
    let (lat0, lon0) = (p.lat as f64, p.lon as f64);
    let table = parse_position_forecast(p.tabular.as_deref().unwrap_or(""));
    let at = |x: f32, y: f32| {
        let (x, y) = (x as f64, y as f64);
        destination(lat0, lon0, x.atan2(y).to_degrees(), x.hypot(y))
    };
    let cells = p
        .cells
        .iter()
        .map(|c| {
            let (lat, lon) = at(c.x_km, c.y_km);
            let row = table.get(&c.id);
            Storm {
                id: c.id.clone(),
                lat,
                lon,
                motion: row.map(|r| (r.mvt_deg, r.mvt_kt)),
                track: row
                    .map(|r| {
                        r.fcst
                            .iter()
                            .map(|&(min, az, nm)| {
                                let (la, lo) =
                                    destination(lat0, lon0, az as f64, nm as f64 * KM_PER_NM);
                                (min, la, lo)
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            }
        })
        .collect();
    let rotations = p
        .meso
        .iter()
        .map(|m| {
            let (lat, lon) = at(m.x_km, m.y_km);
            Rotation {
                kind: m.kind.clone(),
                lat,
                lon,
            }
        })
        .collect();
    Some(Detections {
        time: p.times.data_start_unix.or(p.times.generation_unix),
        cells,
        rotations,
    })
}

/// The detections as text: a first line `T <unix seconds or ->`, then one tab-separated line per
/// cell: `id lat lon toward kt track`, with `-` for no motion and the track as
/// `min:lat:lon` items joined by `;`, then one `R kind lat lon` line per rotation detection.
pub fn encode(d: &Detections) -> String {
    let mut s = format!("T {}\n", d.time.map_or("-".into(), |t| t.to_string()));
    for c in &d.cells {
        let (toward, kt) = c.motion.map_or(("-".into(), "-".into()), |(d, k)| {
            (fixed(d.into(), 0), fixed(k.into(), 0))
        });
        let track: Vec<String> = c
            .track
            .iter()
            .map(|(m, la, lo)| format!("{m}:{}:{}", fixed(*la, 4), fixed(*lo, 4)))
            .collect();
        s.push_str(&format!(
            "{}\t{}\t{}\t{toward}\t{kt}\t{}\n",
            c.id,
            fixed(c.lat, 4),
            fixed(c.lon, 4),
            track.join(";")
        ));
    }
    for r in &d.rotations {
        s.push_str(&format!(
            "R\t{}\t{}\t{}\n",
            r.kind,
            fixed(r.lat, 4),
            fixed(r.lon, 4)
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nst() -> Vec<u8> {
        std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../nexrad-level3/tests/data/nst_tlx.l3"
        ))
        .unwrap()
    }

    #[test]
    fn a_real_nst_product_places_cells_and_their_tracks() {
        let d = detections(&nst()).unwrap();
        let cells = &d.cells;
        assert_eq!(cells.len(), 10);
        assert!(d.time.is_some(), "the product's volume time");
        assert!(d.rotations.is_empty(), "NST carries no rotation");
        let g9 = cells.iter().find(|c| c.id == "G9").unwrap();
        // Packet 15 puts G9 at (84.5, 87.5) km from KTLX: 044°, 121.6 km = 65.7 nm, which the
        // table rounds to 44°/66 nm.
        let (la, lo) = destination(35.333, -97.278, 44.0, 66.0 * KM_PER_NM);
        assert!(
            (g9.lat - la).abs() < 0.02 && (g9.lon - lo).abs() < 0.02,
            "{g9:?}"
        );
        assert_eq!(g9.motion, Some((51.0, 44.0)));
        assert_eq!(g9.track.len(), 4);
        // Heading 051° at 44 kt: each forecast point is further north-east than the last.
        for w in g9.track.windows(2) {
            assert!(w[1].1 > w[0].1 && w[1].2 > w[0].2, "{:?}", g9.track);
        }
        let m9 = cells.iter().find(|c| c.id == "M9").unwrap();
        assert_eq!(m9.motion, None, "a new cell has no motion");
        assert!(m9.track.is_empty());
        assert!(detections(b"junk").is_none());
    }

    #[test]
    fn the_text_form_carries_every_cell() {
        let text = encode(&detections(&nst()).unwrap());
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("T "));
        assert_eq!(lines.len(), 11);
        let m9 = lines.iter().find(|l| l.starts_with("M9\t")).unwrap();
        assert!(m9.ends_with("\t-\t-\t"), "{m9}");
        let g9 = lines.iter().find(|l| l.starts_with("G9\t")).unwrap();
        assert_eq!(g9.split('\t').nth(3), Some("51"));
        assert_eq!(g9.split('\t').nth(5).unwrap().split(';').count(), 4);
    }

    #[test]
    fn a_real_nmd_product_gives_its_rotation_a_position() {
        // KTLX NMD: one MDA detection at (117.5, 31.0) km, east-north-east of the radar.
        let raw = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../nexrad-level3/tests/data/nmd_tlx.l3"
        ))
        .unwrap();
        let d = detections(&raw).unwrap();
        assert!(d.cells.is_empty());
        assert_eq!(d.rotations.len(), 1);
        let r = &d.rotations[0];
        assert_eq!(r.kind, "MDA");
        let km = 117.5f64.hypot(31.0);
        let (la, lo) = destination(35.333, -97.278, 117.5f64.atan2(31.0).to_degrees(), km);
        assert!(
            (r.lat - la).abs() < 0.01 && (r.lon - lo).abs() < 0.01,
            "{r:?}"
        );
        assert!(
            r.lon > -97.278 + 1.0 && r.lat > 35.333,
            "east-north-east: {r:?}"
        );
        let text = encode(&d);
        assert_eq!(text.lines().nth(1).unwrap().split('\t').next(), Some("R"));
    }
}

//! A projected, multi-layer dataset through every import and back out as GeoJSON.
//!
//! `scripts/verification/gis_roundtrip.py make` wrote `data/gis/roundtrip/` with GDAL and PROJ:
//! three layers in NAD83 / UTM 14N as zipped shapefiles, GeoJSON (projected and lon/lat), KML and
//! KMZ. These tests check what this crate reads from each. For the independent check, write the
//! results out and let GDAL read them:
//!
//! ```sh
//! HOOKECHO_GIS_OUT=/tmp/out cargo test -p wxdata --test gis_roundtrip
//! python3 scripts/verification/gis_roundtrip.py check crates/wxdata/tests/data/gis/roundtrip /tmp/out
//! ```

use wxdata::gis::{parse_geojson, to_geojson, Geometry, GisFeature};

const REFERENCE: &str = include_str!("data/gis/roundtrip/reference.geojson");
const PROJECTED: &str = include_str!("data/gis/roundtrip/projected.geojson");
const KML: &str = include_str!("data/gis/roundtrip/layers.kml");
const KMZ: &[u8] = include_bytes!("data/gis/roundtrip/layers.kmz");
const ZIP: &[u8] = include_bytes!("data/gis/roundtrip/layers.zip");

/// Every source, as (name, features). A bundle's datasets are told apart by a `layer` attribute,
/// which is what the app adds when it exports them.
fn sources() -> Vec<(&'static str, Vec<GisFeature>)> {
    let mut shp = Vec::new();
    for set in wxdata::shapefile::parse_zip(ZIP).expect("the bundle imports") {
        assert!(set.notes.is_empty(), "{}: {:?}", set.name, set.notes);
        let layer = set.name.trim_end_matches(".shp").to_string();
        shp.extend(set.features.into_iter().map(|mut f| {
            f.properties.insert("layer".into(), layer.clone().into());
            f
        }));
    }
    vec![
        ("geojson", parse_geojson(REFERENCE).unwrap()),
        ("projected", parse_geojson(PROJECTED).unwrap()),
        ("shp", shp),
        ("kml", wxdata::kml::parse(KML).unwrap()),
        ("kmz", wxdata::kml::parse_kmz(KMZ).unwrap()),
    ]
}

#[test]
fn write_for_an_independent_reader() {
    let Ok(dir) = std::env::var("HOOKECHO_GIS_OUT") else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    for (name, features) in sources() {
        std::fs::write(format!("{dir}/{name}.geojson"), to_geojson(&features)).unwrap();
    }
}

/// The same for whatever zipped shapefiles are in `HOOKECHO_GIS_IN`, each its own `.geojson`:
/// `gis_roundtrip.py make-crs` and `check-crs`. One that is refused leaves an `.error` instead.
#[test]
fn write_a_folder_for_an_independent_reader() {
    let (Ok(from), Ok(dir)) = (
        std::env::var("HOOKECHO_GIS_IN"),
        std::env::var("HOOKECHO_GIS_OUT"),
    ) else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "zip") {
            continue;
        }
        let name = path.file_stem().unwrap().to_string_lossy();
        match wxdata::shapefile::parse_zip(&std::fs::read(&path).unwrap()) {
            Ok(sets) => {
                let all: Vec<GisFeature> = sets.into_iter().flat_map(|s| s.features).collect();
                std::fs::write(format!("{dir}/{name}.geojson"), to_geojson(&all)).unwrap();
            }
            Err(e) => std::fs::write(format!("{dir}/{name}.error"), format!("{e:#}")).unwrap(),
        }
    }
}

/// Every vertex, its rings' start and direction aside.
fn vertices(g: &Geometry) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = match g {
        Geometry::Point(p) => vec![*p],
        Geometry::MultiPoint(l) | Geometry::LineString(l) => l.clone(),
        Geometry::MultiLineString(ls) => ls.concat(),
        Geometry::Polygon(rings) => rings.iter().flat_map(|r| r[1..].to_vec()).collect(),
        Geometry::MultiPolygon(ps) => ps.concat().iter().flat_map(|r| r[1..].to_vec()).collect(),
    };
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

/// PROJ's longitudes and latitudes against each source's, by name: within a millimetre, one
/// feature for one, with its id, and the same again after a write and a read.
#[test]
fn every_source_lands_on_the_reference() {
    const MAX_DEGREES: f64 = 1e-8; // about 1 mm
    let reference = parse_geojson(REFERENCE).unwrap();
    for (name, features) in sources() {
        assert_eq!(features.len(), reference.len(), "{name}");
        let again = parse_geojson(&to_geojson(&features)).unwrap();
        for want in &reference {
            let key = &want.properties["NAME"];
            let find = |f: &[GisFeature]| {
                let hit = f.iter().find(|f| f.properties["NAME"] == *key);
                hit.unwrap_or_else(|| panic!("{name}: no {key}")).clone()
            };
            let (got, back) = (find(&features), find(&again));
            let (a, b) = (vertices(&want.geometry), vertices(&got.geometry));
            assert_eq!(a.len(), b.len(), "{name} {key}");
            // Written and read again too: the JSON reader can land one bit off a double.
            let again = vertices(&back.geometry);
            assert_eq!(a.len(), again.len(), "{name} {key}: written and read");
            for (a, b) in a.iter().zip(&b).chain(a.iter().zip(&again)) {
                let off = (a[0] - b[0]).abs().max((a[1] - b[1]).abs());
                assert!(off < MAX_DEGREES, "{name} {key}: {off} degrees");
            }
            if name != "shp" {
                assert_eq!(got.id, want.id, "{name} {key}");
            }
            assert_eq!(
                (back.id, back.properties),
                (got.id, got.properties),
                "{name} {key}"
            );
        }
    }
}

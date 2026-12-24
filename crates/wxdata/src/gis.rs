//! Generic GIS import (ROADMAP_NEW I1/I3): parse an arbitrary GeoJSON document into every
//! geometry type the format defines, for a user-supplied file this app has no prior knowledge of
//! the shape of — distinct from [`crate::overlay`], which decodes the specific *known*,
//! polygon-shaped schemas of NWS/NOAA feeds this app already fetches from fixed URLs (alerts,
//! outlooks, watch boxes). It shares that module's "an ArcGIS error reported as HTTP 200" detection.
//!
//! [`to_geojson`] is the writing half (I6): the app exports what is on the map through the same
//! types, so anything this app draws can leave it for QGIS/ArcGIS and anything written here reads
//! straight back through [`parse_geojson`].
//!
//! The other import formats live beside it and produce the same [`GisFeature`]:
//! [`crate::shapefile`] and [`crate::kml`] (KML and KMZ). A legacy `crs` member naming a UTM zone,
//! Web Mercator or CONUS Albers is inverse-projected ([`crate::projection`]); GeoPackage import is
//! not built.

use geojson::{feature::Id, Feature, FeatureCollection, GeoJson, GeometryValue, Position};

/// One shape from a GeoJSON document, in this module's own coordinate convention: `[lon, lat]`
/// pairs, matching [`crate::overlay::GeoFeature`]'s rings so a future renderer can treat both the
/// same way. Unlike that type, this covers every geometry GeoJSON defines (I3), not just polygons
/// — a user's own imported data has no reason to be alert-shaped.
#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    Point([f64; 2]),
    MultiPoint(Vec<[f64; 2]>),
    LineString(Vec<[f64; 2]>),
    MultiLineString(Vec<Vec<[f64; 2]>>),
    /// Rings; ring 0 is the outer boundary, any others are holes — same convention as
    /// [`crate::overlay::GeoFeature::rings`].
    Polygon(Vec<Vec<[f64; 2]>>),
    /// One ring-group per polygon part, each shaped like [`Self::Polygon`]'s own payload.
    MultiPolygon(Vec<Vec<Vec<[f64; 2]>>>),
}

impl Geometry {
    /// This shape as the `geojson` crate's own geometry value, for [`to_geojson`] — the exact
    /// inverse of what [`geometries_of`] reads, so a parse/write round trip is lossless for every
    /// variant here. Polygon rings are closed and wound as RFC 7946 has them: outer boundaries
    /// counterclockwise, holes clockwise (a shapefile has them the other way round).
    fn to_geojson_value(&self) -> GeometryValue {
        let pos = |p: &[f64; 2]| Position::from(*p);
        let line = |l: &Vec<[f64; 2]>| l.iter().map(pos).collect::<Vec<_>>();
        let poly = |rings: &Vec<Vec<[f64; 2]>>| {
            let wound = rings
                .iter()
                .enumerate()
                .map(|(i, r)| line(&wind(r, i == 0)));
            wound.collect::<Vec<_>>()
        };
        match self {
            Self::Point(p) => GeometryValue::Point {
                coordinates: pos(p),
            },
            Self::MultiPoint(ps) => GeometryValue::MultiPoint {
                coordinates: ps.iter().map(pos).collect(),
            },
            Self::LineString(l) => GeometryValue::LineString {
                coordinates: line(l),
            },
            Self::MultiLineString(ls) => GeometryValue::MultiLineString {
                coordinates: ls.iter().map(line).collect(),
            },
            Self::Polygon(rings) => GeometryValue::Polygon {
                coordinates: poly(rings),
            },
            Self::MultiPolygon(parts) => GeometryValue::MultiPolygon {
                coordinates: parts.iter().map(poly).collect(),
            },
        }
    }

    /// A short, stable name for a legend/inspector — mirrors the GeoJSON spec's own type strings.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Point(_) => "Point",
            Self::MultiPoint(_) => "MultiPoint",
            Self::LineString(_) => "LineString",
            Self::MultiLineString(_) => "MultiLineString",
            Self::Polygon(_) => "Polygon",
            Self::MultiPolygon(_) => "MultiPolygon",
        }
    }
}

/// One imported feature: a shape plus whatever attributes its source document attached to it.
/// `properties` is the document's own JSON object verbatim — I4's "labels from chosen attribute"
/// and "graduated color by numeric attribute" both need arbitrary access to it, not a
/// pre-selected subset decided at parse time.
#[derive(Debug, Clone)]
pub struct GisFeature {
    /// The feature's identity in its own file, as that file wrote it: a GeoJSON `id` (a string or
    /// a number), a KML `Placemark id`, or a shapefile's record number counted from 0 (the FID
    /// other GIS software shows). `None` when the file gives none.
    pub id: Option<serde_json::Value>,
    pub geometry: Geometry,
    pub properties: serde_json::Map<String, serde_json::Value>,
}

/// `ring` closed, and counterclockwise if `ccw`, else clockwise.
fn wind(ring: &[[f64; 2]], ccw: bool) -> Vec<[f64; 2]> {
    let mut out = ring.to_vec();
    if out.len() > 2 && out.first() != out.last() {
        out.push(out[0]);
    }
    let area = crate::shapefile::signed_area2(&out);
    if area != 0.0 && (area > 0.0) != ccw {
        out.reverse();
    }
    out
}

/// One feature's shapes as few [`Geometry`]s as hold them: shapes of a kind joined into one
/// multi-part shape, so a multi-part feature stays one feature. More than one comes back only for
/// a feature that mixes points, lines and areas.
pub fn combine(shapes: Vec<Geometry>) -> Vec<Geometry> {
    if shapes.len() < 2 {
        return shapes;
    }
    let (mut points, mut lines, mut polygons) = (Vec::new(), Vec::new(), Vec::new());
    // The kinds in the order they first appear.
    let mut order: Vec<u8> = Vec::new();
    for shape in shapes {
        let kind = match shape {
            Geometry::Point(p) => {
                points.push(p);
                0
            }
            Geometry::MultiPoint(ps) => {
                points.extend(ps);
                0
            }
            Geometry::LineString(l) => {
                lines.push(l);
                1
            }
            Geometry::MultiLineString(ls) => {
                lines.extend(ls);
                1
            }
            Geometry::Polygon(p) => {
                polygons.push(p);
                2
            }
            Geometry::MultiPolygon(ps) => {
                polygons.extend(ps);
                2
            }
        };
        if !order.contains(&kind) {
            order.push(kind);
        }
    }
    order
        .into_iter()
        .filter_map(|kind| match kind {
            0 if points.len() == 1 => points.pop().map(Geometry::Point),
            0 => Some(Geometry::MultiPoint(std::mem::take(&mut points))),
            1 if lines.len() == 1 => lines.pop().map(Geometry::LineString),
            1 => Some(Geometry::MultiLineString(std::mem::take(&mut lines))),
            _ if polygons.len() == 1 => polygons.pop().map(Geometry::Polygon),
            _ => Some(Geometry::MultiPolygon(std::mem::take(&mut polygons))),
        })
        .collect()
}

fn point(p: &Position) -> Option<[f64; 2]> {
    let s = p.as_slice();
    (s.len() >= 2).then(|| [s[0], s[1]])
}

fn line(coords: &[Position]) -> Vec<[f64; 2]> {
    coords.iter().filter_map(point).collect()
}

fn polygon(rings: &[Vec<Position>]) -> Vec<Vec<[f64; 2]>> {
    rings.iter().map(|r| line(r)).collect()
}

/// Every [`Geometry`] one GeoJSON geometry value expands to — more than one only for a
/// `GeometryCollection`, flattened here rather than kept as its own variant: a caller asking "every
/// shape this feature has" doesn't need to know the source nested some of them one level deeper.
/// `point()`'s `Option` is a second, defensive check against a `Position` with fewer than two
/// coordinates contributing a bogus `[0.0, 0.0]`; in practice the `geojson` crate itself already
/// refuses to deserialize such a `Position` at parse time (see this module's own test), so this
/// case is believed unreachable in normal use, not confirmed reachable and handled.
fn geometries_of(value: &GeometryValue) -> Vec<Geometry> {
    match value {
        GeometryValue::Point { coordinates } => point(coordinates)
            .map(Geometry::Point)
            .into_iter()
            .collect(),
        GeometryValue::MultiPoint { coordinates } => {
            vec![Geometry::MultiPoint(
                coordinates.iter().filter_map(point).collect(),
            )]
        }
        GeometryValue::LineString { coordinates } => vec![Geometry::LineString(line(coordinates))],
        GeometryValue::MultiLineString { coordinates } => vec![Geometry::MultiLineString(
            coordinates.iter().map(|l| line(l)).collect(),
        )],
        GeometryValue::Polygon { coordinates } => vec![Geometry::Polygon(polygon(coordinates))],
        GeometryValue::MultiPolygon { coordinates } => vec![Geometry::MultiPolygon(
            coordinates.iter().map(|p| polygon(p)).collect(),
        )],
        GeometryValue::GeometryCollection { geometries } => geometries
            .iter()
            .flat_map(|g| geometries_of(&g.value))
            .collect(),
    }
}

/// Parse an arbitrary GeoJSON document — a `FeatureCollection`, a bare `Feature`, or a bare
/// `Geometry` (all three are valid top-level GeoJSON) — into every feature it contains. A
/// document that parses as JSON but isn't valid GeoJSON, or one that's actually an upstream error
/// report, is a named error rather
/// than an empty result — an import with nothing in it and an import that silently failed to read
/// must not look the same to the person who just picked the file.
pub fn parse_geojson(json: &str) -> anyhow::Result<Vec<GisFeature>> {
    parse_geojson_noted(json).map(|(features, _)| features)
}

/// [`parse_geojson`], with what the person should be told about features that hold no shape.
pub fn parse_geojson_noted(json: &str) -> anyhow::Result<(Vec<GisFeature>, Vec<String>)> {
    if let Some(msg) = crate::overlay::upstream_error(json) {
        anyhow::bail!("upstream error: {msg}");
    }
    let doc: GeoJson = json
        .parse()
        .map_err(|e| anyhow::anyhow!("geojson parse: {e}"))?;
    let features = match doc {
        GeoJson::FeatureCollection(c) => c.features,
        GeoJson::Feature(f) => vec![f],
        GeoJson::Geometry(g) => vec![Feature {
            geometry: Some(g),
            ..Default::default()
        }],
    };
    let mut out = Vec::new();
    let mut shapeless = 0;
    for f in features {
        let shapes = f
            .geometry
            .map_or_else(Vec::new, |g| geometries_of(&g.value));
        if shapes.is_empty() {
            shapeless += 1;
            continue;
        }
        let id = f.id.map(|id| match id {
            Id::String(s) => serde_json::Value::String(s),
            Id::Number(n) => serde_json::Value::Number(n),
        });
        let properties = f.properties.unwrap_or_default();
        for geometry in combine(shapes) {
            out.push(GisFeature {
                id: id.clone(),
                geometry,
                properties: properties.clone(),
            });
        }
    }
    let mut notes = Vec::new();
    if shapeless > 0 {
        notes.push(format!(
            "{shapeless} feature{} no shape and {} left out",
            if shapeless == 1 { " has" } else { "s have" },
            if shapeless == 1 { "was" } else { "were" }
        ));
    }
    // The current spec says a GeoJSON document is WGS 84, but files written before it (and some
    // still written by desktop GIS) carry a `crs` member naming a projected system. Honour the
    // ones HookEcho can invert (ROADMAP_NEW I2) and refuse the rest, rather than drawing metres
    // as degrees somewhere off West Africa.
    if let Some(name) = crs_name(json) {
        use crate::projection::{epsg_in, from_epsg, Epsg};
        let code = epsg_in(&name);
        match code.and_then(from_epsg) {
            Some(Epsg::LonLat) => {}
            Some(Epsg::WebMercator) => {
                for f in &mut out {
                    crate::shapefile::map_points(
                        &mut f.geometry,
                        crate::shapefile::mercator_to_lonlat,
                    );
                }
            }
            Some(Epsg::Projected(p)) => {
                for f in &mut out {
                    crate::shapefile::map_points(&mut f.geometry, |q| p.inverse(q[0], q[1]));
                }
            }
            None => anyhow::bail!(
                "this GeoJSON names the coordinate system \"{name}\", which HookEcho cannot \
                 place — re-export it as WGS 84 (EPSG:4326)"
            ),
        }
    }
    // Metres with no `crs` to say so would be drawn as degrees, off the map. Longitudes past 180
    // are left alone: files that cross the antimeridian use them.
    let mut outside = None;
    for f in &mut out {
        crate::shapefile::map_points(&mut f.geometry, |p| {
            if !(p[0].abs() <= 540.0 && p[1].abs() <= 90.001) {
                outside.get_or_insert(p);
            }
            p
        });
    }
    if let Some([x, y]) = outside {
        anyhow::bail!(
            "a coordinate ({x}, {y}) is not a longitude and latitude, so this file is probably \
             projected and does not name its coordinate system — re-export it as WGS 84 (EPSG:4326)"
        );
    }
    Ok((out, notes))
}

/// The legacy top-level `crs` member's name (`{"type":"name","properties":{"name":…}}`), if the
/// document has one. Only looked for when the text mentions it, so the common case costs nothing.
fn crs_name(json: &str) -> Option<String> {
    if !json.contains("\"crs\"") {
        return None;
    }
    let doc: serde_json::Value = serde_json::from_str(json).ok()?;
    let name = doc.get("crs")?.get("properties")?.get("name")?.as_str()?;
    Some(name.to_string())
}

/// Serialize features as one GeoJSON `FeatureCollection` (ROADMAP_NEW I6) — the writing half of
/// [`parse_geojson`], so anything this app can draw geographically can leave it for QGIS/ArcGIS or
/// any other tool that reads the format, and anything written here can be read straight back.
///
/// A `FeatureCollection` even for a single feature, deliberately: it is the shape every GIS tool
/// opens without asking questions, and it leaves room for the mixed geometry types a real export
/// carries (annotation lines beside marker points beside warning polygons) in one file rather than
/// one file per kind.
///
/// A feature that mixes kinds of shape is read as one [`GisFeature`] per kind with the same id and
/// attributes; those are written back as the single feature they were.
pub fn to_geojson(features: &[GisFeature]) -> String {
    let same = |a: &GisFeature, b: &GisFeature| {
        a.id.is_some()
            && a.id == b.id
            && a.geometry.kind_name() != b.geometry.kind_name()
            && a.properties == b.properties
    };
    GeoJson::FeatureCollection(FeatureCollection {
        bbox: None,
        features: features
            .chunk_by(same)
            .map(|parts| {
                let shape = |f: &GisFeature| geojson::Geometry::new(f.geometry.to_geojson_value());
                let f = &parts[0];
                Feature {
                    bbox: None,
                    geometry: Some(match parts {
                        [one] => shape(one),
                        many => geojson::Geometry::new(GeometryValue::GeometryCollection {
                            geometries: many.iter().map(shape).collect(),
                        }),
                    }),
                    id: match &f.id {
                        Some(serde_json::Value::String(s)) => Some(Id::String(s.clone())),
                        Some(serde_json::Value::Number(n)) => Some(Id::Number(n.clone())),
                        _ => None,
                    },
                    properties: Some(f.properties.clone()),
                    foreign_members: None,
                }
            })
            .collect(),
        foreign_members: None,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_geometry_type_from_a_feature_collection() {
        let json = r#"{
            "type": "FeatureCollection",
            "features": [
                {"type": "Feature", "properties": {"name": "a"},
                 "geometry": {"type": "Point", "coordinates": [-97.5, 35.2]}},
                {"type": "Feature", "properties": {"name": "b"},
                 "geometry": {"type": "MultiPoint", "coordinates": [[-97.5, 35.2], [-96.0, 34.0]]}},
                {"type": "Feature", "properties": {},
                 "geometry": {"type": "LineString", "coordinates": [[-97.5, 35.2], [-96.0, 34.0]]}},
                {"type": "Feature", "properties": {},
                 "geometry": {"type": "MultiLineString", "coordinates": [[[-97.5, 35.2], [-96.0, 34.0]]]}},
                {"type": "Feature", "properties": {},
                 "geometry": {"type": "Polygon", "coordinates": [[[-98.0, 35.0], [-97.0, 35.0], [-97.0, 36.0], [-98.0, 35.0]]]}},
                {"type": "Feature", "properties": {},
                 "geometry": {"type": "MultiPolygon", "coordinates": [[[[-98.0, 35.0], [-97.0, 35.0], [-97.0, 36.0], [-98.0, 35.0]]]]}}
            ]
        }"#;
        let features = parse_geojson(json).unwrap();
        assert_eq!(features.len(), 6);
        assert_eq!(features[0].geometry.kind_name(), "Point");
        assert_eq!(features[1].geometry.kind_name(), "MultiPoint");
        assert_eq!(features[2].geometry.kind_name(), "LineString");
        assert_eq!(features[3].geometry.kind_name(), "MultiLineString");
        assert_eq!(features[4].geometry.kind_name(), "Polygon");
        assert_eq!(features[5].geometry.kind_name(), "MultiPolygon");
        assert_eq!(
            features[0].properties.get("name").and_then(|v| v.as_str()),
            Some("a")
        );
        assert_eq!(
            features[0].geometry,
            Geometry::Point([-97.5, 35.2]),
            "coordinates must survive the round trip exactly"
        );
    }

    #[test]
    fn parses_a_bare_feature_and_a_bare_geometry_not_just_a_collection() {
        let feature = r#"{"type": "Feature", "properties": {"x": 1},
            "geometry": {"type": "Point", "coordinates": [1.0, 2.0]}}"#;
        assert_eq!(parse_geojson(feature).unwrap().len(), 1);

        let geometry = r#"{"type": "Point", "coordinates": [1.0, 2.0]}"#;
        let features = parse_geojson(geometry).unwrap();
        assert_eq!(features.len(), 1);
        assert!(
            features[0].properties.is_empty(),
            "a bare geometry has no feature to carry properties"
        );
    }

    #[test]
    fn a_geometry_collection_flattens_into_one_feature_per_shape() {
        let json = r#"{"type": "Feature", "properties": {},
            "geometry": {"type": "GeometryCollection", "geometries": [
                {"type": "Point", "coordinates": [1.0, 2.0]},
                {"type": "LineString", "coordinates": [[1.0, 2.0], [3.0, 4.0]]}
            ]}}"#;
        let features = parse_geojson(json).unwrap();
        assert_eq!(features.len(), 2);
        assert_eq!(features[0].geometry.kind_name(), "Point");
        assert_eq!(features[1].geometry.kind_name(), "LineString");
    }

    #[test]
    fn a_position_with_too_few_coordinates_is_a_parse_error_not_a_bogus_point() {
        // The `geojson` crate itself refuses to deserialize a Position with fewer than two
        // elements, before this module's own code ever sees it — confirmed here rather than
        // assumed, since that's what actually keeps a malformed point from silently mislocating
        // as Null Island. `Geometry::Point`'s own construction in `geometries_of` is a second,
        // defensive line for a case this test shows the parser already can't produce.
        let json = r#"{"type": "Feature", "properties": {},
            "geometry": {"type": "Point", "coordinates": [1.0]}}"#;
        let err = parse_geojson(json).unwrap_err();
        assert!(err.to_string().contains("two or more elements"), "{err}");
    }

    #[test]
    fn invalid_json_is_a_named_error_not_an_empty_result() {
        let err = parse_geojson("not json at all").unwrap_err();
        assert!(err.to_string().contains("geojson parse"), "{err}");
    }

    #[test]
    fn an_upstream_error_report_is_a_named_error_not_an_empty_result() {
        // Reuses overlay::for_each_feature's own ArcGIS-error detection -- confirming this
        // module's parse_geojson actually goes through it, not a duplicated parser that missed it.
        let err =
            parse_geojson(r#"{"error":{"code":404,"message":"Layer not found"}}"#).unwrap_err();
        assert!(err.to_string().contains("Layer not found"), "{err}");
    }

    /// ROADMAP_NEW I6: the writer's real contract is that the file it produces is one this app —
    /// and by extension any other GeoJSON reader — reads back unchanged. Checked by round trip
    /// rather than by asserting against a hand-written JSON string, which would only prove the
    /// writer still emits whatever it emitted when the test was written.
    #[test]
    fn every_geometry_type_survives_a_write_then_read_round_trip() {
        let props = |k: &str| {
            let mut m = serde_json::Map::new();
            m.insert("name".into(), serde_json::Value::String(k.into()));
            m
        };
        let original = vec![
            GisFeature {
                id: None,
                geometry: Geometry::Point([-97.5, 35.2]),
                properties: props("a point"),
            },
            GisFeature {
                id: None,
                geometry: Geometry::MultiPoint(vec![[-97.5, 35.2], [-96.0, 34.0]]),
                properties: props("some points"),
            },
            GisFeature {
                id: None,
                geometry: Geometry::LineString(vec![[-97.5, 35.2], [-96.0, 34.0]]),
                properties: props("a line"),
            },
            GisFeature {
                id: None,
                geometry: Geometry::MultiLineString(vec![vec![[-97.5, 35.2], [-96.0, 34.0]]]),
                properties: props("some lines"),
            },
            GisFeature {
                id: None,
                geometry: Geometry::Polygon(vec![
                    vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 0.0]],
                    vec![[1.0, 1.0], [2.0, 2.0], [2.0, 1.0], [1.0, 1.0]],
                ]),
                properties: props("a polygon with a hole"),
            },
            GisFeature {
                id: None,
                geometry: Geometry::MultiPolygon(vec![vec![vec![
                    [0.0, 0.0],
                    [1.0, 0.0],
                    [1.0, 1.0],
                    [0.0, 0.0],
                ]]]),
                properties: props("a multipolygon"),
            },
        ];

        let back = parse_geojson(&to_geojson(&original)).expect("our own output must parse");
        assert_eq!(back.len(), original.len());
        for (wrote, read) in original.iter().zip(&back) {
            assert_eq!(
                read.geometry,
                wrote.geometry,
                "{}",
                wrote.geometry.kind_name()
            );
            assert_eq!(read.properties, wrote.properties);
        }
    }

    #[test]
    fn an_empty_export_is_still_a_valid_empty_feature_collection() {
        // Exporting with nothing on the map must produce a file a GIS tool opens and reports as
        // empty, not malformed JSON or a bare `null`.
        let json = to_geojson(&[]);
        assert!(json.contains("FeatureCollection"), "{json}");
        assert!(parse_geojson(&json).expect("parses").is_empty());
    }

    #[test]
    fn polygon_holes_survive_as_rings_after_the_outer_boundary() {
        let json = r#"{"type": "Feature", "properties": {},
            "geometry": {"type": "Polygon", "coordinates": [
                [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [0.0, 0.0]],
                [[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 1.0]]
            ]}}"#;
        let features = parse_geojson(json).unwrap();
        let Geometry::Polygon(rings) = &features[0].geometry else {
            panic!("expected a polygon");
        };
        assert_eq!(rings.len(), 2, "outer boundary plus one hole");
        assert_eq!(rings[0].len(), 5);
        assert_eq!(rings[1].len(), 4);
    }

    #[test]
    fn a_legacy_crs_member_is_honoured_or_refused() {
        let utm = r#"{"type":"FeatureCollection",
            "crs":{"type":"name","properties":{"name":"urn:ogc:def:crs:EPSG::26914"}},
            "features":[{"type":"Feature","properties":{},
              "geometry":{"type":"Point","coordinates":[500000.0,3873000.0]}}]}"#;
        let f = parse_geojson(utm).unwrap();
        let Geometry::Point([lon, lat]) = f[0].geometry else {
            panic!("{:?}", f[0].geometry)
        };
        assert!(
            (lon + 99.0).abs() < 1e-9,
            "on zone 14's central meridian: {lon}"
        );
        assert!((lat - 35.0).abs() < 0.01, "{lat}");
        let wgs = utm
            .replace(
                "urn:ogc:def:crs:EPSG::26914",
                "urn:ogc:def:crs:OGC:1.3:CRS84",
            )
            .replace("500000.0,3873000.0", "-97.5,35.2");
        assert_eq!(
            parse_geojson(&wgs).unwrap()[0].geometry,
            Geometry::Point([-97.5, 35.2])
        );
        let state_plane = utm.replace("26914", "2267");
        let err = parse_geojson(&state_plane).unwrap_err().to_string();
        assert!(err.contains("2267"), "{err}");
    }

    #[test]
    fn a_feature_keeps_its_id_whether_text_or_number() {
        let json = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","id":"way/7","properties":{},"geometry":{"type":"Point","coordinates":[1,2]}},
            {"type":"Feature","id":12,"properties":{},"geometry":{"type":"Point","coordinates":[3,4]}},
            {"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[5,6]}}]}"#;
        let ids = |f: &[GisFeature]| f.iter().map(|f| f.id.clone()).collect::<Vec<_>>();
        let first = parse_geojson(json).unwrap();
        assert_eq!(ids(&first), [Some("way/7".into()), Some(12.into()), None]);
        assert_eq!(
            ids(&parse_geojson(&to_geojson(&first)).unwrap()),
            ids(&first)
        );
    }

    #[test]
    fn a_mixed_feature_is_written_back_as_the_one_feature_it_was() {
        let json = r#"{"type":"Feature","id":"a","properties":{"n":1},"geometry":{
            "type":"GeometryCollection","geometries":[
                {"type":"Point","coordinates":[1.0,2.0]},
                {"type":"Point","coordinates":[2.0,2.0]},
                {"type":"LineString","coordinates":[[1.0,2.0],[3.0,4.0]]}]}}"#;
        let f = parse_geojson(json).unwrap();
        assert_eq!(f.len(), 2, "the two points are one MultiPoint");
        assert_eq!(f[0].geometry.kind_name(), "MultiPoint");
        let doc: serde_json::Value = serde_json::from_str(&to_geojson(&f)).unwrap();
        assert_eq!(doc["features"].as_array().unwrap().len(), 1);
        assert_eq!(doc["features"][0]["geometry"]["type"], "GeometryCollection");
        assert_eq!(doc["features"][0]["id"], "a");
    }

    #[test]
    fn projected_coordinates_with_no_crs_are_refused_not_drawn_as_degrees() {
        let at = |x: &str| format!(r#"{{"type":"Point","coordinates":[{x}]}}"#);
        let err = parse_geojson(&at("640000.0,3900000.0"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("projected"), "{err}");
        assert!(
            parse_geojson(&at("190.5,-17.0")).is_ok(),
            "past the antimeridian"
        );
    }

    #[test]
    fn features_with_no_shape_are_counted_not_lost_in_silence() {
        let json = r#"{"type":"FeatureCollection","features":[
            {"type":"Feature","properties":{"n":1},"geometry":null},
            {"type":"Feature","properties":{},"geometry":{"type":"Point","coordinates":[1,2]}}]}"#;
        let (features, notes) = parse_geojson_noted(json).unwrap();
        assert_eq!(features.len(), 1);
        assert!(notes[0].starts_with("1 feature has no shape"), "{notes:?}");
    }

    #[test]
    fn written_rings_are_closed_and_wound_as_the_spec_has_them() {
        let f = GisFeature {
            id: None,
            // Clockwise and open, with a counterclockwise hole.
            geometry: Geometry::Polygon(vec![
                vec![[0.0, 0.0], [0.0, 4.0], [4.0, 4.0], [4.0, 0.0]],
                vec![[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 1.0]],
            ]),
            properties: Default::default(),
        };
        let back = parse_geojson(&to_geojson(&[f])).unwrap();
        let Geometry::Polygon(rings) = &back[0].geometry else {
            panic!("{back:?}");
        };
        assert_eq!((rings[0].len(), rings[0].first()), (5, rings[0].last()));
        assert!(crate::shapefile::signed_area2(&rings[0]) > 0.0);
        assert!(crate::shapefile::signed_area2(&rings[1]) < 0.0);
    }
}

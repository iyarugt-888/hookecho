//! Writing what is currently on the map out as GeoJSON (ROADMAP_NEW I6) — the mirror of
//! [`crate::gis_import`], and the half Phase I's stated audience (emergency management, research,
//! broadcast) actually needs to get work out of this app and into QGIS/ArcGIS or a briefing.
//!
//! Everything exportable here was already held in `[lon, lat]`, so this is a translation, not a
//! computation: freehand annotations, saved markers, watch zones, storm cells, and every overlay
//! polygon currently assembled for display (which is `app.rs`'s own `rebuild_overlays` output, so
//! an export contains exactly what the map shows — filters, toggles and all — rather than every
//! feature ever fetched).
//!
//! Each feature carries a `hookecho` property naming what it came from, so a re-import (or a
//! third-party tool) can tell an annotation from a warning polygon without guessing from geometry.

use crate::app::Stroke2d;
use crate::settings::{AlertPolygon, Marker};
use serde_json::{Map, Value};
use wxdata::gis::{Geometry, GisFeature};
use wxdata::level3::Cell;
use wxdata::overlay::GeoFeature;

/// Everything on the map worth writing out, borrowed from the app for one export.
pub(crate) struct MapContents<'a> {
    pub strokes: &'a [Stroke2d],
    pub markers: &'a [Marker],
    pub zones: &'a [AlertPolygon],
    pub cells: &'a [Cell],
    /// The assembled overlay set (`app.rs`'s `self.overlays`): warnings, outlooks, watch boxes,
    /// ProbSevere, fire perimeters and any imported shapes, already filtered to what is displayed.
    pub overlays: &'a [GeoFeature],
    /// The imported GIS layers' features as shown (ROADMAP_PARITY M4.1), each with the attributes
    /// its file gave it and a `layer` property: written as they are, points and lines included.
    /// A caller passing these leaves the imported polygons out of `overlays`.
    pub imported: &'a [GisFeature],
    /// Manual storm-motion tracks as written by `ManualTrack::to_features`: each projected path
    /// and its uncertainty swath, with the motion, time and source they were drawn from.
    pub tracks: &'a [GisFeature],
    /// The planned routes (ROADMAP_NEW L), the chosen one first in the file's eyes by its
    /// `selected` property, with the engine that computed them.
    pub routes: &'a [wxdata::route::Route],
    pub route_selected: usize,
    pub route_engine: &'a str,
    /// Model contour lines as written by the contour layer: each line with its field, level,
    /// unit, model, run and valid time.
    pub contours: &'a [GisFeature],
}

/// Whose roads both routing engines run on; the licence asks for it wherever the route goes.
const ROADS: &str = "\u{a9} OpenStreetMap contributors (ODbL)";

fn props(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> Map<String, Value> {
    pairs
        .into_iter()
        .filter(|(_, v)| !v.is_null())
        .map(|(k, v)| (k.to_string(), v))
        .collect()
}

fn text(s: impl Into<String>) -> Value {
    Value::String(s.into())
}

fn number64(v: f64) -> Value {
    serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
}

fn number(v: Option<f32>) -> Value {
    v.and_then(|v| serde_json::Number::from_f64(v as f64))
        .map_or(Value::Null, Value::Number)
}

/// GeoJSON requires a linear ring to be closed (first position repeated last). Rings that came
/// from a GeoJSON feed already are; a locally drawn one (`AlertPolygon`, whose own doc comment
/// calls it an outer ring the user clicked out) is not, and writing it open produces a file some
/// readers reject and others silently repair differently.
fn closed(ring: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut out = ring.to_vec();
    match (out.first().copied(), out.last().copied()) {
        (Some(first), Some(last)) if first != last => out.push(first),
        _ => {}
    }
    out
}

fn hex(c: egui::Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

/// Every feature an export of `map` contains. Order is stable and grouped by kind so a written
/// file reads predictably; a caller that wants only one kind filters on the `hookecho` property.
pub(crate) fn to_features(map: &MapContents<'_>) -> Vec<GisFeature> {
    let mut out = Vec::new();

    // A freehand scribble is a line, not an area — even one drawn as a closed-looking circle,
    // which is the usual "circle this storm" gesture but not a polygon the user declared.
    for stroke in map.strokes {
        if stroke.points.len() < 2 {
            continue;
        }
        out.push(GisFeature {
            id: None,
            geometry: Geometry::LineString(stroke.points.clone()),
            properties: props([
                ("hookecho", text("annotation")),
                ("color", text(hex(stroke.color))),
            ]),
        });
    }

    for marker in map.markers {
        out.push(GisFeature {
            id: None,
            geometry: Geometry::Point([marker.lon, marker.lat]),
            properties: props([
                ("hookecho", text("marker")),
                ("name", text(marker.name.clone())),
            ]),
        });
    }

    for zone in map.zones {
        if zone.ring.len() < 3 {
            continue;
        }
        out.push(GisFeature {
            id: None,
            geometry: Geometry::Polygon(vec![closed(&zone.ring)]),
            properties: props([
                ("hookecho", text("watch-zone")),
                ("name", text(zone.name.clone())),
            ]),
        });
    }

    // Storm cells export as points carrying their own scan-derived numbers: a cell position with
    // no movement or intensity beside it is the one part of this that would be useless elsewhere.
    for cell in map.cells {
        out.push(GisFeature {
            id: None,
            geometry: Geometry::Point([cell.lon, cell.lat]),
            properties: props([
                ("hookecho", text("storm-cell")),
                ("id", text(cell.id.clone())),
                ("title", text(cell.title.clone())),
                ("movement_deg", number(cell.mvt_deg)),
                ("movement_kt", number(cell.mvt_kt)),
                ("max_dbz", number(cell.max_dbz)),
                ("top_kft", number(cell.top_kft)),
                ("vil", number(cell.vil)),
                (
                    "time",
                    cell.time.map_or(Value::Null, |t| text(t.to_rfc3339())),
                ),
            ]),
        });
    }

    out.extend(map.imported.iter().cloned());
    out.extend(map.tracks.iter().cloned());
    out.extend(map.contours.iter().cloned());

    // Routes as the provider returned them: its road geometry, distance and time, unchanged.
    for (i, r) in map.routes.iter().enumerate() {
        if r.coords.len() < 2 {
            continue;
        }
        out.push(GisFeature {
            id: None,
            geometry: Geometry::LineString(r.coords.clone()),
            properties: props([
                ("hookecho", text("route")),
                ("selected", Value::Bool(i == map.route_selected)),
                ("engine", text(map.route_engine)),
                ("summary", text(r.summary.clone())),
                ("distance_m", number64(r.distance_m)),
                ("duration_s", number64(r.duration_s)),
                ("attribution", text(ROADS)),
            ]),
        });
    }

    for feature in map.overlays {
        if feature.rings.is_empty() {
            continue;
        }
        // A warning is only one between these times, and a file is opened long after them.
        let alert = feature.alert.as_ref();
        let time = |t: Option<chrono::DateTime<chrono::Utc>>| {
            t.map_or(Value::Null, |t| text(t.to_rfc3339()))
        };
        out.push(GisFeature {
            id: None,
            geometry: Geometry::Polygon(feature.rings.iter().map(|r| closed(r)).collect()),
            properties: props([
                (
                    "hookecho",
                    text(format!("{:?}", feature.kind).to_lowercase()),
                ),
                ("title", text(feature.title.clone())),
                ("detail", text(feature.detail.clone())),
                (
                    "alert_id",
                    alert.map_or(Value::Null, |a| text(a.id.clone())),
                ),
                ("issued_utc", time(alert.and_then(|a| a.issued))),
                ("effective_utc", time(alert.and_then(|a| a.effective))),
                ("expires_utc", time(alert.and_then(|a| a.expires))),
            ]),
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxdata::overlay::FeatureKind;

    /// The whole export as one document — what `export_map_geojson` does in two steps, since it
    /// needs the feature count for its own toast before serializing.
    fn to_geojson(map: &MapContents<'_>) -> String {
        wxdata::gis::to_geojson(&to_features(map))
    }

    fn empty() -> MapContents<'static> {
        MapContents {
            strokes: &[],
            markers: &[],
            zones: &[],
            cells: &[],
            overlays: &[],
            imported: &[],
            tracks: &[],
            routes: &[],
            route_selected: 0,
            route_engine: "",
            contours: &[],
        }
    }

    fn kind_of(f: &GisFeature) -> &str {
        f.properties
            .get("hookecho")
            .and_then(|v| v.as_str())
            .unwrap_or("")
    }

    #[test]
    fn an_empty_map_exports_a_valid_empty_document() {
        let json = to_geojson(&empty());
        assert!(wxdata::gis::parse_geojson(&json).unwrap().is_empty());
    }

    #[test]
    fn a_stroke_exports_as_a_line_with_its_own_color() {
        let strokes = vec![Stroke2d {
            points: vec![[-97.0, 35.0], [-96.9, 35.1]],
            color: egui::Color32::from_rgb(255, 80, 80),
        }];
        let out = to_features(&MapContents {
            strokes: &strokes,
            ..empty()
        });
        assert_eq!(out.len(), 1);
        assert_eq!(kind_of(&out[0]), "annotation");
        assert_eq!(
            out[0].properties.get("color").and_then(|v| v.as_str()),
            Some("#FF5050")
        );
        assert_eq!(
            out[0].geometry,
            Geometry::LineString(vec![[-97.0, 35.0], [-96.9, 35.1]])
        );
    }

    #[test]
    fn a_one_point_stroke_is_dropped_rather_than_written_as_a_degenerate_line() {
        let strokes = vec![Stroke2d {
            points: vec![[-97.0, 35.0]],
            color: egui::Color32::WHITE,
        }];
        assert!(to_features(&MapContents {
            strokes: &strokes,
            ..empty()
        })
        .is_empty());
    }

    #[test]
    fn a_watch_zone_ring_is_closed_on_the_way_out() {
        let zones = vec![AlertPolygon {
            name: "Yard".into(),
            ring: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
        }];
        let out = to_features(&MapContents {
            zones: &zones,
            ..empty()
        });
        let Geometry::Polygon(rings) = &out[0].geometry else {
            panic!("a zone must export as a polygon");
        };
        assert_eq!(
            rings[0].first(),
            rings[0].last(),
            "GeoJSON linear rings must close: {rings:?}"
        );
        assert_eq!(rings[0].len(), 4, "closing adds exactly one position");
    }

    #[test]
    fn an_already_closed_ring_is_not_closed_twice() {
        let zones = vec![AlertPolygon {
            name: "Yard".into(),
            ring: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0]],
        }];
        let out = to_features(&MapContents {
            zones: &zones,
            ..empty()
        });
        let Geometry::Polygon(rings) = &out[0].geometry else {
            panic!("a zone must export as a polygon");
        };
        assert_eq!(rings[0].len(), 4);
    }

    #[test]
    fn a_storm_cell_carries_its_movement_and_intensity_and_omits_what_it_lacks() {
        let cells = vec![Cell {
            lon: -97.5,
            lat: 35.2,
            id: "O7".into(),
            title: "O7".into(),
            mvt_deg: Some(240.0),
            mvt_kt: Some(35.0),
            max_dbz: Some(62.0),
            vil: None,
            ..Default::default()
        }];
        let out = to_features(&MapContents {
            cells: &cells,
            ..empty()
        });
        assert_eq!(kind_of(&out[0]), "storm-cell");
        assert_eq!(out[0].geometry, Geometry::Point([-97.5, 35.2]));
        assert_eq!(
            out[0].properties.get("max_dbz").and_then(|v| v.as_f64()),
            Some(62.0)
        );
        assert!(
            !out[0].properties.contains_key("vil"),
            "a missing value is left out, not written as null"
        );
    }

    #[test]
    fn an_overlay_polygon_keeps_its_kind_and_title() {
        let overlays = vec![GeoFeature {
            rings: vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0]]],
            fill: [0; 4],
            stroke: [0; 4],
            kind: FeatureKind::Warning,
            title: "Tornado Warning".into(),
            detail: "…".into(),
            alert: None,
        }];
        let out = to_features(&MapContents {
            overlays: &overlays,
            ..empty()
        });
        assert_eq!(kind_of(&out[0]), "warning");
        assert_eq!(
            out[0].properties.get("title").and_then(|v| v.as_str()),
            Some("Tornado Warning")
        );
    }

    #[test]
    fn a_warning_leaves_with_the_times_it_holds_between() {
        let at = |s: &str| Some(s.parse::<chrono::DateTime<chrono::Utc>>().unwrap());
        let overlays = vec![GeoFeature {
            rings: vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]],
            fill: [0; 4],
            stroke: [0; 4],
            kind: FeatureKind::Warning,
            title: "Tornado Warning".into(),
            detail: String::new(),
            alert: Some(wxdata::overlay::AlertInfo {
                id: "urn:1".into(),
                issued: at("2013-05-20T19:40:00Z"),
                expires: at("2013-05-20T20:15:00Z"),
                ..Default::default()
            }),
        }];
        let json = to_geojson(&MapContents {
            overlays: &overlays,
            ..empty()
        });
        let p = &wxdata::gis::parse_geojson(&json).unwrap()[0].properties;
        assert_eq!(p["alert_id"], "urn:1");
        assert_eq!(p["issued_utc"], "2013-05-20T19:40:00+00:00");
        assert_eq!(p["expires_utc"], "2013-05-20T20:15:00+00:00");
        assert!(!p.contains_key("effective_utc"), "not given, not made up");
    }

    /// The point of writing GeoJSON is that something else can read it — including this app's own
    /// importer, which is the one reader available to test against here.
    #[test]
    fn an_export_reads_back_through_this_apps_own_importer() {
        let strokes = vec![Stroke2d {
            points: vec![[-97.0, 35.0], [-96.9, 35.1]],
            color: egui::Color32::WHITE,
        }];
        let markers = vec![Marker {
            id: "m1".into(),
            name: "Home".into(),
            lon: -97.5,
            lat: 35.2,
            icon: None,
            alert_radius_mi: 0.0,
            video_url: String::new(),
            home: true,
        }];
        let json = to_geojson(&MapContents {
            strokes: &strokes,
            markers: &markers,
            ..empty()
        });
        let back = wxdata::gis::parse_geojson(&json).expect("our own export must parse");
        assert_eq!(back.len(), 2);
        assert_eq!(kind_of(&back[0]), "annotation");
        assert_eq!(kind_of(&back[1]), "marker");
        assert_eq!(back[1].geometry, Geometry::Point([-97.5, 35.2]));
    }

    /// Imported points and lines leave with the attributes their file gave them, and the layer
    /// they belong to, and read back through this app's own importer.
    #[test]
    fn imported_points_and_lines_export_with_their_own_attributes() {
        let attrs = |name: &str| {
            let mut p = Map::new();
            p.insert("NAME".into(), text(name));
            p.insert("hookecho".into(), text("imported"));
            p.insert("layer".into(), text("Sirens"));
            p
        };
        let imported = vec![
            GisFeature {
                id: None,
                geometry: Geometry::Point([-97.4, 35.2]),
                properties: attrs("Siren 12"),
            },
            GisFeature {
                id: None,
                geometry: Geometry::LineString(vec![[-97.5, 35.1], [-97.3, 35.3]]),
                properties: attrs("Route 9"),
            },
        ];
        let json = to_geojson(&MapContents {
            imported: &imported,
            ..empty()
        });
        let back = crate::gis_import::load_geojson(&json).expect("reads back");
        assert_eq!(back.features.len(), 2);
        for (f, name) in back.features.iter().zip(["Siren 12", "Route 9"]) {
            assert_eq!(f.properties["NAME"], text(name));
            assert_eq!(f.properties["layer"], text("Sirens"));
        }
        assert!(matches!(back.features[0].geometry, Geometry::Point(_)));
        assert!(matches!(back.features[1].geometry, Geometry::LineString(_)));
    }

    /// Planned routes leave as the provider's own road geometry with its distance and time, and
    /// which one was chosen; a degenerate route is left out.
    #[test]
    fn routes_export_with_their_distance_time_and_choice() {
        let routes = vec![
            wxdata::route::Route {
                coords: vec![[-97.5, 35.4], [-97.3, 35.5]],
                distance_m: 21_500.0,
                duration_s: 1_260.0,
                summary: "I-40 E".into(),
            },
            wxdata::route::Route {
                coords: vec![[-97.5, 35.4]],
                distance_m: 0.0,
                duration_s: 0.0,
                summary: String::new(),
            },
        ];
        let out = to_features(&MapContents {
            routes: &routes,
            route_selected: 0,
            route_engine: "OSRM",
            ..empty()
        });
        assert_eq!(out.len(), 1);
        let p = &out[0].properties;
        assert_eq!(p["hookecho"], "route");
        assert_eq!(p["selected"], true);
        assert_eq!(p["engine"], "OSRM");
        assert_eq!(p["distance_m"], 21_500.0);
        assert_eq!(p["summary"], "I-40 E");
        assert!(p["attribution"].as_str().unwrap().contains("OpenStreetMap"));
    }
}

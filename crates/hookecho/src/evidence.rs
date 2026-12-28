//! What a snapshot shows that its source will not give again: stations, storm reports and the
//! outlines of warnings, watches and outlooks. They are copied when the snapshot is saved, a file
//! beside its picture, and never leave the device with a briefing. Everything with an archive
//! (radar, satellite, model runs) is only named.

use crate::library::pictures;
use serde::{Deserialize, Serialize};
use wxdata::metar::SurfaceOb;
use wxdata::overlay::GeoFeature;
use wxdata::spc::StormReport;

/// The most one snapshot keeps.
const MOST: usize = if cfg!(target_arch = "wasm32") {
    400_000
} else {
    4_000_000
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Evidence {
    /// By the key of the layer they were on.
    pub shapes: Vec<(String, Vec<GeoFeature>)>,
    pub stations: Vec<SurfaceOb>,
    pub reports: Vec<StormReport>,
}

/// West, south, east, north.
pub type Bounds = (f64, f64, f64, f64);

fn within(b: &Bounds, lon: f64, lat: f64) -> bool {
    (b.0..=b.2).contains(&lon) && (b.1..=b.3).contains(&lat)
}

/// The features that reach into any of `views`.
pub fn shapes_in(all: &[GeoFeature], views: &[Bounds]) -> Vec<GeoFeature> {
    let reaches = |f: &&GeoFeature| {
        f.bbox().is_some_and(|w| {
            views
                .iter()
                .any(|b| w.0 <= b.2 && w.2 >= b.0 && w.1 <= b.3 && w.3 >= b.1)
        })
    };
    all.iter().filter(reaches).cloned().collect()
}

/// Whether a point is in any of `views`.
pub fn seen(views: &[Bounds], lon: f64, lat: f64) -> bool {
    views.iter().any(|b| within(b, lon, lat))
}

impl Evidence {
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.stations.is_empty() && self.reports.is_empty()
    }

    pub fn shapes(&self, key: &str) -> Option<&[GeoFeature]> {
        let of = self.shapes.iter().find(|s| s.0 == key);
        of.map(|s| s.1.as_slice())
    }

    pub fn put(&self, id: &str) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > MOST {
            return Err("there is too much of it in this view".into());
        }
        pictures::put_kept(id, &bytes)
    }

    pub fn get(id: &str) -> Option<Self> {
        serde_json::from_slice(&pictures::get_kept(id)?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_reaches_the_view_is_kept_and_it_comes_back_whole() {
        let f = |x: f64| GeoFeature {
            rings: vec![vec![[x, 35.0], [x + 1.0, 35.0], [x + 1.0, 36.0]]],
            fill: [1, 2, 3, 4],
            stroke: [5, 6, 7, 8],
            kind: wxdata::overlay::FeatureKind::Warning,
            title: "Tornado Warning".into(),
            detail: "d".into(),
            alert: None,
        };
        let view = [(-98.0, 35.0, -97.0, 36.0), (-88.0, 30.0, -87.0, 31.0)];
        let got = shapes_in(&[f(-98.5), f(-120.0)], &view);
        assert_eq!(got.len(), 1);
        assert!(seen(&view, -87.5, 30.5) && !seen(&view, -90.0, 35.0));
        let e = Evidence {
            shapes: vec![("warnings".into(), got)],
            ..Default::default()
        };
        e.put("0a0b0c0d").unwrap();
        let back = Evidence::get("0a0b0c0d").unwrap();
        assert_eq!(back.shapes("warnings").unwrap()[0].title, "Tornado Warning");
        assert!(back.shapes("watches").is_none() && !back.is_empty());
        assert!(Evidence::get("0a0b0c0e").is_none());
        assert!(e.put("../x").is_err());
    }
}

//! Case-study packages (ROADMAP_NEW K3): a portable JSON file that reopens an analysis — which
//! radars, which products, which moment in time and how long a replay around it, and the
//! annotations and bookmarks made along the way — on another machine or a year later.
//!
//! It is a [`Workspace`] (the pane arrangement, which the app already knows how to capture and
//! restore) plus what a workspace deliberately leaves out because it belongs to the moment: the
//! analysis time and replay window, bookmarks, markers, watch zones, freehand strokes and the
//! user-defined products the analysis used. Radar data itself is not packed — every volume the
//! case points at is public and refetched on open — so a case is a few kilobytes.
//!
//! Opening a case *adds* its bookmarks, markers, zones, strokes and products to what is already
//! there rather than replacing them: an analyst opening a colleague's case keeps their own.

use crate::settings::{AlertPolygon, Bookmark, Marker};
use crate::workspace::Workspace;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The manifest format this build writes, and the newest it reads.
pub const FORMAT: u32 = 1;

/// One freehand annotation, as stored: a `[lon, lat]` polyline and its colour as premultiplied
/// RGBA (egui's own `Color32` layout).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseStroke {
    pub points: Vec<[f64; 2]>,
    pub rgba: [u8; 4],
}

/// Everything a case reopens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseManifest {
    /// [`FORMAT`] when written; a newer one than this build knows is refused on open.
    pub format: u32,
    pub name: String,
    /// The app version that wrote it, for a reader wondering why something did not come back.
    pub app_version: String,
    pub created_utc: DateTime<Utc>,
    /// The analysis instant every pane seeks to; `None` for a case saved while following live,
    /// which reopens live.
    pub time_utc: Option<DateTime<Utc>>,
    /// Replay window around `time_utc`, minutes; 0 is a still.
    pub span_min: u16,
    /// The radars the panes show, in pane order — for a reader of the file; `workspace` is what
    /// restores them.
    pub sites: Vec<String>,
    pub workspace: Workspace,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub zones: Vec<AlertPolygon>,
    #[serde(default)]
    pub strokes: Vec<CaseStroke>,
    #[serde(default)]
    pub udp_products: Vec<wxdata::udp::ProductDef>,
    /// Manual storm-motion tracks (ROADMAP_PARITY M2.4), each with the analysis time it was set
    /// for and the storm it was started from. Additive: a build that does not know them opens
    /// the rest of the case. They reopen as historical, never as a live estimate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual_tracks: Vec<CaseTrack>,
    /// Notes on storms (1008.md B3), each with the radar, SCIT cell and table time it was written
    /// against. Additive like `manual_tracks`; they reopen as historical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub storm_notes: Vec<CaseStormNote>,
    /// A feature followed through the loop (ROADMAP_NEW R4), its fixes as they were, hand fixes
    /// included. Additive like the others; it reopens as it was saved, not searched again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_track: Option<CaseFeatureTrack>,
    /// Free text for whoever opens it next.
    #[serde(default)]
    pub notes: String,
}

/// A followed feature as a case keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseFeatureTrack {
    pub kind: wxdata::feature_track::FeatureKind,
    pub site: String,
    /// The volume time and point the analyst picked.
    pub seed_time: DateTime<Utc>,
    pub seed: [f64; 2],
    /// Fixes moved by hand, by volume time.
    #[serde(default)]
    pub overrides: Vec<(DateTime<Utc>, [f64; 2])>,
    pub fixes: Vec<wxdata::feature_track::Fix>,
    /// A contour's reflectivity (dBZ).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f32>,
}

/// A note on a storm as a case keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseStormNote {
    pub text: String,
    pub site: String,
    /// SCIT's cell ID when it was written.
    pub cell: String,
    /// The storm table's time; absent when the table carried none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan: Option<DateTime<Utc>>,
    /// Where the storm was, `[lon, lat]`.
    pub at: [f64; 2],
    pub written: DateTime<Utc>,
}

/// A manual storm-motion track as a case keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseTrack {
    /// Where the storm (or a line's middle) was at `t0`, `[lon, lat]`.
    pub origin: [f64; 2],
    /// Toward, degrees clockwise from north.
    pub bearing_deg: f64,
    pub speed_kmh: f64,
    /// The analysis time the motion was set for.
    pub t0: DateTime<Utc>,
    pub left_width_km: f64,
    pub right_width_km: f64,
    pub cone_deg: f64,
    #[serde(default)]
    pub mark_interval_min: u32,
    /// A line track's edge at `t0`; empty for a single storm.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edge: Vec<[f64; 2]>,
    /// The SCIT cell it was started from, that table's time, and SCIT's motion then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_cell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_scan: Option<DateTime<Utc>>,
    /// The radar whose table that cell was in (SCIT IDs are per radar).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_site: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scit_motion: Option<(f64, f64)>,
}

impl CaseManifest {
    pub fn to_json(&self) -> String {
        // Serialising plain data cannot fail; an empty string would only hide a bug.
        serde_json::to_string_pretty(self).expect("a case manifest serialises")
    }

    /// Parse a manifest, refusing one written by a newer build (its fields may mean things this
    /// one would get wrong) and anything that is not a case at all.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let m: CaseManifest =
            serde_json::from_str(json).map_err(|e| format!("not a HookEcho case file: {e}"))?;
        if m.format > FORMAT {
            return Err(format!(
                "written by a newer HookEcho (case format {}, this build reads up to {FORMAT})",
                m.format
            ));
        }
        if m.workspace.panes.is_empty() {
            return Err("the case has no panes".to_string());
        }
        Ok(m)
    }

    /// A file name for this case: its name reduced to letters, digits and dashes.
    pub fn file_name(&self) -> String {
        let slug = slug(&self.name);
        if slug.is_empty() {
            "case.hookecho.json".to_string()
        } else {
            format!("{slug}.hookecho.json")
        }
    }
}

/// `name` in small letters, digits and single dashes.
pub fn slug(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    slug.trim_end_matches('-').to_string()
}

/// The default name for a case: the first pane's radar and the analysis time, or "live".
pub fn default_name(sites: &[String], time: Option<DateTime<Utc>>) -> String {
    let site = sites.first().map_or("HookEcho", String::as_str);
    match time {
        Some(t) => format!("{site} {}", t.format("%Y-%m-%d %H:%MZ")),
        None => format!("{site} live"),
    }
}

/// Append each of `incoming` whose key is not already in `existing`; returns how many were added.
/// Opening a case twice, or a case that carries something the analyst already had, must not
/// duplicate it.
pub fn merge_by<T: Clone, K: PartialEq>(
    existing: &mut Vec<T>,
    incoming: &[T],
    key: impl Fn(&T) -> K,
) -> usize {
    let mut added = 0;
    for item in incoming {
        let k = key(item);
        if !existing.iter().any(|e| key(e) == k) {
            existing.push(item.clone());
            added += 1;
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::PaneSnap;

    fn manifest() -> CaseManifest {
        let pane: PaneSnap = serde_json::from_value(serde_json::json!({
            "site": "KTLX", "moment": "Reflectivity", "tilt": 0, "srv": false,
            "basemap": "dark", "lon": -97.5, "lat": 35.3, "zoom": 9.0,
        }))
        .expect("a minimal pane snapshot");
        let workspace: Workspace = serde_json::from_value(serde_json::json!({
            "name": "case", "panes": [pane],
        }))
        .expect("a minimal workspace");
        let time = "2013-05-20T20:08:00Z".parse().unwrap();
        CaseManifest {
            format: FORMAT,
            name: default_name(&["KTLX".into()], Some(time)),
            app_version: "test".into(),
            created_utc: time,
            time_utc: Some(time),
            span_min: 60,
            sites: vec!["KTLX".into()],
            workspace,
            bookmarks: Vec::new(),
            markers: Vec::new(),
            zones: vec![AlertPolygon {
                name: "Moore".into(),
                ring: vec![[-97.5, 35.3], [-97.4, 35.3], [-97.4, 35.4]],
            }],
            strokes: vec![CaseStroke {
                points: vec![[-97.5, 35.3], [-97.45, 35.33]],
                rgba: [255, 80, 80, 255],
            }],
            udp_products: Vec::new(),
            manual_tracks: Vec::new(),
            storm_notes: vec![CaseStormNote {
                text: "wall cloud".into(),
                site: "KTLX".into(),
                cell: "K3".into(),
                scan: Some(time),
                at: [-97.5, 35.3],
                written: time,
            }],
            feature_track: Some(CaseFeatureTrack {
                kind: wxdata::feature_track::FeatureKind::Rotation,
                site: "KTLX".into(),
                seed_time: time,
                seed: [-97.52, 35.31],
                overrides: vec![(time, [-97.55, 35.32])],
                fixes: vec![wxdata::feature_track::Fix {
                    time,
                    ll: [-97.55, 35.32],
                    value: Some(0.0455),
                    confidence: 1.0,
                    manual: true,
                }],
                threshold: None,
            }),
            notes: "Moore, EF5".into(),
        }
    }

    #[test]
    fn a_case_round_trips_and_is_named_for_its_radar_and_time() {
        let m = manifest();
        assert_eq!(m.name, "KTLX 2013-05-20 20:08Z");
        assert_eq!(m.file_name(), "ktlx-2013-05-20-20-08z.hookecho.json");
        let back = CaseManifest::from_json(&m.to_json()).unwrap();
        assert_eq!(back, m);
        assert_eq!(default_name(&[], None), "HookEcho live");
    }

    #[test]
    fn a_newer_format_or_an_empty_or_foreign_file_is_refused() {
        let mut m = manifest();
        m.format = FORMAT + 1;
        let e = CaseManifest::from_json(&m.to_json()).unwrap_err();
        assert!(e.contains("newer HookEcho"), "{e}");
        let mut empty = manifest();
        empty.workspace.panes.clear();
        assert!(CaseManifest::from_json(&empty.to_json()).is_err());
        let e = CaseManifest::from_json(r#"{"default_site":"KTLX"}"#).unwrap_err();
        assert!(e.contains("not a HookEcho case"), "{e}");
    }

    #[test]
    fn a_case_written_before_the_optional_lists_existed_still_opens() {
        let mut v: serde_json::Value = serde_json::from_str(&manifest().to_json()).unwrap();
        for k in [
            "bookmarks",
            "markers",
            "zones",
            "strokes",
            "udp_products",
            "feature_track",
            "notes",
        ] {
            v.as_object_mut().unwrap().remove(k);
        }
        let m = CaseManifest::from_json(&v.to_string()).unwrap();
        assert!(m.zones.is_empty() && m.notes.is_empty() && m.feature_track.is_none());
    }

    #[test]
    fn merging_adds_only_what_is_not_already_there() {
        let mut have = vec![("a", 1), ("b", 2)];
        let added = merge_by(&mut have, &[("b", 9), ("c", 3), ("c", 4)], |x| x.0);
        assert_eq!(added, 1);
        assert_eq!(have, vec![("a", 1), ("b", 2), ("c", 3)]);
        // Opening the same case again adds nothing.
        assert_eq!(merge_by(&mut have, &[("c", 3)], |x| x.0), 0);
    }
}

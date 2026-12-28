//! Named ways into a forecast: model, product or inventory field with its level, where the map
//! goes, and which hour. Kept in the settings file, in the user's own order.
use crate::app::model_field::SavedFieldPick;
use crate::model_browser::{format_lead, BModel, Product, Selection};
use serde::{Deserialize, Serialize};

/// The hour a preset opens at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum When {
    /// The first forecast hour after the radar scan on the map.
    AfterScan,
    /// The hour the forecast is already on.
    Keep,
    /// A lead from the start of the run, in minutes.
    Lead(u16),
}

impl When {
    pub fn label(self) -> String {
        match self {
            When::AfterScan => "Next hour after the scan".into(),
            When::Keep => "Keep the forecast hour".into(),
            When::Lead(m) => format!("Always {}", format_lead(m)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub lon: f64,
    pub lat: f64,
    pub zoom: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelPreset {
    pub id: u64,
    pub name: String,
    /// `Selection::slug`, as text: one from a newer version is kept, and not offered.
    pub pick: String,
    /// A field and its level from the model's inventory, instead of the product.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) field: Option<SavedFieldPick>,
    /// `None`: wherever the map is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Region>,
    pub when: When,
}

pub const MOST: usize = 24;
pub const NAME_MOST: usize = 32;

impl ModelPreset {
    pub fn selection(&self) -> Option<Selection> {
        Selection::from_slug(&self.pick)
    }

    /// What it opens, in full.
    pub fn describes(&self) -> String {
        let what = match (&self.field, self.selection()) {
            (Some(f), Some(_)) => format!("{} · {}", f.model.source_id(), f.pick().label()),
            (None, Some(s)) => format!("{} · {}", s.model.label(), s.product.row_label()),
            (_, None) => return "Not in this version of the app".into(),
        };
        let place = if self.region.is_some() {
            "its own place"
        } else {
            "where the map is"
        };
        format!("{what} · {place} · {}", self.when.label())
    }
}

/// What a clean install starts with.
fn starter() -> ModelPreset {
    ModelPreset {
        id: 1,
        name: "HRRR radar".into(),
        pick: Selection {
            model: BModel::Hrrr,
            product: Product::Reflectivity,
        }
        .slug(),
        field: None,
        region: None,
        when: When::AfterScan,
    }
}

/// The starter and, from a file that had them, the pinned models, which kept the hour.
pub fn seeded(pins: &[String]) -> Vec<ModelPreset> {
    let mut all = vec![starter()];
    for pin in pins {
        if *pin == all[0].pick || all.len() == MOST {
            continue;
        }
        let name = Selection::from_slug(pin).map_or_else(
            || pin.clone(),
            |s| format!("{} {}", s.model.label(), s.product.label()),
        );
        all.push(ModelPreset {
            id: next_id(&all),
            name: tidy(&name),
            pick: pin.clone(),
            field: None,
            region: None,
            when: When::Keep,
        });
    }
    all
}

pub fn next_id(all: &[ModelPreset]) -> u64 {
    all.iter().map(|p| p.id).max().unwrap_or(0) + 1
}

pub fn tidy(name: &str) -> String {
    let line = name.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(NAME_MOST).collect()
}

/// `name`, or the first of "name 2", "name 3" that no other preset has.
pub fn unused_name(all: &[ModelPreset], name: &str) -> String {
    let taken = |n: &str| all.iter().any(|p| p.name == n);
    let base = tidy(name);
    if !taken(&base) {
        return base;
    }
    let short: String = base.chars().take(NAME_MOST - 3).collect();
    (2..)
        .map(|n| format!("{short} {n}"))
        .find(|n| !taken(n))
        .unwrap_or(base)
}

/// Put `id` first in the list of those used, newest first.
pub fn used(recent: &mut Vec<u64>, id: u64) {
    recent.retain(|x| *x != id);
    recent.insert(0, id);
    recent.truncate(4);
}

/// The presets a file names that this version can read. A bad one costs only itself.
pub fn known<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<ModelPreset>, D::Error> {
    let mut all: Vec<ModelPreset> = Vec::new();
    for v in Vec::<serde_json::Value>::deserialize(d)? {
        let Ok(p) = serde_json::from_value::<ModelPreset>(v) else {
            continue;
        };
        let place = p.region.is_none_or(|r| {
            r.lon.abs() <= 180.0 && r.lat.abs() <= 85.0 && (0.0..=24.0).contains(&r.zoom)
        });
        if place && all.len() < MOST && all.iter().all(|x| x.id != p.id) {
            all.push(p);
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_install_gets_one_and_old_pins_come_along() {
        let clean = seeded(&[]);
        assert_eq!(clean.len(), 1);
        assert_eq!(clean[0].selection().unwrap().model, BModel::Hrrr);
        assert_eq!(clean[0].when, When::AfterScan);
        let gfs = Selection {
            model: BModel::Gfs,
            product: BModel::Gfs.default_product(),
        }
        .slug();
        let old = seeded(&[gfs.clone(), clean[0].pick.clone(), "later/thing".into()]);
        assert_eq!(old.len(), 3, "the starter is not there twice");
        assert_eq!((old[1].pick.as_str(), old[1].when), (&*gfs, When::Keep));
        assert_eq!(old[2].selection(), None);
        assert_eq!(old[2].describes(), "Not in this version of the app");
    }

    #[test]
    fn a_file_with_a_strange_preset_keeps_the_others() {
        #[derive(Deserialize)]
        struct File {
            #[serde(deserialize_with = "known")]
            p: Vec<ModelPreset>,
        }
        let mut good = serde_json::to_value(starter()).unwrap();
        good["when"] = serde_json::json!({ "Lead": 180 });
        let mut far = good.clone();
        far["id"] = 9.into();
        far["region"] = serde_json::json!({ "lon": 500.0, "lat": 0.0, "zoom": 5.0 });
        let text = serde_json::json!({ "p": [{ "id": "x" }, good, good, far, 7] }).to_string();
        let f: File = serde_json::from_str(&text).unwrap();
        assert_eq!(f.p.len(), 1);
        assert_eq!(f.p[0].when, When::Lead(180));
    }

    #[test]
    fn names_are_short_and_not_shared() {
        let all = seeded(&[]);
        assert_eq!(unused_name(&all, "  HRRR   radar "), "HRRR radar 2");
        assert_eq!(
            unused_name(&all, &"x".repeat(80)).chars().count(),
            NAME_MOST
        );
        let mut r = vec![3, 1, 2, 4];
        used(&mut r, 2);
        assert_eq!(r, [2, 3, 1, 4]);
        used(&mut r, 9);
        assert_eq!(r, [9, 2, 3, 1]);
    }
}

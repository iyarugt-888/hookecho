//! Saved views: what a saved workspace keeps besides its arrangement, and what is done with the
//! list of them.
//!
//! The additions are one object, `card`, in the workspace's own file entry. An older build keeps
//! it without reading it (`Workspace::extra`), and a workspace without one is a layout like any
//! other. A layout opens on what is happening now. A snapshot also names the scans, runs and
//! times it showed and opens on those.

use crate::case::CaseStroke;
use crate::settings::Bookmark;
use crate::storm_scans::Seed;
use crate::workspace::Workspace;
use serde::{Deserialize, Serialize};

const KEY: &str = "card";
/// The units of a legend that counts what is there.
pub const COUNTS: &str = "number of each";

/// What kind of thing a layer says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    Observed,
    /// Worked out from observations by this app or its source.
    Derived,
    Forecast,
    /// A model's own picture of a past hour.
    Analysis,
    Official,
}

impl Sort {
    pub fn words(self) -> &'static str {
        match self {
            Self::Observed => "OBSERVED",
            Self::Derived => "COMPUTED FROM OBSERVATIONS",
            Self::Forecast => "MODEL FORECAST",
            Self::Analysis => "MODEL ANALYSIS",
            Self::Official => "OFFICIAL",
        }
    }
}

/// One colour of a legend and what it stands for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub rgb: [u8; 3],
    pub says: String,
}

/// One layer on screen, in its source's own terms.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub pane: usize,
    pub what: String,
    /// Where it is from, without saying where on the ground.
    pub source: String,
    /// The radar, which does say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    pub sort: Sort,
    /// The source's own time; `None` when nothing had come.
    pub time: Option<i64>,
    /// The end of it, for something gathered over a while.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
    /// A model's run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<i64>,
    pub units: String,
    /// How it was out of date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legend: Vec<Key>,
}

impl Fact {
    fn same_layer(&self, o: &Fact) -> bool {
        (self.pane, self.sort, &self.what, &self.site) == (o.pane, o.sort, &o.what, &o.site)
    }
}

/// The storm that was picked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StormRef {
    pub site: String,
    pub name: String,
    pub seed: Seed,
}

/// An event saved for offline use, by its id: its scans stay in that library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseRef {
    pub id: String,
    pub name: String,
}

/// The moment a snapshot is of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// The time on the clock, or when it was saved from a live view.
    pub time: i64,
    #[serde(default)]
    pub live: bool,
    /// Each pane's scan.
    #[serde(default)]
    pub scans: Vec<Option<i64>>,
    #[serde(default)]
    pub facts: Vec<Fact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case: Option<CaseRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storm: Option<StormRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<CaseStroke>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bookmarks: Vec<Bookmark>,
    /// Whose map is under it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credits: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    #[serde(default)]
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
    #[serde(flatten, default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Workspace {
    /// `None` for one never given a card, or whose card a newer build wrote in a way this one
    /// cannot read. That one is left as it is.
    pub fn card(&self) -> Option<Card> {
        Card::deserialize(self.extra.get(KEY)?).ok()
    }

    pub fn set_card(&mut self, card: &Card) {
        if let Ok(v) = serde_json::to_value(card) {
            self.extra.insert(KEY.into(), v);
        }
    }

    pub fn id(&self) -> Option<&str> {
        self.extra.get(KEY)?.get("id")?.as_str()
    }

    pub fn is_snapshot(&self) -> bool {
        let snapshot = self.extra.get(KEY).and_then(|c| c.get("snapshot"));
        snapshot.is_some_and(|s| !s.is_null())
    }
}

/// Give every workspace that has none an id. True when any was given.
pub fn name_all(list: &mut [Workspace]) -> bool {
    let mut changed = false;
    let mut had = std::collections::HashSet::new();
    for w in list {
        let fresh = w.id().is_some_and(|id| had.insert(id.to_string()));
        if fresh {
            continue;
        }
        let known = w.card();
        if known.is_none() && w.extra.contains_key(KEY) {
            continue; // a newer build's
        }
        let mut card = known.unwrap_or_default();
        card.id = crate::settings::new_marker_id();
        had.insert(card.id.clone());
        w.set_card(&card);
        changed = true;
    }
    changed
}

pub fn find<'a>(list: &'a [Workspace], id: &str) -> Option<&'a Workspace> {
    list.iter().find(|w| w.id() == Some(id))
}

/// A copy of entry `i` right below it. Its id, and the id it was copied from.
pub fn duplicate(list: &mut Vec<Workspace>, i: usize) -> Option<(String, Option<String>)> {
    let mut copy = list.get(i)?.clone();
    let from = copy.id().map(str::to_string);
    copy.name = free_name(list, &format!("{} copy", copy.name));
    let mut card = copy.card().unwrap_or_default();
    card.id = crate::settings::new_marker_id();
    copy.set_card(&card);
    list.insert(i + 1, copy);
    Some((card.id, from))
}

/// `name`, or it with the first number that makes it the only one.
pub fn free_name(list: &[Workspace], name: &str) -> String {
    let taken = |n: &str| list.iter().any(|w| w.name == n);
    if !taken(name) {
        return name.to_string();
    }
    (2..)
        .map(|k| format!("{name} {k}"))
        .find(|n| !taken(n))
        .unwrap_or_default()
}

/// What became of a layer a snapshot was saved with.
#[derive(Debug, Clone, PartialEq)]
pub enum Back {
    Same,
    /// Shown, but of another time or run.
    Other(Box<Fact>),
    Missing,
}

/// Each layer `saved` had, against what is on screen now.
pub fn compare(saved: &[Fact], now: &[Fact]) -> Vec<Back> {
    saved
        .iter()
        .map(|s| {
            let on = |f: &&Fact| f.same_layer(s) && f.time.is_some();
            match now.iter().find(on) {
                None => Back::Missing,
                Some(f) => {
                    // The same scan is named to the second, sometimes by its first beam. Warnings
                    // are listed as of a moment, and recorded every five minutes.
                    let slack = if s.sort == Sort::Official { 600 } else { 60 };
                    let near = |a: Option<i64>, b: Option<i64>| match (a, b) {
                        (Some(a), Some(b)) => (a - b).abs() <= slack,
                        (a, b) => a == b,
                    };
                    let same = f.run == s.run && near(f.time, s.time);
                    if same && (s.to.is_none() || near(f.to, s.to)) {
                        Back::Same
                    } else {
                        Back::Other(Box::new(f.clone()))
                    }
                }
            }
        })
        .collect()
}

/// The pictures of saved views: a file each beside the settings, or the page's own storage in a
/// browser.
pub mod pictures {
    /// An id this app gave, which is what the files are named by.
    fn safe(id: &str) -> bool {
        id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit())
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod imp {
        fn dir() -> Option<std::path::PathBuf> {
            if cfg!(test) {
                let mine = format!("hookecho-views-{}", std::process::id());
                return Some(std::env::temp_dir().join(mine));
            }
            Some(crate::paths::data_dir()?.join("views"))
        }

        fn path(id: &str) -> Option<std::path::PathBuf> {
            Some(dir()?.join(format!("{id}.jpg")))
        }

        pub fn put(id: &str, jpeg: &[u8]) -> Result<(), String> {
            let path = path(id).ok_or("no folder to keep it in")?;
            let dir = path.parent().ok_or("no folder to keep it in")?;
            std::fs::create_dir_all(dir)
                .and_then(|()| crate::settings::atomic_write(&path, jpeg))
                .map_err(|e| e.to_string())
        }

        pub fn get(id: &str) -> Option<Vec<u8>> {
            std::fs::read(path(id)?).ok()
        }

        pub fn keep_only(ids: &std::collections::HashSet<String>) {
            let Some(files) = dir().and_then(|d| std::fs::read_dir(d).ok()) else {
                return;
            };
            for f in files.flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                let id = name.strip_suffix(".jpg").or(name.strip_suffix(".tmp"));
                if id.is_some_and(|id| super::safe(id) && !ids.contains(id)) {
                    let _ = std::fs::remove_file(f.path());
                }
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    mod imp {
        use base64::engine::{general_purpose::STANDARD, Engine as _};

        const KEY: &str = "hookecho-view-";

        pub fn put(id: &str, jpeg: &[u8]) -> Result<(), String> {
            let store = crate::settings::local_storage().ok_or("this page may not store any")?;
            store
                .set_item(&format!("{KEY}{id}"), &STANDARD.encode(jpeg))
                .map_err(|_| "this browser gives the page no more room".to_string())
        }

        pub fn get(id: &str) -> Option<Vec<u8>> {
            let store = crate::settings::local_storage()?;
            let kept = store.get_item(&format!("{KEY}{id}")).ok()??;
            STANDARD.decode(kept).ok()
        }

        pub fn keep_only(ids: &std::collections::HashSet<String>) {
            let Some(store) = crate::settings::local_storage() else {
                return;
            };
            let keys = (0..store.length().unwrap_or(0)).filter_map(|i| store.key(i).ok()?);
            for key in keys.collect::<Vec<_>>() {
                if key.strip_prefix(KEY).is_some_and(|id| !ids.contains(id)) {
                    let _ = store.remove_item(&key);
                }
            }
        }
    }

    pub fn put(id: &str, jpeg: &[u8]) -> Result<(), String> {
        if !safe(id) {
            return Err("not a saved view".into());
        }
        imp::put(id, jpeg)
    }

    pub fn get(id: &str) -> Option<Vec<u8>> {
        imp::get(id).filter(|_| safe(id))
    }

    /// Let go of the pictures of views that are gone.
    pub fn keep_only(ids: &std::collections::HashSet<String>) {
        imp::keep_only(ids);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn fact(what: &str, sort: Sort, time: i64) -> Fact {
        Fact {
            pane: 0,
            what: what.into(),
            source: "weather radar, 0.5\u{b0} tilt".into(),
            site: Some("KTLX".into()),
            sort,
            time: Some(time),
            to: None,
            run: None,
            units: "dBZ".into(),
            late: None,
            legend: vec![Key {
                rgb: [255, 0, 0],
                says: "50".into(),
            }],
        }
    }

    #[test]
    fn an_old_workspace_becomes_a_layout_and_a_newer_card_is_left_alone() {
        // As saved before any of this.
        let mut old = crate::workspace::starters();
        old.truncate(3);
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("\"card\""));
        let mut list: Vec<Workspace> = serde_json::from_str(&json).unwrap();
        assert!(name_all(&mut list) && !name_all(&mut list), "once");
        assert!(list.iter().all(|w| w.id().is_some() && !w.is_snapshot()));
        // Everything else is what it was.
        let bare = |w: &Workspace| {
            let mut w = w.clone();
            w.extra.remove(KEY);
            w
        };
        assert_eq!(list.iter().map(bare).collect::<Vec<_>>(), old);

        // Written, read by a build that only knows `extra`, written again.
        let mut card = list[0].card().unwrap();
        card.note = "n".into();
        card.snapshot = Some(Snapshot {
            time: 5,
            live: false,
            scans: vec![Some(5)],
            facts: vec![fact("Reflectivity", Sort::Observed, 5)],
            case: None,
            storm: None,
            strokes: Vec::new(),
            bookmarks: Vec::new(),
            credits: Vec::new(),
        });
        list[0].set_card(&card);
        let again: Vec<Workspace> =
            serde_json::from_str(&serde_json::to_string(&list).unwrap()).unwrap();
        assert_eq!(again, list);
        assert_eq!(again[0].card(), Some(card));
        assert!(again[0].is_snapshot());

        // A card this build cannot read stays as written.
        let odd = serde_json::json!({"id": "aabbccdd", "snapshot": {"time": "later"}});
        list[1].extra.insert(KEY.into(), odd.clone());
        list[2].extra.insert(KEY.into(), serde_json::json!(7));
        assert!(!name_all(&mut list));
        assert_eq!(list[1].extra[KEY], odd);
        assert!(list[1].card().is_none() && list[1].is_snapshot());
        assert_eq!(list[2].extra[KEY], 7);
    }

    #[test]
    fn a_copy_is_its_own() {
        let mut list = crate::workspace::starters();
        name_all(&mut list);
        let (new, from) = duplicate(&mut list, 1).unwrap();
        assert_eq!(list[1].id(), from.as_deref());
        assert_eq!(list[2].id(), Some(new.as_str()));
        assert_eq!(list[2].name, format!("{} copy", list[1].name));
        duplicate(&mut list, 1);
        assert_eq!(list[2].name, format!("{} copy 2", list[1].name));
    }

    #[test]
    fn what_did_not_come_back_is_told_apart() {
        let radar = fact("Reflectivity", Sort::Observed, 1000);
        let mut model = fact("Composite reflectivity", Sort::Forecast, 3600);
        model.run = Some(0);
        let saved = [radar.clone(), model.clone()];
        assert_eq!(compare(&saved, &saved), [Back::Same, Back::Same]);
        let mut later = model.clone();
        later.run = Some(21600);
        let now = [radar.clone(), later.clone()];
        assert_eq!(
            compare(&saved, &now),
            [Back::Same, Back::Other(Box::new(later))]
        );
        let mut empty = model.clone();
        empty.time = None;
        assert_eq!(
            compare(&saved, &[radar, empty]),
            [Back::Same, Back::Missing]
        );
    }
}

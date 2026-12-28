//! Archive events kept whole on this device: which scans, warnings and reports a saved case is
//! made of, where their bytes are, and the one file it travels in.
//!
//! A case is a [`SavedCase`] manifest in `cases/<id>.json`. Its [`Item`]s name what they stand
//! for in the archive and the SHA-256 of their bytes, which are in `objects/<sha256>`, written
//! once and never changed. Two cases with a scan in common have it once, and removing one leaves
//! what the other names. Bytes reach `objects` by a rename of a finished file and a manifest names
//! them only after that, so an app killed at any point finds a case that lacks some items and
//! nothing half written.
//!
//! The travelling file is a plain tar: `case.json`, then `data/<name>` for each item, then
//! `map.json` and `tiles/<sha256>` where it has a map. Every name and path in it is worked out
//! again from what the item is, never taken from the file.

use crate::archive_events::Event;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use wxdata::archive_inventory::{self as inventory, StoredVolume};

mod maps;
#[cfg(test)]
pub use maps::TEST_FREE;
pub use maps::{
    any_tile, drawn, free_space, is_area, map_rev, ready, tile, Part, PART_STOP, RESERVE, TILE_MAX,
};

/// The manifest this build writes, and the newest it reads.
pub const VERSION: u32 = 1;
/// The travelling file's extension.
pub const EXTENSION: &str = "hookcase";
const MANIFEST: &str = "case.json";
const MAP: &str = "map.json";
const MAX_MANIFEST: u64 = 8 * 1024 * 1024;
const MAX_ITEMS: usize = 4000;
/// The largest single item. A Level II volume is 5 to 25 MB.
const MAX_ITEM: u64 = 256 * 1024 * 1024;
/// What one answer of warnings or reports comes to, for an estimate.
const FEED_BYTES: u64 = 80_000;
const DAMAGED: &str = "the saved file is damaged";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// One Level II volume: every product and tilt of it.
    Radar,
    /// The warnings in effect at a five-minute mark.
    Warnings,
    /// The six hours of storm reports up to a half-hour mark.
    Reports,
    /// The storm centre's mesoscale discussions out during a half hour.
    Discussions,
    /// From a newer version.
    #[serde(other)]
    Unknown,
}

/// One thing a case keeps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    /// The archive's name for a volume; `warnings-<n>` and `reports-<n>` by their mark.
    pub name: String,
    /// The source's own time for it.
    pub time: DateTime<Utc>,
    /// Where it comes from.
    pub source: String,
    /// Its size; `0` while that is not known.
    pub bytes: u64,
    /// Set once its bytes are here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<DateTime<Utc>>,
    /// The archive answered that it does not have it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub absent: bool,
    /// Why it is not here, when that was tried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A radar whose archive this reads.
fn known(site: &str) -> bool {
    wxdata::sites::is_nexrad(site) && wxdata::sites::site_by_id(site).is_some()
}

fn marks(kind: Kind) -> i64 {
    match kind {
        Kind::Warnings => 300,
        _ => 1800,
    }
}

impl Item {
    fn volume(name: &str, bytes: u64) -> Option<Self> {
        // `KTLX20240507_020304_V06`, with `.gz` in older years. It names a file in the tar too.
        let stem = name.strip_suffix(".gz").unwrap_or(name);
        let safe = name.len() <= 40 && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let time = inventory::volume_time(name).filter(|_| safe)?;
        let site = name.get(..4)?;
        if !known(site) {
            return None;
        }
        Some(Self {
            kind: Kind::Radar,
            source: inventory::volume_url(name)?,
            name: name.into(),
            time,
            bytes,
            sha256: None,
            saved: None,
            absent: false,
            error: None,
        })
    }

    fn feed(kind: Kind, bucket: i64) -> Option<Self> {
        let at = |n: i64| DateTime::from_timestamp(n.checked_mul(marks(kind))?, 0);
        let (word, time, source) = match kind {
            Kind::Warnings => {
                let t = at(bucket)?;
                let url = wxdata::archive_warnings::url(&t.to_rfc3339());
                ("warnings", t, url)
            }
            Kind::Reports => {
                let (from, to) = report_window(bucket);
                ("reports", at(bucket + 1)?, wxdata::lsr::url(&from, &to))
            }
            Kind::Discussions => {
                let t = at(bucket + 1)?;
                // Half an hour more than the live question looks back, for the first of it.
                ("discussions", t, wxdata::archive_mds::url(t, 7))
            }
            _ => return None,
        };
        Some(Self {
            kind,
            name: format!("{word}-{bucket}"),
            time,
            source,
            bytes: 0,
            sha256: None,
            saved: None,
            absent: false,
            error: None,
        })
    }

    /// `other` as this build would have written it, or `None` for what it does not know.
    fn again(other: &Item) -> Option<Self> {
        let mut me = match other.kind {
            Kind::Radar => Self::volume(&other.name, other.bytes)?,
            k => {
                let n = other.name.split_once('-')?.1.parse().ok()?;
                let me = Self::feed(k, n)?;
                (me.name == other.name).then_some(me)?
            }
        };
        let hex = |s: &String| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        me.bytes = other.bytes;
        me.sha256 = other.sha256.clone().filter(hex);
        me.sha256 = me.sha256.map(|s| s.to_ascii_lowercase());
        me.saved = other.saved;
        me.absent = other.absent;
        (me.bytes <= MAX_ITEM).then_some(me)
    }

    pub fn site(&self) -> Option<&str> {
        (self.kind == Kind::Radar).then(|| &self.name[..4])
    }

    fn size(&self) -> u64 {
        if self.bytes == 0 && self.kind != Kind::Radar {
            FEED_BYTES
        } else {
            self.bytes
        }
    }

    /// Whether `bytes` can be this item: all of it, and the kind of thing it is.
    fn check(&self, bytes: &[u8]) -> Result<(), String> {
        if self.kind == Kind::Radar {
            if self.bytes > 0 && bytes.len() as u64 != self.bytes {
                return Err("the download was cut short".into());
            }
            if !(bytes.starts_with(b"AR2V") || bytes.starts_with(&[0x1f, 0x8b])) {
                return Err("the answer was not a radar volume".into());
            }
        } else if !serde_json::from_slice::<serde_json::Value>(bytes)
            .is_ok_and(|v| v.get("features").is_some_and(|f| f.is_array()))
        {
            return Err("the answer was not the list it should be".into());
        }
        Ok(())
    }
}

/// The reports kept for a half-hour mark, as the feed is asked for them.
pub fn report_window(bucket: i64) -> (String, String) {
    let end = DateTime::from_timestamp((bucket + 1).saturating_mul(1800), 0).unwrap_or_default();
    let words = |t: DateTime<Utc>| t.format("%Y-%m-%dT%H:%MZ").to_string();
    (words(end - Duration::hours(6)), words(end))
}

/// What to keep of an event besides its first radar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub partner: bool,
    pub warnings: bool,
    pub reports: bool,
    pub discussions: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedCase {
    pub version: u32,
    pub id: String,
    pub created: DateTime<Utc>,
    pub app_version: String,
    /// The radars, the interval and the view it opens as.
    pub event: Event,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moment: Option<wxdata::level2::Moment>,
    pub items: Vec<Item>,
}

/// How much of a case is here.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tally {
    pub have: usize,
    pub total: usize,
    /// Not in the archive at all.
    pub absent: usize,
    pub failed: usize,
    pub bytes: u64,
    pub all_bytes: u64,
}

impl Tally {
    pub fn whole(&self) -> bool {
        self.have + self.absent == self.total
    }
}

impl SavedCase {
    /// What saving `event` would keep, out of what the archive lists for its radars.
    pub fn plan(
        event: &Event,
        lead: &[StoredVolume],
        partner: &[StoredVolume],
        choice: Choice,
        moment: Option<wxdata::level2::Moment>,
        now: DateTime<Utc>,
    ) -> Self {
        let mut event = event.clone();
        event.offline = None;
        if !choice.partner {
            event.partner = None;
        }
        let reach = event.reach();
        let inside =
            |v: &&StoredVolume, more| v.time >= event.from() - more && v.time <= event.to() + more;
        let first = lead.iter().filter(|v| inside(v, Duration::zero()));
        let second = partner
            .iter()
            .filter(|v| event.partner.is_some() && inside(v, reach));
        let mut items: Vec<Item> = first
            .chain(second)
            .filter_map(|v| Item::volume(&v.name, v.bytes))
            .collect();
        // The marks the scans fall on are the ones a replay asks for.
        for (on, kind) in [
            (choice.warnings, Kind::Warnings),
            (choice.reports, Kind::Reports),
            (choice.discussions, Kind::Discussions),
        ] {
            if on {
                let at = |i: &Item| i.time.timestamp().div_euclid(marks(kind));
                let mut buckets: Vec<i64> = items
                    .iter()
                    .filter(|i| i.kind == Kind::Radar)
                    .map(at)
                    .collect();
                buckets.sort_unstable();
                buckets.dedup();
                items.extend(buckets.into_iter().filter_map(|b| Item::feed(kind, b)));
            }
        }
        items.truncate(MAX_ITEMS);
        let id = hex(&Sha256::digest(format!(
            "{} {:?} {} {} {}",
            event.site,
            event.partner,
            event.from,
            event.to,
            now.timestamp_micros()
        )));
        Self {
            version: VERSION,
            id: id[..16].into(),
            created: now,
            app_version: env!("CARGO_PKG_VERSION").into(),
            event,
            moment,
            items,
        }
    }

    /// A manifest from anywhere, with nothing in it this build did not work out itself. Also how
    /// many items it had to leave out.
    fn read(bytes: &[u8]) -> Result<(Self, usize), String> {
        let v: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|_| "its manifest cannot be read".to_string())?;
        let version = v["version"].as_u64().unwrap_or(0);
        if version > u64::from(VERSION) {
            return Err("it was saved by a newer HookEcho".into());
        }
        let mut c: Self =
            serde_json::from_value(v).map_err(|_| "its manifest cannot be read".to_string())?;
        if c.items.len() > MAX_ITEMS {
            return Err(format!("it lists more than {MAX_ITEMS} files"));
        }
        if c.id.len() != 16 || !c.id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("its manifest cannot be read".into());
        }
        let event = c.event.clone().tidy(Utc::now());
        if !known(&event.site) || !event.partner.as_deref().is_none_or(known) {
            return Err("it is of a radar this build does not know".into());
        }
        c.event = Event {
            offline: None,
            name: event.name.chars().take(60).collect(),
            ..event
        };
        if ![c.event.lon, c.event.lat, c.event.zoom]
            .iter()
            .all(|x| x.is_finite())
            || c.event.lat.abs() > 85.0
        {
            return Err("its manifest cannot be read".into());
        }
        c.event.zoom = c.event.zoom.clamp(1.0, 18.0);
        let n = c.items.len();
        let mut seen = HashSet::new();
        c.items = c
            .items
            .iter()
            .filter_map(Item::again)
            .filter(|i| seen.insert(i.name.clone()))
            .collect();
        let out = n - c.items.len();
        Ok((c, out))
    }

    pub fn tally(&self) -> Tally {
        let mut t = Tally {
            total: self.items.len(),
            ..Tally::default()
        };
        for i in &self.items {
            t.all_bytes += i.size();
            if i.sha256.is_some() {
                t.have += 1;
                t.bytes += i.bytes;
            } else if i.absent {
                t.absent += 1;
            } else if i.error.is_some() {
                t.failed += 1;
            }
        }
        t
    }

    pub fn sites(&self) -> Vec<String> {
        let e = &self.event;
        [Some(e.site.clone()), e.partner.clone()]
            .into_iter()
            .flatten()
            .collect()
    }

    /// The scans of `site` that are here, and how many it is meant to have.
    pub fn scans(&self, site: &str) -> (Vec<StoredVolume>, usize) {
        let mine = self.items.iter().filter(|i| i.site() == Some(site));
        let all = mine.clone().count();
        let here = mine.filter(|i| i.sha256.is_some()).map(|i| StoredVolume {
            name: i.name.clone(),
            time: i.time,
            bytes: i.bytes,
        });
        let mut here: Vec<_> = here.collect();
        here.sort_by_key(|v| v.time);
        (here, all)
    }

    /// Stretches of the interval with no scan of `site` here.
    pub fn gaps(&self, site: &str) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
        inventory::gaps(&self.scans(site).0, self.event.from(), self.event.to())
    }

    /// `"moore-ok-ef5-tornado.hookcase"`.
    pub fn file_name(&self) -> String {
        let words = crate::case::slug(&self.event.name);
        let words = if words.is_empty() { "case" } else { &words };
        format!("{words}.{EXTENSION}")
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Why bytes could not be kept.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    /// The library is as large as it may be.
    Full,
    /// The case was removed meanwhile.
    Gone,
    /// This file is no good; others may be.
    Bad(String),
    /// The disk would not take it.
    Disk(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Full => f.write_str("the space for offline cases is used up"),
            Refused::Gone => f.write_str("the case was removed"),
            Refused::Bad(why) | Refused::Disk(why) => f.write_str(why),
        }
    }
}

fn disk(e: std::io::Error) -> Refused {
    Refused::Disk(format!("this device could not write it: {e}"))
}

/// The cases on this device.
pub struct Library {
    root: PathBuf,
    pub cases: Vec<SavedCase>,
    /// Manifests here that could not be read. Left alone.
    pub unreadable: usize,
    /// The same of maps.
    pub unreadable_maps: usize,
    maps: std::collections::BTreeMap<String, crate::map_pack::MapPack>,
    /// Tiles that came since the pack was last written.
    unsaved: u32,
}

static TMP: AtomicU64 = AtomicU64::new(0);

impl Library {
    /// Open the library at `root`: what is there, minus files that have gone, and without what an
    /// interrupted write left.
    pub fn open(root: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(root.join("cases"));
        let _ = std::fs::create_dir_all(root.join("objects"));
        let mut me = Self {
            root,
            cases: Vec::new(),
            unreadable: 0,
            unreadable_maps: 0,
            maps: Default::default(),
            unsaved: 0,
        };
        let files = |dir: &str| {
            let dir = std::fs::read_dir(me.root.join(dir));
            dir.into_iter().flatten().flatten().collect::<Vec<_>>()
        };
        let mut cases = Vec::new();
        let mut unreadable = 0;
        for f in files("cases") {
            if f.path().extension().is_none_or(|e| e != "json") {
                continue;
            }
            match std::fs::read(f.path())
                .ok()
                .and_then(|b| SavedCase::read(&b).ok())
            {
                Some((c, _)) => cases.push(c),
                None => unreadable += 1,
            }
        }
        cases.sort_by_key(|c| std::cmp::Reverse(c.created));
        let mut sizes: HashMap<String, u64> = HashMap::new();
        let mut old = Vec::new();
        for f in files("objects") {
            let Ok(meta) = f.metadata() else { continue };
            // Another window of the app may be writing: only what is old was abandoned.
            let aged = meta.modified().is_ok_and(|t| {
                let age = t.elapsed().unwrap_or_default();
                age > std::time::Duration::from_secs(24 * 3600)
            });
            let name = f.file_name().to_string_lossy().into_owned();
            if aged {
                old.push(name.clone());
            }
            sizes.insert(name, meta.len());
        }
        me.cases = cases;
        me.unreadable = unreadable;
        me.open_maps(&sizes);
        if unreadable + me.unreadable_maps == 0 {
            me.reclaim(old.into_iter());
        }
        for i in me.cases.iter_mut().flat_map(|c| &mut c.items) {
            let here = |s: &String| sizes.get(s) == Some(&i.bytes);
            if !i.sha256.as_ref().is_none_or(here) {
                i.sha256 = None;
                i.error = Some("the saved file is gone".into());
            }
        }
        me
    }

    pub fn object(&self, sha: &str) -> PathBuf {
        self.root.join("objects").join(sha)
    }

    pub fn case(&self, id: &str) -> Option<&SavedCase> {
        self.cases.iter().find(|c| c.id == id)
    }

    fn case_mut(&mut self, id: &str) -> Result<&mut SavedCase, Refused> {
        self.cases
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or(Refused::Gone)
    }

    fn write(&self, id: &str) -> Result<(), Refused> {
        let c = self.case(id).ok_or(Refused::Gone)?;
        let json = serde_json::to_vec_pretty(c).map_err(|e| Refused::Disk(e.to_string()))?;
        let to = self.root.join("cases").join(format!("{id}.json"));
        crate::settings::atomic_write(&to, &json).map_err(disk)
    }

    /// Bytes on this device, each file once.
    pub fn used(&self) -> u64 {
        self.sum(|_| true)
    }

    fn sum(&self, which: impl Fn(&str) -> bool + Copy) -> u64 {
        let mut seen = HashSet::new();
        let once = self.files(which).filter(|f| seen.insert(f.0));
        once.map(|f| f.1).sum()
    }

    /// What removing `id` gives back.
    pub fn alone(&self, id: &str) -> u64 {
        self.used() - self.sum(|c| c != id)
    }

    /// Add a case with nothing downloaded yet, taking what other cases already have of it.
    pub fn add(&mut self, mut case: SavedCase) -> Result<(), Refused> {
        for i in &mut case.items {
            if let Some(h) = self.held(i.kind, &i.name) {
                (i.sha256, i.bytes, i.saved) = (h.sha256.clone(), h.bytes, h.saved);
            }
        }
        let id = case.id.clone();
        self.cases.retain(|c| c.id != id);
        self.cases.insert(0, case);
        self.write(&id).inspect_err(|_| {
            self.cases.retain(|c| c.id != id);
        })
    }

    fn held(&self, kind: Kind, name: &str) -> Option<&Item> {
        let mut all = self.cases.iter().flat_map(|c| &c.items);
        all.find(|i| i.kind == kind && i.name == name && i.sha256.is_some())
    }

    /// What `case` still needs that no case here has.
    pub fn to_fetch(&self, case: &SavedCase) -> u64 {
        let need = case.items.iter().filter(|i| i.sha256.is_none());
        need.filter(|i| self.held(i.kind, &i.name).is_none())
            .map(Item::size)
            .sum()
    }

    /// What is left to download of `id`, once what other cases have by now is taken.
    pub fn pending(&mut self, id: &str) -> Result<Vec<Item>, Refused> {
        let wants = |i: &Item| i.sha256.is_none() && !i.absent;
        let names: Vec<_> = self
            .case(id)
            .ok_or(Refused::Gone)?
            .items
            .iter()
            .filter(|i| wants(i))
            .map(|i| (i.kind, i.name.clone()))
            .collect();
        for (kind, name) in names {
            if let Some(h) = self.held(kind, &name).cloned() {
                self.set(id, &h.name, |i| {
                    (i.sha256, i.bytes, i.saved, i.error) = (h.sha256, h.bytes, h.saved, None);
                })?;
            }
        }
        for i in &mut self.case_mut(id)?.items {
            i.error = None;
        }
        self.write(id)?;
        let c = self.case(id).ok_or(Refused::Gone)?;
        Ok(c.items.iter().filter(|i| wants(i)).cloned().collect())
    }

    fn set(&mut self, id: &str, name: &str, how: impl FnOnce(&mut Item)) -> Result<(), Refused> {
        let c = self.case_mut(id)?;
        let i = c
            .items
            .iter_mut()
            .find(|i| i.name == name)
            .ok_or(Refused::Gone)?;
        how(i);
        Ok(())
    }

    /// Put a finished file under its own hash, if it is not there already.
    fn place(&self, file: &Finished, cap: u64) -> Result<(), Refused> {
        let to = self.object(&file.sha);
        if !std::fs::metadata(&to).is_ok_and(|m| m.len() == file.bytes) {
            if self.used() + file.bytes > cap {
                return Err(Refused::Full);
            }
            std::fs::rename(&file.path, &to).map_err(disk)?;
        }
        Ok(())
    }

    /// Put a finished file under its own hash and name it in the case.
    fn adopt(&mut self, id: &str, name: &str, file: Finished, cap: u64) -> Result<(), Refused> {
        self.case(id).ok_or(Refused::Gone)?;
        self.place(&file, cap)?;
        let (sha, bytes) = (file.sha.clone(), file.bytes);
        self.set(id, name, |i| {
            (i.sha256, i.bytes, i.error) = (Some(sha), bytes, None);
            i.saved.get_or_insert_with(Utc::now);
        })?;
        self.write(id)
    }

    /// Keep `bytes` as the item `name` of case `id`, unless that takes the library over `cap`.
    pub fn put(&mut self, id: &str, name: &str, bytes: &[u8], cap: u64) -> Result<(), Refused> {
        let c = self.case(id).ok_or(Refused::Gone)?;
        let i = c
            .items
            .iter()
            .find(|i| i.name == name)
            .ok_or(Refused::Gone)?;
        i.check(bytes).map_err(Refused::Bad)?;
        let mut w = Writer::new(&self.root).map_err(disk)?;
        w.write(bytes).map_err(disk)?;
        self.adopt(id, name, w.finish().map_err(disk)?, cap)
    }

    /// Note why an item is not here. `absent`: the archive does not have it.
    pub fn failed(&mut self, id: &str, name: &str, why: &str, absent: bool) {
        let noted = self.set(id, name, |i| {
            i.absent = absent;
            i.error = Some(why.into());
        });
        if noted.is_ok() {
            let _ = self.write(id);
        }
    }

    /// Remove one case. What no other case names goes with it; those files are returned.
    pub fn remove(&mut self, id: &str) -> Result<Vec<PathBuf>, Refused> {
        let gone = self.case(id).ok_or(Refused::Gone)?.clone();
        // The manifest first: a crash after it leaves files to sweep, not a case with holes.
        std::fs::remove_file(self.root.join("cases").join(format!("{id}.json"))).map_err(disk)?;
        self.cases.retain(|c| c.id != id);
        let map = self.maps.remove(id);
        let tiles = map.iter().flat_map(|m| m.pieces()).map(|t| t.sha.clone());
        for ext in ["json", "log"] {
            let _ = std::fs::remove_file(self.root.join("maps").join(format!("{id}.{ext}")));
        }
        let items = gone.items.into_iter().filter_map(|i| i.sha256);
        maps::changed();
        Ok(self.reclaim(items.chain(tiles)))
    }

    /// A file turned out not to be what its hash says: no case has it any more.
    pub fn damaged(&mut self, sha: &str) {
        let _ = std::fs::remove_file(self.object(sha));
        let mut touched = Vec::new();
        for c in &mut self.cases {
            for i in &mut c.items {
                if i.sha256.as_deref() == Some(sha) {
                    i.sha256 = None;
                    i.error = Some(DAMAGED.into());
                    touched.push(c.id.clone());
                }
            }
        }
        touched.dedup();
        for id in touched {
            let _ = self.write(&id);
        }
        self.tile_damaged(sha);
    }
}

/// A file being written beside the objects, hashed as it goes. Dropped unfinished, it is gone.
struct Writer {
    file: std::fs::File,
    out: Finished,
    hash: Sha256,
}

struct Finished {
    path: PathBuf,
    sha: String,
    bytes: u64,
}

impl Drop for Finished {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path); // already moved, once it is kept
    }
}

impl Writer {
    fn new(root: &Path) -> std::io::Result<Self> {
        let n = TMP.fetch_add(1, Ordering::Relaxed);
        let path = root
            .join("objects")
            .join(format!("part-{}-{n}", std::process::id()));
        Ok(Self {
            file: std::fs::File::create(&path)?,
            out: Finished {
                path,
                sha: String::new(),
                bytes: 0,
            },
            hash: Sha256::new(),
        })
    }

    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.file.write_all(bytes)?;
        self.hash.update(bytes);
        self.out.bytes += bytes.len() as u64;
        Ok(())
    }

    fn finish(self) -> std::io::Result<Finished> {
        self.file.sync_all()?;
        Ok(self.close())
    }

    fn close(self) -> Finished {
        let mut out = self.out;
        out.sha = hex(&self.hash.finalize());
        out
    }
}

static LIBRARY: Mutex<Option<Library>> = Mutex::new(None);

/// Where the library is. A test has none until it says so.
fn root() -> Option<PathBuf> {
    #[cfg(test)]
    return TEST_ROOT.lock().unwrap_or_else(|e| e.into_inner()).clone();
    #[cfg(not(test))]
    crate::paths::offline_dir()
}

#[cfg(test)]
static TEST_ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Use the library of this device, opening it the first time. `None` where there is no disk.
pub fn with<R>(f: impl FnOnce(&mut Library) -> R) -> Option<R> {
    let mut l = LIBRARY.lock().unwrap_or_else(|e| e.into_inner());
    if l.is_none() {
        *l = Some(Library::open(root()?));
    }
    l.as_mut().map(f)
}

/// Read the library at `root` from the disk again, as starting the app does.
#[cfg(test)]
pub fn reopen(root: &Path) {
    *TEST_ROOT.lock().unwrap_or_else(|e| e.into_inner()) = Some(root.into());
    *LIBRARY.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The saved answer of a warnings or reports feed for `bucket`, if any case here has it.
pub fn feed(kind: Kind, bucket: i64) -> Option<String> {
    let name = Item::feed(kind, bucket)?.name;
    let (sha, path) = with(|l| {
        let sha = l.held(kind, &name)?.sha256.clone()?;
        Some((sha.clone(), l.object(&sha)))
    })??;
    let bytes = read_checked(&path, &sha).ok()?;
    String::from_utf8(bytes).ok()
}

/// Read one saved file whole, and only if it still is what it was. One that is not is taken out
/// of its cases, which then offer to download it again.
pub fn read_checked(path: &Path, sha: &str) -> anyhow::Result<Vec<u8>> {
    let bytes = std::fs::read(path).map_err(|_| anyhow::anyhow!("the saved file is gone"))?;
    if hex(&Sha256::digest(&bytes)) != sha {
        with(|l| l.damaged(sha));
        anyhow::bail!("{DAMAGED}");
    }
    Ok(bytes)
}

/// How far a long job is, and the way to call it off.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub stop: AtomicBool,
}

impl Progress {
    fn on(&self, n: usize) -> Result<(), String> {
        self.done.fetch_add(n as u64, Ordering::Relaxed);
        if self.stop.load(Ordering::Relaxed) {
            return Err("called off".into());
        }
        Ok(())
    }
}

/// Read every file of `id` and take out the damaged ones. How many there were.
pub fn verify(id: &str, p: &Progress) -> Result<usize, String> {
    let files = with(|l| {
        l.case(id).map(|_| ()).or(l.map(id).map(|_| ()))?;
        let files: HashSet<&str> = l.files(|c| c == id).map(|f| f.0).collect();
        Some(
            files
                .into_iter()
                .map(|s| (l.object(s), s.to_string()))
                .collect::<Vec<_>>(),
        )
    });
    let files = files.flatten().ok_or("the case was removed")?;
    p.total.store(files.len() as u64, Ordering::Relaxed);
    let mut bad = 0;
    for (path, sha) in files {
        p.on(1)?;
        if read_checked(&path, &sha).is_err() {
            with(|l| l.damaged(&sha));
            bad += 1;
        }
    }
    Ok(bad)
}

// ---- The travelling file ----

fn tar_header(name: &str, size: u64) -> [u8; 512] {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name.as_bytes());
    h[100..108].copy_from_slice(b"0000644\0");
    h[108..116].copy_from_slice(b"0000000\0");
    h[116..124].copy_from_slice(b"0000000\0");
    h[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
    h[136..148].copy_from_slice(b"00000000000\0");
    h[148..156].copy_from_slice(b"        ");
    h[156] = b'0';
    h[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    h
}

fn padding(size: u64) -> usize {
    ((512 - size % 512) % 512) as usize
}

/// Write case `id` to `to`: the manifest and every file that is here, each checked on the way,
/// and its map if `map` says so. Nothing is left at `to` unless all of it was written.
pub fn export(id: &str, to: &Path, map: bool, p: &Progress) -> Result<u64, String> {
    let (mut case, root, mut pack) = with(|l| {
        let c = l.case(id).cloned()?;
        Some((c, l.root.clone(), l.map(id).filter(|_| map).cloned()))
    })
    .flatten()
    .ok_or("the case was removed")?;
    // The view a case opens on is part of it, to about a kilometre. Nothing else of the user's is.
    for x in [&mut case.event.lon, &mut case.event.lat] {
        *x = (*x * 100.0).round() / 100.0;
    }
    for i in &mut case.items {
        i.error = None;
    }
    let json = serde_json::to_vec_pretty(&case).map_err(|e| e.to_string())?;
    let map_bytes = pack.as_ref().map_or(0, |m| m.bytes());
    p.total
        .store(case.tally().bytes + map_bytes, Ordering::Relaxed);
    let part = to.with_extension("part");
    let mut write = || -> Result<u64, String> {
        let io = |e: std::io::Error| format!("this device could not write it: {e}");
        let mut out = std::io::BufWriter::new(std::fs::File::create(&part).map_err(io)?);
        let mut size = 1024u64;
        let mut one = |name: &str, bytes: &[u8]| -> std::io::Result<()> {
            let n = bytes.len() as u64;
            out.write_all(&tar_header(name, n))?;
            out.write_all(bytes)?;
            out.write_all(&[0; 512][..padding(n)])?;
            size += 512 + n + padding(n) as u64;
            Ok(())
        };
        one(MANIFEST, &json).map_err(io)?;
        for i in &case.items {
            let Some(sha) = &i.sha256 else { continue };
            let path = root.join("objects").join(sha);
            let bytes = read_checked(&path, sha)
                .map_err(|_| format!("{} is damaged. Download it again, then export.", i.name))?;
            one(&format!("data/{}", i.name), &bytes).map_err(io)?;
            p.on(bytes.len())?;
        }
        if let Some(m) = &mut pack {
            m.error = None;
            one(MAP, &serde_json::to_vec(m).map_err(|e| e.to_string())?).map_err(io)?;
            let mut seen = HashSet::new();
            for t in m.tiles.values().filter(|t| seen.insert(&t.sha)) {
                let path = root.join("objects").join(&t.sha);
                let bytes = read_checked(&path, &t.sha).map_err(|_| {
                    "a piece of the map is damaged. Download it again, then export.".to_string()
                })?;
                one(&format!("tiles/{}", t.sha), &bytes).map_err(io)?;
                p.on(bytes.len())?;
            }
        }
        out.write_all(&[0; 1024]).map_err(io)?;
        let f = out.into_inner().map_err(|e| e.to_string())?;
        f.sync_all().map_err(io)?;
        std::fs::rename(&part, to).map_err(io)?;
        Ok(size)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

/// What came of an import.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Imported {
    pub id: String,
    pub name: String,
    pub added: usize,
    /// Files that were not what the manifest says. Not kept.
    pub damaged: usize,
    /// Files and items this build has no use for.
    pub ignored: usize,
    /// Still to download.
    pub missing: usize,
    /// It brought a map.
    pub map: bool,
    /// Pieces of its map still to download.
    pub map_missing: usize,
}

impl Imported {
    pub fn words(&self) -> String {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let mut out = format!(
            "Added \u{201c}{}\u{201d}: {} file{}",
            self.name,
            self.added,
            s(self.added)
        );
        if self.map {
            out += match self.map_missing {
                0 => " and its map",
                _ => " and part of its map",
            };
        }
        if self.damaged > 0 {
            out += &format!(", {} damaged and left out", self.damaged);
        }
        if self.missing > 0 {
            out += &format!(", {} still to download", self.missing);
        }
        if self.ignored > 0 {
            out += &format!(", {} not recognised", self.ignored);
        }
        out
    }
}

/// Whether a file starts as a travelling case does: a tar whose first member is the manifest.
pub fn is_package(head: &[u8]) -> bool {
    wxdata::tar::is_tar(head) && head.starts_with(b"case.json\0")
}

/// Fill `buf`, or say how much there was.
fn fill(from: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match from.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

/// The next member's path and size, `None` at the end. An unreadable header is the end too: what
/// came before it still counts.
fn member(from: &mut impl Read) -> Option<(String, u64, bool)> {
    let mut h = [0u8; 512];
    if fill(from, &mut h).ok()? < 512 || h.iter().all(|&b| b == 0) {
        return None;
    }
    let octal = |b: &[u8]| {
        let s = std::str::from_utf8(b).ok()?;
        u64::from_str_radix(s.trim_matches(['\0', ' ']), 8).ok()
    };
    let sum: u64 = h
        .iter()
        .enumerate()
        .map(|(i, &b)| u64::from(if (148..156).contains(&i) { b' ' } else { b }))
        .sum();
    if octal(&h[148..156])? != sum {
        return None;
    }
    let text = |b: &[u8]| {
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).into_owned()
    };
    let (dir, name) = (text(&h[345..500]), text(&h[..100]));
    let name = if dir.is_empty() {
        name
    } else {
        format!("{dir}/{name}")
    };
    let name = name.strip_prefix("./").unwrap_or(&name).to_string();
    Some((name, octal(&h[124..136])?, matches!(h[156], b'0' | 0)))
}

/// Bring in the travelling file at `path`. Each file in it is kept only if it is one its manifest
/// names, at the size and hash given there; where it goes on this device is never up to it.
pub fn import(path: &Path, cap: u64, p: &Progress) -> Result<Imported, String> {
    let io = |e: std::io::Error| format!("it could not be read: {e}");
    let file = std::fs::File::open(path).map_err(io)?;
    let whole = file.metadata().map_err(io)?.len();
    p.total.store(whole, Ordering::Relaxed);
    let mut from = std::io::BufReader::new(file);
    let not = || "it is not a HookEcho offline case".to_string();
    let (name, size, _) = member(&mut from).ok_or_else(not)?;
    if name != MANIFEST || size > MAX_MANIFEST {
        return Err(not());
    }
    let mut json = vec![0; size as usize];
    if fill(&mut from, &mut json).map_err(io)? < json.len() {
        return Err("it is cut short".into());
    }
    let _ = fill(&mut from, &mut [0; 512][..padding(size)]);
    p.on(json.len())?;
    let (mut case, ignored) = SavedCase::read(&json)?;
    let mut out = Imported {
        id: case.id.clone(),
        name: case.event.name.clone(),
        ignored,
        ..Imported::default()
    };
    // What the file says it has, until each has come and been checked.
    let mut promised: HashMap<String, (String, u64)> = HashMap::new();
    for i in &mut case.items {
        if let Some(sha) = i.sha256.take() {
            promised.insert(format!("data/{}", i.name), (sha, i.bytes));
        }
    }
    let id = case.id.clone();
    let none = || "this device has nowhere to keep it".to_string();
    let (root, new) = with(|l| {
        let new = l.case(&id).is_none();
        let need = l.to_fetch(&case);
        if new && l.used() + need > cap {
            return Err(format!(
                "it needs {} and that is more than the space left for offline cases",
                crate::storage::human(need)
            ));
        }
        if new {
            l.add(case).map_err(|e| e.to_string())?;
        }
        Ok((l.root.clone(), new))
    })
    .ok_or_else(none)??;
    let mut buf = vec![0u8; 256 * 1024];
    // Which places of the map each promised tile is for.
    let mut tiles: HashMap<String, Vec<crate::render::TileId>> = HashMap::new();
    let mut room = true;
    let read = (|| -> Result<(), String> {
        while let Some((name, size, plain)) = member(&mut from) {
            p.on(512)?;
            if name == MAP && plain && size <= MAX_MANIFEST {
                let mut json = vec![0; size as usize];
                if fill(&mut from, &mut json).map_err(io)? < json.len() {
                    return Ok(());
                }
                let _ = fill(&mut from, &mut [0; 512][..padding(size)]);
                p.on(json.len())?;
                let Some(m) = crate::map_pack::MapPack::read(&json) else {
                    out.ignored += 1;
                    continue;
                };
                with(|l| l.import_map(&id, &m))
                    .ok_or_else(none)?
                    .map_err(|e| e.to_string())?;
                out.map = true;
                for (at, t) in m.tiles {
                    promised.insert(format!("tiles/{}", t.sha), (t.sha.clone(), t.bytes));
                    tiles.entry(t.sha).or_default().push(at);
                }
                continue;
            }
            let want = promised.remove(&name).filter(|_| plain);
            let wrong_size = want.as_ref().is_some_and(|w| w.1 != size);
            let mut w = match &want {
                Some(_) if !wrong_size => Some(Writer::new(&root).map_err(io)?),
                _ => None,
            };
            let mut left = size;
            while left > 0 {
                let n = left.min(buf.len() as u64) as usize;
                let got = fill(&mut from, &mut buf[..n]).map_err(io)?;
                if let Some(w) = &mut w {
                    w.write(&buf[..got]).map_err(|e| disk(e).to_string())?;
                }
                p.on(got)?;
                if got < n {
                    return Ok(()); // cut short: this one never came
                }
                left -= n as u64;
            }
            let _ = fill(&mut from, &mut [0; 512][..padding(size)]);
            let Some((sha, _)) = want else {
                out.ignored += 1;
                continue;
            };
            if let Some(sha) = name.strip_prefix("tiles/") {
                let places = tiles.remove(sha).unwrap_or_default();
                match w.map(Writer::close).filter(|d| d.sha == sha) {
                    Some(_) if !room => {}
                    Some(d) => match with(|l| l.adopt_tile(&id, Part::Map, &places, d, cap)) {
                        Some(Ok(())) => {}
                        // The scans matter more than the map: they stay without it.
                        Some(Err(Refused::Full)) => room = false,
                        Some(Err(e)) => return Err(e.to_string()),
                        None => return Err(none()),
                    },
                    None => out.damaged += 1,
                }
                continue;
            }
            let name = &name["data/".len()..];
            let done = w.map(Writer::finish).transpose().map_err(io)?;
            match done.filter(|d| d.sha == sha) {
                Some(d) => {
                    let kept = with(|l| l.adopt(&id, name, d, cap)).ok_or_else(none)?;
                    kept.map_err(|e| e.to_string())?;
                    out.added += 1;
                }
                None => {
                    out.damaged += 1;
                    with(|l| {
                        let here = l.case(&id).is_some_and(|c| {
                            let mine = |i: &Item| i.name == name && i.sha256.is_some();
                            c.items.iter().any(mine)
                        });
                        if !here {
                            l.failed(&id, name, "it was damaged in the imported file", false);
                        }
                    });
                }
            }
        }
        Ok(())
    })();
    if out.map {
        let why = (!room).then(|| Refused::Full.to_string());
        with(|l| l.map_stopped(&id, why));
    }
    if let Err(why) = read {
        // Called off, or no room: a case that was here before keeps what it gained.
        if new {
            with(|l| l.remove(&id));
        }
        return Err(why);
    }
    let left = with(|l| l.case(&id).map(SavedCase::tally)).flatten();
    out.missing = left.map_or(0, |t| t.total - t.have - t.absent);
    let map = with(|l| l.map(&id).map(|m| m.missing().len())).flatten();
    out.map_missing = map.filter(|_| out.map).unwrap_or(0);
    Ok(out)
}

#[cfg(test)]
#[path = "offline_case_tests.rs"]
mod tests;

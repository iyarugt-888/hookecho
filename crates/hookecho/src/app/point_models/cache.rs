//! What has been read at points already: one value for each point, model, run, product and lead.
//! A run's values do not change, so a longer look at the same run, a reopened page or a phone
//! without a signal starts from what is here. The runs held of one place are also its history: how
//! the forecast changed (`history`). A place among the user's own keeps its runs longer, and is the
//! last to give way.
use super::{PointModel, Product, Quick, Resolved, Series};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Values kept, over all points: about eighty comparisons of four models for a day.
const MAX_VALUES: usize = 8000;
/// Runs kept of one model's product at one place.
const MAX_RUNS: usize = 16;
/// Runs older than this say nothing about the weather ahead.
pub(super) const MAX_AGE_H: i64 = 72;
/// At a place the user saved, how the forecast went is still worth reading.
pub(super) const SAVED_AGE_H: i64 = 240;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct SetKey {
    pub cell: (i32, i32),
    pub model: PointModel,
    pub product: Product,
    pub run: DateTime<Utc>,
    /// The nearest grid point's own values, rather than those a whole field was drawn to.
    pub small: bool,
}

/// One run's values at a point.
#[derive(Debug, Clone)]
pub(super) struct Set {
    /// How the run's files name the product; `None` for a model without an inventory.
    pub resolved: Option<Resolved>,
    /// When the run was last seen to be the newest, and its values read.
    pub read: DateTime<Utc>,
    /// It was found as the newest run, not asked for by its hour.
    pub newest: bool,
    /// By lead; `None` where the run has no value (a gap).
    pub leads: BTreeMap<u16, Option<f32>>,
    used: u64,
}

#[derive(Default)]
pub(super) struct Cache {
    sets: HashMap<SetKey, Set>,
    clock: u64,
    /// The user's own places.
    saved: HashSet<(i32, i32)>,
    /// Something is not on disk yet.
    pub dirty: bool,
}

impl Cache {
    /// The run was found, at `now`.
    pub fn seen(&mut self, key: SetKey, resolved: Option<Resolved>, now: DateTime<Utc>) {
        self.keep(key, resolved, now, true);
    }

    /// An older run, asked for by its hour at `now`.
    pub fn seen_older(&mut self, key: SetKey, names: Option<Resolved>, now: DateTime<Utc>) {
        let held = || self.sets.get(&key).and_then(|s| s.resolved.clone());
        let names = names.or_else(held);
        let newest = self.sets.get(&key).is_some_and(|s| s.newest);
        self.keep(key, names, now, newest);
    }

    fn keep(&mut self, key: SetKey, names: Option<Resolved>, now: DateTime<Utc>, newest: bool) {
        self.clock += 1;
        let used = self.clock;
        let line = (key.cell, key.model, key.product.clone(), key.small);
        let set = self.sets.entry(key).or_insert_with(|| Set {
            resolved: None,
            read: now,
            newest,
            leads: BTreeMap::new(),
            used,
        });
        (set.resolved, set.read, set.used, set.newest) = (names, now, used, newest);
        let saved = &self.saved;
        self.sets.retain(|k, _| {
            let hours = if saved.contains(&k.cell) {
                SAVED_AGE_H
            } else {
                MAX_AGE_H
            };
            now - k.run < chrono::Duration::hours(hours)
        });
        let mut runs: Vec<_> = self
            .sets
            .keys()
            .filter(|k| (k.cell, k.model, k.product.clone(), k.small) == line)
            .map(|k| k.run)
            .collect();
        if runs.len() > MAX_RUNS {
            runs.sort();
            let oldest = runs[0];
            self.sets.retain(|k, _| {
                k.run != oldest || (k.cell, k.model, k.product.clone(), k.small) != line
            });
        }
        self.dirty = true;
    }

    /// Which places are the user's own.
    pub fn set_saved(&mut self, cells: impl Iterator<Item = (i32, i32)>) {
        self.saved = cells.collect();
    }

    pub fn is_saved(&self, cell: (i32, i32)) -> bool {
        self.saved.contains(&cell)
    }

    /// How many runs are held at a place.
    pub fn held(&self, cell: (i32, i32)) -> usize {
        self.sets.keys().filter(|k| k.cell == cell).count()
    }

    /// Forget a place.
    pub fn remove(&mut self, cell: (i32, i32)) {
        self.sets.retain(|k, _| k.cell != cell);
        self.dirty = true;
    }

    /// A run's values by valid time, within a time.
    pub fn series(&self, key: &SetKey, from: DateTime<Utc>, to: DateTime<Utc>) -> Series {
        let set = self.get(key);
        set.into_iter()
            .flat_map(|s| &s.leads)
            .map(|(lead, v)| (key.run + chrono::Duration::hours(i64::from(*lead)), *v))
            .filter(|(t, _)| (from..=to).contains(t))
            .collect()
    }

    pub fn put(&mut self, key: &SetKey, lead: u16, value: Option<f32>) {
        if let Some(set) = self.sets.get_mut(key) {
            set.leads.insert(lead, value);
            self.dirty = true;
        }
        self.trim(MAX_VALUES);
    }

    fn trim(&mut self, max: usize) {
        while self.values() > max && self.sets.len() > 1 {
            let saved = &self.saved;
            let oldest = self
                .sets
                .iter()
                .min_by_key(|(k, s)| (saved.contains(&k.cell), s.used));
            let Some(key) = oldest.map(|(k, _)| k.clone()) else {
                return;
            };
            self.sets.remove(&key);
        }
    }

    pub fn values(&self) -> usize {
        self.sets.values().map(|s| s.leads.len()).sum()
    }

    pub fn get(&self, key: &SetKey) -> Option<&Set> {
        self.sets.get(key)
    }

    /// Every run held for a model at a point, newest first.
    pub fn runs(
        &self,
        cell: (i32, i32),
        model: PointModel,
        product: &Product,
        small: bool,
    ) -> Vec<(DateTime<Utc>, &Set)> {
        let mut runs: Vec<_> = self
            .sets
            .iter()
            .filter(|(k, _)| {
                k.cell == cell && k.model == model && k.product == *product && k.small == small
            })
            .map(|(k, s)| (k.run, s))
            .collect();
        runs.sort_by_key(|(run, _)| std::cmp::Reverse(*run));
        runs
    }

    /// Ask again for what `run` did not have.
    pub fn forget_gaps(&mut self, key: &SetKey) {
        if let Some(set) = self.sets.get_mut(key) {
            set.leads.retain(|_, v| v.is_some());
        }
    }

    /// The common products as text; a field picked from an inventory is kept for the session only.
    pub fn to_json(&self) -> String {
        let mut sets: Vec<_> = self
            .sets
            .iter()
            .filter_map(|(k, s)| {
                let Product::Quick(q) = k.product else {
                    return None;
                };
                (!s.leads.is_empty()).then(|| Stored {
                    cell: k.cell,
                    model: k.model.id().into(),
                    product: q.slug().into(),
                    run: k.run,
                    read: s.read,
                    names: s
                        .resolved
                        .as_ref()
                        .map(|r| (r.var.clone(), r.level.clone())),
                    used: s.used,
                    small: k.small,
                    newest: s.newest,
                    leads: s.leads.iter().map(|(l, v)| (*l, *v)).collect(),
                })
            })
            .collect();
        sets.sort_by_key(|s| s.used);
        serde_json::to_string(&sets).unwrap_or_default()
    }

    /// What `to_json` wrote. Anything unreadable is left out.
    pub fn from_json(text: &str, now: DateTime<Utc>) -> Self {
        let mut cache = Cache::default();
        let sets: Vec<serde_json::Value> = serde_json::from_str(text).unwrap_or_default();
        for s in sets {
            let Ok(s) = serde_json::from_value::<Stored>(s) else {
                continue;
            };
            let quick = Quick::ALL.into_iter().find(|q| q.slug() == s.product);
            let (Some(model), Some(q)) = (PointModel::from_id(&s.model), quick) else {
                continue;
            };
            // A read stamped later than now has a clock that was wrong: its age cannot be told.
            if now - s.run >= chrono::Duration::hours(SAVED_AGE_H) || s.read > now {
                continue;
            }
            let spec = q.spec();
            cache.clock += 1;
            cache.sets.insert(
                SetKey {
                    cell: s.cell,
                    model,
                    product: Product::Quick(q),
                    run: s.run,
                    small: s.small,
                },
                Set {
                    resolved: s.names.map(|(var, level)| Resolved {
                        var,
                        level,
                        kind: spec.kind,
                        vector: spec.vector,
                    }),
                    read: s.read,
                    newest: s.newest,
                    leads: s
                        .leads
                        .into_iter()
                        .filter(|(_, v)| v.is_none_or(f32::is_finite))
                        .collect(),
                    used: cache.clock,
                },
            );
        }
        cache.trim(MAX_VALUES);
        cache
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub fn load() -> Self {
        #[cfg(not(test))]
        if let Some(text) = file()
            .into_iter()
            // Where it was while it was only a cache.
            .chain(crate::paths::cache_dir().map(|d| d.join("point_models.json")))
            .find_map(|p| std::fs::read_to_string(p).ok())
        {
            return Self::from_json(&text, Utc::now());
        }
        Self::default()
    }

    #[cfg(all(target_arch = "wasm32", not(test)))]
    pub fn load() -> Self {
        crate::settings::local_storage()
            .and_then(|s| s.get_item(WEB_KEY).ok().flatten())
            .map_or_else(Self::default, |text| Self::from_json(&text, Utc::now()))
    }

    /// Write what is new, whole or not at all.
    pub fn save(&mut self) {
        if std::mem::take(&mut self.dirty) {
            self.write();
        }
    }

    fn write(&self) {
        #[cfg(not(any(target_arch = "wasm32", test)))]
        if let Some(path) = file() {
            let tmp = path.with_extension("json.tmp");
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| std::fs::write(&tmp, self.to_json()))
                .and_then(|_| std::fs::rename(&tmp, &path));
            if let Err(e) = written {
                log::warn!("could not keep the model comparison: {e}");
            }
        }
        #[cfg(all(target_arch = "wasm32", not(test)))]
        if let Some(store) = crate::settings::local_storage() {
            if let Err(e) = store.set_item(WEB_KEY, &self.to_json()) {
                log::warn!("could not keep the model comparison: {e:?}");
            }
        }
    }
}

#[cfg(all(target_arch = "wasm32", not(test)))]
const WEB_KEY: &str = "hookecho.point_models";

#[cfg(not(any(target_arch = "wasm32", test)))]
fn file() -> Option<std::path::PathBuf> {
    crate::paths::data_dir().map(|d| d.join("point_models.json"))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Stored {
    cell: (i32, i32),
    model: String,
    product: String,
    run: DateTime<Utc>,
    read: DateTime<Utc>,
    names: Option<(String, String)>,
    used: u64,
    leads: Vec<(u16, Option<f32>)>,
    #[serde(default)]
    small: bool,
    #[serde(default = "yes")]
    newest: bool,
}

fn yes() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(h: i64, x: i32) -> SetKey {
        SetKey {
            cell: (x, 0),
            model: super::super::ALL[0],
            product: Product::default(),
            run: DateTime::from_timestamp(1_791_763_200 + h * 3600, 0).unwrap(),
            small: false,
        }
    }

    #[test]
    fn values_come_back_from_disk_with_their_age_and_gaps() {
        let k = key(0, 1);
        let read = k.run + chrono::Duration::hours(2);
        let mut c = Cache::default();
        c.seen(k.clone(), None, read);
        c.put(&k, 3, Some(21.5));
        c.put(&k, 4, None);
        let text = c.to_json();
        let later = read + chrono::Duration::hours(5);
        let back = Cache::from_json(&text, later);
        let set = back.get(&k).unwrap();
        assert_eq!(set.read, read);
        assert_eq!(set.leads, BTreeMap::from([(3, Some(21.5)), (4, None)]));
        // Too old, from the future, or damaged: left out, without losing the rest.
        assert_eq!(
            Cache::from_json(&text, read + chrono::Duration::hours(250)).values(),
            0
        );
        assert_eq!(
            Cache::from_json(&text, read - chrono::Duration::hours(1)).values(),
            0
        );
        let mixed = text.replacen('[', "[{\"cell\":5},", 1);
        assert_eq!(Cache::from_json(&mixed, later).values(), 2);
        assert_eq!(Cache::from_json("{", later).values(), 0);
    }

    #[test]
    fn the_least_recently_used_run_goes_first() {
        let mut c = Cache::default();
        for x in 0..5 {
            c.seen(key(0, x), None, key(0, x).run);
            for lead in 0..10 {
                c.put(&key(0, x), lead, Some(1.0));
            }
        }
        c.seen(key(0, 0), None, key(0, 0).run);
        c.trim(25);
        assert_eq!(c.values(), 20);
        assert!(c.get(&key(0, 0)).is_some() && c.get(&key(0, 1)).is_none());
    }

    /// The user's own places keep their runs past the others, and give way last; both have an end.
    #[test]
    fn a_saved_place_keeps_its_history_and_can_be_forgotten() {
        let mut c = Cache::default();
        c.set_saved([(1, 0)].into_iter());
        for x in [1, 2] {
            c.seen(key(0, x), None, key(0, x).run);
            c.put(&key(0, x), 6, Some(1.0));
        }
        c.seen(key(100, 2), None, key(100, 2).run);
        assert!(c.get(&key(0, 1)).is_some() && c.get(&key(0, 2)).is_none());
        c.put(&key(100, 2), 6, Some(1.0));
        c.trim(1);
        assert!(c.get(&key(0, 1)).is_some() && c.get(&key(100, 2)).is_none());
        for h in 1..30 {
            c.seen(key(h, 1), None, key(h, 1).run);
        }
        assert_eq!(c.held((1, 0)), MAX_RUNS);
        assert!(c.get(&key(29, 1)).is_some());
        // An older run read by its hour is not taken for the newest.
        c.seen_older(key(12, 3), None, key(30, 1).run);
        assert!(!c.get(&key(12, 3)).unwrap().newest);
        c.remove((1, 0));
        assert_eq!(c.held((1, 0)), 0);
    }

    /// Values of a whole field and of its nearest point are never one line.
    #[test]
    fn small_and_whole_values_are_kept_apart() {
        let (whole, small) = (
            key(0, 1),
            SetKey {
                small: true,
                ..key(0, 1)
            },
        );
        let mut c = Cache::default();
        c.seen(whole.clone(), None, whole.run);
        c.put(&whole, 3, Some(1.0));
        c.seen(small.clone(), None, whole.run);
        c.put(&small, 3, Some(2.0));
        let back = Cache::from_json(&c.to_json(), whole.run);
        assert_eq!(back.get(&small).unwrap().leads[&3], Some(2.0));
        assert_eq!(back.get(&whole).unwrap().leads[&3], Some(1.0));
        assert_eq!(
            back.runs((1, 0), whole.model, &whole.product, true).len(),
            1
        );
    }
}

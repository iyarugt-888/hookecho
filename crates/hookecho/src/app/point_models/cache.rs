//! What has been read at points already: one value for each point, model, run, product and lead.
//! A run's values do not change, so a longer look at the same run, a reopened page or a phone
//! without a signal starts from what is here.
use super::{PointModel, Product, Quick, Resolved};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap};

/// Values kept, over all points: about forty comparisons of four models for a day.
const MAX_VALUES: usize = 4000;
/// Runs older than this say nothing about the weather ahead.
const MAX_AGE_H: i64 = 72;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct SetKey {
    pub cell: (i32, i32),
    pub model: PointModel,
    pub product: Product,
    pub run: DateTime<Utc>,
}

/// One run's values at a point.
#[derive(Debug, Clone)]
pub(super) struct Set {
    /// How the run's files name the product; `None` for a model without an inventory.
    pub resolved: Option<Resolved>,
    /// When the run was last seen to be the newest, and its values read.
    pub read: DateTime<Utc>,
    /// By lead; `None` where the run has no value (a gap).
    pub leads: BTreeMap<u16, Option<f32>>,
    used: u64,
}

#[derive(Default)]
pub(super) struct Cache {
    sets: HashMap<SetKey, Set>,
    clock: u64,
    /// Something is not on disk yet.
    pub dirty: bool,
}

impl Cache {
    /// The run was found, at `now`.
    pub fn seen(&mut self, key: SetKey, resolved: Option<Resolved>, now: DateTime<Utc>) {
        self.clock += 1;
        let used = self.clock;
        let set = self.sets.entry(key).or_insert_with(|| Set {
            resolved: None,
            read: now,
            leads: BTreeMap::new(),
            used,
        });
        (set.resolved, set.read, set.used) = (resolved, now, used);
        self.sets
            .retain(|k, _| now - k.run < chrono::Duration::hours(MAX_AGE_H));
        self.dirty = true;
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
            let oldest = self.sets.iter().min_by_key(|(_, s)| s.used);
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
    ) -> Vec<(DateTime<Utc>, &Set)> {
        let mut runs: Vec<_> = self
            .sets
            .iter()
            .filter(|(k, _)| k.cell == cell && k.model == model && k.product == *product)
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
            if now - s.run >= chrono::Duration::hours(MAX_AGE_H) || s.read > now {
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
                },
                Set {
                    resolved: s.names.map(|(var, level)| Resolved {
                        var,
                        level,
                        kind: spec.kind,
                        vector: spec.vector,
                    }),
                    read: s.read,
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
        if let Some(text) = file().and_then(|p| std::fs::read_to_string(p).ok()) {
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
    crate::paths::cache_dir().map(|d| d.join("point_models.json"))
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
            Cache::from_json(&text, read + chrono::Duration::hours(80)).values(),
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
}

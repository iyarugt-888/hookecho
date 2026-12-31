//! The Tornado ID log: every fused Tornado ID verdict the map has made, kept across sessions, so
//! what was seen can be looked back on: when, where, on which radar, how strong, and which of
//! them were one tornado.
//!
//! A volume's verdicts are logged once they are its own fused ones (not a stand-in), and replaced
//! if the volume's verdicts change as more of it arrives (a live volume grows sweep by sweep). The
//! log is saved as JSON lines in the data folder, newest kept when it grows past [`MAX_ENTRIES`];
//! on the web it lasts the session.
//!
//! The verdicts are grouped into tornadoes here, per radar, by the same reach a tornado has in
//! the history explorer ([`crate::tornado_history`]): a verdict continues the tornado whose last
//! one was within a few km, more the longer since, and at most [`MAX_GAP_S`] before.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use wxdata::tornado_id::Tier;

pub mod track;
pub mod width;

/// Most verdicts kept: months of an active spring at a few radars.
pub const MAX_ENTRIES: usize = 20_000;
/// The newest this many are what the web build keeps across sessions, in `localStorage` (about a
/// megabyte; its quota is a few, shared with the settings).
pub const WEB_MAX_ENTRIES: usize = 3_000;
/// The longest a tornado can go without a verdict and still continue (s).
const MAX_GAP_S: i64 = 15 * 60;
/// Reach for continuing a tornado: this much (km), plus this per minute since its last verdict.
const REACH_KM: f64 = 3.0;
const REACH_KM_PER_MIN: f64 = 0.9;

/// One verdict.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub site: String,
    pub volume: String,
    /// The volume's time.
    pub time: DateTime<Utc>,
    #[serde(with = "tier_name")]
    pub tier: Tier,
    pub score: f32,
    pub lon: f64,
    pub lat: f64,
    #[serde(default)]
    pub vrot_ms: Option<f32>,
    #[serde(default)]
    pub min_cc: Option<f32>,
    /// When it was logged: during the scan (live) or later (reading an archive).
    pub logged_at: DateTime<Utc>,
    /// How wide it may be, estimated from the radar ([`width`]); older entries have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<width::WidthEstimate>,
}

mod tier_name {
    use super::Tier;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(t: &Tier, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match t {
            Tier::Possible => "possible",
            Tier::Likely => "likely",
            Tier::Debris => "debris",
            Tier::Confirmed => "confirmed",
        })
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Tier, D::Error> {
        let s = String::deserialize(d)?;
        Ok(match s.as_str() {
            "likely" => Tier::Likely,
            "debris" => Tier::Debris,
            "confirmed" => Tier::Confirmed,
            _ => Tier::Possible,
        })
    }
}

impl Entry {
    /// Whether this verdict was made while the scan was current, not read back from an archive.
    pub fn live(&self) -> bool {
        (self.logged_at - self.time).num_minutes() < 20
    }
}

/// The log.
#[derive(Debug, Default)]
pub struct Log {
    /// Oldest first, by volume time.
    pub entries: Vec<Entry>,
    /// Changed since it was last saved.
    pub dirty: bool,
    /// Bumped on every change, for views computed from it.
    pub revision: u64,
}

impl Log {
    /// Read a saved log (JSON lines); unreadable lines are skipped.
    pub fn parse(text: &str) -> Self {
        let mut entries: Vec<Entry> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        entries.sort_by_key(|e| e.time);
        Log {
            entries,
            dirty: false,
            revision: 0,
        }
    }

    pub fn to_text(&self) -> String {
        self.to_text_newest(self.entries.len())
    }

    /// [`Log::to_text`] of the newest `n` entries alone: the web's `localStorage` holds a few
    /// megabytes, not a desktop's whole log ([`WEB_MAX_ENTRIES`]).
    pub fn to_text_newest(&self, n: usize) -> String {
        let mut out = String::new();
        for e in &self.entries[self.entries.len().saturating_sub(n)..] {
            if let Ok(line) = serde_json::to_string(e) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }

    /// Record a volume's verdicts, replacing what was logged for that volume before. Returns
    /// whether anything changed.
    pub fn record(&mut self, site: &str, volume: &str, entries: Vec<Entry>) -> bool {
        let before: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.site == site && e.volume == volume)
            .collect();
        let same = before.len() == entries.len()
            && before.iter().zip(&entries).all(|(a, b)| {
                a.tier == b.tier && a.lon == b.lon && a.lat == b.lat && a.score == b.score
            });
        if same {
            return false;
        }
        self.entries
            .retain(|e| !(e.site == site && e.volume == volume));
        // In time order; usually at the end.
        for e in entries {
            let at = self.entries.partition_point(|x| x.time <= e.time);
            self.entries.insert(at, e);
        }
        if self.entries.len() > MAX_ENTRIES {
            let extra = self.entries.len() - MAX_ENTRIES;
            self.entries.drain(..extra);
        }
        self.dirty = true;
        self.revision += 1;
        true
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.dirty = true;
        self.revision += 1;
    }
}

/// Which verdicts to look at.
#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    /// One radar, or all.
    pub site: Option<String>,
    /// Only those at least this strong.
    pub min_tier: Tier,
    /// Only those since this time.
    pub since: Option<DateTime<Utc>>,
    /// Only those made while the scan was current, not read back from an archive.
    pub live_only: bool,
}

impl Default for Filter {
    fn default() -> Self {
        Filter {
            site: None,
            min_tier: Tier::Possible,
            since: None,
            live_only: false,
        }
    }
}

impl Filter {
    pub fn keeps(&self, e: &Entry) -> bool {
        self.site.as_deref().is_none_or(|s| s == e.site)
            && e.tier >= self.min_tier
            && self.since.is_none_or(|t| e.time >= t)
            && (!self.live_only || e.live())
    }
}

/// Verdicts grouped into one tornado.
#[derive(Debug, Clone, PartialEq)]
pub struct Tornado {
    pub site: String,
    /// Indexes into the entries it was grouped from, in time order.
    pub verdicts: Vec<usize>,
    pub first: DateTime<Utc>,
    pub last: DateTime<Utc>,
    pub peak: Tier,
    pub peak_score: f32,
    pub peak_vrot_ms: Option<f32>,
    pub min_cc: Option<f32>,
    /// Along its verdicts, km.
    pub path_km: f64,
    /// The widest it was estimated to be from the radar ([`width`]).
    pub width: Option<width::WidthEstimate>,
}

/// Group `entries` (time-ordered) into tornadoes, per radar. Newest-ending first.
pub fn tornadoes(entries: &[&Entry]) -> Vec<Tornado> {
    let mut open: Vec<Tornado> = Vec::new();
    let mut done: Vec<Tornado> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        // Those too long without a verdict to continue are finished: a long log stays quick.
        let mut k = 0;
        while k < open.len() {
            if (e.time - open[k].last).num_seconds() > MAX_GAP_S {
                done.push(open.swap_remove(k));
            } else {
                k += 1;
            }
        }
        let best = open
            .iter_mut()
            .filter(|t| t.site == e.site)
            .filter_map(|t| {
                let last = entries[*t.verdicts.last()?];
                let dt = (e.time - last.time).num_seconds();
                if dt <= 0 || dt > MAX_GAP_S {
                    return None;
                }
                let km = crate::geo::great_circle([last.lon, last.lat], [e.lon, e.lat]).0;
                (km <= REACH_KM + REACH_KM_PER_MIN * dt as f64 / 60.0).then_some((t, km))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((t, km)) => {
                t.verdicts.push(i);
                t.last = e.time;
                t.path_km += km;
                if e.tier > t.peak {
                    t.peak = e.tier;
                }
                t.peak_score = t.peak_score.max(e.score);
                t.peak_vrot_ms = match (t.peak_vrot_ms, e.vrot_ms) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                t.min_cc = match (t.min_cc, e.min_cc) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                t.width = width::widest(t.width.into_iter().chain(e.width));
            }
            None => open.push(Tornado {
                site: e.site.clone(),
                verdicts: vec![i],
                first: e.time,
                last: e.time,
                peak: e.tier,
                peak_score: e.score,
                peak_vrot_ms: e.vrot_ms,
                min_cc: e.min_cc,
                path_km: 0.0,
                width: e.width,
            }),
        }
    }
    done.append(&mut open);
    done.sort_by_key(|t| std::cmp::Reverse(t.last));
    done
}

/// Tornadoes by the local hour of day they began, at their radar's time zone (UTC where it is
/// unknown), counted by peak tier in [`Tier`] order: when in the day they happen.
pub fn by_start_hour(tornadoes: &[Tornado]) -> [[usize; 4]; 24] {
    use chrono::Timelike;
    let mut out = [[0usize; 4]; 24];
    for t in tornadoes {
        let hour = match wxdata::tz::site_tz(&t.site) {
            Some(tz) => t.first.with_timezone(&tz).hour(),
            None => t.first.hour(),
        };
        let k = match t.peak {
            Tier::Possible => 0,
            Tier::Likely => 1,
            Tier::Debris => 2,
            Tier::Confirmed => 3,
        };
        out[hour as usize][k] += 1;
    }
    out
}

/// The verdicts as CSV.
pub fn csv(entries: &[&Entry]) -> String {
    let mut out = String::from(
        "time_utc,site,volume,tier,score,lon,lat,vrot_ms,min_cc,logged_at_utc,\
         width_est_low_m,width_est_high_m,width_est_basis,note\n",
    );
    for e in entries {
        out.push_str(&format!(
            "{},{},{},{},{:.3},{:.4},{:.4},{},{},{},{},{},{},{}\n",
            e.time.to_rfc3339(),
            e.site,
            e.volume,
            e.tier.label(),
            e.score,
            e.lon,
            e.lat,
            e.vrot_ms.map_or(String::new(), |v| format!("{v:.1}")),
            e.min_cc.map_or(String::new(), |v| format!("{v:.3}")),
            e.logged_at.to_rfc3339(),
            e.width.map_or(String::new(), |w| format!("{:.0}", w.low_m)),
            e.width
                .map_or(String::new(), |w| format!("{:.0}", w.high_m)),
            e.width.map_or("", |w| w.basis.label()),
            crate::marker_words::NOT_CSV,
        ));
    }
    out
}

/// Where the log is saved, where there is a data folder.
pub fn file() -> Option<std::path::PathBuf> {
    crate::paths::data_dir().map(|d| d.join("tornado-id-log.jsonl"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(site: &str, volume: &str, mins: i64, lon: f64, tier: Tier) -> Entry {
        let time = DateTime::from_timestamp(1_368_000_000 + mins * 60, 0).unwrap();
        Entry {
            site: site.into(),
            volume: volume.into(),
            time,
            tier,
            score: 0.5,
            lon,
            lat: 35.3,
            vrot_ms: Some(30.0 + mins as f32),
            min_cc: None,
            logged_at: time,
            width: None,
        }
    }

    #[test]
    fn a_volume_is_logged_once_and_replaced_as_it_grows() {
        let mut log = Log::default();
        assert!(log.record(
            "KTLX",
            "v1",
            vec![entry("KTLX", "v1", 0, -97.5, Tier::Possible)]
        ));
        assert!(!log.record(
            "KTLX",
            "v1",
            vec![entry("KTLX", "v1", 0, -97.5, Tier::Possible)]
        ));
        assert!(log.record(
            "KTLX",
            "v1",
            vec![entry("KTLX", "v1", 0, -97.5, Tier::Likely)]
        ));
        assert_eq!(log.entries.len(), 1);
        assert_eq!(log.entries[0].tier, Tier::Likely);
        // An earlier volume read later goes in time order.
        log.record(
            "KTLX",
            "v0",
            vec![entry("KTLX", "v0", -5, -97.55, Tier::Possible)],
        );
        assert_eq!(log.entries[0].volume, "v0");
        // It round-trips through the file.
        let back = Log::parse(&log.to_text());
        assert_eq!(back.entries, log.entries);
        assert!(back.to_text().contains("\"tier\":\"likely\""));
    }

    #[test]
    fn the_web_keeps_the_newest_within_its_storage() {
        let mut log = Log::default();
        for k in 0..(WEB_MAX_ENTRIES as i64 + 500) {
            let v = format!("v{k}");
            log.record("KTLX", &v, vec![entry("KTLX", &v, k, -97.5, Tier::Likely)]);
        }
        let web = Log::parse(&log.to_text_newest(WEB_MAX_ENTRIES));
        assert_eq!(web.entries.len(), WEB_MAX_ENTRIES);
        assert_eq!(web.entries.last(), log.entries.last());
        assert_eq!(web.entries[0], log.entries[500]);
        // Well inside a browser's few megabytes.
        assert!(log.to_text_newest(WEB_MAX_ENTRIES).len() < 2_000_000);
        // Asking for more than there are is the whole log.
        assert_eq!(log.to_text_newest(usize::MAX), log.to_text());
    }

    #[test]
    fn a_full_log_groups_quickly() {
        // A full log: 2,000 tornadoes of 10 verdicts at 5 radars across a season.
        let mut e = Vec::new();
        for n in 0..2000_i64 {
            for k in 0..10 {
                let site = ["KTLX", "KINX", "KFDR", "KVNX", "KSRX"][(n % 5) as usize];
                e.push(entry(
                    site,
                    &format!("{n}-{k}"),
                    n * 90 + k * 4,
                    -97.5 + k as f64 * 0.02,
                    Tier::Possible,
                ));
            }
        }
        e.sort_by_key(|x| x.time);
        let refs: Vec<&Entry> = e.iter().collect();
        let t0 = std::time::Instant::now();
        let t = tornadoes(&refs);
        assert_eq!(t.len(), 2000);
        assert!(t0.elapsed().as_millis() < 500, "{:?}", t0.elapsed());
    }

    #[test]
    fn verdicts_group_into_tornadoes_per_radar() {
        let e = [
            entry("KTLX", "a", 0, -97.50, Tier::Possible),
            entry("KTLX", "b", 5, -97.46, Tier::Debris),
            entry("KINX", "x", 5, -97.46, Tier::Likely),
            // Far away: another tornado.
            entry("KTLX", "b", 5, -96.80, Tier::Possible),
            entry("KTLX", "c", 10, -97.42, Tier::Likely),
            // Long after: a new one in the same place.
            entry("KTLX", "d", 60, -97.42, Tier::Possible),
        ];
        let refs: Vec<&Entry> = e.iter().collect();
        let t = tornadoes(&refs);
        assert_eq!(t.len(), 4);
        let moore = t.iter().find(|t| t.verdicts.len() == 3).unwrap();
        assert_eq!(moore.site, "KTLX");
        assert_eq!(moore.peak, Tier::Debris);
        assert_eq!(moore.peak_vrot_ms, Some(40.0));
        assert!(
            moore.path_km > 6.0 && moore.path_km < 8.0,
            "{}",
            moore.path_km
        );
        // Newest-ending first.
        assert_eq!(t[0].verdicts, vec![5]);
        let f = Filter {
            min_tier: Tier::Likely,
            ..Default::default()
        };
        assert_eq!(e.iter().filter(|x| f.keeps(x)).count(), 3);
        let table = csv(&refs);
        assert_eq!(table.lines().count(), 7);
        let columns = table.lines().next().unwrap().split(',').count();
        for line in table.lines().skip(1) {
            assert_eq!(line.split(',').count(), columns, "{line}");
            assert!(line.ends_with(crate::marker_words::NOT_CSV), "{line}");
        }
        // KTLX is on Central time: 1_368_000_000 is 08:00Z, 3 AM CDT.
        let hours = by_start_hour(&t);
        assert_eq!(hours[3].iter().sum::<usize>(), 3, "{hours:?}");
        assert_eq!(hours[4][0], 1);
        // Read back from an archive long after: not live.
        let late = Entry {
            logged_at: e[0].time + chrono::Duration::days(3),
            ..e[0].clone()
        };
        let live = Filter {
            live_only: true,
            ..Default::default()
        };
        assert!(live.keeps(&e[0]) && !live.keeps(&late));
    }
}

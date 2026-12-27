//! The runs of the selected model as a strip: which have been published, how far, and which one
//! is an earlier or a later step from the one on the map.

use super::*;
use crate::model_browser::{format_lead, BModel, Engine, LeadRange};
use std::collections::{HashMap, HashSet};
use wxdata::run_inventory::{published, Files, Published};

/// Listings asked for at one time.
const AT_ONCE: usize = 3;
/// Runs remembered, of all models.
const KEPT: usize = 240;

type Key = (Files, DateTime<Utc>);

struct Entry {
    seen: Published,
    error: Option<String>,
    at: Instant,
}

/// What the providers' listings have said so far.
pub(crate) struct RunInventory {
    known: HashMap<Key, Entry>,
    busy: HashSet<Key>,
    tx: std::sync::mpsc::Sender<(Key, Result<Published, String>)>,
    rx: Receiver<(Key, Result<Published, String>)>,
    /// Listings asked for since the app started.
    pub requests: usize,
}

impl Default for RunInventory {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            known: HashMap::new(),
            busy: HashSet::new(),
            tx,
            rx,
            requests: 0,
        }
    }
}

/// What is known of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunState {
    /// Not looked for yet, or being looked for.
    Checking,
    /// Its cycle has begun and none of its files is there.
    NotOut,
    /// Hours are there up to `to`, `missing` before that are not, and the run goes on to `end`.
    Partial {
        to: u16,
        missing: usize,
        end: u16,
    },
    Complete {
        to: u16,
    },
    /// This provider has no listing: only the one hour was looked for.
    OneHour(bool),
    Failed(String),
}

impl RunState {
    /// Under the run's name on its button.
    pub fn short(&self) -> String {
        match self {
            RunState::Checking => "…".into(),
            RunState::NotOut => "not out".into(),
            RunState::Partial { to, missing: 0, .. } => format!("so far {}", format_lead(*to)),
            RunState::Partial { missing, .. } => format!("{missing} missing"),
            RunState::Complete { to } => format!("to {}", format_lead(*to)),
            RunState::OneHour(true) => "has it".into(),
            RunState::OneHour(false) => "not there".into(),
            RunState::Failed(_) => "no answer".into(),
        }
    }

    /// In full.
    pub fn long(&self) -> String {
        match self {
            RunState::Checking => "checking what is published".into(),
            RunState::NotOut => "not published yet".into(),
            RunState::Partial { to, missing, end } => {
                let gaps = match missing {
                    0 => String::new(),
                    1 => ", 1 hour before that missing".into(),
                    n => format!(", {n} hours before that missing"),
                };
                format!(
                    "published to {} of {}{gaps}",
                    format_lead(*to),
                    format_lead(*end)
                )
            }
            RunState::Complete { to } => format!("published to {}", format_lead(*to)),
            RunState::OneHour(true) => "this hour is published".into(),
            RunState::OneHour(false) => "this hour is not published".into(),
            RunState::Failed(why) => format!("could not check ({why})"),
        }
    }
}

/// One run of the strip.
#[derive(Debug, Clone)]
pub(crate) struct RunRow {
    pub run: DateTime<Utc>,
    pub state: RunState,
    /// The lead it would be shown at, or why it cannot be.
    pub lead: Result<u16, String>,
    /// Whether that lead is published, once known.
    pub has: Option<bool>,
}

impl RunRow {
    /// Why the run cannot be chosen as things are.
    pub fn refused(&self) -> Option<String> {
        match (&self.lead, self.has) {
            (Err(why), _) => Some(why.clone()),
            (Ok(_), Some(false)) if self.state == RunState::NotOut => {
                Some("not published yet".into())
            }
            (Ok(lead), Some(false)) => Some(format!("{} not published", format_lead(*lead))),
            _ => None,
        }
    }
}

/// What the strip needs to draw itself.
#[derive(Debug, Clone, Default)]
pub(crate) struct RunStrip {
    /// Oldest first.
    pub rows: Vec<RunRow>,
    /// The run on the map, whether picked or brought by "Latest".
    pub run: Option<DateTime<Utc>>,
    /// The run comparisons are made with.
    pub reference: Option<DateTime<Utc>>,
    pub keep_valid: bool,
}

impl RunStrip {
    pub fn row(&self, run: DateTime<Utc>) -> Option<&RunRow> {
        self.rows.iter().find(|r| r.run == run)
    }

    /// The nearest run earlier or later than the one shown that can be shown in its place.
    pub fn step(&self, later: bool) -> Option<DateTime<Utc>> {
        let at = self.run?;
        let mut beyond: Vec<&RunRow> = if later {
            self.rows.iter().filter(|r| r.run > at).collect()
        } else {
            self.rows.iter().rev().filter(|r| r.run < at).collect()
        };
        beyond.retain(|r| r.refused().is_none());
        // One whose provider gave no answer is tried only when there is no other.
        beyond
            .iter()
            .find(|r| !matches!(r.state, RunState::Failed(_)))
            .or(beyond.first())
            .map(|r| r.run)
    }
}

pub(super) fn files(model: BModel) -> Option<Files> {
    match model.engine() {
        Engine::Regional(m) => Some(Files::Regional(m)),
        Engine::Sub15 => Some(Files::QuarterHours),
        Engine::Global(m) => Some(Files::Global(m)),
        Engine::Analysis => None,
    }
}

/// The lead that shows `valid` in `run`, or why there is none.
pub(super) fn lead_at(
    model: BModel,
    run: DateTime<Utc>,
    valid: DateTime<Utc>,
) -> Result<u16, String> {
    let minutes = (valid - run).num_minutes();
    let range = model.leads_for(Some(run), run);
    if minutes < 0 {
        return Err("starts after this time".into());
    }
    if minutes < i64::from(range.min) {
        return Err(format!("begins at {}", format_lead(range.min)));
    }
    if minutes > i64::from(range.max) {
        return Err(format!("ends at {}", format_lead(range.max)));
    }
    let lead = minutes as u16;
    if range.clamp(lead) != lead {
        return Err(format!("has nothing at {}", format_lead(lead)));
    }
    Ok(lead)
}

/// What a listing says of a run that publishes `range`.
fn judge(e: &Entry, listed: bool, range: LeadRange, lead: u16) -> RunState {
    if !listed && !e.seen.asked.is_empty() {
        if e.seen.there.contains(&lead) {
            return RunState::OneHour(true);
        }
        if e.seen.asked.contains(&lead) {
            return RunState::OneHour(false);
        }
    }
    if let Some(why) = e.error.as_ref().filter(|_| e.seen.there.is_empty()) {
        return RunState::Failed(why.clone());
    }
    if !listed {
        return RunState::Checking;
    }
    let Some(to) = e.seen.there.last().copied() else {
        return RunState::NotOut;
    };
    let missing = e.seen.asked.range(..to).count() + 1 - e.seen.there.len();
    if missing == 0 && to >= range.max {
        RunState::Complete { to }
    } else {
        RunState::Partial {
            to,
            missing,
            end: range.max,
        }
    }
}

/// The strip leaves here which runs it drew; the app looks those up.
fn drawn_id() -> egui::Id {
    egui::Id::new("run_strip_drawn")
}

pub(crate) fn note_drawn(ctx: &egui::Context, runs: Vec<i64>) {
    ctx.data_mut(|d| d.insert_temp(drawn_id(), runs));
}

impl RunInventory {
    /// Whether `lead` of `run` is there, if known.
    pub fn has(&self, files: Files, run: DateTime<Utc>, lead: u16) -> Option<bool> {
        let seen = &self.known.get(&(files, run))?.seen;
        seen.asked
            .contains(&lead)
            .then(|| seen.there.contains(&lead))
    }

    fn state(&self, model: BModel, files: Files, run: DateTime<Utc>, lead: u16) -> RunState {
        let range = model.leads_for(Some(run), run);
        self.known
            .get(&(files, run))
            .map_or(RunState::Checking, |e| {
                judge(e, files.listed(), range, lead)
            })
    }

    /// Whether `run`'s cycle has begun and none of it is there.
    pub fn nothing_out(&self, files: Files, run: DateTime<Utc>) -> bool {
        self.known
            .get(&(files, run))
            .is_some_and(|e| e.error.is_none() && files.listed() && e.seen.there.is_empty())
    }

    /// Look again at the runs that gave no answer.
    pub fn retry(&mut self) {
        self.known.retain(|_, e| e.error.is_none());
    }

    fn due(&self, key: Key, lead: u16, state: &RunState, now: DateTime<Utc>) -> bool {
        let Some(e) = self.known.get(&key) else {
            return true;
        };
        let old = now - key.1 > chrono::Duration::hours(30);
        let wait = match state {
            RunState::Complete { .. } | RunState::OneHour(true) => return false,
            RunState::Checking => return !e.seen.asked.contains(&lead),
            RunState::Failed(_) => 60,
            _ if old => 1800,
            _ => 120,
        };
        e.at.elapsed().as_secs() >= wait
    }

    fn take_answers(&mut self) {
        while let Ok((key, answer)) = self.rx.try_recv() {
            self.busy.remove(&key);
            let e = self.known.entry(key).or_insert_with(|| Entry {
                seen: Published::default(),
                error: None,
                at: Instant::now(),
            });
            e.at = Instant::now();
            match answer {
                Ok(p) => {
                    e.error = None;
                    if key.0.listed() {
                        e.seen = p;
                    } else {
                        // One hour at a time: a later look at the same hour replaces the earlier.
                        for l in &p.asked {
                            e.seen.there.remove(l);
                        }
                        e.seen.asked.extend(p.asked);
                        e.seen.there.extend(p.there);
                    }
                }
                Err(why) => e.error = Some(why),
            }
        }
        while self.known.len() > KEPT {
            let Some(oldest) = self.known.iter().min_by_key(|(_, e)| e.at).map(|(k, _)| *k) else {
                break;
            };
            self.known.remove(&oldest);
        }
    }
}

impl HookEchoApp {
    /// The run pane `idx` shows and when that is valid.
    fn shown_run(&self, idx: usize) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
        let v = &self.views[idx];
        let run = self.compare_base(idx).or(v.models.model_run);
        let valid = run.map(|r| r + chrono::Duration::minutes(i64::from(v.models.lead_min())));
        (run, valid)
    }

    pub(crate) fn run_strip(&self, idx: usize) -> RunStrip {
        let v = &self.views[idx];
        let model = v.models.model_sel.model;
        let keep_valid = self.settings.model_keep_valid;
        let Some(files) = files(model) else {
            return RunStrip::default();
        };
        let now = Utc::now();
        let (run, valid) = self.shown_run(idx);
        let mut runs = model.runs_around(run, now, model.run_list_len());
        // Cycles that have begun since the newest that is expected to be out.
        if let [a, b, ..] = runs.as_slice() {
            let (mut next, step) = (*a, *a - *b);
            if now - next < step * 6 {
                while next + step <= now {
                    next += step;
                    runs.insert(0, next);
                }
            }
        }
        let reference = v.run_reference;
        for r in run.into_iter().chain(reference) {
            if !runs.contains(&r) {
                runs.push(r);
            }
        }
        runs.sort();
        let rows = runs
            .into_iter()
            .map(|r| {
                let lead = match valid.filter(|_| keep_valid || reference.is_some()) {
                    Some(at) => lead_at(model, r, at),
                    None => Ok(model.leads_for(Some(r), r).clamp(v.models.lead_min())),
                };
                let at = lead.as_ref().copied().unwrap_or_default();
                RunRow {
                    run: r,
                    state: self.run_inventory.state(model, files, r, at),
                    has: lead
                        .as_ref()
                        .ok()
                        .and_then(|l| self.run_inventory.has(files, r, *l)),
                    lead,
                }
            })
            .collect();
        RunStrip {
            rows,
            run,
            reference,
            keep_valid,
        }
    }

    /// Take the listings that came, and ask for those of the runs being looked at: the one on
    /// the map and its neighbours first. With the strip shut nothing is asked.
    pub(super) fn poll_run_inventory(&mut self, ctx: &egui::Context) {
        self.run_inventory.take_answers();
        let drawn: Vec<i64> = ctx
            .data_mut(|d| d.remove_temp(drawn_id()))
            .unwrap_or_default();
        self.run_strip_open = !drawn.is_empty();
        // The run whose hours are on the line under the map: which of them are out.
        let lined = self.lined_run.take();
        if drawn.is_empty() && lined.is_none() || !crate::platform::activity::is_active() {
            return;
        }
        let model = self.views[self.active].models.model_sel.model;
        let (Some(files), None) = (files(model), model.unreadable_here()) else {
            return;
        };
        let strip = self.run_strip(self.active);
        let now = Utc::now();
        let from = strip.run.unwrap_or(now);
        let near = |r: DateTime<Utc>| (r - from).num_minutes().abs();
        // The runs in sight, the reference, and the ones a step would turn to.
        let also = if drawn.is_empty() {
            [lined, None, None, None]
        } else {
            [lined, strip.reference, strip.step(false), strip.step(true)]
        };
        let mut rows: Vec<&RunRow> = strip
            .rows
            .iter()
            .filter(|r| drawn.contains(&r.run.timestamp()) || also.contains(&Some(r.run)))
            .collect();
        rows.sort_by_key(|r| (strip.reference != Some(r.run), near(r.run)));
        if crate::platform::is_metered() {
            rows.truncate(4);
        }
        for row in rows {
            if self.run_inventory.busy.len() >= AT_ONCE {
                break;
            }
            let key = (files, row.run);
            let lead = row.lead.as_ref().copied().unwrap_or_default();
            if self.run_inventory.busy.contains(&key)
                || !self.run_inventory.due(key, lead, &row.state, now)
            {
                continue;
            }
            self.run_inventory.busy.insert(key);
            self.run_inventory.requests += 1;
            let leads = model.leads_for(Some(row.run), row.run).positions();
            let (http, tx, ctx) = (
                self.http.clone(),
                self.run_inventory.tx.clone(),
                ctx.clone(),
            );
            self.spawner.spawn(async move {
                let answer = published(&http, key.0, key.1, &leads, lead)
                    .await
                    .map_err(|e| super::run_compare::brief(&e.to_string()));
                let _ = tx.send((key, answer));
                ctx.request_repaint();
            });
        }
    }

    /// The runs one step from the one on the map, at its valid time, while the strip is open.
    pub(super) fn neighbour_runs(&self) -> Vec<DateTime<Utc>> {
        if !self.run_strip_open || crate::platform::is_metered() {
            return Vec::new();
        }
        let strip = self.run_strip(self.active);
        [false, true]
            .into_iter()
            .filter_map(|later| strip.step(later))
            .filter(|r| {
                strip
                    .row(*r)
                    .is_some_and(|row| row.has == Some(true) && strip.reference != Some(*r))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(d: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, d, h, 0, 0).unwrap()
    }

    fn entry(asked: &[u16], there: &[u16]) -> Entry {
        Entry {
            seen: Published {
                asked: asked.iter().copied().collect(),
                there: there.iter().copied().collect(),
            },
            error: None,
            at: Instant::now(),
        }
    }

    #[test]
    fn a_run_is_only_as_far_out_as_its_files() {
        let range = BModel::Hrrr.leads_for(Some(at(26, 13)), at(26, 13));
        let all = range.positions();
        let state = |there: &[u16]| judge(&entry(&all, there), true, range, 60);
        assert_eq!(state(&[]), RunState::NotOut);
        assert_eq!(state(&all), RunState::Complete { to: 1080 });
        assert_eq!(
            state(&all[..4]),
            RunState::Partial {
                to: 180,
                missing: 0,
                end: 1080
            }
        );
        let holed: Vec<u16> = all.iter().copied().filter(|l| *l != 120).collect();
        assert_eq!(
            state(&holed).long(),
            "published to F+18h of F+18h, 1 hour before that missing"
        );
        let mut failed = entry(&[], &[]);
        failed.error = Some("503".into());
        assert_eq!(
            judge(&failed, true, range, 60),
            RunState::Failed("503".into())
        );
    }

    #[test]
    fn the_same_time_is_found_across_midnight_and_a_shorter_cycle() {
        assert_eq!(lead_at(BModel::Hrrr, at(26, 23), at(27, 1)), Ok(120));
        assert_eq!(
            lead_at(BModel::Hrrr, at(26, 1), at(27, 1)).unwrap_err(),
            "ends at F+18h"
        );
        assert_eq!(lead_at(BModel::Hrrr, at(26, 0), at(27, 1)), Ok(1500));
        let q = at(26, 12) + chrono::Duration::minutes(45);
        assert_eq!(lead_at(BModel::Hrrr15, at(26, 11), q), Ok(105));
        assert!(lead_at(BModel::Hrrr15, at(26, 12), at(26, 12)).is_err());
    }

    #[test]
    fn stepping_passes_over_runs_that_cannot_be_shown() {
        let row = |h, lead: Result<u16, String>, has| RunRow {
            run: at(26, h),
            state: RunState::Checking,
            lead,
            has,
        };
        let strip = RunStrip {
            rows: vec![
                row(9, Ok(540), Some(true)),
                row(10, Ok(480), Some(false)),
                row(11, Err("ends".into()), None),
                row(12, Ok(360), Some(true)),
                row(13, Ok(300), Some(false)),
            ],
            run: Some(at(26, 12)),
            reference: None,
            keep_valid: true,
        };
        assert_eq!(strip.step(false), Some(at(26, 9)));
        assert_eq!(strip.step(true), None);
    }
}

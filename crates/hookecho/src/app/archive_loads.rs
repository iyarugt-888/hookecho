//! Which archive volumes are being loaded, for whom, and what gives way to what.
//!
//! Every historical volume goes through this one book, keyed by volume name, so a volume is never
//! downloaded twice at once however many panes or tools want it. The rules:
//!
//! - **The volume a pane has selected comes first.** It never waits for a slot behind prefetch:
//!   what is in its way and still downloading is dropped. While it downloads for a paused pane, it
//!   has the link to itself: no prefetch starts. The exception is a link that has just carried a
//!   volume within [`OPEN_LINK`]: there prefetch runs beside it, until the selected volume itself
//!   takes longer than that, and then what runs beside it is dropped.
//! - **What a strict linked set still needs** ([`ArchiveLoads::reserve`]) is wanted like a
//!   neighbour, whichever pane's listing it is in, for as long as that set is being prepared.
//! - **Then its neighbours**, in the direction the playhead last moved ([`neighbours`]), at most
//!   [`NEIGHBOURS`] of them and [`MAX_PREFETCH_INFLIGHT`] at once. They are neighbours in the
//!   listing: a gap in the day is a gap, and the scan on its far side is the next one. Panes of a
//!   strict set take turns: each one's next scan before any one's scan after next.
//! - **Then a stretch a person asked to have loaded** ([`ArchiveLoads::fill`]), on the slots the
//!   rest leaves. It is the first to give way, and is taken up again after.
//! - **What no pane wants any more is dropped**, while it is still downloading. Decoding cannot be
//!   interrupted, so a volume that got that far keeps its slot until it is done; that is what
//!   bounds the work a fast scrub can pile up.
//! - **A volume that loaded goes into the scan cache and nowhere else.** `sync_timeline` shows the
//!   selected one from there, so a late response has no way to paint over a newer selection,
//!   another radar, or live.
//! - **A failure belongs to its volume.** It is reported only to a pane that still has that volume
//!   selected, which keeps its slot in the timeline and is tried again after a growing wait.
//!
//! The book does no I/O and takes the time as an argument.

use super::MAX_PREFETCH_INFLIGHT;
use chrono::{DateTime, Utc};
use futures_util::future::{AbortHandle, AbortRegistration};
use std::collections::HashMap;
use std::time::Duration;
use wxdata::clock::Instant;
use wxdata::level2::Identifier;

/// Neighbours of the selected volume kept loaded. With it that is five volumes, which fits the
/// smallest scan cache (eight, on a phone or in a browser).
pub(super) const NEIGHBOURS: usize = 4;

/// Times prefetch tries a volume before leaving it until someone selects it.
const PREFETCH_TRIES: u32 = 3;

/// A link that delivers a volume this fast is shared with prefetch while the selected volume
/// downloads. It is also the most a wrong guess can cost that volume. Never on a phone or in a
/// browser: a fast link there can still be a metered one, and a scrub would pay for what it passes.
pub(super) const OPEN_LINK: Duration =
    if cfg!(target_os = "android") || cfg!(target_arch = "wasm32") {
        Duration::ZERO
    } else {
        Duration::from_millis(300)
    };

/// Neighbours downloading at once on a link that is not known to be an open one. More would bring
/// all of them later, and the next one, which is the likeliest to be asked for, later most of all.
const SLOW_LINK_SLOTS: usize = 2;

/// Which way through time the playhead last moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Travel {
    Earlier,
    Later,
}

/// The frames to load around `playhead` in a listing of `len`, most wanted first: two ahead in the
/// direction of travel, then one behind, since scrubbing reverses, then further out. At an end of
/// the listing the other side makes up the number.
pub(super) fn neighbours(playhead: usize, len: usize, travel: Option<Travel>) -> Vec<usize> {
    let near: [isize; 8] = match travel {
        Some(_) => [1, 2, -1, 3, -2, 4, -3, -4],
        None => [1, -1, 2, -2, 3, -3, 4, -4],
    };
    let sign = if travel == Some(Travel::Earlier) {
        -1
    } else {
        1
    };
    near.iter()
        .filter_map(|d| playhead.checked_add_signed(d * sign))
        .filter(|i| *i < len)
        .take(NEIGHBOURS)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Reading or downloading: can be dropped.
    Receiving,
    /// On the CPU: runs to its end.
    Decoding,
    /// Sent to the app thread, which has not taken it yet.
    Landed,
}

struct Job {
    token: u64,
    stage: Stage,
    started: Instant,
    /// When it entered its stage, for [`ArchiveLoads::reap`].
    since: Instant,
    /// Asked for by a tool that is owed it whatever the playhead does (the trail, the tornado
    /// history), and does not ask twice.
    background: bool,
    abort: AbortHandle,
}

#[derive(Default)]
struct Pane {
    site: String,
    /// The selected volume.
    at: String,
    time: Option<DateTime<Utc>>,
    travel: Option<Travel>,
    /// The selected volume, while the pane cannot show it yet.
    want: Option<String>,
    /// It has been asked for since it was selected, so a failure waits before the next try.
    asked: bool,
    /// The failed tries already reported to the pane.
    told: u32,
    near: Vec<String>,
    playing: bool,
}

struct Failure {
    tries: u32,
    at: Instant,
    error: String,
    /// The archive does not have it. Only a person's retry asks again.
    gone: bool,
}

/// Where a volume is on its way, for the timeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Loading {
    /// Nobody waits for it.
    No,
    /// Wanted, with no slot yet.
    Queued,
    Receiving,
    /// Being unpacked, or on its way to the app thread.
    Decoding,
    /// `gives_up`: it is not tried again by itself.
    Failed {
        gives_up: bool,
        why: String,
    },
}

/// A stretch of the timeline to load: pane, radar and volume, most wanted first.
#[derive(Default)]
struct Fill {
    left: Vec<(usize, String, String)>,
    of: usize,
}

impl Failure {
    /// Two seconds, doubling to a minute; ten for a volume the archive does not have, which can
    /// still come if it is the newest.
    fn wait(&self) -> Duration {
        if self.gone {
            return Duration::from_secs(600);
        }
        Duration::from_secs((1u64 << self.tries.min(6)).min(60))
    }

    /// Whether only a person selecting or retrying it has it tried again.
    fn gives_up(&self) -> bool {
        self.gone || self.tries >= PREFETCH_TRIES
    }

    fn left(&self, now: Instant) -> Duration {
        self.wait()
            .saturating_sub(now.saturating_duration_since(self.at))
    }
}

/// What to do about a pane's selected volume.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Ask {
    /// It is on screen or in the cache.
    Nothing,
    /// Start loading it.
    Start,
    /// It is loading, or waiting for a decode to finish.
    Wait,
    /// It failed. `error` is there the first time this is asked about each failure.
    Failed {
        error: Option<String>,
        retry_in: Duration,
    },
}

#[derive(Default)]
pub(super) struct ArchiveLoads {
    jobs: HashMap<String, Job>,
    panes: HashMap<usize, Pane>,
    failures: HashMap<String, Failure>,
    /// Volumes the strict sets being prepared still miss.
    reserved: Vec<String>,
    fill: Fill,
    /// Bytes of a volume, from the ones seen last.
    typical: Option<u64>,
    /// The last download seen was a fast one ([`OPEN_LINK`]).
    open_link: bool,
    last_token: u64,
    journal: Journal,
}

/// When each volume was started, received, decoded or dropped, for the timing test. Nothing is
/// kept outside a test build.
#[derive(Default)]
pub(super) struct Journal(#[cfg(test)] pub Vec<(Instant, String, &'static str)>);

impl Journal {
    fn note(&mut self, name: &str, what: &'static str) {
        #[cfg(not(test))]
        let _ = (name, what);
        #[cfg(test)]
        self.0.push((Instant::now(), name.into(), what));
    }
}

impl ArchiveLoads {
    /// Pane `view` has `id` of `site` selected. Returns whether that is a different volume than
    /// the last time; the direction of travel is taken from the two volumes' own times.
    pub(super) fn select(&mut self, view: usize, site: &str, id: &Identifier) -> bool {
        let pane = self.panes.entry(view).or_default();
        if pane.site == site && pane.at == id.name() {
            return false;
        }
        let time = id.date_time();
        let travel = match (pane.time, time) {
            (Some(from), Some(to)) if pane.site == site && to < from => Some(Travel::Earlier),
            (Some(from), Some(to)) if pane.site == site && to > from => Some(Travel::Later),
            _ => None,
        };
        *pane = Pane {
            site: site.into(),
            at: id.name().into(),
            time,
            travel,
            // Kept so that `want` can see what a playing pane had started.
            near: std::mem::take(&mut pane.near),
            ..Pane::default()
        };
        true
    }

    pub(super) fn travel(&self, view: usize) -> Option<Travel> {
        self.panes.get(&view)?.travel
    }

    /// What pane `view` needs now: its selected volume when it is `missing`, and the volumes
    /// `near` it. What this leaves nobody wanting is dropped.
    pub(super) fn want(&mut self, view: usize, missing: bool, near: Vec<String>, playing: bool) {
        let Some(pane) = self.panes.get_mut(&view) else {
            return;
        };
        let before = std::mem::replace(&mut pane.near, near);
        pane.playing = playing;
        pane.want = missing.then(|| pane.at.clone());
        if playing {
            // A loop comes round again, so a frame it had to pass over is still worth having. On
            // a slow link dropping it would start it from nothing on every lap.
            let started = before.into_iter().filter(|n| self.jobs.contains_key(n));
            let mut started: Vec<String> = started.filter(|n| !pane.near.contains(n)).collect();
            pane.near.append(&mut started);
            if !pane.near.contains(&pane.at) {
                pane.near.push(pane.at.clone());
            }
        }
        self.drop_unwanted();
    }

    /// Pane `view` is no longer looking at the archive.
    pub(super) fn release(&mut self, view: usize) {
        if self.panes.remove(&view).is_some() {
            self.drop_unwanted();
        }
    }

    /// Panes from `count` up have been closed.
    pub(super) fn keep_panes(&mut self, count: usize) {
        let before = self.panes.len();
        self.panes.retain(|view, _| *view < count);
        if self.panes.len() < before {
            self.drop_unwanted();
        }
    }

    /// The strict sets being prepared still miss `names`, and nothing else.
    pub(super) fn reserve(&mut self, names: Vec<String>) {
        if self.reserved != names {
            self.reserved = names;
            self.drop_unwanted();
        }
    }

    /// Load these behind everything else, in place of what was asked for before. None: stop.
    pub(super) fn fill(&mut self, names: Vec<(usize, String, String)>) {
        self.fill = Fill {
            of: names.len(),
            left: names,
        };
        self.drop_unwanted();
    }

    /// How many of the stretch are still to come, and of how many.
    pub(super) fn filling(&self) -> Option<(usize, usize)> {
        (!self.fill.left.is_empty()).then_some((self.fill.left.len(), self.fill.of))
    }

    /// The next of the stretch to load, when there is a slot for it. What is `held`, what failed
    /// for good and what is of a radar no longer `on` its pane is off the list.
    pub(super) fn next_of_fill(
        &mut self,
        now: Instant,
        on: impl Fn(usize, &str) -> bool,
        held: impl Fn(usize, &str) -> bool,
    ) -> Option<(usize, String)> {
        if self.fill.left.is_empty() {
            return None;
        }
        let (failures, jobs) = (&self.failures, &self.jobs);
        self.fill.left.retain(|(pane, site, name)| {
            on(*pane, site)
                && (jobs.contains_key(name)
                    || !held(*pane, name) && !failures.get(name).is_some_and(Failure::gives_up))
        });
        if self.is_full() {
            return None;
        }
        let can = |name: &str| {
            !self.jobs.contains_key(name)
                && self
                    .failures
                    .get(name)
                    .is_none_or(|f| f.left(now).is_zero())
        };
        let next = self.fill.left.iter().find(|(_, _, name)| can(name))?;
        Some((next.0, next.2.clone()))
    }

    /// Where `name` is on its way.
    pub(super) fn of(&self, name: &str) -> Loading {
        if let Some(job) = self.jobs.get(name) {
            return match job.stage {
                Stage::Receiving => Loading::Receiving,
                Stage::Decoding | Stage::Landed => Loading::Decoding,
            };
        }
        if let Some(f) = self.failures.get(name) {
            return Loading::Failed {
                gives_up: f.gives_up(),
                why: f.error.clone(),
            };
        }
        let near = |p: &Pane| p.want.as_deref() == Some(name) || p.near.iter().any(|n| n == name);
        let queued = self.panes.values().any(near)
            || self.reserved.iter().any(|n| n == name)
            || self.fill.left.iter().any(|(_, _, n)| n == name);
        if queued {
            Loading::Queued
        } else {
            Loading::No
        }
    }

    /// Bytes of one volume, as far as any has been seen.
    pub(super) fn typical_bytes(&self) -> Option<u64> {
        self.typical
    }

    pub(super) fn saw_bytes(&mut self, bytes: u64) {
        self.typical = Some(self.typical.map_or(bytes, |t| (t * 3 + bytes) / 4));
    }

    /// Forget that `names` failed, so they are tried again now.
    pub(super) fn retry(&mut self, names: &[String]) {
        self.failures.retain(|name, _| !names.contains(name));
    }

    /// The volume pane `view` is waiting for.
    pub(super) fn wanted(&self, view: usize) -> Option<&str> {
        self.panes.get(&view)?.want.as_deref()
    }

    fn selected_somewhere(&self, name: &str) -> bool {
        self.panes.values().any(|p| p.want.as_deref() == Some(name))
    }

    fn drop_unwanted(&mut self) {
        let (panes, reserved, fill) = (&self.panes, &self.reserved, &self.fill.left);
        let journal = &mut self.journal;
        self.jobs.retain(|name, job| {
            let keep = job.background
                || reserved.contains(name)
                || job.stage != Stage::Receiving
                || fill.iter().any(|(_, _, n)| n == name)
                || panes
                    .values()
                    .any(|p| p.want.as_deref() == Some(name) || p.near.contains(name));
            if !keep {
                journal.note(name, "dropped");
                job.abort.abort();
            }
            keep
        });
    }

    /// Volumes loading that no pane has selected.
    fn others(&self) -> usize {
        self.jobs
            .iter()
            .filter(|(name, job)| job.stage != Stage::Landed && !self.selected_somewhere(name))
            .count()
    }

    /// Those of [`Self::others`] still downloading.
    fn others_on_link(&self) -> usize {
        self.jobs
            .iter()
            .filter(|(name, job)| job.stage == Stage::Receiving && !self.selected_somewhere(name))
            .count()
    }

    /// What to do about the volume pane `view` has selected. After [`Ask::Start`] the caller
    /// [`begin`](Self::begin)s it.
    pub(super) fn ask(&mut self, view: usize, now: Instant) -> Ask {
        let Some(name) = self.wanted(view).map(str::to_string) else {
            return Ask::Nothing;
        };
        let pane = self.panes.get_mut(&view).expect("it wants something");
        if let Some(job) = self.jobs.get(&name) {
            pane.asked = true;
            let slow = job.stage == Stage::Receiving
                && now.saturating_duration_since(job.started) > OPEN_LINK;
            if slow && std::mem::take(&mut self.open_link) {
                // Not the link it was taken for. The selected volume gets all of it back.
                while self.give_way() {}
            }
            return Ask::Wait;
        }
        // Newly selected, it is tried at once, whatever prefetch made of it.
        if let Some(failure) = self.failures.get(&name).filter(|_| pane.asked) {
            let retry_in = failure.left(now);
            if !retry_in.is_zero() {
                let new = pane.told != failure.tries;
                pane.told = failure.tries;
                return Ask::Failed {
                    error: new.then(|| failure.error.clone()),
                    retry_in,
                };
            }
        }
        while self.others() > MAX_PREFETCH_INFLIGHT {
            if !self.give_way() {
                return Ask::Wait; // all of them decoding, which is soon over
            }
        }
        // Of what a scrub passed on a slow link, only the nearest goes on beside it.
        while !self.open_link && self.others_on_link() > 1 && self.give_way() {}
        self.panes.get_mut(&view).expect("as above").asked = true;
        Ask::Start
    }

    /// Drop the least wanted neighbour still downloading. False when there is none.
    fn give_way(&mut self) -> bool {
        let far = |name: &String| {
            if self.reserved.contains(name) {
                return 0;
            }
            let ranks = self.panes.values().filter_map(|p| {
                let at = p.near.iter().position(|n| n == name)?;
                Some(at)
            });
            ranks.min().unwrap_or(usize::MAX)
        };
        let last = self
            .jobs
            .iter()
            .filter(|(_, job)| job.stage == Stage::Receiving && !job.background)
            .filter(|(name, _)| !self.selected_somewhere(name))
            .max_by_key(|(name, _)| (far(name), *name))
            .map(|(name, _)| name.clone());
        let Some(job) = last.as_ref().and_then(|name| self.jobs.remove(name)) else {
            return false;
        };
        job.abort.abort();
        if let Some(name) = last {
            self.journal.note(&name, "dropped");
        }
        true
    }

    /// Whether prefetch has to wait: every slot is taken; or the link is not known to be an open
    /// one and carries as many as it should ([`SLOW_LINK_SLOTS`]), or a paused pane's own volume.
    /// Not while that one decodes, or a scrub over files already on disk, which has nothing to
    /// download, would never get ahead of itself.
    pub(super) fn is_full(&self) -> bool {
        self.others() >= MAX_PREFETCH_INFLIGHT
            || (!self.open_link && self.others_on_link() >= SLOW_LINK_SLOTS)
            || (!self.open_link
                && self.panes.values().filter(|p| !p.playing).any(|p| {
                    let job = p.want.as_ref().and_then(|name| self.jobs.get(name));
                    job.is_some_and(|job| job.stage == Stage::Receiving)
                }))
    }

    /// The neighbour of pane `view` to load next, when there is a slot for it. `held` says what
    /// is in the scan cache. `as_set`: nothing is shown until every pane has its scan (strict
    /// playback), so the panes' nearest neighbours take turns.
    pub(super) fn next_neighbour(
        &self,
        view: usize,
        as_set: bool,
        now: Instant,
        held: impl Fn(&str) -> bool,
    ) -> Option<String> {
        if self.is_full() || (as_set && self.another_pane_first(view, now, &held)) {
            return None;
        }
        let pane = self.panes.get(&view)?;
        pane.near
            .iter()
            .find(|name| self.can_start(pane, name, now, &held))
            .cloned()
    }

    /// Whether `name` near `pane` is still to be loaded, and may be tried now.
    fn can_start(
        &self,
        pane: &Pane,
        name: &str,
        now: Instant,
        held: impl Fn(&str) -> bool,
    ) -> bool {
        name != pane.at
            && !self.jobs.contains_key(name)
            && !held(name)
            && self
                .failures
                .get(name)
                .is_none_or(|f| f.tries < PREFETCH_TRIES && f.left(now).is_zero())
    }

    /// Whether another pane misses a nearer neighbour than pane `view` does. A strict set
    /// steps together, and the step waits for the later of them: a slot spent on one radar's scan
    /// after next, with the other radar's next one not begun, shortens nothing.
    fn another_pane_first(&self, view: usize, now: Instant, held: impl Fn(&str) -> bool) -> bool {
        let nearest = |p: &Pane| {
            p.near
                .iter()
                .position(|name| self.can_start(p, name, now, &held))
        };
        let mine = self.panes.get(&view).and_then(nearest);
        let others = self.panes.iter().filter(|(v, _)| **v != view);
        others
            .filter_map(|(_, p)| nearest(p))
            .any(|rank| mine.is_none_or(|mine| rank < mine))
    }

    /// Book a load that is starting. The caller has checked it is not [`contains_key`](Self::contains_key).
    pub(super) fn begin(
        &mut self,
        name: &str,
        background: bool,
        now: Instant,
    ) -> (u64, AbortRegistration) {
        self.last_token += 1;
        self.journal.note(name, "started");
        let (abort, registration) = AbortHandle::new_pair();
        let job = Job {
            token: self.last_token,
            stage: Stage::Receiving,
            started: now,
            since: now,
            background,
            abort,
        };
        let old = self.jobs.insert(name.into(), job);
        debug_assert!(old.is_none(), "{name} was already loading");
        (self.last_token, registration)
    }

    /// The load `token` of `name`, unless it was dropped (and perhaps begun again) meanwhile.
    fn job(&mut self, name: &str, token: u64) -> Option<&mut Job> {
        self.jobs.get_mut(name).filter(|job| job.token == token)
    }

    /// The bytes are here, `downloaded` or off the disk. Returns whether they are still wanted
    /// enough to decode.
    pub(super) fn decoding(
        &mut self,
        name: &str,
        token: u64,
        downloaded: bool,
        now: Instant,
    ) -> bool {
        let Some(job) = self.job(name, token) else {
            return false;
        };
        let quick = now.saturating_duration_since(job.started) <= OPEN_LINK;
        (job.stage, job.since) = (Stage::Decoding, now);
        self.journal.note(name, "received");
        if downloaded && quick && !OPEN_LINK.is_zero() {
            self.open_link = true;
        }
        true
    }

    /// Decoded, and on its way to the app thread. It stays booked until [`Self::received`], or it
    /// would be neither loading nor cached for a moment, and be started again.
    pub(super) fn landed(&mut self, name: &str, token: u64, now: Instant) {
        if let Some(job) = self.job(name, token) {
            (job.stage, job.since) = (Stage::Landed, now);
            self.journal.note(name, "decoded");
        }
        self.failures.remove(name);
    }

    pub(super) fn received(&mut self, name: &str, token: u64) {
        if self.job(name, token).is_some() {
            self.jobs.remove(name);
        }
    }

    pub(super) fn failed(
        &mut self,
        name: &str,
        token: u64,
        error: String,
        gone: bool,
        now: Instant,
    ) {
        if self.job(name, token).is_none() {
            return; // dropped: nobody is waiting for the answer
        }
        self.jobs.remove(name);
        let old = |f: &Failure| now.saturating_duration_since(f.at) > Duration::from_secs(900);
        self.failures.retain(|_, f| !old(f));
        let tries = self.failures.get(name).map_or(0, |f| f.tries) + 1;
        let failure = Failure {
            tries,
            at: now,
            error,
            gone,
        };
        self.failures.insert(name.into(), failure);
    }

    /// Forget the failures, so everything is tried again at once.
    pub(super) fn forgive(&mut self) {
        self.failures.clear();
    }

    /// Drop loads whose task is gone without a word: in one stage for longer than `limit`.
    pub(super) fn reap(&mut self, now: Instant, limit: Duration) {
        self.jobs.retain(|_, job| {
            let keep = now.saturating_duration_since(job.since) < limit;
            if !keep {
                job.abort.abort();
            }
            keep
        });
    }

    /// Mark `name` as owed to a tool, if it is loading. Returns whether it is.
    pub(super) fn adopt(&mut self, name: &str) -> bool {
        let job = self.jobs.get_mut(name);
        job.map(|job| job.background = true).is_some()
    }

    pub(super) fn is_loading(&self, name: &str, token: u64) -> bool {
        self.jobs.get(name).is_some_and(|job| job.token == token)
    }

    pub(super) fn contains_key(&self, name: &str) -> bool {
        self.jobs.contains_key(name)
    }

    #[cfg(test)]
    pub(super) fn take_journal(&mut self) -> Vec<(Instant, String, &'static str)> {
        std::mem::take(&mut self.journal.0)
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    /// Volumes still on the link, for the tests that count what a scrub leaves behind.
    #[cfg(test)]
    pub(super) fn receiving(&self) -> Vec<String> {
        let on_link = |(_, job): &(&String, &Job)| job.stage == Stage::Receiving;
        let mut names: Vec<String> = self
            .jobs
            .iter()
            .filter(on_link)
            .map(|(n, _)| n.clone())
            .collect();
        names.sort();
        names
    }

    /// Whether `name` is loading and has been for less than `limit`.
    pub(super) fn loading_within(&self, name: &str, now: Instant, limit: Duration) -> bool {
        let job = self.jobs.get(name);
        job.is_some_and(|job| now.saturating_duration_since(job.started) < limit)
    }
}

#[cfg(test)]
#[path = "archive_loads_tests.rs"]
mod tests;

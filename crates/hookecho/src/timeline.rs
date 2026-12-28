//! Archive timeline / playback state for one map pane.
//!
//! Unifies live and archive under a single playhead: `following` pins the head to the newest
//! volume (live), and scrubbing/stepping un-pins it to browse a fixed list of volumes for the
//! selected UTC day. The app turns the current [`Timeline::current`] identifier into a decoded
//! volume (via an LRU cache + background download); this type is pure playback bookkeeping.

use chrono::{DateTime, NaiveDate, Utc};
use wxdata::clock::Instant;
use wxdata::level2::Identifier;

/// A pane's model transport. Its leads belong to the selected model, independently of the
/// radar inventory: a model can be scrubbed even before a radar listing arrives.
pub(crate) struct ModelPlayback {
    pub active: bool,
    pub playing: bool,
    pub speed: f32,
    last_step: Instant,
}

impl Default for ModelPlayback {
    fn default() -> Self {
        Self {
            active: false,
            playing: false,
            speed: 2.0,
            last_step: Instant::now(),
        }
    }
}

impl ModelPlayback {
    pub fn activate(&mut self) {
        self.active = true;
        self.pause();
    }

    pub fn pause(&mut self) {
        self.playing = false;
        self.last_step = Instant::now();
    }

    pub fn toggle(&mut self) {
        self.playing = !self.playing;
        self.last_step = Instant::now();
    }

    /// Wait for the requested field before advancing; slow downloads must not make a loop
    /// skip every frame. One step per tick prevents catch-up bursts after backgrounding.
    pub fn tick(
        &mut self,
        lead: u16,
        range: crate::model_browser::LeadRange,
        ready: bool,
        now: Instant,
    ) -> Option<u16> {
        if !self.active || !self.playing {
            return None;
        }
        if !ready {
            self.last_step = now;
            return None;
        }
        if now.saturating_duration_since(self.last_step) < self.interval() {
            return None;
        }
        self.last_step = now;
        Some(if range.clamp(lead) >= range.max {
            range.min
        } else {
            range.neighbour(lead, true)
        })
    }

    pub fn interval(&self) -> std::time::Duration {
        frame_interval(self.speed, false)
    }
}

pub struct Timeline {
    /// Selected UTC archive day.
    pub date: NaiveDate,
    /// Volumes for the current site+date, oldest first.
    pub frames: Vec<Identifier>,
    /// Index into `frames` of the displayed volume.
    pub playhead: usize,
    /// Pinned to the newest volume (live). Cleared by scrubbing/stepping.
    pub following: bool,
    pub playing: bool,
    /// Playback rate in frames/second.
    pub speed: f32,
    pub loop_enabled: bool,
    /// How many newest frames the live loop cycles over (synced from settings each frame).
    pub live_window: usize,
    /// The (site, date) the current `frames` were listed for — detects a stale listing.
    pub frames_key: Option<(String, NaiveDate)>,
    /// A frame listing is in flight.
    pub listing: bool,
    /// After the next listing lands, snap the playhead to the frame nearest this time (event
    /// jump / archive deep-link). Cleared once applied.
    pub seek_target: Option<DateTime<Utc>>,
    /// How long a replay bundle's window is, in minutes. Set alongside `seek_target` when an
    /// event or a saved replay is opened; consumed when the listing lands, which is the first
    /// moment frame indices exist to bound.
    pub replay_span_min: u16,
    /// Playback bounds as frame indices, inclusive. `None` = play the whole listing. Any manual
    /// step or jump clears it: the user has taken the playhead back.
    pub replay: Option<(usize, usize)>,
    /// The axis is this stretch of the archive rather than a UTC day (it may cross midnight), and
    /// has no live end: an archive replay. In force only while `date` is the day it starts on, so
    /// picking another day leaves it.
    window: Option<Window>,
    /// How far from a time asked for a scan may be and still stand for it. `None`: any distance.
    pub reach: Option<chrono::Duration>,
    /// The time last asked for had no scan within `reach`: the playhead it left, and that time.
    /// Nothing is shown there, rather than a scan of some other time. Moving the playhead ends it.
    unreached: Option<(usize, DateTime<Utc>)>,
    /// Forecast hours appended after the newest observed frame (HRRR "future radar" scrub tail).
    pub forecast_hours: u8,
    last_advance: Option<Instant>,
    /// Visits to the shown tilt in the frame at the playhead, when there is more than one: SAILS
    /// and MRLE revisit the lowest tilt partway through a volume (`level2::moment_visits`). Set
    /// by the app each frame from the loaded volume; 0 when there is nothing to step through.
    pub visits: usize,
    /// The visit shown, as `(playhead, visit index)`. Only the frame it names: any other move of
    /// the playhead (live arrival, a jump, the scrubber) leaves the newest visit showing.
    visit: Option<(usize, usize)>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            date: chrono::Utc::now().date_naive(),
            frames: Vec::new(),
            playhead: 0,
            following: true,
            playing: false,
            speed: 4.0,
            loop_enabled: true,
            live_window: 10,
            frames_key: None,
            listing: false,
            seek_target: None,
            replay_span_min: 0,
            replay: None,
            window: None,
            reach: None,
            unreached: None,
            forecast_hours: 6,
            last_advance: None,
            visits: 0,
            visit: None,
        }
    }
}

/// See [`Timeline::window`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Window {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    /// The whole listing of it has arrived; otherwise what is there came from this device.
    pub whole: bool,
}

impl Timeline {
    /// Show the archive from `from` to `to`, at the scan nearest `at`. The frames come with the
    /// next listing.
    pub fn open_window(&mut self, from: DateTime<Utc>, to: DateTime<Utc>, at: DateTime<Utc>) {
        self.close_window();
        self.window = Some(Window {
            from,
            to,
            whole: false,
        });
        self.date = from.date_naive();
        self.frames.clear();
        self.frames_key = None;
        self.listing = false;
        self.playhead = 0;
        self.following = false;
        self.playing = false;
        self.replay = None;
        self.replay_span_min = 0;
        self.seek_target = Some(at);
    }

    pub fn window(&self) -> Option<Window> {
        self.window.filter(|w| w.from.date_naive() == self.date)
    }

    /// The whole listing of the window is in.
    pub fn window_listed(&mut self, whole: bool) {
        if let Some(w) = &mut self.window {
            w.whole = whole;
        }
    }

    fn close_window(&mut self) {
        self.window = None;
        self.unreached = None;
    }

    /// Whether `target` is on this axis, once it is listed.
    pub fn covers(&self, target: DateTime<Utc>) -> bool {
        match self.window() {
            Some(w) => w.from <= target && target <= w.to,
            None => self.date == target.date_naive(),
        }
    }

    /// Whether showing observed frame `i` is showing the newest there is.
    pub fn is_live_edge(&self, i: usize) -> bool {
        i + 1 == self.frames.len() && self.window().is_none()
    }

    /// The time asked for that nothing here is near enough to.
    pub fn unreached(&self) -> Option<DateTime<Utc>> {
        let (at, target) = self.unreached?;
        (at == self.playhead).then_some(target)
    }

    /// The frame nearest `target`, if it is within `reach` of it.
    pub(crate) fn frame_for(&self, target: DateTime<Utc>) -> Option<usize> {
        self.nearest_frame(target)
            .filter(|&i| self.within_reach(i, target))
    }

    fn within_reach(&self, i: usize, target: DateTime<Utc>) -> bool {
        let time = self.frames.get(i).and_then(|id| id.date_time());
        self.reach
            .zip(time)
            .is_none_or(|(reach, t)| (t - target).abs() <= reach)
    }

    /// Put the playhead at the frame nearest `target`, which is `i`.
    fn land(&mut self, i: usize, target: DateTime<Utc>) {
        self.playhead = i;
        self.unreached = (!self.within_reach(i, target)).then_some((i, target));
    }

    /// Which visit to the shown tilt is on screen (index into the frame's visits, oldest first),
    /// or `None` for the newest, which is what a frame shows unless stepped back into (1010.md
    /// V6).
    pub fn visit(&self) -> Option<usize> {
        let (at, i) = self.visit?;
        (at == self.playhead && self.visits > 1 && i + 1 < self.visits).then_some(i)
    }

    /// Show visit `i` to the tilt within the frame at the playhead.
    pub(crate) fn show_visit(&mut self, i: usize) {
        self.visit = Some((self.playhead, i));
    }

    /// The visit on screen as an index, the newest when [`Self::visit`] is `None`.
    fn visit_index(&self) -> usize {
        self.visit().unwrap_or(self.visits.saturating_sub(1))
    }

    /// One step through the visits inside the frame at the playhead, if there is one to take in
    /// that direction. Otherwise the caller moves the playhead.
    fn step_visit(&mut self, forward: bool) -> bool {
        if self.visits < 2 {
            return false;
        }
        let i = self.visit_index();
        let next = if forward {
            (i + 1 < self.visits).then(|| i + 1)
        } else {
            i.checked_sub(1)
        };
        match next {
            Some(n) => {
                self.visit = Some((self.playhead, n));
                true
            }
            None => false,
        }
    }

    /// After the playhead moved forward a frame: start that frame at its first visit, since the
    /// one before it ended at its newest. (A frame without repeat visits ignores this.)
    fn enter_first_visit(&mut self) {
        self.visit = Some((self.playhead, 0));
        self.visits = 0;
    }

    /// The identifier of the volume at the playhead, if any (`None` in the forecast tail).
    pub fn current(&self) -> Option<&Identifier> {
        if self.unreached().is_some() {
            return None;
        }
        self.frames.get(self.playhead)
    }

    /// A background download only gets to replace the displayed scan if its request still
    /// belongs to this cursor. Late results remain useful to the cache, but not to the map.
    pub fn accepts_fetched_volume(&self, name: &str, live_poll: bool) -> bool {
        if live_poll {
            self.following
        } else {
            self.current().is_some_and(|id| id.name() == name)
        }
    }

    /// The newest known frame, regardless of where the playhead is — the site's own production
    /// cadence, not whatever a rolling live loop happens to be animating right now. [`current`]
    /// answers "what is on screen"; this answers "is the feed itself keeping up."
    ///
    /// [`current`]: Self::current
    pub fn newest(&self) -> Option<&Identifier> {
        self.frames.last()
    }

    /// Total scrub slots: observed frames plus the forecast tail (only when frames exist).
    pub fn slot_count(&self) -> usize {
        if self.frames.is_empty() {
            0
        } else if self.window().is_some() {
            self.frames.len()
        } else {
            self.frames.len() + self.forecast_hours as usize
        }
    }

    /// If the playhead is in the forecast tail, the forecast hour (1..=forecast_hours), else None.
    pub fn forecast_hour(&self) -> Option<u8> {
        if !self.frames.is_empty() && self.playhead >= self.frames.len() {
            Some((self.playhead - self.frames.len() + 1) as u8)
        } else {
            None
        }
    }

    /// Whether the playhead is on (or past) the newest frame.
    pub fn at_head(&self) -> bool {
        self.frames.is_empty() || self.playhead + 1 >= self.frames.len()
    }

    /// Install a fresh frame listing; keeps the playhead at the head while following, else
    /// clamps it into range (so appended live frames don't move a scrubbed view). A listing for
    /// a different site never keeps the old index.
    pub fn set_frames(&mut self, frames: Vec<Identifier>, key: (String, NaiveDate)) {
        // A listing for a different site is a different axis: index N of one radar's day is not
        // the same moment as index N of another's. Carrying the playhead index across a site
        // switch is what drops a live loop hours into the archive — the loop window is a dozen
        // frames, a full day is hundreds, so index 8 lands just after 00Z instead of at the head.
        let switched_site = self.frames_key.as_ref().is_some_and(|(s, _)| *s != key.0);
        self.frames = frames;
        self.frames_key = Some(key);
        self.listing = false;
        // A pending event/deep-link seek wins: snap to the nearest frame by time. The target is
        // only consumed once a listing actually has a frame to land on — the first listing after
        // a site switch can arrive empty, and taking the seek there dropped it on the floor and
        // left the pane parked at the end of the day.
        if let Some(target) = self.seek_target {
            if let Some(i) = self.nearest_frame(target) {
                self.seek_target = None;
                self.land(i, target);
                self.following = false;
                // A replay bundle brackets the event rather than starting on it: the minutes
                // before are how you see the storm become the thing worth replaying.
                let span = std::mem::take(&mut self.replay_span_min);
                if span > 0 {
                    let half = chrono::Duration::minutes(span as i64 / 2);
                    let from = self.nearest_frame(target - half).unwrap_or(0);
                    let to = self
                        .nearest_frame(target + half)
                        .unwrap_or(self.frames.len().saturating_sub(1));
                    let (from, to) = (from.min(to), to.max(from));
                    // A window that collapsed onto one frame is not a replay: a listing that
                    // thin would loop the same volume forever, which reads as a frozen app.
                    if to > from {
                        self.replay = Some((from, to));
                        self.playhead = from;
                        self.playing = true;
                        self.loop_enabled = true;
                    }
                }
                return;
            }
        }
        // A listing for another site or day is a different axis; the old bounds mean nothing on it.
        if switched_site {
            self.replay = None;
        }
        // While live-looping, a fresh listing must not yank the playhead to the head — the loop
        // owns the playhead. Only clamp it back into range if it now points past the end.
        if self.following && self.playing && !switched_site && !self.frames.is_empty() {
            self.playhead = self.playhead.min(self.frames.len() - 1);
        } else if self.following || self.playhead >= self.frames.len() {
            self.playhead = self.frames.len().saturating_sub(1);
        }
        self.pin_to_live_window();
    }

    /// Pull the playhead back inside the live window when a fresh listing is installed.
    ///
    /// `following` means "showing live": the newest volume, or — while looping — one of the
    /// newest `live_window`. A listing replaces the whole axis under the playhead, and nothing
    /// used to check the index still meant anything afterwards: a day listing that arrives
    /// hundreds of frames long, or a window shrunk in settings, left the LIVE badge lit over a
    /// volume hours old. Deliberately not applied to `append_head`/`tick` — a head arriving
    /// mid-loop slides the window on the next wrap, which is what
    /// `appended_head_slides_the_window` pins down.
    fn pin_to_live_window(&mut self) {
        if !self.following || self.frames.is_empty() {
            return;
        }
        let oldest_live = self.frames.len().saturating_sub(self.live_window.max(1));
        self.playhead = self.playhead.clamp(oldest_live, self.frames.len() - 1);
    }

    /// Append a newly-arrived live head frame (keeps the loop window sliding forward). The
    /// playhead is left where it is; the window is relative to `frames.len()`.
    pub fn append_head(&mut self, id: Identifier) {
        self.frames.push(id);
    }

    /// True when the play button is running a rolling live loop (pinned to head, playing, and the
    /// playhead is somewhere behind the newest frame).
    pub fn live_looping(&self) -> bool {
        self.following && self.playing && !self.at_head()
    }

    /// Play/pause toggle. Starting at the live head begins a rolling loop over the newest
    /// `live_window` frames while staying pinned to live; starting on an archive day replays from
    /// the first frame.
    pub fn toggle_play(&mut self) {
        self.playing = !self.playing;
        if self.playing && self.at_head() && !self.frames.is_empty() {
            if self.following {
                // Live: loop the tail window, stay pinned so new volumes keep arriving.
                self.playhead = self.frames.len().saturating_sub(self.live_window.max(1));
            } else {
                self.playhead = 0; // archive: replay from the start
            }
        }
    }

    /// Whether the next forward step stays in this frame, on a later visit to the shown tilt.
    pub(crate) fn visit_pending(&self) -> bool {
        self.visits > 1 && self.visit_index() + 1 < self.visits
    }

    /// Index of the frame whose time is closest to `target`.
    pub(crate) fn nearest_frame(&self, target: DateTime<Utc>) -> Option<usize> {
        let available: Vec<_> = self
            .frames
            .iter()
            .enumerate()
            .filter_map(|(index, id)| {
                id.date_time()
                    .map(|valid| (index, wxdata::time_align::FrameTime { valid, run: None }))
            })
            .collect();
        let frames: Vec<_> = available.iter().map(|(_, time)| *time).collect();
        let selected = wxdata::time_align::select(
            &frames,
            target,
            wxdata::time_align::TimePolicy::Nearest,
            None,
            wxdata::field::ValueKind::Scalar,
        )?
        .single_index()?;
        Some(available[selected].0)
    }

    /// Align this pane's archive cursor to the nearest volume from `site`. When its site or UTC
    /// day differs, discard the old axis and defer the seek until that listing arrives. Returns
    /// whether the old axis was discarded, so the caller can clear its displayed radar volume.
    pub fn seek_to_valid_time(&mut self, site: &str, target: DateTime<Utc>) -> bool {
        let date = target.date_naive();
        let stale_axis = !self.covers(target)
            || self
                .frames_key
                .as_ref()
                .is_some_and(|(s, d)| s != site || *d != self.date)
            || (self.frames_key.is_none() && !self.frames.is_empty());
        self.following = false;
        self.playing = false;
        self.replay = None;
        if !self.covers(target) {
            self.close_window();
            self.date = date;
        }
        if stale_axis {
            self.frames.clear();
            self.frames_key = None;
            self.playhead = 0;
            self.listing = false;
        }
        if self.frames.is_empty() {
            self.seek_target = Some(target);
        } else if let Some(index) = self.nearest_frame(target) {
            self.land(index, target);
            self.seek_target = None;
        }
        stale_axis
    }

    /// Return to a live listing for the given UTC day, cancelling any deferred archive seek.
    /// Returns whether the old day's frame axis was discarded.
    pub fn follow_day(&mut self, date: NaiveDate) -> bool {
        let stale_axis = self.date != date || self.window().is_some();
        self.close_window();
        if stale_axis {
            self.frames.clear();
            self.frames_key = None;
            self.listing = false;
        }
        self.date = date;
        self.go_head();
        stale_axis
    }

    /// Jump straight to the volume nearest `hour:minute` UTC on the currently-selected day.
    ///
    /// Unlike `seek_target` (which waits for the *next* listing to land, for a day that has not
    /// been fetched yet), this acts on `frames` immediately — the picker that calls it only shows
    /// once a day is already listed, so there is nothing to wait for. Silently does nothing for
    /// an out-of-range `hour`/`minute` or an empty listing, rather than fail a mistyped value.
    pub fn seek_to_time_of_day(&mut self, hour: u32, minute: u32) {
        let Some(target) = self.date.and_hms_opt(hour, minute, 0).map(|t| t.and_utc()) else {
            return;
        };
        let Some(i) = self.nearest_frame(target) else {
            return;
        };
        self.playing = false;
        self.replay = None;
        self.playhead = i;
        self.following = self.is_live_edge(i);
    }

    /// Jump forward/backward by about `minutes` of archive time from the playhead's own frame —
    /// the coarse counterpart to `step`'s one-frame-at-a-time, for closing distance across a whole
    /// day quickly. Landing is by nearest frame, same as `seek_to_time_of_day`, so it lands close
    /// to a clean value regardless of the site's actual volume cadence.
    ///
    /// Confined to the day already listed, same as `step`: a request that would cross into the
    /// day before or after just clamps to that end of `frames` rather than reaching for a listing
    /// this call has no way to wait for.
    pub fn step_time(&mut self, minutes: i64) {
        let Some(cur) = self.current().and_then(|id| id.date_time()) else {
            return;
        };
        let target = cur + chrono::Duration::minutes(minutes);
        let Some(i) = self.nearest_frame(target) else {
            return;
        };
        self.playing = false;
        self.replay = None;
        self.playhead = i;
        self.following = self.is_live_edge(i);
    }

    /// Step `delta` slots (observed frames + forecast tail), un-pinning and pausing playback.
    pub fn step(&mut self, delta: i32) {
        self.playing = false;
        self.replay = None;
        let n = self.slot_count() as i32;
        if n == 0 {
            return;
        }
        // One frame at a time steps through a SAILS volume's visits to the shown tilt first, in
        // the order they were scanned (1010.md V6). A bigger jump moves frames.
        if delta.abs() == 1 && self.step_visit(delta > 0) {
            self.following = false;
            return;
        }
        let was = self.playhead;
        self.playhead = (self.playhead as i32 + delta).clamp(0, n - 1) as usize;
        if delta == 1 && self.playhead != was {
            self.enter_first_visit();
        }
        // Re-pin to live only when back on the newest visit of the last observed frame (not in
        // the forecast tail).
        self.following = self.is_live_edge(self.playhead) && self.visit().is_none();
    }

    /// Jump to the newest frame and re-pin to live.
    pub fn go_head(&mut self) {
        self.replay = None;
        self.seek_target = None;
        self.replay_span_min = 0;
        self.following = true;
        self.playing = false;
        self.playhead = self.frames.len().saturating_sub(1);
    }

    /// Jump to the oldest frame.
    pub fn go_begin(&mut self) {
        self.following = false;
        self.playing = false;
        self.playhead = 0;
    }

    /// Park on observed frame `i`, at its newest visit: what a loop export captures, one picture a
    /// volume however often that volume returned to the shown tilt.
    pub(crate) fn park_on(&mut self, i: usize) {
        self.following = false;
        self.playing = false;
        self.replay = None;
        self.playhead = i;
        self.visit = None;
    }

    /// How long until the next playback frame is due, or `None` when not playing. The UI turns
    /// this into a repaint deadline — without it, playback advances only as fast as frames
    /// happen to be drawn, which the idle heartbeat caps at 4/s on Android and 10/s on desktop
    /// no matter what speed the user picked.
    pub fn time_to_next_frame(&self) -> Option<std::time::Duration> {
        if !self.playing || self.frames.is_empty() {
            return None;
        }
        let interval = self.frame_interval();
        Some(match self.last_advance {
            Some(t) => interval.saturating_sub(t.elapsed()),
            None => std::time::Duration::ZERO,
        })
    }

    fn frame_interval(&self) -> std::time::Duration {
        frame_interval(self.speed, crate::ui::motion::degraded())
    }

    /// Advance playback if a frame interval has elapsed. Returns true if the playhead moved.
    pub fn tick(&mut self) -> bool {
        if !self.playing || self.frames.is_empty() {
            return false;
        }
        let interval = self.frame_interval();
        if self.last_advance.is_some_and(|t| t.elapsed() < interval) {
            return false;
        }
        self.last_advance = Some(Instant::now());
        // A SAILS volume plays each visit to the shown tilt before the next volume (1010.md V6).
        if self.step_visit(true) {
            return true;
        }
        // A replay bundle owns the playhead: it wraps inside its own window, live or not.
        if let Some((from, to)) = self.replay {
            let to = to.min(self.frames.len().saturating_sub(1));
            self.playhead = if self.playhead >= to {
                from.min(to)
            } else {
                self.playhead + 1
            };
            self.enter_first_visit();
            return true;
        }
        if self.playhead + 1 < self.frames.len() {
            self.playhead += 1;
            self.enter_first_visit();
            // Archive play re-pins to live at the head; a live loop stays pinned throughout.
            if !self.following {
                self.following = self.playhead + 1 >= self.frames.len();
            }
        } else if self.loop_enabled {
            // Wrap: a live loop jumps back to the window start and keeps following; an archive
            // loop restarts from the beginning, un-pinned.
            if self.following {
                self.playhead = self.frames.len().saturating_sub(self.live_window.max(1));
            } else {
                self.playhead = 0;
            }
            self.enter_first_visit();
        } else {
            self.playing = false;
        }
        true
    }
}

fn frame_interval(speed: f32, degraded: bool) -> std::time::Duration {
    let speed = if degraded { speed.min(8.0) } else { speed };
    std::time::Duration::from_secs_f32((1.0 / speed).clamp(0.05, 10.0))
}

#[cfg(test)]
mod visit_tests {
    use super::Timeline;

    fn timeline(frames: usize) -> Timeline {
        Timeline {
            frames: (0..frames)
                .map(|i| wxdata::level2::Identifier::new(format!("KTLX20240101_00{i:02}00_V06")))
                .collect(),
            playhead: 0,
            following: false,
            ..Timeline::default()
        }
    }

    /// A SAILS volume with three visits to the shown tilt steps through them in time order, then
    /// moves on to the next volume at its first visit; stepping back retraces it.
    #[test]
    fn stepping_walks_each_visit_then_the_next_volume() {
        let mut t = timeline(3);
        t.visits = 3;
        assert_eq!(t.visit(), None, "a frame opens on its newest visit");
        t.step(-1);
        assert_eq!((t.playhead, t.visit()), (0, Some(1)));
        t.step(-1);
        assert_eq!((t.playhead, t.visit()), (0, Some(0)));
        t.step(-1);
        assert_eq!(
            (t.playhead, t.visit()),
            (0, Some(0)),
            "nothing before the first"
        );
        t.step(1);
        t.step(1);
        assert_eq!((t.playhead, t.visit()), (0, None), "back to the newest");
        t.step(1);
        assert_eq!(t.playhead, 1);
        t.visits = 2; // the app reads the new volume's visits
        assert_eq!(
            t.visit(),
            Some(0),
            "the next volume starts at its first visit"
        );
        t.step(1);
        assert_eq!((t.playhead, t.visit()), (1, None));
    }

    /// Strict playback asks whether a step stays within the scan on screen.
    #[test]
    fn a_pending_visit_is_a_step_inside_the_frame() {
        let mut t = timeline(2);
        assert!(!t.visit_pending());
        t.visits = 3;
        assert!(!t.visit_pending(), "on the newest visit already");
        t.step(-1);
        assert!(t.visit_pending());
        t.step(1);
        assert!(!t.visit_pending());
    }

    /// Without repeat visits, steps move frames exactly as before.
    #[test]
    fn a_volume_without_repeats_steps_frames() {
        let mut t = timeline(3);
        t.step(1);
        assert_eq!(t.playhead, 1);
        t.step(-1);
        assert_eq!(t.playhead, 0);
        // A jump to another frame never carries a visit with it.
        t.visits = 3;
        t.step(-1);
        assert_eq!(t.visit(), Some(1));
        t.playhead = 2;
        assert_eq!(t.visit(), None);
    }

    /// Playback plays every visit, then the next volume's first.
    #[test]
    fn playback_plays_each_visit() {
        let mut t = timeline(2);
        t.visits = 2;
        t.step(-1);
        assert_eq!(t.visit(), Some(0));
        t.playing = true;
        assert!(t.tick());
        assert_eq!((t.playhead, t.visit()), (0, None));
        t.last_advance = None;
        assert!(t.tick());
        assert_eq!(t.playhead, 1);
        t.visits = 2;
        assert_eq!(t.visit(), Some(0));
    }
}

#[cfg(test)]
mod tests {
    /// A replay over midnight UTC is one axis with no live end; a time no scan is near enough to
    /// shows nothing and is remembered; another day leaves it.
    #[test]
    fn a_window_of_the_archive_crosses_midnight_and_never_goes_live() {
        let t = |s: &str| s.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        let id = |n: &str| super::Identifier::new(format!("KTLX{n}_V06.gz"));
        let mut tl = super::Timeline::default();
        let (from, to) = (t("2013-05-31T23:40:00Z"), t("2013-06-01T00:20:00Z"));
        tl.open_window(from, to, t("2013-06-01T00:02:00Z"));
        tl.reach = Some(chrono::Duration::minutes(3));
        let key = ("KTLX".to_string(), from.date_naive());
        assert_eq!(tl.date, key.1);
        tl.set_frames(
            vec![
                id("20130531_235830"),
                id("20130601_000301"),
                id("20130601_001500"),
            ],
            key,
        );
        assert_eq!(tl.playhead, 1);
        assert_eq!(tl.slot_count(), 3, "no forecast after an old storm");
        tl.step(1);
        assert!(
            tl.playhead == 2 && !tl.following,
            "the last scan is not the live one"
        );

        // The other radar's scan at a time this one has a hole.
        let hole = t("2013-06-01T00:09:00Z");
        assert!(!tl.seek_to_valid_time("KTLX", hole), "the same axis");
        assert!(tl.current().is_none() && tl.unreached() == Some(hole));
        assert_eq!(tl.frame_for(hole), None);
        tl.step(-1);
        assert!(tl.current().is_some() && tl.unreached().is_none());

        assert!(tl.seek_to_valid_time("KTLX", t("2013-06-01T12:00:00Z")));
        assert!(tl.window().is_none() && tl.frames.is_empty());
        assert_eq!(tl.date, t("2013-06-01T12:00:00Z").date_naive());
    }

    #[test]
    fn model_timeline_playback_holds_loading_steps_native_leads_and_wraps() {
        use crate::model_browser::BModel;
        let mut playback = super::ModelPlayback::default();
        playback.activate();
        playback.toggle();
        let start = playback.last_step;
        let range = BModel::Nam.leads();
        let later = start + std::time::Duration::from_secs(2);
        assert_eq!(playback.tick(36 * 60, range, false, later), None);
        assert_eq!(
            playback.tick(36 * 60, range, true, later),
            None,
            "loading resets the deadline"
        );
        let next = later + playback.interval();
        assert_eq!(playback.tick(36 * 60, range, true, next), Some(39 * 60));
        let next = next + playback.interval();
        assert_eq!(playback.tick(range.max, range, true, next), Some(range.min));
        playback.pause();
        assert_eq!(
            playback.tick(0, range, true, next + playback.interval()),
            None
        );
        playback.activate();
        assert!(
            !playback.playing,
            "a model or run change pauses the previous loop"
        );
        let sub = BModel::Hrrr15.leads();
        playback.toggle();
        let next = playback.last_step + playback.interval();
        assert_eq!(playback.tick(60, sub, true, next), Some(75));
    }

    use super::*;

    // `Identifier` has no cheap public constructor, so the populated-frame paths are exercised
    // by the app integration; here we lock the empty-list safety and the index arithmetic that
    // `step`/`tick` rely on.
    #[test]
    fn no_repaint_deadline_when_not_playing() {
        let mut t = Timeline::default();
        assert!(t.time_to_next_frame().is_none(), "idle asks for nothing");
        // Still nothing to pace with an empty frame list, even once "playing".
        t.playing = true;
        assert!(t.time_to_next_frame().is_none());
    }

    #[test]
    fn visual_guard_caps_playback_at_eight_fps() {
        assert_eq!(super::frame_interval(16.0, true).as_millis(), 125);
        assert!(super::frame_interval(16.0, false).as_millis() < 125);
        assert_eq!(super::frame_interval(4.0, true).as_millis(), 250);
    }

    /// A day of volumes for `site`, one every five minutes from 00Z.
    fn day(site: &str, n: usize) -> Vec<Identifier> {
        (0..n)
            .map(|i| {
                let (h, m) = (i * 5 / 60, i * 5 % 60);
                Identifier::new(format!("{site}20260819_{h:02}{m:02}00_V06"))
            })
            .collect()
    }

    #[test]
    fn linked_archive_seek_uses_nearest_time_and_relists_on_day_change() {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 8, 19).unwrap();
        let mut timeline = Timeline {
            date,
            ..Default::default()
        };
        timeline.set_frames(day("KDMX", 5), ("KDMX".into(), date));
        let at_12 = date.and_hms_opt(0, 12, 0).unwrap().and_utc();
        assert!(!timeline.seek_to_valid_time("KDMX", at_12));
        assert_eq!(
            timeline.current().and_then(Identifier::date_time),
            Some(date.and_hms_opt(0, 10, 0).unwrap().and_utc())
        );
        assert!(!timeline.following);
        assert!(!timeline.playing);

        let next_day = date.succ_opt().unwrap();
        let target = next_day.and_hms_opt(0, 5, 0).unwrap().and_utc();
        assert!(timeline.seek_to_valid_time("KDMX", target));
        assert!(timeline.frames.is_empty());
        assert_eq!(timeline.seek_target, Some(target));
        assert!(
            !timeline.seek_to_valid_time("KDMX", target),
            "one relist per axis"
        );
        let frames = vec![Identifier::new("KDMX20260820_000500_V06".into())];
        timeline.set_frames(frames, ("KDMX".into(), next_day));
        assert_eq!(
            timeline.current().and_then(Identifier::date_time),
            Some(target)
        );
        assert_eq!(timeline.seek_target, None);

        timeline.seek_target = Some(target);
        assert!(timeline.follow_day(date));
        assert!(timeline.following);
        assert!(timeline.frames.is_empty());
        assert_eq!(timeline.seek_target, None, "Live cancels the archive seek");
    }

    #[test]
    fn linked_sites_choose_by_valid_time_and_reject_late_downloads() {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 8, 19).unwrap();
        let mut timeline = Timeline {
            date,
            ..Default::default()
        };
        timeline.set_frames(
            [3, 13, 23]
                .into_iter()
                .map(|minute| Identifier::new(format!("KDMX20260819_00{minute:02}00_V06")))
                .collect(),
            ("KDMX".into(), date),
        );
        let target = date.and_hms_opt(0, 10, 0).unwrap().and_utc();
        assert!(!timeline.seek_to_valid_time("KDMX", target));
        assert_eq!(
            timeline.current().and_then(Identifier::date_time),
            Some(date.and_hms_opt(0, 13, 0).unwrap().and_utc()),
            "choose by valid time rather than copying another pane's index"
        );
        let selected = timeline.current().unwrap().name().to_owned();
        assert!(timeline.accepts_fetched_volume(&selected, false));
        assert!(!timeline.accepts_fetched_volume("KDMX20260819_000300_V06", false));
        assert!(!timeline.accepts_fetched_volume(&selected, true));
        timeline.go_head();
        assert!(timeline.accepts_fetched_volume(&selected, true));
    }

    #[test]
    fn switching_sites_mid_loop_does_not_land_in_the_small_hours() {
        let mut t = Timeline::default();
        let today = t.date;
        // A live loop over the newest dozen frames of one radar's day.
        t.set_frames(day("KTLX", 280), ("KTLX".into(), today));
        t.toggle_play();
        assert!(t.live_looping(), "looping the tail of KTLX");
        let looped_at = t.playhead;
        assert!(looped_at > 12, "loop starts near the head, not the start");

        // The same index in another radar's listing is a different moment entirely.
        t.set_frames(day("KFWS", 24), ("KFWS".into(), today));
        assert_eq!(
            t.playhead, 23,
            "new site starts at its head, not index {looped_at}"
        );
        assert!(t.following);
    }

    #[test]
    fn a_scrubbed_pane_keeps_its_time_across_a_site_switch() {
        let mut t = Timeline::default();
        let today = t.date;
        t.set_frames(day("KTLX", 280), ("KTLX".into(), today));
        t.step(-100); // scrub back; un-pins from live
        assert!(!t.following);
        let want = t.current().unwrap().date_time().unwrap();

        // The app clears the old site's frames and hands the time over as a seek target.
        t.seek_target = Some(want);
        t.frames.clear();
        t.playhead = 0;
        t.set_frames(day("KFWS", 280), ("KFWS".into(), today));
        assert_eq!(t.current().unwrap().date_time(), Some(want));
    }

    #[test]
    fn live_never_installs_a_listing_older_than_the_loop_window() {
        let mut t = Timeline::default();
        let today = t.date;
        t.set_frames(day("KFTG", 24), ("KFTG".into(), today));
        t.live_window = 10;
        t.playing = true;
        t.playhead = 2; // looping near the start of a short listing

        // The day's full listing lands: the same index is now the small hours of the morning.
        t.set_frames(day("KFTG", 280), ("KFTG".into(), today));
        assert!(
            t.playhead >= 270,
            "LIVE must land inside the live window, got {}",
            t.playhead
        );

        // A scrubbed timeline is not pinned and keeps the frame the user chose.
        t.following = false;
        t.playhead = 2;
        t.set_frames(day("KFTG", 280), ("KFTG".into(), today));
        assert_eq!(t.playhead, 2, "archive scrubbing is untouched");
    }

    #[test]
    fn empty_timeline_is_safe() {
        let mut t = Timeline::default();
        assert!(t.at_head());
        t.step(3);
        assert_eq!(t.playhead, 0);
        t.go_head();
        assert_eq!(t.playhead, 0);
        assert!(!t.tick(), "no playback without frames");
    }

    #[test]
    fn playhead_math_clamps_and_loops() {
        let n = 5usize;
        let clamp = |p: i32| p.clamp(0, n as i32 - 1) as usize;
        assert_eq!(clamp(-2), 0);
        assert_eq!(clamp(9), 4);
        let next = |p: usize| if p + 1 < n { p + 1 } else { 0 };
        assert_eq!(next(4), 0);
        assert_eq!(next(2), 3);
    }

    /// Build a timeline with `n` valid archive frames (names parse to real times).
    fn with_frames(n: usize) -> Timeline {
        Timeline {
            frames: (0..n)
                .map(|i| Identifier::new(format!("KTLX20130520_{:02}{:02}00_V06", i / 60, i % 60)))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn toggle_play_at_live_head_starts_rolling_loop() {
        let mut t = with_frames(15);
        t.live_window = 10;
        t.following = true;
        t.playhead = 14; // at head
        t.toggle_play();
        assert!(t.playing);
        assert!(t.following, "live loop stays pinned to the head");
        assert_eq!(t.playhead, 5, "loop starts at len - window");
    }

    #[test]
    fn live_loop_wraps_to_window_start_and_keeps_following() {
        let mut t = with_frames(15);
        t.live_window = 10;
        t.following = true;
        t.playing = true;
        t.playhead = 14; // last frame → tick wraps
        assert!(t.tick(), "first tick fires immediately");
        assert_eq!(t.playhead, 5, "wrap to len - window");
        assert!(t.following, "still live");
    }

    #[test]
    fn archive_loop_wraps_to_zero_unpinned() {
        let mut t = with_frames(5);
        t.following = false;
        t.playing = true;
        t.playhead = 4;
        assert!(t.tick());
        assert_eq!(t.playhead, 0, "archive loop restarts from the beginning");
        assert!(!t.following);
    }

    #[test]
    fn appended_head_slides_the_window() {
        let mut t = with_frames(12);
        t.live_window = 10;
        t.following = true;
        t.playing = true;
        t.playhead = 2; // mid-window
        let before = t.frames.len();
        t.append_head(Identifier::new("KTLX20130520_0012_00_V06".to_string()));
        assert_eq!(t.frames.len(), before + 1, "head appended");
        assert_eq!(
            t.playhead, 2,
            "playhead unmoved; window slides on next wrap"
        );
        assert!(t.live_looping());
    }

    #[test]
    fn a_seek_survives_a_listing_it_cannot_land_on() {
        let mut t = Timeline::default();
        let day_frames = day("KTLX", 288);
        let target = day_frames[144].date_time().expect("frame time parses");
        t.seek_target = Some(target);
        t.replay_span_min = 60;
        // The first listing after a site switch can arrive empty; the seek must outlive it.
        t.set_frames(Vec::new(), ("KTLX".into(), t.date));
        assert_eq!(t.seek_target, Some(target));
        assert_eq!(t.replay_span_min, 60);

        t.set_frames(day_frames, ("KTLX".into(), t.date));
        assert_eq!(t.seek_target, None);
        assert_eq!(t.replay, Some((138, 150)));
    }

    #[test]
    fn a_listing_too_thin_to_bracket_does_not_loop_one_frame_forever() {
        let mut t = Timeline::default();
        let frames = day("KTLX", 1);
        let target = frames[0].date_time().expect("frame time parses");
        t.seek_target = Some(target);
        t.replay_span_min = 60;
        t.set_frames(frames, ("KTLX".into(), t.date));
        // A single-volume listing: both ends of the window land on it. Seek there, but do not
        // call it a replay.
        assert_eq!(t.replay, None);
        assert!(!t.playing);
    }

    #[test]
    fn a_replay_bundle_brackets_its_event_and_loops_inside_the_window() {
        let mut t = Timeline::default();
        let day_frames = day("KTLX", 288); // 24 h at 5-minute volumes
        let target = day_frames[144].date_time().expect("frame time parses"); // 12:00Z
        t.seek_target = Some(target);
        t.replay_span_min = 60;
        t.set_frames(day_frames, ("KTLX".into(), t.date));

        // Half an hour either side of noon, at 5-minute frames: 6 frames back, 6 forward.
        assert_eq!(t.replay, Some((138, 150)));
        assert_eq!(t.playhead, 138, "starts before the event, not on it");
        assert!(t.playing && t.loop_enabled);

        // Playback wraps at the end of the window instead of running on into the afternoon.
        t.playhead = 150;
        t.last_advance = None;
        assert!(t.tick());
        assert_eq!(t.playhead, 138);

        // Taking the playhead back by hand ends the bundle.
        t.step(1);
        assert_eq!(t.replay, None);
    }

    #[test]
    fn seek_to_time_of_day_lands_on_the_nearest_frame_and_unpins_from_live() {
        let mut t = Timeline::default();
        // `day()` always stamps 2026-08-19 into its identifiers regardless of `t.date` (its
        // callers only ever check playhead/index arithmetic, not the wall-clock date) — this
        // test is the first to seek by time of day, which needs `t.date` to actually agree with
        // the frames' own embedded dates, or every frame looks equally far from the target.
        let day_of = chrono::NaiveDate::from_ymd_opt(2026, 8, 19).unwrap();
        t.date = day_of;
        // Five-minute volumes all day: 12:32Z is 2 minutes past the 12:30 frame and 3 short of
        // 12:35, so the nearest one is 12:30.
        t.set_frames(day("KTLX", 288), ("KTLX".into(), day_of));
        t.following = true;
        t.playing = true;
        t.seek_to_time_of_day(12, 32);
        assert!(
            !t.playing,
            "typing a time takes manual control, like step()"
        );
        assert!(!t.following, "no longer pinned to the live head");
        assert_eq!(
            t.current()
                .unwrap()
                .date_time()
                .unwrap()
                .format("%H:%M")
                .to_string(),
            "12:30"
        );
    }

    #[test]
    fn seek_to_time_of_day_is_a_no_op_on_an_empty_listing() {
        let mut t = Timeline::default();
        t.seek_to_time_of_day(12, 0); // nothing to land on; must not panic
        assert_eq!(t.playhead, 0);
    }

    #[test]
    fn step_time_jumps_about_an_hour_and_clamps_at_the_day() {
        let mut t = Timeline::default();
        let today = t.date;
        t.set_frames(day("KTLX", 288), ("KTLX".into(), today)); // 5-minute volumes, 24 h
        t.playhead = 150; // 12:30Z
        t.playing = true;

        t.step_time(60);
        assert!(!t.playing, "a jump takes manual control, like step()");
        assert_eq!(
            t.playhead, 162,
            "12:30 + 1h = 13:30, 12 frames on at 5 min each"
        );

        t.step_time(-120);
        assert_eq!(t.playhead, 138, "13:30 - 2h = 11:30");

        // Requesting past either end of the day lands on that end rather than reaching for a
        // listing this call has no way to wait for.
        t.playhead = 0; // 00:00Z
        t.step_time(-60);
        assert_eq!(t.playhead, 0, "nothing earlier in today's listing");
        t.playhead = 287; // 23:55Z
        t.step_time(60);
        assert_eq!(t.playhead, 287, "nothing later in today's listing");
    }

    #[test]
    fn step_time_is_a_no_op_on_an_empty_listing() {
        let mut t = Timeline::default();
        t.step_time(60); // nothing to land on; must not panic
        assert_eq!(t.playhead, 0);
    }

    /// `newest` must answer "what has the feed produced" and not "what is on screen": a rolling
    /// live loop leaves the playhead well behind the newest frame on purpose (the whole point of
    /// looping the tail window), and the staleness badge/age readout that reads this needs the
    /// feed's own cadence, not the loop's current animation position.
    #[test]
    fn newest_is_the_last_frame_regardless_of_the_playhead() {
        let mut t = Timeline::default();
        let today = t.date;
        t.set_frames(day("KTLX", 12), ("KTLX".into(), today));
        t.toggle_play();
        assert!(
            t.live_looping(),
            "looping the tail, playhead behind the head"
        );
        assert_ne!(
            t.current().map(Identifier::name),
            t.newest().map(Identifier::name),
            "the loop is not currently showing the newest frame"
        );
        assert_eq!(
            t.newest().map(Identifier::name),
            t.frames.last().map(Identifier::name),
            "newest is always the last listed frame, wherever the playhead sits"
        );
    }

    #[test]
    fn newest_is_none_on_an_empty_listing() {
        assert!(Timeline::default().newest().is_none());
    }
}

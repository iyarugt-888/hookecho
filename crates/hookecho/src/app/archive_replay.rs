//! Replaying a stretch of the archive: the listings the browser and the replay need, opening an
//! event on one radar or two, what each of them has for the time asked for, and the way back to
//! the screen as it was before.
//!
//! The scans themselves go through the ordinary archive path: the replay is a timeline whose axis
//! is the event ([`crate::timeline::Timeline::open_window`]), so `archive_loads` orders, drops and
//! retries its downloads and `strict_playback` keeps two radars in step.

use super::*;
use crate::archive_events::{Before, Event, Match};
use crate::ui::a11y::Named as _;
use egui_phosphor::regular as ph;
use futures_util::future::{AbortHandle, Abortable};
use std::collections::HashMap;
use wxdata::archive_inventory::{self as inventory, StoredVolume};

/// Listings asked for at once.
const LISTINGS: usize = 2;
/// A day still being written is listed again this often while it is looked at.
const FRESH: std::time::Duration = std::time::Duration::from_secs(60);
/// A listing that failed is tried again after this, while it is still wanted.
const RETRY: std::time::Duration = std::time::Duration::from_secs(20);
/// Days kept in memory.
const DAYS: usize = 40;

type DayKey = (String, NaiveDate);

/// One radar's day, as far as it is known.
#[derive(Clone)]
pub(crate) enum Day {
    Loading,
    Here(Arc<Vec<StoredVolume>>, Instant),
    /// The archive did not answer. With what this device has of the day.
    Failed(String, Arc<Vec<StoredVolume>>, Instant),
}

enum Msg {
    Day(DayKey, u64, Result<Vec<StoredVolume>, String>),
    Place(Result<(String, f64, f64), String>),
}

/// The replay on screen.
struct Session {
    event: Event,
    /// The time last asked for, until the playhead moves on from the scan that answered it.
    asked: Option<DateTime<Utc>>,
    /// The scan the first pane was last on.
    at: Option<String>,
    /// Opened files: their timeline holds all of them, so the event is a range to mark on it.
    mark: bool,
    play: bool,
}

pub(crate) struct Archive {
    days: HashMap<DayKey, Day>,
    jobs: HashMap<DayKey, (u64, AbortHandle)>,
    /// What is wanted this frame, most wanted first.
    wants: Vec<DayKey>,
    token: u64,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    session: Option<Session>,
    /// The browser was up last frame.
    browsing: bool,
    /// The windows as they were before the browser opened, which is what a replay goes back to.
    chrome: Option<crate::workspace::Chrome>,
    /// The bar's height, for what goes under it.
    pub(crate) bar_h: f32,
    /// Work under way on the cases saved on this device.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) offline: super::offline_cases::Desk,
}

impl Default for Archive {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            days: HashMap::new(),
            jobs: HashMap::new(),
            wants: Vec::new(),
            token: 0,
            tx,
            rx,
            session: None,
            browsing: false,
            chrome: None,
            bar_h: 0.0,
            #[cfg(not(target_arch = "wasm32"))]
            offline: Default::default(),
        }
    }
}

/// What the archive has for a stretch of one radar.
#[derive(Default)]
pub(crate) struct Span {
    pub volumes: Vec<StoredVolume>,
    /// Some of it is still being listed.
    pub loading: bool,
    /// Some of it could not be listed, and why; `volumes` has what this device holds of that.
    pub failed: Option<String>,
}

fn local_volumes(site: &str) -> Vec<StoredVolume> {
    let ids = crate::open_volume::identifiers(site).into_iter();
    ids.filter_map(|id| {
        Some(StoredVolume {
            time: id.date_time()?,
            name: id.name().to_string(),
            bytes: 0,
        })
    })
    .collect()
}

fn on_device(site: &str, day: NaiveDate) -> Vec<StoredVolume> {
    let Some(dir) = crate::paths::cache_dir() else {
        return Vec::new();
    };
    let kept = level2::cached_volumes(&dir, site, day).into_iter();
    kept.filter_map(|id| {
        let path = dir.join("volumes").join(id.name());
        Some(StoredVolume {
            time: id.date_time()?,
            bytes: std::fs::metadata(path).map_or(0, |m| m.len()),
            name: id.name().to_string(),
        })
    })
    .collect()
}

fn open_id() -> egui::Id {
    egui::Id::new("open-archive-events")
}

/// Open the browser, from a menu that has no hold of the app.
pub(crate) fn browse(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(open_id(), true));
    ctx.request_repaint();
}

impl Archive {
    /// The volumes `site` has between `from` and `to`. Asks for the listings it lacks.
    pub fn span(&mut self, site: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Span {
        let inside = |v: &StoredVolume| v.time >= from && v.time <= to;
        let mut out = Span::default();
        if wxdata::sites::is_local(site) {
            out.volumes = local_volumes(site).into_iter().filter(inside).collect();
            return out;
        }
        for day in inventory::days(from, to) {
            let key = (site.to_string(), day);
            if !self.wants.contains(&key) {
                self.wants.push(key.clone());
            }
            match self.days.get(&key) {
                None | Some(Day::Loading) => out.loading = true,
                Some(Day::Here(v, _)) => {
                    out.volumes.extend(v.iter().filter(|v| inside(v)).cloned())
                }
                Some(Day::Failed(why, v, _)) => {
                    out.failed = Some(why.clone());
                    out.volumes.extend(v.iter().filter(|v| inside(v)).cloned());
                }
            }
        }
        out
    }

    /// Ask again for what could not be listed.
    pub fn retry(&mut self) {
        self.days.retain(|_, d| !matches!(d, Day::Failed(..)));
    }

    fn take(&mut self, key: DayKey, token: u64, got: Result<Vec<StoredVolume>, String>) {
        if self.jobs.get(&key).is_none_or(|j| j.0 != token) {
            return; // given up, or asked for again since
        }
        self.jobs.remove(&key);
        let now = Instant::now();
        let day = match got {
            Ok(v) => Day::Here(Arc::new(v), now),
            Err(why) => match self.days.get(&key) {
                // A refresh that failed leaves what was listed a minute ago.
                Some(Day::Here(v, _)) => Day::Here(v.clone(), now),
                _ => Day::Failed(why, Arc::new(on_device(&key.0, key.1)), now),
            },
        };
        self.days.insert(key, day);
    }

    /// Start what is wanted, most wanted first, and drop what no longer is.
    fn run(&mut self, spawner: &crate::rt::Spawner, http: &reqwest::Client, ctx: &egui::Context) {
        let wants = std::mem::take(&mut self.wants);
        let days = &mut self.days;
        self.jobs.retain(|key, (_, abort)| {
            let keep = wants.contains(key);
            if !keep {
                abort.abort();
                if matches!(days.get(key), Some(Day::Loading)) {
                    days.remove(key);
                }
            }
            keep
        });
        if self.days.len() > DAYS {
            self.days.retain(|key, _| wants.contains(key));
        }
        let today = Utc::now().date_naive();
        for key in wants {
            if self.jobs.contains_key(&key) {
                continue;
            }
            let wait = match self.days.get(&key) {
                None | Some(Day::Loading) => std::time::Duration::ZERO,
                Some(Day::Here(_, at)) if key.1 >= today => FRESH.saturating_sub(at.elapsed()),
                Some(Day::Here(..)) => continue,
                Some(Day::Failed(_, _, at)) => RETRY.saturating_sub(at.elapsed()),
            };
            if !wait.is_zero() {
                ctx.request_repaint_after(wait);
                continue;
            }
            if self.jobs.len() >= LISTINGS {
                break;
            }
            self.token += 1;
            let (token, tx, ctx) = (self.token, self.tx.clone(), ctx.clone());
            let (abort, registration) = AbortHandle::new_pair();
            self.jobs.insert(key.clone(), (token, abort));
            if !self.days.contains_key(&key) {
                self.days.insert(key.clone(), Day::Loading);
            }
            let http = http.clone();
            spawner.spawn(async move {
                let list = inventory::list_day(&http, &key.0, key.1);
                if let Ok(got) = Abortable::new(list, registration).await {
                    let got = got.map_err(|e| {
                        log::debug!("archive listing {} {}: {e:#}", key.0, key.1);
                        "the archive could not be reached".to_string()
                    });
                    let _ = tx.send(Msg::Day(key, token, got));
                    ctx.request_repaint();
                }
            });
        }
    }
}

/// One radar's part of the replay, as the bar and the browser say it.
pub(crate) struct Held {
    pub words: String,
    /// It has nothing to show for the time asked for.
    pub missing: bool,
}

/// The replay on screen, for the browser.
pub(crate) struct Status {
    pub name: String,
    pub time: Option<DateTime<Utc>>,
    pub held: Vec<Held>,
    pub playing: bool,
    pub looped: bool,
    pub speed: f32,
}

impl HookEchoApp {
    /// Replay `event`. The screen as it is now comes back with [`Self::end_replay`]; going from
    /// one replay to the next keeps the first one's.
    pub(crate) fn start_replay(&mut self, event: Event, play: bool, ctx: &egui::Context) {
        self.leave_snapshot(ctx);
        let e = event.tidy(Utc::now());
        // A saved case is played from this device's files as opened files are, so that nothing it
        // lacks is ever fetched in its place.
        let kept = e.clone();
        let offline = e.offline.is_some();
        #[cfg(not(target_arch = "wasm32"))]
        let (e, saved_moment) = match e.offline.is_some() {
            false => (e, None),
            true => match super::offline_cases::on_files(e) {
                Ok(got) => got,
                Err(why) => return self.toast(ToastKind::Error, why),
            },
        };
        #[cfg(target_arch = "wasm32")]
        let saved_moment = None;
        if self.settings.archive.before.is_none() {
            let mut workspace = self.capture_workspace();
            if let Some(chrome) = self.archive.chrome.take() {
                workspace.chrome = Some(chrome);
            }
            self.settings.archive.before = Some(Box::new(Before {
                workspace,
                strict: self.vol3d.strict,
            }));
        }
        if self.model_timeline_active() {
            let layer = self.views[self.active].models.model_sel.layer();
            self.views[self.active].fields_on.remove(&layer);
            self.radar_timeline();
        }
        let sites = [Some(e.site.clone()), e.partner.clone()];
        let sites: Vec<String> = sites.into_iter().flatten().collect();
        let paired = sites.len() > 1;
        self.set_pane_count(sites.len());
        self.active = 0;
        let camera = crate::render::mercator::Camera {
            center: crate::render::mercator::lonlat_to_world(e.lon, e.lat),
            zoom: e.zoom,
            pitch: 0.0,
            bearing: 0.0,
        };
        let moment = saved_moment.unwrap_or(self.views[0].moment);
        let (looped, speed) = (self.settings.archive.looped, self.settings.archive.speed);
        for (i, (v, site)) in self.views.iter_mut().zip(sites).enumerate() {
            let local = wxdata::sites::is_local(&site) && !offline;
            v.site = Some(site);
            v.camera = camera;
            v.camera_placed = true;
            v.moment = moment;
            v.time_group = 1;
            if paired {
                v.spatial_links = crate::pane_links::SpatialLinks::legacy(true, false, true);
            }
            // Nothing of the live picture may stand in for the archive while it loads.
            v.volume = None;
            v.loading = false;
            v.error = None;
            let tl = &mut v.timeline;
            // The second radar's scans just outside the event can still be the nearest ones to
            // its first and last scan.
            let more = e.reach() * i32::from(i > 0);
            tl.open_window(e.from() - more, e.to() + more, e.at());
            tl.reach = (i > 0).then(|| e.reach());
            tl.loop_enabled = looped;
            tl.speed = speed;
            if local {
                tl.follow_day(e.from().date_naive());
                tl.following = false;
                tl.seek_target = Some(e.at());
            }
        }
        self.pane_shown.clear();
        self.link_times = paired;
        self.lock_source_time = false;
        self.vol3d.strict = paired || self.vol3d.strict;
        self.linked_analysis = pane_time::LinkedTimes::default();
        self.select_linked_explicit(0, Some(e.at()));
        self.follow_cell = None;
        // The warnings and reports of that day, which follow the playhead.
        self.filters.show_alerts = true;
        self.show_storm_reports = true;
        self.rebuild_overlays();
        self.settings.archive.opened(kept);
        self.archive.session = Some(Session {
            asked: Some(e.at()),
            at: None,
            mark: wxdata::sites::is_local(&e.site) && !offline,
            play,
            event: e,
        });
        self.settings.save();
        ctx.request_repaint();
    }

    /// What the archive calls the radar `site` of a replay from a saved case: `KTLX` for
    /// `KTLX-F`. Any other is as it is.
    pub(crate) fn archive_name(&self, site: &str) -> String {
        let s = self.archive.session.as_ref();
        let saved = s.is_some_and(|s| s.event.offline.is_some());
        match site.split_once(wxdata::sites::LOCAL_SUFFIX) {
            Some((code, _)) if saved => code.to_string(),
            _ => site.to_string(),
        }
    }

    /// The saved case on screen.
    pub(crate) fn offline_replay(&self) -> Option<&str> {
        self.archive.session.as_ref()?.event.offline.as_deref()
    }

    /// What the event on screen is called.
    pub(crate) fn replay_name(&self) -> Option<String> {
        Some(self.archive.session.as_ref()?.event.name.clone())
    }

    pub(crate) fn replaying(&self) -> bool {
        self.archive.session.is_some()
    }

    /// Back to the screen as it was before the replay, live.
    pub(crate) fn end_replay(&mut self, ctx: &egui::Context) {
        self.archive.session = None;
        self.archive.bar_h = 0.0;
        let Some(before) = self.settings.archive.before.take() else {
            return;
        };
        self.apply_workspace(&before.workspace, ctx);
        self.vol3d.strict = before.strict;
        self.linked_analysis = pane_time::LinkedTimes::default();
        let today = Utc::now().date_naive();
        for v in &mut self.views {
            v.timeline.follow_day(today);
            v.timeline.reach = None;
            v.volume = None;
            v.loading = false;
            v.error = None;
            v.last_poll = None;
        }
        self.pane_shown.clear();
        if self.phone_station() {
            self.dock.sheet = chrome::Sheet::Peek;
        }
        self.rebuild_overlays();
        self.settings.save();
        ctx.request_repaint();
    }

    /// Once a pass, before the panes are brought up to date.
    pub(crate) fn drive_archive(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.archive.rx.try_recv() {
            match msg {
                Msg::Day(key, token, got) => self.archive.take(key, token, got),
                Msg::Place(got) => self.event_window.place_found(got),
            }
        }
        if self.archive.session.is_none() {
            if self.settings.archive.before.is_some() {
                // Closed during a replay: start on the screen it was opened from.
                self.end_replay(ctx);
            }
        } else if self.views[0].timeline.following {
            self.end_replay(ctx); // every "Live" control is the way back
        } else {
            self.note_replay();
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.drive_offline(ctx);
        let (spawner, http) = (self.spawner.clone(), self.http.clone());
        self.archive.run(&spawner, &http, ctx);
    }

    /// Follow the playhead: where to resume, and what was asked for.
    fn note_replay(&mut self) {
        let Some(s) = &mut self.archive.session else {
            return;
        };
        let (first, others) = self.views.split_first_mut().expect("there is a pane");
        let tl = &mut first.timeline;
        let mine = tl.frames_key.as_ref().map(|k| k.0.as_str()) == Some(s.event.site.as_str());
        if s.mark && mine && !tl.frames.is_empty() {
            s.mark = false;
            let ends = (
                tl.nearest_frame(s.event.from()),
                tl.nearest_frame(s.event.to()),
            );
            if let (Some(from), Some(to)) = ends {
                tl.replay = (from < to).then_some((from, to));
            }
            if let Some(i) = tl.nearest_frame(s.event.at()) {
                tl.playhead = i;
                tl.seek_target = None;
            }
        }
        self.settings.archive.looped = tl.loop_enabled;
        self.settings.archive.speed = tl.speed;
        let whole = tl.window().is_none_or(|w| w.whole);
        if tl.seek_target.is_some() && whole && mine && tl.frames.is_empty() {
            // The first radar has nothing here. Give the steps to one that has.
            let has = |v: &MapView| !v.timeline.frames.is_empty();
            if let Some(i) = others.iter().position(has).filter(|_| self.active == 0) {
                self.active = i + 1;
            }
        }
        let lead = &self.views[if self.active < self.views.len() {
            self.active
        } else {
            0
        }];
        let Some(id) = lead.timeline.current() else {
            return;
        };
        if s.at.as_deref() == Some(id.name()) {
            return;
        }
        if std::mem::take(&mut s.play) {
            self.views[0].timeline.playing = !self.views[0].timeline.frames.is_empty();
            return;
        }
        let time = id.date_time();
        if s.at.is_some() {
            s.asked = time;
        }
        s.at = Some(id.name().to_string());
        if let (Some(t), Some(r)) = (time, self.settings.archive.recent.first_mut()) {
            r.at = t.timestamp().clamp(r.from, r.to);
        }
    }

    /// Fill pane `idx`'s axis when it is a stretch of the archive. False when it is a day, which
    /// `sync_timeline` lists itself.
    pub(super) fn list_window(&mut self, idx: usize) -> bool {
        let v = &self.views[idx];
        let (Some(w), Some(site)) = (v.timeline.window(), v.site.clone()) else {
            return false;
        };
        if !wxdata::sites::is_nexrad(&site) && !wxdata::sites::is_local(&site) {
            return false;
        }
        let key = (site.clone(), v.timeline.date);
        let listed = v.timeline.frames_key.as_ref() == Some(&key);
        if listed && w.whole {
            return true;
        }
        let span = self.archive.span(&site, w.from, w.to);
        let tl = &mut self.views[idx].timeline;
        if span.loading || (listed && span.failed.is_some()) {
            tl.listing = !listed;
            return true;
        }
        if listed {
            // The rest of a listing that this device had started.
            tl.seek_target = tl
                .seek_target
                .or(tl.unreached())
                .or(tl.current().and_then(|id| id.date_time()));
        }
        let (playing, frames) = (tl.playing, span.volumes);
        tl.set_frames(
            frames
                .into_iter()
                .map(|v| Identifier::new(v.name))
                .collect(),
            key,
        );
        tl.playing = playing;
        tl.window_listed(span.failed.is_none());
        self.pane_shown.remove(&idx);
        true
    }

    /// What pane `idx` has for `asked`.
    fn held(&self, idx: usize, asked: Option<DateTime<Utc>>, tz: Option<wxdata::tz::Tz>) -> Held {
        let v = &self.views[idx];
        let tl = &v.timeline;
        let site = v.site.as_deref().map(|s| self.archive_name(s));
        let site = site.unwrap_or_default();
        let whole = tl.window().is_none_or(|w| w.whole);
        let said = |words: String, missing| Held {
            words: format!("{site} {words}"),
            missing,
        };
        if tl.listing || (tl.frames_key.is_none() && tl.frames.is_empty()) {
            return said("listing its scans\u{2026}".into(), false);
        }
        if tl.frames.is_empty() {
            return if whole {
                said("has no scans in this interval".into(), true)
            } else {
                said("could not be listed, retrying".into(), true)
            };
        }
        if let Some(target) = tl.unreached() {
            let near = tl.nearest_frame(target).and_then(|i| tl.frames.get(i));
            let near = near.and_then(|id| id.date_time());
            let reach = tl.reach.unwrap_or_default();
            return said(Match::of(near, target, reach).word(), true);
        }
        let Some(id) = tl.current() else {
            return said("is loading\u{2026}".into(), false);
        };
        let Some(time) = id.date_time() else {
            return said(String::new(), false);
        };
        let how = asked.map(
            |at| match Match::of(Some(time), at, chrono::Duration::hours(24)) {
                Match::Exact => String::new(),
                m => format!(" ({})", m.word()),
            },
        );
        let mut words = crate::timefmt::fmt_clock(time, tz, true) + &how.unwrap_or_default();
        let up = v.volume.as_ref().is_some_and(|s| s.name == id.name());
        if let Some(e) = v.error.as_ref().filter(|_| !up) {
            log::debug!("{site}: {e}");
            words += match e.find("the saved file is") {
                Some(_) if e.ends_with("damaged") => ", the saved file is damaged",
                Some(_) => ", the saved file is gone",
                None => ", could not be loaded, retrying",
            };
        } else if !up {
            words += ", loading\u{2026}";
        }
        if !whole {
            words += ", from this device only";
        }
        said(words, false)
    }

    pub(crate) fn replay_status(&self) -> Option<Status> {
        let s = self.archive.session.as_ref()?;
        let tz = self.replay_tz(&s.event.site);
        let tl = &self.views[0].timeline;
        // Linked, both answer to one clock; it keeps the time asked for whatever they have.
        let asked = s.asked.or_else(|| {
            let clock = self.linked_analysis.group(1);
            clock.and_then(|g| g.selected_time())
        });
        let panes = 0..self
            .views
            .len()
            .min(1 + usize::from(s.event.partner.is_some()));
        Some(Status {
            name: match s.event.offline {
                Some(_) => format!("{} (saved offline)", s.event.name),
                None => s.event.name.clone(),
            },
            time: asked.or_else(|| self.views[0].displayed_radar_time()),
            held: panes.map(|i| self.held(i, asked, tz)).collect(),
            playing: tl.playing,
            looped: tl.loop_enabled,
            speed: tl.speed,
        })
    }

    /// The clock a radar's archive is read by.
    pub(crate) fn replay_tz(&self, site: &str) -> Option<wxdata::tz::Tz> {
        let utc = self.settings.archive.utc;
        let code = site.split('-').next().unwrap_or(site);
        (!utc).then(|| wxdata::tz::site_tz(code)).flatten()
    }

    /// Across the top of the map for as long as a replay is up: that this is the archive, what
    /// each radar has for the time, and the way back.
    pub(crate) fn archive_bar(&mut self, ctx: &egui::Context) {
        let Some(st) = self.replay_status() else {
            self.archive.bar_h = 0.0;
            return;
        };
        if self.mobile_chrome_hidden || self.obs_mode || self.event_window.open {
            self.archive.bar_h = 0.0;
            return;
        }
        let phone = crate::platform::phone_layout();
        let saved = self.offline_replay().is_some();
        let site = self.views[0].site.clone().unwrap_or_default();
        let tz = self.replay_tz(&site);
        let top = if self.phone_station() {
            chrome::PHONE_PILL_CLEAR
        } else {
            crate::ui::style::LANE_TOP_BANNER
        };
        let room = self.chrome_rect.width() - 20.0;
        let button = if phone { 44.0 } else { 30.0 };
        let mut back = false;
        let mut browse = false;
        let area = egui::Area::new(egui::Id::new("archive_bar"))
            .constrain_to(self.chrome_rect)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, top))
            .show(ctx, |ui| {
                let amber = egui::Color32::from_rgb(255, 196, 84);
                egui::Frame::new()
                    .fill(egui::Color32::from_rgb(46, 34, 12))
                    .stroke(egui::Stroke::new(1.0, amber))
                    .corner_radius(8.0)
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.set_max_width(room.min(620.0) - 22.0);
                        ui.horizontal(|ui| {
                            // The buttons first: the words take what is left.
                            let live = egui::Button::new(
                                egui::RichText::new("Return to live").color(egui::Color32::BLACK),
                            )
                            .fill(amber)
                            .min_size(egui::vec2(0.0, button));
                            let words_w = ui.available_width() - 118.0 - button - 16.0;
                            ui.vertical(|ui| {
                                ui.set_width(words_w.max(80.0));
                                ui.spacing_mut().item_spacing.y = 1.0;
                                let when = st.time.map(|t| crate::archive_events::stamp(t, tz));
                                let when = when.unwrap_or_default();
                                let of = if saved { "SAVED ARCHIVE" } else { "ARCHIVE" };
                                let head = egui::RichText::new(format!("{of}  {when}"));
                                ui.add(egui::Label::new(head.strong().color(amber)).wrap());
                                for h in &st.held {
                                    let color = if h.missing {
                                        egui::Color32::from_rgb(255, 150, 120)
                                    } else {
                                        egui::Color32::from_gray(225)
                                    };
                                    let words = egui::RichText::new(&h.words).size(11.5);
                                    ui.add(egui::Label::new(words.color(color)).wrap());
                                }
                                #[cfg(not(target_arch = "wasm32"))]
                                if let Some(note) = self.saved_map_note() {
                                    let color = egui::Color32::from_rgb(255, 150, 120);
                                    let words = egui::RichText::new(note).size(11.5).color(color);
                                    ui.add(egui::Label::new(words).wrap());
                                }
                            });
                            let list = egui::Button::new(egui::RichText::new(ph::LIST).size(18.0));
                            browse = ui
                                .add(list.min_size(egui::vec2(button, button)))
                                .named("Archive events")
                                .clicked();
                            back = ui.add(live).clicked();
                        });
                    });
            });
        let rect = area.response.rect;
        self.archive.bar_h = rect.height() + 6.0;
        self.mobile_occlusion.push(rect);
        if browse {
            self.event_window.open = true;
        }
        if back {
            self.end_replay(ctx);
        }
    }

    /// Give the screen back to the map.
    pub(super) fn close_browser(&mut self) {
        self.event_window.open = false;
        self.panel_open = false;
        if self.phone_station() {
            self.dock.sheet = chrome::Sheet::Peek;
        }
    }

    /// The browser, and what is done in it.
    pub(crate) fn event_browser(&mut self, ctx: &egui::Context) {
        if ctx.data_mut(|d| d.remove_temp::<bool>(open_id())).is_some() {
            self.event_window.open = true;
        }
        let opened = self.event_window.open && !self.archive.browsing;
        self.archive.browsing = self.event_window.open;
        if !self.event_window.open {
            return;
        }
        if opened {
            self.event_window.open = false;
            self.archive.chrome = Some(self.capture_chrome());
            self.event_window.open = true;
        }
        if opened && self.phone_station() {
            self.dock.sheet = chrome::Sheet::Full; // a page to read, not a strip under the map
        }
        use crate::ui::event_window::EventAction as A;
        let status = self.replay_status();
        let c = self.views[self.active].camera.center;
        let (lon, lat) = crate::render::mercator::world_to_lonlat(c.0, c.1);
        let here = self.views[self.active].site.as_ref();
        let here = here.map(|s| self.archive_name(s));
        #[cfg(not(target_arch = "wasm32"))]
        let map = match self.event_window.map_view() {
            Some((cam, size)) => self.map_preview(&cam, size),
            None => Default::default(),
        };
        let here = crate::ui::event_window::Here {
            #[cfg(not(target_arch = "wasm32"))]
            map,
            site: here,
            lon,
            lat,
            zoom: self.views[self.active].camera.zoom,
            moment: self.views[self.active].moment,
            time: self.views[self.active].displayed_radar_time(),
            now: Utc::now(),
        };
        let action = self.event_window.show(
            ctx,
            &mut self.settings,
            &mut self.drawer,
            &mut self.archive,
            status.as_ref(),
            &here,
        );
        let Some(action) = action else { return };
        let tl = &mut self.views[0].timeline;
        match action {
            A::Open(e, play) => {
                self.close_browser();
                self.start_replay(e, play, ctx);
            }
            A::Goto(b) => {
                let (lon, lat) = crate::render::mercator::world_to_lonlat(b.x, b.y);
                let time = b.time_secs.and_then(|s| DateTime::from_timestamp(s, 0));
                if self.replaying() {
                    self.end_replay(ctx);
                }
                self.goto_view(&b.site, lon, lat, b.zoom, time);
            }
            #[cfg(not(target_arch = "wasm32"))]
            A::Offline(what) => self.offline_action(what, ctx),
            A::Live => {
                self.close_browser();
                self.end_replay(ctx);
            }
            A::Step(by) => tl.step(by),
            A::Play => tl.toggle_play(),
            A::Loop(on) => tl.loop_enabled = on,
            A::Speed(fps) => tl.speed = fps,
            A::Bookmark(b) => {
                self.toast(
                    ToastKind::Success,
                    format!("Saved \u{201c}{}\u{201d}", b.name),
                );
                self.settings.bookmarks.push(b);
                self.settings.save();
            }
            A::FindPlace(query) => {
                let (http, tx, ctx) = (self.http.clone(), self.archive.tx.clone(), ctx.clone());
                self.spawner.spawn(async move {
                    let _ = tx.send(Msg::Place(wxdata::geocode::search(&http, &query).await));
                    ctx.request_repaint();
                });
            }
        }
    }
}

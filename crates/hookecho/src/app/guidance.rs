//! From the radar scan on the map into the forecast and back: one line of real frames with the
//! observed scans on one side and one model run's hours on the other. Nothing is made up between
//! them; what is not there is shown as not there.
use super::run_browser::lead_at;
use super::*;
use crate::model_browser::{format_lead, BModel};
use crate::model_presets::When;
use crate::render::FieldLayer as FL;

/// Hours of the run in sight at once on the line.
const HOURS: usize = 18;
/// Scans in sight before the newest, unless the one shown is older still.
const SCANS: usize = 24;
/// A radar listing whose newest scan is older than this has no forecast to run on into.
const CURRENT_H: i64 = 3;

/// What a pane keeps of its way into the forecast.
#[derive(Debug, Clone, Default)]
pub(crate) struct Guidance {
    back: Option<Back>,
    /// The time asked for with "Latest", and how often the lead has been moved to meet it: the
    /// run that answers may be older than the one expected.
    hold: Option<(DateTime<Utc>, u8)>,
    /// The run "Latest" last turned out to be.
    seen: Option<(BModel, DateTime<Utc>)>,
    /// This pane was opened to show the scan beside a forecast.
    pub beside: bool,
}

/// The observed view left for the forecast.
#[derive(Debug, Clone)]
struct Back {
    site: Option<String>,
    live: bool,
    scan: Option<DateTime<Utc>>,
    /// The model layers that were on already.
    had: Vec<FL>,
}

/// One place on the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Frame {
    Scan {
        slot: usize,
        at: DateTime<Utc>,
    },
    /// Between the scan and the first hour of the run: there is nothing.
    Gap {
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    },
    Hour {
        lead: u16,
        valid: DateTime<Utc>,
        /// Whether the run's file is out, once known.
        out: Option<bool>,
    },
}

/// The line itself, oldest first; scans, the gap, then hours.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    pub site: String,
    pub model: &'static str,
    pub run: Option<DateTime<Utc>>,
    pub frames: Vec<Frame>,
    pub at: usize,
    /// When the radar finished the tilt on the map, of the scan shown.
    pub tilt_end: Option<DateTime<Utc>>,
}

impl Line {
    /// `scans` and `hours` oldest first; `lead` is the hour shown, `None` when a scan is.
    fn of(
        site: String,
        model: &'static str,
        run: Option<DateTime<Utc>>,
        scans: &[(usize, DateTime<Utc>)],
        slot: usize,
        hours: &[(u16, DateTime<Utc>, Option<bool>)],
        lead: Option<u16>,
    ) -> Option<Self> {
        let last = scans.last().map(|s| s.1);
        // With no forecast to make room for, all of them. Otherwise the last few, or from a few
        // before the one shown, so that drawing it to the end goes on back.
        let shown = scans.iter().position(|s| s.0 == slot);
        let from = if hours.is_empty() {
            0
        } else {
            let before = shown.map_or(usize::MAX, |i| i.saturating_sub(SCANS / 4));
            scans.len().saturating_sub(SCANS).min(before)
        };
        let mut frames: Vec<Frame> = scans[from.min(scans.len())..]
            .iter()
            .map(|&(slot, at)| Frame::Scan { slot, at })
            .collect();
        // Hours the radar has already seen are left out, except from the one shown on.
        let shown = lead.and_then(|l| hours.iter().position(|h| h.0 == l));
        let first = hours
            .iter()
            .position(|h| last.is_none_or(|t| h.1 > t))
            .unwrap_or(hours.len())
            .min(shown.unwrap_or(usize::MAX));
        let first = first.max(shown.map_or(0, |s| (s + 1).saturating_sub(HOURS)));
        let ahead: Vec<_> = hours.iter().skip(first).take(HOURS).collect();
        if let (Some(from), Some(to)) = (last, ahead.first()) {
            if to.1 > from {
                frames.push(Frame::Gap { from, to: to.1 });
            }
        }
        frames.extend(ahead.into_iter().map(|&(lead, valid, out)| Frame::Hour {
            lead,
            valid,
            out,
        }));
        let at = frames.iter().position(|f| match (*f, lead) {
            (Frame::Hour { lead, .. }, Some(l)) => lead == l,
            (Frame::Scan { slot: s, .. }, None) => s == slot,
            _ => false,
        });
        let at = at.or_else(|| frames.iter().rposition(|f| matches!(f, Frame::Scan { .. })))?;
        Some(Self {
            site,
            model,
            run,
            frames,
            at,
            tilt_end: None,
        })
    }

    /// Where the hours begin.
    pub fn seam(&self) -> Option<usize> {
        self.frames
            .iter()
            .position(|f| matches!(f, Frame::Hour { .. }))
    }

    /// The frame shown, as a reader says it.
    pub fn said(&self, tz: Option<wxdata::tz::Tz>) -> String {
        let words = self.label(self.frames[self.at], tz);
        words
            .replace("began", "scan began")
            .replace(", tilt ", ", this tilt ended ")
    }

    /// The nearest frame there is anything at, going `delta` ways from the one shown.
    pub fn step(&self, delta: i8) -> Option<Frame> {
        let there = |f: &&Frame| {
            !matches!(
                f,
                Frame::Gap { .. }
                    | Frame::Hour {
                        out: Some(false),
                        ..
                    }
            )
        };
        if delta > 0 {
            self.frames.iter().skip(self.at + 1).find(there).copied()
        } else {
            self.frames[..self.at].iter().rev().find(there).copied()
        }
    }

    /// The frame at `i`, or beside it when that is the gap: on the side come to.
    pub fn frame(&self, i: usize) -> Option<Frame> {
        match self.frames.get(i)? {
            Frame::Gap { .. } if i > self.at => self.frames.get(i + 1).copied(),
            Frame::Gap { .. } => self.frames.get(i.checked_sub(1)?).copied(),
            f => Some(*f),
        }
    }

    /// What a frame is, and when. No two on a line read the same.
    pub fn label(&self, f: Frame, tz: Option<wxdata::tz::Tz>) -> String {
        let day = |t: DateTime<Utc>| local_day(t, tz);
        // The day is said wherever the line does not stay in one.
        let ends = [self.frames.first(), self.frames.last()].map(|f| f.map(|f| day(time_of(*f))));
        let clock = |t: DateTime<Utc>| {
            if ends[0] == ends[1] {
                crate::timefmt::fmt_clock(t, tz, false)
            } else {
                crate::timefmt::fmt_date_clock(t, tz)
            }
        };
        match f {
            Frame::Scan { at, .. } => {
                let end = self.tilt_end.filter(|_| f == self.frames[self.at]);
                let when = match end {
                    Some(end) => format!(
                        "began {}, tilt {}",
                        short_of(&clock(at), &clock(end)),
                        clock(end)
                    ),
                    None => format!("began {}", clock(at)),
                };
                format!("Observed {} \u{b7} {when}", self.site)
            }
            Frame::Gap { from, to } => {
                format!("Nothing between {} and {}", clock(from), clock(to))
            }
            Frame::Hour { lead, valid, out } => {
                let run = self
                    .run
                    .map_or(String::new(), |r| format!(" {}", r.format("%HZ")));
                let gone = if out == Some(false) {
                    ", not published"
                } else {
                    ""
                };
                format!(
                    "Forecast {}{run} {} \u{b7} {}{gone}",
                    self.model,
                    format_lead(lead),
                    clock(valid)
                )
            }
        }
    }
}

/// `a` without what `b` ends with too: "9:18" beside "9:21 PM CDT".
fn short_of(a: &str, b: &str) -> String {
    match (a.split_once(' '), b.split_once(' ')) {
        (Some((clock, x)), Some((_, y))) if x == y && clock.contains(':') => clock.to_string(),
        _ => a.to_string(),
    }
}

/// A scan's two times in words: when the radar began it, and when it finished the tilt shown.
pub(crate) fn scan_words(
    began: DateTime<Utc>,
    end: DateTime<Utc>,
    tz: Option<wxdata::tz::Tz>,
) -> String {
    let clock = |t| crate::timefmt::fmt_clock(t, tz, false);
    format!(
        "The scan began at {} and this tilt ended at {}",
        clock(began),
        clock(end)
    )
}

fn time_of(f: Frame) -> DateTime<Utc> {
    match f {
        Frame::Scan { at, .. } => at,
        Frame::Gap { from, .. } => from,
        Frame::Hour { valid, .. } => valid,
    }
}

fn local_day(t: DateTime<Utc>, tz: Option<wxdata::tz::Tz>) -> chrono::NaiveDate {
    tz.map_or(t.date_naive(), |tz| t.with_timezone(&tz).date_naive())
}

/// Minutes and hours, for the length of a gap.
pub(crate) fn span(from: DateTime<Utc>, to: DateTime<Utc>) -> String {
    match (to - from).num_minutes() {
        m if m < 60 => format!("{m} min"),
        m if m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{} h {} min", m / 60, m % 60),
    }
}

impl HookEchoApp {
    /// The run pane `idx` reads: the one picked, the one that answered, or the one expected.
    pub(crate) fn guidance_run(&self, idx: usize) -> Option<DateTime<Utc>> {
        let v = &self.views[idx];
        let model = v.models.model_sel.model;
        if let Some(run) = self.compare_base(idx).or(v.models.model_run) {
            return Some(run);
        }
        let now = Utc::now();
        if let Some(t) = self
            .model_target_time(idx)
            .filter(|t| now - *t >= chrono::Duration::hours(CURRENT_H))
        {
            return model.run_at_or_before(t, now);
        }
        if let Some((m, run)) = v.guidance.seen {
            if m == model {
                return Some(run);
            }
        }
        let files = super::run_browser::files(model)?;
        let runs = model.run_choices(now, 4);
        runs.iter()
            .find(|r| !self.run_inventory.nothing_out(files, **r))
            .or(runs.first())
            .copied()
    }

    /// The scans of pane `idx`'s listing with their slots, up to where the forecast takes over:
    /// the scan it was opened from in the archive, or the newest.
    fn guidance_scans(&self, idx: usize) -> Vec<(usize, DateTime<Utc>)> {
        let v = &self.views[idx];
        let tl = &v.timeline;
        let end = if v.model_playback.active && !tl.following {
            tl.playhead + 1
        } else {
            tl.frames.len()
        };
        tl.frames
            .iter()
            .enumerate()
            .take(end)
            .filter_map(|(i, f)| Some((i, f.date_time()?)))
            .collect()
    }

    /// The line of pane `idx`, when its forecast has hours.
    pub(crate) fn guidance_line(&self, idx: usize) -> Option<Line> {
        let v = &self.views[idx];
        let m = &v.models;
        let model = m.model_sel.model;
        if !model.has_lead() || v.timeline.forecast_hour().is_some() {
            return None;
        }
        let active = super::models::model_timeline_active(v, m.model_sel);
        let scans = self.guidance_scans(idx);
        let now = Utc::now();
        let current = scans
            .last()
            .is_some_and(|s| now - s.1 < chrono::Duration::hours(CURRENT_H));
        // A past day's scans run on into nothing by themselves; Models opens the run of the scan.
        let run = self.guidance_run(idx).filter(|_| active || current);
        let hours = run.map_or_else(Vec::new, |run| self.hours_of(idx, run));
        let mut line = Line::of(
            v.site.clone().unwrap_or_default(),
            model.label(),
            run,
            &scans,
            v.timeline.playhead,
            &hours,
            active.then(|| m.lead_min()),
        )?;
        line.tilt_end = self.scan_times(idx).map(|t| t.1);
        Some(line)
    }

    /// The hours of `run` with when each is for, and whether it is out, once known.
    fn hours_of(&self, idx: usize, run: DateTime<Utc>) -> Vec<(u16, DateTime<Utc>, Option<bool>)> {
        let v = &self.views[idx];
        let files = super::run_browser::files(v.models.model_sel.model);
        super::models::scrub_range(v, Utc::now())
            .positions()
            .into_iter()
            .map(|l| {
                let out = files.and_then(|f| self.run_inventory.has(f, run, l));
                (l, run + chrono::Duration::minutes(i64::from(l)), out)
            })
            .collect()
    }

    pub(crate) fn run_hours(&self, idx: usize) -> Vec<(u16, DateTime<Utc>, Option<bool>)> {
        self.guidance_run(idx)
            .map_or_else(Vec::new, |run| self.hours_of(idx, run))
    }

    /// When the scan on pane `idx` began and when its tilt on the map ended, if it is the one its
    /// timeline is at.
    fn scan_times(&self, idx: usize) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        let v = &self.views[idx];
        let at = v.timeline.current()?;
        let shown = v.volume.as_ref()?;
        let same = shown.name == at.name();
        same.then(|| Some((at.date_time()?, v.displayed_radar_time()?)))?
    }

    pub(crate) fn scan_ends(&self, idx: usize) -> Option<String> {
        let (began, end) = self.scan_times(idx)?;
        Some(scan_words(began, end, self.active_tz()))
    }

    /// What the pane beside a forecast shows, and how far that is from the forecast's time.
    pub(crate) fn scan_beside_words(&self) -> Option<String> {
        let at = self.observable()?;
        let (began, end) = self.scan_times(self.scan_pane()?)?;
        let off = match (began - at).num_minutes() {
            0 => "as this hour is for".to_string(),
            m if m > 0 => format!("{} after the time this hour is for", span(at, began)),
            _ => format!("{} before the time this hour is for", span(began, at)),
        };
        Some(format!(
            "{}. It began {off}.",
            scan_words(began, end, self.active_tz())
        ))
    }

    /// Show a frame of the active pane's line.
    pub(crate) fn guidance_show(&mut self, frame: Frame) {
        match frame {
            Frame::Gap { .. } => {}
            Frame::Scan { slot, .. } => {
                if self.model_timeline_active() {
                    self.leave_forecast();
                    self.views[self.active].guidance.back = None;
                }
                let tl = &mut self.views[self.active].timeline;
                tl.playing = false;
                tl.playhead = slot;
                // The last scan of a past day is not live.
                tl.following =
                    tl.is_live_edge(slot) && (tl.following || tl.date == Utc::now().date_naive());
            }
            Frame::Hour { lead, valid, .. } => {
                let run = self.guidance_run(self.active);
                if !self.model_timeline_active() {
                    self.note_observed();
                    let sel = self.views[self.active].models.model_sel;
                    self.commit_model_selection(sel, false);
                    let g = &mut self.views[self.active].guidance;
                    g.seen = run.map(|r| (sel.model, r));
                }
                self.set_model_lead_min(lead);
                self.hold_valid(valid);
                model_groups::propagate(&mut self.views, self.active, Utc::now());
            }
        }
    }

    /// "Latest" is to answer with this hour, whichever run it turns out to be.
    fn hold_valid(&mut self, valid: DateTime<Utc>) {
        let v = &mut self.views[self.active];
        v.guidance.hold = v.models.model_run.is_none().then_some((valid, 0));
    }

    /// Keep what the radar shows now, to come back to.
    fn note_observed(&mut self) {
        let v = &mut self.views[self.active];
        if super::models::model_timeline_active(v, v.models.model_sel) {
            return;
        }
        let live = v.timeline.following && v.timeline.forecast_hour().is_none();
        v.guidance = Guidance {
            back: Some(Back {
                site: v.site.clone(),
                live,
                scan: v.timeline.current().and_then(|f| f.date_time()),
                had: v
                    .fields_on
                    .iter()
                    .copied()
                    .filter(|l| {
                        *l == FL::ModelField
                            || crate::model_browser::model_layers().any(|m| m == *l)
                    })
                    .collect(),
            }),
            beside: v.guidance.beside,
            ..Default::default()
        };
    }

    /// Into the forecast from the radar with the model last used.
    pub(crate) fn open_guidance(&mut self) {
        self.note_observed();
        let sel = self.views[self.active].models.model_sel;
        self.commit_model_selection(sel, false);
        if self.views[self.active].models.model_run.is_none() {
            self.go_when(When::AfterScan);
        }
    }

    fn go_when(&mut self, when: When) {
        let idx = self.active;
        match when {
            When::Keep => {}
            When::Lead(m) => self.set_model_lead_min(m),
            When::AfterScan => {
                let now = Utc::now();
                let scan = self
                    .guidance_scans(idx)
                    .last()
                    .map(|s| s.1)
                    // An old listing left on "live" is not the time meant.
                    .filter(|t| {
                        !self.views[idx].timeline.following
                            || now - *t < chrono::Duration::hours(CURRENT_H)
                    })
                    .unwrap_or(now);
                let Some(run) = self.guidance_run(idx) else {
                    return;
                };
                let range = super::models::scrub_range(&self.views[idx], now);
                let next = range
                    .positions()
                    .into_iter()
                    .map(|l| (l, run + chrono::Duration::minutes(i64::from(l))))
                    .find(|(_, valid)| *valid > scan);
                if let Some((lead, valid)) = next {
                    self.set_model_lead_min(lead);
                    self.hold_valid(valid);
                }
            }
        }
    }

    /// Open a saved preset on the active pane.
    pub(crate) fn open_preset(&mut self, id: u64) {
        let Some(p) = self.settings.model_presets.iter().find(|p| p.id == id) else {
            return;
        };
        let p = p.clone();
        let Some(sel) = p.selection() else {
            return;
        };
        self.note_observed();
        let v = &mut self.views[self.active];
        let had = v
            .guidance
            .back
            .as_ref()
            .is_some_and(|b| b.had.contains(&FL::ModelField));
        // The run belongs to whoever picked it; a preset is about the newest, or the scan's own.
        v.models.model_run = None;
        v.guidance.seen = None;
        self.commit_model_selection(sel, true);
        let v = &mut self.views[self.active];
        if let Some(field) = p.field {
            v.models.field = Some(field);
            v.fields_on.insert(FL::ModelField);
        } else if !had {
            v.fields_on.remove(&FL::ModelField);
        }
        if let Some(r) = p.region {
            let c = crate::render::mercator::lonlat_to_world(r.lon, r.lat);
            v.flight = None;
            v.camera.center = (c.0, c.1);
            v.camera.zoom = r.zoom;
        }
        self.go_when(p.when);
        crate::model_presets::used(&mut self.settings.model_preset_recent, id);
        self.settings.save();
    }

    /// What the map shows now, as a preset at the end of the list.
    pub(crate) fn save_preset(&mut self) -> Option<u64> {
        if self.settings.model_presets.len() >= crate::model_presets::MOST {
            return None;
        }
        let v = &self.views[self.active];
        let sel = v.models.model_sel;
        let field = v
            .models
            .field
            .clone()
            .filter(|_| v.fields_on.contains(&FL::ModelField));
        let name = field.as_ref().map_or_else(
            || format!("{} {}", sel.model.label(), sel.product.label()),
            |f| f.pick().label(),
        );
        let all = &mut self.settings.model_presets;
        let id = crate::model_presets::next_id(all);
        let name = crate::model_presets::unused_name(all, &name);
        all.push(crate::model_presets::ModelPreset {
            id,
            name,
            pick: sel.slug(),
            field,
            region: None,
            when: When::AfterScan,
        });
        self.settings.save();
        Some(id)
    }

    /// Take the forecast off the map, leaving the radar's own clock where it is.
    fn leave_forecast(&mut self) {
        let v = &mut self.views[self.active];
        let sel = v.models.model_sel.layer();
        let had = v.guidance.back.as_ref().map(|b| b.had.clone());
        v.fields_on.remove(&sel);
        if had.is_some_and(|h| !h.contains(&FL::ModelField)) {
            v.fields_on.remove(&FL::ModelField);
        }
        v.guidance.hold = None;
        self.radar_timeline();
    }

    /// Back to the scan the forecast was opened from.
    pub(crate) fn return_to_scan(&mut self) {
        self.leave_forecast();
        let v = &mut self.views[self.active];
        let Some(back) = v.guidance.back.take().filter(|b| b.site == v.site) else {
            return;
        };
        if back.live {
            v.timeline.go_head();
        } else if let Some(i) = back.scan.and_then(|t| v.timeline.nearest_frame(t)) {
            v.timeline.playing = false;
            v.timeline.playhead = i;
            v.timeline.following = v.timeline.is_live_edge(i);
        }
    }

    /// The run "Latest" turned out to be may not be the one its hour was reckoned from: move the
    /// lead so that the time on the map stays the one asked for.
    pub(crate) fn meet_valid(&mut self, idx: usize) {
        let v = &self.views[idx];
        let (sel, lead) = (v.models.model_sel, v.models.lead_min());
        if v.models.model_run.is_some() {
            self.views[idx].guidance.hold = None;
            return;
        }
        if !self.model_field_ready_for(idx, sel.layer()) {
            return;
        }
        let Some(run) = self.compare_base(idx) else {
            return;
        };
        let g = &mut self.views[idx].guidance;
        g.seen = Some((sel.model, run));
        let Some((valid, tries)) = g.hold else {
            return;
        };
        let to = lead_at(sel.model, run, valid).ok();
        g.hold = to
            .filter(|l| *l != lead && tries < 3)
            .map(|_| (valid, tries + 1));
        if let (Some(to), Some(_)) = (to, g.hold) {
            self.views[idx].models.set_lead(to, Utc::now());
            model_groups::propagate(&mut self.views, idx, Utc::now());
        }
    }

    pub(crate) fn drop_hold(&mut self) {
        self.views[self.active].guidance.hold = None;
    }

    /// When the forecast on the active pane is for, if the radar can have seen that time.
    pub(crate) fn observable(&self) -> Option<DateTime<Utc>> {
        let v = &self.views[self.active];
        let sel = v.models.model_sel;
        if !super::models::model_timeline_active(v, sel) || v.site.is_none() {
            return None;
        }
        let run = self.guidance_run(self.active)?;
        let valid = run + chrono::Duration::minutes(i64::from(v.models.lead_min()));
        (valid <= Utc::now()).then_some(valid)
    }

    /// The pane showing the scans beside this forecast, if there is one.
    pub(crate) fn scan_pane(&self) -> Option<usize> {
        self.views
            .iter()
            .position(|v| v.guidance.beside)
            .filter(|i| *i != self.active)
    }

    /// The radar at `at` in a second pane with its own clock, product and probe.
    pub(crate) fn show_scan_beside(&mut self, at: DateTime<Utc>) {
        let from = self.active;
        let idx = match self.scan_pane() {
            Some(i) => i,
            None if self.views.len() == 1 => {
                self.set_pane_count(2);
                1
            }
            None => return,
        };
        let (site, moment, group, spare) = {
            let v = &self.views[from];
            let spare = (1..=crate::view::MAX_PANES as u8).find(|g| *g != v.time_group);
            (v.site.clone(), v.moment, v.time_group, spare)
        };
        let v = &mut self.views[idx];
        if !v.guidance.beside {
            v.guidance = Guidance {
                beside: true,
                ..Default::default()
            };
            v.fields_on.clear();
            v.model_playback.active = false;
            v.model_playback.pause();
            v.model_group = None;
            v.time_group = spare.unwrap_or(group);
            v.moment = moment;
            v.show_radar = true;
        }
        v.site = site;
        // The nearest scan of the same quarter of an hour, or none.
        v.timeline.reach = Some(chrono::Duration::minutes(15));
        let name = v.site.clone().unwrap_or_default();
        v.timeline.seek_to_valid_time(&name, at);
        self.pane_shown.clear();
    }

    /// What the model panel offers of it.
    pub(crate) fn beside_input(&self) -> crate::ui::model_panel::Beside {
        use crate::ui::model_panel::Beside;
        let Some(at) = self.observable() else {
            return Beside::None;
        };
        match self.scan_pane() {
            Some(i) => {
                let tl = &self.views[i].timeline;
                let there = tl
                    .seek_target
                    .or(tl.unreached())
                    .or_else(|| tl.current().and_then(|f| f.date_time()));
                let same = there
                    .is_some_and(|t| t == at || tl.frame_for(at).is_some_and(|f| f == tl.playhead));
                Beside::Open((!same).then_some(at))
            }
            None if self.views.len() == 1 => Beside::Offer(at),
            None => Beside::Busy,
        }
    }

    /// Pane `idx` shows simulated reflectivity where the radar was: the radar is not drawn with
    /// it, so that nothing simulated can be taken for something seen.
    pub(crate) fn forecast_instead(&self, idx: usize) -> bool {
        let v = &self.views[idx];
        let sel = v.models.model_sel;
        v.guidance.back.is_some()
            && sel.product == crate::model_browser::Product::Reflectivity
            && super::models::model_timeline_active(v, sel)
    }

    /// The hour shown is known not to be out: playback goes on past it.
    pub(crate) fn known_missing(&self, idx: usize) -> bool {
        let v = &self.views[idx];
        super::run_browser::files(v.models.model_sel.model)
            .zip(self.guidance_run(idx))
            .is_some_and(|(f, run)| {
                self.run_inventory.has(f, run, v.models.lead_min()) == Some(false)
            })
    }

    pub(crate) fn close_scan_beside(&mut self) {
        let Some(i) = self.scan_pane() else {
            return;
        };
        if self.views.len() == 2 {
            if i == 0 {
                self.views.swap(0, 1);
            }
            self.active = 0;
            self.set_pane_count(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t(h: i64, m: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2024, 5, 7, 0, 0, 0).unwrap() + chrono::Duration::minutes(h * 60 + m)
    }

    fn line(slot: usize, lead: Option<u16>, out: impl Fn(u16) -> Option<bool>) -> Line {
        let scans: Vec<_> = (0..40).map(|i| (i, t(0, 4 + 5 * i as i64))).collect();
        // The 01Z run, so the radar has seen its first two hours by 03:19Z.
        let hours: Vec<_> = (0..=18u16)
            .map(|h| (h * 60, t(1 + i64::from(h), 0), out(h)))
            .collect();
        Line::of(
            "KTLX".into(),
            "HRRR",
            Some(t(1, 0)),
            &scans,
            slot,
            &hours,
            lead,
        )
        .unwrap()
    }

    #[test]
    fn scans_and_hours_meet_at_a_gap_and_never_mix() {
        let l = line(39, None, |_| None);
        let seam = l.seam().unwrap();
        assert_eq!(
            l.frames[seam - 1],
            Frame::Gap {
                from: t(3, 19),
                to: t(4, 0)
            }
        );
        assert!(l.frames[..seam - 1]
            .iter()
            .all(|f| matches!(f, Frame::Scan { .. })));
        assert!(l.frames[seam..]
            .iter()
            .all(|f| matches!(f, Frame::Hour { .. })));
        assert_eq!(l.at, seam - 2, "the newest scan");
        // In order, each at its own time.
        let times: Vec<_> = l
            .frames
            .iter()
            .filter(|f| !matches!(f, Frame::Gap { .. }))
            .map(|f| time_of(*f))
            .collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]));
        // One step on from the last scan is the first hour, one back is the scan.
        assert!(matches!(l.step(1), Some(Frame::Hour { lead: 180, .. })));
        let back = line(39, Some(180), |_| None);
        assert_eq!(
            back.step(-1),
            Some(Frame::Scan {
                slot: 39,
                at: t(3, 19)
            })
        );
        // Landing in the gap goes on to the side one was going to.
        assert!(matches!(
            l.frame(seam - 1),
            Some(Frame::Hour { lead: 180, .. })
        ));
        assert!(matches!(
            back.frame(seam - 1),
            Some(Frame::Scan { slot: 39, .. })
        ));
    }

    #[test]
    fn an_hour_that_is_not_out_is_shown_and_stepped_over() {
        let l = line(39, Some(180), |h| Some(h != 4));
        assert!(matches!(l.step(1), Some(Frame::Hour { lead: 300, .. })));
        let gone = l.frames[l.at + 1];
        assert!(l.label(gone, None).ends_with("not published"));
    }

    #[test]
    fn an_older_scan_and_an_older_hour_stay_in_sight() {
        let l = line(3, None, |_| None);
        assert!(matches!(l.frames[l.at], Frame::Scan { slot: 3, .. }));
        // Valid at 02Z, before the newest scan: no gap is claimed.
        let l = line(39, Some(60), |_| None);
        assert!(matches!(l.frames[l.at], Frame::Hour { lead: 60, .. }));
        assert!(!l.frames.iter().any(|f| matches!(f, Frame::Gap { .. })));
    }

    #[test]
    fn labels_are_all_different_across_midnight_and_a_clock_change() {
        let central: wxdata::tz::Tz = "America/Chicago".parse().unwrap();
        for tz in [None, Some(central)] {
            let l = line(39, None, |_| None);
            let said: std::collections::HashSet<_> =
                l.frames.iter().map(|f| l.label(*f, tz)).collect();
            assert_eq!(said.len(), l.frames.len(), "{said:?}");
        }
        // Midnight in Oklahoma is 05Z: the day is said on either side of it.
        let l = line(39, Some(240), |_| None);
        let at = |i: usize| l.label(l.frames[i], Some(central));
        assert_eq!(
            at(l.at),
            "Forecast HRRR 01Z F+4h \u{b7} May 7, 12:00 AM CDT"
        );
        assert!(
            at(l.at - 1).contains("May 6, 11:00 PM CDT"),
            "{}",
            at(l.at - 1)
        );
        // The hour that comes twice in November.
        let fall = Utc.with_ymd_and_hms(2024, 11, 3, 5, 0, 0).unwrap();
        let hours: Vec<_> = (0..4u16)
            .map(|h| (h * 60, fall + chrono::Duration::hours(i64::from(h)), None))
            .collect();
        let l = Line::of("KTLX".into(), "HRRR", None, &[], 0, &hours, Some(0)).unwrap();
        let said: std::collections::HashSet<_> = l
            .frames
            .iter()
            .map(|f| l.label(*f, Some(central)))
            .collect();
        assert_eq!(said.len(), 4, "{said:?}");
    }

    #[test]
    fn a_gap_says_how_long_it_is() {
        assert_eq!(span(t(3, 19), t(4, 0)), "41 min");
        assert_eq!(span(t(3, 0), t(5, 0)), "2 h");
        assert_eq!(span(t(3, 0), t(5, 10)), "2 h 10 min");
    }
}

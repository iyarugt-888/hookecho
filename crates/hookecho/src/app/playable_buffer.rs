//! The buffer a loop plays from, on the timeline: what each scan of the axis is waiting for, a
//! stretch to load on request, what of it can be played now, and the scans to try again.
//!
//! It loads nothing itself. A stretch asked for goes into the book of loads (`archive_loads`)
//! behind the scan on screen and its neighbours, and a flat loop keeps each scan of it light
//! (`long_loop`), so a long stretch does not hold its volumes in memory.

use super::*;
use crate::ui::a11y::Named as _;
use crate::ui::workstation as ws;
use crate::volume::Wanted;
use archive_loads::Loading;
use egui::Stroke;

/// Scans offered to load before a person sets a stretch of their own.
const FIRST_STRETCH: usize = 10;

/// What a scan of the timeline is waiting for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Frame {
    /// Nobody has asked for it.
    #[default]
    Idle,
    Queued,
    Downloading,
    /// Its bytes are in and being unpacked, its first tilt is up, or a linked radar's scan for it
    /// is still missing.
    Decoded,
    /// It plays at once.
    Ready,
    /// It failed, and is tried again.
    Retry,
    /// The archive does not have it, or it failed too often to go on by itself.
    Unavailable,
}

impl Frame {
    const ALL: [(Self, &'static str); 6] = [
        (Self::Ready, "ready"),
        (Self::Decoded, "decoded"),
        (Self::Downloading, "downloading"),
        (Self::Queued, "queued"),
        (Self::Retry, "to retry"),
        (Self::Unavailable, "unavailable"),
    ];

    fn failed(self) -> bool {
        matches!(self, Self::Retry | Self::Unavailable)
    }
}

/// The stretch of the timeline a person marked to load, by its scans' names.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct Marks {
    from: Option<String>,
    to: Option<String>,
}

/// What the buffer keeps for the window.
#[derive(Default)]
pub(crate) struct Buffer {
    /// The last few volumes with a first tilt and not yet the rest, newest first.
    pub(super) first_tilts: Vec<(String, Wanted, Arc<Scan>)>,
    marks: Marks,
    pub(super) open: bool,
}

/// The frames around `at` that are all ready, with it. `None` when it is not itself.
pub(crate) fn ready_run(frames: &[Frame], at: usize) -> Option<(usize, usize)> {
    let ready = |i: usize| frames.get(i) == Some(&Frame::Ready);
    if !ready(at) {
        return None;
    }
    let from = (0..at).rev().take_while(|&i| ready(i)).last().unwrap_or(at);
    let to = (at..frames.len()).take_while(|&i| ready(i)).last()?;
    Some((from, to))
}

/// The run of ready frames to play from `at`: the one it is in, or the longest other.
fn playable(frames: &[Frame], at: usize) -> Option<(usize, usize)> {
    let here = ready_run(frames, at).filter(|(a, b)| b > a);
    here.or_else(|| {
        let mut best = None::<(usize, usize)>;
        let mut i = 0;
        while i < frames.len() {
            match ready_run(frames, i) {
                Some((a, b)) => {
                    if b > a && best.is_none_or(|(x, y)| b - a > y - x) {
                        best = Some((a, b));
                    }
                    i = b + 1;
                }
                None => i += 1,
            }
        }
        best
    })
}

/// "7 of 32 ready, 1 downloading, 2 unavailable".
pub(crate) fn summary(frames: &[Frame]) -> String {
    if frames.is_empty() {
        return "No scans listed".into();
    }
    let count = |f: Frame| frames.iter().filter(|x| **x == f).count();
    let mut out = format!("{} of {} ready", count(Frame::Ready), frames.len());
    for (f, word) in &Frame::ALL[1..] {
        match count(*f) {
            0 => {}
            n => out.push_str(&format!(", {n} {word}")),
        }
    }
    out
}

/// One frame's mark on a track whose middle is at `y`, up to 6 points each way times `k`: told
/// apart by shape as well as by colour.
pub(crate) fn mark(p: &egui::Painter, t: &ws::Tokens, x: f32, y: f32, k: f32, state: Frame) {
    let line = |from: f32, to: f32, w: f32, c: egui::Color32| {
        let ends = [egui::pos2(x, y + from * k), egui::pos2(x, y + to * k)];
        p.line_segment(ends, Stroke::new(w, c));
    };
    let faint = t.text_faint.gamma_multiply(0.6);
    match state {
        Frame::Idle => line(-4.0, 4.0, 1.5, faint),
        Frame::Queued => {
            p.circle_stroke(
                egui::pos2(x, y),
                2.0 * k.max(0.7),
                Stroke::new(1.0, t.text_dim),
            );
        }
        // Filling from below.
        Frame::Downloading => {
            line(-6.0, 6.0, 1.0, faint);
            line(1.0, 6.0, 2.5, t.accent);
        }
        Frame::Decoded => line(-3.0, 6.0, 2.0, t.accent),
        Frame::Ready => line(-6.0, 6.0, 1.5, t.text_dim),
        Frame::Retry | Frame::Unavailable => {
            let c = if state == Frame::Retry {
                t.warn
            } else {
                t.text_faint
            };
            let r = 2.5 * k.max(0.7);
            for s in [-r, r] {
                let ends = [egui::pos2(x - r, y - s), egui::pos2(x + r, y + s)];
                p.line_segment(ends, Stroke::new(1.5, c));
            }
        }
    }
}

fn window_id() -> egui::Id {
    egui::Id::new("open-scan-buffer")
}

/// Open the buffer's window, from a menu that has no hold of the app.
pub(crate) fn open(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(window_id(), true));
    ctx.request_repaint();
}

impl HookEchoApp {
    /// The buffer as a window of its own, for the layouts whose timeline has no room for it.
    pub(crate) fn buffer_window(&mut self, ctx: &egui::Context) {
        if ctx
            .data_mut(|d| d.remove_temp::<bool>(window_id()))
            .is_some()
        {
            self.buffer.open = true;
        }
        if !self.buffer.open {
            return;
        }
        let mut open = true;
        let touch = crate::platform::phone_layout();
        let shown = egui::Window::new("Scan buffer")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .vscroll(true)
            .constrain_to(self.chrome_rect)
            .show(ctx, |ui| {
                let t = self.ws_tokens();
                ws::style_scope(ui, &t);
                self.buffer_panel(ui, &t, touch);
            });
        if let Some(shown) = shown {
            self.mobile_occlusion.push(shown.response.rect);
        }
        self.buffer.open = open;
    }

    /// What each observed frame of pane `idx`'s timeline is waiting for.
    pub(crate) fn frame_states(&self, idx: usize) -> Vec<Frame> {
        let v = &self.views[idx];
        let shown = v.volume.as_ref();
        let strict = self.strict_owns(idx);
        let tied: Vec<usize> = if strict {
            self.stretch_panes(idx)
                .into_iter()
                .filter(|&i| i != idx)
                .collect()
        } else {
            Vec::new()
        };
        let loads = book(&self.archive_loads);
        let of = |id: &Identifier| {
            let name = id.name();
            let shown = shown.filter(|v| v.name == name);
            let light = !strict && !v.map_3d.enabled && self.light_frame(idx, name).is_some();
            if shown.is_some_and(|v| !v.light) || light {
                return Frame::Ready;
            }
            if self.scan_cache.contains(name) {
                return if self.tied_here(&tied, id) {
                    Frame::Ready
                } else {
                    Frame::Decoded
                };
            }
            match loads.of(name) {
                Loading::No => Frame::Idle,
                Loading::Queued => Frame::Queued,
                // Its first tilt is on the map already.
                Loading::Receiving if shown.is_some_and(|v| v.partial) => Frame::Decoded,
                Loading::Receiving => Frame::Downloading,
                Loading::Decoding => Frame::Decoded,
                Loading::Failed {
                    gives_up: false, ..
                } => Frame::Retry,
                Loading::Failed { gives_up: true, .. } => Frame::Unavailable,
            }
        };
        v.timeline.frames.iter().map(of).collect()
    }

    /// Whether each of the `tied` panes has here what it shows beside scan `id`: a strict set
    /// waits for all of them.
    fn tied_here(&self, tied: &[usize], id: &Identifier) -> bool {
        tied.iter().all(|&i| {
            let tl = &self.views[i].timeline;
            let time = id.date_time().filter(|t| tl.covers(*t));
            let other = time
                .and_then(|t| tl.frame_for(t))
                .and_then(|i| tl.frames.get(i));
            other.is_none_or(|id| self.scan_cache.contains(id.name()))
        })
    }

    /// The panes whose scans a stretch of pane `idx`'s timeline needs: those tied to its time.
    fn stretch_panes(&self, idx: usize) -> Vec<usize> {
        let group = self.views[idx].time_group;
        let tied = |&i: &usize| i == idx || (self.link_times && self.views[i].time_group == group);
        (0..self.views.len()).filter(tied).collect()
    }

    /// How many scans of one pane a stretch may have: a flat loop keeps them light, anything
    /// that needs whole volumes only as many as the scan cache holds.
    fn stretch_limit(&self, idx: usize) -> usize {
        let panes = self.stretch_panes(idx);
        let v = &self.views[idx];
        let light = panes.len() == 1
            && !self.strict_owns(idx)
            && !v.map_3d.enabled
            && !v.column_max
            && !v.clean_reflectivity;
        if light {
            long_loop::MAX_LOOP_FRAMES
        } else {
            // Room for the scan on screen and the one on its way.
            (self.scan_cache.cap().get().saturating_sub(2) / panes.len()).max(1)
        }
    }

    /// The stretch marked on pane `idx`'s timeline as frame indices, or the one offered.
    fn stretch(&self, idx: usize) -> Option<(usize, usize)> {
        let tl = &self.views[idx].timeline;
        let last = tl.frames.len().checked_sub(1)?;
        let find = |name: &Option<String>| {
            let name = name.as_deref()?;
            tl.frames.iter().position(|id| id.name() == name)
        };
        let at = tl.playhead.min(last);
        let (from, to) = match (find(&self.buffer.marks.from), find(&self.buffer.marks.to)) {
            (Some(a), Some(b)) => (a.min(b), a.max(b)),
            (Some(a), None) => (a, (a + FIRST_STRETCH - 1).min(last)),
            (None, Some(b)) => ((b + 1).saturating_sub(FIRST_STRETCH), b),
            // Back from the newest scan, on from any other.
            (None, None) if at == last => ((at + 1).saturating_sub(FIRST_STRETCH), at),
            (None, None) => (at, (at + FIRST_STRETCH - 1).min(last)),
        };
        Some((from, to))
    }

    /// Load frames `from` to `to` of pane `idx`'s timeline, and what its linked panes show
    /// meanwhile, the frames nearest the playhead first.
    pub(crate) fn load_stretch(&mut self, idx: usize, from: usize, to: usize) {
        let limit = self.stretch_limit(idx);
        let tl = &self.views[idx].timeline;
        let Some(last) = tl.frames.len().checked_sub(1) else {
            return;
        };
        let (from, to) = (from.min(last), to.min(last));
        let at = tl.playhead.clamp(from, to);
        // The nearest `limit` of them.
        let from = from.max(
            (at + 1)
                .saturating_sub(limit)
                .min((to + 1).saturating_sub(limit)),
        );
        let to = to.min(from + limit - 1);
        let mut order: Vec<usize> = (from..=to).collect();
        order.sort_by_key(|&i| (i.abs_diff(at), i < at));
        let mut names: Vec<(usize, String, String)> = Vec::new();
        for i in order {
            let id = &self.views[idx].timeline.frames[i];
            let time = id.date_time();
            for pane in self.stretch_panes(idx) {
                let v = &self.views[pane];
                let other = || {
                    let tl = &v.timeline;
                    let time = time.filter(|t| tl.covers(*t))?;
                    tl.frame_for(time).and_then(|i| tl.frames.get(i))
                };
                let id = if pane == idx { Some(id) } else { other() };
                let (Some(id), Some(site)) = (id, v.site.clone()) else {
                    continue;
                };
                if !names.iter().any(|(_, _, n)| n == id.name()) {
                    names.push((pane, site, id.name().into()));
                }
            }
        }
        book(&self.archive_loads).fill(names);
    }

    /// Start the next scans of the stretch asked for, on the slots its betters left.
    pub(super) fn fill_stretch(&mut self, ctx: &egui::Context) {
        loop {
            let held = |pane: usize, name: &str| {
                self.scan_cache.contains(name)
                    || (self.views.get(pane).is_some_and(|v| !v.map_3d.enabled)
                        && self.light_frame(pane, name).is_some())
            };
            let on = |pane: usize, site: &str| {
                self.views
                    .get(pane)
                    .is_some_and(|v| v.site.as_deref() == Some(site))
            };
            let next = book(&self.archive_loads).next_of_fill(Instant::now(), on, held);
            let Some((pane, name)) = next else { return };
            self.spawn_for_set(pane, Identifier::new(name), ctx);
        }
    }

    /// Try the failed scans of pane `idx`'s timeline again now, and none that is here.
    pub(crate) fn retry_missing(&mut self, idx: usize) {
        let panes = self.stretch_panes(idx);
        let frames = panes.iter().flat_map(|&i| &self.views[i].timeline.frames);
        let names: Vec<String> = frames.map(|id| id.name().to_string()).collect();
        for i in panes {
            self.views[i].error = None;
        }
        book(&self.archive_loads).retry(&names);
    }

    /// Play the run of ready frames at the playhead (or the longest there is), over and over.
    pub(crate) fn play_ready(&mut self, idx: usize) {
        let frames = self.frame_states(idx);
        let tl = &mut self.views[idx].timeline;
        if let Some((from, to)) = playable(&frames, tl.playhead) {
            tl.playhead = tl.playhead.clamp(from, to);
            tl.replay = Some((from, to));
            tl.following = false;
            tl.playing = true;
        }
    }

    /// The buffer's controls, for the popup of a timeline.
    pub(crate) fn buffer_panel(&mut self, ui: &mut egui::Ui, t: &ws::Tokens, touch: bool) {
        ui.set_min_width(260.0);
        ui.set_max_width(320f32.min(ui.ctx().content_rect().width() - 24.0));
        let idx = self.active;
        let states = self.frame_states(idx);
        let tz = self.active_tz();
        let clock = |id: Option<&Identifier>| {
            id.and_then(|id| id.date_time()).map_or_else(
                || "\u{2014}".into(),
                |d| crate::timefmt::fmt_clock(d, tz, false),
            )
        };
        let button = |ui: &mut egui::Ui, on: bool, text: String| {
            let mut b = egui::Button::new(text).wrap();
            if touch {
                b = b.min_size(egui::vec2(ui.available_width(), 48.0));
            }
            ui.add_enabled(on, b).clicked()
        };
        ui.label(ws::text(summary(&states), 13.0, t.text));
        if states.is_empty() {
            return;
        }

        // What can be played now.
        let at = self.views[idx].timeline.playhead;
        let run = playable(&states, at);
        let name_at = |i: usize| self.views[idx].timeline.frames.get(i);
        let play = match run {
            Some((a, b)) => format!(
                "Play {} ready scans, {} to {}",
                b - a + 1,
                clock(name_at(a)),
                clock(name_at(b))
            ),
            None => "Play the ready scans".into(),
        };
        if button(ui, run.is_some(), play) {
            self.play_ready(idx);
            ui.close();
        }
        if self.views[idx].timeline.replay.is_some()
            && button(ui, true, "Play every scan again".into())
        {
            self.views[idx].timeline.replay = None;
        }

        // A stretch to load.
        ui.separator();
        let Some((from, to)) = self.stretch(idx) else {
            return;
        };
        let name_at = |i: usize| self.views[idx].timeline.frames.get(i);
        let (first, last) = (clock(name_at(from)), clock(name_at(to)));
        ui.label(ws::text(
            format!("Stretch to load: {first} to {last}"),
            12.0,
            t.text_dim,
        ));
        let here = name_at(at).map(|id| id.name().to_string());
        ui.horizontal(|ui| {
            let size = egui::vec2(0.0, if touch { 48.0 } else { 0.0 });
            let set = |ui: &mut egui::Ui, text: &str, name: &str| {
                let b = egui::Button::new(text).min_size(size);
                ui.add_enabled(here.is_some(), b).named(name).clicked()
            };
            if set(ui, "From here", "Start the stretch at the scan on screen") {
                self.buffer.marks.from.clone_from(&here);
            }
            if set(ui, "To here", "End the stretch at the scan on screen") {
                self.buffer.marks.to.clone_from(&here);
            }
            if self.buffer.marks != Marks::default()
                && set(ui, "Clear", "Clear the stretch to load")
            {
                self.buffer.marks = Marks::default();
            }
        });
        let limit = self.stretch_limit(idx);
        let missing = states[from..=to]
            .iter()
            .filter(|s| **s != Frame::Ready)
            .count();
        let scans = |n: usize| format!("{n} scan{}", if n == 1 { "" } else { "s" });
        let typical = book(&self.archive_loads).typical_bytes();
        let progress = book(&self.archive_loads).filling();
        if let Some((left, of)) = progress {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Loading: {} of {of} done", of - left));
            });
            if button(ui, true, "Stop loading".into()) {
                book(&self.archive_loads).fill(Vec::new());
            }
        } else {
            let size = typical.map_or_else(String::new, |b| {
                let each = b * self.stretch_panes(idx).len() as u64;
                format!(
                    ", about {:.0} MB",
                    (missing.min(limit) as u64 * each) as f64 / 1e6
                )
            });
            let text = match missing {
                0 => "All of it is ready".into(),
                n => format!("Load {}{size}", scans(n.min(limit))),
            };
            if button(ui, missing > 0, text) {
                self.load_stretch(idx, from, to);
            }
            let mut note = String::new();
            if missing > limit {
                note = format!("At most {} at a time fit in memory here. ", scans(limit));
            }
            if crate::platform::is_metered() {
                note.push_str(
                    "This link is metered: only this button loads more than the next scan.",
                );
            }
            if !note.is_empty() {
                ui.label(ws::text(note, 12.0, t.warn));
            }
        }

        // What failed.
        let failed = states.iter().filter(|s| s.failed()).count();
        if failed > 0 {
            ui.separator();
            let frames = &self.views[idx].timeline.frames;
            for (id, _) in frames
                .iter()
                .zip(&states)
                .filter(|(_, s)| s.failed())
                .take(3)
            {
                let Loading::Failed { why, .. } = book(&self.archive_loads).of(id.name()) else {
                    continue;
                };
                ui.label(ws::text(
                    format!("{}: {why}", clock(Some(id))),
                    12.0,
                    t.warn,
                ));
            }
            if button(ui, true, format!("Retry {}", scans(failed))) {
                self.retry_missing(idx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Frame::*;
    use super::*;

    #[test]
    fn only_an_unbroken_run_of_ready_scans_is_played() {
        let f = [Ready, Ready, Idle, Ready, Ready, Ready, Decoded, Ready];
        assert_eq!(ready_run(&f, 0), Some((0, 1)));
        assert_eq!(ready_run(&f, 4), Some((3, 5)));
        assert_eq!(ready_run(&f, 2), None);
        // From a gap, or from a scan alone, the longest run.
        assert_eq!(playable(&f, 2), Some((3, 5)));
        assert_eq!(playable(&f, 7), Some((3, 5)));
        assert_eq!(playable(&f, 1), Some((0, 1)));
        assert_eq!(playable(&[Ready, Idle, Retry], 0), None);
        assert_eq!(playable(&[], 0), None);
    }

    #[test]
    fn the_summary_names_every_state_there_is() {
        let f = [
            Ready,
            Downloading,
            Queued,
            Queued,
            Retry,
            Unavailable,
            Decoded,
            Idle,
        ];
        assert_eq!(
            summary(&f),
            "1 of 8 ready, 1 decoded, 1 downloading, 2 queued, 1 to retry, 1 unavailable"
        );
        assert_eq!(summary(&[]), "No scans listed");
    }
}

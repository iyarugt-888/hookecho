//! The Tornado ID log window and its glue (`crate::tornado_log`).
//!
//! The map logs each volume's fused verdicts as it shows them, and the history explorer logs the
//! loop's scans it reads that the map never showed; the log is saved in the data folder every so
//! often and at exit. The window groups the verdicts into tornadoes, lists every verdict, and
//! charts activity over time, filtered by radar, tier and age. A pick takes the map there and can
//! open the history explorer on it.

use super::*;
use crate::tornado_log::{self as tlog, Entry, Filter, Log, Tornado};
use egui::{Color32, RichText};
use wxdata::tornado_id::Tier;

/// A changed log is saved at most this often (and at exit).
const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(20);
/// Verdicts listed at once in the "Every verdict" tab, newest first.
const LIST_MAX: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Tornadoes,
    Verdicts,
    Activity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Since {
    Day,
    #[default]
    Week,
    Month,
    All,
}

impl Since {
    const ALL: [Since; 4] = [Since::Day, Since::Week, Since::Month, Since::All];

    fn label(self) -> &'static str {
        match self {
            Since::Day => "Last 24 h",
            Since::Week => "Last 7 days",
            Since::Month => "Last 30 days",
            Since::All => "Everything",
        }
    }

    fn start(self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let days = match self {
            Since::Day => 1,
            Since::Week => 7,
            Since::Month => 30,
            Since::All => return None,
        };
        Some(now - chrono::Duration::days(days))
    }
}

#[derive(Debug, Default)]
struct LogUi {
    tab: Tab,
    site: Option<String>,
    min_tier: Option<Tier>,
    since: Since,
    /// The picked tornado: its radar and first verdict.
    picked: Option<(String, DateTime<Utc>)>,
    /// "Clear" was pressed once; a second press clears.
    clear_armed: bool,
}

/// A verdict as the map last logged it: tier, and the bits of its score, longitude and latitude.
type Signature = (Tier, u32, u64, u64);

/// What the app keeps for the log.
#[derive(Default)]
pub(crate) struct TornadoLog {
    pub open: bool,
    /// Read from the data folder on first use.
    log: Option<Log>,
    last_save: Option<wxdata::clock::Instant>,
    /// The map's last logged volume and its verdicts, so an unchanged frame costs nothing.
    last_seen: Option<(String, Vec<Signature>)>,
    ui: LogUi,
}

enum Action {
    /// Take the map to this verdict; with `explore`, open the history explorer on it too.
    Show {
        site: String,
        time: DateTime<Utc>,
        lon: f64,
        lat: f64,
        explore: bool,
    },
    Copy(String),
    Clear,
}

fn load() -> Log {
    #[cfg(not(any(target_arch = "wasm32", test)))]
    if let Some(text) = tlog::file().and_then(|f| std::fs::read_to_string(f).ok()) {
        return Log::parse(&text);
    }
    Log::default()
}

impl TornadoLog {
    fn log(&mut self) -> &mut Log {
        self.log.get_or_insert_with(load)
    }

    /// Save a changed log, at most every [`SAVE_EVERY`] unless `now`.
    fn save(&mut self, now: bool) {
        let due = now || self.last_save.is_none_or(|t| t.elapsed() >= SAVE_EVERY);
        let Some(log) = self.log.as_mut().filter(|l| l.dirty) else {
            return;
        };
        if !due {
            return;
        }
        log.dirty = false;
        self.last_save = Some(wxdata::clock::Instant::now());
        #[cfg(not(any(target_arch = "wasm32", test)))]
        if let Some(path) = tlog::file() {
            let text = log.to_text();
            let tmp = path.with_extension("jsonl.tmp");
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| std::fs::write(&tmp, text))
                .and_then(|_| std::fs::rename(&tmp, &path));
            if let Err(e) = written {
                log::warn!("could not save the Tornado ID log: {e}");
            }
        }
    }
}

fn entry_of(
    site: &str,
    volume: &str,
    time: DateTime<Utc>,
    id: &wxdata::tornado_id::TornadoId,
) -> Entry {
    Entry {
        site: site.to_owned(),
        volume: volume.to_owned(),
        time,
        tier: id.tier,
        score: id.score,
        lon: id.lon,
        lat: id.lat,
        vrot_ms: id.vrot_ms,
        min_cc: id.min_cc,
        logged_at: Utc::now(),
    }
}

/// The radar, volume time and verdicts to log from what the map shows, when they are the volume's
/// own fused verdicts: not the original pipeline's, and not ones held over or standing in.
fn loggable(
    lineage: &wxdata::detection_lineage::DetectionLineage,
) -> Option<(&str, DateTime<Utc>)> {
    use wxdata::detection_lineage::Pipeline;
    if lineage.pipeline != Pipeline::Fused || lineage.stand_in.is_some() {
        return None;
    }
    Some((lineage.site.as_deref()?, lineage.volume_time?))
}

impl HookEchoApp {
    /// Log the map's verdicts for a volume, when they are its own fused ones.
    pub(crate) fn log_tornado_verdicts(
        &mut self,
        lineage: &wxdata::detection_lineage::DetectionLineage,
        circs: &[wxdata::tornado_id::Circulation],
    ) {
        let Some((site, time)) = loggable(lineage) else {
            return;
        };
        let sig: Vec<Signature> = circs
            .iter()
            .map(|c| {
                (
                    c.id.tier,
                    c.id.score.to_bits(),
                    c.id.lon.to_bits(),
                    c.id.lat.to_bits(),
                )
            })
            .collect();
        let tl = &mut self.tornado_log;
        if tl
            .last_seen
            .as_ref()
            .is_some_and(|(v, s)| *v == lineage.volume && *s == sig)
        {
            return;
        }
        tl.last_seen = Some((lineage.volume.clone(), sig));
        let entries = circs
            .iter()
            .map(|c| entry_of(site, &lineage.volume, time, &c.id))
            .collect();
        tl.log().record(site, &lineage.volume, entries);
    }

    /// Log the verdicts in the history explorer's scans that the log has nothing for: the loop's
    /// earlier scans, read back. The map's own verdicts for a volume are kept over these.
    pub(super) fn log_explorer_verdicts(&mut self, site: &str) {
        let mut by_volume: std::collections::BTreeMap<(DateTime<Utc>, &str), Vec<Entry>> =
            Default::default();
        let now = Utc::now();
        for t in &self.tornado_history.tracks {
            for p in &t.points {
                let Some(tier) = p.tier else { continue };
                by_volume
                    .entry((p.time, p.volume.as_str()))
                    .or_default()
                    .push(Entry {
                        site: site.to_owned(),
                        volume: p.volume.clone(),
                        time: p.time,
                        tier,
                        score: p.score,
                        lon: p.lon,
                        lat: p.lat,
                        vrot_ms: p.vrot_ms,
                        min_cc: p.min_cc,
                        logged_at: now,
                    });
            }
        }
        let log = self.tornado_log.log();
        for ((_, volume), entries) in by_volume {
            let known = log
                .entries
                .iter()
                .any(|e| e.volume == volume && e.site == site);
            if !known {
                log.record(site, volume, entries);
            }
        }
    }

    /// Save the log if it changed (at most every so often), and at exit with `now`.
    pub(crate) fn save_tornado_log(&mut self, now: bool) {
        self.tornado_log.save(now);
    }

    pub(crate) fn open_tornado_log(&mut self) {
        self.tornado_log.open = true;
        self.tornado_log.ui.clear_armed = false;
    }

    pub(crate) fn tornado_log_window(&mut self, ctx: &egui::Context) {
        self.save_tornado_log(false);
        if !self.tornado_log.open {
            return;
        }
        let tz = self.active_tz();
        let metric = self.metric();
        let current = self.views[self.active].site.clone();
        let mut actions = Vec::new();
        let tl = &mut self.tornado_log;
        tl.log();
        let (Some(log), ui_state) = (tl.log.as_ref(), &mut tl.ui) else {
            return;
        };
        let mut open = true;
        egui::Window::new("Tornado ID log")
            .id(egui::Id::new("tornado_id_log"))
            .open(&mut open)
            .default_size([720.0, 560.0])
            .resizable(true)
            .show(ctx, |ui| {
                let view = LogView {
                    log,
                    tz,
                    metric,
                    current: current.as_deref(),
                    now: Utc::now(),
                };
                show(ui, &view, ui_state, &mut actions);
            });
        if !open {
            self.tornado_log.open = false;
        }
        for a in actions {
            self.tornado_log_action(a, ctx);
        }
    }

    fn tornado_log_action(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Show {
                site,
                time,
                lon,
                lat,
                explore,
            } => {
                if self.views[self.active].site.as_deref() != Some(site.as_str()) {
                    self.apply_palette(
                        PaletteAction::SetSite(super::actions::encode_site_id(&site)),
                        ctx,
                    );
                }
                self.apply_palette(PaletteAction::SeekTime(time.timestamp()), ctx);
                let cam = &mut self.views[self.active].camera;
                cam.center = crate::render::mercator::lonlat_to_world(lon, lat);
                cam.zoom = cam.zoom.max(9.0);
                if explore {
                    self.open_tornado_history(Some((time, lon, lat)));
                }
            }
            Action::Copy(text) => ctx.copy_text(text),
            Action::Clear => {
                let tl = &mut self.tornado_log;
                tl.log().clear();
                tl.last_seen = None;
                tl.ui.picked = None;
                tl.save(true);
            }
        }
    }
}

struct LogView<'a> {
    log: &'a Log,
    tz: Option<wxdata::tz::Tz>,
    metric: bool,
    current: Option<&'a str>,
    now: DateTime<Utc>,
}

fn speed(ms: f32, metric: bool) -> String {
    if metric {
        format!("{ms:.0} m/s")
    } else {
        format!("{:.0} mph", ms * 2.236_94)
    }
}

fn dist(km: f64, metric: bool) -> String {
    if metric {
        format!("{km:.1} km")
    } else {
        format!("{:.1} mi", km * 0.621_371)
    }
}

fn tier_ink(t: Tier) -> Color32 {
    super::detector_markers::tier_colour(t)
}

fn show(ui: &mut egui::Ui, view: &LogView<'_>, state: &mut LogUi, actions: &mut Vec<Action>) {
    let filter = Filter {
        site: state.site.clone(),
        min_tier: state.min_tier.unwrap_or(Tier::Possible),
        since: state.since.start(view.now),
    };
    let kept: Vec<&Entry> = view
        .log
        .entries
        .iter()
        .filter(|e| filter.keeps(e))
        .collect();
    let tornadoes = tlog::tornadoes(&kept);

    // Filters.
    let mut sites: Vec<&str> = view.log.entries.iter().map(|e| e.site.as_str()).collect();
    sites.sort_unstable();
    sites.dedup();
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt("tlog_site")
            .selected_text(state.site.as_deref().unwrap_or("All radars"))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.site, None, "All radars");
                if let Some(cur) = view.current.filter(|c| !sites.contains(c)) {
                    ui.selectable_value(&mut state.site, Some(cur.to_owned()), cur);
                }
                for s in &sites {
                    ui.selectable_value(&mut state.site, Some((*s).to_owned()), *s);
                }
            });
        egui::ComboBox::from_id_salt("tlog_tier")
            .selected_text(state.min_tier.map_or("Every tier", |t| t.label()))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.min_tier, None, "Every tier");
                for t in [Tier::Likely, Tier::Debris, Tier::Confirmed] {
                    ui.selectable_value(
                        &mut state.min_tier,
                        Some(t),
                        format!("{} or more", t.label()),
                    );
                }
            });
        egui::ComboBox::from_id_salt("tlog_since")
            .selected_text(state.since.label())
            .show_ui(ui, |ui| {
                for s in Since::ALL {
                    ui.selectable_value(&mut state.since, s, s.label());
                }
            });
        if let Some(cur) = view.current {
            if state.site.as_deref() != Some(cur)
                && ui.small_button(format!("Only {cur}")).clicked()
            {
                state.site = Some(cur.to_owned());
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        let radars = {
            let mut s: Vec<&str> = kept.iter().map(|e| e.site.as_str()).collect();
            s.sort_unstable();
            s.dedup();
            s.len()
        };
        ui.label(format!(
            "{} tornado{} \u{b7} {} verdict{} \u{b7} {} radar{}",
            tornadoes.len(),
            if tornadoes.len() == 1 { "" } else { "es" },
            kept.len(),
            if kept.len() == 1 { "" } else { "s" },
            radars,
            if radars == 1 { "" } else { "s" },
        ));
        for t in [Tier::Confirmed, Tier::Debris, Tier::Likely, Tier::Possible] {
            let n = tornadoes.iter().filter(|x| x.peak == t).count();
            if n > 0 {
                ui.label(RichText::new(format!("{n} {}", t.label())).color(tier_ink(t)));
            }
        }
    });
    ui.horizontal(|ui| {
        for (tab, label) in [
            (Tab::Tornadoes, "Tornadoes"),
            (Tab::Verdicts, "Every verdict"),
            (Tab::Activity, "Activity"),
        ] {
            if ui.selectable_label(state.tab == tab, label).clicked() {
                state.tab = tab;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let clear = if state.clear_armed {
                RichText::new("Click again to clear").color(Color32::from_rgb(230, 90, 80))
            } else {
                RichText::new("Clear log")
            };
            if ui
                .add_enabled(!view.log.entries.is_empty(), egui::Button::new(clear))
                .on_hover_text("Forget every logged verdict")
                .clicked()
            {
                if state.clear_armed {
                    actions.push(Action::Clear);
                    state.clear_armed = false;
                } else {
                    state.clear_armed = true;
                }
            }
            if ui
                .add_enabled(!kept.is_empty(), egui::Button::new("Copy CSV"))
                .on_hover_text("The verdicts shown, one row each, for a spreadsheet")
                .clicked()
            {
                actions.push(Action::Copy(tlog::csv(&kept)));
            }
        });
    });
    ui.separator();
    if view.log.entries.is_empty() {
        ui.add_space(8.0);
        ui.weak(
            "Nothing logged yet. Every fused Tornado ID verdict the map shows is logged here, \
             with those the history explorer finds reading back through the loop.",
        );
        return;
    }
    if kept.is_empty() {
        ui.weak("No verdicts match these filters.");
        return;
    }
    match state.tab {
        Tab::Tornadoes => tornado_tab(ui, view, &kept, &tornadoes, state, actions),
        Tab::Verdicts => verdict_tab(ui, view, &kept, actions),
        Tab::Activity => activity_tab(ui, view, &kept, &tornadoes),
    }
}

fn tornado_tab(
    ui: &mut egui::Ui,
    view: &LogView<'_>,
    kept: &[&Entry],
    tornadoes: &[Tornado],
    state: &mut LogUi,
    actions: &mut Vec<Action>,
) {
    let picked = state.picked.as_ref().and_then(|(site, first)| {
        tornadoes
            .iter()
            .find(|t| &t.site == site && t.first == *first)
    });
    let list_h = if picked.is_some() {
        (ui.available_height() * 0.5).max(140.0)
    } else {
        ui.available_height()
    };
    let mut pick = None;
    egui::ScrollArea::vertical()
        .id_salt("tlog_tornadoes")
        .max_height(list_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new("tlog_tornado_grid")
                .striped(true)
                .num_columns(9)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    for h in [
                        "Started", "Radar", "Lasted", "Peak", "Score", "Vrot", "Min CC", "Path",
                        "Scans",
                    ] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for t in tornadoes {
                        let on = picked.is_some_and(|p| p == t);
                        let when = crate::timefmt::fmt_date_clock(t.first, view.tz);
                        if ui.selectable_label(on, when).clicked() {
                            pick = Some(if on {
                                None
                            } else {
                                Some((t.site.clone(), t.first))
                            });
                        }
                        ui.label(&t.site);
                        ui.label(if t.first == t.last {
                            "one scan".to_owned()
                        } else {
                            super::tornado_history_window::duration(t.first, t.last)
                        });
                        ui.label(RichText::new(t.peak.label()).color(tier_ink(t.peak)));
                        ui.label(format!("{:.2}", t.peak_score));
                        ui.label(
                            t.peak_vrot_ms
                                .map_or("\u{2014}".into(), |v| speed(v, view.metric)),
                        );
                        ui.label(t.min_cc.map_or("\u{2014}".into(), |v| format!("{v:.2}")));
                        ui.label(dist(t.path_km, view.metric));
                        ui.label(t.verdicts.len().to_string());
                        ui.end_row();
                    }
                });
        });
    if let Some(p) = pick {
        state.picked = p;
    }
    let Some(t) = picked else {
        return;
    };
    ui.separator();
    let pts: Vec<&Entry> = t.verdicts.iter().map(|&i| kept[i]).collect();
    let live = pts.iter().filter(|e| e.live()).count();
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!(
            "{} \u{b7} {} \u{2013} {}",
            t.site,
            crate::timefmt::fmt_date_clock(t.first, view.tz),
            crate::timefmt::fmt_clock(t.last, view.tz, false)
        ));
        ui.label(RichText::new(t.peak.label()).color(tier_ink(t.peak)));
        ui.weak(if live == pts.len() {
            "logged live".to_owned()
        } else if live == 0 {
            "read back from the archive".to_owned()
        } else {
            format!("{live} of {} logged live", pts.len())
        });
    });
    let peak = pts
        .iter()
        .max_by(|a, b| a.tier.cmp(&b.tier).then(a.score.total_cmp(&b.score)))
        .copied();
    let last = pts.last().copied();
    ui.horizontal_wrapped(|ui| {
        if let Some(p) = peak {
            if ui
                .button("Show its peak on the map")
                .on_hover_text("Switch to its radar, step to that scan and centre the map there")
                .clicked()
            {
                actions.push(show_action(p, false));
            }
        }
        if let Some(p) = last {
            if ui.button("Last verdict").clicked() {
                actions.push(show_action(p, false));
            }
            if ui
                .button("Open in history explorer")
                .on_hover_text("Its stats, charts and projected path, read from the loop's scans")
                .clicked()
            {
                actions.push(show_action(p, true));
            }
        }
        if ui.button("Copy CSV").clicked() {
            actions.push(Action::Copy(tlog::csv(&pts)));
        }
    });
    score_strip(ui, view, &pts, actions);
}

fn show_action(e: &Entry, explore: bool) -> Action {
    Action::Show {
        site: e.site.clone(),
        time: e.time,
        lon: e.lon,
        lat: e.lat,
        explore,
    }
}

/// The tornado's score through time, a dot per verdict in its tier's colour; a click goes there.
fn score_strip(ui: &mut egui::Ui, view: &LogView<'_>, pts: &[&Entry], actions: &mut Vec<Action>) {
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else {
        return;
    };
    let w = ui.available_width().max(200.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 90.0), egui::Sense::click());
    let painter = ui.painter_at(rect);
    let vis = ui.visuals();
    painter.rect_filled(rect, 4.0, vis.extreme_bg_color);
    let inner = rect.shrink2(egui::vec2(10.0, 12.0));
    let span = (last.time - first.time).num_seconds().max(60) as f32;
    let x = |t: DateTime<Utc>| {
        inner.left() + inner.width() * ((t - first.time).num_seconds() as f32 / span)
    };
    let y = |s: f32| inner.bottom() - inner.height() * s.clamp(0.0, 1.0);
    for g in [0.25_f32, 0.5, 0.75] {
        painter.hline(
            inner.x_range(),
            y(g),
            egui::Stroke::new(1.0, vis.weak_text_color().gamma_multiply(0.25)),
        );
    }
    let line: Vec<egui::Pos2> = pts
        .iter()
        .map(|e| egui::pos2(x(e.time), y(e.score)))
        .collect();
    painter.add(egui::Shape::line(
        line.clone(),
        egui::Stroke::new(1.5, vis.text_color().gamma_multiply(0.6)),
    ));
    let hover = resp.hover_pos();
    let mut near: Option<(f32, &Entry)> = None;
    for (p, e) in line.iter().zip(pts) {
        painter.circle_filled(*p, 4.0, tier_ink(e.tier));
        if let Some(h) = hover {
            let d = (h.x - p.x).abs();
            if near.is_none_or(|(b, _)| d < b) {
                near = Some((d, e));
            }
        }
    }
    painter.text(
        inner.left_top() - egui::vec2(6.0, 10.0),
        egui::Align2::LEFT_TOP,
        "score",
        egui::FontId::proportional(10.0),
        vis.weak_text_color(),
    );
    for (t, align, px) in [
        (first.time, egui::Align2::LEFT_BOTTOM, inner.left()),
        (last.time, egui::Align2::RIGHT_BOTTOM, inner.right()),
    ] {
        painter.text(
            egui::pos2(px, rect.bottom() - 1.0),
            align,
            crate::timefmt::fmt_clock(t, view.tz, false),
            egui::FontId::proportional(10.0),
            vis.weak_text_color(),
        );
    }
    if let Some((_, e)) = near {
        let p = egui::pos2(x(e.time), y(e.score));
        painter.circle_stroke(p, 6.0, egui::Stroke::new(1.5, vis.strong_text_color()));
        let resp = resp.on_hover_text_at_pointer(format!(
            "{}\n{} \u{b7} score {:.2}{}{}\nClick to show it on the map",
            crate::timefmt::fmt_clock(e.time, view.tz, false),
            e.tier.label(),
            e.score,
            e.vrot_ms.map_or(String::new(), |v| format!(
                " \u{b7} Vrot {}",
                speed(v, view.metric)
            )),
            e.min_cc
                .map_or(String::new(), |v| format!(" \u{b7} CC {v:.2}")),
        ));
        if resp.clicked() {
            actions.push(show_action(e, false));
        }
    }
}

fn verdict_tab(ui: &mut egui::Ui, view: &LogView<'_>, kept: &[&Entry], actions: &mut Vec<Action>) {
    if kept.len() > LIST_MAX {
        ui.weak(format!(
            "The newest {LIST_MAX} of {}; Copy CSV has them all.",
            kept.len()
        ));
    }
    egui::ScrollArea::vertical()
        .id_salt("tlog_verdicts")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("tlog_verdict_grid")
                .striped(true)
                .num_columns(8)
                .spacing([12.0, 3.0])
                .show(ui, |ui| {
                    for h in [
                        "Scan", "Radar", "Tier", "Score", "Vrot", "Min CC", "Where", "",
                    ] {
                        ui.strong(h);
                    }
                    ui.end_row();
                    for e in kept.iter().rev().take(LIST_MAX) {
                        ui.label(crate::timefmt::fmt_date_clock(e.time, view.tz));
                        ui.label(&e.site);
                        ui.label(RichText::new(e.tier.label()).color(tier_ink(e.tier)));
                        ui.label(format!("{:.2}", e.score));
                        ui.label(
                            e.vrot_ms
                                .map_or("\u{2014}".into(), |v| speed(v, view.metric)),
                        );
                        ui.label(e.min_cc.map_or("\u{2014}".into(), |v| format!("{v:.2}")));
                        ui.label(format!("{:.3}, {:.3}", e.lat, e.lon))
                            .on_hover_text(if e.live() {
                                "Logged live"
                            } else {
                                "Read back from the archive"
                            });
                        if ui
                            .small_button("Go")
                            .on_hover_text(
                                "Switch to its radar, step to that scan and centre there",
                            )
                            .clicked()
                        {
                            actions.push(show_action(e, false));
                        }
                        ui.end_row();
                    }
                });
        });
}

/// Verdicts in each hour (or day, over a longer span), stacked by tier; and each radar's share.
fn activity_tab(ui: &mut egui::Ui, view: &LogView<'_>, kept: &[&Entry], tornadoes: &[Tornado]) {
    let (Some(first), Some(last)) = (kept.first(), kept.last()) else {
        return;
    };
    let span_h = (last.time - first.time).num_hours();
    let bucket_s: i64 = if span_h <= 48 { 3600 } else { 86_400 };
    let start = first.time.timestamp().div_euclid(bucket_s);
    let end = last.time.timestamp().div_euclid(bucket_s);
    let n = ((end - start + 1) as usize).min(400);
    let order = [Tier::Possible, Tier::Likely, Tier::Debris, Tier::Confirmed];
    let mut counts = vec![[0usize; 4]; n];
    for e in kept {
        let b = (e.time.timestamp().div_euclid(bucket_s) - start) as usize;
        if b < n {
            let k = order.iter().position(|t| *t == e.tier).unwrap_or(0);
            counts[b][k] += 1;
        }
    }
    let top = counts
        .iter()
        .map(|c| c.iter().sum::<usize>())
        .max()
        .unwrap_or(1)
        .max(1);
    ui.label(format!(
        "Verdicts per {}, by tier",
        if bucket_s == 3600 { "hour" } else { "day" }
    ));
    let w = ui.available_width().max(240.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 170.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let vis = ui.visuals();
    painter.rect_filled(rect, 4.0, vis.extreme_bg_color);
    let inner = rect.shrink2(egui::vec2(28.0, 16.0));
    let bw = inner.width() / n as f32;
    let hover_b = resp
        .hover_pos()
        .filter(|p| inner.x_range().contains(p.x))
        .map(|p| (((p.x - inner.left()) / bw) as usize).min(n - 1));
    for (i, c) in counts.iter().enumerate() {
        let x0 = inner.left() + i as f32 * bw;
        let mut y = inner.bottom();
        for (k, &cnt) in c.iter().enumerate() {
            if cnt == 0 {
                continue;
            }
            let h = inner.height() * cnt as f32 / top as f32;
            let r = egui::Rect::from_min_max(
                egui::pos2(x0 + bw * 0.1, y - h),
                egui::pos2(x0 + bw * 0.9, y),
            );
            let mut ink = tier_ink(order[k]);
            if hover_b.is_some_and(|b| b != i) {
                ink = ink.gamma_multiply(0.6);
            }
            painter.rect_filled(r, 1.0, ink);
            y -= h;
        }
    }
    painter.text(
        inner.left_top() - egui::vec2(22.0, 8.0),
        egui::Align2::LEFT_TOP,
        top.to_string(),
        egui::FontId::proportional(10.0),
        vis.weak_text_color(),
    );
    let at = |b: i64| DateTime::from_timestamp((start + b) * bucket_s, 0).unwrap_or(first.time);
    let label = |t: DateTime<Utc>| {
        if bucket_s == 3600 {
            crate::timefmt::fmt_date_clock(t, view.tz)
        } else {
            t.format("%b %-d").to_string()
        }
    };
    painter.text(
        egui::pos2(inner.left(), rect.bottom() - 2.0),
        egui::Align2::LEFT_BOTTOM,
        label(at(0)),
        egui::FontId::proportional(10.0),
        vis.weak_text_color(),
    );
    painter.text(
        egui::pos2(inner.right(), rect.bottom() - 2.0),
        egui::Align2::RIGHT_BOTTOM,
        label(at(n as i64 - 1)),
        egui::FontId::proportional(10.0),
        vis.weak_text_color(),
    );
    if let Some(b) = hover_b {
        let c = counts[b];
        let mut text = label(at(b as i64));
        for (k, t) in order.iter().enumerate().rev() {
            if c[k] > 0 {
                text.push_str(&format!("\n{} {}", c[k], t.label()));
            }
        }
        if c.iter().sum::<usize>() == 0 {
            text.push_str("\nnone");
        }
        resp.on_hover_text_at_pointer(text);
    }

    // By radar.
    ui.add_space(8.0);
    ui.label("By radar");
    let mut sites: Vec<&str> = kept.iter().map(|e| e.site.as_str()).collect();
    sites.sort_unstable();
    sites.dedup();
    egui::Grid::new("tlog_radar_grid")
        .striped(true)
        .num_columns(5)
        .spacing([14.0, 3.0])
        .show(ui, |ui| {
            for h in ["Radar", "Tornadoes", "Verdicts", "Strongest", "Last"] {
                ui.strong(h);
            }
            ui.end_row();
            for s in sites {
                let ts: Vec<&Tornado> = tornadoes.iter().filter(|t| t.site == s).collect();
                let v = kept.iter().filter(|e| e.site == s).count();
                let peak = ts.iter().map(|t| t.peak).max();
                let last = ts.iter().map(|t| t.last).max();
                ui.label(s);
                ui.label(ts.len().to_string());
                ui.label(v.to_string());
                match peak {
                    Some(p) => ui.label(RichText::new(p.label()).color(tier_ink(p))),
                    None => ui.label("\u{2014}"),
                };
                ui.label(last.map_or("\u{2014}".into(), |t| {
                    crate::timefmt::fmt_date_clock(t, view.tz)
                }));
                ui.end_row();
            }
        });

    // Longest-lived and farthest-travelled.
    ui.add_space(8.0);
    let longest = tornadoes.iter().max_by_key(|t| t.last - t.first);
    let farthest = tornadoes
        .iter()
        .max_by(|a, b| a.path_km.total_cmp(&b.path_km));
    let strongest = tornadoes
        .iter()
        .filter(|t| t.peak_vrot_ms.is_some())
        .max_by(|a, b| a.peak_vrot_ms.unwrap().total_cmp(&b.peak_vrot_ms.unwrap()));
    if let Some(t) = longest.filter(|t| t.last > t.first) {
        ui.label(format!(
            "Longest-lived: {} from {}, {}",
            t.site,
            crate::timefmt::fmt_date_clock(t.first, view.tz),
            super::tornado_history_window::duration(t.first, t.last)
        ));
    }
    if let Some(t) = farthest.filter(|t| t.path_km > 0.0) {
        ui.label(format!(
            "Longest path: {} from {}, {}",
            t.site,
            crate::timefmt::fmt_date_clock(t.first, view.tz),
            dist(t.path_km, view.metric)
        ));
    }
    if let Some(t) = strongest {
        ui.label(format!(
            "Strongest rotation: {} from {}, {}",
            t.site,
            crate::timefmt::fmt_date_clock(t.first, view.tz),
            speed(t.peak_vrot_ms.unwrap_or(0.0), view.metric)
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verdicts like a spring evening's at two radars: one long tornado that strengthens to debris,
    /// a brief one, and one a day earlier.
    fn sample() -> Log {
        let mut log = Log::default();
        let t0: DateTime<Utc> = "2013-05-20T19:56:00Z".parse().unwrap();
        let mut add = |site: &str, min: i64, lon: f64, lat: f64, tier: Tier, score: f32| {
            let time = t0 + chrono::Duration::minutes(min);
            let volume = format!("{site}{}", time.format("%Y%m%d_%H%M%S"));
            let mut entries: Vec<Entry> = log
                .entries
                .iter()
                .filter(|e| e.volume == volume)
                .cloned()
                .collect();
            entries.push(Entry {
                site: site.into(),
                volume: volume.clone(),
                time,
                tier,
                score,
                lon,
                lat,
                vrot_ms: Some(20.0 + 30.0 * score),
                min_cc: (tier >= Tier::Debris).then_some(0.55),
                logged_at: time + chrono::Duration::minutes(2),
            });
            log.record(site, &volume, entries);
        };
        let tiers = [
            Tier::Possible,
            Tier::Likely,
            Tier::Likely,
            Tier::Debris,
            Tier::Debris,
            Tier::Debris,
            Tier::Likely,
            Tier::Possible,
        ];
        for (i, tier) in tiers.into_iter().enumerate() {
            let i = i as i64;
            add(
                "KTLX",
                i * 4,
                -97.60 + 0.03 * i as f64,
                35.32 + 0.005 * i as f64,
                tier,
                0.35 + 0.07 * i.min(5) as f32,
            );
        }
        add("KTLX", 12, -96.90, 35.60, Tier::Possible, 0.32);
        add("KINX", 20, -96.40, 36.10, Tier::Likely, 0.6);
        add("KINX", 24, -96.37, 36.11, Tier::Likely, 0.62);
        add("KFDR", -24 * 60, -98.9, 34.6, Tier::Possible, 0.4);
        log
    }

    #[test]
    fn the_map_logs_its_own_fused_verdicts_only() {
        use wxdata::detection_lineage::{DetectionLineage, Pipeline};
        let mut tl = TornadoLog {
            log: Some(Log::default()),
            ..Default::default()
        };
        let lineage = |pipeline, stand_in| DetectionLineage {
            pipeline,
            algorithms: Vec::new(),
            site: Some("KTLX".into()),
            volume: "KTLX20130520_200000".into(),
            volume_time: "2013-05-20T20:00:00Z".parse().ok(),
            inputs: None,
            debris_inputs: None,
            earlier_passes: Vec::new(),
            counted_passes: Vec::new(),
            stand_in,
        };
        let circ = wxdata::tornado_id::Circulation {
            id: wxdata::tornado_id::TornadoId {
                lon: -97.5,
                lat: 35.3,
                tier: Tier::Likely,
                score: 0.6,
                terms: Vec::new(),
                vrot_ms: Some(35.0),
                min_cc: None,
                reasons: Vec::new(),
            },
            members: Vec::new(),
        };
        // A stand-in or the original pipeline's verdicts are not logged.
        assert!(loggable(&lineage(Pipeline::Original, None)).is_none());
        assert!(loggable(&lineage(Pipeline::Fused, Some("held"))).is_none());
        let fused = lineage(Pipeline::Fused, None);
        let (site, time) = loggable(&fused).unwrap();
        assert_eq!(site, "KTLX");
        let e = entry_of(site, "KTLX20130520_200000", time, &circ.id);
        assert!(tl.log().record(site, &e.volume.clone(), vec![e]));
        // Read back from an archive years later, not live.
        assert!(!tl.log().entries[0].live());
        // A light frame's same verdicts again change nothing.
        let e = entry_of(site, "KTLX20130520_200000", time, &circ.id);
        assert!(!tl.log().record(site, &e.volume.clone(), vec![e]));
    }

    #[test]
    fn sample_groups_as_expected() {
        let log = sample();
        let refs: Vec<&Entry> = log.entries.iter().collect();
        let t = tlog::tornadoes(&refs);
        assert_eq!(t.len(), 4, "{t:#?}");
        let long = t.iter().find(|t| t.verdicts.len() == 8).unwrap();
        assert_eq!(long.peak, Tier::Debris);
    }

    #[test]
    #[ignore = "gpu: writes the Tornado ID log window for review"]
    fn gpu_tornado_log_window() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-review");
        std::fs::create_dir_all(&root).unwrap();
        let gpu = crate::headless::ui::Snapshot::new().expect("GPU adapter for UI review");
        let log = sample();
        let now: DateTime<Utc> = "2013-05-20T22:00:00Z".parse().unwrap();
        let view = LogView {
            log: &log,
            tz: None,
            metric: false,
            current: Some("KTLX"),
            now,
        };
        let refs: Vec<&Entry> = log.entries.iter().collect();
        let long = tlog::tornadoes(&refs)
            .into_iter()
            .find(|t| t.verdicts.len() == 8)
            .unwrap();
        for (tab, name, h) in [
            (Tab::Tornadoes, "tornado-log-tornadoes.png", 620),
            (Tab::Verdicts, "tornado-log-verdicts.png", 520),
            (Tab::Activity, "tornado-log-activity.png", 560),
        ] {
            let mut state = LogUi {
                tab,
                picked: Some((long.site.clone(), long.first)),
                ..Default::default()
            };
            gpu.save(&root.join(name), 760, h, |ui| {
                let mut actions = Vec::new();
                egui::Frame::window(ui.style()).show(ui, |ui| {
                    ui.set_width(740.0);
                    ui.set_height(h as f32 - 30.0);
                    show(ui, &view, &mut state, &mut actions);
                });
            })
            .unwrap();
        }
    }
}

//! The Tornado ID log window and its glue (`crate::tornado_log`).
//!
//! The map logs each volume's fused verdicts as it shows them, and the history explorer logs the
//! loop's scans it reads that the map never showed; the log is saved in the data folder every so
//! often and at exit. The window groups the verdicts into tornadoes, lists every verdict, and
//! charts activity over time, filtered by radar, tier and age. A pick takes the map there and can
//! open the history explorer on it.

pub(crate) mod radar;

use super::*;
use crate::tornado_log::{self as tlog, Entry, Filter, Log, Tornado};
use egui::{Color32, Pos2, Rect, RichText};
use wxdata::tornado_id::Tier;

/// A changed log is saved at most this often (and at exit).
const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(20);
/// How recent a live Likely-or-stronger verdict marks the log's dock tab (minutes).
const ATTENTION_MIN: i64 = 30;
/// Narrower than this (a phone's sheet), the tables keep their telling columns only.
const NARROW_W: f32 = 480.0;

use crate::marker_words::short as tier_word;

/// A time in a tight column: the date only when it is not today's.
fn short_when(t: DateTime<Utc>, tz: Option<wxdata::tz::Tz>) -> String {
    short_when_at(t, tz, Utc::now())
}

/// [`short_when`] as of `now`. In a zone the zone is left off, for the column's heading to say
/// once ([`zone_note`]); in UTC its `Z` is short enough to keep.
fn short_when_at(t: DateTime<Utc>, tz: Option<wxdata::tz::Tz>, now: DateTime<Utc>) -> String {
    match tz {
        Some(tz) => {
            let (t, now) = (t.with_timezone(&tz), now.with_timezone(&tz));
            if t.date_naive() == now.date_naive() {
                t.format("%-I:%M %p").to_string()
            } else {
                t.format("%b %-d, %-I:%M %p").to_string()
            }
        }
        None if t.date_naive() == now.date_naive() => crate::timefmt::fmt_clock(t, None, false),
        None => format!("{}, {}", t.format("%b %-d"), t.format("%H:%MZ")),
    }
}

/// " (CDT)": the zone of the times under a heading, at `t`, the newest of them; nothing in UTC.
fn zone_note(tz: Option<wxdata::tz::Tz>, t: Option<DateTime<Utc>>) -> String {
    match (tz, t) {
        (Some(tz), Some(t)) => format!(" ({})", t.with_timezone(&tz).format("%Z")),
        _ => String::new(),
    }
}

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

/// Whether `shown` (the scan on the map) is before what `since` lists as of `now`.
fn older_than(since: Since, shown: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    match (since.start(now), shown) {
        (Some(start), Some(t)) => t < start,
        _ => false,
    }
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

#[derive(Debug)]
struct LogUi {
    tab: Tab,
    site: Option<String>,
    min_tier: Option<Tier>,
    since: Since,
    live_only: bool,
    /// The picked tornado: its radar and first verdict.
    picked: Option<(String, DateTime<Utc>)>,
    /// A tornado was just picked: on a short sheet, bring the top of its detail into view.
    reveal: bool,
    /// "Clear" was pressed once; a second press clears.
    clear_armed: bool,
    /// Draw the tornadoes shown on the map.
    on_map: bool,
    /// The tornado table's sort column, and whether descending.
    sort: (Col, bool),
}

impl Default for LogUi {
    fn default() -> Self {
        LogUi {
            tab: Tab::default(),
            site: None,
            min_tier: None,
            since: Since::default(),
            live_only: false,
            picked: None,
            reveal: false,
            clear_armed: false,
            on_map: true,
            // Newest first.
            sort: (Col::Started, true),
        }
    }
}

/// A column of the tornado table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Col {
    #[default]
    Started,
    Radar,
    Lasted,
    Peak,
    Score,
    Vrot,
    MinCc,
    Path,
    Scans,
}

impl Col {
    const ALL: [(Col, &'static str); 9] = [
        (Col::Started, "Started"),
        (Col::Radar, "Radar"),
        (Col::Lasted, "Lasted"),
        (Col::Peak, "Peak"),
        (Col::Score, "Score"),
        (Col::Vrot, "Vrot"),
        (Col::MinCc, "Min CC"),
        (Col::Path, "Path"),
        (Col::Scans, "Scans"),
    ];

    /// The order a first click sorts in: strongest, longest and newest first; radars A to Z and
    /// lowest CC (most debris-like) first.
    fn descending_first(self) -> bool {
        !matches!(self, Col::Radar | Col::MinCc)
    }
}

/// The tornadoes in table order.
fn sorted(tornadoes: &[Tornado], (col, desc): (Col, bool)) -> Vec<&Tornado> {
    let mut v: Vec<&Tornado> = tornadoes.iter().collect();
    v.sort_by(|a, b| {
        let o = match col {
            Col::Started => a.first.cmp(&b.first),
            Col::Radar => a.site.cmp(&b.site).then(a.first.cmp(&b.first)),
            Col::Lasted => (a.last - a.first).cmp(&(b.last - b.first)),
            Col::Peak => a
                .peak
                .cmp(&b.peak)
                .then(a.peak_score.total_cmp(&b.peak_score)),
            Col::Score => a.peak_score.total_cmp(&b.peak_score),
            // Missing values last either way.
            Col::Vrot => match (a.peak_vrot_ms, b.peak_vrot_ms) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                (x, y) => return x.is_none().cmp(&y.is_none()),
            },
            Col::MinCc => match (a.min_cc, b.min_cc) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                (x, y) => return x.is_none().cmp(&y.is_none()),
            },
            Col::Path => a.path_km.total_cmp(&b.path_km),
            Col::Scans => a.verdicts.len().cmp(&b.verdicts.len()),
        };
        if desc {
            o.reverse()
        } else {
            o
        }
    });
    v
}

/// A verdict as the map last logged it: tier, and the bits of its score, longitude and latitude.
type Signature = (Tier, u32, u64, u64);

/// Whether `log` holds a Likely-or-stronger verdict made live in the last [`ATTENTION_MIN`].
fn attention(log: &Log, now: DateTime<Utc>) -> bool {
    let since = now - chrono::Duration::minutes(ATTENTION_MIN);
    log.entries
        .iter()
        .rev()
        .take_while(|e| e.time >= since)
        .any(|e| e.tier >= Tier::Likely && e.live())
}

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
    /// The filtered verdicts grouped into tornadoes, kept until the log or the filter changes.
    grouped: Option<Grouped>,
    /// The radar at a verdict, when asked for.
    radar: radar::State,
}

#[cfg(test)]
impl TornadoLog {
    /// Hold `log` as if read from the data folder.
    pub(crate) fn hold_for_test(&mut self, log: Log) {
        self.log = Some(log);
    }
}

/// The verdicts a filter keeps, grouped into tornadoes.
struct Grouped {
    key: (u64, Filter),
    /// Indexes into the log's entries.
    kept: Vec<usize>,
    /// Their `verdicts` index into `kept`.
    tornadoes: Vec<Tornado>,
}

impl Grouped {
    fn new(log: &Log, filter: Filter) -> Self {
        let kept: Vec<usize> = (0..log.entries.len())
            .filter(|&i| filter.keeps(&log.entries[i]))
            .collect();
        let refs: Vec<&Entry> = kept.iter().map(|&i| &log.entries[i]).collect();
        let tornadoes = tlog::tornadoes(&refs);
        Grouped {
            key: (log.revision, filter),
            kept,
            tornadoes,
        }
    }

    fn entries<'a>(&self, log: &'a Log) -> Vec<&'a Entry> {
        self.kept.iter().map(|&i| &log.entries[i]).collect()
    }
}

impl LogUi {
    /// The filter its controls set; the age limit moves on by the minute.
    fn filter(&self, now: DateTime<Utc>) -> Filter {
        let minute = DateTime::from_timestamp(now.timestamp() - now.timestamp().rem_euclid(60), 0)
            .unwrap_or(now);
        Filter {
            site: self.site.clone(),
            min_tier: self.min_tier.unwrap_or(Tier::Possible),
            since: self.since.start(minute),
            live_only: self.live_only,
        }
    }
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
    /// Save a file: its default name, extension and contents.
    Save(String, &'static str, String),
    /// Share a text summary through the platform's share sheet, or copy it where there is none.
    Share(String),
    Clear,
    /// Show the radar at this verdict (see [`radar`]), or hide it.
    Radar(Option<radar::Key>),
}

/// `localStorage` key holding the web build's log, as the desktop's file holds it.
#[cfg(all(target_arch = "wasm32", not(test)))]
const WEB_KEY: &str = "hookecho-tornado-id-log";

fn load() -> Log {
    #[cfg(not(any(target_arch = "wasm32", test)))]
    if let Some(text) = tlog::file().and_then(|f| std::fs::read_to_string(f).ok()) {
        return Log::parse(&text);
    }
    #[cfg(all(target_arch = "wasm32", not(test)))]
    if let Some(text) =
        crate::settings::local_storage().and_then(|s| s.get_item(WEB_KEY).ok().flatten())
    {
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
        // The web has no data folder: the newest verdicts go in `localStorage`, so the log is
        // kept across visits there too.
        #[cfg(all(target_arch = "wasm32", not(test)))]
        if let Some(store) = crate::settings::local_storage() {
            if let Err(e) = store.set_item(WEB_KEY, &log.to_text_newest(tlog::WEB_MAX_ENTRIES)) {
                log::warn!("could not save the Tornado ID log: {e:?}");
            }
        }
    }
}

fn entry_of(
    site: &str,
    volume: &str,
    time: DateTime<Utc>,
    id: &wxdata::tornado_id::TornadoId,
    analysed: &[wxdata::llsd_analyst::Analysed],
) -> Entry {
    // The analysed circulation under the verdict: the column it was made from.
    let width = analysed
        .iter()
        .map(|a| {
            let c = &a.tracked.column;
            (
                crate::geo::great_circle([c.lon, c.lat], [id.lon, id.lat]).0,
                a,
            )
        })
        .filter(|(km, _)| *km <= 3.0)
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .and_then(|(_, a)| tlog::width::of_analysed(a));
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
        width,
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
        // The fused pipeline's analysis of this same volume, for each verdict's width.
        let analysed: &[wxdata::llsd_analyst::Analysed] = match &self.llsd_cache {
            Some((key, a, _)) if key.1 == lineage.volume => a,
            _ => &[],
        };
        let entries = circs
            .iter()
            .map(|c| entry_of(site, &lineage.volume, time, &c.id, analysed))
            .collect();
        let tl = &mut self.tornado_log;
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
                        width: p.width,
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

    /// Take a finished radar picture, and start the one asked for (see [`radar`]): from the
    /// decode cache, else the volume fetched (from disk, or the archive), made off the UI thread.
    fn tornado_log_radar(&mut self, ctx: &egui::Context) {
        self.tornado_log.radar.receive(ctx);
        let Some(key) = self.tornado_log.radar.to_start() else {
            if self.tornado_log.radar.pending.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
            return;
        };
        let tables = radar::MOMENTS
            .map(|m| crate::colormap::effective_table(&self.palettes, m, self.settings.theme));
        let cached = self.scan_cache.peek(&key.volume).cloned();
        let (tx, rx) = std::sync::mpsc::channel();
        self.tornado_log.radar.pending = Some((key.clone(), rx));
        let repaint = ctx.clone();
        self.spawner.spawn(async move {
            let scan = match cached {
                Some(scan) => Ok(scan),
                None => wxdata::task::timeout(
                    VOLUME_TIMEOUT,
                    crate::volume::fetch(
                        wxdata::level2::Identifier::new(key.volume.clone()),
                        true,
                        crate::paths::cache_dir(),
                    ),
                )
                .await
                .unwrap_or_else(Err)
                .map(Arc::new),
            };
            let got = scan
                .map(|scan| radar::render(&scan, key.lon, key.lat, &tables))
                .map_err(|e| format!("the scan could not be loaded ({e})"));
            let _ = tx.send(got);
            repaint.request_repaint();
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }

    /// Save the log if it changed (at most every so often), and at exit with `now`.
    pub(crate) fn save_tornado_log(&mut self, now: bool) {
        self.tornado_log.save(now);
    }

    /// Open the log filtered to one radar.
    pub(crate) fn open_tornado_log_at(&mut self, site: Option<String>) {
        self.open_tornado_log();
        // Asked for from a scan older than the time filter (an archived case), the log opens on
        // everything, so that scan's verdicts are among those listed.
        let shown = self.views[self.active]
            .timeline
            .current()
            .and_then(|f| f.date_time());
        let ui = &mut self.tornado_log.ui;
        if older_than(ui.since, shown, Utc::now()) {
            ui.since = Since::All;
        }
        ui.site = site;
        ui.tab = Tab::Tornadoes;
    }

    /// Whether the log holds a Likely-or-stronger verdict made live in the last half hour: its
    /// dock tab is marked, so it is seen with the log docked behind another window.
    pub(crate) fn tornado_log_attention(&self, now: DateTime<Utc>) -> bool {
        self.tornado_log
            .log
            .as_ref()
            .is_some_and(|log| attention(log, now))
    }

    pub(crate) fn open_tornado_log(&mut self) {
        // In the workstation layouts it is a dock window: brought to the front of its dock.
        if self.workstation_chrome() {
            self.dock.bring_forward(chrome::DockWin::TornadoLog);
        }
        self.tornado_log.open = true;
        self.tornado_log.ui.clear_armed = false;
    }

    /// Once a frame: save a changed log now and then, and while the window is open keep its
    /// grouping current. In the workstation layouts it is a dock window, open while that is;
    /// in the classic layouts it is a floating window drawn here.
    pub(crate) fn tornado_log_window(&mut self, ctx: &egui::Context) {
        self.save_tornado_log(false);
        let docked = self.workstation_chrome();
        if docked {
            self.tornado_log.open = self.dock.tornado_log.open;
        }
        if !self.tornado_log.open {
            return;
        }
        self.refresh_tornado_log_groups();
        if docked {
            return;
        }
        let mut open = true;
        egui::Window::new("Tornado ID log")
            .id(egui::Id::new("tornado_id_log"))
            .open(&mut open)
            .default_size([720.0, 560.0])
            .resizable(true)
            .show(ctx, |ui| self.tornado_log_contents(ui, ctx));
        if !open {
            self.tornado_log.open = false;
        }
    }

    /// Regroup the log's verdicts when the log or the filter changed.
    fn refresh_tornado_log_groups(&mut self) {
        let now = Utc::now();
        let tl = &mut self.tornado_log;
        let filter = tl.ui.filter(now);
        let log = tl.log.get_or_insert_with(load);
        let key = (log.revision, filter);
        if tl.grouped.as_ref().is_none_or(|g| g.key != key) {
            tl.grouped = Some(Grouped::new(log, key.1));
        }
    }

    /// The log's contents, in a floating window or a dock (`chrome::dock::tornado`), and what
    /// was asked of it done.
    pub(crate) fn tornado_log_contents(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        self.refresh_tornado_log_groups();
        self.tornado_log_radar(ctx);
        let tz = self.active_tz();
        let metric = self.metric();
        let current = self.views[self.active].site.clone();
        let mut actions = Vec::new();
        let tl = &mut self.tornado_log;
        let (Some(log), Some(grouped), ui_state) =
            (tl.log.as_ref(), tl.grouped.as_ref(), &mut tl.ui)
        else {
            return;
        };
        let view = LogView {
            log,
            grouped,
            tz,
            metric,
            current: current.as_deref(),
            tiles: Some(&self.vtiles),
            radar: &tl.radar,
        };
        show(ui, &view, ui_state, &mut actions);
        for a in actions {
            self.tornado_log_action(a, ctx);
        }
    }

    /// The listed tornadoes' paths on the map, faint, with the picked one drawn strong and each
    /// labelled with its start time.
    pub(crate) fn paint_tornado_log(
        &self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        let tl = &self.tornado_log;
        if !tl.open || !tl.ui.on_map || idx != self.active {
            return;
        }
        let (Some(log), Some(g)) = (tl.log.as_ref(), tl.grouped.as_ref()) else {
            return;
        };
        if g.key.0 != log.revision {
            return;
        }
        let kept = g.entries(log);
        let screen = |e: &Entry| {
            let (sx, sy) =
                cam.world_to_screen(crate::render::mercator::lonlat_to_world(e.lon, e.lat), vp);
            egui::pos2(prect.left() + sx, prect.top() + sy)
        };
        let tz = self.active_tz();
        let halo = Color32::from_black_alpha(150);
        let font = egui::FontId::proportional(11.0);
        let picked = tl.ui.picked.as_ref();
        let mut labels: Vec<egui::Rect> = Vec::new();
        // The picked one last, on top.
        let mut order: Vec<&Tornado> = g.tornadoes.iter().collect();
        let is_picked = |t: &Tornado| picked.is_some_and(|(s, f)| *s == t.site && *f == t.first);
        order.sort_by_key(|t| is_picked(t));
        // Where a tornado's label goes: left of its start, ending just above it.
        // Every path on the map, as its points and legs, for labels to keep off all of them.
        let paths: Vec<Vec<egui::Pos2>> = g
            .tornadoes
            .iter()
            .map(|t| {
                t.verdicts
                    .iter()
                    .map(|&i| screen(kept[i]))
                    .collect::<Vec<_>>()
            })
            // Only those on screen: a long log's others are no label's concern.
            .filter(|pts| pts.iter().any(|p| prect.expand(40.0).contains(*p)))
            .collect();
        let label = |t: &Tornado| {
            let at = screen(kept[*t.verdicts.first()?]);
            // Compact, as the narrow tables give a time, with its zone: a phone's map is narrow.
            let when = match tz {
                Some(z) => format!(
                    "{} {}",
                    short_when(t.first, tz),
                    t.first.with_timezone(&z).format("%Z")
                ),
                None => short_when(t.first, None),
            };
            let text = format!("{when} \u{b7} {}", crate::marker_words::title(t.peak));
            let size = painter
                .layout_no_wrap(text.clone(), font.clone(), Color32::WHITE)
                .size();
            let rect = place_label(at, size, prect, &paths);
            Some((text, rect.right_bottom(), rect))
        };
        // The picked one's label has its place first; others in its way give way.
        if let Some(t) = order.last().filter(|t| is_picked(t)) {
            labels.extend(label(t).map(|(_, _, r)| r));
        }
        for t in order {
            let strong = is_picked(t);
            let pts: Vec<egui::Pos2> = t.verdicts.iter().map(|&i| screen(kept[i])).collect();
            if !pts.iter().any(|p| prect.expand(40.0).contains(*p)) {
                continue;
            }
            let alpha = if strong { 1.0 } else { 0.55 };
            let width = if strong { 3.0 } else { 2.0 };
            for (k, w) in pts.windows(2).enumerate() {
                let ink = tier_ink(kept[t.verdicts[k + 1]].tier).gamma_multiply(alpha);
                painter.line_segment([w[0], w[1]], egui::Stroke::new(width + 2.0, halo));
                painter.line_segment([w[0], w[1]], egui::Stroke::new(width, ink));
            }
            for (k, p) in pts.iter().enumerate() {
                let ink = tier_ink(kept[t.verdicts[k]].tier).gamma_multiply(alpha);
                painter.circle_filled(*p, if strong { 4.0 } else { 2.5 }, ink);
            }
            // A label at its start, unless another is in the way.
            let Some((text, pos, rect)) = label(t) else {
                continue;
            };
            if !strong && labels.iter().any(|l| l.expand(2.0).intersects(rect)) {
                continue;
            }
            labels.push(rect);
            let ink = tier_ink(t.peak).gamma_multiply(alpha.max(0.8));
            for d in [egui::vec2(1.0, 1.0), egui::vec2(-1.0, -1.0)] {
                painter.text(
                    pos + d,
                    egui::Align2::RIGHT_BOTTOM,
                    &text,
                    font.clone(),
                    halo,
                );
            }
            painter.text(pos, egui::Align2::RIGHT_BOTTOM, text, font.clone(), ink);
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
                } else {
                    self.dock.reveal_map();
                }
            }
            Action::Copy(text) => ctx.copy_text(text),
            Action::Save(name, ext, text) => self.save_tornado_track(&name, ext, &text),
            Action::Share(text) => self.share_tornado(text, ctx),
            Action::Radar(key) => {
                self.tornado_log.radar.want = key;
                self.tornado_log_radar(ctx);
            }
            Action::Clear => {
                let tl = &mut self.tornado_log;
                tl.log().clear();
                tl.last_seen = None;
                tl.ui.picked = None;
                tl.grouped = None;
                tl.save(true);
            }
        }
    }
}

impl HookEchoApp {
    /// Save an exported tornado track, and say where.
    pub(crate) fn save_tornado_track(&mut self, name: &str, ext: &str, text: &str) {
        match crate::dialog::save_bytes(name, ext, text.as_bytes()) {
            crate::dialog::Saved::Where(w) => {
                self.toast(ToastKind::Success, format!("Track saved to {w}"))
            }
            crate::dialog::Saved::Failed(e) => {
                self.toast(ToastKind::Error, format!("Track export failed: {e}"))
            }
            crate::dialog::Saved::Cancelled => {}
        }
    }

    /// Hand a tornado's summary to the share sheet, or copy it where there is none.
    pub(crate) fn share_tornado(&mut self, text: String, ctx: &egui::Context) {
        if !crate::platform::share_text("Tornado ID", &text) {
            ctx.copy_text(text);
            self.toast(ToastKind::Info, "Summary copied");
        }
    }
}

struct LogView<'a> {
    log: &'a Log,
    grouped: &'a Grouped,
    tz: Option<wxdata::tz::Tz>,
    metric: bool,
    current: Option<&'a str>,
    /// The basemap's loaded tiles, for the roads and towns under the path map.
    tiles: Option<&'a crate::vector_tiles::VectorTileManager>,
    /// The radar at a verdict, as far as it is made.
    radar: &'a radar::State,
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

/// Below this height (a phone's sheet) the log scrolls as a whole, its parts without scrolls of
/// their own: under the filters they would be left a sliver.
const SHORT_H: f32 = 520.0;

fn show(ui: &mut egui::Ui, view: &LogView<'_>, state: &mut LogUi, actions: &mut Vec<Action>) {
    if ui.available_height() < SHORT_H {
        egui::ScrollArea::vertical()
            .id_salt("tlog_body")
            .auto_shrink([false, false])
            .show(ui, |ui| show_body(ui, view, state, actions, true));
    } else {
        show_body(ui, view, state, actions, false);
    }
}

fn show_body(
    ui: &mut egui::Ui,
    view: &LogView<'_>,
    state: &mut LogUi,
    actions: &mut Vec<Action>,
    short: bool,
) {
    let kept = view.grouped.entries(view.log);
    let tornadoes = &view.grouped.tornadoes;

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
            .selected_text(
                state
                    .min_tier
                    .map_or("Every tier", crate::marker_words::title),
            )
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.min_tier, None, "Every tier");
                for t in [Tier::Likely, Tier::Debris, Tier::Confirmed] {
                    ui.selectable_value(
                        &mut state.min_tier,
                        Some(t),
                        format!("{} or more", crate::marker_words::title(t)),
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
        ui.checkbox(&mut state.live_only, "Live only")
            .on_hover_text("Only verdicts made while the scan was current, not read back later");
        ui.checkbox(&mut state.on_map, "Draw on map")
            .on_hover_text("The tornadoes listed, as paths on the map while this window is open");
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
        // Non-breaking spaces keep each count with its word when a narrow window wraps the line
        // ("4" at one line's end and "Possible tornado" at the next's read as two things).
        ui.label(format!(
            "{}\u{a0}tornado{} \u{b7} {}\u{a0}verdict{} \u{b7} {}\u{a0}radar{}",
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
                ui.label(
                    RichText::new(format!(
                        "{n}\u{a0}{}",
                        crate::marker_words::title(t).replace(' ', "\u{a0}")
                    ))
                    .color(tier_ink(t)),
                );
            }
        }
    });
    // Narrow, the buttons go under the tabs rather than sitting over them at the right.
    let narrow = ui.available_width() < NARROW_W;
    ui.horizontal_wrapped(|ui| {
        for (tab, label) in [
            (Tab::Tornadoes, "Tornadoes"),
            (Tab::Verdicts, "Every verdict"),
            (Tab::Activity, "Activity"),
        ] {
            if ui.selectable_label(state.tab == tab, label).clicked() {
                state.tab = tab;
            }
        }
        let copy = |ui: &mut egui::Ui, actions: &mut Vec<Action>| {
            if ui
                .add_enabled(!kept.is_empty(), egui::Button::new("Copy CSV"))
                .on_hover_text("The verdicts shown, one row each, for a spreadsheet")
                .clicked()
            {
                actions.push(Action::Copy(tlog::csv(&kept)));
            }
        };
        // Copy first, reading along the row; at the right, Clear outermost.
        let mut buttons = |ui: &mut egui::Ui| {
            if narrow {
                copy(ui, actions);
            }
            let clear = if state.clear_armed {
                RichText::new(format!(
                    "{} again to clear",
                    super::tornado_history_window::tap(ui)
                ))
                .color(Color32::from_rgb(230, 90, 80))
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
            if !narrow {
                copy(ui, actions);
            }
        };
        if narrow {
            // A row of their own, together: wrapped after the tabs, Clear was left alone below.
            ui.end_row();
            buttons(ui);
        } else {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), buttons);
        }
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
        // Studying an archived case, its verdicts are older than "Last 7 days": say so, with
        // the way to them, rather than only that nothing matches.
        let mut wider = view.grouped.key.1.clone();
        wider.since = None;
        let older = view.log.entries.iter().filter(|e| wider.keeps(e)).count();
        if older > 0 && state.since != Since::All {
            ui.horizontal_wrapped(|ui| {
                ui.weak(format!(
                    "Nothing in the {}; {older} older verdict{} match{}.",
                    state.since.label().to_lowercase(),
                    if older == 1 { "" } else { "s" },
                    if older == 1 { "es" } else { "" }
                ));
                if ui.button("Show everything").clicked() {
                    state.since = Since::All;
                }
            });
        } else {
            ui.weak("No verdicts match these filters.");
        }
        return;
    }
    match state.tab {
        Tab::Tornadoes => tornado_tab(ui, view, &kept, tornadoes, state, actions, short),
        Tab::Verdicts => verdict_tab(ui, view, &kept, actions, short),
        Tab::Activity if short => activity_tab(ui, view, &kept, tornadoes),
        Tab::Activity => {
            egui::ScrollArea::vertical()
                .id_salt("tlog_activity")
                .auto_shrink([false, false])
                .show(ui, |ui| activity_tab(ui, view, &kept, tornadoes));
        }
    }
}

fn tornado_tab(
    ui: &mut egui::Ui,
    view: &LogView<'_>,
    kept: &[&Entry],
    tornadoes: &[Tornado],
    state: &mut LogUi,
    actions: &mut Vec<Action>,
    short: bool,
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
    // Filtered to one radar, its column would say the same on every row.
    let one_radar = state.site.is_some();
    let narrow = ui.available_width() < NARROW_W;
    // On a phone's sheet the table keeps the columns that tell tornadoes apart; the picked
    // one's detail below, and Copy CSV, have the rest.
    let cols: Vec<(Col, &str)> = Col::ALL
        .into_iter()
        .filter(|(c, _)| !(one_radar && *c == Col::Radar))
        .filter(|(c, _)| {
            !narrow
                || matches!(
                    c,
                    Col::Started | Col::Radar | Col::Peak | Col::Lasted | Col::Score
                )
        })
        .collect();
    // Short, the log scrolls as a whole (`show`): the list only sideways.
    egui::ScrollArea::new([true, !short])
        .id_salt("tlog_tornadoes")
        .max_height(list_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new("tlog_tornado_grid")
                .striped(true)
                .num_columns(cols.len())
                .spacing([if narrow { 8.0 } else { 12.0 }, 4.0])
                .show(ui, |ui| {
                    let zone = zone_note(view.tz, kept.last().map(|e| e.time));
                    for &(col, h) in &cols {
                        let on = state.sort.0 == col;
                        let h = if narrow && col == Col::Started {
                            format!("{h}{zone}")
                        } else {
                            h.to_owned()
                        };
                        let arrow = match (on, state.sort.1) {
                            (false, _) => "",
                            (true, true) => " \u{25bc}",
                            (true, false) => " \u{25b2}",
                        };
                        if ui
                            .selectable_label(on, RichText::new(format!("{h}{arrow}")).strong())
                            .on_hover_text("Sort by this; again to reverse")
                            .clicked()
                        {
                            state.sort = if on {
                                (col, !state.sort.1)
                            } else {
                                (col, col.descending_first())
                            };
                        }
                    }
                    ui.end_row();
                    for t in sorted(tornadoes, state.sort) {
                        let on = picked.is_some_and(|p| p == t);
                        for &(col, _) in &cols {
                            match col {
                                Col::Started => {
                                    let when = if narrow {
                                        short_when(t.first, view.tz)
                                    } else {
                                        crate::timefmt::fmt_date_clock(t.first, view.tz)
                                    };
                                    if ui.selectable_label(on, when).clicked() {
                                        pick = Some(if on {
                                            None
                                        } else {
                                            Some((t.site.clone(), t.first))
                                        });
                                    }
                                }
                                Col::Radar => {
                                    ui.label(&t.site);
                                }
                                Col::Lasted => {
                                    ui.label(if t.first == t.last {
                                        "one scan".to_owned()
                                    } else {
                                        super::tornado_history_window::duration(t.first, t.last)
                                    });
                                }
                                Col::Peak => {
                                    let name = if narrow {
                                        tier_word(t.peak)
                                    } else {
                                        crate::marker_words::title(t.peak)
                                    };
                                    ui.label(RichText::new(name).color(tier_ink(t.peak)));
                                }
                                Col::Score => {
                                    ui.label(format!("{:.2}", t.peak_score));
                                }
                                Col::Vrot => {
                                    ui.label(
                                        t.peak_vrot_ms
                                            .map_or("\u{2014}".into(), |v| speed(v, view.metric)),
                                    );
                                }
                                Col::MinCc => {
                                    ui.label(
                                        t.min_cc.map_or("\u{2014}".into(), |v| format!("{v:.2}")),
                                    );
                                }
                                Col::Path => {
                                    ui.label(dist(t.path_km, view.metric));
                                }
                                Col::Scans => {
                                    ui.label(t.verdicts.len().to_string());
                                }
                            }
                        }
                        ui.end_row();
                    }
                });
        });
    // The detail below is still the earlier pick's this frame; it is revealed from the next.
    let just_picked = pick.is_some();
    if let Some(p) = pick {
        state.reveal = p.is_some();
        state.picked = p;
        ui.ctx().request_repaint();
    }
    let Some(t) = picked else {
        return;
    };
    ui.separator();
    if short {
        // On a phone's half sheet the detail starts below the list, out of sight: scroll just
        // far enough to show its heading, so a tap visibly opens something.
        let top = ui.cursor().min;
        tornado_detail(ui, view, kept, t, actions);
        if !just_picked && std::mem::take(&mut state.reveal) {
            let bottom = (top.y + 90.0).min(ui.min_rect().bottom());
            ui.scroll_to_rect(
                Rect::from_min_max(top, Pos2::new(top.x + 1.0, bottom)),
                None,
            );
        }
    } else {
        state.reveal = false;
        // Its detail scrolls under the list, which stays put.
        egui::ScrollArea::vertical()
            .id_salt("tlog_detail")
            .auto_shrink([false, false])
            .show(ui, |ui| tornado_detail(ui, view, kept, t, actions));
    }
}

/// The picked tornado: what it was, where to go, its scores, path and events.
fn tornado_detail(
    ui: &mut egui::Ui,
    view: &LogView<'_>,
    kept: &[&Entry],
    t: &Tornado,
    actions: &mut Vec<Action>,
) {
    let pts: Vec<&Entry> = t.verdicts.iter().map(|&i| kept[i]).collect();
    let live = pts.iter().filter(|e| e.live()).count();
    // In UTC on a phone, "May 20, 19:56Z" rather than the full date, as its table gives it.
    let start = if view.tz.is_none() && ui.available_width() < NARROW_W {
        format!(
            "{}, {}",
            t.first.format("%b %-d"),
            crate::timefmt::fmt_clock(t.first, None, false)
        )
    } else {
        crate::timefmt::fmt_date_clock(t.first, view.tz)
    };
    // A narrow sheet wraps at the dot and the dash, never inside a time or "Possible debris".
    let whole = |s: &str| s.replace(' ', "\u{a0}");
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!(
            "{} \u{b7} {} \u{2013} {}",
            t.site,
            whole(&start),
            whole(&crate::timefmt::fmt_clock(t.last, view.tz, false))
        ));
        ui.label(RichText::new(whole(crate::marker_words::title(t.peak))).color(tier_ink(t.peak)));
        ui.weak(if live == pts.len() {
            "logged live".to_owned()
        } else if live == 0 {
            "read back from the archive".to_owned()
        } else {
            format!("{live} of {} logged live", pts.len())
        });
    });
    if let Some(w) = t.width {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Width {}", w.text(view.metric)));
            ui.weak(format!("radar estimate, from its {}", w.basis.label()))
                .on_hover_text(
                    "The widest it may have been, estimated from the size of its debris signature \
                     (or its rotation, where it had none). Not a surveyed damage path; \"under\" \
                     means the beam was too wide to see more.",
                );
        });
    }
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
        ui.menu_button("Export track", |ui| {
            let stem = tlog::track::file_stem(t);
            if ui
                .button("GeoJSON")
                .on_hover_text("Its path and verdicts, for GIS")
                .clicked()
            {
                actions.push(Action::Save(
                    format!("{stem}.geojson"),
                    "geojson",
                    tlog::track::geojson(t, &pts),
                ));
                ui.close();
            }
            if ui
                .button("KML")
                .on_hover_text("Its path and verdicts, for Google Earth and mapping apps")
                .clicked()
            {
                actions.push(Action::Save(
                    format!("{stem}.kml"),
                    "kml",
                    tlog::track::kml(t, &pts),
                ));
                ui.close();
            }
        });
        if ui
            .button("Share")
            .on_hover_text("Send a summary of it to another app")
            .clicked()
        {
            actions.push(Action::Share(tlog::track::summary(t, &pts, view.tz)));
        }
    });
    // What can be seen of the column: a dock clips what runs past it.
    let w = ui.available_width().min(ui.clip_rect().width() - 8.0);
    if w >= 560.0 {
        ui.horizontal_top(|ui| {
            ui.allocate_ui(egui::vec2(w * 0.62, 150.0), |ui| {
                score_strip(ui, view, &pts, actions)
            });
            ui.allocate_ui(egui::vec2(w * 0.38 - 8.0, 150.0), |ui| {
                path_map(ui, view, &pts, actions)
            });
        });
    } else {
        score_strip(ui, view, &pts, actions);
        path_map(ui, view, &pts, actions);
    }
    radar::section(ui, view.radar, &pts, view.tz, actions);
    log_events(ui, view, &pts, actions);
}

/// Where a tornado's label of `size` goes on the map, by its start `at`: up and left of it, as
/// on a desktop, else (a phone's narrow map, an edge) below it to the left, below to the right,
/// or above to the right, a little further off where nearer would touch the `path`. Each is kept
/// inside `bounds`; of those the one over least of the `paths` drawn (its own and others'), the
/// earliest of equals.
fn place_label(
    at: egui::Pos2,
    size: egui::Vec2,
    bounds: egui::Rect,
    paths: &[Vec<egui::Pos2>],
) -> egui::Rect {
    let inner = bounds.shrink(4.0);
    let (gap, far) = (6.0, 16.0);
    let candidates = [
        egui::vec2(-gap - size.x, -gap - size.y),
        egui::vec2(-gap - size.x, gap),
        egui::vec2(gap, gap),
        egui::vec2(gap, -gap - size.y),
        egui::vec2(-gap - size.x, far),
        egui::vec2(gap, far),
        egui::vec2(gap, -far - size.y),
    ]
    .map(|d| {
        let r = egui::Rect::from_min_size(at + d, size);
        let dx = (inner.left() - r.left()).max(0.0) - (r.right() - inner.right()).max(0.0);
        let dy = (inner.top() - r.top()).max(0.0) - (r.bottom() - inner.bottom()).max(0.0);
        r.translate(egui::vec2(dx, dy))
    });
    // How much of the paths a label would cover: their points, and the middles of their legs.
    let covered = |r: &egui::Rect| {
        let r = r.expand(2.0);
        paths
            .iter()
            .map(|path| {
                path.iter().filter(|p| r.contains(**p)).count()
                    + path
                        .windows(2)
                        .filter(|w| r.contains(w[0].lerp(w[1], 0.5)))
                        .count()
            })
            .sum::<usize>()
    };
    candidates
        .into_iter()
        .enumerate()
        .min_by_key(|(i, r)| (covered(r), *i))
        .map_or(candidates[0], |(_, r)| r)
}

/// Its logged verdicts as a track for [`crate::tornado_events`]: what the log keeps (tier, score,
/// rotation, debris) and nothing it does not (each verdict counts as reaching the ground).
fn track_of(pts: &[&Entry]) -> crate::tornado_history::Track {
    crate::tornado_history::Track {
        id: 0,
        sense: wxdata::rotation::Sense::Cyclonic,
        points: pts
            .iter()
            .map(|e| crate::tornado_history::Point {
                time: e.time,
                volume: e.volume.clone(),
                lon: e.lon,
                lat: e.lat,
                tier: Some(e.tier),
                score: e.score,
                max_shear: 0.0,
                low_shear: None,
                vrot_ms: e.vrot_ms,
                depth_km: 0.0,
                tilts: 0,
                rooted: true,
                debris: usize::from(e.min_cc.is_some()),
                min_cc: e.min_cc,
                mean_cc: None,
                motion_ms: None,
                width: e.width,
            })
            .collect(),
    }
}

/// What changed through its verdicts; a click goes there.
fn log_events(ui: &mut egui::Ui, view: &LogView<'_>, pts: &[&Entry], actions: &mut Vec<Action>) {
    let track = track_of(pts);
    // Every logged scan has a verdict: its first is where it was first seen.
    let mut events = crate::tornado_events::events(&track);
    events.retain(|e| e.kind != crate::tornado_events::Kind::FirstSeen);
    let metric = view.metric;
    egui::CollapsingHeader::new(format!("Events ({})", events.len()))
        .id_salt("tlog_events")
        .default_open(true)
        .show(ui, |ui| {
            // In the detail's scroll; the text wraps within what the time and mark leave.
            let text_w = (ui.available_width() - 90.0).max(120.0);
            egui::Grid::new("tlog_events_grid")
                .striped(true)
                .num_columns(3)
                .spacing([10.0, 3.0])
                .show(ui, |ui| {
                    for e in &events {
                        let when = crate::timefmt::fmt_clock(e.time, view.tz, false);
                        let go = ui
                            .selectable_label(false, when)
                            .on_hover_text("Show this scan on the map");
                        let mark = match e.kind.direction() {
                            1 => "\u{25b2}",
                            -1 => "\u{25bc}",
                            _ => "\u{25cf}",
                        };
                        let ink = match e.kind {
                            crate::tornado_events::Kind::Gap(_) => Color32::from_rgb(230, 170, 80),
                            k => k.tier().map_or(ui.visuals().weak_text_color(), tier_ink),
                        };
                        ui.colored_label(ink, mark);
                        ui.scope(|ui| {
                            ui.set_max_width(text_w);
                            ui.add(egui::Label::new(e.kind.text(|v| speed(v, metric))).wrap());
                        });
                        ui.end_row();
                        if go.clicked() {
                            if let Some(p) = pts.iter().find(|p| p.time == e.time) {
                                actions.push(show_action(p, false));
                            }
                        }
                    }
                });
        });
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
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(w, ui.available_height().clamp(90.0, 150.0)),
        egui::Sense::click(),
    );
    super::tornado_history_window::describe(
        &resp,
        format!("Its score through {} verdicts", pts.len()),
    );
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
            crate::marker_words::title(e.tier),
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

/// Where its verdicts were, drawn to scale and north up, joined in time order; the radar's
/// direction is marked when it is off the edge. A click goes to that verdict.
fn path_map(ui: &mut egui::Ui, view: &LogView<'_>, pts: &[&Entry], actions: &mut Vec<Action>) {
    let w = ui.available_width().clamp(160.0, 320.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 150.0), egui::Sense::click());
    super::tornado_history_window::describe(
        &resp,
        format!("Map of its path through {} verdicts", pts.len()),
    );
    let painter = ui.painter_at(rect);
    let vis = ui.visuals();
    painter.rect_filled(rect, 4.0, vis.extreme_bg_color);
    let Some(first) = pts.first() else {
        return;
    };
    // Local km east and north of its first verdict.
    let coslat = first.lat.to_radians().cos();
    let km = |e: &Entry| {
        (
            (e.lon - first.lon) * 111.32 * coslat,
            (e.lat - first.lat) * 111.32,
        )
    };
    let xy: Vec<(f64, f64)> = pts.iter().map(|e| km(e)).collect();
    let (mut x0, mut x1, mut y0, mut y1) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    for (x, y) in &xy {
        x0 = x0.min(*x);
        x1 = x1.max(*x);
        y0 = y0.min(*y);
        y1 = y1.max(*y);
    }
    let inner = rect.shrink(16.0);
    // At least 4 km across, so one scan is not a blown-up dot.
    let span = (x1 - x0).max(y1 - y0).max(4.0);
    let scale = (inner.width().min(inner.height()) as f64) / span;
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let to = |(x, y): (f64, f64)| {
        egui::pos2(
            inner.center().x + ((x - cx) * scale) as f32,
            inner.center().y - ((y - cy) * scale) as f32,
        )
    };
    let pos: Vec<egui::Pos2> = xy.iter().map(|p| to(*p)).collect();
    // Roads and towns under the track (see `map_context`), clear of its start and end labels,
    // the scale bar and the north arrow.
    if let Some(tiles) = view.tiles {
        use super::tornado_history_projection::map_context;
        let unproject = |px: egui::Pos2| {
            let x = cx + (px.x - inner.center().x) as f64 / scale;
            let y = cy - (px.y - inner.center().y) as f64 / scale;
            (first.lon + x / (111.32 * coslat), first.lat + y / 111.32)
        };
        let (w, s) = unproject(rect.left_bottom());
        let (e, n) = unproject(rect.right_top());
        let context = map_context::gather(tiles, [w, s, e, n]);
        let mut keep: Vec<egui::Rect> = [pos.first(), pos.last()]
            .into_iter()
            .flatten()
            .map(|p| egui::Rect::from_min_size(*p + egui::vec2(0.0, -20.0), egui::vec2(40.0, 20.0)))
            .collect();
        keep.extend(map_context::along(&pos));
        keep.push(egui::Rect::from_min_max(
            rect.left_bottom() + egui::vec2(0.0, -16.0),
            rect.left_bottom() + egui::vec2(110.0, 0.0),
        ));
        keep.push(egui::Rect::from_min_max(
            rect.right_top() + egui::vec2(-30.0, 0.0),
            rect.right_top() + egui::vec2(0.0, 20.0),
        ));
        map_context::paint(
            &painter,
            rect,
            &context,
            |lon, lat| {
                to((
                    (lon - first.lon) * 111.32 * coslat,
                    (lat - first.lat) * 111.32,
                ))
            },
            &keep,
            vis.text_color(),
        );
    }
    painter.add(egui::Shape::line(
        pos.clone(),
        egui::Stroke::new(2.0, vis.text_color().gamma_multiply(0.5)),
    ));
    let hover = resp.hover_pos();
    let mut near: Option<(f32, usize)> = None;
    for (i, (p, e)) in pos.iter().zip(pts).enumerate() {
        painter.circle_filled(*p, 4.0, tier_ink(e.tier));
        if let Some(h) = hover {
            let d = h.distance(*p);
            if d < 14.0 && near.is_none_or(|(b, _)| d < b) {
                near = Some((d, i));
            }
        }
    }
    let small = egui::FontId::proportional(10.0);
    if let (Some(a), Some(b)) = (pos.first(), pos.last()) {
        painter.text(
            *a + egui::vec2(6.0, -6.0),
            egui::Align2::LEFT_BOTTOM,
            "start",
            small.clone(),
            vis.weak_text_color(),
        );
        if pos.len() > 1 {
            painter.text(
                *b + egui::vec2(6.0, -6.0),
                egui::Align2::LEFT_BOTTOM,
                "end",
                small.clone(),
                vis.weak_text_color(),
            );
        }
    }
    // A scale bar: a round distance near a quarter of the width.
    let metric = view.metric;
    let unit_km = if metric { 1.0 } else { 1.609_344 };
    let want = span / 4.0 / unit_km;
    let bar = [0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0]
        .into_iter()
        .rev()
        .find(|b| *b <= want)
        .unwrap_or(0.5);
    let bar_px = (bar * unit_km * scale) as f32;
    let y = rect.bottom() - 8.0;
    let x = rect.left() + 8.0;
    painter.line_segment(
        [egui::pos2(x, y), egui::pos2(x + bar_px, y)],
        egui::Stroke::new(1.5, vis.weak_text_color()),
    );
    painter.text(
        egui::pos2(x + bar_px + 4.0, y),
        egui::Align2::LEFT_CENTER,
        format!("{bar} {}", if metric { "km" } else { "mi" }),
        small.clone(),
        vis.weak_text_color(),
    );
    painter.text(
        rect.right_top() + egui::vec2(-8.0, 6.0),
        egui::Align2::RIGHT_TOP,
        "N \u{2191}",
        small,
        vis.weak_text_color(),
    );
    if let Some((_, i)) = near {
        let e = pts[i];
        painter.circle_stroke(pos[i], 6.5, egui::Stroke::new(1.5, vis.strong_text_color()));
        let resp = resp.on_hover_text_at_pointer(format!(
            "{} \u{b7} {}\n{:.3}, {:.3}\nClick to show it on the map",
            crate::timefmt::fmt_clock(e.time, view.tz, false),
            crate::marker_words::title(e.tier),
            e.lat,
            e.lon
        ));
        if resp.clicked() {
            actions.push(show_action(e, false));
        }
    }
}

/// Tornadoes by the local hour they began, stacked by peak tier.
fn hour_of_day(ui: &mut egui::Ui, tornadoes: &[Tornado]) {
    let hours = tlog::by_start_hour(tornadoes);
    let order = [Tier::Possible, Tier::Likely, Tier::Debris, Tier::Confirmed];
    let top = hours
        .iter()
        .map(|h| h.iter().sum::<usize>())
        .max()
        .unwrap_or(0)
        .max(1);
    ui.label("Tornadoes by the local hour they began, at each radar");
    let w = ui.available_width().max(240.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 110.0), egui::Sense::click());
    super::tornado_history_window::describe(
        &resp,
        "Tornadoes by the local hour they began; tap a bar for its counts".to_owned(),
    );
    let painter = ui.painter_at(rect);
    let vis = ui.visuals();
    painter.rect_filled(rect, 4.0, vis.extreme_bg_color);
    let inner = rect.shrink2(egui::vec2(12.0, 16.0));
    let bw = inner.width() / 24.0;
    let pointed = resp
        .hover_pos()
        .filter(|p| inner.x_range().contains(p.x))
        .map(|p| (((p.x - inner.left()) / bw) as usize).min(23));
    let pinned = pinned_bar(ui, &resp, egui::Id::new("tlog_hour_pin"), pointed, 24);
    let hover = pointed.or(pinned);
    let small = egui::FontId::proportional(10.0);
    for (h, c) in hours.iter().enumerate() {
        let x0 = inner.left() + h as f32 * bw;
        let mut y = inner.bottom();
        for (k, &n) in c.iter().enumerate() {
            if n == 0 {
                continue;
            }
            let hgt = inner.height() * n as f32 / top as f32;
            let mut ink = tier_ink(order[k]);
            if hover.is_some_and(|x| x != h) {
                ink = ink.gamma_multiply(0.6);
            }
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(x0 + bw * 0.12, y - hgt),
                    egui::pos2(x0 + bw * 0.88, y),
                ),
                1.0,
                ink,
            );
            y -= hgt;
        }
        if h % 3 == 0 {
            let label = match h {
                0 => "12a".to_owned(),
                12 => "12p".to_owned(),
                h if h < 12 => format!("{h}a"),
                h => format!("{}p", h - 12),
            };
            painter.text(
                egui::pos2(x0 + bw / 2.0, rect.bottom() - 1.0),
                egui::Align2::CENTER_BOTTOM,
                label,
                small.clone(),
                vis.weak_text_color(),
            );
        }
    }
    if let Some(h) = hover {
        let c = hours[h];
        let mut text = format!("{h:02}:00\u{2013}{:02}:00 local", (h + 1) % 24);
        for (k, t) in order.iter().enumerate().rev() {
            if c[k] > 0 {
                text.push_str(&format!(
                    "\n{} peaking {}",
                    c[k],
                    crate::marker_words::title(*t)
                ));
            }
        }
        if c.iter().sum::<usize>() == 0 {
            text.push_str("\nnone");
        }
        bar_text(ui, resp, pointed.is_some(), text);
    }
}

/// A bar a tap picked: it stays picked, as a phone has no hover to show it by; a tap on it again,
/// or on nothing, lets it go. Of `n` bars.
fn pinned_bar(
    ui: &egui::Ui,
    resp: &egui::Response,
    id: egui::Id,
    at: Option<usize>,
    n: usize,
) -> Option<usize> {
    let mut pinned: Option<usize> = ui.data(|d| d.get_temp(id)).flatten();
    if resp.clicked() {
        pinned = if pinned == at { None } else { at };
        ui.data_mut(|d| d.insert_temp(id, pinned));
    }
    pinned.filter(|&b| b < n)
}

/// A bar's counts: at the pointer while it is over the bar, else on a line under the chart.
fn bar_text(ui: &mut egui::Ui, resp: egui::Response, pointed: bool, text: String) {
    if pointed {
        resp.on_hover_text_at_pointer(text);
    } else {
        ui.weak(text.replace('\n', " \u{b7} "));
    }
}

fn verdict_tab(
    ui: &mut egui::Ui,
    view: &LogView<'_>,
    kept: &[&Entry],
    actions: &mut Vec<Action>,
    short: bool,
) {
    if kept.len() > LIST_MAX {
        ui.weak(format!(
            "The newest {LIST_MAX} of {}; Copy CSV has them all.",
            kept.len()
        ));
    }
    // On a phone's sheet: when, where, what and Go; the rest is in Copy CSV.
    let narrow = ui.available_width() < NARROW_W;
    // Short, the log scrolls as a whole (`show`): the table only sideways.
    egui::ScrollArea::new([true, !short])
        .id_salt("tlog_verdicts")
        .auto_shrink([false, short])
        .show(ui, |ui| {
            egui::Grid::new("tlog_verdict_grid")
                .striped(true)
                .num_columns(if narrow { 5 } else { 9 })
                .spacing([if narrow { 8.0 } else { 12.0 }, 3.0])
                .show(ui, |ui| {
                    let heads: &[&str] = if narrow {
                        &["Scan", "Radar", "Tier", "Score", ""]
                    } else {
                        &[
                            "Scan", "Radar", "Tier", "Score", "Vrot", "Min CC", "Where", "Source",
                            "",
                        ]
                    };
                    let zone = zone_note(view.tz, kept.last().map(|e| e.time));
                    for h in heads {
                        if narrow && *h == "Scan" {
                            ui.strong(format!("Scan{zone}"));
                        } else {
                            ui.strong(*h);
                        }
                    }
                    ui.end_row();
                    for e in kept.iter().rev().take(LIST_MAX) {
                        if narrow {
                            ui.label(short_when(e.time, view.tz));
                            ui.label(&e.site);
                            ui.label(RichText::new(tier_word(e.tier)).color(tier_ink(e.tier)));
                            ui.label(format!("{:.2}", e.score));
                            if ui.small_button("Go").clicked() {
                                actions.push(show_action(e, false));
                            }
                            ui.end_row();
                            continue;
                        }
                        ui.label(crate::timefmt::fmt_date_clock(e.time, view.tz));
                        ui.label(&e.site);
                        ui.label(
                            RichText::new(crate::marker_words::title(e.tier))
                                .color(tier_ink(e.tier)),
                        );
                        ui.label(format!("{:.2}", e.score));
                        ui.label(
                            e.vrot_ms
                                .map_or("\u{2014}".into(), |v| speed(v, view.metric)),
                        );
                        ui.label(e.min_cc.map_or("\u{2014}".into(), |v| format!("{v:.2}")));
                        ui.label(format!("{:.3}, {:.3}", e.lat, e.lon));
                        if e.live() {
                            ui.label("live")
                                .on_hover_text("Logged while the scan was current");
                        } else {
                            ui.weak("archive").on_hover_text(
                                "Read back later, by the history explorer or from an older scan",
                            );
                        }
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
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 170.0), egui::Sense::click());
    super::tornado_history_window::describe(
        &resp,
        format!(
            "{} verdicts per {}, by tier; tap a bar for its counts",
            kept.len(),
            if bucket_s == 3600 { "hour" } else { "day" }
        ),
    );
    let painter = ui.painter_at(rect);
    let vis = ui.visuals();
    painter.rect_filled(rect, 4.0, vis.extreme_bg_color);
    let inner = rect.shrink2(egui::vec2(28.0, 16.0));
    let bw = inner.width() / n as f32;
    let pointed = resp
        .hover_pos()
        .filter(|p| inner.x_range().contains(p.x))
        .map(|p| (((p.x - inner.left()) / bw) as usize).min(n - 1));
    let pinned = pinned_bar(
        ui,
        &resp,
        egui::Id::new(("tlog_activity_pin", start)),
        pointed,
        n,
    );
    let hover_b = pointed.or(pinned);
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
    // An hour's time as the narrow tables give it, its zone said: there is no heading to say it.
    let label = |t: DateTime<Utc>| {
        if bucket_s == 3600 {
            match view.tz {
                Some(tz) => format!(
                    "{} {}",
                    short_when(t, view.tz),
                    t.with_timezone(&tz).format("%Z")
                ),
                None => short_when(t, None),
            }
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
                text.push_str(&format!("\n{} {}", c[k], crate::marker_words::title(*t)));
            }
        }
        if c.iter().sum::<usize>() == 0 {
            text.push_str("\nnone");
        }
        bar_text(ui, resp, pointed.is_some(), text);
    }

    // When in the day.
    ui.add_space(8.0);
    hour_of_day(ui, tornadoes);

    // By radar.
    ui.add_space(8.0);
    ui.label("By radar");
    let mut sites: Vec<&str> = kept.iter().map(|e| e.site.as_str()).collect();
    sites.sort_unstable();
    sites.dedup();
    let narrow = ui.available_width() < NARROW_W;
    egui::Grid::new("tlog_radar_grid")
        .striped(true)
        .num_columns(if narrow { 4 } else { 5 })
        .spacing([if narrow { 8.0 } else { 14.0 }, 3.0])
        .show(ui, |ui| {
            let zone = zone_note(view.tz, kept.last().map(|e| e.time));
            for h in ["Radar", "Tornadoes", "Verdicts", "Strongest", "Last"] {
                if narrow && h == "Verdicts" {
                    continue;
                }
                if narrow && h == "Last" {
                    ui.strong(format!("Last{zone}"));
                } else {
                    ui.strong(h);
                }
            }
            ui.end_row();
            for s in sites {
                let ts: Vec<&Tornado> = tornadoes.iter().filter(|t| t.site == s).collect();
                let v = kept.iter().filter(|e| e.site == s).count();
                let peak = ts.iter().map(|t| t.peak).max();
                let last = ts.iter().map(|t| t.last).max();
                ui.label(s);
                ui.label(ts.len().to_string());
                if !narrow {
                    ui.label(v.to_string());
                }
                match peak {
                    Some(p) => ui.label(
                        RichText::new(if narrow {
                            tier_word(p)
                        } else {
                            crate::marker_words::title(p)
                        })
                        .color(tier_ink(p)),
                    ),
                    None => ui.label("\u{2014}"),
                };
                ui.label(last.map_or("\u{2014}".into(), |t| {
                    if narrow {
                        short_when(t, view.tz)
                    } else {
                        crate::timefmt::fmt_date_clock(t, view.tz)
                    }
                }));
                ui.end_row();
            }
        });

    // Longest-lived and farthest-travelled. Their times read as the radar table's above, with the
    // zone said, there being no heading here to say it.
    ui.add_space(8.0);
    let when = |t: DateTime<Utc>| match view.tz {
        Some(tz) => format!(
            "{} {}",
            short_when(t, view.tz),
            t.with_timezone(&tz).format("%Z")
        ),
        None => short_when(t, None),
    };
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
            when(t.first),
            super::tornado_history_window::duration(t.first, t.last)
        ));
    }
    if let Some(t) = farthest.filter(|t| t.path_km > 0.0) {
        ui.label(format!(
            "Longest path: {} from {}, {}",
            t.site,
            when(t.first),
            dist(t.path_km, view.metric)
        ));
    }
    if let Some(t) = strongest {
        ui.label(format!(
            "Strongest rotation: {} from {}, {}",
            t.site,
            when(t.first),
            speed(t.peak_vrot_ms.unwrap_or(0.0), view.metric)
        ));
    }
}

/// For the full-app test in `app/tornado_history.rs`.
#[cfg(test)]
impl HookEchoApp {
    /// Open the log on everything ever logged, drawn on the map, with its newest tornado picked.
    pub(super) fn tornado_log_review_all(&mut self) {
        self.open_tornado_log();
        let ui = &mut self.tornado_log.ui;
        ui.since = Since::All;
        ui.on_map = true;
    }

    /// The verdicts and tornadoes the window lists.
    pub(super) fn tornado_log_review_counts(&self) -> (usize, Vec<Tornado>) {
        let g = self
            .tornado_log
            .grouped
            .as_ref()
            .expect("grouped by the window");
        (g.kept.len(), g.tornadoes.clone())
    }

    /// Take the map to the longest tornado's first verdict, as its row does, and pick it.
    pub(super) fn tornado_log_review_show_first(&mut self, ctx: &egui::Context) {
        let tl = &mut self.tornado_log;
        let (Some(log), Some(g)) = (tl.log.as_ref(), tl.grouped.as_ref()) else {
            panic!("no log");
        };
        let t = g.tornadoes.iter().max_by_key(|t| t.verdicts.len()).unwrap();
        let e = g.entries(log)[t.verdicts[0]];
        let action = show_action(e, false);
        tl.ui.picked = Some((t.site.clone(), t.first));
        self.tornado_log_action(action, ctx);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn an_archived_case_opens_the_log_on_everything() {
        let now: DateTime<Utc> = "2026-07-25T22:00:00Z".parse().unwrap();
        let moore: DateTime<Utc> = "2013-05-20T20:16:00Z".parse().unwrap();
        let today: DateTime<Utc> = "2026-07-25T21:30:00Z".parse().unwrap();
        assert!(older_than(Since::Week, Some(moore), now));
        assert!(!older_than(Since::Week, Some(today), now));
        assert!(!older_than(Since::All, Some(moore), now));
        assert!(!older_than(Since::Week, None, now));
    }

    #[test]
    fn a_map_label_stays_on_a_narrow_map() {
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(390.0, 520.0));
        let size = egui::vec2(150.0, 14.0);
        // A path heading east from its start, a little north.
        let path = |at: egui::Pos2| -> Vec<egui::Pos2> {
            (0..6)
                .map(|k| at + egui::vec2(k as f32 * 30.0, -(k as f32) * 6.0))
                .collect()
        };
        // Room to the left: up and left of the start, as on a desktop.
        let at = egui::pos2(300.0, 200.0);
        let r = place_label(at, size, bounds, &[path(at)]);
        assert_eq!(r.right_bottom(), egui::pos2(294.0, 194.0));
        // Near the left edge: below it, neither off the map nor over the path.
        let at = egui::pos2(100.0, 200.0);
        let r = place_label(at, size, bounds, &[path(at)]);
        assert!(bounds.contains_rect(r), "{r:?}");
        assert!(r.top() > at.y, "{r:?}");
        assert!(path(at).iter().all(|p| !r.contains(*p)), "{r:?}");
        // In a corner: inside the map all the same.
        for at in [
            egui::pos2(5.0, 5.0),
            egui::pos2(385.0, 515.0),
            egui::pos2(380.0, 3.0),
        ] {
            let r = place_label(at, size, bounds, &[path(at)]);
            assert!(bounds.contains_rect(r), "{at:?} {r:?}");
        }
    }

    #[test]
    fn short_times_leave_the_zone_to_the_heading() {
        let chicago = wxdata::tz::site_tz("KTLX");
        let now: DateTime<Utc> = "2026-07-25T22:00:00Z".parse().unwrap();
        let today: DateTime<Utc> = "2026-07-25T20:32:00Z".parse().unwrap();
        let before: DateTime<Utc> = "2026-07-20T20:32:00Z".parse().unwrap();
        assert_eq!(short_when_at(today, chicago, now), "3:32 PM");
        assert_eq!(short_when_at(before, chicago, now), "Jul 20, 3:32 PM");
        assert_eq!(zone_note(chicago, Some(today)), " (CDT)");
        // In UTC the Z stays on the time and the heading says nothing.
        assert_eq!(short_when_at(today, None, now), "20:32Z");
        assert_eq!(short_when_at(before, None, now), "Jul 20, 20:32Z");
        assert_eq!(zone_note(None, Some(today)), "");
    }

    #[test]
    fn a_tap_pins_a_bar_and_a_second_lets_it_go() {
        let ctx = egui::Context::default();
        let at = egui::pos2(30.0, 20.0);
        let mut frame = |events: Vec<egui::Event>| {
            let mut got = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(100.0, 40.0), egui::Sense::click());
                    let pointed = resp
                        .hover_pos()
                        .map(|p| ((p.x - rect.left()) / 10.0) as usize);
                    got = pinned_bar(ui, &resp, egui::Id::new("pin"), pointed, 10);
                },
            );
            got
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let tap = |frame: &mut dyn FnMut(Vec<egui::Event>) -> Option<usize>| {
            frame(vec![egui::Event::PointerMoved(at)]);
            frame(vec![button(true)]);
            let after = frame(vec![button(false)]);
            // The finger lifts: no pointer, as on a touch screen.
            frame(vec![egui::Event::PointerGone]);
            after
        };
        assert_eq!(frame(Vec::new()), None);
        let bar = ((at.x - ctx.content_rect().left() - 8.0) / 10.0) as usize;
        assert!(tap(&mut frame).is_some());
        // Kept with nothing over it.
        assert!(frame(Vec::new()).is_some_and(|b| b.abs_diff(bar) <= 1));
        assert_eq!(tap(&mut frame), None);
        assert_eq!(frame(Vec::new()), None);
    }

    /// Verdicts like a spring evening's at two radars: one long tornado that strengthens to debris,
    /// a brief one, and one a day earlier.
    /// Roads and towns around Moore, roughly where they are, for the maps' review renders.
    pub(crate) fn moore_tiles() -> crate::vector_tiles::VectorTileManager {
        crate::vector_tiles::sample_context(
            &[
                ("Oklahoma City", -97.516, 35.467, true),
                ("Moore", -97.487, 35.339, false),
                ("Newcastle", -97.600, 35.247, false),
                ("Norman", -97.439, 35.222, false),
                ("Midwest City", -97.397, 35.450, false),
                ("Mustang", -97.724, 35.384, false),
            ],
            &[
                (0, &[(-97.47, 35.15), (-97.49, 35.30), (-97.50, 35.50)]),
                (0, &[(-97.80, 35.18), (-97.62, 35.30), (-97.56, 35.42)]),
                (0, &[(-97.70, 35.39), (-97.50, 35.392), (-97.35, 35.39)]),
                (2, &[(-97.80, 35.28), (-97.60, 35.285), (-97.45, 35.29)]),
                (1, &[(-97.62, 35.10), (-97.60, 35.30), (-97.59, 35.50)]),
            ],
        )
    }

    pub(crate) fn sample() -> Log {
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
                width: None,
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
        let e = entry_of(site, "KTLX20130520_200000", time, &circ.id, &[]);
        assert!(tl.log().record(site, &e.volume.clone(), vec![e]));
        // Read back from an archive years later, not live.
        assert!(!tl.log().entries[0].live());
        // A light frame's same verdicts again change nothing.
        let e = entry_of(site, "KTLX20130520_200000", time, &circ.id, &[]);
        assert!(!tl.log().record(site, &e.volume.clone(), vec![e]));
    }

    #[test]
    fn the_tornado_table_sorts() {
        let log = sample();
        let refs: Vec<&Entry> = log.entries.iter().collect();
        let t = tlog::tornadoes(&refs);
        let firsts = |v: Vec<&Tornado>| v.iter().map(|t| t.verdicts.len()).collect::<Vec<_>>();
        assert_eq!(firsts(sorted(&t, (Col::Scans, true))), vec![8, 2, 1, 1]);
        assert_eq!(sorted(&t, (Col::Peak, true))[0].peak, Tier::Debris);
        assert_eq!(sorted(&t, (Col::Radar, false))[0].site, "KFDR");
        assert_eq!(sorted(&t, (Col::Started, true))[0].site, "KINX");
        // Missing Min CC sorts last both ways.
        assert!(sorted(&t, (Col::MinCc, false))[0].min_cc.is_some());
        assert!(sorted(&t, (Col::MinCc, true))[0].min_cc.is_some());
    }

    #[test]
    fn a_recent_live_strong_verdict_marks_the_tab() {
        let log = sample();
        // The sample's newest verdict is KTLX's Possible at 20:24Z, after a Likely at 20:20Z,
        // each logged two minutes after its scan.
        let at = |s: &str| s.parse::<DateTime<Utc>>().unwrap();
        assert!(attention(&log, at("2013-05-20T20:30:00Z")));
        assert!(!attention(&log, at("2013-05-20T21:30:00Z")), "too long ago");
        // Read back from an archive, not live: no mark.
        let mut archive = sample();
        for e in &mut archive.entries {
            e.logged_at = e.time + chrono::Duration::days(1);
        }
        assert!(!attention(&archive, at("2013-05-20T20:30:00Z")));
    }

    #[test]
    fn a_pick_on_a_short_sheet_scrolls_its_detail_into_view() {
        let log = sample();
        let now: DateTime<Utc> = "2013-05-20T22:00:00Z".parse().unwrap();
        let grouped = Grouped::new(&log, LogUi::default().filter(now));
        let view = LogView {
            log: &log,
            grouped: &grouped,
            tz: None,
            metric: false,
            current: Some("KTLX"),
            tiles: None,
            radar: &radar::State::default(),
        };
        let t = &grouped.tornadoes[0];
        // How far the sheet's body has scrolled after a few frames, with or without a pick.
        let scrolled = |reveal: bool| {
            let ctx = egui::Context::default();
            ctx.all_styles_mut(|s| s.scroll_animation = egui::style::ScrollAnimation::none());
            let mut state = LogUi {
                picked: Some((t.site.clone(), t.first)),
                reveal,
                ..Default::default()
            };
            let mut offset = 0.0;
            for _ in 0..4 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(380.0, 300.0))),
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ui| {
                    let mut actions = Vec::new();
                    let id = ui.make_persistent_id(egui::IdSalt::new("tlog_body"));
                    show(ui, &view, &mut state, &mut actions);
                    offset =
                        egui::scroll_area::State::load(ui.ctx(), id).map_or(0.0, |s| s.offset.y);
                });
            }
            (offset, state.reveal)
        };
        let (still, _) = scrolled(false);
        let (moved, pending) = scrolled(true);
        assert_eq!(
            still, 0.0,
            "nothing picked just now: the sheet stays at its top"
        );
        assert!(moved > 0.0, "a pick scrolls its detail into view");
        assert!(!pending, "and only once");
    }

    /// Random taps, drags and scrolls through every tab at phone sizes: nothing may panic.
    #[test]
    fn monkey_on_a_phone() {
        let full = sample();
        let empty = Log::default();
        let now: DateTime<Utc> = "2013-05-20T22:00:00Z".parse().unwrap();
        let mut seed = 0x2545f4914f6cdd1du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let touch = |phase, p| egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase,
            pos: p,
            force: None,
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for (w, h) in [
            (360.0, 640.0),
            (380.0, 440.0),
            (320.0, 260.0),
            (412.0, 180.0),
            (280.0, 120.0),
            (240.0, 400.0),
        ] {
            for (k, tab) in [Tab::Tornadoes, Tab::Verdicts, Tab::Activity]
                .into_iter()
                .enumerate()
            {
                for log in [&full, &empty] {
                    let ctx = egui::Context::default();
                    let mut state = LogUi {
                        tab,
                        ..Default::default()
                    };
                    for frame in 0..150 {
                        let r = rnd();
                        let pos = Pos2::new((r % w as u64) as f32, ((r >> 16) % h as u64) as f32);
                        let events = match (r >> 40) % 5 {
                            0 | 1 => vec![
                                touch(egui::TouchPhase::Start, pos),
                                egui::Event::PointerMoved(pos),
                                button(pos, true),
                            ],
                            2 => vec![
                                touch(egui::TouchPhase::End, pos),
                                egui::Event::PointerMoved(pos),
                                button(pos, false),
                                egui::Event::PointerGone,
                            ],
                            3 => vec![
                                touch(egui::TouchPhase::Move, pos),
                                egui::Event::PointerMoved(pos),
                            ],
                            _ => vec![egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: egui::vec2(0.0, if r & 1 == 0 { 80.0 } else { -80.0 }),
                                modifiers: Default::default(),
                                phase: egui::TouchPhase::Move,
                            }],
                        };
                        let grouped = Grouped::new(log, state.filter(now));
                        let view = LogView {
                            log,
                            grouped: &grouped,
                            tz: (k == 1).then_some(wxdata::tz::Tz::America__Chicago),
                            metric: k == 2,
                            current: Some("KTLX"),
                            tiles: None,
                            radar: &radar::State::default(),
                        };
                        let input = egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(w, h))),
                            events,
                            time: Some(frame as f64 / 30.0),
                            ..Default::default()
                        };
                        let _ = ctx.run_ui(input, |ui| {
                            let mut actions = Vec::new();
                            show(ui, &view, &mut state, &mut actions);
                        });
                    }
                }
            }
        }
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
        let grouped = Grouped::new(&log, LogUi::default().filter(now));
        let tiles = moore_tiles();
        let view = LogView {
            log: &log,
            grouped: &grouped,
            tz: None,
            metric: false,
            current: Some("KTLX"),
            tiles: Some(&tiles),
            radar: &radar::State::default(),
        };
        let refs: Vec<&Entry> = log.entries.iter().collect();
        let long = tlog::tornadoes(&refs)
            .into_iter()
            .find(|t| t.verdicts.len() == 8)
            .unwrap();
        // The 2013 log seen today, at "Last 7 days": what it says of the older verdicts.
        let today = Grouped::new(&log, LogUi::default().filter(Utc::now()));
        let old_view = LogView {
            log: &log,
            grouped: &today,
            tz: None,
            metric: false,
            current: Some("KTLX"),
            tiles: None,
            radar: &radar::State::default(),
        };
        gpu.save(&root.join("tornado-log-older.png"), 380, 200, |ui| {
            let mut actions = Vec::new();
            let mut state = LogUi::default();
            egui::Frame::window(ui.style()).show(ui, |ui| {
                ui.set_width(360.0);
                show(ui, &old_view, &mut state, &mut actions);
            });
        })
        .unwrap();
        // A desktop window, then a phone's sheet.
        for (tab, name, w, h) in [
            (Tab::Tornadoes, "tornado-log-tornadoes.png", 760, 820),
            (Tab::Verdicts, "tornado-log-verdicts.png", 760, 520),
            (Tab::Activity, "tornado-log-activity.png", 760, 700),
            (Tab::Tornadoes, "tornado-log-phone-tornadoes.png", 380, 1100),
            (Tab::Verdicts, "tornado-log-phone-verdicts.png", 380, 700),
            (Tab::Activity, "tornado-log-phone-activity.png", 380, 900),
            // A phone's half-height sheet.
            (Tab::Tornadoes, "tornado-log-phone-sheet.png", 380, 440),
            (
                Tab::Activity,
                "tornado-log-phone-sheet-activity.png",
                380,
                440,
            ),
        ] {
            let mut state = LogUi {
                tab,
                picked: Some((long.site.clone(), long.first)),
                ..Default::default()
            };
            gpu.save(&root.join(name), w, h, |ui| {
                let mut actions = Vec::new();
                egui::Frame::window(ui.style()).show(ui, |ui| {
                    ui.set_width(w as f32 - 20.0);
                    ui.set_height(h as f32 - 30.0);
                    show(ui, &view, &mut state, &mut actions);
                });
            })
            .unwrap();
        }
    }

    /// The radar at a verdict, from the real Moore scan at 20:16Z, in the log's detail: on a
    /// desktop and on a phone.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "gpu + archived KTLX volume: writes the log's radar view for review"]
    fn gpu_tornado_log_radar() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-review");
        std::fs::create_dir_all(&root).unwrap();
        let gpu = crate::headless::ui::Snapshot::new().expect("GPU adapter for UI review");
        let log = sample();
        let now: DateTime<Utc> = "2013-05-20T22:00:00Z".parse().unwrap();
        let grouped = Grouped::new(&log, LogUi::default().filter(now));
        let refs: Vec<&Entry> = log.entries.iter().collect();
        let long = tlog::tornadoes(&refs)
            .into_iter()
            .find(|t| t.verdicts.len() == 8)
            .unwrap();
        // Its fifth verdict, at 20:16Z, drawn at Moore's own place in the real scan.
        let e = refs[long.verdicts[4]];
        let key = radar::Key {
            site: e.site.clone(),
            volume: e.volume.clone(),
            time: e.time,
            lon: e.lon,
            lat: e.lat,
        };
        let scan = crate::tornado_history::moore_scan("KTLX20130520_201643_V06");
        let tables = radar::MOMENTS.map(|m| crate::colormap::default_table(m).clone());
        let panels = radar::render(&scan, -97.51, 35.33, &tables);
        for (name, w, h) in [
            ("tornado-log-radar.png", 760, 1200),
            ("tornado-log-phone-radar.png", 380, 1400),
        ] {
            let mut state = LogUi {
                picked: Some((long.site.clone(), long.first)),
                ..Default::default()
            };
            gpu.save(&root.join(name), w, h, |ui| {
                let shown = panels
                    .iter()
                    .map(|p| {
                        let image = egui::ColorImage::from_rgba_unmultiplied(
                            [radar::PX, radar::PX],
                            &p.rgba,
                        );
                        let tex = ui.ctx().load_texture(
                            radar::title(p),
                            image,
                            egui::TextureOptions::NEAREST,
                        );
                        (p.clone(), tex)
                    })
                    .collect();
                let radar_state = radar::State {
                    want: Some(key.clone()),
                    pending: None,
                    shown: Some((key.clone(), Ok(shown))),
                };
                let view = LogView {
                    log: &log,
                    grouped: &grouped,
                    tz: None,
                    metric: false,
                    current: Some("KTLX"),
                    tiles: None,
                    radar: &radar_state,
                };
                let mut actions = Vec::new();
                egui::Frame::window(ui.style()).show(ui, |ui| {
                    ui.set_width(w as f32 - 20.0);
                    ui.set_height(h as f32 - 30.0);
                    show(ui, &view, &mut state, &mut actions);
                });
            })
            .unwrap();
        }
    }
}

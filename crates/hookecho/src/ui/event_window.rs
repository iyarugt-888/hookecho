//! The archive event browser: which radar, which day, what the archive really holds of it, and
//! the stretch to replay with one radar or two; then what was opened lately, bookmarks and the
//! famous storms. It downloads listings only. The app opens what it returns.

use crate::app::{Archive, ReplayStatus};
use crate::archive_events::{self as events, Event, Match, Reading};
use crate::settings::{Bookmark, Settings};
use crate::timefmt::{fmt_clock, fmt_date_clock};
use crate::ui::a11y::Named as _;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use egui_phosphor::regular as ph;
use wxdata::archive_inventory::{gaps, StoredVolume};
use wxdata::tz::Tz;

/// The interval a new selection starts with.
const FIRST_SPAN: Duration = Duration::hours(1);
pub(super) const GAP: egui::Color32 = egui::Color32::from_rgb(214, 106, 92);

/// What the app should do after the window is shown.
pub enum EventAction {
    /// Replay this, playing at once or standing on its scan.
    Open(Event, bool),
    /// Go to a bookmarked view.
    Goto(Bookmark),
    /// End the replay on screen.
    Live,
    Step(i32),
    Play,
    Loop(bool),
    Speed(f32),
    Bookmark(Bookmark),
    /// Something to do with the cases saved on this device.
    #[cfg(not(target_arch = "wasm32"))]
    Offline(crate::app::offline_cases::Action),
    /// Look a place up by name; the answer comes to [`EventWindow::place_found`].
    FindPlace(String),
}

/// What the map shows as the browser opens.
pub(crate) struct Here {
    /// What the small map of an offline case is drawn from.
    #[cfg(not(target_arch = "wasm32"))]
    pub map: crate::app::map_context::Context,
    pub site: Option<String>,
    pub lon: f64,
    pub lat: f64,
    pub zoom: f64,
    pub moment: wxdata::level2::Moment,
    pub time: Option<DateTime<Utc>>,
    pub now: DateTime<Utc>,
}

/// What is picked, in instants, so a change of radar or clock moves nothing.
#[derive(Clone)]
struct Pick {
    site: String,
    partner: Option<String>,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    at: DateTime<Utc>,
    /// The day on the timeline, by the clock in use.
    day: NaiveDate,
    /// Where to look, once a place or an event has said.
    look: Option<(f64, f64, f64)>,
    name: String,
}

impl Pick {
    /// The same length of time around `at`.
    fn around(&mut self, at: DateTime<Utc>, now: DateTime<Utc>) {
        if at < self.from || at > self.to {
            let half = (self.to - self.from) / 2;
            (self.from, self.to) = (at - half, at + half);
        }
        self.at = at;
        self.keep(now);
    }

    /// Within the archive, no longer than a replay may be, `at` inside.
    fn keep(&mut self, now: DateTime<Utc>) {
        self.to = self.to.min(now);
        self.from = self
            .from
            .min(self.to - events::SHORTEST)
            .max(self.to - events::LONGEST);
        self.at = self.at.clamp(self.from, self.to);
    }

    fn of(e: &Event, tz: Option<Tz>) -> Self {
        Pick {
            site: e.site.clone(),
            partner: e.partner.clone(),
            from: e.from(),
            to: e.to(),
            at: e.at(),
            day: events::day_of(e.at(), tz),
            look: Some((e.lon, e.lat, e.zoom)),
            name: e.name.clone(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Grip {
    From,
    To,
    /// The whole interval, held this far after its start.
    Band(Duration),
    /// Not the strip: a finger scrolling the page over it.
    Page,
}

type Place = (String, f64, f64);

/// A clock time that came twice.
type Two = (DateTime<Utc>, DateTime<Utc>);

#[derive(Default)]
pub struct EventWindow {
    pub open: bool,
    pick: Option<Pick>,
    query: String,
    finding: bool,
    place: Option<Result<Place, String>>,
    clock: String,
    /// What was wrong or double about the time typed.
    clock_note: Option<Result<Two, String>>,
    /// The listings were called off.
    stopped: bool,
    grip: Option<Grip>,
    calendar: bool,
    #[cfg(not(target_arch = "wasm32"))]
    offline: crate::ui::offline_cases::Offline,
}

fn curated(e: &crate::events::RadarEvent) -> Event {
    let (at, half) = (e.datetime(), Duration::minutes(i64::from(e.span_min) / 2));
    Event {
        name: e.name.to_string(),
        site: e.site.to_string(),
        partner: None,
        from: (at - half).timestamp(),
        to: (at + half).timestamp(),
        at: at.timestamp(),
        tolerance_min: 5,
        lon: e.lon,
        lat: e.lat,
        zoom: e.zoom,
        offline: None,
    }
}

/// A bookmark as the event it holds: one saved here, or a replay window saved before these were.
fn event_of(b: &Bookmark) -> Option<Event> {
    if let Some(e) = &b.event {
        return Some(Event {
            name: b.name.clone(),
            ..e.clone()
        });
    }
    let at = b.time_secs.filter(|_| b.span_min > 0)?;
    let (lon, lat) = crate::render::mercator::world_to_lonlat(b.x, b.y);
    let half = i64::from(b.span_min) * 30;
    Some(Event {
        name: b.name.clone(),
        site: b.site.clone(),
        partner: None,
        from: at - half,
        to: at + half,
        at,
        tolerance_min: 5,
        lon,
        lat,
        zoom: b.zoom,
        offline: None,
    })
}

fn megabytes(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        mb if mb < 1.0 => "under 1 MB".into(),
        mb if mb < 1000.0 => format!("{mb:.0} MB"),
        mb => format!("{:.1} GB", mb / 1000.0),
    }
}

/// An hour of the day, short enough for an axis.
fn hour_mark(t: DateTime<Utc>, tz: Option<Tz>) -> (u32, String) {
    use chrono::Timelike as _;
    match tz {
        Some(tz) => {
            let t = t.with_timezone(&tz);
            (t.hour(), t.format("%-I%P").to_string())
        }
        None => (t.hour(), t.format("%Hz").to_string()),
    }
}

impl EventWindow {
    pub fn place_found(&mut self, got: Result<Place, String>) {
        if !std::mem::take(&mut self.finding) {
            return; // called off
        }
        if let Ok((label, lat, lon)) = &got {
            // The search already says how far each radar is; the nearest is the likely one.
            let near = events::radars_near(*lon, *lat, 1);
            if let (Some(p), Some(r)) = (&mut self.pick, near.first()) {
                p.site = r.0.to_string();
                p.partner = None;
                p.look = Some((*lon, *lat, 9.0));
                p.name = label.clone();
            }
        }
        self.place = Some(got);
    }

    /// The small map on the page, to be made ready for its next frame.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn map_view(&mut self) -> Option<(crate::render::mercator::Camera, (f32, f32))> {
        self.offline.map_view()
    }

    /// Everything the page shows and does.
    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
        drawer: &mut crate::ui::drawer::Drawer,
        archive: &mut Archive,
        replay: Option<&ReplayStatus>,
        here: &Here,
    ) -> Option<EventAction> {
        let mut open = self.open;
        let mut action = None;
        let Some(window) = drawer.page(
            ctx,
            "Event Library",
            &mut open,
            false,
            egui::Window::new("Event Library"),
        ) else {
            self.open = open;
            return None;
        };
        if self.pick.is_none() {
            self.pick = Some(first_pick(settings, here));
        }
        window.show(ctx, |ui| {
            if crate::platform::phone_layout() {
                ui.spacing_mut().interact_size.y = 44.0;
                ui.spacing_mut().button_padding.y = 8.0;
            }
            match replay {
                Some(r) => replay_card(ui, r, &mut action),
                None => {
                    if let Some(e) = settings.archive.recent.first() {
                        let tz = site_clock(settings, &e.site);
                        let words = format!(
                            "{}  Resume {} at {}",
                            ph::CLOCK_COUNTER_CLOCKWISE,
                            e.name,
                            events::stamp(e.at(), tz)
                        );
                        if ui.button(words).clicked() {
                            action = Some(EventAction::Open(e.clone(), false));
                        }
                    }
                }
            }
            ui.add_space(4.0);
            crate::theme::section(ui, "Find scans", |ui| {
                self.finder(ui, settings, archive, here, &mut action);
            });
            ui.add_space(6.0);
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(a) = self.offline.list(ui, settings, &archive.offline, here) {
                action = Some(EventAction::Offline(a));
            }
            self.lists(ui, settings, replay.is_some(), here, &mut action);
        });
        self.open = open;
        action
    }

    /// Radar, day, timeline, interval, second radar, and what that would open.
    fn finder(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        archive: &mut Archive,
        here: &Here,
        action: &mut Option<EventAction>,
    ) {
        self.search(ui, action);
        let was = settings.archive.utc;
        let pick = self.pick.as_mut().expect("set when the page opens");
        let city = wxdata::sites::site_by_id(&pick.site)
            .map_or_else(String::new, |s| format!("  {}, {}", s.city, s.state));
        ui.horizontal_wrapped(|ui| {
            ui.strong(&pick.site);
            ui.weak(city.trim_start());
        });
        ui.horizontal(|ui| {
            ui.label("Times in");
            ui.selectable_value(&mut settings.archive.utc, false, "Radar's clock");
            ui.selectable_value(&mut settings.archive.utc, true, "UTC");
        });
        let tz = site_clock(settings, &pick.site);
        if was != settings.archive.utc {
            pick.day = events::day_of(pick.at, tz);
        }
        // The day, moving the interval with it by the clock.
        let mut day = pick.day;
        ui.horizontal(|ui| {
            if ui.button(ph::CARET_LEFT).named("Day before").clicked() {
                day = day.pred_opt().unwrap_or(day);
            }
            if let Some(d) = crate::app::archive_day_input(ui, day) {
                day = d;
            }
            if ui.button(ph::CARET_RIGHT).named("Day after").clicked() {
                day = day.succ_opt().unwrap_or(day);
            }
            ui.toggle_value(&mut self.calendar, ph::CALENDAR_BLANK)
                .named_toggle("Calendar", self.calendar);
        });
        if self.calendar {
            if let Some(d) = crate::app::archive_day_calendar(ui, day) {
                day = d;
                self.calendar = false;
            }
        }
        let day = day.clamp(wxdata::level2::ARCHIVE_START, events::day_of(here.now, tz));
        if day != pick.day {
            let length = pick.to - pick.from;
            let lead = pick.at - pick.from;
            let clock = tz.map_or(pick.at.time(), |tz| pick.at.with_timezone(&tz).time());
            pick.at = events::reading(day, clock, tz).first();
            pick.from = pick.at - lead;
            pick.to = pick.from + length;
            pick.day = day;
            pick.keep(here.now);
            self.stopped = false;
        }
        let (a, b) = events::day_span(pick.day, tz);
        let hours = (b - a).num_hours();
        if hours != 24 {
            ui.weak(format!(
                "The clocks change on this day: it has {hours} hours."
            ));
        }

        if self.stopped {
            ui.horizontal(|ui| {
                ui.weak("Not listed.");
                if ui.button("List its scans").clicked() {
                    self.stopped = false;
                }
            });
            return;
        }
        let end = b.min(here.now);
        let lead = archive.span(&pick.site, a.min(pick.from), end.max(pick.to));
        let mate = pick
            .partner
            .as_ref()
            .map(|p| archive.span(p, a.min(pick.from), end.max(pick.to)));
        let loading = lead.loading || mate.as_ref().is_some_and(|m| m.loading);
        if loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Listing the archive\u{2026}");
                if ui.button("Cancel").clicked() {
                    self.stopped = true;
                }
            });
        }
        let failed = lead
            .failed
            .as_ref()
            .or(mate.as_ref().and_then(|m| m.failed.as_ref()));
        if let Some(why) = failed {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(GAP, format!("Not all listed: {why}. "));
                ui.label("Scans kept on this device are shown.");
                if ui.button("Try again").clicked() {
                    archive.retry();
                }
            });
        }

        let shown = (pick.site.clone(), pick.partner.clone());
        let rows: Vec<(&str, &[StoredVolume])> = [(shown.0.as_str(), lead.volumes.as_slice())]
            .into_iter()
            .chain(
                shown
                    .1
                    .as_deref()
                    .zip(mate.as_ref())
                    .map(|(p, m)| (p, &m.volumes[..])),
            )
            .collect();
        let sel = (pick.from, pick.to, pick.at);
        let whole = |s: &crate::app::ArchiveSpan| !s.loading && s.failed.is_none();
        let known = whole(&lead) && mate.as_ref().is_none_or(whole);
        // Only a day that is wholly listed has holes; the rest of another is unknown.
        let holes = known.then_some(end);
        let picked = day_strip(ui, &rows, (a, b), holes, sel, tz, &mut self.grip);
        for (site, volumes, whole) in [(rows[0].0, rows[0].1, whole(&lead))].into_iter().chain(
            rows.get(1)
                .zip(mate.as_ref())
                .map(|(r, m)| (r.0, r.1, whole(m))),
        ) {
            if whole {
                let of_day: Vec<_> = volumes
                    .iter()
                    .filter(|v| v.time >= a && v.time < b)
                    .cloned()
                    .collect();
                ui.weak(day_words(site, &of_day, a, end, tz));
            }
        }
        match picked {
            Some(Touch::At(t)) => pick.around(t, here.now),
            Some(Touch::Span(from, to)) => {
                (pick.from, pick.to) = (from, to);
                pick.keep(here.now);
            }
            None => {}
        }

        // The interval and the time to open at.
        ui.add_space(4.0);
        let step = Duration::minutes(5);
        let nudge = |ui: &mut egui::Ui, name: &str, t: &mut DateTime<Utc>| {
            ui.horizontal(|ui| {
                ui.add_sized(
                    [44.0, 20.0],
                    egui::Label::new(name).halign(egui::Align::LEFT),
                );
                if ui
                    .button(ph::MINUS)
                    .named(&format!("{name} five minutes earlier"))
                    .clicked()
                {
                    *t -= step;
                }
                ui.monospace(fmt_date_clock(*t, tz));
                if ui
                    .button(ph::PLUS)
                    .named(&format!("{name} five minutes later"))
                    .clicked()
                {
                    *t += step;
                }
            });
        };
        let before = (pick.from, pick.to);
        nudge(ui, "From", &mut pick.from);
        nudge(ui, "To", &mut pick.to);
        if before != (pick.from, pick.to) {
            if pick.to - pick.from > events::LONGEST {
                (pick.from, pick.to) = before;
            }
            pick.keep(here.now);
        }
        ui.horizontal_wrapped(|ui| {
            for (words, minutes) in [("30 min", 30), ("1 h", 60), ("2 h", 120), ("4 h", 240)] {
                let long = Duration::minutes(minutes);
                let on = pick.to - pick.from == long;
                if ui.selectable_label(on, words).clicked() {
                    (pick.from, pick.to) = (pick.at - long / 2, pick.at + long / 2);
                    if pick.to > here.now {
                        (pick.from, pick.to) = (here.now - long, here.now);
                    }
                    pick.keep(here.now);
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Open at");
            let go = |i: Option<usize>| i.and_then(|i| lead.volumes.get(i)).map(|v| v.time);
            let earlier = lead.volumes.iter().rposition(|v| v.time < pick.at);
            let later = lead.volumes.iter().position(|v| v.time > pick.at);
            let mut to = None;
            if ui
                .add_enabled(earlier.is_some(), egui::Button::new(ph::REWIND))
                .named("Scan before")
                .clicked()
            {
                to = go(earlier);
            }
            let hint = fmt_clock(pick.at, tz, false);
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.clock)
                    .hint_text(hint)
                    .desired_width(110.0),
            );
            crate::ui::a11y::Named::named(field.clone(), "Time to open at");
            if ui
                .add_enabled(later.is_some(), egui::Button::new(ph::FAST_FORWARD))
                .named("Scan after")
                .clicked()
            {
                to = go(later);
            }
            if field.lost_focus() && !self.clock.trim().is_empty() {
                match events::parse_clock(&self.clock) {
                    None => {
                        self.clock_note = Some(Err("Type a time like 3:12 pm or 15:12.".into()));
                    }
                    Some(clock) => {
                        let r = events::reading(pick.day, clock, tz);
                        self.clock_note = match r {
                            Reading::One(_) => None,
                            Reading::Twice(a, b) => Some(Ok((a, b))),
                            Reading::Never(t) => Some(Err(format!(
                                "The clocks went forward over that time. Using {}.",
                                fmt_clock(t, tz, false)
                            ))),
                        };
                        to = Some(r.first());
                        self.clock.clear();
                    }
                }
            }
            if let Some(t) = to {
                pick.around(t, here.now);
            }
        });
        match &self.clock_note {
            Some(Err(why)) => {
                ui.colored_label(ui.visuals().warn_fg_color, why);
            }
            Some(Ok((first, second))) => {
                let (first, second) = (*first, *second);
                ui.horizontal_wrapped(|ui| {
                    ui.label("The clocks went back over that time, so it came twice:");
                    for t in [first, second] {
                        let words = fmt_clock(t, tz, false);
                        if ui.selectable_label(pick.at == t, words).clicked() {
                            pick.around(t, here.now);
                        }
                    }
                });
            }
            None => {}
        }

        // A second radar.
        let (lon, lat, _) = look(pick, here);
        let near = events::radars_near(lon, lat, 7);
        ui.horizontal(|ui| {
            ui.label("Second radar");
            let shown = pick.partner.clone().unwrap_or_else(|| "None".into());
            egui::ComboBox::from_id_salt("archive-second-radar")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut pick.partner, None, "None");
                    for (id, city, km) in near.iter().filter(|r| r.0 != pick.site) {
                        let words = format!("{id}  {city}, {km:.0} km");
                        ui.selectable_value(&mut pick.partner, Some(id.to_string()), words);
                    }
                });
        });
        if pick.partner.is_some() {
            ui.horizontal(|ui| {
                ui.label("Match within");
                let min = &mut settings.archive.tolerance_min;
                egui::ComboBox::from_id_salt("archive-tolerance")
                    .selected_text(format!("{min} min"))
                    .show_ui(ui, |ui| {
                        for m in events::TOLERANCES {
                            ui.selectable_value(min, m, format!("{m} min"));
                        }
                    });
            });
        }

        // What opening it gives, before any scan is downloaded.
        let reach = Duration::minutes(i64::from(settings.archive.tolerance_min));
        let mut scans = 0;
        let mut bytes = 0;
        let mut set = Vec::new();
        for (i, (site, volumes)) in rows.iter().enumerate() {
            let more = reach * i32::from(i > 0);
            let inside: Vec<_> = volumes
                .iter()
                .filter(|v| v.time >= pick.from - more && v.time <= pick.to + more)
                .cloned()
                .collect();
            scans += inside.len();
            bytes += inside.iter().map(|v| v.bytes).sum::<u64>();
            let best = events::nearest(&inside, pick.at).map(|i| inside[i].time);
            let far = if i == 0 { Duration::hours(24) } else { reach };
            set.push((*site, best, Match::of(best, pick.at, far)));
        }
        ui.add_space(4.0);
        if !loading {
            for (site, best, how) in &set {
                let missing = matches!(how, Match::Unavailable(_));
                let time = best
                    .filter(|_| !missing)
                    .map_or_else(String::new, |t| fmt_clock(t, tz, true) + ", ");
                // With part of the listing missing, no scan found is not no scan there.
                let unknown = missing && !known;
                let how = if unknown {
                    "not known, not all listed".into()
                } else {
                    how.word()
                };
                let words = format!("{site}  {time}{how}");
                if missing {
                    ui.colored_label(GAP, words);
                } else {
                    ui.label(words);
                }
            }
            let size = if bytes > 0 {
                format!("{scans} scans, {} if all are played", megabytes(bytes))
            } else {
                format!("{scans} scans")
            };
            ui.weak(size);
        }
        let default = format!("{} {}", pick.site, pick.day.format("%b %-d, %Y"));
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.add(
                egui::TextEdit::singleline(&mut pick.name)
                    .hint_text(&default)
                    .char_limit(60)
                    .desired_width(ui.available_width().min(260.0)),
            );
        });
        let event = || {
            let (lon, lat, zoom) = look(pick, here);
            let name = pick.name.trim();
            Event {
                name: if name.is_empty() { &default } else { name }.to_string(),
                site: pick.site.clone(),
                partner: pick.partner.clone(),
                from: pick.from.timestamp(),
                to: pick.to.timestamp(),
                at: pick.at.timestamp(),
                tolerance_min: settings.archive.tolerance_min,
                lon,
                lat,
                zoom,
                offline: None,
            }
        };
        ui.horizontal_wrapped(|ui| {
            let go = egui::Button::new(format!("{}  Open replay", ph::PLAY));
            if ui
                .add_enabled(scans > 0, go)
                .on_disabled_hover_text("There is no scan in this interval")
                .clicked()
            {
                *action = Some(EventAction::Open(event(), false));
            }
            let save = format!("{}  Bookmark it", ph::BOOKMARK_SIMPLE);
            if ui.button(save).clicked() {
                *action = Some(EventAction::Bookmark(bookmark(event())));
            }
            #[cfg(not(target_arch = "wasm32"))]
            self.offline.button(ui, scans > 0 && known, &pick.site);
        });
        #[cfg(not(target_arch = "wasm32"))]
        if known {
            let volumes = |i: usize| rows.get(i).map_or(&[][..], |r| r.1);
            let listed = [volumes(0), volumes(1)];
            let do_ = self.offline.panel(ui, settings, &event(), listed, here);
            if let Some(a) = do_ {
                *action = Some(EventAction::Offline(a));
            }
        }
    }

    /// Radar id, city or place.
    fn search(&mut self, ui: &mut egui::Ui, action: &mut Option<EventAction>) {
        let pick = self.pick.as_mut().expect("set when the page opens");
        let mut chosen: Option<String> = None;
        let mut find = false;
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Radar, city or place")
                    .desired_width((ui.available_width() - 110.0).clamp(120.0, 260.0)),
            );
            crate::ui::a11y::Named::named(field.clone(), "Radar, city or place");
            if field.changed() {
                self.place = None;
                self.finding = false;
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let some = !self.query.trim().is_empty();
            if self.finding {
                if ui.button("Cancel").clicked() {
                    self.finding = false;
                }
            } else {
                find = ui
                    .add_enabled(some, egui::Button::new("Find place"))
                    .clicked()
                    || (enter && some);
            }
        });
        let named = events::radars_named(&self.query, 5);
        if find {
            match named.first() {
                // An id or a radar's own city needs no search.
                Some(r) if self.query.trim().len() <= 4 => chosen = Some(r.0.to_string()),
                _ => {
                    self.finding = true;
                    self.place = None;
                    *action = Some(EventAction::FindPlace(self.query.trim().to_string()));
                }
            }
        }
        if self.finding {
            ui.weak("Looking the place up with OpenStreetMap\u{2026}");
        }
        let near = match &self.place {
            Some(Ok((label, lat, lon))) => {
                ui.label(format!("Radars near {label}:"));
                events::radars_near(*lon, *lat, 4)
            }
            Some(Err(why)) => {
                ui.colored_label(ui.visuals().warn_fg_color, format!("Not found: {why}"));
                Vec::new()
            }
            None => Vec::new(),
        };
        if self.place.is_some() {
            for (id, city, km) in near {
                let words = format!("{id}  {city}, {km:.0} km");
                if ui.selectable_label(pick.site == id, words).clicked() {
                    pick.site = id.to_string();
                    pick.partner = pick.partner.take().filter(|p| p != id);
                }
            }
        } else {
            for (id, city) in named {
                if ui
                    .selectable_label(pick.site == id, format!("{id}  {city}"))
                    .clicked()
                {
                    chosen = Some(id.to_string());
                }
            }
        }
        if let Some(id) = chosen {
            pick.partner = pick.partner.take().filter(|p| *p != id);
            pick.site = id;
            pick.look = None;
            pick.name.clear();
            self.query.clear();
            self.stopped = false;
        }
    }

    /// Recent, bookmarks and famous storms.
    fn lists(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        replaying: bool,
        here: &Here,
        action: &mut Option<EventAction>,
    ) {
        let mut chosen: Option<Event> = None;
        let mut row = |ui: &mut egui::Ui,
                       e: &Event,
                       settings: &Settings,
                       play: bool,
                       action: &mut Option<EventAction>| {
            let tz = site_clock(settings, &e.site);
            ui.horizontal(|ui| {
                if ui
                    .button(ph::PLAY)
                    .named(&format!("Replay {}", e.name))
                    .clicked()
                {
                    let from = if play { e.from } else { e.at };
                    let e = Event {
                        at: from,
                        ..e.clone()
                    };
                    *action = Some(EventAction::Open(e, play));
                }
                if ui
                    .button(ph::SLIDERS_HORIZONTAL)
                    .named(&format!("Look at the scans of {}", e.name))
                    .clicked()
                {
                    chosen = Some(e.clone());
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(egui::RichText::new(&e.name).strong()).wrap());
                    let sites = match &e.partner {
                        Some(p) => format!("{} + {p}", e.site),
                        None => e.site.clone(),
                    };
                    let words = format!("{sites}, {}", events::stamp(e.at(), tz));
                    ui.add(egui::Label::new(egui::RichText::new(words).size(11.5).weak()).wrap());
                });
            });
        };
        if !settings.archive.recent.is_empty() {
            crate::theme::section(ui, "Recent", |ui| {
                for e in &settings.archive.recent {
                    row(ui, e, settings, false, action);
                }
                if ui.button("Clear recent").clicked() {
                    settings.archive.recent.clear();
                }
            });
            ui.add_space(6.0);
        }
        crate::theme::section(ui, "My bookmarks", |ui| {
            if settings.bookmarks.is_empty() {
                ui.weak("None yet.");
            }
            let mut remove = None;
            for (i, b) in settings.bookmarks.iter().enumerate() {
                if let Some(e) = event_of(b) {
                    row(ui, &e, settings, false, action);
                } else {
                    ui.horizontal(|ui| {
                        if ui
                            .button(ph::CARET_RIGHT)
                            .named(&format!("Jump to {}", b.name))
                            .clicked()
                        {
                            *action = Some(EventAction::Goto(b.clone()));
                        }
                        ui.strong(&b.name);
                        ui.weak(&b.site);
                    });
                }
                ui.indent(("bookmark", i), |ui| {
                    if ui
                        .small_button("Remove")
                        .named(&format!("Remove bookmark {}", b.name))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                settings.bookmarks.remove(i);
            }
            if let Some(site) = here.site.clone().filter(|_| !replaying) {
                let n = settings.bookmarks.len() + 1;
                let save = |span_min| {
                    let c = crate::render::mercator::lonlat_to_world(here.lon, here.lat);
                    EventAction::Bookmark(Bookmark {
                        name: format!("Bookmark {n}"),
                        site: site.clone(),
                        x: c.0,
                        y: c.1,
                        zoom: here.zoom,
                        time_secs: here.time.map(|t| t.timestamp()),
                        span_min,
                        event: None,
                    })
                };
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button("Bookmark current view")
                        .on_hover_text("The frame you are on, as a still")
                        .clicked()
                    {
                        *action = Some(save(0));
                    }
                    if ui
                        .button("Save as replay")
                        .on_hover_text("The hour around this frame, to replay")
                        .clicked()
                    {
                        *action = Some(save(60));
                    }
                });
            }
        });
        ui.add_space(6.0);
        crate::theme::section(ui, "Famous events", |ui| {
            for e in crate::events::EVENTS {
                row(ui, &curated(e), settings, true, action);
                ui.label(egui::RichText::new(e.blurb).size(11.0).weak());
                ui.add_space(2.0);
            }
        });
        if let Some(e) = chosen {
            settings.archive.tolerance_min = e.tolerance_min;
            self.pick = Some(Pick::of(&e, site_clock(settings, &e.site)));
            self.stopped = false;
            self.clock_note = None;
            self.query.clear();
            self.place = None;
            ui.scroll_to_rect(
                egui::Rect::from_min_size(ui.min_rect().min, egui::Vec2::ZERO),
                Some(egui::Align::TOP),
            );
        }
    }
}

fn bookmark(e: Event) -> Bookmark {
    let c = crate::render::mercator::lonlat_to_world(e.lon, e.lat);
    Bookmark {
        name: e.name.clone(),
        site: e.site.clone(),
        x: c.0,
        y: c.1,
        zoom: e.zoom,
        time_secs: Some(e.at),
        // What a version without events makes of it.
        span_min: ((e.to - e.from) / 60).clamp(0, 720) as u16,
        event: Some(e),
    }
}

/// The clock `site`'s times are read by: its own, or UTC.
pub(super) fn site_clock(settings: &Settings, site: &str) -> Option<Tz> {
    let code = site.split('-').next().unwrap_or(site);
    (!settings.archive.utc)
        .then(|| wxdata::tz::site_tz(code))
        .flatten()
}

fn first_pick(settings: &Settings, here: &Here) -> Pick {
    let known = |s: &String| wxdata::sites::is_nexrad(s) || wxdata::sites::is_local(s);
    let site = here
        .site
        .clone()
        .filter(known)
        .or_else(|| {
            let near = events::radars_near(here.lon, here.lat, 1);
            near.first().map(|r| r.0.to_string())
        })
        .unwrap_or_else(|| "KTLX".into());
    let at = here.time.unwrap_or(here.now).min(here.now);
    let to = (at + FIRST_SPAN / 2).min(here.now);
    Pick {
        day: events::day_of(at, site_clock(settings, &site)),
        partner: None,
        from: to - FIRST_SPAN,
        to,
        at,
        look: None,
        name: String::new(),
        site,
    }
}

/// Where the replay looks: the place or event picked, this view when it is of the same radar, or
/// the radar itself.
fn look(pick: &Pick, here: &Here) -> (f64, f64, f64) {
    pick.look
        .or_else(|| {
            (here.site.as_ref() == Some(&pick.site)).then_some((here.lon, here.lat, here.zoom))
        })
        .or_else(|| {
            let s = wxdata::sites::site_by_id(&pick.site)?;
            Some((f64::from(s.longitude), f64::from(s.latitude), 7.5))
        })
        .unwrap_or((here.lon, here.lat, here.zoom))
}

fn replay_card(ui: &mut egui::Ui, r: &ReplayStatus, action: &mut Option<EventAction>) {
    crate::theme::section(ui, "Replaying", |ui| {
        ui.strong(&r.name);
        for h in &r.held {
            if h.missing {
                ui.colored_label(GAP, &h.words);
            } else {
                ui.label(&h.words);
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button(ph::REWIND).named("Previous frame").clicked() {
                *action = Some(EventAction::Step(-1));
            }
            let (icon, name) = if r.playing {
                (ph::PAUSE, "Pause")
            } else {
                (ph::PLAY, "Play")
            };
            if ui.button(icon).named_toggle(name, r.playing).clicked() {
                *action = Some(EventAction::Play);
            }
            if ui.button(ph::FAST_FORWARD).named("Next frame").clicked() {
                *action = Some(EventAction::Step(1));
            }
            let mut looped = r.looped;
            if ui.checkbox(&mut looped, "Loop").changed() {
                *action = Some(EventAction::Loop(looped));
            }
            egui::ComboBox::from_id_salt("archive-speed")
                .width(70.0)
                .selected_text(format!("{:.0} fps", r.speed))
                .show_ui(ui, |ui| {
                    for s in [1.0f32, 2.0, 4.0, 6.0, 8.0, 12.0] {
                        if ui
                            .selectable_label(r.speed == s, format!("{s:.0} fps"))
                            .clicked()
                        {
                            *action = Some(EventAction::Speed(s));
                        }
                    }
                });
        });
        if ui.button("Return to live view").clicked() {
            *action = Some(EventAction::Live);
        }
    });
}

/// One line on what the archive has of a day.
fn day_words(
    site: &str,
    volumes: &[StoredVolume],
    a: DateTime<Utc>,
    b: DateTime<Utc>,
    tz: Option<Tz>,
) -> String {
    if volumes.is_empty() {
        return format!("{site}: the archive has no scans this day.");
    }
    let holes = gaps(volumes, a, b);
    let longest = holes.iter().max_by_key(|h| h.1 - h.0);
    let n = volumes.len();
    let mut out = format!("{site}: {n} scan{}", if n == 1 { "" } else { "s" });
    match longest {
        None => out += ", no gaps.",
        Some((from, to)) => {
            out += &format!(
                ", {} gap{}, the longest {} to {}.",
                holes.len(),
                if holes.len() == 1 { "" } else { "s" },
                fmt_clock(*from, tz, false),
                fmt_clock(*to, tz, false),
            );
        }
    }
    out
}

enum Touch {
    At(DateTime<Utc>),
    Span(DateTime<Utc>, DateTime<Utc>),
}

/// The day as a strip: how many scans there are when, where there are none, the interval picked
/// and the time in it. A tap picks the time; a drag moves an end of the interval, or all of it.
fn day_strip(
    ui: &mut egui::Ui,
    rows: &[(&str, &[StoredVolume])],
    (a, b): (DateTime<Utc>, DateTime<Utc>),
    holes: Option<DateTime<Utc>>,
    (from, to, at): (DateTime<Utc>, DateTime<Utc>, DateTime<Utc>),
    tz: Option<Tz>,
    grip: &mut Option<Grip>,
) -> Option<Touch> {
    const ROW: f32 = 36.0;
    const AXIS: f32 = 16.0;
    let size = egui::vec2(ui.available_width(), ROW * rows.len() as f32 + AXIS);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let says = format!(
        "Scans of the day. Interval {} to {}, time {}",
        fmt_clock(from, tz, false),
        fmt_clock(to, tz, false),
        fmt_clock(at, tz, false)
    );
    let resp = resp.named(&says);
    let length = (b - a).num_seconds().max(1) as f32;
    let x = |t: DateTime<Utc>| {
        let f = (t - a).num_seconds() as f32 / length;
        rect.left() + rect.width() * f.clamp(0.0, 1.0)
    };
    let when = |px: f32| {
        let f = ((px - rect.left()) / rect.width()).clamp(0.0, 1.0);
        a + Duration::seconds((f * length) as i64)
    };
    let p = ui.painter_at(rect);
    let visuals = ui.visuals();
    let (faint, text) = (visuals.extreme_bg_color, visuals.weak_text_color());
    let accent = visuals.selection.bg_fill;
    p.rect_filled(rect, 4.0, faint);
    let bins = ((rect.width() / 4.0) as usize).clamp(24, 288);
    for (i, (site, volumes)) in rows.iter().enumerate() {
        let top = rect.top() + ROW * i as f32;
        let row =
            egui::Rect::from_min_size(egui::pos2(rect.left(), top), egui::vec2(rect.width(), ROW));
        for (g0, g1) in holes.map_or(Vec::new(), |end| gaps(volumes, a, end.max(a))) {
            let hole = egui::Rect::from_x_y_ranges(x(g0)..=x(g1), row.y_range().shrink(3.0));
            p.rect_filled(hole, 0.0, GAP.gamma_multiply(0.18));
            // Hatched too, not by colour alone.
            let mut hx = hole.left();
            while hx < hole.right() {
                let to = (hx + hole.height()).min(hole.right());
                p.line_segment(
                    [
                        egui::pos2(hx, hole.bottom()),
                        egui::pos2(to, hole.bottom() - (to - hx)),
                    ],
                    (1.0, GAP.gamma_multiply(0.5)),
                );
                hx += 7.0;
            }
        }
        let counts = events::density(volumes, a, b, bins);
        let most = counts.iter().copied().max().unwrap_or(1).max(1);
        let w = rect.width() / bins as f32;
        for (n, c) in counts.iter().enumerate().filter(|(_, c)| **c > 0) {
            let h = (ROW - 8.0) * f32::from(*c) / f32::from(most);
            let left = rect.left() + n as f32 * w;
            p.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(left + 0.5, row.bottom() - 2.0 - h),
                    egui::pos2(left + w - 0.5, row.bottom() - 2.0),
                ),
                1.0,
                visuals.text_color().gamma_multiply(0.75),
            );
        }
        if rows.len() > 1 {
            let galley = p.layout_no_wrap(
                site.to_string(),
                egui::FontId::proportional(10.0),
                visuals.strong_text_color(),
            );
            let at = row.left_top() + egui::vec2(3.0, 2.0);
            p.rect_filled(
                egui::Rect::from_min_size(at, galley.size()).expand(1.0),
                2.0,
                faint.gamma_multiply(0.85),
            );
            p.galley(at, galley, text);
        }
    }
    let foot = rect.bottom() - AXIS;
    let mut t = a;
    let mut last = -1.0f32;
    while t < b {
        let (hour, mark) = hour_mark(t, tz);
        if hour % 6 == 0 && x(t) - last > 34.0 {
            p.line_segment(
                [egui::pos2(x(t), foot), egui::pos2(x(t), foot + 3.0)],
                (1.0, text),
            );
            p.text(
                egui::pos2(x(t) + 2.0, foot + 2.0),
                egui::Align2::LEFT_TOP,
                mark,
                egui::FontId::proportional(10.0),
                text,
            );
            last = x(t);
        }
        t += Duration::hours(1);
    }
    let body = rect.top()..=foot;
    if to > a && from < b {
        let band = egui::Rect::from_x_y_ranges(x(from)..=x(to).max(x(from) + 2.0), body.clone());
        p.rect_filled(band, 2.0, accent.gamma_multiply(0.35));
        for ex in [band.left(), band.right()] {
            p.line_segment(
                [egui::pos2(ex, rect.top()), egui::pos2(ex, foot)],
                (2.5, accent),
            );
        }
    }
    if at >= a && at < b {
        p.line_segment(
            [egui::pos2(x(at), rect.top()), egui::pos2(x(at), foot)],
            (1.5, egui::Color32::from_rgb(255, 214, 102)),
        );
    }
    if resp.has_focus() {
        p.rect_stroke(
            rect,
            4.0,
            visuals.selection.stroke,
            egui::StrokeKind::Inside,
        );
    }

    let pos = resp.interact_pointer_pos()?;
    if resp.drag_started() {
        let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos).x;
        let near = |t| (x(t) - origin).abs();
        let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
        let way = pos - start;
        *grip = Some(if way.y.abs() > way.x.abs() {
            Grip::Page
        } else if near(from).min(near(to)) < 16.0 {
            // On top of each other, the one the drag goes away from.
            if (near(from) - near(to)).abs() < 1.0 {
                if pos.x < origin {
                    Grip::From
                } else {
                    Grip::To
                }
            } else if near(from) < near(to) {
                Grip::From
            } else {
                Grip::To
            }
        } else {
            let t = when(origin);
            let inside = t >= from && t <= to;
            Grip::Band(if inside { t - from } else { (to - from) / 2 })
        });
    }
    if resp.dragged() || resp.drag_stopped() {
        let t = when(pos.x);
        let out = match (*grip)? {
            Grip::Page => {
                ui.scroll_with_delta(egui::vec2(0.0, resp.drag_delta().y));
                return None;
            }
            Grip::From => (t.min(to - events::SHORTEST).max(to - events::LONGEST), to),
            Grip::To => (
                from,
                t.max(from + events::SHORTEST).min(from + events::LONGEST),
            ),
            Grip::Band(held) => (t - held, t - held + (to - from)),
        };
        if resp.drag_stopped() {
            *grip = None;
        }
        return Some(Touch::Span(out.0, out.1));
    }
    resp.clicked().then(|| Touch::At(when(pos.x)))
}

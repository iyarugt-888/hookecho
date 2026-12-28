//! The part of the Event Library about cases kept on this device: choosing what to save of an
//! event, and the list of what is saved.

use crate::app::offline_cases::{Action, Desk, Work};
use crate::archive_events::{self as events, Event};
use crate::offline_case::{self as store, Choice, SavedCase};
use crate::settings::Settings;
use crate::storage::human;
use crate::timefmt::fmt_clock;
use crate::ui::a11y::Named as _;
use crate::ui::event_window::{site_clock, Here, GAP};
use crate::ui::map_picker::{self, Picker, Place};
use egui_phosphor::regular as ph;
use std::sync::atomic::Ordering;
use wxdata::archive_inventory::StoredVolume;

/// Limits offered, in gigabytes.
const LIMITS: [u16; 6] = [1, 2, 5, 10, 25, 50];

pub(super) struct Offline {
    /// The save panel is open.
    saving: bool,
    choice: Choice,
    /// Asked to remove this case, once.
    removing: Option<String>,
    /// The map for the case about to be saved.
    picker: Picker,
    /// The saved case whose map is looked at, and a further area for it.
    mapping: Option<(String, Picker, crate::map_pack::MapChoice)>,
    /// Asked how to export this case, which has a map.
    exporting: Option<String>,
}

impl Default for Offline {
    fn default() -> Self {
        Self {
            saving: false,
            choice: Choice {
                partner: true,
                warnings: true,
                reports: true,
                discussions: true,
            },
            removing: None,
            picker: Picker::default(),
            mapping: None,
            exporting: None,
        }
    }
}

pub(super) fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Where a map of this event may be centred: what it looks at, and its radars.
fn places(e: &Event) -> Vec<Place<'_>> {
    let radars = [Some(&e.site), e.partner.as_ref()].into_iter().flatten();
    let of = |id: &String| wxdata::sites::site_by_id(id);
    let mut out = vec![Place {
        name: "the event",
        lon: e.lon,
        lat: e.lat,
    }];
    out.extend(radars.filter_map(of).map(|s| Place {
        name: s.id,
        lon: f64::from(s.longitude),
        lat: f64::from(s.latitude),
    }));
    out
}

impl Offline {
    pub fn map_view(&mut self) -> Option<(crate::render::mercator::Camera, (f32, f32))> {
        let card = self.mapping.as_mut().and_then(|m| m.1.view());
        self.picker.view().or(card)
    }

    pub fn button(&mut self, ui: &mut egui::Ui, ready: bool, site: &str) {
        if !wxdata::sites::is_nexrad(site) {
            return; // opened files are on this device already
        }
        let words = format!("{}  Save offline", ph::DOWNLOAD_SIMPLE);
        let b = egui::Button::new(words).selected(self.saving && ready);
        let r = ui.add_enabled(ready, b);
        let r = r.on_disabled_hover_text("The archive has to be listed first");
        if r.clicked() {
            self.saving = !self.saving;
        }
    }

    /// What to save and how big it is.
    pub fn panel(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        event: &Event,
        listed: [&[StoredVolume]; 2],
        here: &Here,
    ) -> Option<Action> {
        if !self.saving || !wxdata::sites::is_nexrad(&event.site) {
            return None;
        }
        let mut action = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let plan = |choice| {
                let [lead, mate] = listed;
                SavedCase::plan(event, lead, mate, choice, Some(here.moment), here.now)
            };
            let everything = plan(Choice {
                partner: true,
                ..self.choice
            });
            let words = |site: &str| {
                let mine = everything.items.iter().filter(|i| i.site() == Some(site));
                let bytes: u64 = mine.clone().map(|i| i.bytes).sum();
                format!("{site}, {}, {}", plural(mine.count(), "scan"), human(bytes))
            };
            ui.strong("Keep on this device");
            ui.label(words(&event.site));
            if let Some(p) = &event.partner {
                ui.checkbox(&mut self.choice.partner, words(p));
            }
            ui.checkbox(&mut self.choice.warnings, "Official warnings of the time");
            ui.checkbox(&mut self.choice.reports, "Storm reports");
            ui.checkbox(
                &mut self.choice.discussions,
                "Mesoscale discussions, outlines and times",
            );
            ui.weak("Each scan has every radar product and tilt.");
            let with_map = &mut settings.archive.map;
            ui.checkbox(&mut with_map.on, "A map that works with no signal");
            let map = with_map.on.then(|| {
                let picker = &mut self.picker;
                store::with(|l| picker.show(ui, with_map, &places(event), None, &here.map, l))
                    .flatten()
            });
            let map_bytes = map.flatten().map_or(0, |m| m.1);
            let map_wrong = map.is_some_and(|m| m.is_none());
            let shown = with_map.shown;
            let case = plan(self.choice);
            let all = case.tally().all_bytes + map_bytes;
            let (need, used) =
                store::with(|l| (l.to_fetch(&case), l.used())).unwrap_or((all - map_bytes, 0));
            let need = need + map_bytes;
            let limit = u64::from(settings.archive.offline_gb) << 30;
            let mut size = format!("About {} to download", human(need));
            if need < all {
                size += &format!(", {} is here already", human(all - need));
            }
            if crate::platform::is_metered() {
                size += ". You are on mobile data";
            }
            ui.label(format!("{size}."));
            let fits = room(ui, need, used, limit);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        fits && !map_wrong && !case.items.is_empty(),
                        egui::Button::new("Start download"),
                    )
                    .clicked()
                {
                    self.saving = false;
                    let map = map.flatten().map(|m| (m.0, shown));
                    action = Some(Action::Save(Box::new(case), map));
                }
                if ui.button("Not now").clicked() {
                    self.saving = false;
                }
            });
        });
        action
    }

    /// The saved cases, what each has and lacks, and what can be done with it.
    pub fn list(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        desk: &Desk,
        here: &Here,
    ) -> Option<Action> {
        let mut action = None;
        crate::theme::section(ui, "Saved offline", |ui| {
            let got = store::with(|l| {
                for c in &l.cases {
                    let of = Of {
                        case: c,
                        map: l.map(&c.id),
                        alone: l.alone(&c.id),
                        used: l.used(),
                        library: l,
                    };
                    if let Some(a) = self.card(ui, settings, desk, &of, here) {
                        action = Some(a);
                    }
                    ui.add_space(6.0);
                }
                if l.cases.is_empty() {
                    ui.weak("None yet. Pick an event above and save it to play it with no signal.");
                }
                if l.unreadable > 0 {
                    let n = plural(l.unreadable, "saved case");
                    ui.colored_label(GAP, format!("{n} could not be read and was left alone."));
                }
                if l.unreadable_maps > 0 {
                    let n = plural(l.unreadable_maps, "map");
                    ui.colored_label(GAP, format!("{n} could not be read and was left alone."));
                }
                l.used()
            });
            let Some(used) = got else {
                ui.weak("This device has nowhere to keep them.");
                return;
            };
            if let Some(j) = desk.jobs.iter().find(|j| j.work == Work::Import) {
                ui.label("Adding a case file\u{2026}");
                bar(ui, &j.progress);
                if ui.button("Stop adding").clicked() {
                    action = Some(Action::Stop(j.id.clone()));
                }
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{} used of", human(used)));
                let gb = &mut settings.archive.offline_gb;
                let limit = egui::ComboBox::from_id_salt("offline-limit")
                    .width(80.0)
                    .selected_text(format!("{gb} GB"))
                    .show_ui(ui, |ui| {
                        for n in LIMITS {
                            ui.selectable_value(gb, n, format!("{n} GB"));
                        }
                    });
                limit.response.named("Space for offline cases");
                if ui.button("Open a case file\u{2026}").clicked() {
                    action = Some(Action::Import);
                }
            });
        });
        ui.add_space(6.0);
        action
    }

    fn card(
        &mut self,
        ui: &mut egui::Ui,
        settings: &Settings,
        desk: &Desk,
        of: &Of,
        here: &Here,
    ) -> Option<Action> {
        let (c, alone, now) = (of.case, of.alone, here.now);
        let missing = of.map.map_or(0, |m| m.missing().len());
        let map_bytes = of.map.map_or(0, |m| m.bytes());
        let tz = site_clock(settings, &c.event.site);
        let t = c.tally();
        let job = desk.job(&c.id);
        let id = || c.id.clone();
        let mut action = None;
        ui.push_id(&c.id, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(&c.event.name).strong()).wrap());
            let when = format!(
                "{} to {}",
                events::stamp(c.event.from(), tz),
                fmt_clock(c.event.to(), tz, false)
            );
            ui.add(egui::Label::new(egui::RichText::new(when).weak()).wrap());
            // What each radar has, and where it has nothing.
            for site in c.sites() {
                let (here, all) = c.scans(&site);
                let mut words = match here.len() == all {
                    true => format!("{site}, {}", plural(all, "scan")),
                    false => format!("{site}, {} of {}", here.len(), plural(all, "scan")),
                };
                let holes = c.gaps(&site);
                let longest = holes.iter().max_by_key(|h| h.1 - h.0);
                if let Some((from, to)) = longest.filter(|_| !here.is_empty()) {
                    words += &format!(
                        ", {}, {}{} to {}",
                        plural(holes.len(), "gap"),
                        if holes.len() > 1 { "the longest " } else { "" },
                        fmt_clock(*from, tz, false),
                        fmt_clock(*to, tz, false)
                    );
                    ui.colored_label(GAP, words);
                } else {
                    ui.label(words);
                }
            }
            for (kind, one) in [
                (store::Kind::Warnings, "Warnings"),
                (store::Kind::Reports, "Storm reports"),
                (store::Kind::Discussions, "Mesoscale discussions"),
            ] {
                let mine = c.items.iter().filter(|i| i.kind == kind);
                let (all, have) = (
                    mine.clone().count(),
                    mine.filter(|i| i.sha256.is_some()).count(),
                );
                if all > 0 {
                    ui.label(match have == all {
                        true => one.to_string(),
                        false => format!("{one}, {have} of {all} times"),
                    });
                }
            }
            if let Some(m) = of.map {
                let mut words = map_picker::words(m);
                if missing == 0 {
                    ui.label(words);
                } else {
                    let all = m.tiles.len() + missing;
                    words += &format!(", {} of {}", m.tiles.len(), plural(all, "piece"));
                    if let Some(why) = &m.error {
                        words += &format!(": {why}");
                    }
                    ui.colored_label(GAP, words);
                }
            }
            let age = match (now - c.created).num_days() {
                d if d >= 2 => format!("{d} days ago"),
                _ => crate::ui::model_panel::ago(c.created, now),
            };
            let size = human(t.bytes + map_bytes);
            match job {
                Some(j) => {
                    let what = match j.work {
                        Work::Download if t.whole() => "Downloading the map\u{2026}".into(),
                        Work::Download => {
                            format!("Downloading, {} of {}", t.have, plural(t.total, "file"))
                        }
                        Work::Export => "Exporting\u{2026}".into(),
                        Work::Check => "Checking its files\u{2026}".into(),
                        Work::Import => "Adding\u{2026}".into(),
                    };
                    ui.label(what);
                    bar(ui, &j.progress);
                }
                None if t.whole() => {
                    ui.weak(format!("{size}, saved {age}"));
                    if t.absent > 0 {
                        let n = plural(t.absent, "scan");
                        ui.weak(format!("{n} listed but not in the archive"));
                    }
                }
                None => {
                    let left = t.total - t.have - t.absent;
                    let mut words = format!("{size}, {} still to download", plural(left, "file"));
                    let why = c
                        .items
                        .iter()
                        .find_map(|i| i.error.as_ref().filter(|_| i.sha256.is_none() && !i.absent));
                    if let Some(why) = why {
                        words += &format!(": {why}");
                    }
                    ui.colored_label(GAP, words);
                }
            }
            if self.removing.as_deref() == Some(&c.id) {
                let gives = match (alone, t.bytes + map_bytes) {
                    (0, _) => "Other cases use all its files, so no space is freed.".into(),
                    (a, b) if a < b => {
                        format!("Frees {}. The rest is used by another case.", human(a))
                    }
                    (a, _) => format!("Frees {}.", human(a)),
                };
                ui.label(gives);
                ui.horizontal(|ui| {
                    if ui.button("Remove it").clicked() {
                        action = Some(Action::Remove(id()));
                        self.removing = None;
                    }
                    if ui.button("Keep it").clicked() {
                        self.removing = None;
                    }
                });
                return;
            }
            if self.exporting.as_deref() == Some(&c.id) {
                ui.label("The map goes along with its credit, or leave it out for a smaller file.");
                ui.horizontal_wrapped(|ui| {
                    for (words, bytes, map) in [
                        ("With the map", t.bytes + map_bytes, true),
                        ("Without it", t.bytes, false),
                    ] {
                        if ui.button(format!("{words}, {}", human(bytes))).clicked() {
                            action = Some(Action::Export(id(), map));
                            self.exporting = None;
                        }
                    }
                    if ui.button("Not now").clicked() {
                        self.exporting = None;
                    }
                });
                return;
            }
            if self.mapping.as_ref().is_some_and(|m| m.0 == c.id) {
                if let Some(a) = self.map_part(ui, settings, of, job.is_some(), here) {
                    action = Some(a);
                }
                return;
            }
            ui.horizontal_wrapped(|ui| {
                let of_map = of.map;
                let of = |what: &str| format!("{what} {}", c.event.name);
                let scans = c
                    .items
                    .iter()
                    .any(|i| i.site().is_some() && i.sha256.is_some());
                let play = egui::Button::new(format!("{}  Play", ph::PLAY));
                if ui
                    .add_enabled(scans, play)
                    .named(&of("Play saved"))
                    .clicked()
                {
                    action = Some(Action::Play(id()));
                }
                match job.map(|j| j.work) {
                    Some(Work::Download) => {
                        if ui.button("Pause").named(&of("Pause")).clicked() {
                            action = Some(Action::Pause(id()));
                        }
                        // Nothing of it was asked for but this download.
                        if ui.button("Cancel").named(&of("Cancel")).clicked() {
                            self.removing = Some(id());
                        }
                    }
                    Some(_) => {
                        if ui.button("Stop").named(&of("Stop")).clicked() {
                            action = Some(Action::Stop(id()));
                        }
                    }
                    None => {
                        if !t.whole() || missing > 0 {
                            let failed = of_map.is_some_and(|m| m.error.is_some());
                            let word = match () {
                                _ if t.failed > 0 || failed => "Try again",
                                _ if t.whole() => "Continue",
                                _ => "Resume",
                            };
                            if ui.button(word).named(&of(word)).clicked() {
                                action = Some(Action::Resume(id()));
                            }
                        }
                        if ui.button("Export").named(&of("Export")).clicked() {
                            match of_map {
                                Some(_) => self.exporting = Some(id()),
                                None => action = Some(Action::Export(id(), false)),
                            }
                        }
                        let word = if of_map.is_some() { "Map" } else { "Add a map" };
                        if ui.button(word).named(&of(word)).clicked() {
                            let mut choice = settings.archive.map;
                            choice.shown = of_map.map_or(choice.shown, |m| m.shown);
                            self.mapping = Some((id(), Picker::default(), choice));
                        }
                        if ui.button("Check").named(&of("Check")).clicked() {
                            action = Some(Action::Check(id()));
                        }
                        if ui.button("Remove").named(&of("Remove")).clicked() {
                            self.removing = Some(id());
                        }
                    }
                }
            });
        });
        action
    }

    /// The map of one saved case: what it shows, a further area, and the way to be rid of it.
    fn map_part(
        &mut self,
        ui: &mut egui::Ui,
        settings: &Settings,
        of: &Of,
        busy: bool,
        here: &Here,
    ) -> Option<Action> {
        let (_, picker, choice) = self.mapping.as_mut()?;
        let id = || of.case.id.clone();
        let mut action = None;
        let mut close = false;
        ui.strong(match of.map {
            Some(_) => "Add to its map",
            None => "Give it a map",
        });
        let got = picker.show(
            ui,
            choice,
            &places(&of.case.event),
            of.map,
            &here.map,
            of.library,
        );
        let limit = u64::from(settings.archive.offline_gb) << 30;
        let fits = got.is_some_and(|g| room(ui, g.1, of.used, limit));
        // What it shows is no download: it holds at once.
        if of.map.is_some_and(|m| m.shown != choice.shown) {
            action = Some(Action::ShowMap(id(), choice.shown));
        }
        ui.horizontal_wrapped(|ui| {
            let word = if of.map.is_some() {
                "Add this area"
            } else {
                "Download the map"
            };
            if ui
                .add_enabled(fits && !busy, egui::Button::new(word))
                .clicked()
            {
                action = got.map(|g| Action::AddMap(id(), g.0, choice.shown));
                close = true;
            }
            if let Some(m) = of.map {
                let words = format!("Remove only the map, {}", human(m.bytes()));
                if ui.add_enabled(!busy, egui::Button::new(words)).clicked() {
                    action = Some(Action::RemoveMap(id()));
                    close = true;
                }
            }
            close |= ui.button("Done").clicked();
        });
        if close {
            self.mapping = None;
        }
        action
    }
}

/// A saved case as its card shows it.
struct Of<'a> {
    case: &'a SavedCase,
    map: Option<&'a crate::map_pack::MapPack>,
    /// What only this case holds, and what all of them do.
    alone: u64,
    used: u64,
    library: &'a store::Library,
}

/// Say what room there is, and whether `need` more fits.
pub(super) fn room(ui: &mut egui::Ui, need: u64, used: u64, limit: u64) -> bool {
    let left = limit.saturating_sub(used);
    let free = store::free_space();
    // Not down to the last byte: the rest of the system needs some.
    let on_disk = free.is_none_or(|f| need + (100 << 20) <= f);
    if need > left {
        let left = human(left);
        ui.colored_label(
            GAP,
            format!("Only {left} is left for offline cases. Remove one or raise the limit below."),
        );
    } else if !on_disk {
        let free = human(free.unwrap_or(0));
        ui.colored_label(GAP, format!("This device has only {free} free."));
    } else {
        let free = free.map_or(String::new(), |f| {
            format!(", {} free on this device", human(f))
        });
        ui.weak(format!("{} left for offline cases{free}.", human(left)));
    }
    need <= left && on_disk
}

pub(super) fn bar(ui: &mut egui::Ui, p: &store::Progress) {
    let (done, total) = (
        p.done.load(Ordering::Relaxed),
        p.total.load(Ordering::Relaxed),
    );
    let part = done as f32 / total.max(1) as f32;
    ui.add(egui::ProgressBar::new(part.min(1.0)).show_percentage());
}

//! Offline maps: areas and routes of the map kept on this device for use with no signal, with
//! what each one lacks, and which map is on screen now.

use crate::app::offline_cases::{Action, Desk, Work};
use crate::map_pack::MapPack;
use crate::offline_case as store;
use crate::settings::Settings;
use crate::storage::human;
use crate::ui::a11y::Named as _;
use crate::ui::event_window::GAP;
use crate::ui::map_picker::{self, Picker, Place};
use crate::ui::offline_cases::{bar, plural, room};

pub const TITLE: &str = "Offline maps";

#[derive(Default)]
pub struct Page {
    pub open: bool,
    /// The panel for a new one is open.
    making: bool,
    name: String,
    picker: Picker,
    removing: Option<String>,
}

/// What the page is told of the app.
pub(crate) struct Here<'a> {
    pub places: Vec<Place<'a>>,
    /// Which map is on screen, in words.
    pub now: String,
    /// Why the style on screen cannot be saved, when it cannot.
    pub refused: Option<String>,
    pub context: crate::app::map_context::Context,
}

pub(crate) enum Ask {
    Do(Action),
    /// Draw the map from this area, or from the live one again.
    Use(Option<String>),
}

impl Page {
    pub fn map_view(&mut self) -> Option<(crate::render::mercator::Camera, (f32, f32))> {
        self.picker.view().filter(|_| self.making)
    }

    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        drawer: &mut crate::ui::drawer::Drawer,
        settings: &mut Settings,
        desk: &Desk,
        here: &Here,
    ) -> Option<Ask> {
        let mut open = self.open;
        let window = egui::Window::new(TITLE).default_width(420.0);
        let window = drawer.page(ctx, TITLE, &mut open, false, window);
        self.open = open;
        let mut ask = None;
        window?.show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.label(format!("On the map now: {}", here.now));
                ui.weak("Radar and warnings are live either way, and need a signal.");
                ui.add_space(6.0);
                let got = store::with(|l| {
                    let mut ask = None;
                    if self.making {
                        ask = self.make(ui, settings, here, l);
                    } else if ui.button("Save an area or a route\u{2026}").clicked() {
                        self.making = true;
                    }
                    ui.add_space(8.0);
                    let all = l.areas();
                    if all.is_empty() && !self.making {
                        ui.weak("None saved yet.");
                    }
                    for (id, m) in all {
                        ui.separator();
                        let got = ui.push_id(id, |ui| self.card(ui, settings, desk, id, m, l));
                        ask = got.inner.or(ask);
                    }
                    if l.unreadable_maps > 0 {
                        let n = plural(l.unreadable_maps, "map");
                        ui.colored_label(GAP, format!("{n} could not be read and was left alone."));
                    }
                    ui.separator();
                    ui.weak(format!(
                        "{} used of the {} GB for offline cases and maps. The limit is in the \
                         Event Library.",
                        human(l.used()),
                        settings.archive.offline_gb
                    ));
                    ask
                });
                match got {
                    Some(a) => ask = a,
                    None => {
                        ui.weak("This device has nowhere to keep them.");
                    }
                }
            });
        });
        ask
    }

    fn make(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        here: &Here,
        library: &store::Library,
    ) -> Option<Ask> {
        let mut ask = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(why) = &here.refused {
                ui.colored_label(GAP, format!("The map on screen cannot be saved. {why}."));
                ui.label("This saves the OpenFreeMap map of the same place instead:");
            }
            let was = settings.archive.areas.clone();
            let mut c = was.clone();
            ui.horizontal(|ui| {
                ui.selectable_value(&mut c.along, false, "Area");
                ui.selectable_value(&mut c.along, true, "Along a route");
            });
            let fine = &mut settings.pack_hires_dem;
            crate::elevation::set_hires(*fine);
            let relief = c.terrain.then(crate::elevation::zoom);
            let p = &mut self.picker;
            let (map, at) = (&here.context, &here.places);
            let got = match c.along {
                false => p.square(ui, &mut c.map, relief, at, None, map, library),
                true => p.along(ui, &mut c.map, &mut c.strip, relief, at, map, library),
            };
            ui.checkbox(&mut c.terrain, "Terrain heights, for beam blockage");
            if c.terrain {
                ui.checkbox(fine, "Finer terrain, sixteen times the pieces");
                ui.weak("Terrain Tiles by Mapzen, from USGS, NOAA and others.");
            }
            if c != was {
                settings.archive.areas = c;
            }
            ui.horizontal(|ui| {
                ui.label("Name");
                let hint = egui::TextEdit::singleline(&mut self.name).hint_text("Chase area");
                ui.add(hint.char_limit(60)).named("Name of the saved map");
            });
            let limit = u64::from(settings.archive.offline_gb) << 30;
            let fits = got
                .as_ref()
                .is_some_and(|g| room(ui, g.1, library.used(), limit));
            if crate::platform::is_metered() {
                ui.colored_label(GAP, "You are on mobile data.");
            }
            ui.horizontal(|ui| {
                let save = ui.add_enabled(fits, egui::Button::new("Save this map"));
                if let Some((mut m, _)) = got.filter(|_| save.clicked()) {
                    let name = self.name.trim();
                    m.name = Some(if name.is_empty() { "Chase area" } else { name }.into());
                    ask = Some(Ask::Do(Action::SaveArea(Box::new(m))));
                    self.making = false;
                    self.name.clear();
                }
                if ui.button("Not now").clicked() {
                    self.making = false;
                }
            });
        });
        ask
    }

    fn card(
        &mut self,
        ui: &mut egui::Ui,
        settings: &Settings,
        desk: &Desk,
        id: &str,
        m: &MapPack,
        library: &store::Library,
    ) -> Option<Ask> {
        let name = m.name.as_deref().unwrap_or("Map");
        let of = |what: &str| format!("{what} {name}");
        let mut ask = None;
        ui.add(egui::Label::new(egui::RichText::new(name).strong()).wrap());
        ui.label(map_picker::words(m));
        let (map, ground) = (m.missing().len(), m.missing_relief().len());
        let had = m.pieces().count();
        let mut words = human(m.bytes());
        if let Some(t) = m.updated {
            words += &format!(
                ", saved {}",
                crate::ui::model_panel::ago(t, chrono::Utc::now())
            );
        }
        ui.weak(words);
        let job = desk.job(id);
        if map + ground > 0 {
            let all = had + map + ground;
            let mut words = format!("{had} of {} here", plural(all, "piece"));
            if map == 0 {
                words += ", only terrain is missing";
            }
            if let Some(why) = m.error.as_ref().filter(|_| job.is_none()) {
                words += &format!(". {why}");
            }
            ui.colored_label(GAP, words);
        } else if m.error.is_none() {
            ui.label("Complete");
        }
        if let Some(j) = job {
            bar(ui, &j.progress);
        }
        if self.removing.as_deref() == Some(id) {
            let frees = library.map_alone(id);
            ui.label(match frees {
                0 => "Other saved maps use all of it, so no space is freed.".into(),
                n if n < m.bytes() => {
                    format!("Frees {}. The rest is used by another saved map.", human(n))
                }
                n => format!("Frees {}.", human(n)),
            });
            ui.horizontal(|ui| {
                if ui.button("Remove it").clicked() {
                    ask = Some(Ask::Do(Action::RemoveMap(id.into())));
                    self.removing = None;
                }
                if ui.button("Keep it").clicked() {
                    self.removing = None;
                }
            });
            return ask;
        }
        ui.horizontal_wrapped(|ui| {
            let used = settings.archive.areas.used.as_deref() == Some(id);
            let (word, to) = match used {
                true => ("Use the live map", None),
                false => ("Use this map", Some(id.to_string())),
            };
            let any = !m.tiles.is_empty();
            if ui
                .add_enabled(any, egui::Button::new(word))
                .named(&of(word))
                .clicked()
            {
                ask = Some(Ask::Use(to));
            }
            let mut offer = |word: &str, a: Action| {
                if ui.button(word).named(&of(word)).clicked() {
                    ask = Some(Ask::Do(a));
                }
            };
            match job.map(|j| j.work) {
                Some(Work::Download) => offer("Pause", Action::Pause(id.into())),
                Some(_) => offer("Stop", Action::Stop(id.into())),
                None => {
                    if map + ground > 0 {
                        let word = match (&m.error, had) {
                            (Some(_), _) => "Try again",
                            (None, 0) => "Download",
                            (None, _) => "Continue",
                        };
                        offer(word, Action::Resume(id.into()));
                    }
                    offer("Check and repair", Action::Check(id.into()));
                }
            }
            if ui.button("Remove").named(&of("Remove")).clicked() {
                self.removing = Some(id.into());
            }
        });
        ask
    }
}

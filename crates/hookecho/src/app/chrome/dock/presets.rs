//! The saved ways into a forecast at the top of Models: one tap each, with the ones used last
//! under them, and a list to name, order and delete them.
use super::*;
use crate::model_browser::Selection;
use crate::model_presets::{tidy, ModelPreset, Region, When, NAME_MOST};
use crate::ui::a11y::Named as _;
use egui_phosphor::regular as ph;

/// The list being edited.
#[derive(Default)]
pub(crate) struct PresetEdit {
    open: bool,
    /// The one deleted last and where it was.
    gone: Option<(usize, ModelPreset)>,
}

enum Change {
    Name(usize, String),
    Move(usize, usize),
    Delete(usize),
    When(usize, When),
    Here(usize, bool),
    Undo,
}

fn icon(ui: &mut egui::Ui, tall: f32, glyph: &str, name: &str, on: bool) -> egui::Response {
    ui.add_enabled(
        on,
        egui::Button::new(glyph).min_size(egui::vec2(tall, tall)),
    )
    .on_hover_text(name)
    .named(name)
}

impl HookEchoApp {
    /// The presets, and what was used last. Returns a model and product to show.
    pub(super) fn model_shortcuts(
        &mut self,
        ui: &mut egui::Ui,
        input: &crate::ui::model_panel::Input,
    ) -> Option<Selection> {
        let tall = if self.dock.phone {
            48.0
        } else {
            ws::touch_size(26.0, 48.0)
        };
        let mut open = None;
        let mut pick = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().interact_size.y = tall;
            let room = self.settings.model_presets.len() < crate::model_presets::MOST;
            let save = icon(
                ui,
                tall,
                ph::STAR,
                "Save what is on the map as a preset",
                room,
            );
            if save.clicked() && self.save_preset().is_some() {
                self.preset_edit.open = true;
                self.preset_edit.gone = None;
            }
            let name = "Name, order and delete presets";
            let editing = self.preset_edit.open;
            let edit = ui
                .add(
                    egui::Button::selectable(editing, ph::PENCIL_SIMPLE)
                        .min_size(egui::vec2(tall, tall)),
                )
                .on_hover_text(name)
                .named_toggle(name, editing);
            if edit.clicked() {
                self.preset_edit.open = !editing;
                self.preset_edit.gone = None;
            }
            self.keep_editor(ui, tall);
            egui::ScrollArea::horizontal()
                .id_salt("model_presets")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for p in &self.settings.model_presets {
                            let Some(sel) = p.selection() else {
                                continue;
                            };
                            let on = self.settings.model_preset_recent.first() == Some(&p.id)
                                && input.sel == sel
                                && self.model_timeline_active();
                            let why = sel.model.unreadable_here();
                            if ui
                                .add_enabled(why.is_none(), egui::Button::selectable(on, &p.name))
                                .on_hover_text(p.describes())
                                .on_disabled_hover_text(why.unwrap_or_default())
                                .clicked()
                            {
                                open = Some(p.id);
                            }
                        }
                        if self.settings.model_presets.is_empty() {
                            ui.weak("No presets. The star saves what is on the map.");
                        }
                    });
                });
        });
        if self.preset_edit.open {
            self.preset_list(ui, tall);
        }
        // Used last: presets by name, then models picked by hand.
        let recent: Vec<(String, Result<u64, Selection>)> = {
            let on = self.model_timeline_active();
            let last = self.settings.model_preset_recent.first();
            let named = self.settings.model_preset_recent.iter().filter_map(|id| {
                let p = self.settings.model_presets.iter().find(|p| p.id == *id)?;
                let sel = p.selection()?;
                let shown = on && last == Some(id) && sel == input.sel;
                (!shown).then(|| (p.name.clone(), Ok(*id)))
            });
            let picked = self.settings.model_recent.iter().filter_map(|slug| {
                // Not the one that is already on, nor one of the presets above.
                let s = Selection::from_slug(slug).filter(|s| *s != input.sel)?;
                s.model.unreadable_here().is_none().then(|| {
                    let name = format!("{} \u{b7} {}", s.model.label(), s.product.label());
                    (name, Err(s))
                })
            });
            named.chain(picked).take(6).collect()
        };
        if !recent.is_empty() && !self.preset_edit.open {
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = tall;
                ui.weak("Recent");
                egui::ScrollArea::horizontal()
                    .id_salt("model_recent")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (name, what) in recent {
                                let b = ui.button(&name).named(&format!("Recent: {name}"));
                                if b.clicked() {
                                    match what {
                                        Ok(id) => open = Some(id),
                                        Err(sel) => pick = Some(sel),
                                    }
                                }
                            }
                        });
                    });
            });
        }
        if let Some(id) = open {
            self.open_preset(id);
            self.models_chosen();
        }
        pick
    }

    fn preset_list(&mut self, ui: &mut egui::Ui, tall: f32) {
        let mut change = None;
        let n = self.settings.model_presets.len();
        for (i, p) in self.settings.model_presets.iter().enumerate() {
            ui.push_id(("preset", p.id), |ui| {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = tall;
                    let gaps = 3.0 * ui.spacing().item_spacing.x;
                    let room = (ui.available_width() - 3.0 * tall.max(30.0) - gaps).max(80.0);
                    let id = ui.id().with("name");
                    let typed = ui.data(|d| d.get_temp::<String>(id));
                    let mut text = typed.unwrap_or_else(|| p.name.clone());
                    let field = ui.add_sized(
                        [room.min(320.0), tall],
                        egui::TextEdit::singleline(&mut text)
                            .char_limit(NAME_MOST)
                            .vertical_align(egui::Align::Center),
                    );
                    let field = field.named(&format!("Name of preset {}", i + 1));
                    if field.lost_focus() {
                        ui.data_mut(|d| d.remove_temp::<String>(id));
                        if !tidy(&text).is_empty() && tidy(&text) != p.name {
                            change = Some(Change::Name(i, tidy(&text)));
                        }
                    } else if field.has_focus() {
                        ui.data_mut(|d| d.insert_temp(id, text));
                    }
                    let up = format!("Move {} earlier", p.name);
                    if icon(ui, tall, ph::ARROW_UP, &up, i > 0).clicked() {
                        change = Some(Change::Move(i, i - 1));
                    }
                    let down = format!("Move {} later", p.name);
                    if icon(ui, tall, ph::ARROW_DOWN, &down, i + 1 < n).clicked() {
                        change = Some(Change::Move(i, i + 1));
                    }
                    if icon(ui, tall, ph::X, &format!("Delete {}", p.name), true).clicked() {
                        change = Some(Change::Delete(i));
                    }
                });
                ui.add(egui::Label::new(egui::RichText::new(p.describes()).small().weak()).wrap());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().interact_size.y = tall;
                    let lead = self.model_lead_min();
                    egui::ComboBox::from_id_salt("when")
                        .selected_text(p.when.label())
                        .width(190.0_f32.min(ui.available_width() - 8.0))
                        .show_ui(ui, |ui| {
                            let fixed = match p.when {
                                When::Lead(m) => m,
                                _ => lead,
                            };
                            for w in [When::AfterScan, When::Keep, When::Lead(fixed)] {
                                if ui.selectable_label(p.when == w, w.label()).clicked() {
                                    change = Some(Change::When(i, w));
                                }
                            }
                        });
                    let mut here = p.region.is_some();
                    if ui
                        .checkbox(&mut here, "Go to the place on the map now")
                        .changed()
                    {
                        change = Some(Change::Here(i, here));
                    }
                });
            });
        }
        if let Some((_, p)) = &self.preset_edit.gone {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().interact_size.y = tall;
                ui.weak(format!("{} deleted", p.name));
                if ui.button("Undo").clicked() {
                    change = Some(Change::Undo);
                }
            });
        }
        ui.separator();
        if let Some(c) = change {
            self.change_presets(c);
        }
    }

    fn change_presets(&mut self, c: Change) {
        let camera = self.views[self.active].camera;
        let all = &mut self.settings.model_presets;
        match c {
            Change::Name(i, name) => all[i].name = name,
            Change::Move(a, b) => all.swap(a, b),
            Change::Delete(i) => self.preset_edit.gone = Some((i, all.remove(i))),
            Change::When(i, when) => all[i].when = when,
            Change::Here(i, here) => {
                let (lon, lat) =
                    crate::render::mercator::world_to_lonlat(camera.center.0, camera.center.1);
                all[i].region = here.then_some(Region {
                    lon,
                    lat,
                    zoom: camera.zoom,
                });
            }
            Change::Undo => {
                if let Some((i, p)) = self.preset_edit.gone.take() {
                    all.insert(i.min(all.len()), p);
                }
            }
        }
        self.settings.save();
    }
}

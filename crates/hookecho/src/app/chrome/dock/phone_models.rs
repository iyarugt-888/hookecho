//! Models in the low sheet: the last preset, the product, the run and the hour each one press
//! away under a map that stays in use. One of them is open at a time and shuts once something is
//! picked. The sheet at its full height is the editor with everything else.
use super::phone::{fit_text, sideways};
use super::*;
use crate::model_browser::{format_lead, BModel, Selection};
use crate::ui::a11y::Named as _;
use egui::{FontId, Rect, Sense, Stroke};
use egui_phosphor::regular as ph;

/// A finger's height.
const TALL: f32 = 48.0;
/// The handle's height. Lower than the full sheet's: what it does, "All model controls" does too.
const GRIP: f32 = 16.0;
/// The most of the screen inside the system bars that the sheet takes, standing up.
const SHARE: f32 = 0.35;
/// The least a control needs under the row of them, whatever the share comes to: large type.
const LEAST: f32 = 96.0;

/// What is open under the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Product,
    Run,
    Hour,
}

/// The low sheet for as long as Models is in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Strip {
    /// Models is shown low rather than in full.
    pub on: bool,
    pub part: Option<Part>,
    /// The editor was opened from here, so leaving it comes back.
    pub from: bool,
}

/// How tall the sheet is: what is in it needs, or all of its share, and never more.
fn height(screen: f32, room: f32, needs: Option<f32>) -> f32 {
    let head = GRIP + TALL;
    let most = (screen * SHARE)
        .max(head + LEAST)
        .min((room - 40.0).max(head));
    needs.map_or(most, |n| (head + n).min(most))
}

/// Every model product there is to pick, the ones of the model in use first. `query` matches word
/// by word in any order.
fn products(sel: Selection, query: &str) -> Vec<Selection> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut all: Vec<Selection> = std::iter::once(sel.model)
        .chain(BModel::ALL.into_iter().filter(|m| *m != sel.model))
        .filter(|m| m.unreadable_here().is_none())
        .flat_map(|model| {
            let each = model.products().iter();
            each.map(move |p| Selection { model, product: *p })
        })
        .filter(|s| {
            let named = name(*s).to_lowercase();
            let about = format!("{named} {}", s.product.blurb().to_lowercase());
            words.iter().all(|w| about.contains(w.as_str()))
        })
        .collect();
    // Named so, before only described so.
    all.sort_by_key(|s| {
        let named = name(*s).to_lowercase();
        !words.iter().all(|w| named.contains(w.as_str()))
    });
    all
}

fn name(s: Selection) -> String {
    format!("{} {}", s.model.label(), s.product.label())
}

/// One of the row's controls: small words over large ones, and a mark for whether it is open.
fn control(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    w: f32,
    (top, main): (&str, &str),
    says: &str,
    open: bool,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, TALL), Sense::click());
    let face = r.shrink2(egui::vec2(0.0, 3.0));
    let p = ui.painter_at(r);
    let hot = resp.hovered() || resp.is_pointer_button_down_on() || resp.has_focus();
    let fill = match (open, hot) {
        (true, _) => t.accent_soft(),
        (_, true) => t.field_hi,
        _ => t.field,
    };
    let edge = if open || resp.has_focus() {
        t.accent
    } else {
        t.line
    };
    p.rect(
        face,
        8.0,
        fill,
        Stroke::new(1.0, edge),
        egui::StrokeKind::Inside,
    );
    let room = w - 14.0;
    for (text, size, color, y) in [
        (top, 11.0, t.text_dim, face.top() + 12.0),
        (main, 14.5, t.text, face.bottom() - 14.0),
    ] {
        let font = FontId::proportional(size);
        let text = fit_text(&p, text, &font, room);
        let at = egui::pos2(face.left() + 7.0, y);
        p.text(at, egui::Align2::LEFT_CENTER, text, font, color);
    }
    resp.named_toggle(says, open)
}

impl HookEchoApp {
    /// Whether the sheet is the low one this frame.
    pub(super) fn models_low(&mut self, ctx: &egui::Context) -> bool {
        let d = &mut self.dock;
        // Another window, tab, height or way in has the sheet: it is as it always was.
        if d.phone_front != Some(DockWin::Layers)
            || d.tab != DockTab::Models
            || d.sheet == Sheet::Peek
        {
            d.strip = Strip::default();
        }
        if d.focus_search {
            d.strip.on = false;
        }
        d.strip.on && !sideways(ctx)
    }

    /// Models was pressed under the map.
    pub(super) fn open_models(&mut self, ctx: &egui::Context) {
        self.dock.tab = DockTab::Models;
        self.dock.query.clear();
        self.dock.filter = LayerFilter::All;
        self.dock.bring_forward(DockWin::Layers);
        self.dock.sheet = Sheet::Half;
        self.dock.strip = Strip {
            on: !self.settings.models_editor_open && !sideways(ctx),
            ..Default::default()
        };
    }

    /// A choice was made in the editor: back to the map with it, unless it is kept open.
    pub(super) fn models_chosen(&mut self) {
        if self.dock.phone && self.dock.strip.from && !self.settings.models_editor_open {
            self.back_to_strip();
        }
    }

    fn back_to_strip(&mut self) {
        self.dock.sheet = Sheet::Half;
        self.dock.query.clear();
        self.dock.filter = LayerFilter::All;
        self.dock.strip = Strip {
            on: true,
            ..Default::default()
        };
    }

    /// Back: what is open in the low sheet, or the editor it was left for. Whether there was one.
    pub(crate) fn models_back(&mut self) -> bool {
        if self.dock.sheet == Sheet::Peek {
            return false;
        }
        if self.dock.strip.on && self.dock.strip.part.take().is_some() {
            self.dock.query.clear();
            self.dock.filter = LayerFilter::All;
            return true;
        }
        if self.dock.strip.from {
            self.back_to_strip();
            return true;
        }
        false
    }

    fn open_editor(&mut self) {
        self.dock.sheet = Sheet::Full;
        self.dock.strip = Strip {
            on: false,
            part: None,
            from: true,
        };
    }

    /// Whether the editor stays: with it off again, the low sheet is back at once.
    pub(super) fn keep_editor(&mut self, ui: &mut egui::Ui, tall: f32) {
        if !self.dock.phone || sideways(ui.ctx()) {
            return;
        }
        let keep = self.settings.models_editor_open;
        let pin = egui::Button::selectable(keep, ph::PUSH_PIN).min_size(egui::vec2(tall, tall));
        if ui
            .add(pin)
            .named_toggle("Keep this editor open", keep)
            .clicked()
        {
            self.settings.models_editor_open = !keep;
            self.settings.save();
            if keep {
                self.back_to_strip();
            }
        }
    }

    pub(super) fn models_strip(&mut self, root: &mut egui::Ui, ctx: &egui::Context) {
        let t = self.ws_tokens();
        let room = root.available_rect_before_wrap().height();
        let part = self.dock.strip.part;
        let id = egui::Id::new(("models_strip_needs", part.map(|p| p as u8)));
        let needs: f32 = ctx.data(|d| d.get_temp(id)).unwrap_or(TALL + 24.0);
        let list = part == Some(Part::Product);
        let h = height(ctx.content_rect().height(), room, (!list).then_some(needs));
        egui::Panel::bottom("models_strip")
            .exact_size(h)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(t.panel)
                    .stroke(Stroke::new(1.0, t.line))
                    .corner_radius(egui::CornerRadius {
                        nw: 16,
                        ne: 16,
                        sw: 0,
                        se: 0,
                    }),
            )
            .show(root, |ui| {
                ws::style_scope(ui, &t);
                ui.spacing_mut().item_spacing.y = 0.0;
                self.strip_handle(ui, &t);
                self.strip_row(ui, &t, part);
                let body = ui.available_rect_before_wrap();
                let inner = body.shrink2(egui::vec2(8.0, 0.0));
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(body.intersect(ui.clip_rect()));
                child.spacing_mut().interact_size.y = TALL;
                match part {
                    Some(Part::Product) => self.strip_products(&mut child, &t, ctx),
                    other => {
                        egui::ScrollArea::vertical()
                            .id_salt(("models_strip", other.is_some(), other == Some(Part::Run)))
                            .show(&mut child, |ui| {
                                match other {
                                    Some(Part::Run) => self.strip_runs(ui, ctx),
                                    Some(_) => self.strip_hours(ui, ctx),
                                    None => self.strip_rest(ui, &t),
                                }
                                ui.add_space(4.0);
                                let used = ui.min_rect().height();
                                if (used - needs).abs() > 0.5 {
                                    ctx.data_mut(|d| d.insert_temp(id, used));
                                    ctx.request_repaint();
                                }
                            });
                    }
                }
                ui.allocate_rect(body, Sense::hover());
            });
    }

    fn strip_handle(&mut self, ui: &mut egui::Ui, t: &ws::Tokens) {
        let (r, handle) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), GRIP),
            Sense::click_and_drag(),
        );
        let pill = Rect::from_center_size(r.center(), egui::vec2(40.0, 5.0));
        let color = if handle.dragged() {
            t.text
        } else {
            t.text_faint
        };
        ui.painter().rect_filled(pill, 3.0, color);
        let moved = handle.total_drag_delta().map_or(0.0, |d| d.y);
        if handle.drag_stopped() && moved > 24.0 {
            self.dock.sheet = Sheet::Peek;
        } else if handle.clicked() || handle.drag_stopped() && moved < -24.0 {
            self.open_editor();
        }
        handle.named("Make the panel taller");
    }

    fn strip_row(&mut self, ui: &mut egui::Ui, t: &ws::Tokens, part: Option<Part>) {
        let input = self.model_panel_input();
        let tz = self.active_tz();
        let sel = input.sel;
        let run = self.guidance_run(self.active);
        let lead = format_lead(input.lead_min);
        let valid = run.map(|r| r + chrono::Duration::minutes(i64::from(input.lead_min)));
        let clock = valid.map_or(String::new(), |v| crate::timefmt::fmt_clock(v, tz, false));
        // The zone is in the row below and in what a reader hears.
        let short = match clock.rsplit_once(' ') {
            Some((time, _)) if time.contains(' ') => time.to_string(),
            _ => clock.clone(),
        };
        let run_main = run.map_or("\u{2026}".into(), |r| r.format("%HZ").to_string());
        let run_top = if input.run.is_some() { "Run" } else { "Latest" };
        let mut press = None;
        let mut editor = false;
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            let gap = 4.0;
            ui.spacing_mut().item_spacing.x = gap;
            let total = ui.available_width() - 8.0;
            let (run_w, hour_w) = if total < 340.0 {
                (54.0, 74.0)
            } else {
                (64.0, 84.0)
            };
            let product_w = (total - TALL - run_w - hour_w - 3.0 * gap).max(TALL);
            for (which, w, top, main, says) in [
                (
                    Part::Product,
                    product_w,
                    sel.model.label(),
                    sel.product.label().to_string(),
                    format!("{}. Search and pick a forecast product", name(sel)),
                ),
                (
                    Part::Run,
                    run_w,
                    run_top,
                    run_main.clone(),
                    format!("{run_top} {run_main}. Pick the model run"),
                ),
                (
                    Part::Hour,
                    hour_w,
                    short.as_str(),
                    lead.clone(),
                    format!("{lead}, {clock}. Pick the forecast hour"),
                ),
            ] {
                let open = part == Some(which);
                if control(ui, t, w, (top, &main), &says, open).clicked() {
                    press = Some((!open).then_some(which));
                }
            }
            let all = ui.add_sized(
                [TALL, TALL],
                egui::Button::new(ph::SLIDERS_HORIZONTAL).frame(false),
            );
            editor = all.named("All model controls").clicked();
        });
        if let Some(p) = press {
            self.dock.strip.part = p;
            self.dock.query.clear();
            self.dock.filter = LayerFilter::All;
        }
        if editor {
            self.open_editor();
        }
    }

    /// With nothing open: the presets, the one used last first, and what is on the map.
    fn strip_rest(&mut self, ui: &mut egui::Ui, t: &ws::Tokens) {
        let input = self.model_panel_input();
        let on = self.model_timeline_active();
        let last = &self.settings.model_preset_recent;
        let mut all: Vec<_> = self.settings.model_presets.iter().collect();
        all.sort_by_key(|p| last.iter().position(|id| *id == p.id).unwrap_or(usize::MAX));
        let mut open = None;
        egui::ScrollArea::horizontal()
            .id_salt("models_strip_presets")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for p in all {
                        let Some(sel) = p
                            .selection()
                            .filter(|s| s.model.unreadable_here().is_none())
                        else {
                            continue;
                        };
                        let now = on && last.first() == Some(&p.id) && sel == input.sel;
                        let b =
                            egui::Button::selectable(now, &p.name).min_size(egui::vec2(TALL, TALL));
                        if ui.add(b).on_hover_text(p.describes()).clicked() {
                            open = Some(p.id);
                        }
                    }
                    if self.settings.model_presets.is_empty() {
                        ui.weak("No presets. All model controls has a star that saves one.");
                    }
                });
            });
        if let Some(id) = open {
            self.open_preset(id);
        }
        let (words, wrong) = self.forecast_words(&input);
        let color = if wrong { t.warn } else { t.text_dim };
        ui.add(egui::Label::new(ws::text(&words, 12.0, color)).wrap());
    }

    /// What of the forecast is on the map, or why it is not, and whether that is a fault.
    fn forecast_words(&self, input: &crate::ui::model_panel::Input) -> (String, bool) {
        let model = input.sel.model.label();
        let lead = format_lead(input.lead_min);
        let run = self.guidance_run(self.active);
        let of = run.map_or(String::new(), |r| format!(" of {}", r.format("%HZ")));
        if input.sel.model.has_lead() && self.known_missing(self.active) {
            let next = "Pick another hour or run.";
            return (format!("{model} {lead}{of} is not published. {next}"), true);
        }
        if let Some(stamp) = &input.stamp {
            let run = stamp.run_time.or(run);
            let hour = run.map_or(String::new(), |r| format!(" {}", r.format("%HZ")));
            // "Latest" walks back to a run that has the hour: said, not left to be noticed.
            if let Some(newer) = stamp.run_time.and_then(|r| self.skipped_run(input, r)) {
                let words = format!("{} has no {lead}: this is", newer.format("%HZ"));
                return (format!("{words} the forecast of{hour}, not observed"), true);
            }
            // Short enough for one line on the narrowest phone: a second one is map.
            let ago = crate::ui::model_panel::ago(stamp.received_time, chrono::Utc::now());
            return (
                format!("{model}{hour} forecast, not observed \u{b7} fetched {ago}"),
                false,
            );
        }
        if let Some(two) = &input.compare.on {
            if two.2 == crate::app::CompareState::Ready {
                return ("Two runs compared, not observed".into(), false);
            }
        }
        (format!("Loading {model} {lead}{of}\u{2026}"), false)
    }

    /// Search and the filter in one row, for a sheet with little height.
    pub(super) fn short_search(&mut self, ui: &mut egui::Ui) -> (egui::Response, bool) {
        let mut enter = false;
        let mut out = None;
        ui.horizontal(|ui| {
            let filters = [
                (LayerFilter::All, "All"),
                (LayerFilter::Active, "On map"),
                (LayerFilter::Favorites, "Starred"),
            ];
            let which = |f: LayerFilter| filters.iter().find(|x| x.0 == f).map_or("", |x| x.1);
            let field_w = (ui.available_width() - 92.0 - ui.spacing().item_spacing.x).max(100.0);
            let field = ui.add_sized(
                [field_w, TALL],
                egui::TextEdit::singleline(&mut self.dock.query)
                    // Its own: with one from its place it changes when a keyboard takes the room,
                    // and a field that is no longer the same one drops the keyboard.
                    .id(egui::Id::new("models_search"))
                    .hint_text(format!("{}  Search", ph::MAGNIFYING_GLASS))
                    .vertical_align(egui::Align::Center),
            );
            enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            out = Some(field.named("Search layers, products and places"));
            egui::ComboBox::from_id_salt("models_strip_filter")
                .width(84.0)
                .selected_text(which(self.dock.filter))
                .show_ui(ui, |ui| {
                    ui.spacing_mut().interact_size.y = TALL;
                    for (f, label) in filters {
                        ui.selectable_value(&mut self.dock.filter, f, label);
                    }
                })
                .response
                .named(&format!("Show: {}", which(self.dock.filter)));
        });
        (out.expect("just drawn"), enter)
    }

    /// A newer run that is out, but without the hour on the map, when "Latest" is asked for.
    fn skipped_run(
        &self,
        input: &crate::ui::model_panel::Input,
        shown: chrono::DateTime<chrono::Utc>,
    ) -> Option<chrono::DateTime<chrono::Utc>> {
        let files = crate::app::run_browser::files(input.sel.model)?;
        let has = |r| self.run_inventory.has(files, r, input.lead_min);
        let newer = input.strip.rows.iter().rev().map(|r| r.run);
        newer
            .filter(|r| input.run.is_none() && *r > shown)
            .find(|r| has(*r) == Some(false) && !self.run_inventory.nothing_out(files, *r))
    }

    /// Search over every model's products, and the layers this panel lists.
    fn strip_products(&mut self, ui: &mut egui::Ui, t: &ws::Tokens, ctx: &egui::Context) {
        let sel = self.views[self.active].models.model_sel;
        let on = self.model_timeline_active();
        let (_, enter) = self.short_search(ui);
        let entries = self.palette_entries();
        let fields = &self.views[self.active].fields_on;
        let favorites = &self.settings.favorite_layers;
        let starred = |s: &Selection| favorites.iter().any(|f| f == s.layer().slug());
        let filter = self.dock.filter;
        let mut found = products(sel, &self.dock.query);
        found.retain(|s| match filter {
            LayerFilter::All => true,
            LayerFilter::Active => fields.contains(&s.layer()) && s.model == sel.model,
            LayerFilter::Favorites => starred(s),
        });
        // The rest of what Models has: contours and the like. Its products are above.
        let groups = group_entries(
            &entries,
            DockTab::Models,
            filter,
            &self.dock.query,
            favorites,
        );
        let others: Vec<usize> = groups
            .iter()
            .flat_map(|g| g.rows.iter().copied())
            .filter(|i| {
                let e = &entries[*i];
                e.category == "Models"
                    && !matches!(e.action, crate::app::PaletteAction::ToggleModelProduct(_))
            })
            .collect();
        let mut pick = found
            .first()
            .copied()
            .filter(|_| enter && !self.dock.query.is_empty());
        let mut other = None;
        egui::ScrollArea::vertical()
            .id_salt("models_strip_found")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let wide = ui.available_width();
                let row = egui::vec2(wide, TALL);
                for s in &found {
                    let shown = on && *s == sel;
                    let b = egui::Button::selectable(shown, name(*s)).min_size(row);
                    if ui.add(b).on_hover_text(s.product.blurb()).clicked() {
                        pick = Some(*s);
                    }
                }
                for i in &others {
                    let e = &entries[*i];
                    let b = egui::Button::selectable(e.on == Some(true), &e.label).min_size(row);
                    if ui.add(b).on_hover_text(e.desc).clicked() {
                        other = Some(e.action);
                    }
                }
                if found.is_empty() && others.is_empty() {
                    ui.label(ws::text("Nothing matches.", 12.0, t.text_dim));
                }
            });
        if other.is_none() && pick.is_none() && enter && found.is_empty() {
            other = others.first().map(|i| entries[*i].action);
        }
        if let Some(s) = pick {
            self.commit_model_selection(s, true);
        }
        if let Some(a) = other {
            self.apply_palette(a, ctx);
        }
        if pick.is_some() || other.is_some() {
            self.strip_done(ctx);
        }
    }

    /// Something was picked: its control shuts and the keyboard goes.
    fn strip_done(&mut self, ctx: &egui::Context) {
        self.dock.strip.part = None;
        self.dock.query.clear();
        self.dock.filter = LayerFilter::All;
        if let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
    }

    fn strip_runs(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let input = self.model_panel_input();
        let tz = self.active_tz();
        let mut actions = crate::ui::layer_options::UiActions::default();
        crate::ui::run_strip::buttons(ui, &input.strip, input.run.is_none(), tz, &mut actions);
        let chosen = matches!(
            actions.palette,
            Some(crate::app::PaletteAction::SetModelRun(_))
        );
        crate::ui::run_strip::hold(ui, &input.strip, TALL, &mut actions);
        self.apply_ui_actions(actions, ctx);
        if chosen {
            self.strip_done(ctx);
        }
    }

    fn strip_hours(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let input = self.model_panel_input();
        let tz = self.active_tz();
        let mut actions = crate::ui::layer_options::UiActions::default();
        let step = crate::app::PaletteAction::StepModelLead;
        let hours = self.run_hours(self.active);
        self.lined_run = self.guidance_run(self.active);
        let mut chosen = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let square = egui::vec2(TALL - 8.0, TALL);
            let back = ui.add(egui::Button::new("\u{2039}").min_size(square));
            if back.named("Previous forecast hour").clicked() {
                actions.palette = Some(step(-1));
            }
            let w = ui.available_width() - TALL;
            egui::ScrollArea::horizontal()
                .id_salt("models_strip_hours")
                .max_width(w)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (lead, valid, out) in &hours {
                            let now = *lead == input.lead_min;
                            let clock = crate::timefmt::fmt_clock(*valid, tz, false);
                            let gone = *out == Some(false);
                            let under = if gone { "not out" } else { clock.as_str() };
                            let text = format!("{}\n{under}", format_lead(*lead));
                            let b =
                                egui::Button::selectable(now, egui::RichText::new(text).size(12.0))
                                    .min_size(egui::vec2(66.0, TALL));
                            let full = crate::timefmt::fmt_date_clock(*valid, tz);
                            let says = format!(
                                "{}, {full}{}",
                                format_lead(*lead),
                                if gone { ", not published" } else { "" }
                            );
                            let r = ui.add_enabled(!gone, b).named_toggle(&says, now);
                            if r.clicked() {
                                actions.palette =
                                    Some(crate::app::PaletteAction::SetModelLead(*lead));
                                chosen = true;
                            }
                            // It opens at the hour on the map, and follows the arrows.
                            let id = egui::Id::new("models_strip_hour");
                            if now && ui.data(|d| d.get_temp::<u16>(id)) != Some(*lead) {
                                r.scroll_to_me(Some(egui::Align::Center));
                                ui.data_mut(|d| d.insert_temp(id, *lead));
                            }
                        }
                    });
                });
            let next = ui.add(egui::Button::new("\u{203a}").min_size(square));
            if next.named("Next forecast hour").clicked() {
                actions.palette = Some(step(1));
            }
        });
        let missing = hours.iter().filter(|h| h.2 == Some(false)).count();
        if missing > 0 {
            let s = if missing == 1 { "" } else { "s" };
            ui.weak(format!("{missing} hour{s} of this run not published"));
        }
        crate::ui::model_panel::beside_ui(
            ui,
            input.beside,
            input.beside_words.as_deref(),
            true,
            tz,
            &mut actions,
        );
        self.apply_ui_actions(actions, ctx);
        if chosen {
            self.strip_done(ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_browser::Product;

    #[test]
    fn the_low_sheet_keeps_to_its_share_and_large_type_still_has_a_row() {
        for (screen, bars) in [(568.0, 0.0), (844.0, 81.0), (640.0, 24.0)] {
            let screen = screen - bars;
            let open = height(screen, screen - 48.0, None);
            assert!(open <= screen * SHARE + 0.01, "{screen}: {open}");
            assert!(open - GRIP - TALL >= LEAST, "{screen}: {open}");
            assert!(height(screen, screen - 48.0, Some(72.0)) <= open);
        }
        // Text at twice the size halves the points: a row and its control, and some map.
        let (screen, room) = (284.0, 236.0);
        let h = height(screen, room, None);
        assert!(h >= GRIP + TALL + LEAST && h <= room - 40.0, "{h}");
    }

    #[test]
    fn a_search_finds_products_of_every_model_in_any_word_order() {
        let sel = Selection {
            model: BModel::Hrrr,
            product: Product::Reflectivity,
        };
        assert_eq!(products(sel, "")[0], sel);
        let rap = products(sel, "cape rap");
        assert!(!rap.is_empty() && rap.iter().all(|s| s.model == BModel::Rap));
        assert_eq!(rap[0].product, Product::Cape);
        assert!(products(sel, "no such thing").is_empty());
        let all = products(sel, "reflectivity");
        assert_eq!(all[0], sel);
    }
}

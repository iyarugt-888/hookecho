//! The Layers panel: search, the All / Active / Favorites filter, and the command registry as a
//! tree of categories. The Models and Analysis tabs draw their controls above the tree.

use super::*;
use crate::ui::a11y::Named as _;
use egui::{FontId, Rect, Sense, Stroke};
use egui_phosphor::regular as ph;

/// One tree row's height: tight enough to see a category at a glance, tall enough to hit.
fn row_h() -> f32 {
    ws::touch_size(26.0, 36.0)
}

/// What a click in the tree asked for.
enum Hit {
    Row(crate::app::PaletteAction),
    Star(&'static str),
    /// A field layer's opacity, dragged on its Active-filter control row.
    Opacity(crate::render::FieldLayer, f32),
}

/// The height of the control row under an active layer in the Active filter.
fn control_row_h() -> f32 {
    ws::touch_size(22.0, 34.0)
}

/// What an active layer's control row offers (design plan §3.1): an opacity fader for the layers
/// that paint through the field pipeline, where opacity is a per-frame uniform, and a remove
/// button for any row whose action switches the layer back off. A radar moment has neither:
/// it is the pane's product, not a layer on it, so there is nothing to fade or remove.
fn row_controls(action: crate::app::PaletteAction) -> (Option<crate::render::FieldLayer>, bool) {
    use crate::app::{OverlayToggle as O, PaletteAction as A};
    match action {
        A::ToggleField(l) => (Some(l), true),
        // Switches that link panes or open a window: on, but nothing on the map to remove.
        A::ToggleOverlay(
            O::AlertPanel
            | O::LinkCameras
            | O::LinkTimes
            | O::LockSourceTime
            | O::LinkSite
            | O::LinkCursor
            | O::LinkStorm
            | O::MiniLoop,
        ) => (None, false),
        A::ToggleOverlay(_) | A::ToggleModelProduct(_) => (None, true),
        _ => (None, false),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum SearchSubmit {
    Action(crate::app::PaletteAction),
    Place(String),
}

/// Enter uses the same visible search results as a click. A time command takes precedence;
/// otherwise it opens the first layer row, or offers the place lookup when nothing matches.
fn submit_search(
    entries: &[PaletteEntry],
    tab: DockTab,
    filter: LayerFilter,
    query: &str,
    favorites: &[String],
    day: chrono::NaiveDate,
) -> Option<SearchSubmit> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    if let Some(command) = crate::ui::layers_panel::command_entry(query, day) {
        return Some(SearchSubmit::Action(command.action));
    }
    if let Some(i) = group_entries(entries, tab, filter, query, favorites)
        .first()
        .and_then(|group| group.rows.first())
    {
        return Some(SearchSubmit::Action(entries[*i].action));
    }
    Some(SearchSubmit::Place(query.to_string()))
}

impl HookEchoApp {
    fn model_shortcuts(
        &mut self,
        ui: &mut egui::Ui,
        input: &crate::ui::model_panel::Input,
    ) -> Option<crate::model_browser::Selection> {
        use crate::model_browser::Selection;
        let slug = input.sel.slug();
        let pinned = self.settings.model_favorites.contains(&slug);
        let mut choice = None;
        egui::ScrollArea::horizontal()
            .id_salt("quick_models")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().interact_size.y = ws::touch_size(26.0, 48.0);
                    if ui
                        .button(if pinned { "Unpin" } else { "Pin" })
                        .named("Pin or unpin this model and product")
                        .clicked()
                    {
                        if pinned {
                            self.settings.model_favorites.retain(|x| x != &slug);
                        } else {
                            self.settings.model_favorites.push(slug.clone());
                        }
                        self.settings.save();
                    }
                    let mut seen = std::collections::HashSet::new();
                    let hrrr = Selection::default().slug();
                    for key in self
                        .settings
                        .model_favorites
                        .iter()
                        .chain(std::iter::once(&hrrr))
                        .chain(&self.settings.model_recent)
                    {
                        if !seen.insert(key) {
                            continue;
                        }
                        let Some(sel) = Selection::from_slug(key) else {
                            continue;
                        };
                        let label = format!("{} · {}", sel.model.label(), sel.product.label());
                        if ui
                            .add_enabled(
                                sel.model.unreadable_here().is_none(),
                                egui::Button::selectable(input.sel == sel, label),
                            )
                            .clicked()
                        {
                            choice = Some(sel);
                        }
                    }
                });
            });
        choice
    }

    pub(super) fn dock_layers(&mut self, host: Host<'_>, ctx: &egui::Context) {
        if !self.dock.layers.open {
            return;
        }
        let t = self.ws_tokens();
        let entries = self.palette_entries();
        let active = entries.iter().filter(|e| e.on == Some(true)).count();
        let mut hit = None;
        let selected_day = self.views[self.active].timeline.date;
        let focus_search = std::mem::take(&mut self.dock.focus_search);
        let mut search_enter = false;
        let mut fly_to = None;
        let mut footer = None;
        let model_input = self.model_panel_input();
        let mut shortcut = None;
        let model_on = self.views[self.active].fields_on.clone();
        let model_tz = self.active_tz();
        let mut ui_actions = crate::ui::layer_options::UiActions::default();
        let place = self.dock.layers.place;
        let floating = place == Place::Float;
        let collapsed = floating && self.dock.layers.collapsed;
        let map_rect = self.chrome_rect;
        // A floating window has no panel to fill, so it gets a height of its own.
        let float_list_h = (map_rect.height() - 170.0).clamp(160.0, 480.0);
        let mut header = ws::HeaderAction::None;
        // The paint-order list's inputs: the pane's field layers that are on, and each one's row
        // name and glyph from the registry, so it reads the same as the tree below it.
        let field_active: Vec<crate::render::FieldLayer> =
            self.views[self.active].fields_on.iter().copied().collect();
        let field_names = |l: crate::render::FieldLayer| {
            entries
                .iter()
                .find(|e| e.action == crate::app::PaletteAction::ToggleField(l))
                .map_or_else(
                    || (format!("{l:?}"), ph::STACK),
                    |e| (e.label.clone(), crate::ui::layers_panel::glyph(e)),
                )
        };
        let mut order_hit = None;
        tool_window(
            host,
            ToolWindow {
                id: "dock_layers",
                place,
                width: LEFT_WIDTH,
                float_at: map_rect.left_top() + egui::vec2(12.0, 12.0),
            },
            map_rect,
            &t,
            |ui| {
                header = ws::window_header(
                    ui,
                    &t,
                    ph::STACK,
                    "Layers",
                    Some(place),
                    floating.then_some(collapsed),
                );
                if collapsed {
                    return;
                }
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        // A phone has no app bar for the workspace tabs: they sit here instead.
                        if self.dock.phone {
                            let labels: Vec<&str> =
                                DockTab::ALL.iter().map(|t| t.label()).collect();
                            let at = DockTab::ALL.iter().position(|x| *x == self.dock.tab);
                            if let Some(i) = ws::chips(ui, &t, &labels, at) {
                                self.dock.tab = DockTab::ALL[i];
                            }
                            ui.add_space(4.0);
                        }
                        let search = ui.add(
                            egui::TextEdit::singleline(&mut self.dock.query)
                                .hint_text(format!(
                                    "{}  Search layers, sites, tools (Ctrl+K)",
                                    ph::MAGNIFYING_GLASS
                                ))
                                .desired_width(f32::INFINITY),
                        );
                        if focus_search {
                            search.request_focus();
                        }
                        search_enter = (search.has_focus() || search.lost_focus())
                            && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.add_space(4.0);
                        let active_label = format!("Active ({active})");
                        let labels = ["All", active_label.as_str(), "Favorites"];
                        let selected = match self.dock.filter {
                            LayerFilter::All => 0,
                            LayerFilter::Active => 1,
                            LayerFilter::Favorites => 2,
                        };
                        if let Some(i) = ws::segmented(ui, &t, &labels, selected) {
                            self.dock.filter = [
                                LayerFilter::All,
                                LayerFilter::Active,
                                LayerFilter::Favorites,
                            ][i];
                        }
                    });
                let groups = group_entries(
                    &entries,
                    self.dock.tab,
                    self.dock.filter,
                    &self.dock.query,
                    &self.settings.favorite_layers,
                );
                // Typed commands ("time 21:30Z", "at now") share the search box.
                let command =
                    crate::ui::layers_panel::command_entry(&self.dock.query, selected_day);
                let footer_h = 40.0;
                let list_h = if floating {
                    float_list_h
                } else {
                    (ui.available_height() - footer_h).max(80.0)
                };
                egui::ScrollArea::vertical()
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        // The tab's own controls come first while the tree is showing that tab;
                        // a search or a filter is about layers, so they step aside for it.
                        let plain =
                            self.dock.query.is_empty() && self.dock.filter == LayerFilter::All;
                        if plain && self.views.len() > 1 {
                            self.spatial_group_ui(ui);
                        }
                        if plain && self.dock.tab == DockTab::Models {
                            egui::Frame::NONE
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    shortcut = self.model_shortcuts(ui, &model_input);
                                    if !self.dock.phone {
                                        self.model_group_ui(ui);
                                    }
                                    let models = &mut self.views[self.active].models;
                                    crate::ui::model_panel::show(
                                        ui,
                                        &model_input,
                                        self.dock.phone,
                                        &model_on,
                                        model_tz,
                                        &mut models.env_cape_ml,
                                        &mut models.env_srh_km,
                                        &mut self.fields,
                                        &mut ui_actions,
                                    );
                                    if self.dock.phone {
                                        self.model_group_ui(ui);
                                    }
                                });
                        }
                        if plain && self.dock.tab == DockTab::Satellite {
                            egui::Frame::NONE
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    crate::ui::layer_options::qpe_window_control(
                                        ui,
                                        &model_on,
                                        &mut ui_actions,
                                    );
                                    crate::ui::layer_options::flash_ari_window_control(
                                        ui,
                                        &model_on,
                                        &mut ui_actions,
                                    );
                                    crate::ui::layer_options::echo_top_threshold_control(
                                        ui,
                                        &model_on,
                                        &mut ui_actions,
                                    );
                                    crate::ui::layer_options::isotherm_level_control(
                                        ui,
                                        &model_on,
                                        &mut ui_actions,
                                    );
                                });
                        }
                        if plain && self.dock.tab == DockTab::Analysis {
                            egui::Frame::NONE
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 4.0;
                                    ui.label(ws::text(
                                        "Settings of the layers that are on",
                                        11.5,
                                        t.text_dim,
                                    ));
                                    self.layer_options_body(ui, &mut ui_actions);
                                });
                        }
                        if self.dock.filter == LayerFilter::Active && self.dock.query.is_empty() {
                            ui.add_space(6.0);
                            order_hit = super::order::paint_order_group(
                                ui,
                                &t,
                                &field_active,
                                &self.settings.field_order,
                                &field_names,
                            );
                        }
                        // A typed command answers first; a place name is the explicit last row.
                        if let Some(c) = &command {
                            if ws::button(ui, &t, &c.label, ui.available_width() - 20.0)
                                .on_hover_text(c.desc)
                                .clicked()
                            {
                                hit = Some(Hit::Row(c.action));
                            }
                            ui.add_space(4.0);
                        }
                        if groups.is_empty() {
                            let why = match self.dock.filter {
                                LayerFilter::Favorites if self.dock.query.is_empty() => {
                                    "No favourites yet: star a layer to keep it here."
                                }
                                LayerFilter::Active if self.dock.query.is_empty() => {
                                    "Nothing is switched on."
                                }
                                _ => "Nothing matches.",
                            };
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.add_space(12.0);
                                ui.label(ws::text(why, 12.0, t.text_dim));
                            });
                        }
                        // While searching or filtering, every category left standing has
                        // something in it the user asked for, so it opens regardless of the
                        // collapsed state it was left in.
                        let force_open = !plain;
                        for g in &groups {
                            if let Some(h) = group(
                                ui,
                                &t,
                                g,
                                &entries,
                                force_open,
                                &self.settings.favorite_layers,
                                (self.dock.filter == LayerFilter::Active)
                                    .then_some(&self.settings.field_opacity),
                            ) {
                                hit = Some(h);
                            }
                        }
                    });
                let query = self.dock.query.trim();
                if !query.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        let label = format!("{}  Fly to \u{201c}{query}\u{201d}", ph::MAP_PIN);
                        if ws::button(ui, &t, &label, ui.available_width() - 10.0)
                            .named("Look the place up and move the map there")
                            .clicked()
                        {
                            fly_to = Some(query.to_string());
                        }
                    });
                    ui.add_space(4.0);
                }
                // The footer: the ways to add a layer that is not in the registry yet.
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), footer_h),
                    Sense::hover(),
                );
                ui.painter().line_segment(
                    [rect.left_top(), rect.right_top()],
                    Stroke::new(1.0, t.line),
                );
                let mut row = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect.shrink2(egui::vec2(10.0, 6.0)))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                if ws::icon_button(&mut row, &t, ph::UPLOAD_SIMPLE, "Import\u{2026}", false)
                    .named("Import a GeoJSON or Shapefile as an overlay")
                    .clicked()
                {
                    footer = Some(crate::app::PaletteAction::ImportGis);
                }
                if ws::icon_button(
                    &mut row,
                    &t,
                    ph::SLIDERS_HORIZONTAL,
                    "Manage\u{2026}",
                    false,
                )
                .named("Order, group and configure layers")
                .clicked()
                {
                    footer = Some(crate::app::PaletteAction::OpenWindow(
                        AppWindow::LayerManager,
                    ));
                }
            },
        );
        if let Some(choice) = shortcut {
            self.commit_model_selection(choice, true);
            if self.dock.phone {
                self.dock.sheet = Sheet::Peek;
            }
        }
        // The model controls and the layer options both report through one actions struct.
        let from_panels = ui_actions.palette.take();
        self.apply_ui_actions(ui_actions, ctx);
        self.dock.apply_header(DockWin::Layers, header);
        match order_hit {
            Some(super::order::OrderHit::Move {
                moved,
                target,
                above,
            }) => {
                let order = crate::render::FieldLayer::paint_order(&self.settings.field_order);
                let shown: Vec<_> = order
                    .iter()
                    .rev()
                    .copied()
                    .filter(|l| field_active.contains(l))
                    .collect();
                if let Some(new) = super::order::move_layer(
                    &self.settings.field_order,
                    &shown,
                    moved,
                    target,
                    above,
                ) {
                    self.settings.field_order = new;
                }
            }
            Some(super::order::OrderHit::Reset) => self.settings.field_order.clear(),
            None => {}
        }
        if search_enter && hit.is_none() {
            match submit_search(
                &entries,
                self.dock.tab,
                self.dock.filter,
                &self.dock.query,
                &self.settings.favorite_layers,
                selected_day,
            ) {
                Some(SearchSubmit::Action(action)) => hit = Some(Hit::Row(action)),
                Some(SearchSubmit::Place(place)) => fly_to = Some(place),
                None => {}
            }
        }
        match hit {
            Some(Hit::Row(a)) => self.apply_palette(a, ctx),
            Some(Hit::Star(slug)) => {
                crate::ui::layers_panel::toggle_favorite(&mut self.settings.favorite_layers, slug);
            }
            Some(Hit::Opacity(layer, v)) => {
                // Read per frame into the grid uniform: no rebuild, the next frame shows it.
                self.settings.field_opacity.insert(layer, v);
            }
            None => {}
        }
        for a in [from_panels, footer].into_iter().flatten() {
            self.apply_palette(a, ctx);
        }
        if let Some(place) = fly_to {
            self.start_place_search(place, ctx);
        }
    }
}

/// One category: a header row that folds it, then its rows.
fn group(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    g: &Group,
    entries: &[PaletteEntry],
    force_open: bool,
    favorites: &[String],
    opacity: Option<&std::collections::HashMap<crate::render::FieldLayer, f32>>,
) -> Option<Hit> {
    let id = ui.make_persistent_id(("dock_group", g.category));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        matches!(g.category, "Radar" | "Models" | "National" | "Severe"),
    );
    if force_open {
        state.set_open(true);
    }
    let best = g.category == BEST;
    let tint = category_color(g.category);
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), row_h() + 2.0),
        Sense::click(),
    );
    let name = if best {
        "Best matches"
    } else {
        crate::ui::layers_panel::category_name(g.category)
    };
    let resp = resp.named_toggle(name, state.is_open());
    if resp.clicked() {
        state.toggle(ui);
    }
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 0.0, t.panel_hi);
    }
    let y = rect.center().y;
    p.text(
        egui::pos2(rect.left() + 12.0, y),
        egui::Align2::LEFT_CENTER,
        if state.is_open() {
            ph::CARET_DOWN
        } else {
            ph::CARET_RIGHT
        },
        FontId::proportional(11.0),
        t.text_dim,
    );
    p.text(
        egui::pos2(rect.left() + 28.0, y),
        egui::Align2::LEFT_CENTER,
        if best {
            ph::MAGNIFYING_GLASS
        } else {
            crate::ui::layers_panel::category_glyph(g.category)
        },
        FontId::proportional(14.0),
        if best { t.accent } else { tint },
    );
    p.text(
        egui::pos2(rect.left() + 48.0, y),
        egui::Align2::LEFT_CENTER,
        name,
        FontId::proportional(13.0),
        t.text,
    );
    p.text(
        egui::pos2(rect.right() - 12.0, y),
        egui::Align2::RIGHT_CENTER,
        format!("{}/{}", g.on, g.rows.len()),
        FontId::proportional(11.5),
        if g.on > 0 { t.accent } else { t.text_faint },
    );
    let mut hit = None;
    state.show_body_unindented(ui, |ui| {
        for &i in &g.rows {
            // A best match keeps its own category's tint, so it still says what kind of row it is.
            let tint = if best {
                category_color(entries[i].category)
            } else {
                tint
            };
            if let Some(h) = row(ui, t, &entries[i], tint, favorites, opacity) {
                hit = Some(h);
            }
        }
    });
    hit
}

/// One layer: a checkbox (or, for a one-shot action, nothing to tick), the layer's glyph in its
/// category's tint, the name, its feed's health, and a star for the layers that can be starred.
fn row(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    e: &PaletteEntry,
    tint: egui::Color32,
    favorites: &[String],
    opacity: Option<&std::collections::HashMap<crate::render::FieldLayer, f32>>,
) -> Option<Hit> {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h()), Sense::click());
    let on = e.on == Some(true);
    let slug = favorite_slug(e);
    // In the Active filter an active layer's own remove button takes the row's last slot and the
    // star and health mark move one slot in.
    let (fade, removable) = row_controls(e.action);
    let managing = opacity.is_some() && on;
    // The star and the remove button: 20 points under a pointer, a fingertip's on a tablet.
    let tap = ws::touch_size(20.0, 32.0);
    let shift = if managing && removable {
        tap + 2.0
    } else {
        0.0
    };
    let star_rect = Rect::from_center_size(
        egui::pos2(rect.right() - 8.0 - tap / 2.0 - shift, rect.center().y),
        egui::vec2(tap, tap),
    );
    let star = slug.map(|s| {
        (
            s,
            ui.interact(star_rect, ui.id().with(("dock_star", s)), Sense::click()),
        )
    });
    let over_star = star.as_ref().is_some_and(|(_, r)| r.hovered());
    let accessible_label = if let Some(health) = &e.health {
        let (word, _) = crate::ui::layers_panel::health_look(health.state());
        format!("{}; {} source: {word}", e.label, health.source)
    } else {
        e.label.clone()
    };
    let resp = if e.desc.is_empty() {
        resp.named_toggle(&accessible_label, on)
    } else {
        resp.named_toggle(&accessible_label, on)
            .on_hover_text(e.desc)
    };
    let p = ui.painter();
    if on {
        p.rect_filled(rect, 0.0, t.accent_soft().gamma_multiply(0.5));
        // The selected-state edge: a wash alone is easy to miss on a dim panel.
        p.rect_filled(
            Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())),
            0.0,
            t.accent,
        );
    } else if resp.hovered() || over_star {
        p.rect_filled(rect, 0.0, t.panel_hi);
    }
    let y = rect.center().y;
    let mut x = rect.left() + 30.0;
    if let Some(is_on) = e.on {
        let bx = Rect::from_center_size(egui::pos2(x + 7.0, y), egui::vec2(14.0, 14.0));
        if is_on {
            p.rect_filled(bx, 3.0, t.accent);
            p.text(
                bx.center(),
                egui::Align2::CENTER_CENTER,
                ph::CHECK,
                FontId::proportional(11.0),
                egui::Color32::WHITE,
            );
        } else {
            p.rect(
                bx,
                3.0,
                t.field,
                Stroke::new(1.0, if resp.hovered() { t.accent } else { t.line }),
                egui::StrokeKind::Inside,
            );
        }
    }
    x += 22.0;
    p.text(
        egui::pos2(x, y),
        egui::Align2::LEFT_CENTER,
        crate::ui::layers_panel::glyph(e),
        FontId::proportional(14.0),
        if on { tint } else { tint.gamma_multiply(0.7) },
    );
    x += 22.0;
    // The name gets whatever the trailing marks leave, cut with an ellipsis rather than spilling
    // under the star.
    let right = rect.right() - 34.0 - shift - if e.health.is_some() { 14.0 } else { 0.0 };
    let mut job = egui::text::LayoutJob::simple_singleline(
        e.label.clone(),
        FontId::proportional(12.5),
        if on { egui::Color32::WHITE } else { t.text },
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(20.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    p.galley(egui::pos2(x, y - galley.size().y / 2.0), galley, t.text);
    if let Some(h) = &e.health {
        let (word, color) = crate::ui::layers_panel::health_look(h.state());
        let mark = egui::pos2(rect.right() - 40.0 - shift, y);
        p.text(
            mark,
            egui::Align2::CENTER_CENTER,
            health_glyph(h.state()),
            FontId::proportional(12.0),
            color,
        );
        let mark_rect = Rect::from_center_size(mark, egui::vec2(14.0, 16.0));
        ui.interact(
            mark_rect,
            ui.id().with(("dock_health", &e.label)),
            Sense::hover(),
        )
        .on_hover_text(format!("{}: {word}", h.source));
    }
    let mut hit = None;
    if let Some((s, star_resp)) = star {
        let starred = favorites.iter().any(|f| f == s);
        // An unstarred star only shows while the row is under the pointer, so the list reads as
        // names, not as a column of hollow stars. A touch tablet has no pointer: it shows faint.
        if starred || resp.hovered() || star_resp.hovered() || ws::touch_tablet() {
            ui.painter().text(
                star_rect.center(),
                egui::Align2::CENTER_CENTER,
                ph::STAR,
                FontId::proportional(13.0),
                if starred {
                    t.warn
                } else if star_resp.hovered() {
                    t.text
                } else {
                    t.text_faint
                },
            );
        }
        let star_resp = star_resp.named_toggle(
            if starred {
                "Remove from favourites"
            } else {
                "Add to favourites"
            },
            starred,
        );
        if star_resp.clicked() {
            hit = Some(Hit::Star(s));
        }
    }
    if managing && removable {
        let r = Rect::from_center_size(
            egui::pos2(rect.right() - 8.0 - tap / 2.0, y),
            egui::vec2(tap, tap),
        );
        let x_resp = ui
            .interact(r, ui.id().with(("dock_remove", &e.label)), Sense::click())
            .named(&format!("Remove {}", e.label))
            .on_hover_text("Remove from the map");
        if x_resp.hovered() {
            ui.painter().rect_filled(r.shrink(1.0), 3.0, t.field_hi);
        }
        ui.painter().text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            ph::X,
            FontId::proportional(12.0),
            if x_resp.hovered() {
                t.danger
            } else {
                t.text_dim
            },
        );
        if x_resp.clicked() {
            hit = Some(Hit::Row(e.action));
        }
    }
    if hit.is_none() && resp.clicked() {
        hit = Some(Hit::Row(e.action));
    }
    if let (Some(levels), Some(layer), true) = (opacity, fade, on) {
        if let Some(h) = fade_row(ui, t, e, layer, levels) {
            hit = Some(h);
        }
    }
    hit
}

/// The row under an active field layer: its opacity, lined up under the layer's name so it reads
/// as belonging to the row above.
fn fade_row(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    e: &PaletteEntry,
    layer: crate::render::FieldLayer,
    levels: &std::collections::HashMap<crate::render::FieldLayer, f32>,
) -> Option<Hit> {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), control_row_h()),
        Sense::hover(),
    );
    let p = ui.painter();
    p.rect_filled(rect, 0.0, t.accent_soft().gamma_multiply(0.25));
    p.rect_filled(
        Rect::from_min_size(rect.min, egui::vec2(2.0, rect.height())),
        0.0,
        t.accent,
    );
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(
                rect.with_min_x(rect.left() + 52.0)
                    .shrink2(egui::vec2(0.0, 2.0)),
            )
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 6.0;
    let mut v = levels.get(&layer).copied().unwrap_or(1.0);
    row.label(ws::text(ph::DROP_HALF, 13.0, t.text_dim))
        .on_hover_text("Opacity");
    let width = (row.available_width() - 56.0).clamp(50.0, 160.0);
    let label = format!("{} opacity", e.label);
    let mut hit = None;
    if ws::fader(&mut row, t, &mut v, 0.05, width, &label)
        .on_hover_text("Opacity; with focus, the arrow keys step it by 5%")
        .changed()
    {
        hit = Some(Hit::Opacity(layer, v));
    }
    row.label(ws::mono(format!("{:>3.0}%", v * 100.0), 11.0, t.text_dim));
    hit
}

#[cfg(test)]
mod search_tests {
    use super::*;
    use crate::app::PaletteAction;

    fn entry(label: &str, category: &'static str, action: PaletteAction) -> PaletteEntry {
        PaletteEntry {
            label: label.to_string(),
            category,
            action,
            on: None,
            desc: "",
            common: false,
            key: None,
            health: None,
        }
    }

    #[test]
    fn enter_uses_the_visible_result_or_place_lookup() {
        let entries = [
            entry("Velocity", "Radar", PaletteAction::Reload),
            entry("KTLX", "Sites", PaletteAction::GoLive),
        ];
        let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 24).unwrap();
        let submit =
            |query| submit_search(&entries, DockTab::Radar, LayerFilter::All, query, &[], day);
        assert_eq!(
            submit("KTLX"),
            Some(SearchSubmit::Action(PaletteAction::GoLive))
        );
        assert_eq!(
            submit("at now"),
            Some(SearchSubmit::Action(PaletteAction::GoLive))
        );
        assert_eq!(
            submit("Norman, Oklahoma"),
            Some(SearchSubmit::Place("Norman, Oklahoma".into()))
        );
        assert_eq!(submit("  "), None);
    }

    #[test]
    fn enter_activates_an_exact_layer_match_ahead_of_looser_matches() {
        let entries = [
            entry("Satellite infrared", "Satellite", PaletteAction::Reload),
            entry("Infrared", "Satellite", PaletteAction::GoLive),
            entry("Infrared cloud tops", "Satellite", PaletteAction::Reload),
        ];
        assert_eq!(
            submit_search(
                &entries,
                DockTab::Radar,
                LayerFilter::All,
                "infrared",
                &[],
                chrono::NaiveDate::from_ymd_opt(2026, 10, 1).unwrap()
            ),
            Some(SearchSubmit::Action(PaletteAction::GoLive))
        );
    }
}

#[cfg(test)]
mod control_tests {
    use super::*;
    use crate::app::{OverlayToggle, PaletteAction};
    use crate::render::FieldLayer;

    #[test]
    fn only_map_layers_get_fade_and_remove() {
        assert_eq!(
            row_controls(PaletteAction::ToggleField(FieldLayer::Mrms)),
            (Some(FieldLayer::Mrms), true)
        );
        assert_eq!(
            row_controls(PaletteAction::ToggleOverlay(OverlayToggle::Metar)),
            (None, true)
        );
        // Linking panes is a mode, not a layer: nothing to take off the map.
        assert_eq!(
            row_controls(PaletteAction::ToggleOverlay(OverlayToggle::LinkCursor)),
            (None, false)
        );
        assert_eq!(row_controls(PaletteAction::Reload), (None, false));
    }
}

#[cfg(test)]
mod health_tests {
    use super::*;

    #[test]
    fn source_health_states_have_distinct_visible_shapes() {
        let states = [
            HealthState::Fresh,
            HealthState::Fetching,
            HealthState::Delayed,
            HealthState::Stale,
            HealthState::Cached,
            HealthState::Failed,
            HealthState::Waiting,
        ];
        let glyphs: std::collections::HashSet<_> = states.map(health_glyph).into_iter().collect();
        assert_eq!(glyphs.len(), states.len());
    }
}

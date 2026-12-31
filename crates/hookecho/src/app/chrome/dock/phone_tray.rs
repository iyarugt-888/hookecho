//! The phone's quick tools: which of them stand on the map, in what order, and the panel that has
//! them all.
//!
//! The round menu button unfolds the user's own tray over the map ([`QuickTray`]). Whatever is not
//! in it, or does not fit a short map, is in the panel ([`HookEchoApp::phone_quick_panel`]), which
//! the tray's last button and the menu behind the logo open. The panel is a modal: the focus stays
//! in it, Back leaves it a page at a time, and the focus returns to where it was.

use super::phone::{product_rows, tool_rows, Nudge};
use super::*;
use crate::ui::a11y::Named as _;
use crate::ui::reader;
use egui::{FontId, Rect, Sense};
use egui_phosphor::regular as ph;
use serde::{Deserialize, Serialize};

/// Seconds the unfolded tray stays after the last touch, unless it is kept open.
const TRAY_HOLD: f64 = 6.0;
/// Tools that can stay on the map while the tray is folded.
const MAX_PINNED: usize = 2;
/// A row or button a finger can hit.
const TOUCH: f32 = 48.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickTool {
    Layers,
    Display,
    Map3d,
    Center,
    Measure,
    Tools,
    FullScreen,
    TiltDown,
    TiltUp,
    Product,
    Site,
    Previous,
    Next,
    Live,
    Forecast,
    Archive,
}

impl QuickTool {
    pub const ALL: [Self; 16] = [
        Self::Layers,
        Self::Display,
        Self::Map3d,
        Self::Center,
        Self::Measure,
        Self::Tools,
        Self::FullScreen,
        Self::TiltDown,
        Self::TiltUp,
        Self::Product,
        Self::Site,
        Self::Previous,
        Self::Next,
        Self::Live,
        Self::Forecast,
        Self::Archive,
    ];

    pub(super) fn glyph(self) -> &'static str {
        match self {
            Self::Layers => ph::STACK,
            Self::Display => ph::STACK_SIMPLE,
            Self::Map3d => ph::CUBE,
            Self::Center => ph::CROSSHAIR,
            Self::Measure => ph::RULER,
            Self::Tools => ph::WRENCH,
            Self::FullScreen => ph::ARROWS_OUT,
            Self::TiltDown => ph::CARET_DOWN,
            Self::TiltUp => ph::CARET_UP,
            Self::Product => ph::PALETTE,
            Self::Site => ph::BROADCAST,
            Self::Previous => ph::REWIND,
            Self::Next => ph::FAST_FORWARD,
            Self::Live => ph::CLOCK_CLOCKWISE,
            Self::Forecast => ph::CLOUD_SUN,
            Self::Archive => ph::CLOCK_COUNTER_CLOCKWISE,
        }
    }

    /// What a reader says for the button.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Layers => "Layers",
            Self::Display => "Display: smoothing, colours, overlays, map",
            Self::Map3d => "3D map",
            Self::Center => "Center on the radar",
            Self::Measure => "Measure distance",
            Self::Tools => "Map tools",
            Self::FullScreen => "Full-screen map",
            Self::TiltDown => "Lower tilt",
            Self::TiltUp => "Higher tilt",
            Self::Product => "Change product",
            Self::Site => "Change radar",
            Self::Previous => "One scan back",
            Self::Next => "One scan on",
            Self::Live => "Back to live radar",
            Self::Forecast => "Forecast for the middle of the map",
            Self::Archive => "Archive events",
        }
    }

    /// The word under its glyph in the panel.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Display => "Display",
            Self::Center => "Center radar",
            Self::Measure => "Measure",
            Self::Tools => "Press does",
            Self::FullScreen => "Full screen",
            Self::Product => "Product",
            Self::Site => "Radar",
            Self::Previous => "Scan back",
            Self::Next => "Scan on",
            Self::Live => "Live",
            Self::Forecast => "Forecast",
            _ => self.name(),
        }
    }

    /// Whether another press soon is likely, so the panel stays.
    fn repeats(self) -> bool {
        matches!(
            self,
            Self::TiltDown | Self::TiltUp | Self::Previous | Self::Next
        )
    }
}

/// The tools a settings file names that this version has, each once.
fn known<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<QuickTool>, D::Error> {
    let mut tools = Vec::new();
    for v in Vec::<serde_json::Value>::deserialize(d)? {
        if let Ok(tool) = serde_json::from_value(v) {
            if !tools.contains(&tool) {
                tools.push(tool);
            }
        }
    }
    Ok(tools)
}

/// The user's own tray.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickTray {
    /// In the unfolded tray, nearest the thumb first.
    #[serde(deserialize_with = "known")]
    pub tools: Vec<QuickTool>,
    /// On the map while the tray is folded.
    #[serde(deserialize_with = "known")]
    pub pinned: Vec<QuickTool>,
    /// The unfolded tray waits to be folded instead of going by itself.
    pub stay_open: bool,
}

impl Default for QuickTray {
    fn default() -> Self {
        Self {
            tools: QuickTool::ALL[..11].to_vec(),
            pinned: Vec::new(),
            stay_open: false,
        }
    }
}

impl QuickTray {
    /// Put `tool` at place `to`, counted without it.
    fn place(&mut self, tool: QuickTool, to: usize) {
        self.tools.retain(|t| *t != tool);
        self.tools.insert(to.min(self.tools.len()), tool);
    }

    fn at(&self, tool: QuickTool) -> Option<usize> {
        self.tools.iter().position(|t| *t == tool)
    }

    fn shift(&mut self, tool: QuickTool, by: isize) {
        if let Some(i) = self.at(tool) {
            self.place(tool, i.saturating_add_signed(by));
        }
    }

    fn take_out(&mut self, tool: QuickTool) {
        self.tools.retain(|t| *t != tool);
        self.pinned.retain(|t| *t != tool);
    }

    /// Pin or unpin; the oldest pin gives way.
    fn pin(&mut self, tool: QuickTool) {
        if self.pinned.contains(&tool) {
            self.pinned.retain(|t| *t != tool);
            return;
        }
        while self.pinned.len() >= MAX_PINNED {
            self.pinned.remove(0);
        }
        self.pinned.push(tool);
    }
}

/// A page of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    All,
    Edit,
    Product,
    Site,
    Display,
    Tools,
}

impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::All => "All map tools",
            Self::Edit => "Edit the tools",
            Self::Product => "Product",
            Self::Site => "Radar",
            Self::Display => "Display",
            Self::Tools => "What a press does",
        }
    }
}

/// The open panel.
#[derive(Debug, Clone)]
struct Panel {
    page: Page,
    /// Opened at this page, so Back closes it instead of going to all the tools.
    direct: bool,
    /// What had the focus before.
    from: Option<egui::Id>,
    /// The focus is still to be put in it.
    fresh: bool,
    /// The tool being edited.
    picked: Option<QuickTool>,
    dragged: Option<QuickTool>,
    /// The tool a key just moved: the focus goes with it.
    follow: Option<QuickTool>,
    /// What the last edit did, shown and read out.
    said: String,
    /// Its height limit, held while a finger is down.
    room: Option<f32>,
}

fn panel_id() -> egui::Id {
    egui::Id::new("phone_quick_panel")
}

fn panel(ctx: &egui::Context) -> Option<Panel> {
    ctx.data(|d| d.get_temp::<Option<Panel>>(panel_id()))
        .flatten()
}

fn keep(ctx: &egui::Context, panel: Option<Panel>) {
    ctx.data_mut(|d| d.insert_temp(panel_id(), panel));
}

/// Open the panel at `page`; `direct` when it is all that was asked for.
pub(super) fn open_panel(ctx: &egui::Context, page: Page, direct: bool) {
    let from = ctx.memory(|m| m.focused());
    if let Some(id) = from {
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
    keep(
        ctx,
        Some(Panel {
            page,
            direct,
            from,
            fresh: true,
            picked: None,
            dragged: None,
            follow: None,
            said: String::new(),
            room: None,
        }),
    );
    ctx.request_repaint();
}

pub(crate) fn panel_open(ctx: &egui::Context) -> bool {
    panel(ctx).is_some()
}

fn close(ctx: &egui::Context, was: &Panel) {
    keep(ctx, None);
    // Someone who moves by focus goes on from where they were, once the panel no longer keeps the
    // focus to itself.
    if let Some(id) = was.from.filter(|_| reader::in_use()) {
        let after = ctx.cumulative_pass_nr() + 1;
        ctx.data_mut(|d| d.insert_temp(panel_id().with("from"), (after, id)));
        ctx.request_repaint();
    }
}

fn give_focus_back(ctx: &egui::Context) {
    let key = panel_id().with("from");
    let due: Option<(u64, egui::Id)> = ctx.data(|d| d.get_temp(key));
    if let Some((_, id)) = due.filter(|(after, _)| ctx.cumulative_pass_nr() > *after) {
        ctx.data_mut(|d| d.remove::<(u64, egui::Id)>(key));
        ctx.memory_mut(|m| m.request_focus(id));
    }
}

/// Back in the panel: to all the tools, then out. False when it is not open.
pub(crate) fn panel_back(ctx: &egui::Context) -> bool {
    let Some(mut p) = panel(ctx) else {
        return false;
    };
    if p.page == Page::All || p.direct {
        close(ctx, &p);
    } else {
        p.page = Page::All;
        p.fresh = true;
        p.said.clear();
        keep(ctx, Some(p));
    }
    true
}

/// How far down the map something the tools may not cover reaches, over x from `left` to `right`:
/// a new warning's banner. Held while a finger is down, so nothing moves from under it.
pub(super) fn clear_below(ctx: &egui::Context, map: Rect, banners: bool, right: f32) -> f32 {
    let id = egui::Id::new("phone_tools_clear");
    if ctx.input(|i| i.pointer.any_down()) {
        if let Some(y) = ctx.data(|d| d.get_temp::<f32>(id)) {
            return y.clamp(map.top(), map.bottom());
        }
    }
    let banner = ctx
        .memory(|m| m.area_rect(egui::Id::new("warning_banners")))
        .filter(|r| banners && r.left() < right);
    let y = banner.map_or(map.top(), |r| r.bottom()).max(map.top());
    ctx.data_mut(|d| d.insert_temp(id, y));
    y
}

/// Whether the tray, unfolded, stays this frame: it goes some seconds after the last touch, but
/// never from under a finger, a menu, a reader or someone who keeps it open.
pub(super) fn tray_stays(ctx: &egui::Context, stay_open: bool) -> bool {
    let id = egui::Id::new("phone_tools_until");
    let now = ctx.input(|i| i.time);
    let busy = stay_open
        || ctx.input(|i| i.pointer.any_down())
        || egui::Popup::is_any_open(ctx)
        || panel_open(ctx)
        || reader::in_use();
    let until: Option<f64> = ctx.data(|d| d.get_temp(id));
    match until {
        Some(until) if !busy && now >= until => {
            ctx.data_mut(|d| d.remove::<f64>(id));
            false
        }
        Some(until) if !busy => {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
            true
        }
        _ => {
            ctx.data_mut(|d| d.insert_temp(id, now + TRAY_HOLD));
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(TRAY_HOLD));
            true
        }
    }
}

/// Forget the running countdown, for a tray folded by hand.
pub(super) fn tray_folded(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<f64>(egui::Id::new("phone_tools_until")));
}

/// A tool in the panel: its glyph over its word, as tall as the word needs.
fn tile(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    size: egui::Vec2,
    tool: QuickTool,
    on: Option<bool>,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let lit = on == Some(true);
    let fill = if lit {
        t.accent_soft()
    } else if resp.hovered() || resp.is_pointer_button_down_on() {
        t.field_hi
    } else {
        t.field
    };
    let ink = if resp.enabled() { t.text } else { t.text_faint };
    ui.painter().rect_filled(r, 10.0, fill);
    ui.painter().text(
        r.center_top() + egui::vec2(0.0, 6.0),
        egui::Align2::CENTER_TOP,
        tool.glyph(),
        FontId::proportional(20.0),
        if lit { t.accent } else { ink },
    );
    let word = word_galley(ui, tool, r.width(), ink);
    let at = egui::pos2(r.center().x - word.size().x / 2.0, r.top() + 30.0);
    ui.painter().galley(at, word, ink);
    match on {
        Some(on) => resp.named_toggle(tool.name(), on),
        None => resp.named(tool.name()),
    }
}

fn word_galley(
    ui: &egui::Ui,
    tool: QuickTool,
    w: f32,
    ink: egui::Color32,
) -> std::sync::Arc<egui::Galley> {
    let word = tool.word().to_owned();
    ui.painter()
        .layout(word, FontId::proportional(12.5), ink, w - 8.0)
}

/// What the edit page did to the tray.
enum Edit {
    Pick(QuickTool),
    Shift(QuickTool, isize),
    Pin(QuickTool),
    Out(QuickTool),
    In(QuickTool),
    Reset,
}

impl HookEchoApp {
    /// Whether `tool` can be used now, and whether it is on, for one that is on or off.
    pub(super) fn quick_state(&self, tool: QuickTool) -> (bool, Option<bool>) {
        let v = &self.views[self.active];
        let tilts = v.volume.as_ref().map_or(0, |x| x.elevations.len());
        let frames = if self.model_timeline_active() {
            2
        } else {
            v.timeline.slot_count()
        };
        let (usable, on) = match tool {
            QuickTool::Layers => (true, Some(self.dock.shown(DockWin::Layers))),
            QuickTool::Map3d => (true, Some(v.map_3d.enabled)),
            QuickTool::Measure => (true, Some(self.tool == MapTool::Measure)),
            QuickTool::Center => (v.site.is_some(), None),
            QuickTool::TiltDown => (v.tilt > 0 && tilts > 0, None),
            QuickTool::TiltUp => (v.tilt + 1 < tilts, None),
            QuickTool::Previous | QuickTool::Next => (frames > 1, None),
            QuickTool::Live => (self.model_timeline_active() || !v.timeline.following, None),
            _ => (true, None),
        };
        (usable, on)
    }

    /// Do what `tool` does. The ones with choices open the panel at them.
    pub(super) fn quick_run(&mut self, tool: QuickTool, ctx: &egui::Context) {
        match tool {
            QuickTool::Layers => self.dock.toggle(DockWin::Layers),
            QuickTool::Map3d => {
                let on = self.views[self.active].map_3d.enabled;
                self.views[self.active].set_map_3d(!on);
            }
            QuickTool::Center => self.dock_center_on_radar(),
            QuickTool::Measure => {
                let tool = if self.tool == MapTool::Measure {
                    MapTool::Interrogate
                } else {
                    MapTool::Measure
                };
                self.apply_palette(PaletteAction::Tool(tool), ctx);
            }
            QuickTool::FullScreen => self.mobile_chrome_hidden = true,
            QuickTool::TiltDown => {
                let v = &mut self.views[self.active];
                v.tilt = v.tilt.saturating_sub(1);
            }
            QuickTool::TiltUp => {
                let v = &mut self.views[self.active];
                let last = v.volume.as_ref().map_or(0, |x| x.elevations.len());
                v.tilt = (v.tilt + 1).min(last.saturating_sub(1));
            }
            QuickTool::Previous | QuickTool::Next => {
                let by = if tool == QuickTool::Previous { -1 } else { 1 };
                if self.model_timeline_active() {
                    self.apply_palette(PaletteAction::StepModelLead(by), ctx);
                } else {
                    self.views[self.active].timeline.step(i32::from(by));
                }
            }
            QuickTool::Live => {
                if self.model_timeline_active() {
                    let layer = self.views[self.active].models.model_sel.layer();
                    self.views[self.active].fields_on.remove(&layer);
                    self.radar_timeline();
                }
                self.views[self.active].timeline.go_head();
            }
            QuickTool::Forecast => {
                let c = self.views[self.active].camera.center;
                let (lon, lat) = crate::render::mercator::world_to_lonlat(c.0, c.1);
                self.fetch_point_forecast(lon, lat);
            }
            QuickTool::Archive => self.event_window.open = true,
            QuickTool::Product => open_panel(ctx, Page::Product, true),
            QuickTool::Site => open_panel(ctx, Page::Site, true),
            QuickTool::Display => open_panel(ctx, Page::Display, true),
            QuickTool::Tools => open_panel(ctx, Page::Tools, true),
        }
    }

    /// Move the map as someone who cannot drag it asks.
    pub(super) fn quick_nudge(&mut self, n: Nudge, map: Rect) {
        let v = &mut self.views[self.active];
        let vp = (map.width(), map.height());
        match n {
            Nudge::Zoom(by) => v.camera.zoom_at(by, (vp.0 / 2.0, vp.1 / 2.0), vp),
            Nudge::Pan(x, y) => {
                v.camera.pan_pixels(-x * vp.0 / 3.0, -y * vp.1 / 3.0, vp);
                self.follow_cell = None;
            }
        }
    }

    /// The panel of every tool, at the foot of the screen above the playback row.
    pub(super) fn phone_quick_panel(&mut self, ctx: &egui::Context) {
        let Some(mut p) = panel(ctx) else {
            give_focus_back(ctx);
            return;
        };
        let t = self.ws_tokens();
        let map = self.chrome_rect;
        let content = ctx.content_rect();
        let banners = !self.warning_banners.is_empty();
        let top = clear_below(ctx, content, banners, content.right()) + 8.0;
        let foot = content.bottom() - 48.0 - 6.0;
        let held = ctx.input(|i| i.pointer.any_down());
        let room = match p.room {
            Some(room) if held => room,
            _ => (foot - top).min(content.height() * 0.6).max(150.0),
        };
        p.room = Some(room);
        let w = (map.width() - 16.0).min(420.0);
        let at = egui::vec2(map.left() + 8.0 - content.left(), foot - content.bottom());
        let area = egui::Modal::default_area(panel_id().with("area"))
            .anchor(egui::Align2::LEFT_BOTTOM, at)
            .fade_in(!crate::ui::motion::reduced());
        let (mut leave, mut back) = (false, false);
        let shown = egui::Modal::new(panel_id())
            .area(area)
            .backdrop_color(egui::Color32::from_black_alpha(40))
            .frame(ws::card_frame(&t).inner_margin(egui::Margin::symmetric(10, 6)))
            .show(ctx, |ui| {
                ws::style_scope(ui, &t);
                ws::menu_scope(ui, &t);
                ui.set_width(w - 20.0);
                ui.spacing_mut().interact_size.y = TOUCH;
                ui.spacing_mut().button_padding = egui::vec2(10.0, 8.0);
                reader::only(ctx, ui.unique_id());
                ui.horizontal(|ui| {
                    if p.page != Page::All && !p.direct {
                        back = icon(ui, &t, ph::CARET_LEFT, "Back to all map tools").clicked();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let x = icon(ui, &t, ph::X, "Close the map tools");
                        if p.fresh && !ui.is_sizing_pass() {
                            p.fresh = false;
                            if reader::in_use() {
                                x.request_focus();
                            }
                        }
                        leave = x.clicked();
                        if p.page == Page::All && ui.button("Edit").clicked() {
                            p.page = Page::Edit;
                            p.said.clear();
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let title = ws::text(p.page.title(), 15.0, t.text);
                            ui.add(egui::Label::new(title).truncate());
                        });
                    });
                });
                let room = room - TOUCH - 24.0;
                egui::ScrollArea::vertical()
                    .id_salt(p.page.title())
                    .max_height(room)
                    .min_scrolled_height(room)
                    .show(ui, |ui| match p.page {
                        Page::All => self.quick_tiles(ui, &t, &mut p, &mut leave),
                        Page::Edit => self.quick_edit(ui, &t, &mut p),
                        Page::Product => {
                            let v = &self.views[self.active];
                            if let Some(a) = product_rows(ui, v.moment, v.srv) {
                                self.apply_palette(a, ctx);
                                leave = true;
                            }
                        }
                        Page::Site => leave |= self.quick_sites(ui, &t),
                        Page::Display => {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            self.phone_display_items(ui, &t, ctx);
                        }
                        Page::Tools => {
                            let (nudge, pick) = tool_rows(ui, self.tool);
                            if let Some(n) = nudge {
                                self.quick_nudge(n, map);
                            }
                            if let Some(tool) = pick {
                                self.apply_palette(PaletteAction::Tool(tool), ctx);
                                leave = true;
                            }
                        }
                    });
            });
        // A tile can have opened another page; that one stands.
        if panel(ctx).is_none_or(|now| now.fresh && !p.fresh && now.page != p.page) {
            return;
        }
        // A press on the backdrop that a menu inside took is not one to leave by.
        leave |= shown.backdrop_response.clicked() && !shown.any_popup_open;
        if leave {
            close(ctx, &p);
        } else {
            keep(ctx, Some(p));
            if back {
                panel_back(ctx);
            }
        }
    }

    fn quick_tiles(&mut self, ui: &mut egui::Ui, t: &ws::Tokens, p: &mut Panel, leave: &mut bool) {
        let ctx = ui.ctx().clone();
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        // As many across as leave each word room at this text size.
        let ratio = ui.text_style_height(&egui::TextStyle::Body) / 15.0;
        let across = ((ui.available_width() + 8.0) / (92.0 * ratio.max(1.0) + 8.0)).floor();
        let across = across.clamp(2.0, 5.0);
        let w = ((ui.available_width() + 8.0) / across - 8.0).floor();
        let mut order = self.settings.phone_tools.tools.clone();
        order.extend(
            QuickTool::ALL
                .iter()
                .filter(|x| !order.contains(x))
                .copied()
                .collect::<Vec<_>>(),
        );
        let ink = t.text;
        let tall = order
            .iter()
            .map(|x| word_galley(ui, *x, w, ink).size().y)
            .fold(0.0, f32::max);
        let size = egui::vec2(w, (tall + 38.0).max(56.0));
        let mut hit = None;
        for row in order.chunks(across as usize) {
            ui.horizontal(|ui| {
                for &tool in row {
                    let (usable, on) = self.quick_state(tool);
                    let r = ui.add_enabled_ui(usable, |ui| tile(ui, t, size, tool, on));
                    if r.inner.clicked() {
                        hit = Some(tool);
                    }
                }
            });
        }
        // Where the map is too short for its round buttons, this is the way to it.
        if ui
            .button(format!("{}  My location", ph::NAVIGATION_ARROW))
            .named("Center the map on my location")
            .clicked()
        {
            self.locate_me();
            *leave = true;
        }
        let stay = &mut self.settings.phone_tools.stay_open;
        if ws::check(ui, t, stay, "Keep the tools on the map open").changed() {
            self.settings.save();
        }
        let Some(tool) = hit else { return };
        let page = match tool {
            QuickTool::Product => Some(Page::Product),
            QuickTool::Site => Some(Page::Site),
            QuickTool::Display => Some(Page::Display),
            QuickTool::Tools => Some(Page::Tools),
            _ => None,
        };
        if let Some(page) = page {
            // Back returns here.
            p.page = page;
            p.fresh = true;
            return;
        }
        self.quick_run(tool, &ctx);
        *leave = !tool.repeats();
    }

    /// The radars starred and the nearest, one press each. True once one is picked.
    fn quick_sites(&mut self, ui: &mut egui::Ui, t: &ws::Tokens) -> bool {
        let v = &self.views[self.active];
        let (lon, lat) =
            crate::render::mercator::world_to_lonlat(v.camera.center.0, v.camera.center.1);
        let now = v.site.clone();
        let mut near: Vec<_> = wxdata::sites::all()
            .map(|s| {
                let at = [f64::from(s.longitude), f64::from(s.latitude)];
                (crate::geo::great_circle([lon, lat], at).0, s)
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let starred = |id: &str| self.settings.presets.iter().any(|p| p == id);
        let stars: Vec<_> = near
            .iter()
            .filter(|(_, s)| starred(s.id))
            .copied()
            .collect();
        let rest: Vec<_> = near
            .iter()
            .filter(|(_, s)| !starred(s.id))
            .take(8)
            .copied()
            .collect();
        let mut pick = None;
        for (head, list) in [("STARRED", stars), ("NEAREST THE MAP", rest)] {
            if list.is_empty() {
                continue;
            }
            ui.label(ws::text(head, 10.5, t.text_faint));
            for (km, s) in list {
                let text = format!("{}   {}, {} · {km:.0} km", s.id, s.city, s.state);
                let on = now.as_deref() == Some(s.id);
                if ui.selectable_label(on, text).clicked() {
                    pick = Some(s.id);
                }
            }
        }
        ui.separator();
        if ui.button("All radars…").clicked() {
            self.site_dialog = Some(Default::default());
            return true;
        }
        let Some(id) = pick else { return false };
        let ctx = ui.ctx().clone();
        let site = crate::app::actions::encode_site_id(id);
        self.apply_palette(PaletteAction::SetSite(site), &ctx);
        true
    }

    /// The tray's order, by finger, button or Alt and the arrows; what is kept on the map; what
    /// is in it at all.
    fn quick_edit(&mut self, ui: &mut egui::Ui, t: &ws::Tokens, p: &mut Panel) {
        let ctx = ui.ctx().clone();
        let mut edit = None;
        ui.spacing_mut().item_spacing.y = 4.0;
        let said = if p.said.is_empty() {
            "First is nearest the thumb. Drag a grip, or press a tool to move it."
        } else {
            &p.said
        };
        let line = ui.label(ws::text(said, 12.0, t.text_dim));
        if !p.said.is_empty() {
            reader::announce(&ctx, line.id, &p.said, false);
        }
        let tray = self.settings.phone_tools.clone();
        let mut rows: Vec<Rect> = Vec::new();
        let mut dropped = false;
        for &tool in &tray.tools {
            let pinned = tray.pinned.contains(&tool);
            let picked = p.picked == Some(tool);
            let row = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (r, _) = ui.allocate_exact_size(egui::vec2(TOUCH, TOUCH), Sense::hover());
                // Its own id, not its place's: the finger keeps it while it changes places.
                let grip = ui.interact(r, panel_id().with(("grip", tool)), Sense::drag());
                reader::unread(&ctx, grip.id);
                if grip.drag_started() {
                    p.dragged = Some(tool);
                    p.picked = None;
                }
                dropped |= grip.drag_stopped();
                ui.painter().text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    ph::DOTS_SIX_VERTICAL,
                    FontId::proportional(18.0),
                    if p.dragged == Some(tool) {
                        t.accent
                    } else {
                        t.text_dim
                    },
                );
                let mark = if pinned { ph::PUSH_PIN } else { "" };
                let text = format!("{}  {}", tool.glyph(), tool.word());
                let b = egui::Button::selectable(picked || p.dragged == Some(tool), text)
                    // What stands at the right end keeps the name at the left one.
                    .right_text(mark)
                    .truncate()
                    .min_size(egui::vec2(ui.available_width(), TOUCH));
                let place = tray.at(tool).unwrap_or(0) + 1;
                let b = ui.add(b).named_toggle(
                    &format!(
                        "{}, {place} of {}{}",
                        tool.word(),
                        tray.tools.len(),
                        if pinned { ", stays on the map" } else { "" }
                    ),
                    picked,
                );
                if b.clicked() {
                    edit = Some(Edit::Pick(tool));
                }
                if p.follow == Some(tool) {
                    p.follow = None;
                    b.request_focus();
                }
                if b.has_focus() {
                    let key = |k| ctx.input_mut(|i| i.consume_key(egui::Modifiers::ALT, k));
                    if key(egui::Key::ArrowUp) {
                        edit = Some(Edit::Shift(tool, -1));
                    } else if key(egui::Key::ArrowDown) {
                        edit = Some(Edit::Shift(tool, 1));
                    }
                }
            });
            rows.push(row.response.rect);
            if picked && p.dragged.is_none() {
                let word = tool.word();
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(TOUCH);
                    for (glyph, name, what) in [
                        (
                            ph::ARROW_UP,
                            format!("Move {word} up"),
                            Edit::Shift(tool, -1),
                        ),
                        (
                            ph::ARROW_DOWN,
                            format!("Move {word} down"),
                            Edit::Shift(tool, 1),
                        ),
                    ] {
                        let b = egui::Button::new(glyph).min_size(egui::vec2(TOUCH, TOUCH));
                        if ui.add(b).named(&name).clicked() {
                            edit = Some(what);
                        }
                    }
                    if ui
                        .selectable_label(pinned, "Keep on map")
                        .named_toggle(&format!("Keep {word} on the map"), pinned)
                        .clicked()
                    {
                        edit = Some(Edit::Pin(tool));
                    }
                    if ui
                        .button("Take out")
                        .named(&format!("Take out {word}"))
                        .clicked()
                    {
                        edit = Some(Edit::Out(tool));
                    }
                });
            }
        }
        // The dragged tool goes to the row its finger is over.
        if let Some(tool) = p.dragged {
            if let Some(y) = ctx.input(|i| i.pointer.interact_pos()).map(|at| at.y) {
                let to = rows.iter().filter(|r| r.center().y < y).count();
                let from = tray.at(tool).unwrap_or(0);
                // Counted without itself; a row it stands on is where it already is.
                let to = if to > from { to - 1 } else { to };
                if to != from {
                    self.settings.phone_tools.place(tool, to);
                }
            }
            if dropped || !ctx.input(|i| i.pointer.any_down()) {
                p.dragged = None;
                p.said = place_said(&self.settings.phone_tools, tool);
                self.settings.save();
            }
            ctx.request_repaint();
        }
        let out: Vec<_> = QuickTool::ALL
            .into_iter()
            .filter(|x| !tray.tools.contains(x))
            .collect();
        if !out.is_empty() {
            ui.label(ws::text("NOT IN THE TOOLS", 10.5, t.text_faint));
            for tool in out {
                let text = format!("{}  {}  {}", ph::PLUS, tool.glyph(), tool.word());
                if ui
                    .button(text)
                    .named(&format!("Add {}", tool.word()))
                    .clicked()
                {
                    edit = Some(Edit::In(tool));
                }
            }
        }
        ui.separator();
        if ui.button("Reset the tools").clicked() {
            edit = Some(Edit::Reset);
        }
        let Some(edit) = edit else { return };
        let tray = &mut self.settings.phone_tools;
        match edit {
            Edit::Pick(tool) => {
                p.picked = (p.picked != Some(tool)).then_some(tool);
                return;
            }
            Edit::Shift(tool, by) => {
                tray.shift(tool, by);
                p.follow = reader::in_use().then_some(tool);
                p.said = place_said(tray, tool);
            }
            Edit::Pin(tool) => {
                tray.pin(tool);
                p.said = if tray.pinned.contains(&tool) {
                    format!("{} stays on the map", tool.word())
                } else {
                    format!("{} is in the tools only", tool.word())
                };
            }
            Edit::Out(tool) => {
                tray.take_out(tool);
                p.picked = None;
                p.said = format!("{} taken out", tool.word());
            }
            Edit::In(tool) => {
                tray.tools.push(tool);
                p.said = place_said(tray, tool);
            }
            Edit::Reset => {
                *tray = QuickTray::default();
                p.picked = None;
                p.said = "The usual tools, in their usual order".into();
            }
        }
        self.settings.save();
    }
}

fn place_said(tray: &QuickTray, tool: QuickTool) -> String {
    let at = tray.at(tool).unwrap_or(0) + 1;
    format!("{} is {at} of {}", tool.word(), tray.tools.len())
}

/// A glyph button of a finger's size.
fn icon(ui: &mut egui::Ui, t: &ws::Tokens, glyph: &str, name: &str) -> egui::Response {
    let text = egui::RichText::new(glyph).size(18.0).color(t.text);
    let b = egui::Button::new(text)
        .frame(false)
        .min_size(egui::vec2(TOUCH, TOUCH));
    ui.add(b).named(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tray_is_edited_and_kept() {
        let mut tray = QuickTray::default();
        assert_eq!(tray.tools[0], QuickTool::Layers);
        tray.shift(QuickTool::Layers, -1);
        assert_eq!(tray.at(QuickTool::Layers), Some(0), "nowhere further");
        tray.shift(QuickTool::Layers, 1);
        assert_eq!(tray.at(QuickTool::Layers), Some(1));
        tray.place(QuickTool::Site, 0);
        assert_eq!(tray.tools[0], QuickTool::Site);
        assert_eq!(tray.tools.len(), 11, "moved, not copied");
        for tool in [QuickTool::TiltUp, QuickTool::TiltDown, QuickTool::Site] {
            tray.pin(tool);
        }
        assert_eq!(tray.pinned, [QuickTool::TiltDown, QuickTool::Site]);
        tray.take_out(QuickTool::Site);
        assert_eq!(tray.pinned, [QuickTool::TiltDown]);
        assert_eq!(tray.at(QuickTool::Site), None);
        let text = serde_json::to_string(&tray).unwrap();
        assert_eq!(serde_json::from_str::<QuickTray>(&text).unwrap(), tray);
    }

    #[test]
    fn a_tool_this_version_does_not_have_is_left_out() {
        let text = r#"{"tools":["site","teleport","site",7,"live"],"pinned":["warp"]}"#;
        let tray: QuickTray = serde_json::from_str(text).unwrap();
        assert_eq!(tray.tools, [QuickTool::Site, QuickTool::Live]);
        assert!(tray.pinned.is_empty() && !tray.stay_open);
        assert_eq!(
            serde_json::from_str::<QuickTray>("{}").unwrap(),
            QuickTray::default()
        );
    }
}

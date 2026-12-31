//! The workstation on a phone: the Station phone design.
//!
//! The dock's windows, laid out for one hand around a full-height map. Over the map's top left a
//! floating pill holds the menu (behind the logo: every menu the desktop app bar has), search, the
//! alerts bell and one view chip for Site / Product / Tilt / 2D-3D; over its bottom left a round
//! menu button expands the map tools (center, Layers, 3D, display, measure, tools, full screen)
//! beside the always-shown locate button. Under the map, a bottom sheet whose tabs are the
//! workstation's windows (Inspector, Layers, Storms, Alerts, then whatever else is open), and the
//! timeline under everything. The full-width app bar and control row this replaced took a sixth
//! of a phone's height.
//!
//! It is the dock's own windows, not copies: the sheet draws the front one through
//! [`HookEchoApp::dock_window`], the same code a desktop dock runs, so everything the workstation
//! can do the phone can. What cannot be reached from the pill and the tools is in the Layers tab,
//! which is the whole command registry and searches it, and in the menu behind the logo, which
//! lists every window (`menus::window_home` is exhaustive).

use super::app_bar::{pane_items, share_rows, table_items, Follow};
use super::menus::{window_rows, Menu, MenuPick};
use super::phone_tray::{
    clear_below, open_panel, tray_folded, tray_stays, Page, QuickTool, QuickTray,
};
use super::*;
use crate::ui::a11y::Named as _;
use egui::{Color32, FontId, Rect, Sense, Stroke};
use egui_phosphor::regular as ph;
use wxdata::level2::Moment;

/// The sheet's drag handle strip.
const HANDLE_H: f32 = 24.0;
/// A round map button's diameter.
const RAIL_BTN: f32 = 48.0;
/// Between two of them: three still stand on the shortest phone turned on its side.
const RAIL_GAP: f32 = 5.0;
/// What a finger needs, in the points Android counts in.
const TOUCH: f32 = 48.0;
/// The floating pill's height.
const PILL_H: f32 = 48.0;
/// How far down the map the pill reaches, with its margins: what is drawn on the map stays below.
pub(crate) const PHONE_PILL_CLEAR: f32 = 10.0 + PILL_H + 8.0;
/// Room kept clear above the map's bottom edge for the basemap attribution line.
const ATTRIBUTION_H: f32 = 26.0;
/// Room kept clear at the map's right edge for the colour scale.
const LEGEND_W: f32 = 56.0;
/// The map keeps at least this much height however far the sheet is pulled up.
const MAP_MIN_H: f32 = 96.0;
/// The least body a sheet needs above its tabs to draw its window rather than fold.
const UNFOLD_MIN: f32 = 80.0;

/// The side sheet's width on a phone turned on its side, and the strip of tabs it folds to.
const SIDE_W: f32 = 300.0;
const SIDE_STRIP_W: f32 = 56.0;

/// Whether the phone is on its side: too short for a sheet under the map (the timeline and the
/// tabs alone took half the height, and an opened sheet had none left), and wide enough beside it.
pub(super) fn sideways(ctx: &egui::Context) -> bool {
    // Of the screen, not of what a keyboard leaves of it.
    let r = ctx.viewport_rect();
    r.width() > r.height() * 1.2 && r.height() < 520.0
}

/// One step of the sheet's way from `now` to `target`, `dt` seconds later: quick, slowing as it
/// arrives, and free to be sent somewhere else at any point.
fn glide(now: f32, target: f32, dt: f32) -> f32 {
    let next = target + (now - target) * (-dt.max(0.0) / 0.05).exp();
    if (next - target).abs() < 0.75 {
        target
    } else {
        next
    }
}

/// Most buttons in one column over the map: as far up as a thumb goes.
const RAIL_ROWS: usize = 8;

/// Where each of `n` buttons goes on a map this tall, as (column, row) from the bottom left: up
/// the first column above the locate and menu buttons that always show, then up the next column
/// from the bottom, and so on, staying under the pill and above the attribution line. So a map
/// shortened by the sheet still reaches every tool; past three columns the last ones are left
/// off (each is also in the panel of all of them).
fn rail_slots(map_h: f32, n: usize) -> Vec<(usize, usize)> {
    let room = map_h - 10.0 - PILL_H - 10.0 - ATTRIBUTION_H - 4.0 + RAIL_GAP;
    let rows = ((room / (RAIL_BTN + RAIL_GAP)).floor().max(0.0) as usize).clamp(2, RAIL_ROWS);
    (0..3)
        .flat_map(|col| (if col == 0 { 2 } else { 0 }..rows).map(move |row| (col, row)))
        .take(n)
        .collect()
}

/// What stands on the map, each in its slot: the unfolded tray with the button for all the tools
/// last (`None`), or folded, the tools kept there.
fn rail_shown(
    tray: &QuickTray,
    open: bool,
    map_h: f32,
) -> Vec<((usize, usize), Option<QuickTool>)> {
    let tools = if open { &tray.tools } else { &tray.pinned };
    let slots = rail_slots(map_h, tools.len() + usize::from(open));
    let last = slots.len().saturating_sub(1);
    slots
        .into_iter()
        .enumerate()
        .filter(|(_, slot)| open || slot.0 == 0)
        .map(|(i, slot)| (slot, tools.get(i).copied().filter(|_| !open || i < last)))
        .collect()
}

/// A product's name short enough for the view chip: what its name says in brackets
/// ("Rain intensity (reflectivity)" is "Reflectivity"), or the name itself.
fn compact_product(name: &str) -> String {
    let inner = name
        .find('(')
        .zip(name.rfind(')'))
        .filter(|(a, b)| a < b)
        .map(|(a, b)| &name[a + 1..b]);
    match inner {
        Some(x) if !x.is_empty() => {
            let mut c = x.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        }
        _ => name.to_string(),
    }
}

/// A menu's width: `w`, or what a narrow screen (or a large text size) has, its words folded.
fn menu_width(ui: &mut egui::Ui, map: Rect, w: f32) {
    let w = w.min(map.width() - 20.0);
    ui.set_min_width(w);
    ui.set_max_width(w.max(map.width().min(320.0) - 20.0));
    ui.spacing_mut().interact_size.y = TOUCH;
    ui.spacing_mut().button_padding = egui::vec2(10.0, 8.0);
}

/// A pill icon's width. A map under 280 points is one with larger text, where 40 of them are as
/// wide as 48 of the ordinary ones.
fn icon_width(map_w: f32) -> f32 {
    if map_w < 280.0 {
        40.0
    } else {
        TOUCH
    }
}

/// The view chip's width on a map this wide: what the pill leaves beside the colour scale.
fn chip_width(map_w: f32) -> f32 {
    let icons = 2.0 * icon_width(map_w);
    let least = (map_w - 96.0 - icons).clamp(56.0, 112.0);
    (map_w - 20.0 - 52.0 - icons - 24.0 - LEGEND_W).clamp(least, 210.0)
}

/// The sheet's heights for the room between the control row and the timeline: folded to its
/// tabs, about two fifths of the room, or all but a strip of map.
fn sheet_heights(room: f32, peek: f32) -> [f32; 3] {
    let full = (room - MAP_MIN_H).max(peek);
    let half = (room * 0.42).clamp(peek, full);
    [peek, half, full]
}

/// The sheet's height and whether it is folded to its tabs, given the height its snap and drag
/// ask for. Below `peek + UNFOLD_MIN` there is no room for a window's body, so it folds, and a
/// folded sheet does not draw the window. While a text field has focus that would be fatal: the
/// soft keyboard takes a third of a phone's height, the room shrinks, the half-height sheet drops
/// under the line and folds, the field it held stops being drawn, egui drops its focus, and the
/// app (which shows the keyboard for exactly as long as a field is focused) hides the keyboard
/// again the instant it opened. So while typing the sheet keeps at least an unfolded height,
/// even past the room it was given: with the keyboard up a phone can have almost no room left,
/// and a field kept focused but drawn a few points tall cannot be read. The sheet then rides
/// over the map and the control row until the keyboard goes. A tablet's room never got that
/// small.
fn sheet_fit(h: f32, peek: f32, typing: bool) -> (f32, bool) {
    let unfolded = peek + UNFOLD_MIN;
    if typing {
        (h.max(unfolded), false)
    } else {
        (h, h < unfolded)
    }
}

/// The snap nearest a dragged height.
fn nearest_snap(h: f32, heights: [f32; 3]) -> Sheet {
    let snaps = [Sheet::Peek, Sheet::Half, Sheet::Full];
    let mut best = 0;
    for i in 1..3 {
        if (heights[i] - h).abs() < (heights[best] - h).abs() {
            best = i;
        }
    }
    snaps[best]
}

/// `s`, cut with an ellipsis to fit `room` points in `font`.
pub(super) fn fit_text(p: &egui::Painter, s: &str, font: &FontId, room: f32) -> String {
    let wide = |x: &str| {
        p.layout_no_wrap(x.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x
            > room
    };
    if !wide(s) {
        return s.to_string();
    }
    let mut base: Vec<char> = s.chars().collect();
    while base.len() > 1 {
        base.pop();
        let shown = base.iter().collect::<String>() + "\u{2026}";
        if !wide(&shown) {
            return shown;
        }
    }
    "\u{2026}".to_string()
}

/// The view chip: the radar and tilt small above, the product below, a caret at the end.
fn view_chip(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    top: &str,
    product: &str,
    w: f32,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, PILL_H), Sense::click());
    if resp.hovered() || resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(r, 10.0, t.field_hi);
    }
    let p = ui.painter_at(r);
    // The words stand together in the middle of it.
    let words = r.shrink2(egui::vec2(0.0, 4.0));
    p.text(
        words.left_top() + egui::vec2(8.0, 3.0),
        egui::Align2::LEFT_TOP,
        fit_text(&p, top, &FontId::proportional(12.0), r.width() - 26.0),
        FontId::proportional(12.0),
        t.text_dim,
    );
    let font = FontId::proportional(15.5);
    p.text(
        words.left_bottom() + egui::vec2(8.0, -3.0),
        egui::Align2::LEFT_BOTTOM,
        fit_text(&p, product, &font, r.width() - 30.0),
        font,
        Color32::WHITE,
    );
    p.text(
        r.right_center() + egui::vec2(-8.0, 6.0),
        egui::Align2::RIGHT_CENTER,
        ph::CARET_DOWN,
        FontId::proportional(13.0),
        t.text,
    );
    resp.named(&format!("{top}, {product}: radar, product and tilt"))
}

/// A pill icon: a glyph with a round press state.
fn bar_icon(ui: &mut egui::Ui, t: &ws::Tokens, glyph: &str, on: bool, w: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, PILL_H), Sense::click());
    if on || resp.hovered() || resp.is_pointer_button_down_on() {
        ui.painter().circle_filled(
            r.center(),
            18.0,
            if on { t.accent_soft() } else { t.field_hi },
        );
    }
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(22.0),
        if on { t.accent } else { t.text },
    );
    resp
}

/// The bell in words: how many, and whether one is an emergency (the badge is red for any).
fn alerts_said(count: usize, worst: u8) -> String {
    match (count, worst) {
        (0, _) => "Alerts in view: none".into(),
        (n, 2..) => format!("Alerts in view: {n}, one or more the most severe"),
        (n, _) => format!("Alerts in view: {n}"),
    }
}

/// The pill's menu button: the logo and a caret.
fn logo_button(ui: &mut egui::Ui, t: &ws::Tokens) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(52.0, PILL_H), Sense::click());
    if resp.hovered() || resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(r, 10.0, t.field_hi);
    }
    ui.painter().text(
        r.left_center() + egui::vec2(6.0, 0.0),
        egui::Align2::LEFT_CENTER,
        ph::BROADCAST,
        FontId::proportional(25.0),
        t.accent,
    );
    ui.painter().text(
        r.right_center() + egui::vec2(-5.0, 1.0),
        egui::Align2::RIGHT_CENTER,
        ph::CARET_DOWN,
        FontId::proportional(12.0),
        t.text,
    );
    resp
}

/// A thin upright line between the pill's groups.
fn pill_divider(ui: &mut egui::Ui, t: &ws::Tokens) {
    let (r, _) = ui.allocate_exact_size(egui::vec2(9.0, 40.0), Sense::hover());
    ui.painter().line_segment(
        [
            r.center_top() + egui::vec2(0.0, 9.0),
            r.center_bottom() - egui::vec2(0.0, 9.0),
        ],
        Stroke::new(1.0, t.line),
    );
}

/// A round button over the map: the panel colour, the accent when on.
fn rail_button(ui: &mut egui::Ui, t: &ws::Tokens, glyph: &str, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(RAIL_BTN, RAIL_BTN), Sense::click());
    let fill = if on {
        t.accent
    } else if resp.hovered() || resp.is_pointer_button_down_on() {
        t.field_hi
    } else {
        t.panel.gamma_multiply(0.96)
    };
    ui.painter().circle(
        r.center(),
        RAIL_BTN / 2.0,
        fill,
        Stroke::new(1.0, if on { t.accent } else { t.line }),
    );
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(22.0),
        if on { Color32::WHITE } else { t.text },
    );
    resp
}

/// A round button's menu, beside it, open until something outside it is pressed.
fn rail_menu(
    button: &egui::Response,
    t: &ws::Tokens,
    map: Rect,
    width: f32,
    rows: impl FnOnce(&mut egui::Ui),
) {
    egui::Popup::menu(button)
        .align(egui::RectAlign::RIGHT_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ws::menu_scope(ui, t);
            menu_width(ui, map, width);
            egui::ScrollArea::vertical()
                .max_height(map.height().max(260.0))
                .show(ui, rows);
        });
}

/// A step of the map for whoever does not drag or pinch it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Nudge {
    Zoom(f64),
    /// Screens to the right and down, in thirds.
    Pan(f32, f32),
}

/// The map's own gestures as buttons. The map itself answers a press by reader or key as a tap
/// on its middle, so with these any place on it can be read.
fn move_rows(ui: &mut egui::Ui) -> Option<Nudge> {
    let mut hit = None;
    egui::CollapsingHeader::new("Move or zoom the map").show_unindented(ui, |ui| {
        for row in [
            [
                ("Zoom in", Nudge::Zoom(1.0)),
                ("Zoom out", Nudge::Zoom(-1.0)),
            ],
            [
                ("North", Nudge::Pan(0.0, -1.0)),
                ("South", Nudge::Pan(0.0, 1.0)),
            ],
            [
                ("West", Nudge::Pan(-1.0, 0.0)),
                ("East", Nudge::Pan(1.0, 0.0)),
            ],
        ] {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
                for (name, n) in row {
                    if ui.add_sized([w, TOUCH], egui::Button::new(name)).clicked() {
                        hit = Some(n);
                    }
                }
            });
        }
    });
    hit
}

/// What a press on the map does, with the map's own gestures as buttons above it: the gesture
/// pressed and the tool picked.
pub(super) fn tool_rows(ui: &mut egui::Ui, armed: MapTool) -> (Option<Nudge>, Option<MapTool>) {
    let nudge = move_rows(ui);
    let mut pick = None;
    for group in super::rail::GROUPS.iter() {
        ui.separator();
        for &(tool, g, name) in group.iter() {
            if ui
                .selectable_label(armed == tool, format!("{g}   {name}"))
                .clicked()
            {
                pick = Some(tool);
            }
        }
    }
    (nudge, pick)
}

/// Every product of a radar scan; the one pressed.
pub(super) fn product_rows(ui: &mut egui::Ui, moment: Moment, srv: bool) -> Option<PaletteAction> {
    let mut pick = None;
    for m in Moment::ALL {
        let on = m == moment && !(srv && m == Moment::Velocity);
        if ui
            .selectable_label(on, crate::products::info(m).name)
            .clicked()
        {
            pick = Some(PaletteAction::SetMoment(m, false));
        }
        if m == Moment::Velocity
            && ui
                .selectable_label(moment == m && srv, crate::products::name(m, true))
                .clicked()
        {
            pick = Some(PaletteAction::SetMoment(m, true));
        }
    }
    pick
}

/// Whether the map tools are out.
fn tools_open_id() -> egui::Id {
    egui::Id::new("phone_tools_open")
}

fn tools_width_id() -> egui::Id {
    egui::Id::new("phone_tools_width")
}

/// How much of the map's left side the round buttons take, as last drawn.
pub(crate) fn tools_width(ctx: &egui::Context) -> f32 {
    ctx.data(|d| d.get_temp(tools_width_id())).unwrap_or(64.0)
}

/// Put the map tools away, if they are out: Back does.
pub(crate) fn close_tools(ctx: &egui::Context) -> bool {
    tray_folded(ctx);
    ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<bool>(tools_open_id())))
}

pub(crate) fn tools_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(tools_open_id())).unwrap_or(false)
}

/// The menu behind the logo: settings, tools, forecasts, share and help.
fn menu_rows(ui: &mut egui::Ui, t: &ws::Tokens, workspaces: &[String]) -> Option<MenuPick> {
    let mut pick = None;
    let head = |ui: &mut egui::Ui, s: &str| {
        ui.label(ws::text(s, 10.5, t.text_faint));
    };
    head(ui, "MAP");
    if ui.button("All map tools").clicked() {
        open_panel(ui.ctx(), Page::All, false);
        ui.close();
    }
    if ui.button("Archive events").clicked() {
        crate::app::browse_archive(ui.ctx());
        ui.close();
    }
    ui.separator();
    head(ui, "SETTINGS");
    if ui.button("Preferences").clicked() {
        pick = Some(MenuPick::Prefs(PrefsPage::App, None));
    }
    if ui.button("Map settings").clicked() {
        pick = Some(MenuPick::Prefs(PrefsPage::Map, None));
    }
    if let Some(p) = window_rows(ui, t, Menu::Settings) {
        pick = Some(p);
    }
    ui.separator();
    if let Some(p) = window_rows(ui, t, Menu::Tools) {
        pick = Some(p);
    }
    ui.separator();
    head(ui, "FORECASTS");
    if let Some(p) = window_rows(ui, t, Menu::Discussion) {
        pick = Some(p);
    }
    ui.separator();
    head(ui, "SHARE");
    if let Some(p) = share_rows(ui, t, workspaces) {
        pick = Some(p);
    }
    ui.separator();
    head(ui, "HELP");
    if let Some(p) = window_rows(ui, t, Menu::Help) {
        pick = Some(p);
    }
    // A finger's press shuts the menu by itself. A screen reader's or a switch's does not, and
    // while a menu is open they are given nothing beside it.
    if pick.is_some() {
        ui.close();
    }
    pick
}

impl HookEchoApp {
    /// Whether this frame draws the Station phone chrome: on a phone, with that design picked.
    pub(crate) fn phone_station(&self) -> bool {
        crate::platform::phone_layout()
            && self.settings.phone_design == crate::settings::PhoneDesign::Station
    }

    /// The phone's docked parts, drawn before the map's rect is read (as [`Self::dock_layout`] is
    /// on a desktop): the timeline across the bottom and the sheet above it. The rest floats over
    /// the map ([`Self::phone_overlay`]). A full-screen map draws none of them.
    pub(crate) fn phone_layout(&mut self, root: &mut egui::Ui, ctx: &egui::Context) {
        self.dock.phone = true;
        ws::set_touch(ctx, true);
        self.dock_page_frame(ctx);
        // Every window is a tab of the one sheet: none floats or folds here. (The arrangement a
        // desktop saved is not touched: the phone never writes it back.)
        for w in DockWin::ALL {
            let c = self.dock.chrome_mut(w);
            c.place = Place::Right;
            c.collapsed = false;
        }
        for w in PHONE_CORE {
            self.dock.chrome_mut(w).open = true;
        }
        self.dock.timeline_open = true;
        self.dock_sync_bulletin();
        self.dock_sync_available();
        if self.mobile_chrome_hidden {
            return;
        }
        self.phone_transport(root, ctx);
        if sideways(ctx) {
            self.phone_side(root, ctx);
        } else if self.models_low(ctx) {
            self.models_strip(root, ctx);
        } else if self.dock.sheet != Sheet::Peek {
            self.phone_sheet(root, ctx);
        }
    }

    /// Over the map: the pill at the top left, the user's tray at the bottom left, and the panel
    /// of every tool when it is open.
    pub(crate) fn phone_overlay(&mut self, ctx: &egui::Context) {
        if self.mobile_chrome_hidden {
            return;
        }
        let t = self.ws_tokens();
        let map = self.chrome_rect;
        self.station_services(ctx);
        self.phone_pill(ctx, &t, map);
        self.phone_quick_panel(ctx);
        // Under the pill, and under a new warning's banner when one is out.
        let banner = clear_below(
            ctx,
            map,
            !self.warning_banners.is_empty(),
            map.left() + 172.0,
        );
        // And under the bar that says a replay is up, which starts at the same height.
        let banner = match self.archive.bar_h + self.library.strip_h {
            h if h > 0.0 => banner.max(map.top() + PHONE_PILL_CLEAR + h),
            _ => banner,
        };
        let map_h = (map.bottom() - banner + PHONE_PILL_CLEAR).min(map.height());
        // A sheet pulled up, a split screen or a keyboard can leave less map than the two
        // permanent buttons need. Then none float: the menu behind the logo opens them all.
        let clearance = PHONE_PILL_CLEAR + 2.0 * RAIL_BTN + RAIL_GAP + ATTRIBUTION_H + 4.0;
        if map_h < clearance || ctx.text_edit_focused() {
            close_tools(ctx);
            return;
        }
        let tray = self.settings.phone_tools.clone();
        let open_id = tools_open_id();
        let mut open: bool = ctx.data(|d| d.get_temp(open_id)).unwrap_or(false);
        open = open && tray_stays(ctx, tray.stay_open);
        // The tools' places, and each column's height in buttons (the first column also holds
        // the two buttons that always show); shorter columns are padded at the top so every
        // column sits on the same bottom line.
        let shown = rail_shown(&tray, open, map_h);
        let cols = shown.iter().map(|(s, _)| s.0 + 1).max().unwrap_or(1);
        // Notices keep to what the tools leave (`show_toasts`).
        let right = 10.0 + cols as f32 * (RAIL_BTN + RAIL_GAP);
        ctx.data_mut(|d| d.insert_temp(tools_width_id(), right));
        let col_rows = |col: usize| {
            shown.iter().filter(|(s, _)| s.0 == col).count() + if col == 0 { 2 } else { 0 }
        };
        let tallest = (0..cols).map(col_rows).max().unwrap_or(2);
        let armed = self.tool;
        let mut hit = None;
        let mut tool_pick = None;
        let mut nudge = None;
        let mut locate = false;
        let mut all = false;
        egui::Area::new(egui::Id::new("phone_rail"))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(map.left_bottom() + egui::vec2(10.0, -(ATTRIBUTION_H + 4.0)))
            .show(ctx, |ui| {
                ws::style_scope(ui, &t);
                ui.spacing_mut().item_spacing = egui::vec2(RAIL_GAP, RAIL_GAP);
                ui.horizontal(|ui| {
                    for col in 0..cols {
                        ui.vertical(|ui| {
                            ui.add_space((tallest - col_rows(col)) as f32 * (RAIL_BTN + RAIL_GAP));
                            // This column's tools, top down.
                            for (_, tool) in shown.iter().rev().filter(|(s, _)| s.0 == col) {
                                let Some(tool) = *tool else {
                                    all = rail_button(ui, &t, ph::DOTS_THREE, false)
                                        .named("All map tools")
                                        .clicked();
                                    continue;
                                };
                                let resp = self.rail_tool(ui, &t, tool);
                                match tool {
                                    QuickTool::Display => {
                                        rail_menu(&resp, &t, map, 250.0, |ui| {
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            self.phone_display_items(ui, &t, ctx);
                                        });
                                    }
                                    QuickTool::Tools => {
                                        rail_menu(&resp, &t, map, 240.0, |ui| {
                                            let (n, pick) = tool_rows(ui, armed);
                                            nudge = n;
                                            if pick.is_some() {
                                                tool_pick = pick;
                                                ui.close();
                                            }
                                        });
                                    }
                                    _ if resp.clicked() => hit = Some(tool),
                                    _ => {}
                                }
                            }
                            if col == 0 {
                                locate = rail_button(ui, &t, ph::NAVIGATION_ARROW, false)
                                    .named("Center on my location")
                                    .clicked();
                                let toggle =
                                    rail_button(ui, &t, if open { ph::X } else { ph::LIST }, open)
                                        .named_toggle(
                                            if open {
                                                "Hide the map tools"
                                            } else {
                                                "Show the map tools"
                                            },
                                            open,
                                        );
                                if toggle.clicked() {
                                    open = !open;
                                }
                            }
                        });
                    }
                });
            });
        if locate {
            self.locate_me();
        }
        if let Some(n) = nudge {
            self.quick_nudge(n, map);
        }
        if let Some(tool) = hit {
            open &= tool != QuickTool::FullScreen;
            self.quick_run(tool, ctx);
        }
        if all {
            open_panel(ctx, Page::All, false);
        }
        if let Some(tool) = tool_pick {
            self.apply_palette(PaletteAction::Tool(tool), ctx);
        }
        if !open {
            tray_folded(ctx);
        }
        ctx.data_mut(|d| d.insert_temp(open_id, open));
    }

    /// One tool's round button, lit when it is on.
    fn rail_tool(&self, ui: &mut egui::Ui, t: &ws::Tokens, tool: QuickTool) -> egui::Response {
        let armed = self.tool;
        let (usable, on) = self.quick_state(tool);
        // The tools button wears the armed tool's glyph, so it says what a tap on the map does.
        let press = tool == QuickTool::Tools;
        let other = press && !matches!(armed, MapTool::Interrogate | MapTool::Measure);
        let mut every = super::rail::GROUPS.iter().flat_map(|g| g.iter());
        let entry = every.find(|(tool, ..)| *tool == armed);
        let glyph = entry.filter(|_| other).map_or(tool.glyph(), |e| e.1);
        let lit = on == Some(true) || other;
        let resp = ui
            .add_enabled_ui(usable, |ui| rail_button(ui, t, glyph, lit))
            .inner;
        if press {
            let does = entry.map_or(tool.name(), |e| e.2);
            return resp.named(&format!("What a press on the map does: {does}"));
        }
        match on {
            Some(on) => resp.named_toggle(tool.name(), on),
            None => resp.named(tool.name()),
        }
    }

    /// The Display menu: what the desktop toolbar carries past Site, Product and Tilt.
    pub(super) fn phone_display_items(
        &mut self,
        ui: &mut egui::Ui,
        t: &ws::Tokens,
        ctx: &egui::Context,
    ) {
        use crate::app::{OverlayToggle as T, PaletteAction as A};
        let mut action = None;
        let v = &mut self.views[self.active];
        ui.label(ws::text("VIEW", 10.5, t.text_faint));
        ws::check(ui, t, &mut v.smooth, "Smoothing");
        ws::check(ui, t, &mut v.show_legend, "Colour scale");
        let follow = Follow::of(v.follow_lowest_cut, v.follow_live_sweep);
        ui.label(ws::text("FOLLOW WHILE LIVE", 10.5, t.text_faint));
        ui.horizontal(|ui| {
            // "Off" is narrower than a finger.
            ui.spacing_mut().button_padding.x = 16.0;
            for f in Follow::ALL {
                if ui
                    .selectable_label(f == follow, f.label())
                    .on_hover_text(f.hint())
                    .clicked()
                {
                    v.follow_lowest_cut = f == Follow::Lowest;
                    v.follow_live_sweep = f == Follow::Sweep;
                    v.followed_sweep = None;
                }
            }
        });
        let moment = v.moment;
        let key = moment.short_name();
        let table_now = self
            .settings
            .palettes
            .get(key)
            .map(|s| super::app_bar::table_label(s))
            .unwrap_or_else(|| "Default".to_string());
        let mut table_pick = None;
        ui.menu_button(format!("Colour table: {table_now}"), |ui| {
            ws::menu_scope(ui, t);
            ui.spacing_mut().interact_size.y = TOUCH;
            table_items(ui, moment, &table_now, &mut table_pick);
        });
        match table_pick {
            Some(Some(v)) => {
                self.settings.palettes.insert(key.to_string(), v);
            }
            Some(None) => {
                self.settings.palettes.remove(key);
            }
            None => {}
        }
        ui.separator();
        ui.label(ws::text("OVERLAYS", 10.5, t.text_faint));
        for (tg, name) in [
            (T::RangeRings, "Range rings"),
            (T::Alerts, "Warnings"),
            (T::Tracks, "Storm tracks"),
            (T::GlmLightning, "Lightning"),
            (T::Gauges, "River gauges"),
        ] {
            let mut on = *self.overlay_flag(tg);
            if ws::check(ui, t, &mut on, name).changed() {
                action = Some(A::ToggleOverlay(tg));
            }
        }
        ui.separator();
        ui.label(ws::text("MAP", 10.5, t.text_faint));
        let basemap = self.views[self.active].basemap.label();
        if ui.button(format!("Map style: {basemap}\u{2026}")).clicked() {
            self.basemap_open = true;
            ui.close();
        }
        let panes = self.views.len();
        let all_panes_linked = self.all_pane_links_on();
        let links: Vec<(T, bool)> = T::PANE_LINKS
            .into_iter()
            .map(|t| (t, *self.overlay_flag(t)))
            .collect();
        let pane_layout = self.pane_layout;
        ui.menu_button(
            format!("Panes: {panes} \u{b7} {}", pane_layout.label()),
            |ui| {
                ws::menu_scope(ui, t);
                ui.spacing_mut().interact_size.y = TOUCH;
                pane_items(
                    ui,
                    panes,
                    pane_layout,
                    &links,
                    all_panes_linked,
                    &mut action,
                );
            },
        );
        if ui.button("3D volume explorer\u{2026}").clicked() {
            action = Some(A::OpenWindow(AppWindow::Volume3d));
        }
        if let Some(a) = action {
            self.apply_palette(a, ctx);
        }
    }

    /// Carry out a pick from the gear menu.
    fn phone_menu_pick(&mut self, pick: MenuPick, ctx: &egui::Context) {
        match pick {
            MenuPick::Palette(a) => self.apply_palette(a, ctx),
            MenuPick::Prefs(page, section) => {
                self.dock.prefs_page = page;
                self.dock.bring_forward(DockWin::Prefs);
                ctx.data_mut(|d| {
                    let id = egui::Id::new("preferences_section");
                    match section {
                        Some(s) => {
                            d.insert_temp(id, s);
                        }
                        None => d.remove::<&'static str>(id),
                    }
                });
            }
            MenuPick::Shortcuts => self.show_cheatsheet = true,
        }
    }

    /// The floating pill over the map's top left: the menu behind the logo, search, the alerts
    /// bell, and the view chip that picks the radar, product, tilt and 2D / 3D.
    fn phone_pill(&mut self, ctx: &egui::Context, t: &ws::Tokens, map: Rect) {
        use crate::app::PaletteAction as A;
        let (alerts, worst) = self.alert_badge();
        let alerts_on = self.dock.shown(DockWin::Alerts);
        let workspaces: Vec<String> = self
            .settings
            .workspaces
            .iter()
            .map(|w| w.name.clone())
            .collect();
        let menu_h = ctx.content_rect().height() * 0.7;
        let streaming = self.live_session.streaming_for(self.active);
        let (site, moment, srv, tilt, elevations, map_3d, progress) = {
            let v = &self.views[self.active];
            (
                v.site.clone(),
                v.moment,
                v.srv,
                v.tilt,
                v.volume
                    .as_ref()
                    .map(|x| x.elevations.clone())
                    .unwrap_or_default(),
                v.map_3d.enabled,
                v.live_progress,
            )
        };
        let sweeping = sweeping_tilt(
            progress,
            &elevations,
            streaming,
            self.settings.live_scan_indicator,
        );
        let site_text = site.clone().unwrap_or_else(|| "No radar".to_string());
        let tilt_text = elevations
            .get(tilt)
            .map_or_else(|| "\u{2014}".to_string(), |a| format!("{a:.1}\u{b0}"));
        // The scan's own time is here too, so it still shows when the timeline is hidden or a
        // window covers it.
        let scan = self.views[self.active]
            .displayed_radar_time()
            .map(|d| {
                format!(
                    " \u{b7} {}",
                    super::timeline::phone_clock(d, self.active_tz())
                )
            })
            .unwrap_or_default();
        let top = format!(
            "{site_text} \u{b7} {tilt_text}{}{scan}",
            if map_3d { " \u{b7} 3D" } else { "" }
        );
        let product = compact_product(crate::products::name(moment, srv));
        let chip_w = chip_width(map.width());
        let icon_w = icon_width(map.width());
        let mut pick = None;
        let mut search = false;
        let mut bell = false;
        let mut action = None;
        let mut open_sites = false;
        let mut pick_tilt = None;
        let mut want_3d = None;
        egui::Area::new(egui::Id::new("phone_pill"))
            .order(egui::Order::Middle)
            .fixed_pos(map.left_top() + egui::vec2(10.0, 10.0))
            .show(ctx, |ui| {
                ws::style_scope(ui, t);
                egui::Frame::NONE
                    .fill(t.panel.gamma_multiply(0.96))
                    .stroke(Stroke::new(1.0, t.line))
                    .corner_radius(14)
                    .inner_margin(egui::Margin::symmetric(4, 0))
                    .show(ui, |ui| {
                        ui.set_height(PILL_H);
                        ui.horizontal_centered(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let menu = logo_button(ui, t).named("Settings, tools, share and help");
                            if !self.service_failures.is_empty() {
                                ui.painter().circle_filled(
                                    menu.rect.right_top() + egui::vec2(-6.0, 6.0),
                                    4.0,
                                    Color32::from_rgb(255, 177, 62),
                                );
                            }
                            egui::Popup::menu(&menu).show(|ui| {
                                ws::menu_scope(ui, t);
                                menu_width(ui, map, 260.0);
                                egui::ScrollArea::vertical()
                                    .max_height(menu_h)
                                    .show(ui, |ui| {
                                        if !self.service_failures.is_empty()
                                            && ui.button("Recent service errors").clicked()
                                        {
                                            self.service_details = true;
                                            ui.close();
                                        }
                                        if let Some(p) = menu_rows(ui, t, &workspaces) {
                                            pick = Some(p);
                                        }
                                    });
                            });
                            pill_divider(ui, t);
                            search = bar_icon(ui, t, ph::MAGNIFYING_GLASS, false, icon_w)
                                .named("Search layers, sites, places and tools")
                                .clicked();
                            let b = bar_icon(ui, t, ph::BELL, alerts_on, icon_w)
                                .named_toggle(&alerts_said(alerts, worst), alerts_on);
                            if alerts > 0 {
                                let at = b.rect.center() + egui::vec2(9.0, -10.0);
                                let text = if alerts > 99 {
                                    "99+".to_string()
                                } else {
                                    alerts.to_string()
                                };
                                let g = ui.painter().layout_no_wrap(
                                    text,
                                    FontId::proportional(10.5),
                                    Color32::WHITE,
                                );
                                let r = Rect::from_center_size(
                                    at,
                                    egui::vec2((g.size().x + 8.0).max(16.0), 16.0),
                                );
                                ui.painter().rect_filled(r, 8.0, t.danger);
                                ui.painter()
                                    .galley(r.center() - g.size() / 2.0, g, Color32::WHITE);
                            }
                            bell = b.clicked();
                            pill_divider(ui, t);
                            let chip = view_chip(ui, t, &top, &product, chip_w);
                            egui::Popup::menu(&chip).show(|ui| {
                                ws::menu_scope(ui, t);
                                menu_width(ui, map, 240.0);
                                egui::ScrollArea::vertical()
                                    .max_height(menu_h)
                                    .show(ui, |ui| {
                                        let head = |ui: &mut egui::Ui, s: &str| {
                                            ui.label(ws::text(s, 10.5, t.text_faint));
                                        };
                                        head(ui, "RADAR");
                                        if ui
                                            .button(format!("{site_text}   Change radar\u{2026}"))
                                            .clicked()
                                        {
                                            open_sites = true;
                                            ui.close();
                                        }
                                        ui.separator();
                                        head(ui, "PRODUCT");
                                        if let Some(a) = product_rows(ui, moment, srv) {
                                            action = Some(a);
                                        }
                                        ui.separator();
                                        head(ui, "TILT");
                                        for (i, a) in elevations.iter().enumerate() {
                                            let mut label = format!("{a:.1}\u{b0}");
                                            if sweeping == Some(i) {
                                                label.push_str("  \u{25cf} live");
                                            }
                                            if ui.selectable_label(i == tilt, label).clicked() {
                                                pick_tilt = Some(i);
                                            }
                                        }
                                        if ui
                                            .selectable_label(false, "All tilts (four panes)")
                                            .clicked()
                                        {
                                            action = Some(A::AllTilts);
                                        }
                                        ui.separator();
                                        head(ui, "VIEW");
                                        ui.horizontal(|ui| {
                                            for (label, three) in
                                                [("2D map", false), ("3D map", true)]
                                            {
                                                if ui
                                                    .selectable_label(map_3d == three, label)
                                                    .clicked()
                                                    && map_3d != three
                                                {
                                                    want_3d = Some(three);
                                                }
                                            }
                                        });
                                        // As in the menu behind the logo.
                                        if action.is_some()
                                            || pick_tilt.is_some()
                                            || want_3d.is_some()
                                        {
                                            ui.close();
                                        }
                                    });
                            });
                        });
                    });
            });
        if search {
            // A search wants the room to show its results.
            self.dock.open_search();
            self.dock.bring_forward(DockWin::Layers);
            self.dock.sheet = Sheet::Full;
        }
        if bell {
            self.dock.toggle(DockWin::Alerts);
        }
        if let Some(p) = pick {
            self.phone_menu_pick(p, ctx);
        }
        if open_sites {
            self.site_dialog = Some(Default::default());
        }
        if let Some(i) = pick_tilt {
            self.views[self.active].tilt = i;
        }
        if let Some(on) = want_3d {
            self.views[self.active].set_map_3d(on);
        }
        if let Some(a) = action {
            self.apply_palette(a, ctx);
        }
    }

    /// The bottom sheet: a handle to drag it between its heights, then the front window with
    /// every open window as a tab in its header.
    fn phone_sheet(&mut self, root: &mut egui::Ui, ctx: &egui::Context) {
        let t = self.ws_tokens();
        let room = root.available_rect_before_wrap().height();
        let peek = HANDLE_H + ws::header_h(ctx) + 2.0;
        let heights = sheet_heights(room, peek);
        let drag_id = egui::Id::new("phone_sheet_drag");
        let at_id = egui::Id::new("phone_sheet_at");
        let drag: f32 = ctx.data(|d| d.get_temp(drag_id)).unwrap_or(0.0);
        // The sheet goes to a new height rather than appearing at it, from wherever the finger
        // left it. A drag holds its own start and stays under the finger.
        let target = heights[self.dock.sheet as usize];
        let was: f32 = ctx.data(|d| d.get_temp(at_id)).unwrap_or(target);
        let base = if drag != 0.0 {
            was
        } else if crate::ui::motion::reduced() || ctx.text_edit_focused() {
            target
        } else {
            glide(was, target, ctx.input(|i| i.stable_dt).min(0.05))
        };
        if base != target && drag == 0.0 {
            ctx.request_repaint();
        }
        let (h, folded) = sheet_fit(
            (base + drag).clamp(peek, heights[2]),
            peek,
            ctx.text_edit_focused(),
        );
        let stack = self.dock.phone_stack();
        let Some(front) = self.dock.phone_front.or(stack.first().copied()) else {
            return;
        };
        let tabs = self.phone_tabs(&t, &stack, front);
        let mut snap = None;
        let mut new_drag = drag;
        // Too short for a window's body (folded, or being pulled up from folded): the tabs alone.
        // Never while a field in it has the keyboard (`sheet_fit`).
        let mut header = ws::HeaderAction::None;
        egui::Panel::bottom("phone_sheet")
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
                let (hr, handle) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), HANDLE_H),
                    Sense::click_and_drag(),
                );
                let pill = Rect::from_center_size(hr.center(), egui::vec2(40.0, 5.0));
                ui.painter().rect_filled(
                    pill,
                    3.0,
                    if handle.dragged() {
                        t.text
                    } else {
                        t.text_faint
                    },
                );
                // Every height a drag reaches, a press reaches; the header's close button and the
                // row below fold it.
                let taller = self.dock.sheet != Sheet::Full;
                let handle = handle.named(if taller {
                    "Make the panel taller"
                } else {
                    "Make the panel shorter"
                });
                if handle.dragged() {
                    // Up the screen is a taller sheet.
                    new_drag = drag - handle.drag_delta().y;
                }
                if handle.drag_stopped() {
                    snap = Some(nearest_snap(h, heights));
                    new_drag = 0.0;
                } else if handle.clicked() {
                    snap = Some(if self.dock.sheet == Sheet::Half {
                        Sheet::Full
                    } else {
                        Sheet::Half
                    });
                }
                ws::set_header_tabs(ctx, Some(tabs));
                if folded {
                    // Folded, the sheet is its tabs alone: the window under them is not drawn
                    // (it would not fit, and a panel whose contents overflow it loses its room).
                    let tab = front.tab();
                    header = ws::window_header(ui, &t, tab.glyph, tab.title, None, None);
                } else {
                    // The window draws in exactly the body's room, clipped to it. A window whose
                    // fixed parts are taller than a half-height sheet (Layers' categories,
                    // search and filters) otherwise grew the panel upward past its own rect,
                    // and the handle and tabs went out of view under the map.
                    let body = ui.available_rect_before_wrap();
                    let mut child = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(body)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    child.set_clip_rect(body.intersect(ui.clip_rect()));
                    self.dock_window(front, Host::Docked(&mut child), ctx);
                    ui.allocate_rect(body, Sense::hover());
                }
                ws::set_header_tabs(ctx, None);
            });
        if folded {
            self.dock.apply_header(front, header);
        }
        // Letting go starts the glide from the height the finger left.
        let at = if drag != 0.0 && new_drag == 0.0 {
            h
        } else {
            base
        };
        ctx.data_mut(|d| {
            d.insert_temp(drag_id, new_drag);
            d.insert_temp(at_id, at);
        });
        if let Some(s) = snap {
            self.dock.sheet = s;
        }
        self.phone_keep_core();
    }

    /// The windows beside the map, for a phone on its side: folded, a strip of their glyphs; open,
    /// the front one with the rest as tabs. The same windows and tabs as [`Self::phone_sheet`].
    fn phone_side(&mut self, root: &mut egui::Ui, ctx: &egui::Context) {
        let t = self.ws_tokens();
        let stack = self.dock.phone_stack();
        let Some(front) = self.dock.phone_front.or(stack.first().copied()) else {
            return;
        };
        let tabs = self.phone_tabs(&t, &stack, front);
        let folded = self.dock.sheet == Sheet::Peek && !ctx.text_edit_focused();
        let frame = egui::Frame::NONE
            .fill(t.panel)
            .stroke(Stroke::new(1.0, t.line));
        if folded {
            let mut pick = None;
            egui::Panel::right("phone_side_strip")
                .exact_size(SIDE_STRIP_W)
                .resizable(false)
                .frame(frame)
                .show(root, |ui| {
                    ws::style_scope(ui, &t);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for (w, tab) in stack.iter().zip(&tabs.tabs) {
                            let (r, resp) = ui.allocate_exact_size(
                                egui::vec2(SIDE_STRIP_W, 50.0),
                                Sense::click(),
                            );
                            if resp.hovered() || resp.is_pointer_button_down_on() {
                                ui.painter().rect_filled(r.shrink(4.0), 10.0, t.field_hi);
                            }
                            ui.painter().text(
                                r.center(),
                                egui::Align2::CENTER_CENTER,
                                tab.glyph,
                                FontId::proportional(22.0),
                                if *w == front { t.accent } else { t.text },
                            );
                            if let Some(c) = tab.dot {
                                ui.painter().circle_filled(
                                    r.center() + egui::vec2(12.0, -11.0),
                                    4.0,
                                    c,
                                );
                            }
                            if resp.named(&format!("Open {}", tab.title)).clicked() {
                                pick = Some(*w);
                            }
                        }
                    });
                });
            if let Some(w) = pick {
                self.dock.bring_forward(w);
                self.dock.sheet = Sheet::Half;
            }
            return;
        }
        let w = SIDE_W.min(root.available_width() * 0.45);
        egui::Panel::right("phone_side")
            .exact_size(w)
            .resizable(false)
            .frame(frame)
            .show(root, |ui| {
                ws::style_scope(ui, &t);
                ws::set_header_tabs(ctx, Some(tabs));
                let body = ui.available_rect_before_wrap();
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(body)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(body.intersect(ui.clip_rect()));
                self.dock_window(front, Host::Docked(&mut child), ctx);
                ui.allocate_rect(body, Sense::hover());
                ws::set_header_tabs(ctx, None);
            });
        self.phone_keep_core();
    }

    /// The standing tabs do not close: their close button folds the sheet instead.
    fn phone_keep_core(&mut self) {
        for w in PHONE_CORE {
            if !self.dock.chrome(w).open {
                self.dock.chrome_mut(w).open = true;
                self.dock.sheet = Sheet::Peek;
            }
        }
    }

    /// The open windows as header tabs, each with a dot when it has something to say.
    fn phone_tabs(&mut self, t: &ws::Tokens, stack: &[DockWin], front: DockWin) -> ws::HeaderTabs {
        let mut tabs = ws::HeaderTabs {
            tabs: stack.iter().map(|w| w.tab()).collect(),
            front: stack.iter().position(|w| *w == front).unwrap_or(0),
        };
        for (w, tab) in stack.iter().zip(&mut tabs.tabs) {
            tab.dot = match w {
                DockWin::Alerts if self.alert_badge().0 > 0 => Some(t.warn),
                DockWin::Sources if self.sources_attention() > 0 => Some(t.danger),
                DockWin::Gauges if self.gauges_in_flood() > 0 => Some(t.warn),
                DockWin::TornadoHistory if self.tornado_history.attention() => Some(t.danger),
                DockWin::TornadoLog if self.tornado_log_attention(chrono::Utc::now()) => {
                    Some(t.danger)
                }
                _ => None,
            };
        }
        tabs
    }
}

#[cfg(test)]
impl HookEchoApp {
    /// The phone's bottom sheet with `front` in it at `sheet`'s height, for review images.
    pub(crate) fn phone_sheet_for_review(
        &mut self,
        root: &mut egui::Ui,
        ctx: &egui::Context,
        front: DockWin,
        sheet: Sheet,
    ) {
        self.dock.phone = true;
        self.dock.bring_forward(front);
        self.dock.sheet = sheet;
        self.phone_sheet(root, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Station phone at a phone's, a phone on its side's and a small tablet's size, over the
    /// live radar: `target/ui-review/phone-*.png`. Needs the network; a scan that never comes
    /// still leaves the images, saying so.
    #[test]
    #[ignore = "GPU + network + isolated app storage: run in its own process with HOOKECHO_PHONE=1"]
    fn gpu_phone_station_at_every_shape() {
        if !crate::platform::phone_layout() {
            eprintln!("skipped: HOOKECHO_PHONE is not set, so there is no phone chrome to draw");
            return;
        }
        let (mut app, state, out) = super::super::page::tests::gpu_app();
        let mut frame = eframe::Frame::_new_kittest();
        let mut shoot = |name: &str, size, open: bool, app: &mut HookEchoApp| {
            crate::headless::ui::save_with_state(
                &state,
                &out.join(format!("phone-{name}.png")),
                size,
                30,
                |ui| {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new("phone_tools_open"), open));
                    eframe::App::ui(app, ui, &mut frame)
                },
            )
            .unwrap();
        };
        app.dock.sheet = Sheet::Peek;
        let attempts = if std::env::var_os("HOOKECHO_UI_OFFLINE").is_some() {
            0
        } else {
            40
        };
        for _ in 0..attempts {
            shoot("portrait", (412, 900), false, &mut app);
            if app.views[app.active].volume.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        shoot("portrait", (412, 900), false, &mut app);
        shoot("tools", (412, 900), true, &mut app);
        shoot("landscape", (900, 412), false, &mut app);
        app.dock.sheet = Sheet::Half;
        shoot("sheet", (412, 900), false, &mut app);
        shoot("landscape-sheet", (900, 412), false, &mut app);
        shoot("foldable", (840, 900), false, &mut app);
        // The model's own timeline, which is taller: every row of it must fit too.
        let layer = app.views[app.active].models.model_sel.layer();
        let active = app.active;
        app.views[active].fields_on.insert(layer);
        shoot("model-on-map", (412, 900), false, &mut app);
        app.activate_model_timeline();
        app.dock.tab = DockTab::Models;
        app.dock.bring_forward(DockWin::Layers);
        app.dock.sheet = Sheet::Half;
        shoot("model-timeline", (412, 900), false, &mut app);
        shoot("model-landscape", (900, 412), false, &mut app);
    }

    #[test]
    fn the_sheet_glides_to_its_height_quickly_and_lands_on_it() {
        let mut h = 60.0;
        for _ in 0..18 {
            let next = glide(h, 300.0, 1.0 / 60.0);
            assert!(next >= h && next <= 300.0, "never past it");
            h = next;
        }
        assert_eq!(h, 300.0, "there within 300 ms");
        assert_eq!(glide(300.0, 300.0, 0.016), 300.0, "and then still");
    }

    #[test]
    fn the_sheet_snaps_to_the_nearest_height_and_always_leaves_some_map() {
        let h = sheet_heights(600.0, 60.0);
        assert_eq!(h[0], 60.0);
        assert!(h[1] > h[0] && h[1] < h[2]);
        assert_eq!(h[2], 600.0 - MAP_MIN_H);
        assert_eq!(nearest_snap(70.0, h), Sheet::Peek);
        assert_eq!(nearest_snap(h[1] + 10.0, h), Sheet::Half);
        assert_eq!(nearest_snap(590.0, h), Sheet::Full);
        // A tiny room still has a sheet that shows its tabs.
        let tiny = sheet_heights(100.0, 60.0);
        assert!(tiny.iter().all(|x| *x >= 60.0));
    }

    #[test]
    fn the_keyboard_cannot_fold_the_sheet_out_from_under_its_field() {
        // A portrait phone with the keyboard up: ~320 pt between the control row and the
        // timeline. The half sheet is 42% of that, under the unfold line.
        let (room, peek) = (320.0, 58.0);
        let half = sheet_heights(room, peek)[1];
        assert!(half < peek + UNFOLD_MIN, "the case this guards: {half}");
        // Not typing, it folds as before.
        assert_eq!(sheet_fit(half, peek, false), (half, true));
        // Typing, it stays open, tall enough for its body.
        assert_eq!(sheet_fit(half, peek, true), (peek + UNFOLD_MIN, false));
        // A taller sheet is left alone.
        assert_eq!(sheet_fit(250.0, peek, true), (250.0, false));
        // Even folded to its tabs with almost no room, a field being typed in keeps its body.
        assert_eq!(sheet_fit(peek, peek, true), (peek + UNFOLD_MIN, false));
    }

    #[test]
    fn the_rail_keeps_what_fits() {
        // A tall map: up the first column as far as a thumb goes, then the next.
        let tall = rail_slots(2000.0, 7);
        assert_eq!(tall.len(), 7);
        assert_eq!(tall.iter().filter(|s| s.0 == 0).count(), RAIL_ROWS - 2);
        assert_eq!(
            tall[0],
            (0, 2),
            "the first tool sits right above the two fixed buttons"
        );
        // A half sheet on a phone leaves about 410 points of map: three above, the rest beside.
        let half = rail_slots(410.0, 7);
        assert_eq!(half.len(), 7);
        assert_eq!(half.iter().filter(|s| s.0 == 0).count(), 3);
        // Every slot stays under the pill.
        let rows = |h: f32| ((h - 90.0) / (RAIL_BTN + RAIL_GAP)).floor() as usize;
        assert!(half.iter().all(|s| s.1 < rows(410.0)));
        // The shortest map the sheet leaves holds four beside the two fixed buttons, and a
        // quarter of a phone seven.
        assert_eq!(rail_slots(MAP_MIN_H, 7).len(), 4);
        assert_eq!(rail_slots(260.0, 7).len(), 7);
        // Whatever is left off, the last button is the way to it.
        let tray = QuickTray::default();
        for h in [MAP_MIN_H, 180.0, 260.0, 410.0, 2000.0] {
            let shown = rail_shown(&tray, true, h);
            assert_eq!(shown.last().unwrap().1, None, "{h}");
            assert!(shown[..shown.len() - 1].iter().all(|s| s.1.is_some()));
        }
        assert!(
            rail_shown(&tray, false, 700.0).is_empty(),
            "nothing kept, nothing shown"
        );
        let kept = QuickTray {
            pinned: vec![QuickTool::TiltUp, QuickTool::Site],
            ..tray
        };
        let shown = rail_shown(&kept, false, 700.0);
        assert_eq!(shown[1], ((0, 3), Some(QuickTool::Site)));
        assert!(
            rail_shown(&kept, false, 180.0).is_empty(),
            "no room above the two"
        );
        let tools: usize = super::super::rail::GROUPS.iter().map(|g| g.len()).sum();
        assert!(tools >= 13);
    }

    #[test]
    fn the_view_chip_reads_short_and_fits_beside_the_colour_scale() {
        assert_eq!(
            compact_product("Rain intensity (reflectivity)"),
            "Reflectivity"
        );
        assert_eq!(compact_product("Wind toward/away (velocity)"), "Velocity");
        assert_eq!(compact_product("Storm rotation (SRV)"), "SRV");
        assert_eq!(
            compact_product("Composite reflectivity"),
            "Composite reflectivity"
        );
        // A 390 pt phone leaves the chip room for "Reflectivity" with the pill's other buttons
        // and the colour scale; a narrow one keeps a usable minimum.
        let w = chip_width(390.0);
        assert!(
            w >= 130.0 && 10.0 + 52.0 + 96.0 + 24.0 + w + LEGEND_W <= 390.0,
            "{w}"
        );
        for w in [280.0, 300.0, 320.0, 360.0] {
            assert!(18.0 + 75.0 + 96.0 + chip_width(w) <= w, "{w}");
            assert!(chip_width(w) >= 88.0, "{w}");
        }
        // The largest text on that phone leaves 244: the chip gives way, not the screen's edge.
        assert!(10.0 + 155.0 + chip_width(244.0) + 8.0 <= 244.0);
    }
}

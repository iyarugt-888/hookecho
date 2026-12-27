//! The dock's design system ("Analyst Workstation", `docs/WSV3_IMGUI_MODERN_DESIGN_PLAN.md`):
//! one [`Tokens`] value for every colour and size, and small stateless painters that the dock's
//! panels compose. Dock code never sets a colour inline; it asks for a component.
//!
//! Dark only, like the dock before it, but the accent is the theme's (with the user's accent
//! override folded in by `theme::accent`), so the one "your colour" setting still applies.

use egui::{
    Color32, CornerRadius, FontId, Frame, InnerResponse, Margin, Rect, Response, Sense, Stroke,
    Vec2,
};

/// App bar height.
pub const APP_BAR_H: f32 = 40.0;
/// Context toolbar height.
pub fn toolbar_h() -> f32 {
    touch_size(36.0, 48.0)
}
/// Standard control height (buttons, combos, fields).
pub fn control_h() -> f32 {
    touch_size(24.0, 36.0)
}
/// Tool-rail button edge.
pub fn rail_btn() -> f32 {
    touch_size(36.0, 44.0)
}

/// A touch tablet showing the workstation (`platform::form_factor::touch_tablet`): no pointer to
/// hover with, so nothing may appear only under one, and targets take a finger's size.
pub fn touch_tablet() -> bool {
    crate::platform::form_factor::touch_tablet()
}

/// `mouse` points on a desktop, at least `finger` on a touch tablet (1010.md V11): the
/// workstation's controls are sized for a pointer, and a fingertip covers several of them.
pub fn touch_size(mouse: f32, finger: f32) -> f32 {
    if touch_tablet() {
        mouse.max(finger)
    } else {
        mouse
    }
}
/// Panel header height.
pub const HEADER_H: f32 = 28.0;

/// Every colour the workstation look uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub bg: Color32,
    pub panel: Color32,
    pub panel_hi: Color32,
    pub field: Color32,
    pub field_hi: Color32,
    pub line: Color32,
    pub line_soft: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub live: Color32,
    pub warn: Color32,
    pub danger: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Tokens {
    /// The workstation palette around `accent`.
    pub fn new(accent: Color32) -> Tokens {
        Tokens {
            bg: rgb(0x0B111A),
            panel: rgb(0x0F1722),
            panel_hi: rgb(0x141E2C),
            field: rgb(0x18222F),
            field_hi: rgb(0x1F2B3B),
            line: rgb(0x233147),
            line_soft: rgb(0x1A2536),
            text: rgb(0xD8DFEA),
            text_dim: rgb(0x8A97AB),
            text_faint: rgb(0x5D6A7E),
            accent,
            live: rgb(0x3DD68C),
            warn: rgb(0xF2B84B),
            danger: rgb(0xF25555),
        }
    }

    /// The same roles for a phone, read at arm's length and in daylight: secondary text is
    /// lighter, so even the faintest clears 4.5:1 on every panel colour. A desktop keeps its own.
    pub fn outdoors(self) -> Tokens {
        Tokens {
            text: rgb(0xEEF1F5),
            text_dim: rgb(0xA7B2C3),
            text_faint: rgb(0x8C99AD),
            ..self
        }
    }

    /// The accent as a translucent wash, for a selected row or an "on" button's fill.
    pub fn accent_soft(&self) -> Color32 {
        let [r, g, b, _] = self.accent.to_array();
        Color32::from_rgba_unmultiplied(r, g, b, 46)
    }

    /// The same roles read from a host theme's `visuals`, for a panel shared with a layout
    /// outside the workstation (the floating "3D map" window): the components keep their shape
    /// and take that theme's colours, light or dark.
    pub fn from_visuals(v: &egui::Visuals, accent: Color32) -> Tokens {
        let line = match v.widgets.inactive.bg_stroke.color {
            c if c.a() == 0 => v.window_stroke.color,
            c => c,
        };
        Tokens {
            bg: v.extreme_bg_color,
            panel: v.window_fill,
            panel_hi: v.faint_bg_color,
            field: v.extreme_bg_color,
            field_hi: v.widgets.hovered.weak_bg_fill,
            line,
            line_soft: v.widgets.noninteractive.bg_stroke.color,
            text: v.text_color(),
            text_dim: v.weak_text_color(),
            text_faint: v.weak_text_color().gamma_multiply(0.7),
            ..Tokens::new(accent)
        }
    }
}

/// A docked panel's body.
pub fn panel_frame(t: &Tokens) -> Frame {
    Frame::NONE
        .fill(t.panel)
        .stroke(Stroke::new(1.0, t.line))
        .inner_margin(Margin::same(0))
}

/// A floating card over the map: the panel look, rounded, with a shadow to lift it off the data.
pub fn card_frame(t: &Tokens) -> Frame {
    Frame::NONE
        .fill(t.panel)
        .stroke(Stroke::new(1.0, t.line))
        .corner_radius(CornerRadius::same(4))
        .shadow(egui::epaint::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(140),
        })
}

/// Stock egui widgets in the workstation look, for the controls the dock embeds rather than
/// paints (text fields, combo boxes and their menus, sliders, the shared model and layer-option
/// panels).
/// Whether `ui` is inside a [`style_scope`]: shared widgets drawn in both the phone-sized
/// panels and the workstation (the settings switch) take the compact metrics here. Read from
/// the two metrics the scope sets together, which no app theme uses as a pair.
pub fn in_scope(ui: &egui::Ui) -> bool {
    ui.spacing().interact_size.y == control_h()
        && ui
            .style()
            .text_styles
            .get(&egui::TextStyle::Body)
            .is_some_and(|f| f.size == 13.0)
}

/// [`style_scope`] for a popup menu: the same tokens, but items are flat rows that light up on
/// hover, as Dear ImGui's menus are, rather than a stack of framed buttons.
pub fn menu_scope(ui: &mut egui::Ui, t: &Tokens) {
    style_scope(ui, t);
    let style = ui.style_mut();
    style.spacing.item_spacing.y = 1.0;
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    let v = &mut style.visuals;
    for w in [&mut v.widgets.inactive, &mut v.widgets.noninteractive] {
        w.bg_fill = Color32::TRANSPARENT;
        w.weak_bg_fill = Color32::TRANSPARENT;
        w.bg_stroke = Stroke::NONE;
    }
    for w in [&mut v.widgets.hovered, &mut v.widgets.open] {
        w.bg_fill = t.field_hi;
        w.weak_bg_fill = t.field_hi;
        w.bg_stroke = Stroke::NONE;
    }
    v.widgets.active.bg_stroke = Stroke::NONE;
}

pub fn style_scope(ui: &mut egui::Ui, t: &Tokens) {
    let style = ui.style_mut();
    style.override_text_style = None;
    style
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(13.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(12.5));
    style
        .text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(11.0));
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(8.0, 3.0);
    style.spacing.interact_size.y = control_h();
    let v = &mut style.visuals;
    v.override_text_color = Some(t.text);
    v.extreme_bg_color = t.field;
    v.faint_bg_color = t.panel_hi;
    v.panel_fill = t.panel;
    v.window_fill = t.panel;
    v.window_stroke = Stroke::new(1.0, t.line);
    v.selection.bg_fill = t.accent_soft();
    v.selection.stroke = Stroke::new(1.0, t.accent);
    v.hyperlink_color = t.accent;
    let r = CornerRadius::same(4);
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, t.panel, t.line_soft),
        (&mut v.widgets.inactive, t.field, t.line),
        (
            &mut v.widgets.hovered,
            t.field_hi,
            t.accent.gamma_multiply(0.6),
        ),
        (
            &mut v.widgets.active,
            t.accent.gamma_multiply(0.85),
            t.accent,
        ),
        (&mut v.widgets.open, t.field_hi, t.accent),
    ] {
        w.corner_radius = r;
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, stroke);
    }
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, t.text_dim);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, t.text);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
}

/// Monospace text, for the things read as data rather than as words: values, times,
/// coordinates, VCP and frame counts, so digits line up and one reading is told from the next.
pub fn mono(s: impl Into<String>, size: f32, color: Color32) -> egui::RichText {
    egui::RichText::new(s.into())
        .monospace()
        .size(size)
        .color(color)
}

/// Text in the workstation's proportional face.
pub fn text(s: impl Into<String>, size: f32, color: Color32) -> egui::RichText {
    egui::RichText::new(s.into()).size(size).color(color)
}

/// What a tool window's header asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HeaderAction {
    None,
    Close,
    /// Fold a floating window to its title bar, or unfold it.
    Collapse,
    /// Move the window: dock it to a side or float it over the map.
    Place(crate::workspace::Place),
    /// Bring this tab of the header's tab group to the front (see [`HeaderTabs`]).
    Tab(usize),
    /// Dragged out of its dock: float it (a group's tab `Some(i)`, or the window itself) with its
    /// header under this point, as Dear ImGui tears a tab out of a dock node.
    TearOff(Option<usize>, egui::Pos2),
    /// A group's tab dragged along the strip over another: move tab `.0` to where tab `.1` is.
    Reorder(usize, usize),
}

/// What dragging tab `i` of a strip to `at` asks for: out of the strip (above or below it by more
/// than [`TEAR_DISTANCE`]) tears the tab off; along it, over another tab, moves it there.
pub fn tab_drag(i: usize, at: egui::Pos2, strip: Rect, tabs: &[Rect]) -> HeaderAction {
    if at.y < strip.top() - TEAR_DISTANCE || at.y > strip.bottom() + TEAR_DISTANCE {
        return HeaderAction::TearOff(Some(i), at);
    }
    match tabs.iter().position(|r| r.x_range().contains(at.x)) {
        Some(j) if j != i => HeaderAction::Reorder(i, j),
        _ => HeaderAction::None,
    }
}

/// How far a docked header or tab has to be dragged before it tears off, so a click that wobbles
/// is still a click.
const TEAR_DISTANCE: f32 = 14.0;

/// Whether a drag of `delta` from a docked header has gone far enough to tear it off.
pub fn tears_off(delta: egui::Vec2) -> bool {
    delta.length() >= TEAR_DISTANCE
}

/// One tab of a dock's tab group: the window's glyph and plain title, and a status dot for a
/// window that wants a look while it is behind another tab (alerts in view, a failing feed).
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderTab {
    pub glyph: &'static str,
    pub title: &'static str,
    pub dot: Option<Color32>,
}

/// The windows sharing one dock, as Dear ImGui's docking draws them: the front window's header
/// becomes a strip of every window's tab, with the front window's own move and close buttons at
/// its end. Handed to the next [`window_header`] through [`set_header_tabs`], so a window's body
/// draws the same way whether it is alone or in a group.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderTabs {
    pub tabs: Vec<HeaderTab>,
    pub front: usize,
}

fn header_tabs_id() -> egui::Id {
    egui::Id::new("ws_header_tabs")
}

fn touch_id() -> egui::Id {
    egui::Id::new("ws_touch")
}

/// Say whether the workstation is on a phone (the Station design): window headers are taller,
/// their tabs are words a finger can hit, and a window cannot be moved or folded (it lives in the
/// bottom sheet).
pub fn set_touch(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(touch_id(), on));
}

/// Whether [`set_touch`] said the workstation is on a phone.
pub fn touch(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(touch_id()))
        .unwrap_or(false)
}

/// The header height: taller for a finger.
pub fn header_h(ctx: &egui::Context) -> f32 {
    if touch(ctx) || touch_tablet() {
        40.0
    } else {
        HEADER_H
    }
}

/// Make the next [`window_header`] drawn a tab strip (or, with `None`, stop that).
pub fn set_header_tabs(ctx: &egui::Context, tabs: Option<HeaderTabs>) {
    ctx.data_mut(|d| match tabs {
        Some(t) => {
            d.insert_temp(header_tabs_id(), t);
        }
        None => d.remove::<HeaderTabs>(header_tabs_id()),
    });
}

const GLYPH_ONLY: f32 = 32.0;

/// A group's tab widths: every tab with its title if they all fit in `avail`; otherwise the front
/// one keeps its title and the rest shrink to their glyph (the title moves to the hover). The
/// front one gets no more than the glyphs leave it: a long title ("Tornado ID history · KTLX"
/// among six tabs on a phone) ran the strip under the header's buttons.
fn tab_widths(full: &[f32], front: usize, avail: f32) -> Vec<f32> {
    if full.iter().sum::<f32>() <= avail {
        return full.to_vec();
    }
    let others = GLYPH_ONLY * full.len().saturating_sub(1) as f32;
    full.iter()
        .enumerate()
        .map(|(i, w)| {
            if i == front {
                w.min(avail - others).max(GLYPH_ONLY)
            } else {
                GLYPH_ONLY
            }
        })
        .collect()
}

/// A tool window's header: glyph and title, then (right-aligned) a placement menu, a collapse
/// button while floating, and close. `place` is `None` for a window that cannot move;
/// `collapsed` is `Some` only while the window floats. Double-clicking a floating window's
/// header folds it too, as in Dear ImGui.
pub fn window_header(
    ui: &mut egui::Ui,
    t: &Tokens,
    glyph: &str,
    title: &str,
    place: Option<crate::workspace::Place>,
    collapsed: Option<bool>,
) -> HeaderAction {
    use crate::workspace::Place;
    // On a phone a window lives in the bottom sheet: it cannot be moved or folded.
    let touch = touch(ui.ctx());
    let (place, collapsed) = if touch {
        (None, None)
    } else {
        (place, collapsed)
    };
    // Taken, not read: the tabs belong to this one header, not to any drawn after it.
    let tabs = ui.ctx().data_mut(|d| {
        let tabs = d.get_temp::<HeaderTabs>(header_tabs_id());
        d.remove::<HeaderTabs>(header_tabs_id());
        tabs
    });
    // A docked header can be dragged out of its dock; a floating one is how its window is moved,
    // so it must leave the drag to the window.
    let docked = place.is_some_and(|p| p != Place::Float);
    let (rect, bar) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), header_h(ui.ctx())),
        if docked {
            Sense::click_and_drag()
        } else {
            Sense::click()
        },
    );
    let p = ui.painter();
    p.rect_filled(rect, 0.0, t.panel_hi);
    p.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let mut action = HeaderAction::None;
    let buttons = 1 + usize::from(collapsed.is_some()) + usize::from(place.is_some());
    if let Some(group) = &tabs {
        let font = FontId::proportional(if touch { 13.5 } else { 12.5 });
        // A touch tab is its word alone, as a phone's tabs are; the glyph comes back when it has
        // to shrink to one.
        let pad = if touch { 20.0 } else { 44.0 };
        let full: Vec<f32> = group
            .tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| {
                let name = if i == group.front && !touch {
                    title
                } else {
                    tab.title
                };
                let text = ui
                    .painter()
                    .layout_no_wrap(name.into(), font.clone(), t.text);
                text.size().x + pad
            })
            .collect();
        let per_button = if touch { 44.0 } else { 24.0 };
        let avail = rect.width() - 8.0 - per_button * buttons as f32;
        let widths = tab_widths(&full, group.front, avail);
        let tab_rects: Vec<Rect> = widths
            .iter()
            .scan(rect.left(), |x, w| {
                let r =
                    Rect::from_min_size(egui::pos2(*x, rect.top()), egui::vec2(*w, rect.height()));
                *x += w;
                Some(r)
            })
            .collect();
        let mut x = rect.left();
        for (i, (tab, w)) in group.tabs.iter().zip(&widths).enumerate() {
            let r = Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(*w, rect.height()));
            x += w;
            let front = i == group.front;
            // A front tab squeezed below its full title says its short name instead (clipped to
            // its own rect if even that is too long); only one squeezed to a glyph is compact.
            let squeezed = front && *w < full[i];
            let name = if front && !touch && !squeezed {
                title
            } else {
                tab.title
            };
            let resp = ui.interact(
                r,
                ui.id().with(("header_tab", tab.title)),
                if docked {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                },
            );
            if resp.dragged() && tears_off(resp.total_drag_delta().unwrap_or_default()) {
                if let Some(at) = resp.interact_pointer_pos() {
                    let asked = tab_drag(i, at, rect, &tab_rects);
                    if asked != HeaderAction::None {
                        action = asked;
                    }
                }
            }
            let p = ui.painter();
            if front {
                // The front tab is cut from the body's colour, so it reads as the top of the page
                // below it; the accent edge says which one it is without relying on that.
                p.rect_filled(r.with_min_y(r.top() + 1.0), 0.0, t.panel);
                p.rect_filled(
                    Rect::from_min_size(r.min, egui::vec2(r.width(), 2.0)),
                    0.0,
                    t.accent,
                );
            } else if resp.hovered() {
                p.rect_filled(r, 0.0, t.field_hi);
            }
            let ink = if front || resp.hovered() {
                t.text
            } else {
                t.text_dim
            };
            let compact = if front {
                *w <= GLYPH_ONLY
            } else {
                *w < full[i]
            };
            let p = p.with_clip_rect(r.intersect(p.clip_rect()));
            if touch && !compact {
                p.text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    name,
                    font.clone(),
                    if front { Color32::WHITE } else { ink },
                );
            } else {
                p.text(
                    if compact {
                        r.center()
                    } else {
                        r.left_center() + egui::vec2(18.0, 0.0)
                    },
                    egui::Align2::CENTER_CENTER,
                    tab.glyph,
                    FontId::proportional(if touch { 18.0 } else { 14.0 }),
                    if front { t.accent } else { ink },
                );
            }
            if !compact && !touch {
                p.text(
                    r.left_center() + egui::vec2(32.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    name,
                    font.clone(),
                    ink,
                );
            }
            // The front tab's own header already says it (a count in its title); a tab behind it
            // has only this dot to say it wants a look.
            if let (Some(c), false) = (tab.dot, front) {
                let at = if compact {
                    r.center() + egui::vec2(7.0, -6.0)
                } else {
                    r.left_center() + egui::vec2(25.0, -6.0)
                };
                p.circle(at, 3.5, c, Stroke::new(1.5, t.panel_hi));
            }
            // The dot's meaning in words, for the hover and a screen reader.
            let said = if tab.dot.is_some() && !front {
                format!("{name}, needs a look")
            } else {
                name.to_string()
            };
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, front, &said)
            });
            let resp = if compact || tab.dot.is_some() {
                resp.on_hover_text(&said)
            } else {
                resp
            };
            // On a phone the front tab answers too: it is how a folded sheet is opened again.
            if resp.clicked() && (!front || touch) {
                action = HeaderAction::Tab(i);
            }
        }
    } else {
        p.text(
            rect.left_center() + egui::vec2(10.0, 0.0),
            egui::Align2::LEFT_CENTER,
            glyph,
            FontId::proportional(14.0),
            t.text_dim,
        );
        p.text(
            rect.left_center() + egui::vec2(30.0, 0.0),
            egui::Align2::LEFT_CENTER,
            title,
            FontId::proportional(13.0),
            t.text,
        );
    }
    if collapsed.is_some() && bar.double_clicked() {
        action = HeaderAction::Collapse;
    }
    if docked && bar.dragged() && tears_off(bar.total_drag_delta().unwrap_or_default()) {
        if let Some(at) = bar.interact_pointer_pos() {
            action = HeaderAction::TearOff(None, at);
        }
    }
    let mut x = rect.right() - 16.0;
    let btn = if touch { 36.0 } else { 22.0 };
    if touch {
        x -= 6.0;
    }
    let mut button = |ui: &mut egui::Ui, glyph: &str, hint: &str| -> Response {
        let r = Rect::from_center_size(egui::pos2(x, rect.center().y), egui::vec2(btn, btn));
        x -= btn + 2.0;
        // Keyed on the hint, not the title: a title that carries a count ("Alerts (8)") would
        // otherwise give the same button a new id whenever the count changes.
        let resp = ui.interact(r, ui.id().with(("window_header", hint)), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, 4.0, t.field_hi);
        }
        ui.painter().text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            FontId::proportional(if btn > 30.0 { 18.0 } else { 13.0 }),
            if resp.hovered() { t.text } else { t.text_dim },
        );
        let enabled = resp.enabled();
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, hint));
        resp.on_hover_text(hint)
    };
    if button(ui, egui_phosphor::regular::X, "Close").clicked() {
        action = HeaderAction::Close;
    }
    if let Some(folded) = collapsed {
        let (glyph, hint) = if folded {
            (egui_phosphor::regular::CARET_DOWN, "Unfold")
        } else {
            (egui_phosphor::regular::CARET_UP, "Fold to the title bar")
        };
        if button(ui, glyph, hint).clicked() {
            action = HeaderAction::Collapse;
        }
    }
    if let Some(now) = place {
        let menu = button(ui, egui_phosphor::regular::DOTS_THREE, "Move this window");
        egui::Popup::menu(&menu).show(|ui| {
            for (p, label) in [
                (Place::Left, "Dock left"),
                (Place::Right, "Dock right"),
                (Place::Bottom, "Dock bottom"),
                (Place::Float, "Float over the map"),
            ] {
                if ui.selectable_label(now == p, label).clicked() {
                    action = HeaderAction::Place(p);
                }
            }
        });
    }
    action
}

/// An app-bar tab: plain text, with an accent underline when selected.
pub fn tab(ui: &mut egui::Ui, t: &Tokens, label: &str, selected: bool, height: f32) -> Response {
    let font = FontId::proportional(13.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), t.text);
    let size = egui::vec2(galley.size().x + 24.0, height);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let color = if selected {
        Color32::WHITE
    } else if resp.hovered() {
        t.text
    } else {
        t.text_dim
    };
    if resp.hovered() && !selected {
        ui.painter()
            .rect_filled(rect.shrink2(egui::vec2(2.0, 6.0)), 4.0, t.field);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        color,
    );
    if selected {
        let bar = Rect::from_min_max(
            egui::pos2(rect.left() + 8.0, rect.bottom() - 2.5),
            egui::pos2(rect.right() - 8.0, rect.bottom()),
        );
        ui.painter().rect_filled(bar, 1.0, t.accent);
    }
    resp
}

/// A glyph-and-label button (app bar, panel footers): an "on" one takes the accent.
pub fn icon_button(ui: &mut egui::Ui, t: &Tokens, glyph: &str, label: &str, on: bool) -> Response {
    let font = FontId::proportional(12.5);
    let text = if label.is_empty() {
        glyph.to_string()
    } else {
        format!("{glyph}  {label}")
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.clone(), font.clone(), t.text);
    let size = egui::vec2(galley.size().x + 18.0, control_h() + 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if on {
        t.accent_soft()
    } else if resp.hovered() {
        t.field_hi
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    let color = if on {
        t.accent
    } else if resp.hovered() {
        Color32::WHITE
    } else {
        t.text
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        font,
        color,
    );
    resp
}

/// A plain bordered button in the field style (panel footers, card actions).
pub fn button(ui: &mut egui::Ui, t: &Tokens, label: &str, width: f32) -> Response {
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), t.text);
    let size = egui::vec2(width.max(galley.size().x + 20.0), control_h() + 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    ui.painter().rect(
        rect,
        4.0,
        if resp.hovered() { t.field_hi } else { t.field },
        Stroke::new(
            1.0,
            if resp.hovered() {
                t.accent.gamma_multiply(0.6)
            } else {
                t.line
            },
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        t.text,
    );
    resp
}

/// A square tool-rail button: the glyph alone, the armed tool filled with the accent.
pub fn rail_button(ui: &mut egui::Ui, t: &Tokens, glyph: &str, on: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(rail_btn(), rail_btn()), Sense::click());
    let fill = if on {
        t.accent
    } else if resp.hovered() {
        t.field_hi
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 4.0, fill);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(18.0),
        if on { Color32::WHITE } else { t.text },
    );
    resp
}

/// Joined segment buttons; returns the segment clicked, if any. The selected one is filled with
/// the accent.
pub fn segmented(ui: &mut egui::Ui, t: &Tokens, labels: &[&str], selected: usize) -> Option<usize> {
    let segments: Vec<Segment<'_>> = labels.iter().map(|l| Segment::new(l)).collect();
    segmented_full(ui, t, &segments, Some(selected), false)
}

/// One segment of [`segmented_full`].
#[derive(Debug, Clone, Copy)]
pub struct Segment<'a> {
    pub label: &'a str,
    /// A disabled segment is drawn dimmed and does not click; its `hover` says what brings it.
    pub enabled: bool,
    pub hover: &'a str,
}

impl<'a> Segment<'a> {
    pub fn new(label: &'a str) -> Self {
        Segment {
            label,
            enabled: true,
            hover: "",
        }
    }
}

/// [`segmented`] with per-segment enabled state and hover text, optionally stretched across the
/// row (`fill`), each segment widened in proportion to its label. `selected` may be `None`.
pub fn segmented_full(
    ui: &mut egui::Ui,
    t: &Tokens,
    segments: &[Segment<'_>],
    selected: Option<usize>,
    fill: bool,
) -> Option<usize> {
    let font = FontId::proportional(12.5);
    let mut widths: Vec<f32> = segments
        .iter()
        .map(|s| {
            ui.painter()
                .layout_no_wrap(s.label.to_string(), font.clone(), t.text)
                .size()
                .x
                + 22.0
        })
        .collect();
    let natural: f32 = widths.iter().sum();
    if fill && natural > 0.0 {
        let k = ui.available_width() / natural;
        widths.iter_mut().for_each(|w| *w *= k);
    }
    let total: f32 = widths.iter().sum();
    let enabled = ui.is_enabled();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(total, control_h()), Sense::hover());
    ui.painter().rect(
        rect,
        4.0,
        t.field,
        Stroke::new(1.0, t.line),
        egui::StrokeKind::Inside,
    );
    let mut clicked = None;
    let mut x = rect.left();
    for (i, (seg, w)) in segments.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(*w, rect.height()));
        x += w;
        let live = enabled && seg.enabled;
        let mut resp = ui.interact(
            r,
            ui.id().with(("seg", i, seg.label)),
            if live { Sense::click() } else { Sense::hover() },
        );
        let on = selected == Some(i);
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, live, on, seg.label)
        });
        if on {
            ui.painter().rect_filled(r.shrink(1.0), 3.0, t.accent);
        } else if live && resp.hovered() {
            ui.painter().rect_filled(r.shrink(1.0), 3.0, t.field_hi);
        }
        let after_selected = selected.is_some_and(|s| i == s + 1);
        if i > 0 && !on && !after_selected {
            ui.painter().line_segment(
                [
                    r.left_top() + egui::vec2(0.0, 5.0),
                    r.left_bottom() - egui::vec2(0.0, 5.0),
                ],
                Stroke::new(1.0, t.line),
            );
        }
        ui.painter().text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            seg.label,
            font.clone(),
            if on {
                Color32::WHITE
            } else if live {
                t.text
            } else {
                t.text_faint
            },
        );
        if !seg.hover.is_empty() {
            resp = resp.on_hover_text(seg.hover);
        }
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// A compact checkbox: an accent-filled box with a tick when on, then the label.
pub fn check(ui: &mut egui::Ui, t: &Tokens, on: &mut bool, label: &str) -> Response {
    check_sized(ui, t, on, label, None)
}

/// [`check`] in a box `width` wide (the label column of a [`prop_toggle`]), or as wide as its
/// label. Dimmed, and inert, inside a disabled `ui`.
fn check_sized(
    ui: &mut egui::Ui,
    t: &Tokens,
    on: &mut bool,
    label: &str,
    width: Option<f32>,
) -> Response {
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), t.text);
    let h = control_h().max(ui.spacing().interact_size.y);
    let size = egui::vec2(width.unwrap_or(galley.size().x + 24.0), h);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    let enabled = ui.is_enabled();
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let checked = *on;
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, checked, label)
    });
    let hot = enabled && resp.hovered();
    let bx = Rect::from_center_size(
        egui::pos2(rect.left() + 7.0, rect.center().y),
        egui::vec2(14.0, 14.0),
    );
    let p = ui.painter_at(rect);
    if checked {
        p.rect_filled(
            bx,
            3.0,
            if enabled {
                t.accent
            } else {
                t.accent.gamma_multiply(0.45)
            },
        );
        p.text(
            bx.center(),
            egui::Align2::CENTER_CENTER,
            egui_phosphor::regular::CHECK,
            FontId::proportional(11.0),
            Color32::WHITE,
        );
    } else {
        p.rect(
            bx,
            3.0,
            t.field,
            Stroke::new(1.0, if hot { t.accent } else { t.line }),
            egui::StrokeKind::Inside,
        );
    }
    p.text(
        egui::pos2(bx.right() + 7.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        if !enabled {
            t.text_faint
        } else if hot {
            Color32::WHITE
        } else {
            t.text
        },
    );
    resp
}

/// The label column of a property row ([`prop_row`]): wide enough for "North–south" or a box and "Anomaly".
pub const PROP_LABEL_W: f32 = 88.0;
/// The value box closing a [`prop_slider`] row, the same width on every row so they line up.
pub const PROP_VALUE_W: f32 = 60.0;

/// Lay a property row out in a child exactly as wide as the column, clipped to it, and take only
/// that width from `ui`. A value that comes out wider than its box ("43.4 dBZ") is cut at the
/// column's edge instead of widening it: egui grows a layout's room to fit an over-wide row, so
/// one such row had widened every row after it.
fn prop_container<R>(
    ui: &mut egui::Ui,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    let room = Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), control_h()),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let clip = ui.clip_rect();
    child.set_clip_rect(Rect::from_x_y_ranges(
        room.x_range().intersection(clip.x_range()),
        clip.y_range(),
    ));
    let inner = add(&mut child);
    let used = Rect::from_min_size(
        room.min,
        egui::vec2(room.width(), child.min_rect().height().max(control_h())),
    );
    InnerResponse::new(inner, ui.allocate_rect(used, Sense::hover()))
}

/// A property row in the Dear ImGui editor manner: the label dim in a fixed column, the control
/// filling the rest, so a panel of rows reads as two aligned columns.
pub fn prop_row<R>(
    ui: &mut egui::Ui,
    t: &Tokens,
    label: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    prop_container(ui, |ui| {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(PROP_LABEL_W, control_h()), Sense::hover());
        let color = if ui.is_enabled() {
            t.text_dim
        } else {
            t.text_faint
        };
        ui.painter_at(rect).text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.0),
            color,
        );
        ui.spacing_mut().interact_size.x = PROP_VALUE_W;
        add(ui)
    })
}

/// The slider width that leaves `trailing` points, and the value box, at the end of the row.
pub fn prop_slider_width(ui: &egui::Ui, trailing: f32) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    (ui.available_width() - PROP_VALUE_W - gap - trailing).max(20.0)
}

/// A slider in a [`prop_row`]: the track fills the row and the typeable value box closes it.
/// Give the slider no `.text()`; the row's label is its name.
pub fn prop_slider(
    ui: &mut egui::Ui,
    t: &Tokens,
    label: &str,
    slider: egui::Slider<'_>,
) -> Response {
    prop_row(ui, t, label, |ui| {
        ui.spacing_mut().slider_width = prop_slider_width(ui, 0.0);
        self::slider(ui, t, slider)
    })
    .inner
}

/// An egui slider in the workstation's fader style: [`crate::theme::slider`], the accent-filled
/// track and a solid accent grab, so a panel's sliders match its faders.
pub fn slider(ui: &mut egui::Ui, _t: &Tokens, slider: egui::Slider<'_>) -> Response {
    crate::theme::slider(ui, slider)
}

/// A property row whose label is a checkbox: the control beside it is dimmed and inert while it
/// is off, rather than hidden, so the panel does not jump when it is ticked. Returns the
/// checkbox's response.
pub fn prop_toggle(
    ui: &mut egui::Ui,
    t: &Tokens,
    on: &mut bool,
    label: &str,
    add: impl FnOnce(&mut egui::Ui),
) -> Response {
    prop_container(ui, |ui| {
        let resp = check_sized(ui, t, on, label, Some(PROP_LABEL_W));
        let live = *on;
        ui.add_enabled_ui(live, |ui| {
            ui.spacing_mut().interact_size.x = PROP_VALUE_W;
            add(ui)
        });
        resp
    })
    .inner
}

/// A small square glyph button for the end of a property row (reset, face north).
pub fn glyph_button(ui: &mut egui::Ui, t: &Tokens, glyph: &str, label: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(control_h(), control_h()), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    let hot = enabled && resp.hovered();
    ui.painter().rect(
        rect,
        4.0,
        if hot { t.field_hi } else { t.field },
        Stroke::new(
            1.0,
            if hot {
                t.accent.gamma_multiply(0.6)
            } else {
                t.line
            },
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(13.0),
        if !enabled {
            t.text_faint
        } else if hot {
            Color32::WHITE
        } else {
            t.text
        },
    );
    resp
}

/// A hint or status line in a panel: small, dim, and wrapped to the column rather than widening
/// it.
pub fn note(ui: &mut egui::Ui, t: &Tokens, s: impl Into<String>) -> Response {
    ui.add(egui::Label::new(text(s, 11.5, t.text_dim)).wrap())
}

/// A flat fraction slider for a dense row: a 3 px track filled with the accent up to `value`, and
/// a small thumb. Drag or click to set it; with focus, the arrow keys step by 5 %. `value` stays
/// within `min..=1`, and the response is marked changed only when it moved.
pub fn fader(
    ui: &mut egui::Ui,
    t: &Tokens,
    value: &mut f32,
    min: f32,
    width: f32,
    label: &str,
) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(width, 18.0), Sense::click_and_drag());
    let track = rect.shrink2(egui::vec2(5.0, 0.0));
    let before = *value;
    if let Some(p) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() {
            *value = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
        }
    }
    if resp.has_focus() {
        let step = ui.input(|i| {
            i.num_presses(egui::Key::ArrowRight) as f32 + i.num_presses(egui::Key::ArrowUp) as f32
                - i.num_presses(egui::Key::ArrowLeft) as f32
                - i.num_presses(egui::Key::ArrowDown) as f32
        });
        *value += step * 0.05;
    }
    *value = value.clamp(min, 1.0);
    if (*value - before).abs() > f32::EPSILON {
        resp.mark_changed();
    }
    let v = *value;
    resp.widget_info(|| egui::WidgetInfo::slider(true, f64::from(v), label));
    let y = rect.center().y;
    let p = ui.painter();
    let bar =
        |x0: f32, x1: f32| Rect::from_min_max(egui::pos2(x0, y - 1.5), egui::pos2(x1, y + 1.5));
    p.rect_filled(bar(track.left(), track.right()), 1.5, t.field_hi);
    let at = track.left() + track.width() * v;
    p.rect_filled(bar(track.left(), at), 1.5, t.accent);
    let hot = resp.hovered() || resp.dragged() || resp.has_focus();
    p.circle(
        egui::pos2(at, y),
        if hot { 5.5 } else { 4.5 },
        if hot { Color32::WHITE } else { t.text },
        Stroke::new(1.0, t.accent),
    );
    resp
}

/// A small caption before a control ("Site:").
pub fn caption(ui: &mut egui::Ui, t: &Tokens, label: &str) {
    ui.label(text(label, 12.0, t.text_dim));
}

/// An inspector row: the key dim in a fixed column, the value beside it in monospace.
pub fn kv(ui: &mut egui::Ui, t: &Tokens, key: &str, value: &str, color: Option<Color32>) {
    kv_row(ui, t, key, mono(value, 12.0, color.unwrap_or(t.text)));
}

/// An inspector row whose value is words rather than data (a place name), in the text face.
pub fn kv_text(ui: &mut egui::Ui, t: &Tokens, key: &str, value: &str) {
    kv_row(ui, t, key, text(value, 12.5, t.text));
}

fn kv_row(ui: &mut egui::Ui, t: &Tokens, key: &str, value: egui::RichText) {
    ui.horizontal(|ui| {
        // Wide enough for the longest key ("Beam height", "Track error"), no wider: the value
        // beside it is what gets cut short when the column is too generous.
        let (rect, _) = ui.allocate_exact_size(egui::vec2(76.0, 18.0), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            key,
            FontId::proportional(12.0),
            t.text_dim,
        );
        // A long value (a VCP's full name, a volume file) is cut with an ellipsis and shown whole
        // on hover, rather than widening the card or the docked column it sits in.
        ui.add(egui::Label::new(value).truncate());
    });
}

/// A section's caption inside a card or panel, with a hairline running out to the right edge.
pub fn section_rule(ui: &mut egui::Ui, t: &Tokens, label: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
    let galley = ui.painter().layout_no_wrap(
        label.to_uppercase(),
        FontId::proportional(10.5),
        t.text_faint,
    );
    let x = rect.left() + galley.size().x + 8.0;
    ui.painter().galley(
        egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        t.text_faint,
    );
    if x < rect.right() {
        ui.painter().line_segment(
            [
                egui::pos2(x, rect.center().y),
                egui::pos2(rect.right(), rect.center().y),
            ],
            Stroke::new(1.0, t.line_soft),
        );
    }
}

/// A section that folds: the [`section_rule`] look with a caret, open state remembered per `id`.
/// `count` (when given) sits at the right end of the rule, e.g. how many rows are inside.
pub fn fold_section<R>(
    ui: &mut egui::Ui,
    t: &Tokens,
    id: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    count: Option<&str>,
    default_open: bool,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let id = ui.make_persistent_id(("ws_fold", id));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open,
    );
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::click());
    let open = state.is_open();
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::CollapsingHeader, true, open, label)
    });
    if resp.clicked() {
        state.toggle(ui);
    }
    let p = ui.painter();
    let ink = if resp.hovered() { t.text } else { t.text_dim };
    p.text(
        egui::pos2(rect.left() + 5.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        if open {
            egui_phosphor::regular::CARET_DOWN
        } else {
            egui_phosphor::regular::CARET_RIGHT
        },
        FontId::proportional(10.0),
        ink,
    );
    let galley = p.layout_no_wrap(label.to_uppercase(), FontId::proportional(10.5), ink);
    let x = rect.left() + 16.0;
    let gx = x + galley.size().x + 8.0;
    p.galley(
        egui::pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
    let mut right = rect.right();
    if let Some(c) = count {
        let cg = p.layout_no_wrap(c.to_string(), FontId::monospace(10.5), t.text_faint);
        right -= cg.size().x + 6.0;
        p.galley(
            egui::pos2(right + 6.0, rect.center().y - cg.size().y / 2.0),
            cg,
            t.text_faint,
        );
    }
    if gx < right {
        p.line_segment(
            [
                egui::pos2(gx, rect.center().y),
                egui::pos2(right, rect.center().y),
            ],
            Stroke::new(1.0, t.line_soft),
        );
    }
    state.store(ui.ctx());
    state.show_body_unindented(ui, body).map(|r| r.inner)
}

/// One point of a [`trend_chart`]: its value and the label the hover shows for it (a time).
#[derive(Clone, Debug, PartialEq)]
pub struct TrendPoint {
    pub label: String,
    pub value: f32,
}

/// The nearest point to `x` in a chart `n` points wide spread over `left..right`.
pub fn nearest_index(x: f32, left: f32, right: f32, n: usize) -> usize {
    if n < 2 || right <= left {
        return 0;
    }
    (((x - left) / (right - left)) * (n - 1) as f32)
        .round()
        .clamp(0.0, (n - 1) as f32) as usize
}

/// An interactive trend: compact (a sparkline with the latest value and its change) until
/// clicked, then expanded with gridlines, the range, and a point per sample. Hovering either
/// form marks the nearest sample and reads its label, value and change from the one before.
/// `expanded` is remembered per `id`.
pub fn trend_chart(
    ui: &mut egui::Ui,
    t: &Tokens,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    unit: &str,
    points: &[TrendPoint],
    color: Color32,
) -> Response {
    let key = ui.make_persistent_id(("ws_trend", id));
    let mut expanded = ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let h = if expanded { 132.0 } else { 44.0 };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        expanded = !expanded;
        ui.ctx().data_mut(|d| d.insert_temp(key, expanded));
    }
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3.0, t.field);
    if resp.hovered() {
        p.rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0, t.line),
            egui::StrokeKind::Inside,
        );
    }
    let last = points.last();
    let head = match (last, points.len().checked_sub(2).map(|i| &points[i])) {
        (Some(l), Some(prev)) => {
            let d = l.value - prev.value;
            let arrow = if d > 0.0 {
                "\u{25b2}"
            } else if d < 0.0 {
                "\u{25bc}"
            } else {
                "="
            };
            format!("{:.1} {unit}  {arrow}{:.1}", l.value, d.abs())
        }
        (Some(l), None) => format!("{:.1} {unit}", l.value),
        _ => "\u{2014}".into(),
    };
    p.text(
        rect.left_top() + egui::vec2(6.0, 3.0),
        egui::Align2::LEFT_TOP,
        title,
        FontId::proportional(10.5),
        t.text_dim,
    );
    p.text(
        rect.right_top() + egui::vec2(-6.0, 3.0),
        egui::Align2::RIGHT_TOP,
        head,
        FontId::monospace(10.5),
        t.text,
    );
    if points.len() < 2 {
        p.text(
            rect.center() + egui::vec2(0.0, 6.0),
            egui::Align2::CENTER_CENTER,
            "needs two volumes",
            FontId::proportional(10.0),
            t.text_faint,
        );
        return resp.named_toggle_info(title, expanded);
    }
    let plot = Rect::from_min_max(
        rect.left_top()
            + egui::vec2(
                if expanded { 34.0 } else { 6.0 },
                if expanded { 26.0 } else { 18.0 },
            ),
        rect.right_bottom() - egui::vec2(6.0, if expanded { 16.0 } else { 5.0 }),
    );
    let (lo, hi) = points.iter().fold((f32::MAX, f32::MIN), |(lo, hi), q| {
        (lo.min(q.value), hi.max(q.value))
    });
    let (lo, hi) = if hi > lo {
        (lo, hi)
    } else {
        (lo - 1.0, hi + 1.0)
    };
    let n = points.len();
    let at = |i: usize, v: f32| {
        egui::pos2(
            plot.left() + plot.width() * i as f32 / (n - 1) as f32,
            plot.bottom() - plot.height() * (v - lo) / (hi - lo),
        )
    };
    if expanded {
        for k in 0..=3 {
            let v = lo + (hi - lo) * k as f32 / 3.0;
            let y = plot.bottom() - plot.height() * k as f32 / 3.0;
            p.line_segment(
                [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
                Stroke::new(1.0, t.line_soft),
            );
            p.text(
                egui::pos2(plot.left() - 4.0, y),
                egui::Align2::RIGHT_CENTER,
                format!("{v:.0}"),
                FontId::monospace(9.5),
                t.text_faint,
            );
        }
        for (i, label) in [(0, &points[0].label), (n - 1, &points[n - 1].label)] {
            p.text(
                egui::pos2(at(i, lo).x, rect.bottom() - 2.0),
                if i == 0 {
                    egui::Align2::LEFT_BOTTOM
                } else {
                    egui::Align2::RIGHT_BOTTOM
                },
                label,
                FontId::monospace(9.5),
                t.text_faint,
            );
        }
    }
    let line: Vec<egui::Pos2> = points
        .iter()
        .enumerate()
        .map(|(i, q)| at(i, q.value))
        .collect();
    p.add(egui::Shape::line(line.clone(), Stroke::new(1.6, color)));
    if expanded {
        for q in &line {
            p.circle_filled(*q, 2.2, color);
        }
    }
    let mut resp = resp;
    if let Some(pos) = resp.hover_pos() {
        let i = nearest_index(pos.x, plot.left(), plot.right(), n);
        let q = line[i];
        p.line_segment(
            [egui::pos2(q.x, plot.top()), egui::pos2(q.x, plot.bottom())],
            Stroke::new(1.0, t.text_faint),
        );
        p.circle_filled(q, 3.5, Color32::WHITE);
        let d = if i > 0 {
            format!(
                " ({:+.1} from the scan before)",
                points[i].value - points[i - 1].value
            )
        } else {
            String::new()
        };
        resp = resp.on_hover_text(format!(
            "{}: {:.1} {unit}{d}\n{}",
            points[i].label,
            points[i].value,
            if expanded {
                "Click to fold"
            } else {
                "Click to expand"
            }
        ));
    }
    resp.named_toggle_info(title, expanded)
}

/// One line of a [`series_chart`]: its name (for the hover), colour, and `(x, value)` points in
/// ascending x — x is seconds (a Unix time), so lines sampled at different scans still line up.
pub struct Series<'a> {
    pub name: &'a str,
    pub color: Color32,
    pub points: &'a [(f64, f32)],
}

/// The index of the point in `points` (ascending x) nearest to `x`.
pub fn nearest_by_x(points: &[(f64, f32)], x: f64) -> Option<usize> {
    if points.is_empty() {
        return None;
    }
    let i = points.partition_point(|p| p.0 < x);
    Some(match i {
        0 => 0,
        i if i >= points.len() => points.len() - 1,
        i if (points[i].0 - x) < (x - points[i - 1].0) => i,
        i => i - 1,
    })
}

/// A trend over time with one or more lines: a compact sparkline (latest value and its change
/// for one line, how many lines for several) until clicked, then expanded with gridlines, the
/// time range and a point per sample. Hovering marks the pointer's time and reads each line's
/// nearest sample and its change from the one before; `fmt_x` writes a time. Expansion is
/// remembered per `id`.
pub fn series_chart(
    ui: &mut egui::Ui,
    t: &Tokens,
    id: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    unit: &str,
    series: &[Series<'_>],
    fmt_x: &dyn Fn(f64) -> String,
) -> Response {
    let key = ui.make_persistent_id(("ws_series", id));
    let mut expanded = ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let h = if expanded { 150.0 } else { 48.0 };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        expanded = !expanded;
        ui.ctx().data_mut(|d| d.insert_temp(key, expanded));
    }
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3.0, t.field);
    if resp.hovered() {
        p.rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0, t.line),
            egui::StrokeKind::Inside,
        );
    }
    let lines: Vec<&Series> = series.iter().filter(|s| !s.points.is_empty()).collect();
    let head = match lines.as_slice() {
        [one] => {
            let n = one.points.len();
            let last = one.points[n - 1].1;
            // A ratio, such as correlation, moves in the second place.
            let places = if unit.is_empty() && last.abs() <= 1.5 { 2 } else { 1 };
            match n.checked_sub(2).map(|i| one.points[i].1) {
                Some(prev) => {
                    let d = last - prev;
                    let arrow = if d > 0.0 {
                        "\u{25b2}"
                    } else if d < 0.0 {
                        "\u{25bc}"
                    } else {
                        "="
                    };
                    format!("{last:.places$} {unit}  {arrow}{:.places$}", d.abs())
                }
                None => format!("{last:.places$} {unit}"),
            }
        }
        [] => "\u{2014}".into(),
        many => format!("{} lines \u{b7} {unit}", many.len()),
    };
    p.text(
        rect.left_top() + egui::vec2(6.0, 3.0),
        egui::Align2::LEFT_TOP,
        title,
        FontId::proportional(10.5),
        t.text_dim,
    );
    p.text(
        rect.right_top() + egui::vec2(-6.0, 3.0),
        egui::Align2::RIGHT_TOP,
        head,
        FontId::monospace(10.5),
        t.text,
    );
    let total: usize = lines.iter().map(|s| s.points.len()).sum();
    let (x0, x1) = lines
        .iter()
        .flat_map(|s| s.points.iter())
        .fold((f64::MAX, f64::MIN), |(a, b), q| (a.min(q.0), b.max(q.0)));
    if total < 2 || x1 <= x0 {
        p.text(
            rect.center() + egui::vec2(0.0, 6.0),
            egui::Align2::CENTER_CENTER,
            "needs two scans",
            FontId::proportional(10.0),
            t.text_faint,
        );
        return resp.named_toggle_info(title, expanded);
    }
    let (lo, hi) = lines
        .iter()
        .flat_map(|s| s.points.iter())
        .fold((f32::MAX, f32::MIN), |(a, b), q| (a.min(q.1), b.max(q.1)));
    let (lo, hi) = if hi > lo {
        (lo, hi)
    } else {
        (lo - 1.0, hi + 1.0)
    };
    let plot = Rect::from_min_max(
        rect.left_top()
            + egui::vec2(
                if expanded { 34.0 } else { 6.0 },
                if expanded { 26.0 } else { 18.0 },
            ),
        rect.right_bottom() - egui::vec2(6.0, if expanded { 16.0 } else { 5.0 }),
    );
    let at = |x: f64, v: f32| {
        egui::pos2(
            plot.left() + plot.width() * ((x - x0) / (x1 - x0)) as f32,
            plot.bottom() - plot.height() * (v - lo) / (hi - lo),
        )
    };
    if expanded {
        for k in 0..=3 {
            let v = lo + (hi - lo) * k as f32 / 3.0;
            let y = plot.bottom() - plot.height() * k as f32 / 3.0;
            p.line_segment(
                [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
                Stroke::new(1.0, t.line_soft),
            );
            p.text(
                egui::pos2(plot.left() - 4.0, y),
                egui::Align2::RIGHT_CENTER,
                format!("{v:.0}"),
                FontId::monospace(9.5),
                t.text_faint,
            );
        }
        for (x, align) in [
            (x0, egui::Align2::LEFT_BOTTOM),
            (x1, egui::Align2::RIGHT_BOTTOM),
        ] {
            p.text(
                egui::pos2(at(x, lo).x, rect.bottom() - 2.0),
                align,
                fmt_x(x),
                FontId::monospace(9.5),
                t.text_faint,
            );
        }
    }
    for s in &lines {
        let pts: Vec<egui::Pos2> = s.points.iter().map(|q| at(q.0, q.1)).collect();
        if pts.len() == 1 {
            p.circle_filled(pts[0], 2.5, s.color);
        } else {
            p.add(egui::Shape::line(pts.clone(), Stroke::new(1.6, s.color)));
        }
        if expanded {
            for q in &pts {
                p.circle_filled(*q, 2.0, s.color);
            }
        }
    }
    let mut resp = resp;
    if let Some(pos) = resp.hover_pos() {
        let x = x0 + (x1 - x0) * ((pos.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64;
        let xp = at(x, lo).x;
        p.line_segment(
            [egui::pos2(xp, plot.top()), egui::pos2(xp, plot.bottom())],
            Stroke::new(1.0, t.text_faint),
        );
        let mut text = fmt_x(x);
        for s in &lines {
            let Some(i) = nearest_by_x(s.points, x) else {
                continue;
            };
            let (qx, qv) = s.points[i];
            p.circle_filled(at(qx, qv), 3.5, Color32::WHITE);
            p.circle_filled(at(qx, qv), 2.5, s.color);
            let d = if i > 0 {
                format!(" ({:+.1})", qv - s.points[i - 1].1)
            } else {
                String::new()
            };
            let name = if lines.len() > 1 {
                format!("{}: ", s.name)
            } else {
                String::new()
            };
            text.push_str(&format!("\n{name}{qv:.1} {unit}{d} at {}", fmt_x(qx)));
        }
        text.push_str(if expanded {
            "\nClick to fold"
        } else {
            "\nClick to expand"
        });
        resp = resp.on_hover_text(text);
    }
    resp.named_toggle_info(title, expanded)
}

trait ToggleInfo {
    fn named_toggle_info(self, name: &str, on: bool) -> Response;
}
impl ToggleInfo for Response {
    fn named_toggle_info(self, name: &str, on: bool) -> Response {
        self.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, name));
        self
    }
}

/// A row of small pill choices that wraps to the width (moment pickers, quick pairs); returns
/// the one clicked. `selected` None highlights none.
pub fn chips(
    ui: &mut egui::Ui,
    t: &Tokens,
    labels: &[&str],
    selected: Option<usize>,
) -> Option<usize> {
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        let font = FontId::proportional(11.5);
        for (i, label) in labels.iter().enumerate() {
            let galley = ui
                .painter()
                .layout_no_wrap(label.to_string(), font.clone(), t.text);
            let (rect, resp) =
                ui.allocate_exact_size(egui::vec2(galley.size().x + 14.0, 20.0), Sense::click());
            let on = selected == Some(i);
            let fill = if on {
                t.accent_soft()
            } else if resp.hovered() {
                t.field_hi
            } else {
                t.field
            };
            ui.painter().rect(
                rect,
                10.0,
                fill,
                Stroke::new(1.0, if on { t.accent } else { t.line_soft }),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                *label,
                font.clone(),
                if on {
                    t.accent
                } else if resp.hovered() {
                    t.text
                } else {
                    t.text_dim
                },
            );
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, *label)
            });
            if resp.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// A small pill: a dot and a word ("● Live").
pub fn badge(ui: &mut egui::Ui, t: &Tokens, label: &str, color: Color32) -> Response {
    let font = FontId::proportional(11.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), t.text);
    let size = egui::vec2(galley.size().x + 22.0, 18.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let [r, g, b, _] = color.to_array();
    ui.painter()
        .rect_filled(rect, 9.0, Color32::from_rgba_unmultiplied(r, g, b, 30));
    ui.painter()
        .circle_filled(egui::pos2(rect.left() + 9.0, rect.center().y), 3.5, color);
    ui.painter().text(
        egui::pos2(rect.left() + 16.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    resp
}

/// A status dot of radius `r`, vertically centred in a control-height slot.
pub fn status_dot(ui: &mut egui::Ui, color: Color32, r: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(r * 2.0 + 4.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), r, color);
}

/// A vertical hairline between control groups in a horizontal row.
pub fn divider(ui: &mut egui::Ui, t: &Tokens, height: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, height), Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(rect.center().x, rect.top() + 4.0),
            egui::pos2(rect.center().x, rect.bottom() - 4.0),
        ],
        Stroke::new(1.0, t.line),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run `f` for three frames of a 900 x 600 screen and return every string drawn in the last.
    fn texts(f: impl Fn(&mut egui::Ui)) -> Vec<String> {
        let ctx = egui::Context::default();
        let mut out = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                ..Default::default()
            };
            let o = ctx.run_ui(input, |ui| f(ui));
            out = o
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                    _ => None,
                })
                .collect();
        }
        out
    }

    fn t() -> Tokens {
        Tokens::new(rgb(0x2F81F7))
    }

    #[test]
    fn components_draw_their_labels() {
        let got = texts(|ui| {
            let t = t();
            window_header(
                ui,
                &t,
                egui_phosphor::regular::STACK,
                "Layers",
                Some(crate::workspace::Place::Left),
                Some(false),
            );
            tab(ui, &t, "Radar", true, APP_BAR_H);
            icon_button(ui, &t, egui_phosphor::regular::GEAR, "Settings", false);
            segmented(ui, &t, &["2D", "3D", "Volume"], 0);
            let mut on = true;
            check(ui, &t, &mut on, "Warnings");
            kv(ui, &t, "Site:", "KTLX", None);
            kv_text(ui, &t, "City:", "Oklahoma City");
            badge(ui, &t, "Live", t.live);
        });
        for want in [
            "Layers", "Radar", "Settings", "2D", "3D", "Volume", "Warnings", "Site:", "KTLX",
            "Live",
        ] {
            assert!(
                got.iter().any(|s| s.contains(want)),
                "{want} missing: {got:?}"
            );
        }
    }

    #[test]
    fn chips_draw_every_choice() {
        let got = texts(|ui| {
            let t = t();
            assert_eq!(chips(ui, &t, &["REF", "ZDR", "CC"], Some(1)), None);
        });
        for l in ["REF", "ZDR", "CC"] {
            assert!(got.iter().any(|s| s == l), "{got:?}");
        }
    }

    #[test]
    fn a_series_reads_the_sample_nearest_in_time() {
        let pts = [(0.0, 1.0), (300.0, 2.0), (900.0, 3.0)];
        assert_eq!(nearest_by_x(&pts, -50.0), Some(0));
        assert_eq!(nearest_by_x(&pts, 140.0), Some(0));
        assert_eq!(nearest_by_x(&pts, 160.0), Some(1));
        assert_eq!(nearest_by_x(&pts, 700.0), Some(2));
        assert_eq!(nearest_by_x(&pts, 5000.0), Some(2));
        assert_eq!(nearest_by_x(&[], 1.0), None);
    }

    #[test]
    fn a_series_chart_heads_one_line_with_its_change_and_several_with_a_count() {
        let a = [(0.0, 50.0), (300.0, 55.0)];
        let b = [(100.0, 40.0), (400.0, 42.0)];
        let got = texts(|ui| {
            let t = t();
            let one = [Series {
                name: "B2",
                color: t.accent,
                points: &a,
            }];
            series_chart(ui, &t, "one", "Peak", "dBZ", &one, &|x| format!("{x}"));
            let two = [
                Series {
                    name: "B2",
                    color: t.accent,
                    points: &a,
                },
                Series {
                    name: "S6",
                    color: t.warn,
                    points: &b,
                },
            ];
            series_chart(ui, &t, "two", "Peak", "dBZ", &two, &|x| format!("{x}"));
        });
        assert!(
            got.iter()
                .any(|s| s.starts_with("55.0 dBZ") && s.contains("5.0")),
            "{got:?}"
        );
        assert!(got.iter().any(|s| s.starts_with("2 lines")), "{got:?}");
    }

    #[test]
    fn a_chart_reads_the_nearest_sample() {
        assert_eq!(nearest_index(0.0, 0.0, 100.0, 5), 0);
        assert_eq!(nearest_index(49.0, 0.0, 100.0, 5), 2);
        assert_eq!(nearest_index(500.0, 0.0, 100.0, 5), 4);
        assert_eq!(nearest_index(10.0, 0.0, 100.0, 1), 0);
    }

    #[test]
    fn a_folded_section_hides_its_body_and_a_chart_draws_its_latest_change() {
        let got = texts(|ui| {
            let t = t();
            fold_section(ui, &t, "a", "Core", Some("3"), true, |ui| {
                ui.label("inside");
            });
            fold_section(ui, &t, "b", "Hidden", None, false, |ui| {
                ui.label("never drawn");
            });
            let pts: Vec<TrendPoint> = [50.0, 55.0, 52.0]
                .iter()
                .enumerate()
                .map(|(i, v)| TrendPoint {
                    label: format!("{i}"),
                    value: *v,
                })
                .collect();
            trend_chart(ui, &t, "dbz", "Reflectivity", "dBZ", &pts, t.accent);
        });
        assert!(got.iter().any(|s| s == "CORE") && got.iter().any(|s| s == "inside"));
        assert!(!got.iter().any(|s| s == "never drawn"));
        assert!(
            got.iter()
                .any(|s| s.starts_with("52.0 dBZ") && s.contains("3.0")),
            "{got:?}"
        );
    }

    #[test]
    fn a_crowded_tab_group_keeps_the_front_title_and_shrinks_the_rest() {
        assert_eq!(tab_widths(&[80.0, 90.0], 1, 200.0), [80.0, 90.0]);
        assert_eq!(
            tab_widths(&[80.0, 90.0, 100.0], 1, 200.0),
            [32.0, 90.0, 32.0]
        );
        // A front title too long for what the glyphs leave is held to that, never past `avail`.
        let w = tab_widths(&[80.0, 80.0, 80.0, 80.0, 80.0, 220.0], 5, 330.0);
        assert_eq!(w, [32.0, 32.0, 32.0, 32.0, 32.0, 170.0]);
        assert!(w.iter().sum::<f32>() <= 330.0);
    }

    #[test]
    fn a_header_given_tabs_draws_every_title_once() {
        let got = texts(|ui| {
            set_header_tabs(
                ui.ctx(),
                Some(HeaderTabs {
                    tabs: vec![
                        HeaderTab {
                            glyph: egui_phosphor::regular::INFO,
                            title: "Inspector",
                            dot: None,
                        },
                        HeaderTab {
                            glyph: egui_phosphor::regular::WARNING,
                            title: "Alerts",
                            dot: None,
                        },
                    ],
                    front: 1,
                }),
            );
            window_header(
                ui,
                &t(),
                egui_phosphor::regular::WARNING,
                "Alerts (6)",
                Some(crate::workspace::Place::Right),
                None,
            );
            // The tabs were for that header alone: the next one is a plain title again.
            window_header(
                ui,
                &t(),
                egui_phosphor::regular::GEAR,
                "Preferences",
                None,
                None,
            );
        });
        for want in ["Inspector", "Alerts (6)", "Preferences"] {
            assert_eq!(
                got.iter().filter(|s| s.as_str() == want).count(),
                1,
                "{want}: {got:?}"
            );
        }
        assert!(
            !got.iter().any(|s| s == "Alerts"),
            "the front tab shows its live title"
        );
    }

    #[test]
    fn a_fader_never_leaves_its_range() {
        let ctx = egui::Context::default();
        let mut v = 1.4_f32;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            fader(ui, &t(), &mut v, 0.05, 90.0, "Opacity");
        });
        assert_eq!(v, 1.0);
        v = -3.0;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            fader(ui, &t(), &mut v, 0.05, 90.0, "Opacity");
        });
        assert_eq!(
            v, 0.05,
            "an invisible layer is a removed one, not a faded one"
        );
    }

    /// Property rows fill a narrow column without running past it: the 3D view's rows had pushed
    /// its docked column into scrolling sideways.
    #[test]
    fn property_rows_stay_inside_their_column() {
        let ctx = egui::Context::default();
        let column = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(240.0, 600.0));
        let mut widest = 0.0_f32;
        let mut v = 0.72_f32;
        let mut on = false;
        let _ = ctx.run_ui(egui::RawInput::default(), |root| {
            let t = t();
            let mut ui = root.new_child(egui::UiBuilder::new().max_rect(column));
            style_scope(&mut ui, &t);
            let rows = [
                prop_slider(&mut ui, &t, "Opacity", egui::Slider::new(&mut v, 0.1..=1.0)).rect,
                prop_toggle(&mut ui, &t, &mut on, "CC anomaly", |ui| {
                    ui.spacing_mut().slider_width = prop_slider_width(ui, 0.0);
                    crate::theme::slider(ui, egui::Slider::new(&mut v, 0.0..=1.0));
                })
                .rect,
            ];
            segmented_full(
                &mut ui,
                &t,
                &[
                    Segment::new("Observed"),
                    Segment::new("Volume"),
                    Segment::new("User"),
                ],
                Some(0),
                true,
            );
            widest = rows
                .iter()
                .map(|r| r.right())
                .fold(ui.min_rect().right(), f32::max);
        });
        assert!(
            widest <= column.right() + 0.5,
            "{widest} > {}",
            column.right()
        );
    }

    #[test]
    fn a_disabled_segment_does_not_click() {
        let ctx = egui::Context::default();
        let segs = [
            Segment::new("Observed"),
            Segment {
                label: "Volume",
                enabled: false,
                hover: "",
            },
        ];
        let at = egui::pos2(175.0, 16.0);
        let mut got = Vec::new();
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        ] {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                ui.set_width(200.0);
                got.push(segmented_full(ui, &t(), &segs, Some(0), true));
            });
        }
        assert_eq!(got, [None, None, None], "the greyed half clicked");
    }

    #[test]
    fn the_accent_wash_is_the_accent_translucent() {
        let t = t();
        let [r, g, b, a] = t.accent_soft().to_array();
        assert!(a > 0 && a < 255, "{a}");
        // Premultiplied, so each channel is at most the accent's own.
        let [ar, ag, ab, _] = t.accent.to_array();
        assert!(r <= ar && g <= ag && b <= ab);
        assert_ne!(
            t.panel, t.panel_hi,
            "a header must stand apart from its body"
        );
    }

    /// Draw a header docked right for a few frames while the pointer presses on it at `from` and
    /// moves to each of `path`; what the header said on each frame.
    fn drag_header(
        place: crate::workspace::Place,
        from: egui::Pos2,
        path: &[egui::Pos2],
    ) -> Vec<HeaderAction> {
        let ctx = egui::Context::default();
        let t = Tokens::new(Color32::from_rgb(70, 130, 230));
        let mut out = Vec::new();
        let mut events: Vec<Vec<egui::Event>> = vec![
            vec![egui::Event::PointerMoved(from)],
            vec![egui::Event::PointerButton {
                pos: from,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
        ];
        for p in path {
            events.push(vec![egui::Event::PointerMoved(*p)]);
        }
        for (i, ev) in events.into_iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 300.0),
                )),
                events: ev,
                time: Some(i as f64 * 0.05),
                ..Default::default()
            };
            let mut a = HeaderAction::None;
            let _ = ctx.run_ui(input, |ui| {
                a = window_header(ui, &t, "i", "Inspector", Some(place), None);
            });
            out.push(a);
        }
        out
    }

    #[test]
    fn a_docked_header_dragged_far_enough_tears_off() {
        use crate::workspace::Place;
        let from = egui::pos2(60.0, 10.0);
        let path = [
            egui::pos2(64.0, 14.0),
            egui::pos2(80.0, 40.0),
            egui::pos2(120.0, 90.0),
        ];
        let said = drag_header(Place::Right, from, &path);
        // A few points of wobble is still a click; past the threshold it tears off, under the
        // pointer.
        assert_eq!(said[2], HeaderAction::None, "{said:?}");
        assert!(
            said.iter()
                .any(|a| matches!(a, HeaderAction::TearOff(None, p) if p.y > 30.0)),
            "{said:?}"
        );
        // A floating window's header leaves the drag to the window: it never tears off.
        let floating = drag_header(Place::Float, from, &path);
        assert!(
            floating.iter().all(|a| *a == HeaderAction::None),
            "{floating:?}"
        );
    }
}

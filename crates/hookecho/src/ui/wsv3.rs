//! WSV3-style desktop chrome primitives.
//!
//! The look this reproduces: a docked ribbon of labelled control groups on a flat Dear ImGui
//! menu-bar fill, compact square buttons for the mode switches, faint hairline dividers between
//! groups, a docked horizontal colour scale directly under the ribbon,
//! and a thin status bar along the bottom edge. It is the opposite trade from the minimal
//! chrome — the map gives back a strip of height in exchange for every control being visible at
//! once.
//!
//! Everything here is a free function: no `self`, no app state. `app/chrome/ribbon.rs` composes
//! these into the actual ribbon and wires them to `PaletteAction`s.

use crate::colormap::ColorTable;
use egui::{
    pos2, vec2, Align2, Color32, FontId, Mesh, Rect, Response, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui,
};

/// Group-header text: a letter-spaced light blue-grey, drawn small.
pub const HEADER: Color32 = Color32::from_rgb(0xa9, 0xb4, 0xcc);
/// Body text on the ribbon.
pub const INK: Color32 = Color32::from_rgb(0xd6, 0xdc, 0xe8);
/// Unselected pill fill.
pub const PILL_BG: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x28);
/// Status bar.
pub const STATUS_BG: Color32 = Color32::from_rgb(0x09, 0x0a, 0x0d);
pub const STATUS_FG: Color32 = Color32::from_rgb(0x86, 0x8c, 0x9a);

/// Ribbon control-row height (the gradient band).
pub const RIBBON_H: f32 = 130.0;
/// Docked colour scale height, drawn immediately below the ribbon.
pub const COLORBAR_H: f32 = 32.0;
/// Bottom status bar height.
pub const STATUS_H: f32 = 22.0;
/// Right-edge keep-out for the window min/max/close buttons in this layout (they anchor 70 px in
/// from the edge and are ~100 px wide).
pub const WINDOW_BTN_KEEPOUT: f32 = 178.0;

/// Flat ribbon fill (`ImGuiCol_MenuBarBg`, `(0.14, 0.14, 0.14, 1.00)`): Dear ImGui's style never
/// uses a gradient anywhere — flat fills only.
const IMGUI_RIBBON_BG: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);

/// Paint the ribbon's background across `rect`: Dear ImGui's flat menu-bar fill
/// (`ImGuiCol_MenuBarBg`) and a hard hairline along its bottom edge. ImGui fills are flat, so
/// there is no gradient.
pub fn ribbon_gradient(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(rect, 0.0, IMGUI_RIBBON_BG);
    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, Color32::from_black_alpha(170)),
    );
}

/// Text to put on `fill`: near-black or white, whichever reads better against it.
fn ink_on(fill: Color32) -> Color32 {
    let c = egui::Rgba::from(fill);
    let l = 0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b();
    // Where the WCAG contrast of black and of white on `fill` are equal.
    if l > 0.179 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// The ring around the control the keyboard is on.
fn focus_ring(ui: &Ui, rect: Rect, resp: &Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(1.0),
            0.0,
            Stroke::new(2.0, Color32::WHITE),
            StrokeKind::Outside,
        );
    }
}

/// A glossy stadium pill. `selected` fills it with the accent; otherwise it is a dark chip with a
/// hairline ring. The returned [`Response`] senses clicks.
pub fn pill(ui: &mut Ui, label: &str, selected: bool, accent: Color32) -> Response {
    pill_sized(ui, label, selected, accent, 0.0)
}

/// [`pill`] with a minimum width (so a row of related buttons lines up): a flat, square-cornered
/// button sized to ImGui's own tight `FramePadding` — no gloss, no rounding, no border on an
/// idle/hovered frame, sized close to its label.
pub fn pill_sized(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    accent: Color32,
    min_w: f32,
) -> Response {
    let font = FontId::proportional(13.0);
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x;
    // ImGui's FramePadding is (4, 3): 4 px either side of the label, a ~19 px frame height for a
    // 13 px line.
    let w = (text_w + 8.0).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 19.0), Sense::click());
    let base = if selected {
        accent
    } else if resp.hovered() {
        ui.visuals().widgets.hovered.bg_fill
    } else {
        ui.visuals().widgets.inactive.bg_fill
    };
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), selected, label)
    });
    let p = ui.painter();
    p.rect_filled(rect, 0.0, base);
    let text_col = if selected {
        ink_on(accent)
    } else {
        ui.visuals().text_color()
    };
    p.text(rect.center(), Align2::CENTER_CENTER, label, font, text_col);
    focus_ring(ui, rect, &resp);
    resp
}

/// The small uppercase label that titles a ribbon group.
pub fn group_label(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .size(10.0)
            .color(HEADER)
            .strong(),
    );
    ui.add_space(2.0);
}

/// A full-height faint vertical divider between two ribbon groups.
pub fn vsep(ui: &mut Ui) {
    ui.add_space(7.0);
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, RIBBON_H - 14.0), Sense::hover());
    let x = rect.center().x;
    let p = ui.painter();
    let yr = egui::Rangef::new(rect.top() + 6.0, rect.bottom() - 6.0);
    p.vline(
        x - 0.5,
        yr,
        Stroke::new(1.0, Color32::from_black_alpha(150)),
    );
    p.vline(x + 0.5, yr, Stroke::new(1.0, Color32::from_white_alpha(12)));
    ui.add_space(7.0);
}

/// A compact toggle used for the checkbox-style options in the ribbon (Smoothing, Map legend…).
/// Returns `true` on the frame it is clicked.
///
/// Dear ImGui's checkbox: the box stays one flat, square, `FrameBg`-colored frame whether checked
/// or not, and a `CheckMark`-colored glyph is drawn inside it when on.
pub fn check(ui: &mut Ui, label: &str, on: &mut bool) -> bool {
    let font = FontId::proportional(12.0);
    let tw = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x;
    let (rect, resp) = ui.allocate_exact_size(vec2(tw + 20.0, 18.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, label)
    });
    let p = ui.painter();
    let box_r = Rect::from_center_size(pos2(rect.left() + 7.0, rect.center().y), vec2(12.0, 12.0));
    let accent = ui.visuals().hyperlink_color;
    p.rect_filled(box_r, 0.0, ui.visuals().widgets.inactive.bg_fill);
    p.rect_stroke(
        box_r,
        0.0,
        Stroke::new(1.0, Color32::from_white_alpha(60)),
        StrokeKind::Inside,
    );
    if *on {
        p.text(
            box_r.center(),
            Align2::CENTER_CENTER,
            egui_phosphor::regular::CHECK,
            FontId::proportional(11.0),
            accent,
        );
    }
    p.text(
        pos2(rect.left() + 17.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        ui.visuals().text_color(),
    );
    focus_ring(ui, rect, &resp);
    resp.clicked()
}

/// The colour bar's own strip inside the docked scale's `rect`, and the value range it spans
/// (the table's first to last stop), shared by the drawing and by the pointer.
fn colorbar_geometry(rect: Rect, table: &ColorTable) -> Option<(Rect, f32, f32)> {
    let (vmin, vmax) = match (table.stops.first(), table.stops.last()) {
        (Some(a), Some(b)) if b.value > a.value => (a.value, b.value),
        _ => return None,
    };
    let bar = Rect::from_min_max(
        pos2(rect.left() + 6.0, rect.top() + 3.0),
        pos2(rect.right() - 6.0, rect.top() + 14.0),
    );
    Some((bar, vmin, vmax))
}

/// The value (the table's internal units) under screen x on the docked colour scale.
pub fn colorbar_value_at(rect: Rect, table: &ColorTable, x: f32) -> Option<f32> {
    let (bar, vmin, vmax) = colorbar_geometry(rect, table)?;
    let t = ((x - bar.left()) / bar.width().max(1.0)).clamp(0.0, 1.0);
    Some(vmin + t * (vmax - vmin))
}

/// Outline the band `lo..=hi` on the docked colour scale: the range flashing on the map.
pub fn colorbar_band(painter: &egui::Painter, rect: Rect, table: &ColorTable, lo: f32, hi: f32) {
    let Some((bar, vmin, vmax)) = colorbar_geometry(rect, table) else {
        return;
    };
    let span = (vmax - vmin).max(f32::EPSILON);
    let x_of = |v: f32| bar.left() + ((v - vmin) / span).clamp(0.0, 1.0) * bar.width();
    let band = Rect::from_min_max(
        pos2(x_of(lo.min(hi)), bar.top() - 2.0),
        pos2(
            x_of(lo.max(hi)).max(x_of(lo.min(hi)) + 2.0),
            bar.bottom() + 2.0,
        ),
    );
    painter.rect_stroke(
        band,
        1.0,
        Stroke::new(2.0, Color32::WHITE),
        StrokeKind::Outside,
    );
}

/// The docked horizontal colour scale under the ribbon. Mirrors [`crate::ui::legend::draw_vertical`]
/// — same [`ColorTable`], so the bar and the radar LUT never diverge — but laid out left→right with
/// tick labels riding under the bar.
pub fn colorbar(
    painter: &egui::Painter,
    rect: Rect,
    table: &ColorTable,
    disp_factor: f32,
    disp_label: &str,
) {
    painter.rect_filled(rect, 0.0, Color32::from_rgb(0x05, 0x05, 0x07));
    let Some((bar, vmin, vmax)) = colorbar_geometry(rect, table) else {
        return;
    };
    let span = (vmax - vmin).max(f32::EPSILON);
    let x_of = |v: f32| bar.left() + ((v - vmin) / span).clamp(0.0, 1.0) * bar.width();
    let col = |c: [u8; 4]| Color32::from_rgb(c[0], c[1], c[2]);

    let mut mesh = Mesh::default();
    let mut quad = |x0: f32, x1: f32, c0: Color32, c1: Color32| {
        if x1 <= x0 {
            return;
        }
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(pos2(x0, bar.top()), c0);
        mesh.colored_vertex(pos2(x1, bar.top()), c1);
        mesh.colored_vertex(pos2(x1, bar.bottom()), c1);
        mesh.colored_vertex(pos2(x0, bar.bottom()), c0);
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    };
    for (i, s) in table.stops.iter().enumerate() {
        let x0 = x_of(s.value);
        match table.stops.get(i + 1) {
            Some(n) => {
                let x1 = x_of(n.value);
                if s.solid {
                    quad(x0, x1, col(s.rgba), col(s.rgba));
                } else {
                    quad(x0, x1, col(s.rgba), col(s.end.unwrap_or(n.rgba)));
                }
            }
            None => quad(x0 - 1.0, x0 + 1.0, col(s.rgba), col(s.rgba)),
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.rect_stroke(
        bar,
        0.0,
        Stroke::new(1.0, Color32::from_white_alpha(40)),
        StrokeKind::Outside,
    );

    // Ticks: the table's own Step if it declared one, else eight even divisions.
    let step = table
        .step
        .filter(|s| *s > 0.0 && (vmax - vmin) / *s <= 24.0);
    let mut ticks: Vec<f32> = Vec::new();
    match step {
        Some(st) => {
            let mut v = (vmin / st).ceil() * st;
            while v <= vmax + 1e-3 {
                ticks.push(v);
                v += st;
            }
        }
        None => {
            for k in 0..=8 {
                ticks.push(vmin + span * k as f32 / 8.0);
            }
        }
    }
    let font = FontId::proportional(9.5);
    let mut last_x = f32::NEG_INFINITY;
    for v in ticks {
        let x = x_of(v);
        if x - last_x < 34.0 {
            continue;
        }
        last_x = x;
        painter.vline(
            x,
            egui::Rangef::new(bar.bottom(), bar.bottom() + 3.0),
            Stroke::new(1.0, Color32::from_white_alpha(90)),
        );
        painter.text(
            pos2(x, bar.bottom() + 4.0),
            Align2::CENTER_TOP,
            format!("{:.0}", v * disp_factor),
            font.clone(),
            STATUS_FG,
        );
    }
    if !disp_label.is_empty() {
        painter.text(
            pos2(rect.left() + 4.0, bar.center().y),
            Align2::LEFT_CENTER,
            disp_label.trim(),
            FontId::proportional(9.0),
            Color32::from_white_alpha(150),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_on_a_selected_pill_reads_on_every_accent() {
        let lum = |c: Color32| {
            let c = egui::Rgba::from(c);
            0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
        };
        for (r, g, b) in [
            (0x42, 0x96, 0xFA), // the default
            (0xFF, 0xE0, 0x40),
            (0x20, 0x20, 0x90),
            (0xD0, 0x20, 0x20),
            (0x77, 0x77, 0x77),
        ] {
            let fill = Color32::from_rgb(r, g, b);
            let (a, b) = (lum(fill), lum(ink_on(fill)));
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(ratio >= 4.5, "{fill:?}: {ratio:.1}");
        }
    }
}

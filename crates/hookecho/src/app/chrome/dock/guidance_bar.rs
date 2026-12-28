//! What the Station timeline's slider runs over: observed scans, the gap, and the hours of the run,
//! as a band under it with the seam marked.
use super::*;
use crate::app::guidance::{span, Frame, Line};
use egui::{Color32, FontId, Rect};

const HOUR: Color32 = Color32::from_rgb(255, 170, 60);

/// Paint the band of `line` along `rect`, the slider's own; `under` is a place kept behind it.
pub(super) fn paint(
    ui: &egui::Ui,
    t: &ws::Tokens,
    line: &Line,
    rect: Rect,
    under: egui::layers::ShapeIdx,
    tz: Option<wxdata::tz::Tz>,
) {
    let n = line.frames.len();
    if n < 2 {
        return;
    }
    // Where the slider's handle can go.
    let ends = rect
        .x_range()
        .shrink(ui.spacing().interact_size.y.min(rect.height()) / 2.5);
    let pitch = ends.span() / (n - 1) as f32;
    let x = |i: usize| ends.min + pitch * i as f32;
    let (top, bottom) = (rect.bottom() - 8.0, rect.bottom() - 3.0);
    let mut shapes = Vec::new();
    let wide = (pitch - 1.0).clamp(1.0, 14.0);
    for (i, f) in line.frames.iter().enumerate() {
        let cell = Rect::from_x_y_ranges(x(i) - wide / 2.0..=x(i) + wide / 2.0, top..=bottom);
        match f {
            Frame::Scan { .. } => shapes.push(egui::Shape::rect_filled(cell, 0.0, t.live)),
            Frame::Hour {
                out: Some(false), ..
            } => shapes.push(egui::Shape::line_segment(
                [cell.left_center(), cell.right_center()],
                egui::Stroke::new(1.0, t.text_faint),
            )),
            Frame::Hour { .. } => shapes.push(egui::Shape::rect_filled(cell, 0.0, HOUR)),
            Frame::Gap { .. } => {}
        }
    }
    if let Some(seam) = line.seam().filter(|s| *s > 0) {
        let at = x(seam) - pitch / 2.0;
        let at = if matches!(line.frames[seam - 1], Frame::Gap { .. }) {
            at - pitch / 2.0
        } else {
            at
        };
        shapes.push(egui::Shape::line_segment(
            [
                egui::pos2(at, rect.top() + 15.0),
                egui::pos2(at, rect.bottom() - 2.0),
            ],
            egui::Stroke::new(1.5, t.text),
        ));
    }
    ui.painter().set(under, egui::Shape::Vec(shapes));

    // One line of words over it: what is on the map, and how far the gap is from it.
    let font = FontId::proportional(11.0);
    let (color, words) = match line.frames[line.at] {
        f @ Frame::Hour { .. } => (HOUR, line.label(f, tz)),
        f => (t.live, line.label(f, tz)),
    };
    let gap = line.frames.iter().find_map(|f| match f {
        Frame::Gap { from, to } => Some(format!("{words} \u{b7} gap {}", span(*from, *to))),
        _ => None,
    });
    let p = ui.painter();
    let fits = |s: &str| {
        p.layout_no_wrap(s.to_string(), font.clone(), color)
            .size()
            .x
            <= rect.width() + 90.0
    };

    let words = gap.filter(|g| fits(g)).unwrap_or(words);
    // The radar's own name before the word for it, on the narrowest.
    let words = match words.strip_prefix("Observed ") {
        Some(short) if !fits(&words) => short.to_string(),
        _ => words,
    };
    p.text(
        egui::pos2(rect.left() + 2.0, rect.top() + 1.0),
        egui::Align2::LEFT_TOP,
        words,
        font,
        color,
    );
}

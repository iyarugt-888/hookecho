//! Radar swipe: two panes drawn into one rectangle with a draggable split. The pane on the left
//! is drawn left of the split and the other right of it, each through its own GPU state, so
//! any two radars, times, products or a file against live can be compared at one spot. Each
//! side keeps its own input (a gate read on the right half reads the right pane) and the two
//! cameras are kept in step, whichever side moved. The second pane's own place is left empty
//! and says where it went.
//!
//! The pairing is UI-thread state like the pane slots (`pane_layout`), not a pane setting: it
//! is undone by toggling it off, by a pane count change, or by either pane going away.

use super::*;
use std::cell::Cell;

/// Two panes sharing one rectangle: `a` left of the split, `b` right of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Swipe {
    pub a: usize,
    pub b: usize,
    /// Where the split is, as a fraction of the shared rectangle's width.
    pub fraction: f32,
}

thread_local! {
    static SWIPE: Cell<Option<Swipe>> = const { Cell::new(None) };
    /// The camera both panes were last left at; whichever pane differs from it moved.
    static CAMERA: Cell<Option<crate::render::mercator::Camera>> = const { Cell::new(None) };
}

pub(crate) fn current() -> Option<Swipe> {
    SWIPE.with(Cell::get)
}

pub(crate) fn end() {
    SWIPE.with(|s| s.set(None));
}

/// Pair the active pane with the pane in the next place, or end the pairing.
pub(crate) fn toggle(active: usize, n: usize) {
    if current().is_some() || n < 2 {
        SWIPE.with(|s| s.set(None));
        return;
    }
    let next = (pane_layout::slot_of(active, n) + 1) % n;
    let Some(b) = pane_layout::pane_in_slot(next, n).filter(|b| *b != active) else {
        return;
    };
    CAMERA.with(|c| c.set(None));
    SWIPE.with(|s| {
        s.set(Some(Swipe {
            a: active,
            b,
            fraction: 0.5,
        }))
    });
}

pub(crate) fn set_fraction(fraction: f32) {
    SWIPE.with(|s| {
        s.set(s.get().map(|w| Swipe {
            fraction: fraction.clamp(0.02, 0.98),
            ..w
        }))
    });
}

/// A swipe resolved against this frame's pane rects.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Placed {
    pub swipe: Swipe,
    /// The shared rectangle (pane `a`'s place).
    pub rect: egui::Rect,
    /// Pane `b`'s own place, left empty.
    pub vacated: egui::Rect,
}

impl Placed {
    pub(crate) fn split_x(&self) -> f32 {
        self.rect.left() + self.rect.width() * self.swipe.fraction
    }

    /// The clip a pane is drawn under: its side of the split, or `None` for a pane not in it.
    pub(crate) fn clip(&self, pane: usize) -> Option<egui::Rect> {
        let x = self.split_x();
        if pane == self.swipe.a {
            Some(egui::Rect::from_min_max(
                self.rect.min,
                egui::pos2(x, self.rect.max.y),
            ))
        } else if pane == self.swipe.b {
            Some(egui::Rect::from_min_max(
                egui::pos2(x, self.rect.min.y),
                self.rect.max,
            ))
        } else {
            None
        }
    }

    /// The rects the overlay passes (storm tracks, badges, the linked cursor) use: pane `b`'s
    /// are moved off screen, so nothing of `b` is drawn over `a`'s half or the empty place.
    pub(crate) fn overlay_rects(&self, rects: &[egui::Rect]) -> Vec<egui::Rect> {
        let mut out = rects.to_vec();
        if let Some(r) = out.get_mut(self.swipe.b) {
            *r = egui::Rect::from_min_size(egui::pos2(-1.0e5, -1.0e5), r.size());
        }
        out
    }
}

/// Resolve the swipe for this frame: drop it if its panes are gone, put pane `b` in `a`'s
/// rectangle and bring the two cameras into step (the one that moved since last frame leads).
pub(crate) fn place(views: &mut [MapView], rects: &mut [egui::Rect], solo: bool) -> Option<Placed> {
    let swipe = current()?;
    let n = views.len();
    if solo || swipe.a >= n || swipe.b >= n || swipe.a == swipe.b || rects.len() != n {
        SWIPE.with(|s| s.set(None));
        return None;
    }
    let (a, b) = (swipe.a, swipe.b);
    let last = CAMERA.with(Cell::get);
    let moved_b = last.is_some_and(|c| !spatial_groups::same_camera(views[b].camera, c))
        && last.is_some_and(|c| spatial_groups::same_camera(views[a].camera, c));
    let (from, to) = if moved_b { (b, a) } else { (a, b) };
    let camera = views[from].camera;
    let v = &mut views[to];
    if !spatial_groups::same_camera(v.camera, camera) {
        v.camera = camera;
        v.spatial_camera_snapshot = camera;
        v.shown_camera = Some(camera);
        v.flight = None;
    }
    CAMERA.with(|c| c.set(Some(camera)));
    // Two panes are the whole map: the pair takes all of it, and leaves no empty place.
    let vacated = if n == 2 {
        rects[a] = rects[a].union(rects[b]);
        egui::Rect::NOTHING
    } else {
        rects[b]
    };
    rects[b] = rects[a];
    Some(Placed {
        swipe,
        rect: rects[a],
        vacated,
    })
}

impl HookEchoApp {
    /// The split line, its handle, which pane is on which side, and the empty place. Called
    /// after both panes are drawn, so the handle is the topmost thing under the pointer.
    pub(crate) fn paint_radar_swipe(&mut self, ui: &mut egui::Ui, placed: Placed) {
        let figure = figure::is_figure_frame();
        let x = placed.split_x();
        let r = placed.rect;
        let handle_rect =
            egui::Rect::from_x_y_ranges(x - 8.0..=x + 8.0, r.top() + 28.0..=r.bottom() - 8.0);
        let response = ui.interact(
            handle_rect,
            egui::Id::new("radar-swipe-split"),
            egui::Sense::drag(),
        );
        if response.dragged() {
            if let Some(p) = response.interact_pointer_pos() {
                set_fraction((p.x - r.left()) / r.width().max(1.0));
            }
        }
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        let painter = ui.painter_at(r);
        let line = [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())];
        painter.line_segment(
            line,
            egui::Stroke::new(4.0, egui::Color32::from_black_alpha(150)),
        );
        painter.line_segment(line, egui::Stroke::new(2.0, egui::Color32::WHITE));
        if figure {
            return;
        }
        let handle = egui::pos2(x, r.center().y);
        painter.circle_filled(handle, 10.0, egui::Color32::from_black_alpha(190));
        painter.circle_stroke(handle, 10.0, egui::Stroke::new(2.0, egui::Color32::WHITE));
        painter.text(
            handle,
            egui::Align2::CENTER_CENTER,
            "↔",
            egui::FontId::proportional(14.0),
            egui::Color32::WHITE,
        );
        let s = placed.swipe;
        // Clear of a phone's header.
        let top = if crate::platform::phone_layout() {
            r.top() + 78.0
        } else {
            r.top() + 12.0
        };
        for (pane, pos, align) in [
            (s.a, egui::pos2(x - 8.0, top), egui::Align2::RIGHT_CENTER),
            (s.b, egui::pos2(x + 8.0, top), egui::Align2::LEFT_CENTER),
        ] {
            let text = self.swipe_side_label(pane);
            let room = if pane == s.a {
                x - r.left()
            } else {
                r.right() - x
            } - 20.0;
            let galley = painter.layout(
                text,
                egui::FontId::proportional(12.0),
                egui::Color32::WHITE,
                room.max(70.0),
            );
            let rect = align.anchor_size(pos, galley.size()).expand(4.0);
            painter.rect_filled(rect, 3.0, egui::Color32::from_black_alpha(170));
            painter.galley(
                rect.min + egui::vec2(4.0, 4.0),
                galley,
                egui::Color32::WHITE,
            );
        }
        if !placed.vacated.is_positive() {
            return;
        }
        let empty = ui.painter_at(placed.vacated);
        empty.rect_filled(placed.vacated, 0.0, ui.visuals().extreme_bg_color);
        empty.text(
            placed.vacated.center(),
            egui::Align2::CENTER_CENTER,
            format!(
                "Pane {} is swiped into pane {}\n(Swipe with the next pane again to end)",
                s.b + 1,
                s.a + 1
            ),
            egui::FontId::proportional(13.0),
            ui.visuals().weak_text_color(),
        );
    }

    /// "Pane 2 · KTLX 20:03:56Z · REF": which pane, what radar, when and which product.
    fn swipe_side_label(&self, pane: usize) -> String {
        if let Some((_, layer)) = self.imagery_panes().into_iter().find(|(i, _)| *i == pane) {
            return self.imagery_line(pane, layer).0;
        }
        let v = &self.views[pane];
        let mut parts = vec![format!("Pane {}", pane + 1)];
        if let Some(site) = v.site.as_deref() {
            parts.push(site.to_string());
        }
        if let Some(vol) = v.volume.as_ref() {
            parts.push(vol.time.format("%H:%M:%SZ").to_string());
        }
        parts.push(v.product_moment.short_name().to_string());
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(fraction: f32) -> Placed {
        Placed {
            swipe: Swipe {
                a: 1,
                b: 0,
                fraction,
            },
            rect: egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(400.0, 300.0)),
            vacated: egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 300.0)),
        }
    }

    #[test]
    fn each_pane_is_clipped_to_its_side_of_the_split_and_b_overlays_go_off_screen() {
        let p = placed(0.25);
        assert_eq!(p.split_x(), 200.0);
        assert_eq!(
            p.clip(1).unwrap().x_range(),
            egui::Rangef::new(100.0, 200.0)
        );
        assert_eq!(
            p.clip(0).unwrap().x_range(),
            egui::Rangef::new(200.0, 500.0)
        );
        assert!(p.clip(2).is_none());
        let rects = [p.rect, p.rect, p.vacated];
        let o = p.overlay_rects(&rects);
        assert!(o[0].right() < 0.0 && o[1] == p.rect && o[2] == p.vacated);
    }

    #[test]
    fn toggling_pairs_the_active_pane_with_the_next_place_and_the_split_stays_on_screen() {
        toggle(0, 1);
        assert_eq!(current(), None, "one pane has nothing to swipe against");
        toggle(1, 2);
        let s = current().unwrap();
        assert_eq!((s.a, s.b, s.fraction), (1, 0, 0.5));
        set_fraction(1.5);
        assert_eq!(current().unwrap().fraction, 0.98);
        toggle(1, 2);
        assert_eq!(current(), None);
    }
}

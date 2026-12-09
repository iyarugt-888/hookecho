//! A pane's own derived products: CAPPI (`cappi_pane`), rain rate (`rain_pane`), attenuation
//! correction (`attn_pane`) and dual-PRF velocity correction (`dprf_pane`). A pane shows at
//! most one at a time, in place of its tilt. Every one leaves the tilt it came from untouched,
//! and every one puts its controls in the same box in the pane's bottom-left corner.

use super::*;

/// Turn off every product in `view` (a new one replaces the old).
pub(crate) fn clear(view: &mut MapView) {
    view.cappi = None;
    view.rain = None;
    view.attn = None;
    view.dprf = None;
}

/// The products' controls box: opaque, no fade-in, pinned to the pane's bottom-left corner,
/// clear of the info card and the source stamp.
pub(crate) fn controls_box(
    ctx: &egui::Context,
    prect: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    add: impl FnOnce(&mut egui::Ui),
) {
    egui::Area::new(egui::Id::new(id))
        .fade_in(false)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(prect.left_bottom() + egui::vec2(8.0, -28.0))
        .constrain_to(prect)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(ui.visuals().extreme_bg_color.to_opaque())
                .show(ui, |ui| {
                    ui.set_max_width((prect.width() - 24.0).clamp(240.0, 460.0));
                    add(ui)
                });
        });
}

impl HookEchoApp {
    /// Paint whichever product pane `idx` shows, with its label and controls.
    pub(crate) fn paint_pane_products(
        &mut self,
        painter: &egui::Painter,
        prect: egui::Rect,
        cam: crate::render::mercator::Camera,
        vp: (f32, f32),
        idx: usize,
    ) {
        self.paint_pane_cappi(painter, prect, cam, vp, idx);
        self.paint_pane_rain(painter, prect, cam, vp, idx);
        self.paint_pane_attn(painter, prect, cam, vp, idx);
        self.paint_pane_dprf(painter, prect, cam, vp, idx);
    }
}

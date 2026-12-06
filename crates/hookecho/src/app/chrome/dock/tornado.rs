//! The Tornado ID windows as workstation tool windows: the history explorer
//! (`app/tornado_history.rs`) and the log (`app/tornado_log_window.rs`), docked, tabbed with the
//! other windows of their dock, or floating over the map like the rest. The classic layouts show
//! the same contents in plain floating windows.

use super::*;
use egui_phosphor::regular as ph;

pub(super) const HISTORY_W: f32 = 560.0;
pub(super) const LOG_W: f32 = 540.0;

/// Floating, a window this tall at most, so it stays inside the map; docked, its dock's height.
fn sized(ui: &mut egui::Ui, floating: bool, map_rect: egui::Rect, add: impl FnOnce(&mut egui::Ui)) {
    let inner = |ui: &mut egui::Ui| {
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, add);
    };
    if floating {
        let h = (map_rect.height() - 80.0).clamp(300.0, 820.0);
        ui.allocate_ui(egui::vec2(ui.available_width(), h), |ui| {
            ui.set_min_height(h);
            inner(ui)
        });
    } else {
        inner(ui);
    }
}

impl HookEchoApp {
    pub(super) fn dock_tornado_history(&mut self, host: Host<'_>, ctx: &egui::Context) {
        if !self.dock.tornado_history.open {
            return;
        }
        let t = self.ws_tokens();
        let map_rect = self.chrome_rect;
        let place = self.dock.tornado_history.place;
        let floating = place == Place::Float;
        let collapsed = floating && self.dock.tornado_history.collapsed;
        let site = self.views[self.active].site.clone().unwrap_or_default();
        let title = if site.is_empty() {
            "Tornado ID history".to_owned()
        } else {
            format!("Tornado ID history \u{b7} {site}")
        };
        let mut header = ws::HeaderAction::None;
        tool_window(
            host,
            ToolWindow {
                id: "dock_tornado_history",
                place,
                width: HISTORY_W,
                float_at: map_rect.right_top() + egui::vec2(-HISTORY_W - 24.0, 12.0),
            },
            map_rect,
            &t,
            |ui| {
                header = ws::window_header(
                    ui,
                    &t,
                    ph::CHART_LINE,
                    &title,
                    Some(place),
                    floating.then_some(collapsed),
                );
                if collapsed {
                    return;
                }
                sized(ui, floating, map_rect, |ui| {
                    self.tornado_history_ui(ctx, |view, state, actions| {
                        crate::app::tornado_history_window::body(ui, view, state, actions)
                    });
                });
            },
        );
        self.dock.apply_header(DockWin::TornadoHistory, header);
    }

    pub(super) fn dock_tornado_log(&mut self, host: Host<'_>, ctx: &egui::Context) {
        if !self.dock.tornado_log.open {
            return;
        }
        let t = self.ws_tokens();
        let map_rect = self.chrome_rect;
        let place = self.dock.tornado_log.place;
        let floating = place == Place::Float;
        let collapsed = floating && self.dock.tornado_log.collapsed;
        let mut header = ws::HeaderAction::None;
        tool_window(
            host,
            ToolWindow {
                id: "dock_tornado_log",
                place,
                width: LOG_W,
                float_at: map_rect.right_top() + egui::vec2(-LOG_W - 24.0, 40.0),
            },
            map_rect,
            &t,
            |ui| {
                header = ws::window_header(
                    ui,
                    &t,
                    ph::LIST_BULLETS,
                    "Tornado ID log",
                    Some(place),
                    floating.then_some(collapsed),
                );
                if collapsed {
                    return;
                }
                sized(ui, floating, map_rect, |ui| {
                    self.tornado_log_contents(ui, ctx)
                });
            },
        );
        self.dock.apply_header(DockWin::TornadoLog, header);
    }
}

#[cfg(test)]
impl HookEchoApp {
    /// A tool window drawn as its dock draws it, for review images.
    pub(crate) fn dock_window_for_review(
        &mut self,
        w: DockWin,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) {
        self.dock_window(w, Host::Docked(ui), ctx);
    }
}

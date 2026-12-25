//! Station reserves just one row while inspecting the map. Its detail controls reuse
//! the active pane's real timeline, published model leads, and workstation windows.
use super::*;
use crate::ui::a11y::Named as _;
use chrono::Utc;
use egui_phosphor::regular as ph;

const ROW: f32 = 48.0;
const HOLD: f64 = 3.0;

fn control(ui: &mut egui::Ui, width: f32, text: &str, name: &str) -> egui::Response {
    ui.add_sized(
        [width, ROW],
        egui::Button::new(text)
            .truncate()
            .frame(false)
            .sense(egui::Sense::click_and_drag()),
    )
    .named(name)
}

fn stamp_width(width: f32) -> f32 {
    (width - 3.0 * ROW - 66.0).max(ROW)
}

pub(super) fn scan_status(seconds: i64) -> &'static str {
    match seconds {
        ..0 => "Check time",
        0..=599 => "Live",
        _ => "Stale",
    }
}

fn scrub_index(fraction: f32, slots: usize) -> Option<usize> {
    (slots > 0).then(|| (fraction.clamp(0.0, 1.0) * (slots - 1) as f32).round() as usize)
}

impl HookEchoApp {
    fn phone_seek(&mut self, fraction: f32) {
        if self.model_timeline_active() {
            let positions = self.model_panel_input().range.positions();
            if let Some(index) = scrub_index(fraction, positions.len()) {
                self.views[self.active].model_playback.pause();
                self.set_model_lead_min(positions[index]);
            }
        } else {
            let tl = &mut self.views[self.active].timeline;
            if let Some(index) = scrub_index(fraction, tl.slot_count()) {
                tl.playing = false;
                tl.playhead = index;
                tl.following = index + 1 == tl.frames.len();
            }
        }
    }

    pub(super) fn phone_transport(&mut self, root: &mut egui::Ui, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let busy = ctx.input(|i| i.pointer.any_down())
            || egui::Popup::is_any_open(ctx)
            || ctx.text_edit_focused();
        if let Some(until) = self.dock.phone_transport_until {
            if busy || self.dock.phone_transport_pinned {
                self.dock.phone_transport_until = Some(now + HOLD);
            } else if now >= until {
                self.dock.phone_transport_until = None;
                self.dock.phone_transport_full = false;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
            }
        }
        let expanded = self.dock.phone_transport_until.is_some();
        let model = self.model_timeline_active();
        let v = &self.views[self.active];
        let tl = &v.timeline;
        let playing = if model {
            v.model_playback.playing
        } else {
            tl.playing
        };
        let live = tl.following && tl.forecast_hour().is_none() && !tl.live_looping();
        let time = if model {
            let input = self.model_panel_input();
            // Two runs' difference is no one stamp's, but it has their valid time.
            let compared = input.compare.on.as_ref();
            let compared = compared.filter(|(.., state)| *state == crate::app::CompareState::Ready);
            let valid = input
                .stamp
                .map(|stamp| stamp.valid_time)
                .or(compared.map(|(_, pair, _)| pair.valid()))
                .map(|valid| crate::timefmt::fmt_clock(valid, self.active_tz(), false))
                .unwrap_or_else(|| {
                    format!("… {}", crate::model_browser::format_lead(input.lead_min))
                });
            format!("{} {valid}", input.sel.model.label())
        } else if let Some(h) = tl.forecast_hour() {
            format!("Forecast +{h}h")
        } else if let Some(scan) = v.displayed_radar_time() {
            if live {
                let seconds = (Utc::now() - scan).num_seconds();
                let status = scan_status(seconds);
                if seconds < 0 {
                    status.to_owned()
                } else {
                    format!("{status} · {}m", seconds / 60)
                }
            } else {
                let label = if tl.live_looping() { "Loop" } else { "Archive" };
                format!(
                    "{label} {}",
                    crate::timefmt::fmt_clock(scan, self.active_tz(), false)
                )
            }
        } else {
            "No scan".to_string()
        };
        let t = self.ws_tokens();
        egui::Panel::bottom("station_transport")
            .resizable(false)
            .exact_size(ROW)
            .frame(egui::Frame::NONE.fill(t.panel))
            .show(root, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.horizontal(|ui| {
                    let width = ui.available_width();
                    if control(
                        ui,
                        ROW,
                        if playing { ph::PAUSE } else { ph::PLAY },
                        if playing { "Pause" } else { "Play" },
                    )
                    .clicked()
                    {
                        if model {
                            self.toggle_model_playback();
                        } else {
                            self.views[self.active].timeline.toggle_play();
                        }
                    }
                    let time_width = stamp_width(width);
                    let stamp =
                        control(ui, time_width, &time, &format!("{time}, timeline controls"));
                    if stamp.clicked() {
                        self.dock.phone_transport_until = (!expanded).then_some(now + HOLD);
                        self.dock.phone_transport_full = false;
                        self.dock.phone_transport_pinned = false;
                    }
                    if stamp.dragged() {
                        if stamp.drag_delta().y < -15.0 {
                            self.dock.sheet = Sheet::Half;
                        } else if let Some(pos) = stamp.interact_pointer_pos() {
                            self.dock.phone_transport_until = Some(now + HOLD);
                            self.phone_seek((pos.x - stamp.rect.left()) / stamp.rect.width());
                        }
                    }
                    if model {
                        if control(ui, ROW, "Radar", "Return to radar").clicked() {
                            let layer = self.views[self.active].models.model_sel.layer();
                            self.views[self.active].fields_on.remove(&layer);
                            self.radar_timeline();
                        }
                    } else if live {
                        if control(ui, ROW, ph::CLOUD_SUN, "Point forecast at map center").clicked()
                        {
                            let c = self.views[self.active].camera.center;
                            let (lon, lat) = crate::render::mercator::world_to_lonlat(c.0, c.1);
                            self.fetch_point_forecast(lon, lat);
                        }
                    } else if control(ui, ROW, "Live", "Return to live radar").clicked() {
                        self.views[self.active].timeline.go_head();
                    }
                    if control(ui, 66.0, "Models", "Forecast models and products").clicked() {
                        if !model {
                            let choice = self.views[self.active].models.model_sel;
                            self.commit_model_selection(choice, false);
                        }
                        self.dock.tab = DockTab::Models;
                        self.dock.query.clear();
                        self.dock.filter = LayerFilter::All;
                        self.dock.bring_forward(DockWin::Layers);
                        self.dock.sheet = Sheet::Half;
                    }
                    let folded = self.dock.sheet == Sheet::Peek;
                    let tools = if folded {
                        control(ui, ROW, ph::SQUARES_FOUR, "Open workstation windows")
                    } else {
                        control(ui, ROW, ph::X, "Close workstation windows")
                    };
                    if tools.clicked() || tools.drag_delta().y < -15.0 {
                        self.dock.sheet = if tools.clicked() && !folded {
                            Sheet::Peek
                        } else {
                            Sheet::Half
                        };
                    }
                });
            });
        if self.dock.phone_transport_until.is_none() {
            return;
        }
        egui::Panel::bottom("station_scrub")
            .resizable(false)
            .exact_size(ROW)
            .frame(egui::Frame::NONE.fill(t.panel))
            .show(root, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - ROW * 4.0).max(ROW);
                    for (delta, icon) in [(-1, ph::REWIND), (1, ph::FAST_FORWARD)] {
                        if control(
                            ui,
                            ROW,
                            icon,
                            if delta < 0 {
                                "Previous frame"
                            } else {
                                "Next frame"
                            },
                        )
                        .clicked()
                        {
                            if self.model_timeline_active() {
                                self.apply_palette(PaletteAction::StepModelLead(delta), ctx);
                            } else {
                                self.views[self.active].timeline.step(i32::from(delta));
                            }
                        }
                    }
                    let (pos, count) = if self.model_timeline_active() {
                        let input = self.model_panel_input();
                        let leads = input.range.positions();
                        (
                            leads
                                .iter()
                                .position(|&lead| lead == input.lead_min)
                                .unwrap_or(0),
                            leads.len(),
                        )
                    } else {
                        let tl = &self.views[self.active].timeline;
                        (tl.playhead, tl.slot_count())
                    };
                    let mut fraction = pos as f32 / count.saturating_sub(1).max(1) as f32;
                    ui.spacing_mut().slider_width = w;
                    if ui
                        .add_sized(
                            [w, ROW],
                            egui::Slider::new(&mut fraction, 0.0..=1.0).show_value(false),
                        )
                        .named("Scrub timeline")
                        .changed()
                    {
                        self.phone_seek(fraction);
                    }
                    if control(
                        ui,
                        ROW,
                        if self.dock.phone_transport_pinned {
                            "Free"
                        } else {
                            "Pin"
                        },
                        "Pin or release timeline",
                    )
                    .clicked()
                    {
                        self.dock.phone_transport_pinned ^= true;
                    }
                    if control(
                        ui,
                        ROW,
                        if self.dock.phone_transport_full {
                            "Less"
                        } else {
                            "More"
                        },
                        "Archive, speed and model controls",
                    )
                    .clicked()
                    {
                        self.dock.phone_transport_full ^= true;
                    }
                });
            });
        if self.dock.phone_transport_full {
            self.dock_timeline(root, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folded_station_row_preserves_map_and_touch_targets() {
        for width in [320.0, 360.0, 390.0, 412.0, 480.0] {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 640.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |root| {
                egui::Panel::bottom("station_transport")
                    .exact_size(ROW)
                    .resizable(false)
                    .frame(egui::Frame::NONE)
                    .show(root, |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.horizontal(|ui| {
                            for (w, text) in [
                                (ROW, "Play"),
                                (stamp_width(width), "Archive 11:20 PM"),
                                (ROW, "Radar"),
                                (66.0, "Models"),
                                (ROW, "Tools"),
                            ] {
                                let r = control(ui, w, text, text).rect;
                                assert!(
                                    r.width() >= ROW
                                        && r.height() >= ROW
                                        && r.right() <= width + 0.1,
                                    "{width} {text} {r:?}"
                                );
                            }
                        });
                    });
                assert!((root.available_rect_before_wrap().height() - 592.0).abs() < 0.1);
            });
        }
    }

    #[test]
    fn future_and_stale_scans_are_never_live() {
        assert_eq!(scan_status(-1), "Check time");
        assert_eq!(scan_status(0), "Live");
        assert_eq!(scan_status(599), "Live");
        assert_eq!(scan_status(600), "Stale");
    }

    #[test]
    fn compact_scrub_handles_empty_single_and_edges() {
        assert_eq!(scrub_index(0.3, 0), None);
        assert_eq!(scrub_index(0.3, 1), Some(0));
        assert_eq!(scrub_index(-0.3, 5), Some(0));
        assert_eq!(scrub_index(0.75, 5), Some(3));
        assert_eq!(scrub_index(1.5, 5), Some(4));
    }
}

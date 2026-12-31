//! Station reserves just one row while inspecting the map. Its detail controls reuse
//! the active pane's real timeline, published model leads, and workstation windows.
use super::*;
use crate::ui::a11y::Named as _;
use chrono::Utc;
use egui_phosphor::regular as ph;

const ROW: f32 = 48.0;
const HOLD: f64 = 3.0;

fn control(ui: &mut egui::Ui, width: f32, text: &str, name: &str) -> egui::Response {
    let resp = ui.add_sized(
        [width, ROW],
        egui::Button::new(text)
            .truncate()
            .frame(false)
            .sense(egui::Sense::click_and_drag()),
    );
    // Unnamed: the caller names it, with its state.
    if name.is_empty() {
        return resp;
    }
    resp.named(name)
}

/// The clock as words: "Live · 3m" is "Live, newest scan 3 minutes old". It changes no more often
/// than the clock does, and is read when reached, never by itself.
fn spoken_status(time: &str) -> String {
    let words = match time.split_once(" \u{b7} ") {
        Some((status, age)) if age.ends_with('m') => {
            let n = age.trim_end_matches('m');
            let s = if n == "1" { "" } else { "s" };
            format!("{status}, newest scan {n} minute{s} old")
        }
        _ => time.to_string(),
    };
    format!("{words}, timeline controls")
}

/// `time` without its zone where the button is too narrow for both: the zone is on the open
/// timeline, on the map's own label and in what a reader hears, and an ellipsis for it took the
/// end of the time with it.
fn short_stamp(ui: &egui::Ui, time: &str, width: f32) -> String {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let wide = ui
        .painter()
        .layout_no_wrap(time.to_string(), font, egui::Color32::WHITE);
    if wide.size().x + 2.0 * ui.spacing().button_padding.x <= width {
        return time.to_string();
    }
    match time.rsplit_once(' ') {
        Some((rest, _)) if rest.ends_with("AM") || rest.ends_with("PM") => rest.to_string(),
        _ => time.to_string(),
    }
}

fn stamp_width(width: f32) -> f32 {
    (width - 3.0 * ROW - models_width(width)).max(ROW)
}

/// The word's own width, until the text is so large that the row would run off the side.
fn models_width(width: f32) -> f32 {
    (width - 4.0 * ROW).clamp(ROW, 66.0)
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
        if let Some(line) = self.guidance_line(self.active) {
            let i = scrub_index(fraction, line.frames.len());
            if let Some(frame) = i.filter(|i| *i != line.at).and_then(|i| line.frame(i)) {
                self.guidance_show(frame);
            }
        } else if self.model_timeline_active() {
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
                tl.following = tl.is_live_edge(index);
            }
        }
    }

    pub(super) fn phone_transport(&mut self, root: &mut egui::Ui, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let busy = ctx.input(|i| i.pointer.any_down())
            || egui::Popup::is_any_open(ctx)
            || ctx.text_edit_focused()
            // A switch or a screen reader can take longer than this row stays to reach its end.
            || crate::ui::reader::in_use();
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
        let mut said = spoken_status(&time);
        if !model {
            if let Some(words) = self.scan_ends(self.active) {
                said = format!("{said}. {words}");
            }
        }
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
                    let short = short_stamp(ui, &time, time_width);
                    let stamp = control(ui, time_width, &short, "").named_toggle(&said, expanded);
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
                            self.return_to_scan();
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
                    if control(
                        ui,
                        models_width(width),
                        "Models",
                        "Forecast models and products",
                    )
                    .clicked()
                    {
                        if !model {
                            self.open_guidance();
                        }
                        self.open_models(ctx);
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
        let line = self.guidance_line(self.active);
        self.lined_run = line.as_ref().and_then(|l| l.run);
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
                            if let Some(line) = &line {
                                if let Some(frame) = line.step(delta) {
                                    self.guidance_show(frame);
                                }
                            } else if self.model_timeline_active() {
                                self.apply_palette(PaletteAction::StepModelLead(delta), ctx);
                            } else {
                                self.views[self.active].timeline.step(i32::from(delta));
                            }
                        }
                    }
                    let (pos, count) = if let Some(line) = &line {
                        (line.at, line.frames.len())
                    } else if self.model_timeline_active() {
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
                    let last = count.saturating_sub(1);
                    let mut at = pos.min(last);
                    ui.spacing_mut().slider_width = w;
                    let text = line
                        .is_some()
                        .then(|| (ui.cursor().min, ui.painter().add(egui::Shape::Noop)));
                    // egui's slider is as high as a line of text: the rest of the row, under it,
                    // takes the finger that lands beside it.
                    let row = egui::Rect::from_min_size(
                        egui::pos2(ui.cursor().left(), ui.max_rect().top()),
                        egui::vec2(w, ROW),
                    );
                    let sense = if count > 1 {
                        egui::Sense::click_and_drag()
                    } else {
                        egui::Sense::hover()
                    };
                    let beside = ui.interact(row, ui.id().with("beside the slider"), sense);
                    crate::ui::reader::unread(ctx, beside.id);
                    let slider = ui
                        .add_enabled_ui(count > 1, |ui| {
                            ui.add_sized(
                                [w, ROW],
                                egui::Slider::new(&mut at, 0..=last.max(1)).show_value(false),
                            )
                        })
                        .inner;
                    // One step of it, by key or by reader, is one frame.
                    let value = if count == 0 {
                        "No frames".to_string()
                    } else if let Some(line) = &line {
                        let said = line.said(self.active_tz());
                        format!("{said}, frame {} of {count}", pos + 1)
                    } else {
                        format!("{time}, frame {} of {count}", pos.min(last) + 1)
                    };
                    if let (Some(line), Some((_, under))) = (&line, text) {
                        super::guidance_bar::paint(
                            ui,
                            &t,
                            line,
                            slider.rect,
                            under,
                            self.active_tz(),
                        );
                    }
                    if line.is_none() && !self.model_timeline_active() && count > 1 {
                        // What each scan waits for, along the foot of the row.
                        let r = slider
                            .rect
                            .shrink2(egui::vec2(slider.rect.height() / 5.0, 0.0));
                        let p = ui.painter();
                        for (i, state) in self.frame_states(self.active).into_iter().enumerate() {
                            let x = super::timeline::slot_x(i, count, r.left(), r.right());
                            playable_buffer::mark(p, &t, x, r.bottom() - 5.0, 0.6, state);
                        }
                    }
                    let role = egui::accesskit::Role::Slider;
                    crate::ui::reader::describe(ctx, slider.id, role, "Timeline", &value);
                    ctx.accesskit_node_builder(slider.id, |node| {
                        node.set_bounds(egui::accesskit::Rect {
                            x0: row.left().into(),
                            y0: row.top().into(),
                            x1: row.right().into(),
                            y1: row.bottom().into(),
                        });
                    });
                    let mut moved = slider.changed();
                    if let Some(p) = beside
                        .interact_pointer_pos()
                        .filter(|_| beside.clicked() || beside.dragged())
                    {
                        let r = slider.rect;
                        let r = r.shrink2(egui::vec2(r.height() / 5.0, 0.0));
                        let x = ((p.x - r.left()) / r.width()).clamp(0.0, 1.0);
                        let to = (x * last as f32).round() as usize;
                        moved |= to != at;
                        at = to;
                    }
                    if moved {
                        self.phone_seek(at as f32 / last.max(1) as f32);
                    }
                    if control(
                        ui,
                        ROW,
                        if self.dock.phone_transport_pinned {
                            "Free"
                        } else {
                            "Pin"
                        },
                        "",
                    )
                    .named_toggle("Keep the timeline open", self.dock.phone_transport_pinned)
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
                        "",
                    )
                    .named_toggle(
                        "Archive, speed and model controls",
                        self.dock.phone_transport_full,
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
    fn the_clock_is_read_as_words() {
        let say = |s| spoken_status(s).replace(", timeline controls", "");
        assert_eq!(say("Live \u{b7} 1m"), "Live, newest scan 1 minute old");
        assert_eq!(say("Stale \u{b7} 42m"), "Stale, newest scan 42 minutes old");
        assert_eq!(say("Archive 8:12 PM"), "Archive 8:12 PM");
        assert_eq!(say("Check time"), "Check time");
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

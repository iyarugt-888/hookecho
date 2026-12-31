//! The timeline under everything: transport, the Live/Archive state, the valid time, speed, the
//! archive calendar and a jump-to-time field on the top row; a track with one tick per frame and
//! the hours along it; the tilts of the volume and how much of the loop is already downloaded.

use super::*;
use crate::ui::a11y::Named as _;
use chrono::{DateTime, Utc};
use egui::{FontId, Sense, Stroke};
use egui_phosphor::regular as ph;

/// The panel's height: the three rows and their margins.
const TIMELINE_H: f32 = 148.0;
/// The phone's timeline: transport and state, the time and speed, then the track.
pub(super) const PHONE_TIMELINE_H: f32 = 142.0;
/// A phone on its side has a third of the height: the time and transport share one row.
pub(super) const PHONE_WIDE_TIMELINE_H: f32 = 96.0;
/// Labels on the track closer than this would run into each other; the later one is dropped.
const HOUR_LABEL_GAP: f32 = 52.0;

/// The frames at which the clock's hour changes, with that hour as the axis labels it: the first
/// frame always, then each frame whose hour differs from the frame before it. Frames with no
/// time (the forecast tail) are skipped.
pub(super) fn hour_marks(
    times: &[Option<DateTime<Utc>>],
    tz: Option<wxdata::tz::Tz>,
) -> Vec<(usize, String)> {
    let hour = |d: DateTime<Utc>| -> (String, String) {
        match tz {
            Some(tz) => {
                let l = d.with_timezone(&tz);
                (
                    l.format("%Y%m%d%H").to_string(),
                    l.format("%-I %p").to_string(),
                )
            }
            None => (
                d.format("%Y%m%d%H").to_string(),
                d.format("%H:00Z").to_string(),
            ),
        }
    };
    let mut out = Vec::new();
    let mut prev: Option<String> = None;
    for (i, d) in times.iter().enumerate() {
        let Some(d) = d else { continue };
        let (key, label) = hour(*d);
        if prev.as_deref() != Some(key.as_str()) {
            out.push((i, label));
            prev = Some(key);
        }
    }
    out
}

/// The centre of slot `i` of `n` across `[left, right]`.
pub(super) fn slot_x(i: usize, n: usize, left: f32, right: f32) -> f32 {
    if n <= 1 {
        return (left + right) / 2.0;
    }
    left + (right - left) * i as f32 / (n - 1) as f32
}

/// The slot nearest `x` across `[left, right]`, for a click or a drag on the track.
pub(super) fn slot_at(x: f32, n: usize, left: f32, right: f32) -> usize {
    if n <= 1 || right <= left {
        return 0;
    }
    let f = ((x - left) / (right - left)).clamp(0.0, 1.0);
    ((f * (n - 1) as f32).round() as usize).min(n - 1)
}

impl HookEchoApp {
    /// The timeline docked under everything. `phone` lays it out for a phone's width and a
    /// finger (the Station design): transport, Live and the archive day on one row, the time and
    /// speed on the next, then the track; the tilts are in the phone's control row instead.
    pub(super) fn dock_timeline(&mut self, root: &mut egui::Ui, phone: bool) {
        if !self.dock.timeline_open {
            return;
        }
        let t = self.ws_tokens();
        if self.model_timeline_active() {
            egui::Panel::bottom("dock_timeline")
                .exact_size(if phone {
                    // Its rows, and the pane-link row when there are panes to link.
                    let link = if self.views.len() > 1 { 34.0 } else { 0.0 };
                    link + if super::phone::sideways(root.ctx()) {
                        116.0
                    } else {
                        160.0
                    }
                } else {
                    TIMELINE_H + 26.0
                })
                .resizable(false)
                .frame(ws::panel_frame(&t).inner_margin(egui::Margin::symmetric(12, 6)))
                .show(root, |ui| {
                    ws::style_scope(ui, &t);
                    self.model_timeline_ui(ui, phone);
                });
            return;
        }
        let wide = phone && super::phone::sideways(root.ctx());
        let model_available = self.views[self.active]
            .fields_on
            .contains(&self.views[self.active].models.model_sel.layer());
        let mut use_model = false;
        let fresh_secs = self.radar_fresh_secs();
        let tz = self.active_tz();
        let site = self.views[self.active]
            .site
            .clone()
            .unwrap_or_else(|| "no site".to_string());
        // What each frame waits for: the buffer the loop plays from.
        let states = self.frame_states(self.active);
        let buffered = playable_buffer::summary(&states);
        let mut buffer: Option<egui::Response> = None;
        let streaming = self.live_session.streaming_for(self.active);
        let progress = self.views[self.active].live_progress;
        let indicator = self.settings.live_scan_indicator;
        let status = live_status(progress, streaming, indicator);
        let (elevations, tilt) = {
            let v = &self.views[self.active];
            (
                v.volume
                    .as_ref()
                    .map(|x| x.elevations.clone())
                    .unwrap_or_default(),
                v.tilt,
            )
        };
        let sweeping = sweeping_tilt(progress, &elevations, streaming, indicator);
        let mut go_head = false;
        let mut pick_tilt = None;
        let mut seek = None;
        let valid = self.views[self.active].displayed_radar_time();
        // The desktop keeps a loop on disk for no signal (ROADMAP_NEW L5): what it would fetch,
        // and how far a keep that is running has got.
        #[cfg(not(target_arch = "wasm32"))]
        let keep_frames = self.settings.live_loop_frames;
        #[cfg(not(target_arch = "wasm32"))]
        let keep_notes = [self.keep_estimate(keep_frames), self.keep_status()];
        #[cfg(not(target_arch = "wasm32"))]
        let mut keep_loop = false;
        // The browser saves a loop into IndexedDB instead, as a pack it can load back.
        #[cfg(target_arch = "wasm32")]
        let keep_frames = self.settings.live_loop_frames;
        #[cfg(target_arch = "wasm32")]
        let (packs, pack_status) = (self.packs(), self.pack_status());
        #[cfg(target_arch = "wasm32")]
        let pack_estimate = self.pack_estimate(keep_frames);
        #[cfg(target_arch = "wasm32")]
        let (mut save_pack, mut load_pack) = (false, None::<crate::webcache::Pack>);
        egui::Panel::bottom("dock_timeline")
            .exact_size(if wide {
                PHONE_WIDE_TIMELINE_H
            } else if phone {
                PHONE_TIMELINE_H
            } else if crate::platform::form_factor::touch_tablet() {
                // The row that picks radar or a model is on top of the three this was sized for.
                TIMELINE_H + 26.0
            } else {
                TIMELINE_H
            })
            .resizable(false)
            .frame(
                ws::panel_frame(&t).inner_margin(egui::Margin {
                    left: 12,
                    right: 12,
                    top: 6,
                    bottom: 6,
                }),
            )
            .show(root, |ui| {
                ws::style_scope(ui, &t);
                if !phone { ui.horizontal(|ui| {
                    ui.selectable_label(true, "Radar").named("Using radar timeline");
                    if ui.add_enabled(model_available, egui::Button::new(self.views[self.active].models.model_sel.model.label()))
                        .named("Use model forecast timeline").clicked() {
                        use_model = true;
                    }
                }); }
                let model = model_available.then(|| self.views[self.active].models.model_sel.model.label());
                let tl = &mut self.views[self.active].timeline;
                let slots = tl.slot_count();
                let observed = tl.frames.len();
                if phone {
                    phone_rows(
                        ui, &t, tl, &site, PhoneClock { tz, valid, now: Utc::now(), fresh_secs },
                        wide, model, &mut go_head, &mut use_model, (&buffered, &mut buffer),
                    );
                }
                // Row 1: transport, state, time, speed | archive, jump.
                // Short of this the row's two ends run into each other: the captions go, and the
                // jump field moves in with the calendar.
                let roomy = ui.available_width() >= 880.0;
                if !phone { ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let b = |ui: &mut egui::Ui, glyph: &str, name: &str| {
                        ws::icon_button(ui, &t, glyph, "", false).named(name).clicked()
                    };
                    if b(ui, ph::SKIP_BACK, "Jump to start") {
                        tl.go_begin();
                    }
                    if b(ui, ph::REWIND, "Previous frame") {
                        tl.step(-1);
                    }
                    let playing = tl.playing;
                    if ws::icon_button(ui, &t, if playing { ph::PAUSE } else { ph::PLAY }, "", playing)
                        .named_toggle(if playing { "Pause" } else { "Play" }, playing)
                        .clicked()
                    {
                        tl.toggle_play();
                    }
                    if b(ui, ph::FAST_FORWARD, "Next frame") {
                        tl.step(1);
                    }
                    if b(ui, ph::SKIP_FORWARD, "Jump to newest") {
                        go_head = true;
                    }
                    ui.add_space(8.0);
                    let live = tl.following && tl.forecast_hour().is_none();
                    let pill = if live {
                        ws::badge(ui, &t, "Live", t.live)
                    } else {
                        ws::badge(ui, &t, "Archive", t.warn)
                    };
                    if pill
                        .interact(Sense::click())
                        .named(if live { "Following the newest scan" } else { "Go live" })
                        .clicked()
                    {
                        go_head = true;
                    }
                    ui.add_space(10.0);
                    let label = match tl.forecast_hour() {
                        Some(h) => format!("Forecast +{h} h"),
                        None => valid
                            .map(|d| crate::timefmt::fmt_date_clock(d, tz))
                            .unwrap_or_else(|| "\u{2014}".to_string()),
                    };
                    ui.label(ws::mono(label, 14.0, egui::Color32::WHITE).strong());
                    ui.add_space(12.0);
                    if roomy {
                        ws::caption(ui, &t, "Speed");
                    }
                    egui::ComboBox::from_id_salt("dock_speed")
                        .width(64.0)
                        .selected_text(format!("{:.0} fps", tl.speed))
                        .show_ui(ui, |ui| {
                            ws::menu_scope(ui, &t);
                            for s in [2.0f32, 4.0, 6.0, 8.0, 12.0, 16.0] {
                                ui.selectable_value(&mut tl.speed, s, format!("{s:.0} fps"));
                            }
                        });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if roomy {
                            seek = jump_field(ui, &mut self.dock.jump, tl.date);
                            ws::caption(ui, &t, "Jump to");
                        }
                        // The archive lives behind the date: same day-seek path as the desktop
                        // scrubber's menu.
                        let cal = ws::icon_button(
                            ui,
                            &t,
                            ph::CALENDAR_BLANK,
                            // The archive's day is a UTC one (so is the jump field beside it);
                            // saying so keeps it from reading as wrong next to a local clock
                            // that is still on the evening before.
                            &format!("{} UTC", tl.date.format("%b %-d, %Y")),
                            false,
                        )
                        .named("Archive: pick a day");
                        egui::Popup::menu(&cal)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| {
                                ui.set_min_width(240.0);
                                ui.horizontal(|ui| {
                                    if ui.button(ph::CARET_LEFT).named("Previous day").clicked() {
                                        if let Some(d) = tl.date.pred_opt() {
                                            crate::app::chrome::scrubber::seek_to_day(tl, &site, d);
                                        }
                                    }
                                    if let Some(d) = archive_day_input(ui, tl.date) {
                                        crate::app::chrome::scrubber::seek_to_day(tl, &site, d);
                                    }
                                    let is_today = tl.date >= Utc::now().date_naive();
                                    if ui
                                        .add_enabled(!is_today, egui::Button::new(ph::CARET_RIGHT))
                                        .named("Next day")
                                        .clicked()
                                    {
                                        if let Some(d) = tl.date.succ_opt() {
                                            crate::app::chrome::scrubber::seek_to_day(tl, &site, d);
                                        }
                                    }
                                });
                                if let Some(d) = archive_day_calendar(ui, tl.date) {
                                    crate::app::chrome::scrubber::seek_to_day(tl, &site, d);
                                }
                                if !roomy {
                                    ui.horizontal(|ui| {
                                        ws::caption(ui, &t, "Jump to");
                                        seek = jump_field(ui, &mut self.dock.jump, tl.date);
                                    });
                                }
                                if ui.button("Browse archive events\u{2026}").clicked() {
                                    crate::app::browse_archive(ui.ctx());
                                    ui.close();
                                }
                            });
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            let offline =
                                ws::icon_button(ui, &t, ph::DOWNLOAD_SIMPLE, "", false)
                                    .named("Keep this loop for no signal");
                            egui::Popup::menu(&offline)
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show(|ui| {
                                    ui.set_min_width(280.0);
                                    if ui
                                        .button(format!(
                                            "Keep this loop on this device ({keep_frames} frames)"
                                        ))
                                        .on_hover_text(
                                            "Download this loop's volumes up to the playhead now, \
                                             so it plays with no signal later. Volumes already on \
                                             disk are skipped.",
                                        )
                                        .clicked()
                                    {
                                        keep_loop = true;
                                    }
                                    for msg in keep_notes.iter().flatten() {
                                        ui.weak(msg);
                                    }
                                });
                        }
                        #[cfg(target_arch = "wasm32")]
                        {
                            let offline =
                                ws::icon_button(ui, &t, ph::DOWNLOAD_SIMPLE, "", false)
                                    .named("Save this loop offline");
                            egui::Popup::menu(&offline)
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show(|ui| {
                                    ui.set_min_width(280.0);
                                    if ui
                                        .button(format!(
                                            "Save this loop offline ({keep_frames} frames)"
                                        ))
                                        .on_hover_text(
                                            "Keep this loop's volumes, up to the playhead, in the \
                                             browser so it plays with no signal. Archived volumes \
                                             only \u{2014} the live head is still being written.",
                                        )
                                        .clicked()
                                    {
                                        save_pack = true;
                                    }
                                    ui.weak(&pack_estimate);
                                    for p in &packs {
                                        ui.horizontal(|ui| {
                                            if ui.button(p.label()).clicked() {
                                                load_pack = Some(p.clone());
                                            }
                                            if ui
                                                .small_button("\u{d7}")
                                                .on_hover_text("Delete")
                                                .clicked()
                                            {
                                                load_pack = None;
                                                crate::webcache::spawn_remove(p.key());
                                            }
                                        });
                                    }
                                    if let Some(msg) = &pack_status {
                                        ui.weak(msg);
                                    }
                                });
                        }
                    });
                }); }
                ui.add_space(4.0);
                // Row 2: the track. One mark per slot, shaped by what the frame waits for,
                // the playhead in the accent, and the hours underneath.
                let (rect, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 38.0),
                    Sense::click_and_drag(),
                );
                let when = tl.frames.get(tl.playhead).and_then(|id| id.date_time());
                let when = when.map(|d| crate::timefmt::fmt_clock(d, tz, false));
                let value = match (slots, when) {
                    (0, _) => "No frames".to_string(),
                    (n, Some(t)) => format!("{t}, frame {} of {n}. {buffered}", tl.playhead + 1),
                    (n, None) => format!("Forecast hour, {} of {n}", tl.playhead + 1),
                };
                let role = egui::accesskit::Role::Slider;
                crate::ui::reader::describe(ui.ctx(), resp.id, role, "Track of frames", &value);
                let steps = crate::ui::reader::steps(ui.ctx(), resp.id);
                ui.ctx().accesskit_node_builder(resp.id, |n| {
                    n.add_action(egui::accesskit::Action::Increment);
                    n.add_action(egui::accesskit::Action::Decrement);
                });
                if steps != 0 {
                    tl.step(steps);
                }
                let rail_y = rect.top() + 14.0;
                let (left, right) = (rect.left() + 6.0, rect.right() - 6.0);
                let p = ui.painter();
                p.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(left, rail_y - 9.0),
                        egui::pos2(right, rail_y + 9.0),
                    ),
                    4.0,
                    t.field,
                );
                if slots > 0 {
                    for i in 0..slots {
                        let x = slot_x(i, slots, left, right);
                        let forecast = i >= observed;
                        if forecast {
                            let color = category_color("Models").gamma_multiply(0.7);
                            let h = 6.0;
                            // Split at the rail: a forecast hour differs from an observed frame
                            // in shape, not only in the models' tint (roadmap Q3).
                            for (a, b) in [(-h, -2.0), (2.0, h)] {
                                p.line_segment(
                                    [egui::pos2(x, rail_y + a), egui::pos2(x, rail_y + b)],
                                    Stroke::new(1.5, color),
                                );
                            }
                        } else {
                            let state = states.get(i).copied().unwrap_or_default();
                            playable_buffer::mark(p, &t, x, rail_y, 1.0, state);
                        }
                    }
                    let x = slot_x(tl.playhead.min(slots - 1), slots, left, right);
                    p.line_segment(
                        [egui::pos2(x, rail_y - 11.0), egui::pos2(x, rail_y + 11.0)],
                        Stroke::new(2.0, t.accent),
                    );
                    p.circle_filled(egui::pos2(x, rail_y - 11.0), 4.0, t.accent);
                    let times: Vec<Option<DateTime<Utc>>> =
                        tl.frames.iter().map(|id| id.date_time()).collect();
                    let mut last_x = f32::NEG_INFINITY;
                    for (i, label) in hour_marks(&times, tz) {
                        let label = if phone && tz.is_some() { label.to_lowercase() } else { label };
                        let x = slot_x(i, slots, left, right);
                        if x - last_x < HOUR_LABEL_GAP {
                            continue;
                        }
                        last_x = x;
                        // Centred on its tick, but kept inside the track: the first hour sits on
                        // the left end, where a centred label lost half its width off the panel.
                        let galley =
                            p.layout_no_wrap(label, FontId::proportional(if phone { 12.0 } else { 10.5 }), t.text_faint);
                        let half = galley.size().x / 2.0;
                        let cx = x.clamp(
                            rect.left() + half,
                            (rect.right() - half).max(rect.left() + half),
                        );
                        p.galley(
                            egui::pos2(cx - half, rect.bottom() - 1.0 - galley.size().y),
                            galley,
                            t.text_faint,
                        );
                    }
                    if resp.clicked() || resp.dragged() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let idx = slot_at(pos.x, slots, left, right);
                            if idx != tl.playhead {
                                tl.playhead = idx;
                                tl.playing = false;
                                tl.following = idx + 1 == observed;
                            }
                        }
                    }
                } else {
                    p.text(
                        egui::pos2(left + 8.0, rail_y),
                        egui::Align2::LEFT_CENTER,
                        if tl.listing { "Listing scans\u{2026}" } else { "No scans for this day" },
                        FontId::proportional(11.5),
                        t.text_dim,
                    );
                }
                if phone {
                    return;
                }
                // Row 3: frame counter, the tilts, what the radar is doing | the buffer. The row
                // is split into two fixed rects and the buffer side is built first, so its widget
                // ids do not shift when the number of tilts before it changes.
                let (row, _) =
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), Sense::hover());
                let split = row.right() - 200.0;
                let mut right = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("dock_buffer")
                        .max_rect(egui::Rect::from_min_max(egui::pos2(split, row.top()), row.max))
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                let have = states.iter().filter(|s| **s == playable_buffer::Frame::Ready).count();
                right.label(ws::mono(format!("{have}/{observed}"), 11.0, t.text_dim));
                let (r, _) = right.allocate_exact_size(egui::vec2(96.0, 6.0), Sense::hover());
                right.painter().rect_filled(r, 3.0, t.field);
                if observed > 0 {
                    let mut fill = r;
                    fill.set_width(r.width() * have as f32 / observed as f32);
                    right
                        .painter()
                        .rect_filled(fill, 3.0, t.live.gamma_multiply(0.8));
                }
                let text = ws::text("Buffer", 11.5, t.text);
                let button = right.add(egui::Button::new(text).small());
                buffer = Some(button.named(&format!("Scan buffer: {buffered}")));
                let mut left = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("dock_tilts")
                        .max_rect(egui::Rect::from_min_max(row.min, egui::pos2(split, row.bottom())))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                let ui = &mut left;
                ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(ws::mono(
                    format!("Frame {} / {}", (tl.playhead + 1).min(slots), slots),
                    11.0,
                    t.text_dim,
                ));
                ws::divider(ui, &t, 18.0);
                ws::caption(ui, &t, "Tilts");
                for (i, a) in elevations.iter().enumerate() {
                    let (r, dot) = ui.allocate_exact_size(egui::vec2(14.0, 18.0), Sense::click());
                    let on = i == tilt;
                    let live = sweeping == Some(i);
                    let c = r.center();
                    if on {
                        ui.painter().circle_filled(c, 4.5, t.accent);
                    } else {
                        ui.painter().circle_filled(
                            c,
                            3.0,
                            if dot.hovered() { t.text } else { t.text_faint },
                        );
                    }
                    if live {
                        // A faint full ring, and over it an arc as far round as the sweep has
                        // got (chunk of chunks) — the ribbon's fill strip, in the dot's shape.
                        ui.painter()
                            .circle_stroke(c, 6.5, Stroke::new(1.0, t.live.gamma_multiply(0.35)));
                        if let Some(p) = progress {
                            let f = if p.chunks_in_sweep > 0 {
                                (p.chunk_index as f32 / p.chunks_in_sweep as f32).clamp(0.12, 1.0)
                            } else {
                                0.12
                            };
                            let n = (24.0 * f).ceil() as usize;
                            let arc: Vec<egui::Pos2> = (0..=n)
                                .map(|k| {
                                    let a = -std::f32::consts::FRAC_PI_2
                                        + std::f32::consts::TAU * f * k as f32 / n as f32;
                                    c + 6.5 * egui::vec2(a.cos(), a.sin())
                                })
                                .collect();
                            ui.painter()
                                .add(egui::Shape::line(arc, Stroke::new(1.8, t.live)));
                        }
                    }
                    let name = if live {
                        format!("Tilt {a:.1}\u{b0} (sweeping now)")
                    } else {
                        format!("Tilt {a:.1}\u{b0}")
                    };
                    if dot.named_toggle(&name, on).clicked() {
                        pick_tilt = Some(i);
                    }
                }
                if let Some(a) = elevations.get(tilt) {
                    ui.label(ws::mono(format!("{a:.1}\u{b0}"), 11.0, t.text));
                }
                if !status.is_empty() {
                    ws::divider(ui, &t, 18.0);
                    ui.label(ws::mono(&status, 11.0, t.live));
                }
            });
        if let Some(button) = buffer {
            egui::Popup::menu(&button)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ws::style_scope(ui, &t);
                    self.buffer_panel(ui, &t, phone);
                });
        }
        if go_head {
            self.views[self.active].timeline.go_head();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if keep_loop {
            let ctx = root.ctx().clone();
            self.keep_loop_offline(&ctx, keep_frames);
        }
        #[cfg(target_arch = "wasm32")]
        {
            if save_pack {
                let ctx = root.ctx().clone();
                self.save_offline_pack(&ctx, keep_frames);
            }
            if let Some(p) = load_pack {
                self.load_offline_pack(&p);
            }
        }
        if use_model {
            self.activate_model_timeline();
        }
        if let Some(i) = pick_tilt {
            self.views[self.active].tilt = i;
        }
        if let Some(ts) = seek {
            let ctx = root.ctx().clone();
            self.apply_palette(crate::app::PaletteAction::SeekTime(ts), &ctx);
        }
    }
}

/// A finger-sized transport button: the play button filled with the accent, the rest plain.
fn touch_button(ui: &mut egui::Ui, t: &ws::Tokens, glyph: &str, filled: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(46.0, 38.0), Sense::click());
    let fill = if filled {
        t.accent
    } else if resp.is_pointer_button_down_on() || resp.hovered() {
        t.field_hi
    } else {
        t.field
    };
    ui.painter().rect(
        r,
        8.0,
        fill,
        Stroke::new(1.0, if filled { t.accent } else { t.line }),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        r.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(19.0),
        if filled { egui::Color32::WHITE } else { t.text },
    );
    resp
}

/// What the phone's timeline needs to say when a scan is from.
struct PhoneClock {
    tz: Option<wxdata::tz::Tz>,
    valid: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    fresh_secs: i64,
}

/// "4:30 pm" in the pane's zone, or "22:30Z" when the app shows UTC.
pub(super) fn phone_clock(d: DateTime<Utc>, tz: Option<wxdata::tz::Tz>) -> String {
    match tz {
        Some(tz) => d
            .with_timezone(&tz)
            .format("%-I:%M %p")
            .to_string()
            .to_lowercase(),
        None => d.format("%H:%MZ").to_string(),
    }
}

/// How long ago a scan was: "now", "7 min ago", "3 h 05 min ago", or nothing past a day, when the
/// date beside it says more.
pub(super) fn scan_age(secs: i64) -> Option<String> {
    match secs {
        ..60 => Some("now".to_string()),
        60..3600 => Some(format!("{} min ago", secs / 60)),
        3600..86400 => Some(format!("{} h {:02} min ago", secs / 3600, secs % 3600 / 60)),
        _ => None,
    }
}

/// The field that takes a time to go to; `Some` once Enter gives it one it can read.
fn jump_field(ui: &mut egui::Ui, text: &mut String, day: chrono::NaiveDate) -> Option<i64> {
    let jump = ui
        .add(
            egui::TextEdit::singleline(text)
                .hint_text("HH:MM UTC")
                .desired_width(110.0),
        )
        .on_hover_text(
            "A UTC time on the shown day (20:12), or a date and time (2013-05-20 20:12); Enter seeks there",
        );
    if !(jump.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
        return None;
    }
    let at = crate::ui::layers_panel::parse_utc_time(text.trim(), day)?;
    text.clear();
    Some(at.timestamp())
}

/// The phone's first two timeline rows: what the map shows and when it is from, with Live and the
/// archive day; then the transport, the model forecast and the loop speed. `wide` puts both on
/// one row for a phone on its side.
#[allow(clippy::too_many_arguments)]
fn phone_rows(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    tl: &mut crate::timeline::Timeline,
    site: &str,
    clock: PhoneClock,
    wide: bool,
    model: Option<&str>,
    go_head: &mut bool,
    use_model: &mut bool,
    (buffered, buffer): (&str, &mut Option<egui::Response>),
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        phone_time(ui, t, tl, &clock);
        if wide {
            ui.add_space(10.0);
            phone_transport(ui, t, tl, go_head);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            phone_archive(ui, t, tl, site);
            let name = format!("Scan buffer: {buffered}");
            *buffer = Some(touch_button(ui, t, ph::DOWNLOAD_SIMPLE, false).named(&name));
            phone_live(ui, t, tl, go_head);
            if wide {
                phone_loop(ui, t, tl, model, use_model);
            }
        });
    });
    if !wide {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            phone_transport(ui, t, tl, go_head);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                phone_loop(ui, t, tl, model, use_model);
            });
        });
    }
}

/// The valid time, large, over what kind of data it is, its day and its age. A live scan past its
/// expected interval turns the warning colour and says late, so colour is not the only sign.
fn phone_time(ui: &mut egui::Ui, t: &ws::Tokens, tl: &crate::timeline::Timeline, c: &PhoneClock) {
    let (big, small, late) = match (tl.forecast_hour(), c.valid) {
        (Some(h), _) => (format!("+{h} h"), "Forecast".to_string(), false),
        (None, None) => (
            "\u{2014}".to_string(),
            if tl.listing {
                "Listing scans"
            } else {
                "No scan"
            }
            .to_string(),
            false,
        ),
        (None, Some(d)) => {
            let secs = (c.now - d).num_seconds();
            let late = tl.following && secs >= c.fresh_secs;
            let day = match c.tz {
                Some(tz) => d.with_timezone(&tz).format("%b %-d").to_string(),
                None => d.format("%b %-d").to_string(),
            };
            let age = scan_age(secs)
                .map(|a| format!(" \u{b7} {a}{}", if late { ", late" } else { "" }))
                .unwrap_or_else(|| d.format(" %Y").to_string());
            (phone_clock(d, c.tz), format!("{day}{age}"), late)
        }
    };
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(ws::text(big, 18.0, egui::Color32::WHITE).strong());
        ui.label(ws::text(
            small,
            12.5,
            if late { t.warn } else { t.text_dim },
        ));
    });
}

fn phone_transport(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    tl: &mut crate::timeline::Timeline,
    go_head: &mut bool,
) {
    if touch_button(ui, t, ph::REWIND, false)
        .named("Previous frame")
        .clicked()
    {
        tl.step(-1);
    }
    let playing = tl.playing;
    if touch_button(ui, t, if playing { ph::PAUSE } else { ph::PLAY }, true)
        .named_toggle(if playing { "Pause" } else { "Play" }, playing)
        .clicked()
    {
        tl.toggle_play();
    }
    if touch_button(ui, t, ph::FAST_FORWARD, false)
        .named("Next frame")
        .clicked()
    {
        tl.step(1);
    }
    if touch_button(ui, t, ph::SKIP_FORWARD, false)
        .named("Jump to newest")
        .clicked()
    {
        *go_head = true;
    }
}

/// The loop's speed, and the model whose forecast the timeline can run instead (when one is on
/// the map).
fn phone_loop(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    tl: &mut crate::timeline::Timeline,
    model: Option<&str>,
    use_model: &mut bool,
) {
    egui::ComboBox::from_id_salt("phone_speed")
        .width(62.0)
        .selected_text(format!("{:.0} fps", tl.speed))
        .show_ui(ui, |ui| {
            ws::menu_scope(ui, t);
            for s in [2.0f32, 4.0, 6.0, 8.0, 12.0, 16.0] {
                ui.selectable_value(&mut tl.speed, s, format!("{s:.0} fps"));
            }
        })
        .response
        .named("Loop speed");
    if let Some(m) = model {
        if ui.button(m).named("Use model forecast timeline").clicked() {
            *use_model = true;
        }
    }
}

fn phone_archive(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    tl: &mut crate::timeline::Timeline,
    site: &str,
) {
    let cal = touch_button(ui, t, ph::CALENDAR_BLANK, false).named("Archive: pick a day");
    egui::Popup::menu(&cal)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ws::menu_scope(ui, t);
            ui.set_min_width(240.0);
            ui.label(ws::text(
                format!("Showing {}", tl.date.format("%b %-d, %Y")),
                12.0,
                t.text_dim,
            ));
            ui.horizontal(|ui| {
                if ui.button(ph::CARET_LEFT).named("Previous day").clicked() {
                    if let Some(d) = tl.date.pred_opt() {
                        crate::app::chrome::scrubber::seek_to_day(tl, site, d);
                    }
                }
                if let Some(d) = archive_day_input(ui, tl.date) {
                    crate::app::chrome::scrubber::seek_to_day(tl, site, d);
                }
                let is_today = tl.date >= Utc::now().date_naive();
                if ui
                    .add_enabled(!is_today, egui::Button::new(ph::CARET_RIGHT))
                    .named("Next day")
                    .clicked()
                {
                    if let Some(d) = tl.date.succ_opt() {
                        crate::app::chrome::scrubber::seek_to_day(tl, site, d);
                    }
                }
            });
            if let Some(d) = archive_day_calendar(ui, tl.date) {
                crate::app::chrome::scrubber::seek_to_day(tl, site, d);
            }
            if ui.button("Browse archive events\u{2026}").clicked() {
                crate::app::browse_archive(ui.ctx());
                ui.close();
            }
        });
}

/// A pill a finger can hit: the state, and a tap goes live.
fn phone_live(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    tl: &crate::timeline::Timeline,
    go_head: &mut bool,
) {
    let live = tl.following && tl.forecast_hour().is_none();
    let (word, color) = if live {
        ("Live", t.live)
    } else {
        ("Archive", t.warn)
    };
    // A pill a finger can hit: the state, and a tap goes live.
    let galley = ui
        .painter()
        .layout_no_wrap(word.to_string(), FontId::proportional(15.0), color);
    let (r, resp) =
        ui.allocate_exact_size(egui::vec2(galley.size().x + 40.0, 38.0), Sense::click());
    ui.painter().rect(
        r,
        8.0,
        t.field,
        Stroke::new(1.0, t.line),
        egui::StrokeKind::Inside,
    );
    ui.painter()
        .circle_filled(egui::pos2(r.left() + 16.0, r.center().y), 5.0, color);
    ui.painter().galley(
        egui::pos2(r.left() + 28.0, r.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    if resp
        .named(if live {
            "Following the newest scan"
        } else {
            "Go live"
        })
        .clicked()
    {
        *go_head = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32) -> Option<DateTime<Utc>> {
        Some(Utc.with_ymd_and_hms(2013, 5, 20, h, m, 0).unwrap())
    }

    #[test]
    fn a_phones_scan_time_reads_as_a_clock_and_an_age() {
        let chicago = Some("America/Chicago".parse().unwrap());
        assert_eq!(phone_clock(at(21, 30).unwrap(), chicago), "4:30 pm");
        assert_eq!(phone_clock(at(21, 30).unwrap(), None), "21:30Z");
        assert_eq!(scan_age(20).as_deref(), Some("now"));
        assert_eq!(scan_age(7 * 60 + 5).as_deref(), Some("7 min ago"));
        assert_eq!(scan_age(3 * 3600 + 300).as_deref(), Some("3 h 05 min ago"));
        assert_eq!(scan_age(90_000), None, "the date says more");
    }

    #[test]
    fn the_axis_marks_each_new_hour_once() {
        let times = [
            at(19, 50),
            at(19, 55),
            at(20, 0),
            at(20, 4),
            None,
            at(21, 2),
        ];
        assert_eq!(
            hour_marks(&times, None),
            [
                (0, "19:00Z".to_string()),
                (2, "20:00Z".into()),
                (5, "21:00Z".into())
            ]
        );
        let chicago = wxdata::tz::site_tz("KTLX");
        let marks = hour_marks(&times, chicago);
        assert_eq!(marks[1], (2, "3 PM".to_string()));
    }

    #[test]
    fn a_slot_and_its_position_round_trip() {
        for n in [1usize, 2, 7, 40] {
            for i in 0..n {
                let x = slot_x(i, n, 10.0, 510.0);
                assert_eq!(slot_at(x, n, 10.0, 510.0), if n == 1 { 0 } else { i });
            }
        }
        // Past either end clamps to the end slots.
        assert_eq!(slot_at(-100.0, 5, 0.0, 100.0), 0);
        assert_eq!(slot_at(900.0, 5, 0.0, 100.0), 4);
    }
}

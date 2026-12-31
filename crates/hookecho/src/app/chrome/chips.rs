//! Transient chrome over the map: toasts, warning banners, info and error chips.

use super::*;
use crate::ui::a11y::Named as _;

// Only collapse provider failures. Warning banners, operation errors and hints remain distinct.
fn provider_failure(t: &Toast) -> bool {
    matches!(t.kind, ToastKind::Error)
        && t.text.contains("unavailable")
        && (t.text.contains(" — ") || t.text.contains("https://") || t.text.contains("list_files("))
}

fn provider_title(toasts: &[&Toast]) -> String {
    let alerts = toasts.iter().any(|t| {
        let text = t.text.to_ascii_lowercase();
        text.contains("alert") || text.contains("warning") || text.contains("watch box")
    });
    if alerts {
        "Alert coverage incomplete".to_owned()
    } else if toasts.len() == 1 {
        let text = &toasts[0].text;
        let label = text
            .split_once("unavailable")
            .map(|(name, _)| name.trim())
            .unwrap_or("");
        if !label.is_empty() && label.len() <= 44 && !label.contains("://") {
            format!("{label} unavailable")
        } else {
            "Weather data unavailable".to_owned()
        }
    } else {
        "Some weather data unavailable".to_owned()
    }
}

fn provider_notice(toasts: &[&Toast]) -> String {
    format!(
        "{} · tap to copy details ({})",
        provider_title(toasts),
        toasts.len()
    )
}

fn record_failure(recent: &mut Vec<Toast>, failure: Toast) {
    recent.retain(|old| old.text != failure.text);
    recent.push(failure);
    if recent.len() > 12 {
        recent.remove(0);
    }
}

// The map rectangle already excludes insets, the open sheet and playback.
// Never let egui push an oversized toast back up across the radar selector.
// Nor over what says that the map is a forecast (`strip`, how far down that reaches).
fn service_slot(map: egui::Rect, tools: f32, strip: Option<f32>) -> Option<egui::Rect> {
    let width = (map.width() - tools - 20.0).min(270.0);
    // The pane's scan freshness label starts immediately below the pill.
    let top = map.top() + super::PHONE_PILL_CLEAR + 36.0;
    let top = top.max(strip.map_or(top, |y| y + 6.0));
    (width >= 176.0 && top + 48.0 + 24.0 <= map.bottom()).then(|| {
        egui::Rect::from_min_size(
            egui::pos2(map.right() - width - 10.0, top),
            egui::vec2(width, 48.0),
        )
    })
}

impl HookEchoApp {
    /// Persistent, session-only notice while the automatic performance guard is active.
    pub(crate) fn quality_chip(&self, ctx: &egui::Context) {
        // On a phone both have the one corner, and a notice says more.
        let cut = &self.views[self.active].map_3d;
        let taken = crate::platform::phone_layout()
            && (!self.toasts.is_empty()
                || self.chrome_rect.height() < 170.0
                || self.point_tool_open()
                || (cut.enabled && cut.inspect));
        if !crate::ui::motion::degraded() || taken {
            return;
        }
        egui::Area::new(egui::Id::new("quality_chip"))
            .constrain_to(self.chrome_rect)
            .anchor(
                egui::Align2::RIGHT_BOTTOM,
                egui::vec2(-14.0, crate::ui::style::LANE_BOTTOM_CHIP),
            )
            .interactable(false)
            .show(ctx, |ui| {
                crate::ui::style::glass(ui, 236)
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgb(235, 180, 70),
                    ))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new("Visual quality reduced")
                                .size(crate::ui::style::FONT_SM)
                                .color(egui::Color32::from_rgb(245, 205, 105)),
                        );
                    });
            });
    }

    /// Show a warning banner, or refresh the matching one already on screen — a repeated event
    /// bumps its clock instead of stacking a duplicate card over the radar.
    pub(crate) fn banner(&mut self, event: String, area: String) {
        // ponytail: linear scan; the lane holds a handful of cards at most.
        if let Some(b) = self
            .warning_banners
            .iter_mut()
            .find(|(e, _, _)| *e == event)
        {
            b.1 = area;
            b.2 = Instant::now();
        } else {
            self.warning_banners.push((event, area, Instant::now()));
        }
    }

    /// Say something happened. Operation results used to reach the user only through the log.
    pub(crate) fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let toast = Toast {
            text: text.into(),
            kind,
            at: Instant::now(),
            retry: None,
        };
        self.push_toast(toast);
    }

    pub(crate) fn push_toast(&mut self, toast: Toast) {
        if self.phone_station() && !self.mobile_chrome_hidden && provider_failure(&toast) {
            record_failure(&mut self.service_failures, toast);
        } else {
            self.toasts.push(toast);
        }
    }

    pub(crate) fn station_services(&mut self, ctx: &egui::Context) {
        if !self.service_details {
            self.service_failures.retain(|t| {
                // One that can be asked for again stays longer.
                t.at.elapsed().as_secs() < if t.retry.is_some() { 900 } else { 60 }
            });
        }
        self.drop_answered();
        let Some(latest) = self.service_failures.last() else {
            self.service_details = false;
            return;
        };
        let age = latest.at.elapsed().as_secs_f32();
        let recent: Vec<_> = self.service_failures.iter().collect();
        let title = provider_title(&recent);
        let id = egui::Id::new("station_services");
        if age < 6.0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
            crate::ui::reader::announce(
                ctx,
                id,
                &format!("{title}. Details in the logo menu"),
                false,
            );
        }
        if age < 6.0
            && !self.service_details
            && self.warning_banners.is_empty()
            && self.archive.bar_h <= 0.0
            && self.toasts.is_empty()
            && !super::phone_tools_open(ctx)
        {
            let strip = crate::app::pane_legends::words_bottom(ctx);
            let tools = super::phone_tools_width(ctx);
            if let Some(slot) = service_slot(self.chrome_rect, tools, strip) {
                egui::Area::new(id)
                    .fixed_pos(slot.min)
                    .constrain(false)
                    .show(ctx, |ui| {
                        ui.set_max_size(slot.size());
                        let button = egui::Button::new(format!("{title} ({}) ›", recent.len()))
                            .fill(egui::Color32::from_rgb(53, 33, 24))
                            .stroke(egui::Stroke::new(
                                1.0,
                                egui::Color32::from_rgb(255, 177, 62),
                            ))
                            .corner_radius(12)
                            .truncate();
                        if ui.add_sized(slot.size(), button).clicked() {
                            self.service_details = true;
                        }
                    });
            }
        }
        if self.service_details {
            let screen = ctx.content_rect();
            let mut clear = false;
            let mut again = None;
            egui::Window::new("Recent service errors")
                .open(&mut self.service_details)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    // With the bar above it, which has the button that closes it.
                    crate::ui::reader::only(ctx, ui.layer_id().id);
                    ui.set_width((screen.width() - 52.0).clamp(140.0, 380.0));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Copy details").clicked() {
                            ctx.copy_text(
                                recent
                                    .iter()
                                    .map(|t| t.text.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            );
                        }
                        clear = ui.button("Clear history").clicked();
                    });
                    egui::ScrollArea::vertical()
                        .max_height(screen.height() * 0.45)
                        .show(ui, |ui| {
                            for failure in recent.iter().rev() {
                                ui.separator();
                                ui.label(format!("{} s ago", failure.at.elapsed().as_secs()));
                                ui.add(egui::Label::new(&failure.text).wrap());
                                if let Some(r) = &failure.retry {
                                    let b = egui::Button::new(format!("Try {} again", r.name()))
                                        .min_size(egui::vec2(48.0, 48.0))
                                        .wrap();
                                    if ui.add(b).clicked() {
                                        again = Some((**r).clone());
                                    }
                                }
                            }
                        });
                });
            if let Some(r) = again {
                self.retry_model(r);
                self.service_details = false;
            }
            if clear {
                self.service_failures.clear();
                self.service_details = false;
            }
        }
    }

    /// Say something once, ever. A hint is for the thing that is discoverable only if somebody
    /// tells you it is there — the ⓘ links, the fact that panes are independent — and it earns
    /// exactly one appearance per install.
    pub(crate) fn hint(&mut self, id: &str, text: &str) {
        if self.settings.hints_seen.iter().any(|s| s == id) {
            return;
        }
        self.settings.hints_seen.push(id.to_string());
        self.settings.save();
        self.toast(ToastKind::Info, text);
    }

    /// Toast stack, below the right-hand control column. Expires after ~4 s, fading out over the
    /// last second; click to dismiss.
    /// ponytail: clock-based fade, no per-toast animation ids.
    pub(crate) fn show_toasts(&mut self, ctx: &egui::Context) {
        const LIFE: f32 = 4.0;
        self.toasts.retain(|t| t.at.elapsed().as_secs_f32() < LIFE);
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let accent = crate::theme::accent(self.settings.theme);
        let mut dismiss = None;
        let phone = crate::platform::phone_layout();
        let failures: Vec<_> = self
            .toasts
            .iter()
            .filter(|t| phone && provider_failure(t))
            .collect();
        let summary = (!failures.is_empty()).then(|| provider_notice(&failures));
        let mut copied = false;
        egui::Area::new(egui::Id::new("toasts"))
            .constrain_to(self.chrome_rect)
            .anchor(
                egui::Align2::RIGHT_TOP,
                egui::vec2(
                    crate::ui::style::LANE_RIGHT_BADGE_X,
                    crate::ui::style::lane_right_badge_y(6),
                ),
            )
            .show(ctx, |ui| {
                for (i, t) in self.toasts.iter().enumerate() {
                    let grouped = phone && provider_failure(t);
                    if grouped && !failures.last().is_some_and(|last| std::ptr::eq(*last, t)) {
                        continue;
                    }
                    let label = if grouped {
                        summary.as_deref().unwrap_or(&t.text)
                    } else {
                        &t.text
                    };
                    let left = LIFE - t.at.elapsed().as_secs_f32();
                    let alpha = left.min(1.0).clamp(0.0, 1.0);
                    // The kind is the border colour and a glyph, not the colour alone
                    // (ROADMAP_NEW Q3): an error toast reads as one at a glance either way.
                    let (stripe, glyph) = match t.kind {
                        ToastKind::Info => (accent, egui_phosphor::regular::INFO),
                        ToastKind::Success => (
                            crate::ui::style::OMEGA_GREEN,
                            egui_phosphor::regular::CHECK_CIRCLE,
                        ),
                        ToastKind::Error => (
                            egui::Color32::from_rgb(220, 90, 90),
                            egui_phosphor::regular::WARNING_CIRCLE,
                        ),
                    };
                    let resp = crate::ui::style::glass(ui, (220.0 * alpha) as u8)
                        .stroke(egui::Stroke::new(1.0, stripe.gamma_multiply(alpha)))
                        .show(ui, |ui| {
                            ui.set_max_width(if phone {
                                let tools = super::phone_tools_width(ctx);
                                (self.chrome_rect.width() - tools - 80.0).clamp(100.0, 320.0)
                            } else {
                                320.0
                            });
                            ui.horizontal_top(|ui| {
                                let icon = ui.label(
                                    egui::RichText::new(glyph)
                                        .size(crate::ui::style::FONT_BASE)
                                        .color(stripe.gamma_multiply(alpha)),
                                );
                                let words = ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(label)
                                            .size(crate::ui::style::FONT_BASE)
                                            .color(
                                                egui::Color32::from_gray(235).gamma_multiply(alpha),
                                            ),
                                    )
                                    .wrap(),
                                );
                                crate::ui::reader::unread(ctx, icon.id);
                                crate::ui::reader::unread(ctx, words.id);
                            });
                        })
                        .response;
                    // Its own id: the frame, which nothing can focus, gives up the focus its id has.
                    let press = resp.id.with("press");
                    let resp = ui.interact(resp.rect, press, egui::Sense::click());
                    let what = if grouped { "" } else { ". Activate to dismiss" };
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
                    });
                    // Read once, when it appears: its words do not change while it is up.
                    crate::ui::reader::announce(ctx, resp.id, &format!("{label}{what}"), false);
                    if resp.clicked() {
                        if grouped {
                            ctx.copy_text(
                                failures
                                    .iter()
                                    .map(|t| t.text.as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n"),
                            );
                            copied = true;
                        } else {
                            dismiss = Some(i);
                        }
                    }
                    ui.add_space(6.0);
                }
            });
        if copied {
            self.toasts.retain(|t| !provider_failure(t));
            self.toast(ToastKind::Success, "Diagnostics copied");
        } else if let Some(i) = dismiss {
            self.toasts.remove(i);
        }
    }

    /// Draw new-warning banners at top-center (auto-expire ~45s; click to dismiss all).
    pub(crate) fn show_warning_banners(&mut self, ctx: &egui::Context) {
        self.warning_banners
            .retain(|(_, _, at)| at.elapsed().as_secs() < 45);
        if self.warning_banners.is_empty() {
            return;
        }
        // Below the phone's pill: the bell in it is the way to the warning itself.
        let pill = if self.phone_station() {
            crate::app::chrome::PHONE_PILL_CLEAR
        } else {
            0.0
        };
        egui::Area::new(egui::Id::new("warning_banners"))
            .constrain_to(self.chrome_rect)
            // Read-only banner that self-expires in 45 s. Interactable layers occlude the map's
            // pinch test (`layer_id_at`), and a banner across the top of a phone screen is exactly
            // where a two-finger gesture lands, so it must not take input.
            .interactable(false)
            .anchor(
                egui::Align2::CENTER_TOP,
                egui::vec2(
                    0.0,
                    crate::ui::style::LANE_TOP_BANNER + pill + self.archive.bar_h,
                ),
            )
            .show(ctx, |ui| {
                // Official warnings first; an experimental marker's card never stands over one.
                let experimental = crate::app::detectors::is_tornado_detection_banner;
                let mut banners: Vec<_> = self.warning_banners.iter().collect();
                banners.sort_by_key(|(event, _, _)| experimental(event));
                for (event, area, at) in banners {
                    let experimental = experimental(event);
                    let (fill, line, icon) = if experimental {
                        (
                            egui::Color32::from_rgb(40, 44, 52),
                            egui::Color32::from_rgb(150, 158, 170),
                            egui_phosphor::regular::INFO,
                        )
                    } else {
                        (
                            egui::Color32::from_rgb(150, 20, 20),
                            egui::Color32::from_rgb(255, 120, 120),
                            egui_phosphor::regular::WARNING,
                        )
                    };
                    let heading = if experimental {
                        event.clone()
                    } else if self.replaying() {
                        // Not one of the replayed day's.
                        format!("Live now: new {event}")
                    } else {
                        format!("New {event}")
                    };
                    // Fade out over the last two seconds instead of vanishing mid-read.
                    let a = ((45.0 - at.elapsed().as_secs_f32()) / 2.0).clamp(0.0, 1.0);
                    let card = egui::Frame::new()
                        .fill(fill.gamma_multiply(a))
                        .stroke(egui::Stroke::new(1.0, line.gamma_multiply(a)))
                        .corner_radius(egui::CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(icon)
                                        .size(16.0)
                                        .color(egui::Color32::WHITE.gamma_multiply(a)),
                                );
                                ui.vertical(|ui| {
                                    let new = ui.label(
                                        egui::RichText::new(&heading)
                                            .strong()
                                            .color(egui::Color32::WHITE.gamma_multiply(a)),
                                    );
                                    crate::ui::reader::unread(ctx, new.id);
                                    if !area.is_empty() {
                                        let at = ui.label(egui::RichText::new(area).small().color(
                                            egui::Color32::from_gray(230).gamma_multiply(a),
                                        ));
                                        crate::ui::reader::unread(ctx, at.id);
                                    }
                                });
                            });
                        });
                    // A new warning cuts in; the same one seen again has the same words, and is
                    // not read again.
                    let words = format!("{heading}. {area}");
                    let id = card.response.id.with("said");
                    let card = ui.interact(card.response.rect, id, egui::Sense::hover());
                    card.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Other, true, &words)
                    });
                    crate::ui::reader::announce(ctx, id, &words, true);
                    ui.add_space(4.0);
                }
            });
        // Fast enough for the fade-out; the banner is only up for 45 s.
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    pub(crate) fn info_chip(&mut self, ctx: &egui::Context) {
        use crate::ui::style;
        use egui_phosphor::regular as ph;
        // Icon, tool name, and what to do with it — an armed tool should look armed, not leave a
        // sentence of instructions as the only sign anything changed.
        let (glyph, name, hint) = match self.tool {
            MapTool::GateInspector => (ph::CROSSHAIR, "Gate inspector", "click a radar gate"),
            MapTool::RadarSuitability => (
                ph::BROADCAST,
                "Radar suitability",
                "click a point to rank nearby radars",
            ),
            MapTool::Measure if self.measure_in_air() => (
                ph::RULER,
                "Measure",
                "click two points on the tilts · PgUp/PgDn moves the last one a tilt",
            ),
            MapTool::Measure => (ph::RULER, "Measure", "click two points"),
            MapTool::Marker => (ph::MAP_PIN, "Drop marker", "click the map"),
            MapTool::CrossSection => (
                ph::CHART_LINE,
                "Cross-section",
                "click two points, drag handles",
            ),
            MapTool::RegionStats => (ph::CHART_SCATTER, "Region statistics", "click two corners"),
            MapTool::Sounding => (ph::THERMOMETER_SIMPLE, "Sounding", "click a point"),
            MapTool::Forecast => (ph::CLOUD_SUN, "Forecast", "click a point"),
            MapTool::Chase => (ph::CROSSHAIR, "Chase", "click your location"),
            MapTool::Route => (ph::PATH, "Route", "click start, stops, destination"),
            MapTool::Climatology => (ph::TORNADO, "Tornado surveys", "click a point"),
            MapTool::Draw => (ph::PENCIL_SIMPLE, "Draw", "drag to scribble"),
            MapTool::StormTrack => (
                ph::ARROW_UP_RIGHT,
                "Storm motion",
                "drag from a storm to where it will be in an hour",
            ),
            MapTool::AlertZone => (
                ph::POLYGON,
                "Watch zone",
                "click each corner · double-click to close",
            ),
            MapTool::Interrogate => ("", "", ""),
        };
        // Nothing armed, nothing to say. The chip used to be a permanent readout of the cursor's
        // lat/lon and the zoom level — numbers nobody was reading, in the corner where the map is.
        if hint.is_empty() {
            return;
        }
        let accent = crate::theme::accent(self.settings.theme);
        // An armed tool changes what a click means, so the cursor says so over the whole map.
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        // Escape disarms, the same way it closes every other transient thing.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.tool = MapTool::Interrogate;
            self.gate_popup = None;
            self.suitability_popup = None;
            return;
        }
        // The phone says it in words of its own (`mobile_tool_hint`), which fit there.
        if self.phone_station() {
            return;
        }
        egui::Area::new(egui::Id::new("info_chip"))
            .constrain_to(self.chrome_rect)
            .anchor(
                egui::Align2::RIGHT_BOTTOM,
                egui::vec2(-14.0, style::LANE_BOTTOM_CHIP),
            )
            // The draw tool's chip carries buttons; the rest are read-only hints that must never
            // swallow a click meant for the map underneath.
            .interactable(self.tool == MapTool::Draw)
            .show(ctx, |ui| {
                style::glass(ui, 238).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(glyph).size(15.0).color(accent));
                        ui.label(
                            egui::RichText::new(name)
                                .size(style::FONT_BASE)
                                .color(accent)
                                .strong(),
                        );
                        ui.label(egui::RichText::new(hint).size(style::FONT_SM).weak());
                        ui.label(
                            egui::RichText::new("· Esc cancels")
                                .size(style::FONT_SM)
                                .weak(),
                        );
                        if self.tool != MapTool::Draw {
                            return;
                        }
                        ui.separator();
                        for c in DRAW_COLORS {
                            let sel = self.draw_color == c;
                            let (rect, resp) = ui
                                .allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::click());
                            let p = ui.painter_at(rect);
                            p.circle_filled(rect.center(), 7.0, c);
                            if sel {
                                p.circle_stroke(
                                    rect.center(),
                                    8.5,
                                    egui::Stroke::new(1.5, egui::Color32::WHITE),
                                );
                            }
                            if resp.clicked() {
                                self.draw_color = c;
                            }
                        }
                        ui.separator();
                        if ui
                            .add_enabled(!self.strokes.is_empty(), egui::Button::new("Undo"))
                            .clicked()
                        {
                            self.strokes.pop();
                        }
                        if ui
                            .add_enabled(!self.strokes.is_empty(), egui::Button::new("Clear"))
                            .clicked()
                        {
                            self.strokes.clear();
                        }
                    });
                });
            });
    }

    /// Top-center chip when a newer release exists: says so, links to the download, dismisses.
    ///
    /// The session's one update check already toasted this, and a toast is four seconds long —
    /// which is how a stale build stays stale. This persists for the session instead. There is no
    /// self-update: the chip's whole job is to send you to the release page.
    ///
    /// ponytail: dismissal is session-only, not a settings field. Re-appearing once per launch is
    /// the point; a "don't tell me about 0.13" preference is a preference nobody asked for.
    pub(crate) fn update_chip(&mut self, ctx: &egui::Context) {
        let crate::ui::about_window::UpdateState::Newer(tag) = self.update_state.clone() else {
            return;
        };
        // A weather warning owns the top lane while it is up. This can wait.
        if self.update_chip_hidden || !self.warning_banners.is_empty() {
            return;
        }
        let accent = crate::theme::accent(self.settings.theme);
        let mut hide = false;
        egui::Area::new(egui::Id::new("update_chip"))
            .constrain_to(self.chrome_rect)
            .anchor(
                egui::Align2::CENTER_TOP,
                egui::vec2(0.0, crate::ui::style::LANE_TOP_BANNER),
            )
            .show(ctx, |ui| {
                crate::ui::style::glass(ui, 236)
                    .stroke(egui::Stroke::new(1.0, accent.gamma_multiply(0.8)))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("HookEcho {tag} is available"))
                                    .size(crate::ui::style::FONT_BASE)
                                    .color(accent),
                            );
                            ui.hyperlink_to(
                                egui::RichText::new("Download").size(crate::ui::style::FONT_BASE),
                                format!("{}/releases/latest", crate::ui::about_window::REPO),
                            );
                            if ui
                                .small_button(egui_phosphor::regular::X)
                                .named("Dismiss until next launch")
                                .clicked()
                            {
                                hide = true;
                            }
                        });
                    });
            });
        self.update_chip_hidden |= hide;
    }

    /// Bottom-center error chip: the active pane's fetch error, auto-hiding after ~6 seconds.
    ///
    /// ponytail: one chip, newest error wins, no toast queue — add a queue if overlapping errors
    /// from different panes turn out to matter.
    pub(crate) fn error_chip(&mut self, ctx: &egui::Context) {
        const HOLD_SECS: f64 = 6.0;
        let now = ctx.input(|i| i.time);
        let phone = crate::platform::phone_layout();
        // On a short map the two lanes meet. Let transient notices finish first.
        if phone
            && self
                .toasts
                .iter()
                .any(|t| t.at.elapsed().as_secs_f32() < 4.0)
        {
            return;
        }
        if let Some(e) = self.views[self.active].error.clone() {
            if self.error_chip.as_ref().is_none_or(|(prev, _)| *prev != e) {
                if self.phone_station()
                    && !self.mobile_chrome_hidden
                    && e.starts_with("list_files(")
                {
                    self.toast(ToastKind::Error, format!("Radar list unavailable — {e}"));
                    // Keep the source key so this frame's persistent error is only recorded once.
                    self.error_chip = Some((e, now - HOLD_SECS - 1.0));
                    return;
                }
                self.error_chip = Some((e, now));
            }
        }
        let Some((msg, since)) = self.error_chip.clone() else {
            return;
        };
        if now - since > HOLD_SECS {
            // Remember the expired message while its source still reports it.
            if self.views[self.active].error.as_ref() != Some(&msg) {
                self.error_chip = None;
            }
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        // On a phone it stands beside the round buttons, not over them.
        let (align, x) = if phone {
            (egui::Align2::RIGHT_BOTTOM, -10.0)
        } else {
            (egui::Align2::CENTER_BOTTOM, 0.0)
        };
        let beside = self.chrome_rect.width() - super::phone_tools_width(ctx) - 46.0;
        let chip = egui::Area::new(egui::Id::new("error_chip"))
            .constrain_to(self.chrome_rect)
            .anchor(align, egui::vec2(x, crate::ui::style::LANE_BOTTOM_CHASE))
            // Interactable so the message can be read and copied: six seconds is not long enough
            // to transcribe a URL out of a failure. The chip is small and sits in the bottom lane,
            // so what it costs the map underneath is that strip.
            .interactable(true)
            .show(ctx, |ui| {
                crate::ui::style::glass(ui, 246)
                    .stroke(egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgb(230, 100, 100).gamma_multiply(0.8),
                    ))
                    .show(ui, |ui| {
                        if phone {
                            ui.set_max_width(beside.max(100.0));
                        }
                        let label = if phone && msg.starts_with("list_files(") {
                            "Radar list unavailable · tap to copy details"
                        } else {
                            msg.as_str()
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(label)
                                    .size(crate::ui::style::FONT_BASE)
                                    .color(egui::Color32::from_rgb(240, 150, 150)),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text("Click to copy")
                    })
            });
        let resp = &chip.inner.inner;
        if resp.hovered() {
            // Hold while it is being read.
            self.error_chip = Some((msg.clone(), now));
        }
        if resp.clicked() {
            ctx.copy_text(msg.clone());
            self.toast(ToastKind::Success, "Error copied");
            self.error_chip = Some((msg, now - HOLD_SECS - 1.0));
        }
    }
}

#[cfg(test)]
mod phone_notice_tests {
    use super::*;

    #[test]
    fn status_fits_the_map_or_moves_to_the_menu() {
        for (w, h) in [(320.0, 568.0), (390.0, 844.0), (844.0, 390.0)] {
            for height in [58.0, 96.0, 145.0, h - 48.0] {
                let map = egui::Rect::from_min_size(egui::pos2(24.0, 46.0), egui::vec2(w, height));
                let slot = service_slot(map, 64.0, None);
                assert_eq!(
                    slot.is_some(),
                    height >= super::super::PHONE_PILL_CLEAR + 108.0
                );
                if let Some(r) = slot {
                    assert!(r.left() >= map.left() + 64.0);
                    assert!(r.top() >= map.top() + super::super::PHONE_PILL_CLEAR + 36.0);
                    assert!(r.bottom() <= map.bottom() - 24.0);
                    assert_eq!(r.height(), 48.0);
                }
                assert!(service_slot(map, w - 100.0, None).is_none());
                // Under the words that say the map is a forecast, or not at all.
                let strip = map.top() + 150.0;
                if let Some(r) = service_slot(map, 64.0, Some(strip)) {
                    assert!(r.top() > strip && r.bottom() <= map.bottom() - 24.0);
                }
            }
        }
    }

    #[test]
    fn service_history_is_bounded_and_repeats_move_to_the_end() {
        let mut recent = Vec::new();
        for i in (0..16).chain([9]) {
            record_failure(
                &mut recent,
                Toast {
                    kind: ToastKind::Error,
                    text: format!("Feed {i} unavailable — timeout"),
                    at: Instant::now(),
                    retry: None,
                },
            );
        }
        assert_eq!(recent.len(), 12);
        assert!(recent[0].text.starts_with("Feed 4 "));
        assert!(recent[11].text.starts_with("Feed 9 "));
    }

    #[test]
    fn failures_preserve_alert_priority_without_drawing_urls() {
        let failure = |text: &str| Toast {
            kind: ToastKind::Error,
            text: text.into(),
            at: Instant::now(),
            retry: None,
        };
        let alerts = failure("Weather alerts unavailable — https://example.org");
        let radar = failure("Archive frame list unavailable — list_files(KTLX)");
        assert!(provider_failure(&alerts) && provider_failure(&radar));
        assert!(!provider_failure(&failure("Unable to save a case")));
        assert_eq!(
            provider_notice(&[&alerts, &radar]),
            "Alert coverage incomplete · tap to copy details (2)"
        );
        assert!(provider_notice(&[&radar]).starts_with("Archive frame list unavailable"));
    }
}

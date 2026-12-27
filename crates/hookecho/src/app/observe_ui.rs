//! The card of the combined view (`observe`): its clock, whose scans there are, what each layer
//! shows and how far that is from the clock, and the labels on the maps.

use super::observe::*;
use super::*;
use crate::ui::a11y::Named as _;
use crate::ui::workstation as ws;
use wxdata::goes_abi::Sector;

const TITLE: &str = "Radar, satellite and lightning";
/// Lightning within this far of the place read, km.
const NEAR_KM: f64 = 25.0;
const SPEEDS: [f32; 4] = [1.0, 2.0, 4.0, 8.0];
const MATCHES: [u16; 5] = [5, 10, 15, 30, 60];

enum Act {
    Play(bool),
    Step(bool),
    Clock(Option<DateTime<Utc>>),
    Arrange,
    Save,
    Open(usize),
    End,
}

/// One layer's line: its name, what it holds, how far from the clock, and what it covers.
struct Row {
    name: String,
    time: String,
    offset: String,
    covers: String,
    value: String,
    good: bool,
}

fn pick<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    t: &ws::Tokens,
    value: &mut T,
    of: &[(&str, T)],
) -> bool {
    let labels: Vec<&str> = of.iter().map(|(l, _)| *l).collect();
    let at = of.iter().position(|(_, v)| v == value).unwrap_or(0);
    let Some(i) = ws::segmented(ui, t, &labels, at) else {
        return false;
    };
    std::mem::replace(value, of[i].1) != of[i].1
}

impl HookEchoApp {
    pub(crate) fn observe_card(&mut self, ctx: &egui::Context) {
        if !self.observe.on || self.obs_mode {
            return;
        }
        let t = self.ws_tokens();
        let phone = crate::platform::phone_layout();
        let room = self.chrome_rect;
        let width = (room.width() - 16.0).min(if phone { 460.0 } else { 480.0 });
        let mut act = None;
        let area = egui::Area::new(egui::Id::new("observe_card"))
            .constrain_to(room)
            .anchor(
                egui::Align2::CENTER_BOTTOM,
                egui::vec2(0.0, if phone { -4.0 } else { -40.0 }),
            )
            .show(ctx, |ui| {
                let frame = ws::card_frame(&t).inner_margin(egui::Margin::symmetric(8, 6));
                frame.show(ui, |ui| {
                    ws::style_scope(ui, &t);
                    if phone {
                        ui.spacing_mut().interact_size.y = 40.0;
                    }
                    ui.set_width(width - 20.0);
                    self.observe_head(ui, &t, &mut act);
                    self.observe_strip(ui, &t, &mut act);
                    self.observe_says(ui, &t);
                    if self.observe.open {
                        ui.separator();
                        let most = room.height() * if phone { 0.42 } else { 0.5 };
                        egui::ScrollArea::vertical()
                            .id_salt("observe_more")
                            .max_height(most)
                            .min_scrolled_height(most)
                            .show(ui, |ui| self.observe_more(ui, &t, &mut act));
                    }
                });
            });
        self.mobile_occlusion.push(area.response.rect);
        let now = ctx.input(|i| i.time);
        match act {
            None => {}
            Some(Act::Play(on)) => self.play_observe(on, now),
            Some(Act::Step(forward)) => self.step_observe(forward),
            Some(Act::Clock(at)) => {
                self.play_observe(false, now);
                self.set_observe_clock(at);
            }
            Some(Act::Arrange) => {
                self.arrange_observe();
                self.settings.save();
            }
            Some(Act::Save) => self.save_observe(),
            Some(Act::Open(i)) => {
                if let Some(ws) = self.settings.workspaces.get(i).cloned() {
                    self.apply_workspace(&ws, ctx);
                }
            }
            Some(Act::End) => self.end_observe(),
        }
    }

    fn observe_head(&mut self, ui: &mut egui::Ui, t: &ws::Tokens, act: &mut Option<Act>) {
        use egui_phosphor::regular as ph;
        let clock = self.observe_clock();
        let playing = self.observe_playing();
        let of = match self.settings.observe.step {
            Step::Radar => "radar",
            Step::Satellite => "satellite",
        };
        ui.horizontal(|ui| {
            let (icon, name) = if playing {
                (ph::PAUSE, "Pause")
            } else {
                (ph::PLAY, "Play every layer")
            };
            if ui.button(icon).named(name).clicked() {
                *act = Some(Act::Play(!playing));
            }
            let back = ui.button(ph::CARET_LEFT);
            if back.named(&format!("Previous {of} scan")).clicked() {
                *act = Some(Act::Step(false));
            }
            let on = ui.add_enabled(clock.is_some(), egui::Button::new(ph::CARET_RIGHT));
            if on.named(&format!("Next {of} scan")).clicked() {
                *act = Some(Act::Step(true));
            }
            let when = match clock {
                Some(at) => crate::timefmt::fmt_date_clock(at, self.active_tz()),
                None => "Live".into(),
            };
            ui.label(ws::text(when, 13.0, t.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(ph::X).named("Close the combined view").clicked() {
                    *act = Some(Act::End);
                }
                let (icon, name) = if self.observe.open {
                    (ph::CARET_DOWN, "Fewer options")
                } else {
                    (ph::SLIDERS_HORIZONTAL, "Layout, imagery and layer times")
                };
                if ui.button(icon).named(name).clicked() {
                    self.observe.open = !self.observe.open;
                }
                if clock.is_some() && ui.button("Live").named("Return to live").clicked() {
                    *act = Some(Act::Clock(None));
                }
            });
        });
    }

    /// Each source's own scans over the hour, and the clock among them.
    fn observe_strip(&mut self, ui: &mut egui::Ui, t: &ws::Tokens, act: &mut Option<Act>) {
        let Some((from, to)) = self.observe.span else {
            return;
        };
        let phone = crate::platform::phone_layout();
        let size = egui::vec2(ui.available_width(), if phone { 48.0 } else { 40.0 });
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        let resp = resp.named("Scans of the hour: drag to move the clock");
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 3.0, t.field);
        let names = 62.0;
        let track = egui::Rect::from_min_max(
            egui::pos2(rect.left() + names, rect.top()),
            egui::pos2(rect.right() - 6.0, rect.bottom()),
        );
        let span = (to - from).num_seconds().max(1) as f32;
        let x_of = |at: DateTime<Utc>| {
            track.left() + track.width() * (at - from).num_seconds() as f32 / span
        };
        let row = rect.height() / 3.0;
        let y = |i: usize| rect.top() + row * (i as f32 + 0.5);
        for (i, name) in ["Radar", "Satellite", "Lightning"].into_iter().enumerate() {
            painter.text(
                egui::pos2(rect.left() + 5.0, y(i)),
                egui::Align2::LEFT_CENTER,
                name,
                egui::FontId::proportional(11.0),
                t.text_dim,
            );
        }
        for (i, step) in [(0, Step::Radar), (1, Step::Satellite)] {
            for at in self.ticks(step) {
                let line = [
                    egui::pos2(x_of(at), y(i) - row * 0.3),
                    egui::pos2(x_of(at), y(i) + row * 0.3),
                ];
                let steps = self.settings.observe.step == step;
                let color = if steps { t.text } else { t.text_dim };
                painter.line_segment(
                    line,
                    egui::Stroke::new(if steps { 2.0 } else { 1.0 }, color),
                );
            }
        }
        if let Some(c) = self.lightning_read().filter(|_| self.show_glm) {
            let bar = egui::Rect::from_x_y_ranges(
                x_of(c.from)..=x_of(c.to).max(x_of(c.from) + 2.0),
                y(2) - 2.5..=y(2) + 2.5,
            );
            painter.with_clip_rect(track).rect_filled(bar, 0.0, t.warn);
        }
        let x = x_of(self.observe_clock().unwrap_or(to));
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(2.0, t.accent),
        );
        if let Some(p) = resp.interact_pointer_pos() {
            let at = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0) * span;
            let at = from + chrono::Duration::seconds(at as i64);
            let ticks = self.ticks(self.settings.observe.step);
            let near = ticks
                .into_iter()
                .min_by_key(|x| (*x - at).num_seconds().abs());
            if near.is_some() && near != self.observe_clock() {
                *act = Some(Act::Clock(near));
            }
        }
    }

    /// The imagery and the lightning in a line each, folded or not.
    fn observe_says(&self, ui: &mut egui::Ui, t: &ws::Tokens) {
        for (idx, layer) in self.imagery_panes() {
            let (line, good) = self.imagery_line(idx, layer);
            let color = if good { t.text } else { t.warn };
            ui.label(ws::text(line, 12.0, color));
        }
        if self.show_glm {
            let (line, good) = self.lightning_line();
            let color = if good { t.text } else { t.warn };
            ui.label(ws::text(line, 12.0, color));
        }
    }

    fn lightning_line(&self) -> (String, bool) {
        let clock = self.observe_clock();
        let Some(c) = self.lightning_read() else {
            return match self.glm_failed(clock) {
                Some(e) => {
                    let why = why(&e);
                    (format!("No lightning for this time: {why}"), false)
                }
                None => ("Lightning: loading".into(), true),
            };
        };
        let (on, _) = self.flashes_seen((0.0, 0.0), 0.0);
        let s = if on == 1 { "" } else { "es" };
        let late = self.lightning_late(&c);
        let note = match (late, clock) {
            (true, None) => ", stopped",
            (true, _) => ", none after that",
            _ => "",
        };
        let window = self.window_words(&c);
        (format!("{on} flash{s} on the map, {window}{note}"), !late)
    }

    fn observe_more(&mut self, ui: &mut egui::Ui, t: &ws::Tokens, act: &mut Option<Act>) {
        let mut changed = false;
        let mut arrange = false;
        let mut prefs = self.settings.observe.clone();
        ui.label(ws::text(TITLE, 13.0, t.text));
        arrange |= pick(
            ui,
            t,
            &mut prefs.layout,
            &[
                ("Side by side", Layout::SideBySide),
                ("Divider", Layout::Divider),
                ("One map", Layout::OneMap),
                ("Three", Layout::Three),
            ],
        );
        if prefs.layout != Layout::Three {
            changed |= pick(
                ui,
                t,
                &mut prefs.imagery,
                &[
                    ("Day or night", Imagery::Auto),
                    ("Visible", Imagery::Visible),
                    ("Infrared", Imagery::Infrared),
                ],
            );
        }
        if let Some((idx, _)) = self.imagery_panes().first() {
            let (layer, sun) = self.band_shown(*idx);
            let sun = if sun >= 0.0 {
                format!("the sun is {sun:.0}\u{b0} up at the middle of the map")
            } else {
                format!("the sun is {:.0}\u{b0} down at the middle of the map", -sun)
            };
            let line = match (prefs.imagery, prefs.layout) {
                (Imagery::Auto, l) if l != Layout::Three => {
                    format!("Showing {}: {sun}.", band_name(layer))
                }
                _ if sun.contains("down") => format!("Visible is dark: {sun}."),
                _ => format!("{}.", sun.replacen('t', "T", 1)),
            };
            ui.label(ws::text(line, 11.5, t.text_dim));
        }
        let mut opacity = self.imagery_opacity() * 100.0;
        ui.horizontal(|ui| {
            ui.label("Imagery opacity");
            let slider = egui::Slider::new(&mut opacity, 10.0..=100.0);
            if ui.add(slider.suffix("%").fixed_decimals(0)).changed() {
                self.set_imagery_opacity(opacity / 100.0);
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Step by");
            changed |= pick(
                ui,
                t,
                &mut prefs.step,
                &[
                    ("Radar scans", Step::Radar),
                    ("Satellite scans", Step::Satellite),
                ],
            );
            egui::ComboBox::from_id_salt("observe_speed")
                .selected_text(format!("{:.0} a second", prefs.speed))
                .show_ui(ui, |ui| {
                    for s in SPEEDS {
                        let label = format!("{s:.0} a second");
                        changed |= ui.selectable_value(&mut prefs.speed, s, label).changed();
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Satellite within");
            let within = &mut self.settings.time_mismatch_minutes;
            egui::ComboBox::from_id_salt("observe_match")
                .selected_text(format!("{within} min"))
                .show_ui(ui, |ui| {
                    for m in MATCHES {
                        changed |= ui.selectable_value(within, m, format!("{m} min")).changed();
                    }
                });
            ui.label("of the clock, or blank");
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("From");
            let west = &mut self.settings.goes_satellite_west;
            changed |= pick(ui, t, west, &[("GOES-East", false), ("GOES-West", true)]);
            let sector = &mut self.settings.goes_sector;
            egui::ComboBox::from_id_salt("observe_sector")
                .selected_text(sector.label())
                .show_ui(ui, |ui| {
                    for s in Sector::ALL {
                        changed |= ui.selectable_value(sector, s, s.label()).changed();
                    }
                });
        });
        if let Some(note) = self.goes_sector_note() {
            ui.label(ws::text(note, 11.5, t.text_dim));
        }
        if crate::ui::style::toggle(ui, &mut prefs.lightning, "Lightning (GOES GLM)").changed() {
            self.show_glm = prefs.lightning;
            changed = true;
        }
        if prefs.layout != Layout::OneMap
            && crate::ui::style::toggle(ui, &mut prefs.linked, "Every pane on one time").changed()
        {
            self.link_times = prefs.linked;
            changed = true;
        }
        if changed || arrange {
            self.settings.observe = prefs;
            self.settings.save();
        }
        if arrange {
            *act = Some(Act::Arrange);
        }
        ui.separator();
        self.observe_table(ui, t);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Save this view").clicked() {
                *act = Some(Act::Save);
            }
            let saved = self.settings.workspaces.iter().enumerate();
            for (i, w) in saved.filter(|(_, w)| w.extra.contains_key("observe")) {
                let open = ui.button(w.name.as_str());
                if open.named(&format!("Open {}", w.name)).clicked() {
                    *act = Some(Act::Open(i));
                }
            }
        });
    }

    /// What every layer reads at one place: under the pointer, the pinned point, or the middle.
    fn observe_table(&mut self, ui: &mut egui::Ui, t: &ws::Tokens) {
        let c = self.views[0].camera.center;
        let middle = crate::render::mercator::world_to_lonlat(c.0, c.1);
        let pinned = self.layer_probe_pin.map(|(_, lon, lat)| (lon, lat));
        let hovered = self.linked_probe.map(|(_, at)| at);
        let (at, of) = match (pinned, hovered) {
            (Some(p), _) => (p, "the pinned point"),
            (_, Some(p)) => (p, "the pointer"),
            _ => (middle, "the middle of the map"),
        };
        let ns = if at.1 < 0.0 { 'S' } else { 'N' };
        let ew = if at.0 < 0.0 { 'W' } else { 'E' };
        let place = format!("{:.2}\u{b0}{ns} {:.2}\u{b0}{ew}", at.1.abs(), at.0.abs());
        ui.label(ws::text(format!("At {of}, {place}"), 12.0, t.text_dim));
        for r in self.observe_rows(at) {
            ui.horizontal_wrapped(|ui| {
                ui.label(ws::text(&r.name, 12.5, t.text));
                ui.label(ws::text(&r.value, 12.5, t.accent));
            });
            let color = if r.good { t.text_dim } else { t.warn };
            let line = [r.time, r.offset, r.covers];
            let line: Vec<&str> = line
                .iter()
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .collect();
            ui.label(ws::text(line.join(" \u{b7} "), 11.5, color));
        }
    }

    fn observe_rows(&mut self, at: (f64, f64)) -> Vec<Row> {
        let tz = self.active_tz();
        let clock = self.observe_clock();
        let seconds = |x: DateTime<Utc>| crate::timefmt::fmt_clock(x, tz, true);
        let mut rows = Vec::new();
        // The radar, by the tilt on screen.
        let shown = self.views[0].displayed_radar_time();
        let site = self.views[0].site.clone();
        let place = site.as_deref().and_then(wxdata::sites::site_by_id);
        let place = place.map(|s| [f64::from(s.longitude), f64::from(s.latitude)]);
        let far = place.map(|p| crate::geo::great_circle([at.0, at.1], p).0);
        let name = site.unwrap_or_else(|| "No radar".into());
        let read = shown
            .is_some()
            .then(|| self.layer_probe_lines(0, at.0, at.1));
        let read = read.and_then(|lines| lines.into_iter().next());
        let within = chrono::Duration::minutes(self.settings.time_mismatch_minutes.into());
        rows.push(Row {
            name: match &read {
                Some(l) => format!("{name} {}", l.layer),
                None => name,
            },
            value: read.map_or(String::new(), |l| l.value),
            time: shown.map_or_else(|| "no scan loaded".into(), &seconds),
            offset: shown.map_or(String::new(), |x| against(x, clock)),
            covers: far.map_or(String::new(), |km| {
                self.distance_words(km, "from the radar")
            }),
            good: shown.is_some_and(|x| clock.is_none_or(|c| (x - c).abs() <= within)),
        });
        for (idx, layer) in self.imagery_panes() {
            let state = self.sat_shown(idx, layer);
            let sector = self.goes_sector_for_pane(idx);
            let held = self.field_state_for(idx, layer);
            let grid = held.and_then(|s| s.grid.as_ref());
            let inside = grid.is_some_and(|g| {
                (g.lon_west..=g.lon_east).contains(&at.0)
                    && (g.lat_south..=g.lat_north).contains(&at.1)
            });
            let (line, good) = self.imagery_line(idx, layer);
            let Sat::Shown(x) = state else {
                let said = line
                    .split_once(": ")
                    .map_or(line.clone(), |(_, s)| s.into());
                rows.push(Row {
                    name: format!("{} {}", self.sat_name(), band_name(layer)),
                    value: String::new(),
                    time: said,
                    offset: String::new(),
                    covers: String::new(),
                    good,
                });
                continue;
            };
            let probe = self.grid_probe_row(idx, layer, at.0, at.1);
            rows.push(Row {
                name: format!("{} {}", self.sat_name(), band_name(layer)),
                value: probe.value.unwrap_or_default(),
                time: seconds(x),
                offset: against(x, clock),
                covers: format!(
                    "{}, {}",
                    sector.label(),
                    if inside {
                        "covers this place"
                    } else {
                        "does not reach this place"
                    }
                ),
                good: good && inside,
            });
        }
        if self.show_glm {
            let (line, good) = self.lightning_line();
            let near = self.flashes_seen(at, NEAR_KM).1;
            let c = self.lightning_read();
            let within = self.distance_words(NEAR_KM, "");
            rows.push(Row {
                name: "Lightning (GOES GLM)".into(),
                value: c.map_or(String::new(), |_| {
                    format!("{near} within {}", within.trim())
                }),
                time: c.map_or(line, |c| self.window_words(&c)),
                offset: c.map_or(String::new(), |c| {
                    format!(
                        "{} long, ends {}",
                        how_long(c.to - c.from),
                        against(c.to, clock)
                    )
                }),
                covers: c.map_or(String::new(), |c| {
                    let sats = if c.west {
                        "GOES-East and West"
                    } else {
                        "GOES-East"
                    };
                    match c.missing {
                        0 => format!("{sats}, {} files, none missing", c.files),
                        n => format!("{sats}, {} files, {n} missing", c.files),
                    }
                }),
                good: good && c.is_none_or(|c| c.missing == 0),
            });
        }
        if let Some(e) = self.listing_error() {
            rows.push(Row {
                name: "Satellite scan list".into(),
                value: String::new(),
                time: format!("not read: {e}"),
                offset: "trying again".into(),
                covers: String::new(),
                good: false,
            });
        }
        rows
    }

    fn distance_words(&self, km: f64, what: &str) -> String {
        if self.metric() {
            format!("{km:.0} km {what}")
        } else {
            format!("{:.0} mi {what}", km / 1.609_344)
        }
    }

    fn save_observe(&mut self) {
        let mut ws = self.capture_workspace();
        let n = self.settings.workspaces.iter();
        let n = n.filter(|w| w.extra.contains_key("observe")).count() + 1;
        ws.name = format!("Radar and satellite {n}");
        let said = format!("Saved as \u{201c}{}\u{201d}", ws.name);
        self.settings.workspaces.push(ws);
        self.settings.save();
        self.toast(ToastKind::Success, said);
    }

    /// Say on each map with imagery which scan it is, and why when there is none.
    pub(super) fn paint_observe_labels(&mut self, ui: &egui::Ui, rects: &[egui::Rect]) {
        if !self.observe.on {
            return;
        }
        self.observe.rects = rects.to_vec();
        for (idx, layer) in self.imagery_panes() {
            let Some(rect) = rects.get(idx).filter(|r| r.left() > -1.0e4) else {
                continue; // under the divider, which has its own label
            };
            let (line, good) = self.imagery_line(idx, layer);
            let color = if good {
                egui::Color32::WHITE
            } else {
                egui::Color32::from_rgb(255, 197, 92)
            };
            let painter = ui.painter_at(*rect);
            let font = egui::FontId::proportional(12.0);
            let scale = if idx == 0 { 90.0 } else { 20.0 };
            let galley = painter.layout(line, font, color, rect.width() - scale);
            let phone_top = if idx == 0 && crate::platform::phone_layout() {
                76.0
            } else if idx == 0 {
                34.0
            } else {
                8.0
            };
            let at = rect.left_top() + egui::vec2(10.0, phone_top);
            let back = egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(5.0, 3.0));
            painter.rect_filled(back, 3.0, egui::Color32::from_black_alpha(190));
            painter.galley(at, galley, color);
        }
    }
}

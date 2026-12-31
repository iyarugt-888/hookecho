//! Chasing: your position and its HUD, and the max-value trail with its
//! export. Moved out of `app.rs` unchanged (ROADMAP_2 §7).

use super::*;

impl HookEchoApp {
    /// Chase-mode follow-me: when the tracked position changes, hand the active pane off to the
    /// nearest NEXRAD site and recenter on the position. Applied once per position change.
    pub(crate) fn apply_chase(&mut self) {
        // Drain any live gpsd fixes into the tracked position (newest wins).
        if let Some(rx) = &self.gps_rx {
            let was = self.gps_health;
            let mut latest = None;
            while let Ok(report) = rx.try_recv() {
                let fix = self.gps_health.take(report, crate::share::now());
                latest = fix.or(latest);
            }
            if let Some(f) = latest {
                self.chase_pos = Some((f.lon, f.lat));
                // The chase log records every fix the app receives, whether or not follow-me is
                // driving the camera: the track is what you did, not what the map did.
                if self.settings.chase_log {
                    self.chase_track.push(f.lon, f.lat, f.at);
                }
            }
            let now = self.gps_health;
            if now.lost {
                self.gps_rx = None; // so that it can be connected again
            }
            if now.denied && !was.denied {
                self.toast(
                    ToastKind::Error,
                    "Location is not allowed, so your position is not updated. Allow it in the \
                     system settings, or set a place with the Chase tool.",
                );
            } else if now.lost && !was.lost {
                self.toast(
                    ToastKind::Error,
                    "GPS connection lost. Your position is no longer updated.",
                );
            }
        }
        if !self.chase_mode {
            self.chase_applied = None;
            return;
        }
        let Some((lon, lat)) = self.chase_pos else {
            return;
        };
        if self.chase_applied == Some((lon, lat)) {
            return;
        }
        if let Some(site) = crate::geo::nearest_site_id(lon, lat) {
            let zoom = self.views[self.active].camera.zoom.max(8.0);
            self.goto_view(&site, lon, lat, zoom, None);
        }
        self.chase_applied = Some((lon, lat));
        self.warm_next_site();
    }

    /// How old the tracked position is, seconds; `None` when there is none or it was set by hand.
    pub(crate) fn here_age_s(&self) -> Option<i64> {
        self.gps_health.age_s(self.chase_pos?, crate::share::now())
    }

    /// The tracked position while it can stand for where you are now.
    pub(crate) fn here_now(&self) -> Option<(f64, f64)> {
        let old = self.here_age_s().is_some_and(|s| s > crate::gps::OLD_S);
        self.chase_pos.filter(|_| !old)
    }

    /// `name`, with the position's age once it is old: "You, 4 min ago".
    pub(crate) fn here_name(&self, name: &str) -> String {
        match self.here_age_s().filter(|s| *s > crate::gps::OLD_S) {
            Some(s) => format!("{name}, {} ago", crate::gps::age_words(s)),
            None => name.to_string(),
        }
    }

    /// Chase HUD: the storm-relative numbers a chaser in motion actually needs — where the storm
    /// is, how close it will come and when, and which way to drive to get off its path. Display
    /// only; the arrival cones and NWS warnings already own the alarms.
    pub(crate) fn chase_hud(&mut self, ctx: &egui::Context) {
        let metric = self.metric();
        if !self.chase_mode {
            return;
        }
        let Some((lon, lat)) = self.chase_pos else {
            return;
        };
        let me = [lon, lat];
        // From where you were some minutes ago, nothing here is about you.
        let old = self.here_age_s().filter(|s| *s > crate::gps::OLD_S);
        // Prefer the cell the camera is following, else the nearest tracked cell within 300 km.
        let cell = match &self.follow_cell {
            Some((_, c, _)) => Some(c.clone()),
            None => nearest_cell(self.live_storm_cells(), lon, lat, 300.0).cloned(),
        };
        let Some(c) = cell else { return };
        let (km, bearing) = crate::geo::great_circle(me, [c.lon, c.lat]);
        let dir = c.mvt_deg.unwrap_or(0.0) as f64;
        let kt = c.mvt_kt.unwrap_or(0.0) as f64;
        let (close_km, close_min) =
            crate::geo::closest_approach([c.lon, c.lat], dir, kt, me, 120.0);
        let escape = crate::geo::escape_bearing([c.lon, c.lat], dir, me);
        // Spoken position updates: only while chasing, only when the picture has actually
        // changed, and never more than once a minute — a voice that repeats itself is a voice the
        // user turns off. Reported in whole miles, so a storm parked in place says nothing.
        if old.is_none() && self.settings.speak_position && !self.settings.mute_alerts {
            let whole = if metric {
                km.round() as i32
            } else {
                (km / crate::geo::KM_PER_MILE).round() as i32
            };
            let fresh = self.spoke_pos.is_none_or(|(t, m)| {
                m != whole && t.elapsed() >= std::time::Duration::from_secs(60)
            });
            if fresh {
                self.spoke_pos = Some((Instant::now(), whole));
                crate::speech::speak(&wxdata::spoken::position_script(
                    // "Cell O7", not the bare id — a synthesizer reading "O7" alone is a noise.
                    &if c.id.is_empty() {
                        c.title.clone()
                    } else {
                        format!("Cell {}", c.id)
                    },
                    bearing as f32,
                    km,
                    c.mvt_deg,
                    metric,
                ));
            }
        }
        // Urgent when the storm will be on top of you soon. The threshold stays in kilometres
        // whatever the card reads in: five miles of warning is five miles of warning in Bavaria.
        let urgent = old.is_none() && close_km < 8.05 && close_min < 20.0;
        let accent = crate::theme::accent(self.settings.theme);
        let red = egui::Color32::from_rgb(230, 70, 70);
        let inset_bottom = (ctx.viewport_rect().bottom() - ctx.content_rect().bottom()).max(0.0);
        // Android floats the bottom card at the same edge; sit above it.
        let dy = if crate::platform::phone_layout() {
            -(inset_bottom + 190.0)
        } else {
            // Above the product pill, which owns the bottom-left corner.
            crate::ui::style::LANE_BOTTOM_CHASE
        };
        egui::Area::new(egui::Id::new("chase_hud"))
            .constrain_to(self.chrome_rect)
            // Pure readout — never take input, or it kills pinch over its corner of the map.
            .interactable(false)
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(14.0, dy))
            .show(ctx, |ui| {
                let frame = mobile::glass(ui, 244).stroke(egui::Stroke::new(
                    if urgent { 2.0 } else { 1.0 },
                    if urgent {
                        red
                    } else {
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 22)
                    },
                ));
                frame.show(ui, |ui| {
                    ui.set_width(226.0);
                    let head = if c.id.is_empty() {
                        "Storm".to_string()
                    } else {
                        format!("Storm {}", c.id)
                    };
                    ui.label(
                        egui::RichText::new(head)
                            .size(14.0)
                            .strong()
                            .color(if urgent { red } else { accent }),
                    );
                    let row = |ui: &mut egui::Ui, k: &str, v: String| {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(k)
                                    .size(12.0)
                                    .color(egui::Color32::from_gray(160)),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(v)
                                            .size(13.0)
                                            .strong()
                                            .color(egui::Color32::from_gray(235)),
                                    );
                                },
                            );
                        });
                    };
                    if let Some(s) = old {
                        let why = self.gps_health.why().unwrap_or("no newer GPS fix");
                        let said = format!(
                            "Your position is {} old: {why}. How close it comes is not worked out.",
                            crate::gps::age_words(s)
                        );
                        ui.label(egui::RichText::new(said).size(12.0).color(red));
                    }
                    row(
                        ui,
                        if old.is_some() { "From there" } else { "Now" },
                        format!(
                            "{} {} ({:.0}°)",
                            crate::geo::fmt_distance(km, metric, 1),
                            cardinal(bearing),
                            bearing
                        ),
                    );
                    if old.is_some() {
                        // Neither how close nor which way out.
                    } else if kt > 1.0 {
                        row(
                            ui,
                            "Closest",
                            format!(
                                "{} in {close_min:.0} min",
                                crate::geo::fmt_distance(close_km, metric, 1)
                            ),
                        );
                        row(
                            ui,
                            "Escape",
                            format!("{} ({:.0}°)", cardinal(escape), escape),
                        );
                        row(ui, "Motion", format!("{} at {kt:.0} kt", cardinal(dir)));
                    } else {
                        row(ui, "Motion", "stationary".into());
                    }
                    if let Some(site) = crate::geo::nearest_site_id(lon, lat) {
                        row(ui, "Radar", site);
                    }
                });
            });
        if urgent {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        } else if self.here_age_s().is_some() {
            // With no fix nothing else may draw again, and the age has to go on.
            ctx.request_repaint_after(std::time::Duration::from_secs(10));
        }
    }

    /// Write the current max/min trail out (ROADMAP_NEW C2): as a GeoTIFF of its values on a
    /// lat/lon grid, as GeoJSON outlines of the path at the pane's value threshold — or, with
    /// none set, at [`trail_outline_level`] for the product — or as a GeoTIFF on the same grid of
    /// how many minutes before the trail's end each cell's value was scanned
    /// (roadmaps/radar-analysis R4's contributor export).
    pub(crate) fn export_trail(&mut self, kind: crate::ui::layer_options::TrailExport) {
        use crate::ui::layer_options::TrailExport;
        let raster = kind != TrailExport::Outline;
        use wxdata::extrema::Extremum;
        let threshold = self.views[self.active].active_threshold();
        let Some(state) = self.trail.as_ref() else {
            self.toast(
                ToastKind::Error,
                "No trail yet \u{2014} turn on the Max/min trail layer",
            );
            return;
        };
        let (keep, window, moment) = (state.key.keep, state.key.window_min, state.key.moment());
        // The trail's own time: the playhead it is computed as of, never the wall clock.
        let shown = state.shown.as_ref().zip(
            state
                .anchor
                .and_then(|a| chrono::DateTime::from_timestamp(a, 0)),
        );
        let Some((shown, time)) = shown else {
            self.toast(ToastKind::Error, "The trail has nothing to export yet");
            return;
        };
        let coverage = shown.coverage;
        let Some(grid) = wxdata::derived::sweep_grid(&shown.sweep, time) else {
            self.toast(ToastKind::Error, "The trail has nothing to export yet");
            return;
        };
        let span = |t: i64| {
            chrono::DateTime::from_timestamp(t, 0).map_or_else(String::new, |t| t.to_rfc3339())
        };
        let what = match keep {
            Extremum::Max => "max",
            Extremum::Min => "min",
        };
        let slug = format!(
            "trail-{}-{what}-{window}min-{}{}",
            moment.short_name().to_lowercase(),
            time.format("%Y%m%dT%H%MZ"),
            if kind == TrailExport::Contributors {
                "-contributors"
            } else {
                ""
            }
        );
        let (bytes, ext, count) = if kind == TrailExport::Contributors {
            let ages = shown.contributor_grid(&grid, time.timestamp());
            let desc = format!(
                "HookEcho {what} {} trail contributors, {window} min ending {} | minutes before \
                 the end that each cell's value was scanned, NaN where none | {} frames {}..{}, \
                 {} missing",
                moment.short_name(),
                time.to_rfc3339(),
                coverage.frames,
                span(coverage.from),
                span(coverage.to),
                coverage.missing
            );
            match wxdata::geotiff::write(&ages, &desc) {
                Some(b) => (b, "tif", None),
                None => {
                    self.toast(
                        ToastKind::Error,
                        "Could not encode the trail's contributors",
                    );
                    return;
                }
            }
        } else if raster {
            let desc = format!(
                "HookEcho {what} {} trail, {window} min ending {} | {} frames {}..{}, {} missing, \
                 {} s of the window without history | physical values, no age fade",
                moment.short_name(),
                time.to_rfc3339(),
                coverage.frames,
                span(coverage.from),
                span(coverage.to),
                coverage.missing,
                coverage.short_s
            );
            match wxdata::geotiff::write(&grid, &desc) {
                Some(b) => (b, "tif", None),
                None => {
                    self.toast(ToastKind::Error, "Could not encode the trail");
                    return;
                }
            }
        } else {
            let level = threshold.unwrap_or_else(|| trail_outline_level(moment, keep));
            let rings = wxdata::extrema::outline(&grid, level, keep);
            let features: Vec<wxdata::gis::GisFeature> = rings
                .into_iter()
                .map(|r| wxdata::gis::GisFeature {
                    id: None,
                    geometry: wxdata::gis::Geometry::LineString(
                        r.into_iter().map(|(x, y)| [x, y]).collect(),
                    ),
                    properties: serde_json::json!({
                        "hookecho": "trail-outline",
                        "product": moment.short_name(),
                        "keep": what,
                        "level": level,
                        "window_min": window,
                        "ending_utc": time.to_rfc3339(),
                        "frames": coverage.frames,
                        "first_frame_utc": span(coverage.from),
                        "last_frame_utc": span(coverage.to),
                        "missing_volumes": coverage.missing,
                        "window_without_history_s": coverage.short_s,
                    })
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
                })
                .collect();
            let n = features.len();
            if n == 0 {
                self.toast(
                    ToastKind::Error,
                    format!("Nothing in the trail reaches {level:.2} \u{2014} lower the threshold"),
                );
                return;
            }
            (
                wxdata::gis::to_geojson(&features).into_bytes(),
                "geojson",
                Some(n),
            )
        };
        match crate::dialog::save_bytes(&format!("{slug}.{ext}"), ext, &bytes) {
            crate::dialog::Saved::Where(w) => self.toast(
                ToastKind::Success,
                match count {
                    Some(n) => format!("Trail outline ({n} shapes) saved to {w}"),
                    None => format!("Trail saved to {w}"),
                },
            ),
            crate::dialog::Saved::Failed(e) => {
                self.toast(ToastKind::Error, format!("Trail export failed: {e}"))
            }
            crate::dialog::Saved::Cancelled => {}
        }
    }
}

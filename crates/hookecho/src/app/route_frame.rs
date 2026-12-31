//! The route planner's per-frame work: the route window, its fetches and the warnings it crosses.
//! Moved out of `app.rs` unchanged (ROADMAP_2 §7).

use super::*;

/// Forecast composite reflectivity at or above this on the route is reported: thunderstorm echo
/// in the HRRR (ROADMAP_NEW L3).
const FORECAST_DBZ: f32 = 40.0;
/// Forecast 2-5 km updraft helicity at or above this on the route is reported: a rotating storm's
/// track in the HRRR, the threshold the HREF's own rotation probabilities use.
const FORECAST_UH: f32 = 75.0;
/// The forecast is checked at most this far ahead (minutes), or to the route's end if sooner.
const FORECAST_HORIZON_MIN: u16 = 120;

type Frames = Result<(DateTime<Utc>, Vec<wxdata::mrms::MrmsField>), String>;
/// What a fetch was for, then the reflectivity frames and the rotation-track frames.
type ForecastResult = ((u64, i64), Frames, Frames);

/// The HRRR frames behind the forecast along the route, and the fetch for them.
#[derive(Default)]
pub(crate) struct RouteForecast {
    rx: Option<std::sync::mpsc::Receiver<ForecastResult>>,
    /// The (route generation, quarter-hour) last asked for, so a failure waits for the next one.
    asked: Option<(u64, i64)>,
    /// The (route generation, quarter-hour) the held frames, or the error, were fetched for.
    key: Option<(u64, i64)>,
    run: Option<DateTime<Utc>>,
    /// Valid-time frames cropped to the route, all from `run`.
    frames: Vec<wxdata::mrms::MrmsField>,
    error: Option<String>,
    /// The HRRR's hourly rotation tracks (max 2-5 km UH), each timed at its hour's middle.
    uh_run: Option<DateTime<Utc>>,
    uh_frames: Vec<wxdata::mrms::MrmsField>,
    uh_error: Option<String>,
    /// Bumped whenever the frames or the error change, so the exposure is recomputed.
    generation: u64,
}

/// What the forecast check says, worked out with the rest of the exposure.
#[derive(Default)]
pub(crate) struct ForecastLines {
    pub spans: Vec<String>,
    pub summary: Option<String>,
}

impl HookEchoApp {
    /// The route window's per-frame work: take a finished fetch, work out progress and exposure
    /// along the chosen route, draw the window, and act on what it asks.
    pub(crate) fn route_frame(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.route_rx {
            if let Ok(res) = rx.try_recv() {
                self.route_rx = None;
                let w = &mut self.route_window;
                w.busy = false;
                match res {
                    Ok(routes) => {
                        w.routes = routes;
                        w.selected = 0;
                    }
                    Err(e) => {
                        w.routes.clear();
                        w.error = Some(e);
                    }
                }
                w.generation += 1;
            }
        }
        if let Some(rx) = &self.route_forecast.rx {
            if let Ok((key, res, uh)) = rx.try_recv() {
                let f = &mut self.route_forecast;
                f.rx = None;
                f.key = Some(key);
                match res {
                    Ok((run, frames)) => {
                        f.run = Some(run);
                        f.frames = frames;
                        f.error = None;
                    }
                    Err(e) => {
                        f.run = None;
                        f.frames.clear();
                        f.error = Some(e);
                    }
                }
                match uh {
                    Ok((run, frames)) => {
                        f.uh_run = Some(run);
                        f.uh_frames = frames;
                        f.uh_error = None;
                    }
                    Err(e) => {
                        f.uh_run = None;
                        f.uh_frames.clear();
                        f.uh_error = Some(e);
                    }
                }
                f.generation += 1;
            }
        }
        if !self.route_window.open {
            return;
        }
        let route = self
            .route_window
            .routes
            .get(self.route_window.selected)
            .cloned();
        // Progress from the chase position, when it is on (or within 2 km of) the route.
        let along = route
            .as_ref()
            .zip(self.here_now())
            .and_then(|(r, (lon, lat))| {
                let (m, off) = wxdata::route::progress(&r.coords, [lon, lat])?;
                (off < 2_000.0).then_some(m)
            });
        let remaining = route.as_ref().zip(along).map(|(r, m)| {
            let total = wxdata::route::cumulative_m(&r.coords)
                .last()
                .copied()
                .unwrap_or(1.0);
            let left = (total - m).max(0.0);
            (left / 1000.0, r.duration_s * left / total.max(1.0))
        });
        // The HRRR forecast along the route (L3): live only, refetched each quarter-hour (a new
        // run, and the window moving on) or when the route changes.
        let live = self.view_target_time().is_none();
        let forecast_key = route
            .as_ref()
            .filter(|_| self.settings.route_forecast && live)
            .map(|_| (self.route_window.generation, Utc::now().timestamp() / 900));
        match (forecast_key, route.as_ref()) {
            (Some(key), Some(r))
                if self.route_forecast.rx.is_none() && self.route_forecast.asked != Some(key) =>
            {
                let (mut w, mut s, mut e, mut n) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
                for p in &r.coords {
                    (w, s, e, n) = (w.min(p[0]), s.min(p[1]), e.max(p[0]), n.max(p[1]));
                }
                let bbox = [w - 0.25, s - 0.25, e + 0.25, n + 0.25];
                let ahead_s = remaining.map_or(r.duration_s, |(_, s)| s);
                let horizon = ((ahead_s / 60.0).ceil() as u16).clamp(15, FORECAST_HORIZON_MIN);
                let (tx, rx) = std::sync::mpsc::channel();
                self.route_forecast.rx = Some(rx);
                self.route_forecast.asked = Some(key);
                let (http, now) = (self.http.clone(), Utc::now());
                self.spawner.spawn(async move {
                    let res = wxdata::route::fetch_forecast_frames(&http, now, bbox, horizon)
                        .await
                        .map_err(|e| format!("{e:#}"));
                    // The rotation tracks on their own: a failure there leaves the echo check.
                    let uh = wxdata::route::fetch_uh_frames(&http, now, bbox, horizon)
                        .await
                        .map_err(|e| format!("{e:#}"));
                    let _ = tx.send((key, res, uh));
                });
            }
            (None, _) if self.route_forecast.asked.is_some() => {
                let generation = self.route_forecast.generation + 1;
                self.route_forecast = RouteForecast {
                    generation,
                    ..Default::default()
                };
            }
            _ => {}
        }
        let key = (
            self.route_window.generation,
            self.overlay_gen,
            (along.unwrap_or(0.0) / 100.0) as i64,
            self.live_storm_cells().len(),
            // Lightning and the fields refresh by the minute.
            Utc::now().timestamp() / 60,
            (
                self.active,
                self.model_target_time(self.active),
                [
                    crate::render::FieldLayer::ReflLowestAlt,
                    crate::render::FieldLayer::Mesh,
                    crate::render::FieldLayer::Qpe1h,
                    crate::render::FieldLayer::FlashFlood,
                ]
                .into_iter()
                .filter_map(|layer| {
                    let context = self.selected_mrms_context_for(self.active, layer)?;
                    let generation = self
                        .mrms_fields
                        .get(&context)
                        .map_or(0, |slot| slot.generation);
                    Some((context, generation))
                })
                .collect(),
            ),
            self.route_forecast.generation,
        );
        if self.route_exposure.0 != key {
            // Warnings and watches in effect now: every overlay polygon that carries an alert.
            let alerts: Vec<(&str, Vec<Vec<[f64; 2]>>)> = self
                .overlays
                .iter()
                .filter_map(|f| Some((f.alert.as_ref()?.event.as_str(), f.rings.clone())))
                .collect();
            let polys: Vec<Vec<Vec<[f64; 2]>>> = alerts.iter().map(|(_, r)| r.clone()).collect();
            let hits = route
                .as_ref()
                .map(|r| wxdata::route::exposure(r, &polys, along.unwrap_or(0.0)))
                .unwrap_or_default();
            // One line per kind of alert: the nearest of each.
            let mut lines: Vec<(String, f64, f64, bool)> = Vec::new();
            for h in hits {
                let what = alerts[h.polygon].0.to_string();
                if !lines.iter().any(|(w, ..)| *w == what) {
                    lines.push((what, h.at_m / 1000.0, h.at_s, true));
                }
            }
            if let Some(r) = route.as_ref() {
                let from = along.unwrap_or(0.0);
                // Heavy echo from a displayed MRMS reflectivity grid that matches the view's time.
                use crate::render::FieldLayer as FL;
                let grid = [FL::Mosaic, FL::ReflLowestAlt].into_iter().find_map(|l| {
                    self.mrms_ready(l)
                        .then(|| self.field_state_for(self.active, l)?.grid.as_ref())
                        .flatten()
                });
                if let Some(g) = grid {
                    if let Some((m, s)) = wxdata::route::first_along(r, from, |p| {
                        wxdata::route::grid_value(g, p).is_some_and(|v| v >= 50.0)
                    }) {
                        lines.push(("Heavy echo (50+ dBZ, MRMS)".into(), m / 1000.0, s, false));
                    }
                }
                // Hail, heavy rain and rare rainfall from the MRMS layers that are displayed.
                for (layer, at_least, what) in [
                    (FL::Mesh, 25.4, "Hail 1 in or larger (MESH)"),
                    (
                        FL::Qpe1h,
                        50.8,
                        "2 in or more of rain in the last hour (MRMS)",
                    ),
                    (
                        FL::FlashFlood,
                        10.0,
                        "30-min rainfall rarer than 1-in-10-year (MRMS FLASH)",
                    ),
                ] {
                    let Some(g) = self
                        .mrms_ready(layer)
                        .then(|| self.field_state_for(self.active, layer)?.grid.as_ref())
                        .flatten()
                    else {
                        continue;
                    };
                    if let Some((m, sec)) = wxdata::route::first_along(r, from, |p| {
                        wxdata::route::grid_value(g, p).is_some_and(|v| v >= at_least)
                    }) {
                        lines.push((what.into(), m / 1000.0, sec, false));
                    }
                }
                // Lightning within 8 km of the road in the last 15 minutes (live only).
                if self.view_target_time().is_none() {
                    let cutoff = Utc::now() - chrono::Duration::minutes(15);
                    let (mut w, mut s, mut e, mut n) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
                    for p in &r.coords {
                        (w, s, e, n) = (w.min(p[0]), s.min(p[1]), e.max(p[0]), n.max(p[1]));
                    }
                    let near: Vec<[f64; 2]> = self
                        .glm
                        .lock()
                        .map(|f| {
                            f.flashes()
                                .iter()
                                .filter(|fl| {
                                    fl.time >= cutoff
                                        && (w - 0.1..=e + 0.1).contains(&fl.lon)
                                        && (s - 0.1..=n + 0.1).contains(&fl.lat)
                                })
                                .map(|fl| [fl.lon, fl.lat])
                                .collect()
                        })
                        .unwrap_or_default();
                    if !near.is_empty() {
                        if let Some((m, sec)) = wxdata::route::first_along(r, from, |p| {
                            near.iter()
                                .any(|f| wxdata::route::haversine_m(p, *f) < 8_000.0)
                        }) {
                            lines.push((
                                "Lightning within 5 mi in the last 15 min".into(),
                                m / 1000.0,
                                sec,
                                false,
                            ));
                        }
                    }
                }
            }
            lines.sort_by(|a, b| a.1.total_cmp(&b.1));
            // Tracked storms with a motion, within 150 km of the route (L4).
            let metric = self.metric();
            let mut storms: Vec<(f64, String)> = Vec::new();
            if let Some(r) = route.as_ref() {
                let from = along.unwrap_or(0.0);
                for c in self.live_storm_cells() {
                    let (Some(deg), Some(kt)) = (c.mvt_deg, c.mvt_kt) else {
                        continue;
                    };
                    let near = wxdata::route::progress(&r.coords, [c.lon, c.lat])
                        .is_some_and(|(_, off)| off < 150_000.0);
                    if !near {
                        continue;
                    }
                    let Some(i) = wxdata::route::intercept(
                        r,
                        from,
                        [c.lon, c.lat],
                        deg as f64,
                        kt as f64,
                        2.0 * 3600.0,
                    ) else {
                        continue;
                    };
                    let name = match c.max_dbz {
                        Some(z) => format!("{} ({z:.0} dBZ)", c.title),
                        None => c.title.clone(),
                    };
                    let mut line = format!(
                        "{name}: closest {} in {} min, to your {}",
                        crate::geo::fmt_distance(i.closest_m / 1000.0, metric, 0),
                        (i.closest_s / 60.0).round(),
                        compass8(i.closest_bearing_deg)
                    );
                    if let Some((ahead, storm_s, you_s)) = i.crossing {
                        line.push_str(&format!(
                            "; crosses the route {} ahead: storm in {} min, you in {} min",
                            crate::geo::fmt_distance(ahead / 1000.0, metric, 0),
                            (storm_s / 60.0).round(),
                            (you_s / 60.0).round()
                        ));
                    }
                    // The chase HUD's escape bearing, said against the road (L4): whether
                    // driving on, or turning back, takes you off the storm's path.
                    // From an old position it could send you the wrong way, so then it is not said.
                    let you = match (self.here_now(), self.chase_pos) {
                        (Some((lon, lat)), _) => Some([lon, lat]),
                        (None, Some(_)) => None,
                        (None, None) => r.coords.first().copied(),
                    };
                    if let Some(you) = you {
                        let escape = crate::geo::escape_bearing([c.lon, c.lat], deg as f64, you);
                        let way = match wxdata::route::route_escape(&r.coords, from, escape) {
                            Some(wxdata::route::RouteEscape::Ahead(_)) => {
                                "driving on along the route".to_string()
                            }
                            Some(wxdata::route::RouteEscape::Back(_)) => {
                                "turning back along the route".to_string()
                            }
                            Some(wxdata::route::RouteEscape::Off(h)) => {
                                format!("off this route, which heads {} here", compass8(h))
                            }
                            None => String::new(),
                        };
                        if !way.is_empty() {
                            line.push_str(&format!("; escape {}: {way}", compass8(escape)));
                        }
                    }
                    storms.push((i.closest_m, line));
                }
            }
            storms.sort_by(|a, b| a.0.total_cmp(&b.0));
            let intercepts = storms.into_iter().take(6).map(|(_, l)| l).collect();
            // The HRRR forecast where the vehicle will be when (L3), from frames fetched for this
            // route (not one still being replaced).
            let mut forecast = ForecastLines::default();
            let f = &self.route_forecast;
            let current = f.key.is_some_and(|k| k.0 == self.route_window.generation);
            if let (Some(r), Some(run), true) = (route.as_ref(), f.run, current) {
                let from = along.unwrap_or(0.0);
                let check = wxdata::route::forecast_along(r, from, Utc::now(), &f.frames, |v| {
                    v >= FORECAST_DBZ
                });
                let tz = self.active_tz();
                let clock = |t| crate::timefmt::fmt_clock(t, tz, false);
                let dist = |m: f64| crate::geo::fmt_distance(m / 1000.0, metric, 0);
                for s in check.spans.iter().take(4) {
                    let mut line = if s.from_m < 50.0 {
                        format!(
                            "{FORECAST_DBZ:.0}+ dBZ forecast on the route here now, through {} \
                             (to {} ahead)",
                            clock(s.end),
                            dist(s.to_m)
                        )
                    } else if s.end - s.start < chrono::Duration::minutes(1) {
                        format!(
                            "{FORECAST_DBZ:.0}+ dBZ forecast on the route at {}, {} ahead",
                            clock(s.start),
                            dist(s.from_m)
                        )
                    } else {
                        format!(
                            "{FORECAST_DBZ:.0}+ dBZ forecast on the route {} to {}, {} to {} ahead",
                            clock(s.start),
                            clock(s.end),
                            dist(s.from_m),
                            dist(s.to_m)
                        )
                    };
                    line.push_str(&format!("; up to {:.0} dBZ", s.peak));
                    forecast.spans.push(line);
                }
                // The rotation tracks where the vehicle will be in each hour: a coarser clock than
                // the echo's quarter hours, since each value is the hour's strongest.
                let uh = wxdata::route::forecast_along_within(
                    r,
                    from,
                    Utc::now(),
                    &f.uh_frames,
                    wxdata::route::HOURLY_FRAME_SLACK_S,
                    |v| v >= FORECAST_UH,
                );
                for s in uh.spans.iter().take(3) {
                    forecast.spans.push(format!(
                        "Rotating storm track forecast (HRRR UH {FORECAST_UH:.0}+ m²/s²) on the \
                         route as you pass, {} to {}, {} to {} ahead; up to {:.0}",
                        clock(s.start),
                        clock(s.end),
                        dist(s.from_m),
                        dist(s.to_m),
                        s.peak
                    ));
                }
                let uh_note = match (f.uh_run, uh.covered, uh.spans.is_empty()) {
                    (Some(_), Some(_), true) => format!(
                        " No rotating storm track (UH {FORECAST_UH:.0}+) crosses it then either."
                    ),
                    _ => String::new(),
                };
                let run = format!("HRRR {} run", run.format("%HZ"));
                forecast.summary = Some(match check.covered {
                    Some((m, t)) if check.spans.is_empty() => format!(
                        "No {FORECAST_DBZ:.0}+ dBZ in the {run} on the route as far as it was \
                         checked: to {}, {} ahead.{uh_note}",
                        clock(t),
                        dist(m)
                    ),
                    Some((m, t)) => format!(
                        "From the {run}, checked to {}, {} ahead.",
                        clock(t),
                        dist(m)
                    ),
                    None => format!(
                        "The {run}'s frames do not reach the times you would be on the route."
                    ),
                });
            }
            self.route_exposure = (key, lines, intercepts, forecast);
        }
        let forecast_status = if !self.settings.route_forecast {
            None
        } else if !live {
            Some("The forecast check is for driving now; the view is on an archive time.".into())
        } else if self.route_forecast.rx.is_some() {
            Some("Fetching the HRRR forecast…".to_string())
        } else {
            let f = &self.route_forecast;
            match (&f.error, &f.uh_error) {
                (Some(e), _) => Some(format!("No HRRR forecast: {e}")),
                (None, Some(e)) => Some(format!("No HRRR rotation tracks: {e}")),
                (None, None) => None,
            }
        };
        let readout = ui::route_window::RouteReadout {
            metric: self.metric(),
            have_position: self.here_now().is_some(),
            remaining,
            exposure: &self.route_exposure.1,
            intercepts: &self.route_exposure.2,
            forecast: self
                .settings
                .route_forecast
                .then(|| ui::route_window::ForecastReadout {
                    status: forecast_status,
                    spans: &self.route_exposure.3.spans,
                    summary: self.route_exposure.3.summary.as_deref().filter(|_| live),
                }),
        };
        let before = (
            self.settings.route_engine,
            self.settings.route_url.clone(),
            self.settings.route_forecast,
        );
        let action = self.route_window.show(
            ctx,
            &mut self.settings.route_engine,
            &mut self.settings.route_url,
            &mut self.settings.route_forecast,
            &readout,
            &mut self.drawer,
        );
        match action {
            ui::route_window::RouteAction::StartHere => {
                if let Some((lon, lat)) = self.here_now() {
                    self.route_window.waypoints.insert(0, [lon, lat]);
                    self.fetch_route();
                }
            }
            ui::route_window::RouteAction::Fetch => self.fetch_route(),
            ui::route_window::RouteAction::None => {
                if before
                    != (
                        self.settings.route_engine,
                        self.settings.route_url.clone(),
                        self.settings.route_forecast,
                    )
                {
                    self.settings.save();
                }
            }
        }
    }
}

//! The phone's half of the watch's graphs (the detections relay is in `local_api.rs`): the radar's
//! storm cells with each one's trend history, and model forecasts at a point the watch asks for.
//!
//! The cells go out as the Data Layer item `/hookecho/cells` whenever the cell table changes (and
//! every few minutes regardless): the same cells, attributes and trend samples the cell console
//! graphs, so the watch draws the same lines from the same numbers.
//!
//! Explicit v2 point requests go straight through JNI. Legacy requests and comparisons
//! using the foreground model selection wait in the watch_requests directory. Each product is read for each
//! model exactly as the forecast window's "Models at this point" reads it
//! (`point_models::fetch_line`): the same run, leads and display units. The lines go back as
//! `/hookecho/forecast` while they arrive, so the watch's graph fills in as the phone's does.

#[cfg(target_os = "android")]
mod weather;
#[cfg(target_os = "android")]
mod daily;
use crate::app::point_models::{self, Line, LineStatus, PointModel, Product, Quick, Series, Span};
use crate::app::HookEchoApp;
use crate::ui::cell_window::CellSample;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use wxdata::level3::Cell;

/// How often the cell table is looked at.
const CELLS_CHECK: Duration = Duration::from_secs(2);
/// An unchanged cell table is sent again this often, so the watch can tell quiet from gone.
const CELLS_HEARTBEAT: Duration = Duration::from_secs(300);
/// The most cells sent: the most severe first.
const MAX_CELLS: usize = 20;
/// How often the request file is looked for.
const REQUEST_POLL: Duration = Duration::from_secs(1);
/// A forecast in progress is sent at most this often.
const FORECAST_EVERY: Duration = Duration::from_millis(1500);
/// The most lines (products × models) one request reads.
const MAX_LINES: usize = 8;
/// A finished forecast is answered from memory for this long when asked again.
const FORECAST_REUSE: Duration = Duration::from_secs(900);

pub(crate) struct WatchLink {
    /// The background forecast's interval and unit last handed to `ForecastWorker.kt`.
    forecast_cfg: Option<(u8, bool)>,
    cells_checked: Option<Instant>,
    cells_sent: Option<(String, Instant)>,
    request_polled: Option<Instant>,
    job: Option<ForecastJob>,
}

/// What the link last did. One app per process, so a static, like the detections relay's.
static LINK: std::sync::Mutex<WatchLink> = std::sync::Mutex::new(WatchLink {
    forecast_cfg: None,
    cells_checked: None,
    cells_sent: None,
    request_polled: None,
    job: None,
});

/// What the watch asks for. Every field but the point may be left out.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub(crate) struct ForecastRequest {
    #[serde(default)]
    pub id: String,
    pub lat: f64,
    pub lon: f64,
    /// Product slugs (`Quick::slug`); empty: temperature.
    #[serde(default)]
    pub products: Vec<String>,
    /// Model ids (`PointModel::id`), or `"phone"` for the models ticked in the phone's forecast
    /// window; empty: the HRRR.
    #[serde(default)]
    pub models: Vec<String>,
    /// How far ahead, hours.
    #[serde(default)]
    pub hours: Option<i64>,
}

impl ForecastRequest {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let r: ForecastRequest = serde_json::from_str(text).ok()?;
        (r.lat.is_finite() && r.lon.is_finite() && r.lat.abs() <= 90.0 && r.lon.abs() <= 180.0)
            .then_some(r)
    }

    fn span(&self) -> Span {
        match self.hours.unwrap_or(48) {
            ..=24 => Span::H24,
            25..=48 => Span::H48,
            49..=120 => Span::D5,
            _ => Span::D10,
        }
    }

    /// The (product, model) lines to read: every product for every model, most a request may ask.
    fn lines(&self, phone_models: &[PointModel]) -> Vec<(Quick, PointModel)> {
        let mut products: Vec<Quick> = self
            .products
            .iter()
            .filter_map(|s| Quick::ALL.into_iter().find(|q| q.slug() == s))
            .collect();
        products.dedup();
        if products.is_empty() && self.products.is_empty() {
            products.push(Quick::Temp2m);
        }
        let mut models: Vec<PointModel> = Vec::new();
        for id in &self.models {
            if id == "phone" {
                models.extend_from_slice(phone_models);
            } else if let Some(m) = PointModel::from_id(id) {
                models.push(m);
            }
        }
        let mut seen = Vec::new();
        models.retain(|m| {
            let new = !seen.contains(m);
            seen.push(*m);
            new
        });
        if models.is_empty() && self.models.is_empty() {
            models.push(PointModel::Regional(wxdata::hrrr::Model::Hrrr));
        }
        products
            .iter()
            .flat_map(|q| models.iter().map(move |m| (*q, *m)))
            .take(MAX_LINES)
            .collect()
    }
}

struct ForecastJob {
    req: ForecastRequest,
    started: Instant,
    generated: DateTime<Utc>,
    lines: Vec<(Quick, PointModel, Line)>,
    sent: Option<(Instant, String)>,
}

/// One line as the payload carries it.
pub(crate) struct OutLine<'a> {
    pub product: Quick,
    pub model: PointModel,
    pub run: Option<DateTime<Utc>>,
    pub expected: usize,
    pub status: &'a LineStatus,
    pub points: &'a Series,
}

/// The forecast message: the request it answers, and each line in the phone's display units.
pub(crate) fn forecast_payload(
    req: &ForecastRequest,
    fahrenheit: bool,
    lines: &[OutLine],
    now: DateTime<Utc>,
) -> String {
    let done = lines.iter().all(|l| *l.status != LineStatus::Loading);
    let out: Vec<Value> = lines
        .iter()
        .map(|l| {
            let unit = Product::Quick(l.product).unit();
            let to_f = fahrenheit && unit == "°C";
            let unit = if to_f { "°F" } else { unit };
            let decimals = point_models::decimals(unit);
            // A decimal beyond what is printed, so the watch's line has the phone's shape.
            let scale = 10f64.powi(decimals as i32 + 1);
            let (status, why) = match l.status {
                LineStatus::Loading => ("loading", None),
                LineStatus::Done => ("done", None),
                LineStatus::NotOffered(w) => ("not_offered", Some(w.as_str())),
                LineStatus::Failed(e) => ("failed", Some(e.as_str())),
            };
            let c = point_models::model_color(l.model);
            json!({
                "product": l.product.slug(),
                "label": l.product.label(),
                "unit": unit,
                "decimals": decimals,
                "model": l.model.id(),
                "model_label": l.model.label(),
                "color": format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()),
                "run": l.run.map(|r| r.to_rfc3339()),
                "status": status,
                "why": why,
                "expected": l.expected,
                "t": l.points.iter().map(|(t, _)| t.timestamp()).collect::<Vec<_>>(),
                "v": l.points.iter().map(|(_, v)| v.map(|v| {
                    // Widened before rounding, so 50.1 is sent as 50.1, not 50.0999984741.
                    let v = f64::from(v);
                    let v = if to_f { v * 9.0 / 5.0 + 32.0 } else { v };
                    (v * scale).round() / scale
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "v": 1,
        "id": req.id,
        "lat": req.lat,
        "lon": req.lon,
        "hours": req.span().hours(),
        "now": now.timestamp(),
        "done": done,
        "lines": out,
    })
    .to_string()
}

fn opt_f(v: Option<f32>, decimals: i32) -> Value {
    let s = 10f64.powi(decimals);
    v.filter(|x| x.is_finite())
        .map_or(Value::Null, |x| json!((f64::from(x) * s).round() / s))
}

/// The cell message: the radar, its scan, and its storm cells most severe first, each with every
/// attribute the cell console shows and the samples its trend charts draw.
pub(crate) fn cells_payload(
    site: &str,
    cells: &[Cell],
    trends: &HashMap<String, Vec<CellSample>>,
) -> String {
    let severity = |c: &Cell| {
        trends
            .get(&c.id)
            .and_then(|h| h.last())
            .and_then(|s| s.severity)
    };
    let mut ranked: Vec<&Cell> = cells
        .iter()
        .filter(|c| !c.id.is_empty() && c.kind == wxdata::level3::CellKind::Storm)
        .collect();
    ranked.sort_by(|a, b| {
        severity(b).cmp(&severity(a)).then(
            b.max_dbz
                .unwrap_or(0.0)
                .total_cmp(&a.max_dbz.unwrap_or(0.0)),
        )
    });
    ranked.truncate(MAX_CELLS);
    let time = cells.iter().filter_map(|c| c.time).max();
    let out: Vec<Value> = ranked
        .iter()
        .map(|c| {
            let empty = Vec::new();
            let trend = trends.get(&c.id).unwrap_or(&empty);
            let series = |f: &dyn Fn(&CellSample) -> Option<f32>| {
                trend.iter().map(|s| opt_f(f(s), 1)).collect::<Vec<_>>()
            };
            json!({
                "id": c.id,
                "lat": (c.lat * 10000.0).round() / 10000.0,
                "lon": (c.lon * 10000.0).round() / 10000.0,
                "severity": severity(c),
                "hail_in": opt_f(c.hail_in, 2),
                "mvt_deg": opt_f(c.mvt_deg, 0),
                "mvt_kt": opt_f(c.mvt_kt, 0),
                "max_dbz": opt_f(c.max_dbz, 0),
                "max_dbz_hgt_kft": opt_f(c.max_dbz_hgt_kft, 1),
                "top_kft": opt_f(c.top_kft, 1),
                "base_kft": opt_f(c.base_kft, 1),
                "base_below": c.base_below,
                "vil": opt_f(c.vil, 0),
                "range_nm": opt_f(c.range_nm, 0),
                "az_deg": opt_f(c.az_deg, 0),
                "fcst_err_nm": opt_f(c.fcst_err_nm, 1),
                "mean_err_nm": opt_f(c.mean_err_nm, 1),
                "poh": c.poh,
                "posh": c.posh,
                "tvs": c.tvs,
                "meso": c.meso,
                "track": c.track.iter().map(|p| json!([p.minutes,
                    (p.lat * 10000.0).round() / 10000.0, (p.lon * 10000.0).round() / 10000.0]))
                    .collect::<Vec<_>>(),
                "trend": {
                    "t": trend.iter().map(|s| s.time.map(|t| t.timestamp())).collect::<Vec<_>>(),
                    "dbz": series(&|s| s.dbz),
                    "top": series(&|s| s.top),
                    "vil": series(&|s| s.vil),
                    "severity": series(&|s| s.severity.map(f32::from)),
                    "dbz_hgt": series(&|s| s.dbz_hgt),
                },
            })
        })
        .collect();
    json!({
        "v": 1,
        "site": site,
        "time_utc": time.map(|t| t.to_rfc3339()),
        "cells": out,
    })
    .to_string()
}

impl HookEchoApp {
    /// Android, with the watch relay on: keep the watch's cells current and serve its forecast
    /// requests. Once a frame; most frames only compare a clock.
    pub(in crate::app) fn tick_watch_link(&mut self, ctx: &egui::Context) {
        if !cfg!(target_os = "android") {
            return;
        }
        let now = Instant::now();
        let Ok(mut link) = LINK.lock() else { return };
        let link = &mut *link;
        self.sync_watch_forecast(link);
        if !self.settings.watch_relay {
            return;
        }
        self.watch_cells(link, now);
        if link
            .request_polled
            .is_none_or(|t| now.duration_since(t) >= REQUEST_POLL)
        {
            link.request_polled = Some(now);
            let busy = link.job.as_ref().is_some_and(|j| {
                j.started.elapsed() < BACKGROUND_LIMIT
                    && j.lines
                        .iter()
                        .any(|(_, _, l)| l.status == LineStatus::Loading)
            });
            if !busy {
                if let Some(req) = take_request() {
                    self.start_watch_forecast(link, ctx, req);
                }
            }
        }
        self.drive_watch_forecast(link, ctx, now);
    }

    /// Keep `ForecastWorker.kt`'s schedule matching the setting and the temperature unit. At
    /// start the worker's file wins: the watch may have changed the interval since.
    fn sync_watch_forecast(&mut self, link: &mut WatchLink) {
        if link.forecast_cfg.is_none() {
            if let Some(h) = crate::paths::watch_forecast_config()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|t| config_hours(&t))
            {
                if h != self.settings.watch_forecast_hours {
                    self.settings.watch_forecast_hours = h;
                    self.settings.save();
                }
            }
        }
        let fahrenheit = self.settings.temp_unit == crate::settings::TempUnit::Fahrenheit;
        let want = (self.settings.watch_forecast_hours, fahrenheit);
        if link.forecast_cfg != Some(want) {
            crate::platform::configure_watch_forecast(want.0, want.1);
            link.forecast_cfg = Some(want);
        }
    }

    fn watch_cells(&self, link: &mut WatchLink, now: Instant) {
        if link
            .cells_checked
            .is_some_and(|t| now.duration_since(t) < CELLS_CHECK)
        {
            return;
        }
        link.cells_checked = Some(now);
        let Some(site) = self.views[self.active].site.clone() else {
            return;
        };
        let payload = cells_payload(&site, self.active_storm_cells(), &self.cell_trends);
        let due = match &link.cells_sent {
            None => true,
            Some((p, at)) => *p != payload || now.duration_since(*at) >= CELLS_HEARTBEAT,
        };
        if due {
            crate::platform::send_to_watch("/hookecho/cells", &payload);
            link.cells_sent = Some((payload, now));
        }
    }

    fn start_watch_forecast(
        &self,
        link: &mut WatchLink,
        ctx: &egui::Context,
        req: ForecastRequest,
    ) {
        // The same request again soon after: answer from what was read.
        if let Some(job) = &mut link.job {
            let same = ForecastRequest {
                id: req.id.clone(),
                ..job.req.clone()
            } == req;
            if same && job.started.elapsed() < FORECAST_REUSE {
                job.req.id = req.id;
                job.sent = None;
                return;
            }
        }
        let span = req.span();
        let now = Utc::now();
        let from = now - chrono::Duration::hours(point_models::BACK_H);
        let to = now + chrono::Duration::hours(span.hours());
        let mut lines = Vec::new();
        for (q, m) in req.lines(&self.point_models.models) {
            let line = if !m.covers(req.lon, req.lat) {
                Line::settled_with(LineStatus::NotOffered("outside its grid".into()))
            } else if let Some(why) = m.unreadable_here() {
                Line::settled_with(LineStatus::NotOffered(why.into()))
            } else {
                let (tx, rx) = std::sync::mpsc::channel();
                self.spawner.spawn(point_models::fetch_line(
                    self.http.clone(),
                    m,
                    Product::Quick(q),
                    (req.lon, req.lat),
                    (from, to),
                    span.step(),
                    tx,
                    ctx.clone(),
                ));
                Line::loading(rx)
            };
            lines.push((q, m, line));
        }
        link.job = Some(ForecastJob {
            req,
            started: Instant::now(),
            generated: now,
            lines,
            sent: None,
        });
    }

    fn drive_watch_forecast(&self, link: &mut WatchLink, ctx: &egui::Context, now: Instant) {
        let fahrenheit = self.settings.temp_unit == crate::settings::TempUnit::Fahrenheit;
        let Some(job) = &mut link.job else {
            return;
        };
        for (_, _, line) in &mut job.lines {
            line.drain();
        }
        let loading = job
            .lines
            .iter()
            .any(|(_, _, l)| l.status == LineStatus::Loading);
        if loading {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        if job
            .sent
            .as_ref()
            .is_some_and(|(at, _)| loading && now.duration_since(*at) < FORECAST_EVERY)
        {
            return;
        }
        let out: Vec<OutLine> = job
            .lines
            .iter()
            .map(|(q, m, l)| OutLine {
                product: *q,
                model: *m,
                run: l.run,
                expected: l.expected,
                status: &l.status,
                points: &l.points,
            })
            .collect();
        let payload = forecast_payload(&job.req, fahrenheit, &out, job.generated);
        if job.sent.as_ref().is_some_and(|(_, p)| *p == payload) {
            return;
        }
        crate::platform::send_to_watch("/hookecho/forecast", &payload);
        job.sent = Some((now, payload));
    }
}

/// The background forecast's choices of interval, hours (0: off).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const WATCH_FORECAST_HOURS: [u8; 7] = [0, 1, 2, 4, 6, 8, 12];

/// "Off", "Every 4 h".
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn watch_forecast_label(h: u8) -> String {
    if h == 0 {
        "Off".into()
    } else {
        format!("Every {h} h")
    }
}

/// The interval in `ForecastWorker.kt`'s file, if it is one of the choices.
fn config_hours(text: &str) -> Option<u8> {
    let v: Value = serde_json::from_str(text).ok()?;
    let h = u8::try_from(v.get("hours")?.as_u64()?).ok()?;
    WATCH_FORECAST_HOURS.contains(&h).then_some(h)
}

/// How long the background forecast may take before it sends what it has.
const BACKGROUND_LIMIT: Duration = Duration::from_secs(480);

/// The background forecast (`ForecastWorker.kt`, through `nativeForecast`): read every line the
/// request asks for, exactly as the forecast window reads them, and return the forecast
/// message. Blocking: it runs its own runtime, on the worker's thread, with the app closed.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn background_forecast(req: &ForecastRequest, fahrenheit: bool) -> String {
    background_point(req, fahrenheit, false, None, None)
}

// PointWorker serializes interactive calls. Periodic work has no token and never
// consumes this signal. A stop arriving just before runtime creation also works.
static CANCELLED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_hookecho_HookEcho_ForecastWorker_nativeCancel<'l>(
    mut env: jni::JNIEnv<'l>,
    _class: jni::objects::JClass<'l>,
    token: jni::objects::JString<'l>,
) {
    if let (Ok(value), Ok(mut slot)) = (env.get_string(&token), CANCELLED.lock()) {
        *slot = Some(value.into());
    }
}

fn background_point(
    req: &ForecastRequest,
    fahrenheit: bool,
    observations: bool,
    extra: Option<&Value>,
    token: Option<&str>,
) -> String {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return String::new();
    };
    let fetch = async {
        let http = crate::platform::http_timeouts(reqwest::Client::builder())
            .build()
            .unwrap_or_default();
        #[cfg(target_os = "android")]
        if let Some(body) = extra {
            if body["service"] == "daily-weather" {
                return daily::snapshot(&http, req).await;
            }
            if matches!(
                body["service"].as_str(),
                Some("map-frame" | "map-manifest" | "sounding" | "spc" | "wpc" | "map-probe")
            ) {
                return match tokio::time::timeout(
                    Duration::from_secs(150),
                    weather::query(&http, req, body),
                )
                .await
                {
                    Ok(Ok(v)) => v.to_string(),
                    _ => String::new(),
                };
            }
        }
        #[cfg(not(target_os = "android"))]
        let _ = extra;
        if observations {
            let (lat, lon) = (req.lat, req.lon);
            let Ok(mut reports) = wxdata::metar::fetch_bbox(
                &http,
                (lat - 1.0).max(-90.0),
                (lon - 1.5).max(-180.0),
                (lat + 1.0).min(90.0),
                (lon + 1.5).min(180.0),
            )
            .await
            else {
                return String::new();
            };
            let km = |o: &wxdata::metar::SurfaceOb| {
                wxdata::platform::distance_km((lat, lon), (o.lat, o.lon))
            };
            reports.retain(|o| !o.icao.is_empty() && o.obs_time.is_some() && km(o) <= 100.0);
            reports.sort_by(|a, b| km(a).total_cmp(&km(b)));
            let stations: Vec<_> = reports.iter().take(8).map(|o| json!({
                "icao": o.icao, "lat": o.lat, "lon": o.lon, "time": o.obs_time,
                "temp_c": o.temp_c, "dew_c": o.dewp_c, "category": o.flt_cat,
                "direction": o.wdir_deg, "gust_kt": o.wgst_kt,
                // The source parser defaults a missing speed to zero. Only show
                // calm if the report actually contains the calm group.
                "wind_kt": (o.wspd_kt > 0.0 || o.raw.contains("00000KT")).then_some(o.wspd_kt),
                "raw": o.raw,
            })).collect();
            return json!({"v":1, "id":req.id, "lat":lat, "lon":lon, "done":true,
                "now":Utc::now().timestamp(), "stations":stations})
            .to_string();
        }
        // Nothing repaints in the background; the fetch only asks a context that is not drawn.
        let ctx = egui::Context::default();
        let span = req.span();
        let now = Utc::now();
        let from = now - chrono::Duration::hours(point_models::BACK_H);
        let to = now + chrono::Duration::hours(span.hours());
        let mut lines = Vec::new();
        let mut jobs = Vec::new();
        for (q, m) in req.lines(&[]) {
            let line = if !m.covers(req.lon, req.lat) {
                Line::settled_with(LineStatus::NotOffered("outside its grid".into()))
            } else if let Some(why) = m.unreadable_here() {
                Line::settled_with(LineStatus::NotOffered(why.into()))
            } else {
                let (tx, rx) = std::sync::mpsc::channel();
                jobs.push(tokio::spawn(point_models::fetch_line(
                    http.clone(),
                    m,
                    Product::Quick(q),
                    (req.lon, req.lat),
                    (from, to),
                    span.step(),
                    tx,
                    ctx.clone(),
                )));
                Line::loading(rx)
            };
            lines.push((q, m, line));
        }
        let _ = tokio::time::timeout(BACKGROUND_LIMIT, futures_util::future::join_all(jobs)).await;
        for (_, _, line) in &mut lines {
            line.drain();
        }
        let out: Vec<OutLine> = lines
            .iter()
            .map(|(q, m, l)| OutLine {
                product: *q,
                model: *m,
                run: l.run,
                expected: l.expected,
                status: &l.status,
                points: &l.points,
            })
            .collect();
        forecast_payload(req, fahrenheit, &out, Utc::now())
    };
    let Some(token) = token else {
        return rt.block_on(fetch);
    };
    rt.block_on(async {
        tokio::select! {
            value = fetch => value,
            _ = async {
                loop {
                    if CANCELLED.lock().is_ok_and(|slot| slot.as_deref() == Some(token)) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            } => String::new(),
        }
    })
}

/// The worker may start in a fresh process. Only accept a storage root from
/// Android itself, never from the Data Layer request.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_hookecho_HookEcho_ForecastWorker_nativeMapCache<'l>(
    mut env: jni::JNIEnv<'l>,
    _class: jni::objects::JClass<'l>,
    files: jni::objects::JString<'l>,
) {
    if wxdata::objcache::store().is_some() {
        return;
    }
    let Ok(dir) = env.get_string(&files) else { return };
    let path = std::path::PathBuf::from(String::from(dir));
    if path.is_absolute() {
        let _ = std::panic::catch_unwind(|| {
            crate::paths::set_base(path);
            crate::object_store::install();
        });
    }
}

/// `ForecastWorker.nativeForecast(request, fahrenheit)`: the forecast message for a request in
/// the watch's format, or "" when the request does not parse.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_hookecho_HookEcho_ForecastWorker_nativeForecast<'l>(
    mut env: jni::JNIEnv<'l>,
    _class: jni::objects::JClass<'l>,
    request: jni::objects::JString<'l>,
    fahrenheit: jni::sys::jboolean,
) -> jni::sys::jstring {
    let text: String = env
        .get_string(&request)
        .map(|s| s.into())
        .unwrap_or_default();
    let out = std::panic::catch_unwind(|| {
        ForecastRequest::parse(&text)
            .map(|r| {
                let body = serde_json::from_str::<Value>(&text).unwrap_or_default();
                if let Some(token) = body["token"].as_str() {
                    background_point(
                        &r,
                        fahrenheit != 0,
                        body["service"] == "metar",
                        Some(&body),
                        Some(token),
                    )
                } else {
                    background_forecast(&r, fahrenheit != 0)
                }
            })
            .unwrap_or_default()
    })
    .unwrap_or_default();
    env.new_string(out)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

mod inbox;

/// The watch's request, if one is waiting; the file is consumed.
fn take_request() -> Option<ForecastRequest> {
    let path = crate::paths::watch_request_file()?;
    ForecastRequest::parse(&inbox::take(&path, FORECAST_REUSE)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxdata::global::GlobalModel;
    use wxdata::hrrr::Model as Regional;

    /// The background path end to end against the real HRRR: what the worker would send for
    /// Oklahoma City. Network; run with `--ignored`.
    #[test]
    #[ignore]
    fn the_background_forecast_reads_the_live_hrrr() {
        let req = ForecastRequest::parse(
            r#"{"id":"bg","lat":35.47,"lon":-97.52,"products":["t2m","cape","refc","precip"],"models":["hrrr"],"hours":24}"#,
        )
        .unwrap();
        let out = background_forecast(&req, true);
        // `HOOKECHO_WRITE_LIVE=path` keeps the real answer, for the watch tile's fixture.
        if let Some(p) = std::env::var_os("HOOKECHO_WRITE_LIVE") {
            std::fs::write(p, &out).unwrap();
        }
        let v: Value = serde_json::from_str(&out).unwrap();
        println!("{}", &out[..out.len().min(600)]);
        assert_eq!(v["id"], "bg");
        for l in v["lines"].as_array().unwrap() {
            assert_eq!(l["status"], "done", "{l}");
            let n = l["v"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|x| !x.is_null())
                .count();
            assert!(n >= 12, "{} has {n} values", l["product"]);
        }
    }

    #[test]
    fn the_workers_interval_is_read_back_only_when_it_is_a_choice() {
        assert_eq!(config_hours(r#"{"hours":4,"fahrenheit":true}"#), Some(4));
        assert_eq!(config_hours(r#"{"hours":0}"#), Some(0));
        assert_eq!(config_hours(r#"{"hours":5}"#), None);
        assert_eq!(config_hours("nope"), None);
        assert_eq!(watch_forecast_label(0), "Off");
        assert_eq!(watch_forecast_label(6), "Every 6 h");
    }

    #[test]
    fn a_request_reads_its_products_for_its_models() {
        let r = ForecastRequest::parse(
            r#"{"id":"a1","lat":35.3,"lon":-97.3,"products":["t2m","cape","nope"],"models":["phone","hrrr"],"hours":24}"#,
        )
        .unwrap();
        let phone = [
            PointModel::Regional(Regional::Hrrr),
            PointModel::Global(GlobalModel::Gfs),
        ];
        let lines = r.lines(&phone);
        assert_eq!(lines.len(), 4, "two products × two models, the HRRR once");
        assert_eq!(
            lines[0],
            (Quick::Temp2m, PointModel::Regional(Regional::Hrrr))
        );
        assert_eq!(
            lines[3],
            (Quick::Cape, PointModel::Global(GlobalModel::Gfs))
        );
        assert_eq!(r.span(), Span::H24);
        // Defaults: temperature from the HRRR over two days.
        let d = ForecastRequest::parse(r#"{"lat":35.3,"lon":-97.3}"#).unwrap();
        assert_eq!(
            d.lines(&phone),
            vec![(Quick::Temp2m, PointModel::Regional(Regional::Hrrr))]
        );
        assert_eq!(d.span(), Span::H48);
        assert!(ForecastRequest::parse(r#"{"lat":135.0,"lon":0}"#).is_none());
        assert!(ForecastRequest::parse("junk").is_none());
        // Never more than MAX_LINES.
        let all: Vec<String> = Quick::ALL.iter().map(|q| q.slug().to_string()).collect();
        let big = ForecastRequest {
            products: all,
            models: vec!["phone".into()],
            ..d
        };
        assert_eq!(big.lines(&phone).len(), MAX_LINES);
    }

    #[test]
    fn explicit_unknown_products_or_empty_phone_selection_do_not_become_hrrr_temperature() {
        for body in [
            r#"{"lat":35,"lon":-97,"models":["phone"]}"#,
            r#"{"lat":35,"lon":-97,"models":["unknown"]}"#,
            r#"{"lat":35,"lon":-97,"products":["unknown"]}"#,
        ] {
            assert!(ForecastRequest::parse(body).unwrap().lines(&[]).is_empty());
        }
    }

    #[test]
    fn the_forecast_payload_carries_each_line_in_display_units() {
        let req = ForecastRequest::parse(r#"{"id":"x","lat":35.3,"lon":-97.3}"#).unwrap();
        let t0 = DateTime::parse_from_rfc3339("2026-12-14T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let points: Series = vec![
            (t0, Some(10.04)),
            (t0 + chrono::Duration::hours(1), None),
            (t0 + chrono::Duration::hours(2), Some(-1.0)),
        ];
        let done = LineStatus::Done;
        let not = LineStatus::NotOffered("outside its grid".into());
        let empty: Series = Vec::new();
        let lines = [
            OutLine {
                product: Quick::Temp2m,
                model: PointModel::Regional(Regional::Hrrr),
                run: Some(t0),
                expected: 3,
                status: &done,
                points: &points,
            },
            OutLine {
                product: Quick::Temp2m,
                model: PointModel::Regional(Regional::NamNest),
                run: None,
                expected: 0,
                status: &not,
                points: &empty,
            },
        ];
        let v: Value = serde_json::from_str(&forecast_payload(&req, true, &lines, t0)).unwrap();
        assert_eq!(v["id"], "x");
        assert_eq!(v["done"], true);
        let l = &v["lines"][0];
        assert_eq!(l["unit"], "°F");
        assert_eq!(l["model"], "hrrr");
        assert_eq!(l["status"], "done");
        assert_eq!(l["t"][1], t0.timestamp() + 3600);
        assert!(l["v"][1].is_null(), "a gap stays a gap");
        assert!((l["v"][0].as_f64().unwrap() - 50.1).abs() < 0.01);
        assert!((l["v"][2].as_f64().unwrap() - 30.2).abs() < 0.01);
        assert!(l["color"].as_str().unwrap().starts_with('#'));
        assert_eq!(v["lines"][1]["status"], "not_offered");
        assert_eq!(v["lines"][1]["why"], "outside its grid");
        // Celsius as fetched when the phone shows Celsius.
        let c: Value = serde_json::from_str(&forecast_payload(&req, false, &lines, t0)).unwrap();
        assert_eq!(c["lines"][0]["unit"], "°C");
        assert!((c["lines"][0]["v"][0].as_f64().unwrap() - 10.0).abs() < 0.01);
    }

    #[test]
    fn the_cell_payload_ranks_by_severity_and_carries_the_trends() {
        let t0 = DateTime::parse_from_rfc3339("2026-12-14T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let cell = |id: &str, dbz: f32| Cell {
            id: id.into(),
            title: id.into(),
            lat: 35.0,
            lon: -97.0,
            time: Some(t0),
            max_dbz: Some(dbz),
            vil: Some(40.0),
            tvs: (id == "B2").then(|| "TVS".to_string()),
            ..Default::default()
        };
        let cells = vec![cell("A1", 60.0), cell("B2", 55.0), cell("", 70.0)];
        let sample = |sev: u8, dbz: f32, m: i64| CellSample {
            vil: Some(40.0),
            top: Some(42.0),
            dbz: Some(dbz),
            severity: Some(sev),
            time: Some(t0 + chrono::Duration::minutes(m)),
            dbz_hgt: None,
        };
        let mut trends = HashMap::new();
        trends.insert(
            "A1".to_string(),
            vec![sample(30, 58.0, -5), sample(35, 60.0, 0)],
        );
        trends.insert("B2".to_string(), vec![sample(70, 55.0, 0)]);
        let v: Value = serde_json::from_str(&cells_payload("KTLX", &cells, &trends)).unwrap();
        assert_eq!(v["site"], "KTLX");
        let out = v["cells"].as_array().unwrap();
        assert_eq!(out.len(), 2, "an unnamed detection is not a cell");
        assert_eq!(out[0]["id"], "B2", "the most severe first");
        assert_eq!(out[0]["tvs"], "TVS");
        assert_eq!(out[1]["trend"]["dbz"], json!([58.0, 60.0]));
        assert_eq!(out[1]["trend"]["severity"], json!([30.0, 35.0]));
        assert!(out[1]["trend"]["dbz_hgt"][0].is_null());
        assert_eq!(out[1]["trend"]["t"][1], t0.timestamp());
    }

    /// The two apps' contract, checked across languages: the payloads these functions write are
    /// the files the watch's tests parse (`android/wear/src/test/resources/phone_*.json`), and the
    /// request the watch's code writes (`forecast_request.json`, checked by the watch's tests) is
    /// one this parser takes. `HOOKECHO_WRITE_FIXTURES=1` rewrites the payload files.
    #[test]
    fn the_watch_reads_these_payloads_and_this_reads_the_watchs_request() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../android/wear/src/test/resources");
        let t0 = DateTime::parse_from_rfc3339("2026-12-14T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let cell = Cell {
            id: "B2".into(),
            title: "B2".into(),
            lat: 35.1,
            lon: -97.2,
            time: Some(t0),
            max_dbz: Some(62.0),
            max_dbz_hgt_kft: Some(18.5),
            top_kft: Some(45.0),
            vil: Some(55.0),
            hail_in: Some(1.75),
            mvt_deg: Some(45.0),
            mvt_kt: Some(30.0),
            poh: Some(100),
            posh: Some(80),
            tvs: Some("TVS".into()),
            track: vec![wxdata::level3::TrackPoint {
                minutes: 15,
                lon: -97.15,
                lat: 35.15,
            }],
            ..Default::default()
        };
        let sample = |m: i64, dbz: f32, top: Option<f32>, sev: u8| CellSample {
            vil: Some(40.0 + m as f32),
            top,
            dbz: Some(dbz),
            severity: Some(sev),
            time: Some(t0 + chrono::Duration::minutes(m)),
            dbz_hgt: None,
        };
        let mut trends = HashMap::new();
        trends.insert(
            "B2".to_string(),
            vec![sample(-5, 58.0, None, 50), sample(0, 62.0, Some(45.0), 70)],
        );
        let cells = cells_payload("KTLX", &[cell], &trends);
        let req = ForecastRequest::parse(r#"{"id":"w1","lat":35.3,"lon":-97.3}"#).unwrap();
        let points: Series = vec![
            (t0 - chrono::Duration::hours(1), Some(10.05)),
            (t0, None),
            (t0 + chrono::Duration::hours(1), Some(8.33)),
        ];
        let (done, loading) = (LineStatus::Done, LineStatus::Loading);
        let empty: Series = Vec::new();
        let forecast = forecast_payload(
            &req,
            true,
            &[
                OutLine {
                    product: Quick::Temp2m,
                    model: PointModel::Regional(wxdata::hrrr::Model::Hrrr),
                    run: Some(t0 - chrono::Duration::hours(6)),
                    expected: 3,
                    status: &done,
                    points: &points,
                },
                OutLine {
                    product: Quick::Temp2m,
                    model: PointModel::Global(GlobalModel::Gfs),
                    run: None,
                    expected: 0,
                    status: &loading,
                    points: &empty,
                },
            ],
            t0,
        );
        let files = [
            ("phone_cells.json", cells),
            ("phone_forecast.json", forecast),
        ];
        for (name, body) in &files {
            let path = dir.join(name);
            if std::env::var_os("HOOKECHO_WRITE_FIXTURES").is_some() {
                std::fs::write(&path, body).unwrap();
            }
            assert_eq!(
                &std::fs::read_to_string(&path).unwrap(),
                body,
                "{name}: the watch's fixture is stale; rerun with HOOKECHO_WRITE_FIXTURES=1"
            );
        }
        let asked = std::fs::read_to_string(dir.join("forecast_request.json")).unwrap();
        let r = ForecastRequest::parse(&asked).expect("the watch's request parses");
        assert_eq!(r.span(), Span::H48);
        assert_eq!(
            r.lines(&[PointModel::Global(GlobalModel::Ecmwf)]),
            vec![(Quick::Cape, PointModel::Global(GlobalModel::Ecmwf))]
        );
    }
}

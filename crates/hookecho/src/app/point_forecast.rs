//! Point-specific requests and the forecast drawer. Keep the receiver and cache identity together.
use super::*;
use futures_util::future::{AbortHandle, AbortRegistration, Abortable};
use std::sync::mpsc::{Receiver, TryRecvError};

/// Dropping a receiver also stops any further outbound requests from the job.
pub(super) struct Pending<T> {
    rx: Receiver<T>,
    handle: AbortHandle,
}

impl<T> Drop for Pending<T> {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

fn pending<T>(rx: Receiver<T>) -> (Pending<T>, AbortRegistration) {
    let (handle, registration) = AbortHandle::new_pair();
    (Pending { rx, handle }, registration)
}

fn defer_guidance(phone: bool, battery_saver: bool) -> bool {
    phone || battery_saver
}

const TTL: u64 = 900;

/// What a forecast request sends: at most one early part, then how it ended.
pub(super) enum Answer {
    /// One of the two products, while the other is still on its way.
    Part(Box<wxdata::forecast::PointForecast>),
    Done(Result<Box<wxdata::forecast::PointForecast>, String>),
}

/// How the forecast on the page came to be there.
#[derive(Default)]
pub(super) struct Standing {
    /// When it came in: on the wall clock to show, and on the steady one to age it.
    checked: Option<(DateTime<Utc>, Instant)>,
    /// When it was last asked for, answered or not.
    asked: Option<Instant>,
    /// Why the last try to renew it failed. The forecast before it stays up.
    error: Option<String>,
    /// The page shows only a part so far.
    partial: bool,
}

/// The time the page goes by.
pub(super) fn clock() -> DateTime<Utc> {
    #[cfg(test)]
    if let Some(t) = TEST_CLOCK.with(|c| c.get()) {
        return t;
    }
    Utc::now()
}

#[cfg(test)]
thread_local! {
    pub(super) static TEST_CLOCK: std::cell::Cell<Option<DateTime<Utc>>> = const { std::cell::Cell::new(None) };
}

#[cfg(not(target_arch = "wasm32"))]
type PlaceLookup = futures_util::future::Shared<
    futures_util::future::BoxFuture<'static, Arc<wxdata::forecast::Place>>,
>;
#[cfg(target_arch = "wasm32")]
type PlaceLookup = futures_util::future::Shared<
    futures_util::future::LocalBoxFuture<'static, Arc<wxdata::forecast::Place>>,
>;

fn old(at: Option<Instant>) -> bool {
    at.is_none_or(|t| t.elapsed().as_secs() >= TTL)
}

/// A new answer over the one on the page. A product that did not come this time keeps what the
/// same office sent before, under its own issue time.
fn renewed(
    old: &wxdata::forecast::PointForecast,
    mut new: wxdata::forecast::PointForecast,
) -> (wxdata::forecast::PointForecast, Option<String>) {
    if old.office != new.office {
        return (new, None);
    }
    let mut kept = None;
    if new.hourly.is_empty() && !old.hourly.is_empty() {
        new.hourly = old.hourly.clone();
        new.hourly_issued = old.hourly_issued;
        kept = Some("The hourly forecast did not come this time; the one before it is shown.");
    }
    if new.daily.is_empty() && !old.daily.is_empty() {
        new.daily = old.daily.clone();
        new.daily_issued = old.daily_issued;
        kept = Some("The daily forecast did not come this time; the one before it is shown.");
    }
    (new, kept.map(str::to_owned))
}

/// Match the precision of the NWS point lookup. Nearby taps can straddle a grid or time zone.
pub(super) fn point_key(lon: f64, lat: f64) -> (i32, i32) {
    (
        (lat * 10000.0).round() as i32,
        (lon * 10000.0).round() as i32,
    )
}

// A cache hit must also invalidate the previous receiver. Repeating the same tap can reuse it.
fn select<K: PartialEq, T>(pending: &mut Option<(K, Pending<T>)>, key: K) {
    if pending.as_ref().is_some_and(|(active, _)| *active != key) {
        *pending = None;
    }
}
fn receive<T>(rx: &Receiver<Result<T, String>>) -> Option<Result<T, String>> {
    match rx.try_recv() {
        Ok(v) => Some(v),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("Request interrupted".into())),
    }
}
fn receive_obs<T>(rx: &Receiver<T>) -> Option<Option<T>> {
    match rx.try_recv() {
        Ok(v) => Some(Some(v)),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(None),
    }
}
impl HookEchoApp {
    pub(super) fn fetch_point_forecast(&mut self, lon: f64, lat: f64) {
        let key = point_key(lon, lat);
        let fresh_point =
            !self.forecast_open || self.forecast_at.map(|(x, y)| point_key(x, y)) != Some(key);
        let defer = defer_guidance(crate::platform::phone_layout(), self.settings.battery_saver);
        if fresh_point {
            self.point_models.enabled = !defer;
            if defer {
                self.point_models.stop();
                self.plume_rx = None;
                self.plume_state = ui::forecast_window::PlumeState::Idle;
            }
        }
        self.point_models.renews = !defer;
        self.forecast_at = Some((lon, lat));
        self.forecast_open = true;
        if fresh_point {
            self.forecast_standing = Standing::default();
            self.forecast_state = ui::forecast_window::State::Loading;
        }
        let place = self.place_lookup(lon, lat);
        self.fetch_point_obs(key, place.clone());
        if !defer || !matches!(self.plume_state, ui::forecast_window::PlumeState::Idle) {
            self.fetch_plume(lon, lat);
        }
        select(&mut self.forecast_rx, key);
        self.forecast_cache
            .retain(|_, (when, _)| when.elapsed().as_secs() < TTL);
        if let Some((when, f)) = self.forecast_cache.get(&key) {
            let ago = chrono::Duration::from_std(when.elapsed()).unwrap_or_default();
            self.forecast_standing = Standing {
                checked: Some((clock() - ago, *when)),
                asked: Some(*when),
                ..Default::default()
            };
            self.forecast_state = ui::forecast_window::State::Ready(Box::new(f.clone()));
            return;
        }
        // A forecast already on the page stays there until a newer one is in.
        if !matches!(self.forecast_state, ui::forecast_window::State::Ready(_)) {
            self.forecast_state = ui::forecast_window::State::Loading;
        }
        if self.forecast_rx.is_some() {
            return;
        }
        self.forecast_standing.asked = Some(Instant::now());
        let (tx, rx) = std::sync::mpsc::channel();
        let (job, registration) = pending(rx);
        self.forecast_rx = Some((key, job));
        let http = self.http.clone();
        self.spawner.spawn(async move {
            let _ = Abortable::new(
                async move {
                    let place = place.await;
                    let part = |f| {
                        let _ = tx.send(Answer::Part(Box::new(f)));
                    };
                    let res = wxdata::forecast::fetch_with(&http, lat, lon, &place, part)
                        .await
                        .map(Box::new)
                        .map_err(|e| wxdata::forecast::reason(&e));
                    let _ = tx.send(Answer::Done(res));
                },
                registration,
            )
            .await;
        });
    }

    /// The NWS's description of a place, asked for once however many of the page's requests wait
    /// on it, and not at all when none does.
    fn place_lookup(&self, lon: f64, lat: f64) -> PlaceLookup {
        use futures_util::FutureExt;
        let http = self.http.clone();
        let lookup = async move { Arc::new(wxdata::forecast::place(&http, lat, lon).await) };
        #[cfg(not(target_arch = "wasm32"))]
        let lookup = lookup.boxed();
        #[cfg(target_arch = "wasm32")]
        let lookup = lookup.boxed_local();
        lookup.shared()
    }

    /// The GEFS mean and spread at the tapped point, keyed and cached like the meteogram beside it
    /// (same point, 15-minute TTL) plus the picker, so switching field or period is a
    /// fresh fetch rather than a stale hit.
    fn fetch_plume(&mut self, lon: f64, lat: f64) {
        let (y, x) = point_key(lon, lat);
        let key = (y, x, self.plume_ui);
        select(&mut self.plume_rx, key);
        self.plume_cache
            .retain(|_, (when, _)| when.elapsed().as_secs() < TTL);
        if let Some((when, points)) = self.plume_cache.get(&key) {
            if when.elapsed().as_secs() < TTL {
                self.plume_state = ui::forecast_window::PlumeState::Ready(points.clone());
                return;
            }
        }
        self.plume_state = ui::forecast_window::PlumeState::Loading;
        if self.plume_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (job, registration) = pending(rx);
        self.plume_rx = Some((key, job));
        let http = self.http.clone();
        let picker = self.plume_ui;
        let hours = picker.period.plume_hours();
        self.spawner.spawn(async move {
            let _ = Abortable::new(
                async move {
                    let res =
                        wxdata::ensemble::fetch_gefs_plume(&http, picker.field, lon, lat, &hours)
                            .await
                            .map_err(|e| wxdata::forecast::reason(&e));
                    let _ = tx.send(res);
                },
                registration,
            )
            .await;
        });
    }

    /// Current conditions for the forecast point, on the same cache cell and TTL as the forecast.
    /// A failure (offshore, no station, API down) simply sends nothing — the window drops the
    /// "Now" line rather than showing an error for a decoration.
    fn fetch_point_obs(&mut self, key: (i32, i32), place: PlaceLookup) {
        select(&mut self.forecast_obs_rx, key);
        self.forecast_obs_cache
            .retain(|k, (when, ..)| *k == key || when.elapsed().as_secs() < TTL);
        if self.forecast_obs_rx.is_some() {
            return;
        }
        if let Some((when, ..)) = self.forecast_obs_cache.get(&key) {
            if when.elapsed().as_secs() < TTL {
                return;
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (job, registration) = pending(rx);
        self.forecast_obs_rx = Some((key, job));
        let http = self.http.clone();
        self.spawner.spawn(async move {
            let _ = Abortable::new(
                async move {
                    let place = place.await;
                    let wxdata::forecast::Place::Nws(points) = &*place else {
                        return;
                    };
                    match wxdata::obs::fetch_nearest_at(&http, points).await {
                        Ok(s) => {
                            if let Some(o) = s.obs.first() {
                                let _ = tx.send((s.station_id, o.clone()));
                            }
                        }
                        Err(e) => log::debug!("point obs unavailable: {e}"),
                    }
                },
                registration,
            )
            .await;
        });
    }

    /// Stop everything the page has out. However it was closed: its own ✕, or Back, which only
    /// clears the flag.
    fn stop_point_forecast(&mut self) {
        self.forecast_rx = None;
        self.forecast_obs_rx = None;
        self.plume_rx = None;
        self.point_models.stop();
    }

    fn take_forecast(&mut self, key: (i32, i32), answer: Answer) {
        use ui::forecast_window::State;
        let shown = match &self.forecast_state {
            State::Ready(f) if !self.forecast_standing.partial => Some(f),
            _ => None,
        };
        match answer {
            // Never over a whole forecast, which it would empty by half.
            Answer::Part(_) if shown.is_some() => {}
            Answer::Part(f) => {
                self.forecast_state = State::Ready(f);
                self.forecast_standing.partial = true;
            }
            Answer::Done(Ok(f)) => {
                let (f, kept) = match shown {
                    Some(before) => renewed(before, *f),
                    None => (*f, None),
                };
                // One without all its parts is asked for again at the next visit.
                if kept.is_none() && !f.hourly.is_empty() && !f.daily.is_empty() {
                    self.forecast_cache.insert(key, (Instant::now(), f.clone()));
                }
                self.forecast_state = State::Ready(Box::new(f));
                self.forecast_standing.checked = Some((clock(), Instant::now()));
                self.forecast_standing.error = kept;
                self.forecast_standing.partial = false;
            }
            Answer::Done(Err(e)) => {
                self.forecast_standing.partial = false;
                if matches!(self.forecast_state, State::Ready(_)) {
                    self.forecast_standing.error = Some(e);
                } else {
                    self.forecast_state = State::Failed(e);
                }
            }
        }
    }

    pub(super) fn point_forecast_window(&mut self, ctx: &egui::Context) {
        if !self.forecast_open {
            self.stop_point_forecast();
            return;
        }
        // Point forecast: drain the fetch, cache the win, then draw.
        while let Some((key, rx)) = &self.forecast_rx {
            let key = *key;
            let answer = match rx.rx.try_recv() {
                Ok(a) => a,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    Answer::Done(Err("The request was interrupted.".into()))
                }
            };
            if matches!(answer, Answer::Done(_)) {
                self.forecast_rx = None;
            }
            self.take_forecast(key, answer);
        }
        if let Some((key, rx)) = &self.forecast_obs_rx {
            if let Some(res) = receive_obs(&rx.rx) {
                let key = *key;
                self.forecast_obs_rx = None;
                if let Some((station, ob)) = res {
                    self.forecast_obs_cache
                        .insert(key, (Instant::now(), station, ob));
                }
            }
        }
        // Ensemble plume: drain the fetch, cache it under (point, field, period).
        if let Some((key, rx)) = &self.plume_rx {
            if let Some(res) = receive(&rx.rx) {
                let key = *key;
                self.plume_rx = None;
                self.plume_state = match res {
                    Ok(points) => {
                        self.plume_cache
                            .insert(key, (Instant::now(), points.clone()));
                        ui::forecast_window::PlumeState::Ready(points)
                    }
                    Err(e) => ui::forecast_window::PlumeState::Failed(e),
                };
            }
        }
        if self.point_models.enabled {
            self.sync_point_models(ctx);
        }
        let at = self.forecast_at.unwrap_or((0.0, 0.0));
        let local = self.settings.time_display == crate::settings::TimeDisplay::SiteLocal;
        let zone = match &self.forecast_state {
            ui::forecast_window::State::Ready(f) => Some(f.time_zone),
            _ => None,
        };
        let tz = zone.flatten().filter(|_| local);
        let minute = self.minute_profile(at).map(|m| m.to_vec());
        let key = point_key(at.0, at.1);
        // The report stays up while a newer one is asked for: it says when it was measured.
        let report = match self.forecast_obs_cache.get(&key) {
            Some((_, station, ob)) => ui::forecast_window::Report::At(station, ob),
            None if self.forecast_obs_rx.is_some() => ui::forecast_window::Report::Waiting,
            None => ui::forecast_window::Report::None,
        };
        let point = ui::forecast_window::Point {
            at,
            now: clock(),
            tz,
            zone_missing: local && zone.is_some_and(|z| z.is_none()),
            unit: self.settings.temp_unit,
            minute: minute.as_deref(),
            report,
            busy: self.forecast_rx.is_some(),
            checked: self.forecast_standing.checked.map(|(t, _)| t),
            error: self.forecast_standing.error.as_deref(),
        };
        let (point_models, temp_unit) = (&mut self.point_models, self.settings.temp_unit);
        let result = ui::forecast_window::show(
            ctx,
            &self.forecast_state,
            &point,
            &mut self.drawer,
            &mut |ui: &mut egui::Ui| {
                if point_models.enabled {
                    point_models.section(ui, at, tz, temp_unit);
                    return;
                }
                // Measured: docs/certification/forecast-phone.
                ui.weak(
                    "Comparing models reads every hour of each model's files: over 100 MB for \
                     four models over two days.",
                );
                if ui::forecast_window::button(ui, "Compare forecast models") {
                    point_models.enabled = true;
                    ui.ctx().request_repaint();
                }
            },
            &mut self.plume_ui,
            &self.plume_state,
        );
        if self.forecast_rx.is_some() || self.plume_rx.is_some() || self.forecast_obs_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        // Left open, the page renews itself; behind another window it asks for nothing.
        let due = result.shown
            && self.forecast_rx.is_none()
            && old(self.forecast_standing.checked.map(|(_, t)| t))
            && old(self.forecast_standing.asked);
        if result.refresh || due {
            self.forecast_cache.remove(&key);
            if let Some(report) = self.forecast_obs_cache.get_mut(&key) {
                // Kept to show, but no longer good enough not to ask.
                if let Some(t) = Instant::now().checked_sub(std::time::Duration::from_secs(TTL)) {
                    report.0 = t;
                }
            }
            self.fetch_point_forecast(at.0, at.1);
        } else if result.plume_changed {
            self.fetch_plume(at.0, at.1);
        }
        if !result.open {
            self.stop_point_forecast();
            self.forecast_open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_missing_product_keeps_the_one_before_from_the_same_office_only() {
        let t = |s| DateTime::from_timestamp(s, 0).unwrap();
        let part = |office: &str, daily: bool, hourly: bool, issued| {
            let rows = |some: bool| match some {
                true => vec![wxdata::forecast::Period::default()],
                false => Vec::new(),
            };
            wxdata::forecast::PointForecast {
                office: office.into(),
                time_zone: None,
                daily_issued: daily.then(|| t(issued)),
                hourly_issued: hourly.then(|| t(issued)),
                daily: rows(daily),
                hourly: rows(hourly),
                instead_of_nws: None,
            }
        };
        let old = part("NWS OUN", true, true, 1);
        let (now, why) = renewed(&old, part("NWS OUN", true, false, 2));
        assert_eq!(
            (now.daily_issued, now.hourly_issued),
            (Some(t(2)), Some(t(1)))
        );
        assert!(why.unwrap().contains("hourly"));
        let (now, why) = renewed(&old, part("NWS OUN", true, true, 2));
        assert_eq!((now.hourly_issued, why), (Some(t(2)), None));
        // Another office's hours are never put beside this one's days.
        let (now, why) = renewed(&old, part("Open-Meteo", true, false, 2));
        assert!(now.hourly.is_empty() && why.is_none());
    }

    #[test]
    fn returning_to_cached_point_drops_late_delivery() {
        let a = point_key(-97.301, 35.302);
        let b = point_key(-97.302, 35.302);
        assert_ne!(a, b);
        let (tx, rx) = std::sync::mpsc::channel();
        let (job, _registration) = pending(rx);
        let handle = job.handle.clone();
        let mut pending = Some((a, job));
        select(&mut pending, a);
        assert!(pending.is_some());
        select(&mut pending, b);
        assert!(pending.is_none());
        assert!(tx.send(42).is_err());
        assert!(handle.is_aborted());
    }
    #[test]
    fn changing_plume_picker_also_discards_queued_response() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(42).unwrap();
        let mut pending = Some(((1, 2, "wind"), pending(rx).0));
        select(&mut pending, (1, 2, "temperature"));
        assert!(pending.is_none());
    }
    #[test]
    fn guidance_waits_for_intent_on_phone_or_battery_saver() {
        assert!(defer_guidance(true, false));
        assert!(defer_guidance(false, true));
        assert!(!defer_guidance(false, false));
    }
    #[test]
    fn disconnected_request_leaves_loading_state() {
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
        assert!(receive(&rx).is_none());
        drop(tx);
        assert!(receive(&rx).unwrap().is_err());
    }
}

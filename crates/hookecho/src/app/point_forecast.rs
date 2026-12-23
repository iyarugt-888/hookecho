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
        self.forecast_at = Some((lon, lat));
        self.forecast_open = true;
        self.fetch_point_obs(key, lon, lat);
        if !defer || !matches!(self.plume_state, ui::forecast_window::PlumeState::Idle) {
            self.fetch_plume(lon, lat);
        }
        select(&mut self.forecast_rx, key);
        self.forecast_cache
            .retain(|_, (when, _)| when.elapsed().as_secs() < TTL);
        if let Some((when, f)) = self.forecast_cache.get(&key) {
            if when.elapsed().as_secs() < TTL {
                self.forecast_state = ui::forecast_window::State::Ready(Box::new(f.clone()));
                return;
            }
        }
        self.forecast_state = ui::forecast_window::State::Loading;
        if self.forecast_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (job, registration) = pending(rx);
        self.forecast_rx = Some((key, job));
        let http = self.http.clone();
        self.spawner.spawn(async move {
            let _ = Abortable::new(
                async move {
                    let res = wxdata::forecast::fetch(&http, lat, lon)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(res);
                },
                registration,
            )
            .await;
        });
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
                            .map_err(|e| e.to_string());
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
    fn fetch_point_obs(&mut self, key: (i32, i32), lon: f64, lat: f64) {
        select(&mut self.forecast_obs_rx, key);
        self.forecast_obs_cache
            .retain(|_, (when, ..)| when.elapsed().as_secs() < TTL);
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
                    match wxdata::obs::fetch_nearest(&http, lat, lon).await {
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

    pub(super) fn point_forecast_window(&mut self, ctx: &egui::Context) {
        // Point forecast: drain the fetch, cache the win, then draw.
        if let Some((key, rx)) = &self.forecast_rx {
            if let Some(res) = receive(&rx.rx) {
                let key = *key;
                self.forecast_rx = None;
                self.forecast_state = match res {
                    Ok(f) => {
                        self.forecast_cache.insert(key, (Instant::now(), f.clone()));
                        ui::forecast_window::State::Ready(Box::new(f))
                    }
                    Err(e) => ui::forecast_window::State::Failed(e),
                };
            }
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
        if self.forecast_open {
            if self.point_models.enabled {
                self.sync_point_models(ctx);
            }
            let at = self.forecast_at.unwrap_or((0.0, 0.0));
            let tz = match (&self.forecast_state, self.settings.time_display) {
                (ui::forecast_window::State::Ready(f), crate::settings::TimeDisplay::SiteLocal) => {
                    f.time_zone
                }
                _ => None,
            };
            let minute = self.minute_profile(at).map(|m| m.to_vec());
            let key = point_key(at.0, at.1);
            let now = self
                .forecast_obs_cache
                .get(&key)
                .filter(|(when, ..)| when.elapsed().as_secs() < TTL)
                .map(|(_, station, ob)| (station.as_str(), ob));
            let (point_models, temp_unit) = (&mut self.point_models, self.settings.temp_unit);
            let result = ui::forecast_window::show(
                ctx,
                &self.forecast_state,
                at,
                tz,
                temp_unit,
                minute.as_deref(),
                now,
                &mut self.drawer,
                &mut |ui: &mut egui::Ui| {
                    if point_models.enabled {
                        point_models.section(ui, at, tz, temp_unit);
                    } else if ui.button("Compare forecast models").clicked() {
                        point_models.enabled = true;
                        ui.ctx().request_repaint();
                    }
                },
                &mut self.plume_ui,
                &self.plume_state,
            );
            if self.forecast_rx.is_some()
                || self.plume_rx.is_some()
                || self.forecast_obs_rx.is_some()
            {
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
            if result.refresh {
                self.forecast_cache.remove(&key);
                self.forecast_obs_cache.remove(&key);
                self.fetch_point_forecast(at.0, at.1);
            } else if result.plume_changed {
                self.fetch_plume(at.0, at.1);
            }
            if !result.open {
                self.forecast_rx = None;
                self.forecast_obs_rx = None;
                self.plume_rx = None;
                self.point_models.stop();
                self.forecast_open = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

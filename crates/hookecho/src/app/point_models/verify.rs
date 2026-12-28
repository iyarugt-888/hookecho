//! How the forecasts held for a place did: their temperature and wind beside what an airport
//! station near it reported at the same hours. Only what was read here while it was still a
//! forecast is counted, by how far ahead it was, and no model is called the better one.
use super::*;
use crate::ui::forecast_window::{button, card_time, touch_rows};
use egui::RichText;
use wxdata::metar::{Report, NEAR_VALID_MIN};

/// Stations this far off may be used, km.
const REACH_KM: f64 = 50.0;
/// Fewer pairs than this say little.
const FEW: usize = 10;
/// The hours ahead that are counted together.
const BANDS: [(u16, u16); 5] = [(1, 6), (7, 12), (13, 24), (25, 48), (49, 384)];
/// What a station takes for an hour, as read here on 2026-12-28, bytes.
const REPORT_BYTES: u64 = 600;

type Reports = Result<Vec<Report>, String>;

/// The reports held for one place.
struct Held {
    cell: (i32, i32),
    reports: Vec<Report>,
    /// From when on they were asked for.
    since: DateTime<Utc>,
    at: DateTime<Utc>,
}

#[derive(Default)]
pub(super) struct Verify {
    ask: Option<i64>,
    #[allow(clippy::type_complexity)]
    reading: Option<(
        (i32, i32),
        DateTime<Utc>,
        std::sync::mpsc::Receiver<Reports>,
        Stop,
    )>,
    held: Option<Held>,
    trouble: Option<String>,
    station: Option<String>,
}

/// A forecast hour that has passed, with the report that goes with it.
#[derive(Debug, Clone, PartialEq)]
struct Pair {
    valid: DateTime<Utc>,
    lead: u16,
    forecast: f32,
    observed: f32,
    /// Minutes from the hour to the report.
    offset: i64,
}

/// The report of `station` nearest `valid` that has the quantity.
fn report<'a>(
    reports: &'a [Report],
    station: &str,
    valid: DateTime<Utc>,
    value: impl Fn(&Report) -> Option<f32>,
) -> Option<(&'a Report, f32)> {
    reports
        .iter()
        .filter(|r| {
            r.icao == station && (r.time - valid).num_seconds().abs() <= NEAR_VALID_MIN * 60
        })
        .filter_map(|r| Some((r, value(r)?)))
        .min_by_key(|(r, _)| (r.time - valid).num_seconds().abs())
}

/// Mean signed error and mean absolute error of some pairs.
fn errors(pairs: &[&Pair], convert: &dyn Fn(f32) -> f32) -> (f32, f32) {
    let n = pairs.len().max(1) as f32;
    let d = |p: &&Pair| convert(p.forecast) - convert(p.observed);
    (
        pairs.iter().map(d).sum::<f32>() / n,
        pairs.iter().map(|p| d(p).abs()).sum::<f32>() / n,
    )
}

/// "2.1 too high", "0.4 too low" or "even".
fn signed(e: f32) -> String {
    match e {
        e if e.abs() < 0.05 => "even".into(),
        e if e > 0.0 => format!("{e:.1} too high"),
        e => format!("{:.1} too low", -e),
    }
}

impl Verify {
    pub fn stop(&mut self) {
        (self.ask, self.reading, self.trouble, self.station) = (None, None, None, None);
    }

    /// Take what came, and start what was asked for at `(lon, lat)`.
    pub fn sync(
        &mut self,
        http: &reqwest::Client,
        spawner: &crate::rt::Spawner,
        ctx: &egui::Context,
        cell: (i32, i32),
        (lon, lat): (f64, f64),
        now: DateTime<Utc>,
    ) {
        if self.held.as_ref().is_some_and(|h| h.cell != cell) {
            self.held = None;
        }
        if let Some((of, since, rx, _)) = &self.reading {
            let (of, since) = (*of, *since);
            let got = match rx.try_recv() {
                Ok(got) => Some(got),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Err("the reading stopped".into())),
            };
            if let Some(got) = got {
                self.reading = None;
                match got {
                    Ok(reports) => {
                        self.trouble = None;
                        self.held = Some(Held {
                            cell: of,
                            reports,
                            since,
                            at: now,
                        });
                    }
                    Err(why) => self.trouble = Some(why),
                }
            }
        }
        let Some(hours) = self.ask.take() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        let (stop, registration) = futures_util::future::AbortHandle::new_pair();
        let since = now - chrono::Duration::hours(hours);
        self.reading = Some((cell, since, rx, Stop(Some(stop))));
        let (half, http, ctx) = (REACH_KM / 111.2, http.clone(), ctx.clone());
        let wide = half / lat.to_radians().cos().max(0.05);
        let area = (lon - wide, lat - half, lon + wide, lat + half);
        let job = async move {
            let got = wxdata::metar::fetch_hours(&http, area, hours as u32).await;
            let _ = tx.send(got.map_err(|e| wxdata::forecast::reason(&e)));
            ctx.request_repaint();
        };
        spawner.spawn(async move {
            let _ = futures_util::future::Abortable::new(job, registration).await;
        });
    }
}

impl PointModels {
    /// What was forecast here of the product on show, for hours that have passed, by model and by
    /// how it was read; and how many hours are still ahead.
    #[allow(clippy::type_complexity)]
    fn past(
        &self,
        cell: (i32, i32),
        now: DateTime<Utc>,
    ) -> (
        Vec<((PointModel, bool), Vec<(DateTime<Utc>, u16, f32)>)>,
        usize,
    ) {
        let (mut all, mut ahead) = (Vec::new(), 0);
        for m in ALL {
            for small in [true, false] {
                let mut hours = Vec::new();
                for (run, set) in self.cache.runs(cell, m, &self.product, small) {
                    for (lead, v) in &set.leads {
                        let valid = run + chrono::Duration::hours(i64::from(*lead));
                        match v {
                            // Hour 0 is the model's own analysis, not a forecast.
                            Some(_) if valid > now => ahead += 1,
                            Some(v) if *lead > 0 => hours.push((valid, *lead, *v)),
                            _ => {}
                        }
                    }
                }
                if !hours.is_empty() {
                    hours.sort_by_key(|(t, l, _)| (std::cmp::Reverse(*t), *l));
                    all.push(((m, small), hours));
                }
            }
        }
        (all, ahead)
    }

    /// The section under the history.
    pub(super) fn verification(
        &mut self,
        ui: &mut egui::Ui,
        at: (f64, f64),
        tz: Option<wxdata::tz::Tz>,
        now: DateTime<Utc>,
        (unit, decimals, convert): (&str, usize, &dyn Fn(f32) -> f32),
    ) {
        let Some((cell, _)) = self.key else { return };
        if self.cache.held(cell) == 0 {
            return;
        }
        touch_rows(ui);
        egui::CollapsingHeader::new("Forecasts against a station")
            .id_salt("point_models_verify")
            .show(ui, |ui| {
                self.verify_body(ui, cell, at, tz, now, (unit, decimals, convert));
            });
    }

    fn verify_body(
        &mut self,
        ui: &mut egui::Ui,
        cell: (i32, i32),
        at: (f64, f64),
        tz: Option<wxdata::tz::Tz>,
        now: DateTime<Utc>,
        (unit, decimals, convert): (&str, usize, &dyn Fn(f32) -> f32),
    ) {
        let value: fn(&Report) -> Option<f32> = match self.product {
            Product::Quick(Quick::Temp2m) => |r| r.temp_c,
            Product::Quick(Quick::Wind10m) => |r| r.wspd_kt,
            _ => {
                ui.label("Stations are compared for temperature and wind speed.");
                ui.horizontal_wrapped(|ui| {
                    touch_rows(ui);
                    for q in [Quick::Temp2m, Quick::Wind10m] {
                        if button(ui, q.label()) {
                            (self.product, self.changed) = (Product::Quick(q), true);
                        }
                    }
                });
                return;
            }
        };
        let (past, ahead) = self.past(cell, now);
        let Some(oldest) = past.iter().flat_map(|(_, h)| h).map(|h| h.0).min() else {
            ui.label(format!(
                "No hour forecast here has passed yet; {ahead} are ahead. Save this place and look \
                 again later."
            ));
            return;
        };
        // From a little before the oldest hour, so that its report is among them.
        let hours = ((now - oldest).num_minutes() + NEAR_VALID_MIN + 59) / 60;
        let enough = self
            .verify
            .held
            .as_ref()
            .is_some_and(|h| h.since <= oldest && now - h.at < chrono::Duration::minutes(30));
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            if self.verify.reading.is_some() {
                ui.spinner();
                if button(ui, "Stop reading reports") {
                    self.verify.reading = None;
                }
                return;
            }
            if let Some(why) = &self.verify.trouble {
                ui.colored_label(section::WARN, format!("No station reports: {why}."));
            }
            if !enough {
                let over = if self.metered { " on mobile data" } else { "" };
                let size = section::size_text(hours as u64 * REPORT_BYTES * 3);
                let text = format!("Get station reports\nabout {size}{over}");
                if button(ui, &text) {
                    self.verify.trouble = None;
                    self.verify.ask = Some(hours);
                    ui.ctx().request_repaint();
                }
            }
        });
        let Some(held) = &self.verify.held else {
            ui.weak("Airport reports from the National Weather Service's Aviation Weather Center.");
            return;
        };
        // Stations by distance, each with how many of the hours it answers for.
        let mut stations: Vec<(f64, &Report)> = Vec::new();
        for r in &held.reports {
            if stations.iter().all(|(_, s)| s.icao != r.icao) {
                let km = wxdata::route::haversine_m([at.0, at.1], [r.lon, r.lat]) / 1000.0;
                stations.push((km, r));
            }
        }
        stations.retain(|(km, _)| *km <= REACH_KM);
        stations.sort_by(|a, b| a.0.total_cmp(&b.0));
        let answers = |id: &str| {
            past.iter()
                .flat_map(|(_, h)| h)
                .any(|(t, ..)| report(&held.reports, id, *t, value).is_some())
        };
        stations.retain(|(_, s)| answers(&s.icao));
        stations.truncate(3);
        let Some(near) = stations.first() else {
            ui.label(format!(
                "No station within {REACH_KM:.0} km reported this within {NEAR_VALID_MIN} minutes \
                 of a forecast hour."
            ));
            return;
        };
        let pick = self.verify.station.clone();
        let (km, station) = stations
            .iter()
            .find(|(_, s)| Some(&s.icao) == pick.as_ref())
            .unwrap_or(near);
        let mut other = None;
        ui.horizontal_wrapped(|ui| {
            touch_rows(ui);
            for (km, s) in &stations {
                let text = format!("{}, {km:.0} km", s.icao);
                if ui.selectable_label(s.icao == station.icao, text).clicked() {
                    other = Some(s.icao.clone());
                }
            }
        });
        ui.label(format!("{} is {km:.1} km from this place.", station.name));
        for ((m, small), hours) in &past {
            let pairs: Vec<Pair> = hours
                .iter()
                .filter_map(|(valid, lead, forecast)| {
                    let (r, observed) = report(&held.reports, &station.icao, *valid, value)?;
                    Some(Pair {
                        valid: *valid,
                        lead: *lead,
                        forecast: *forecast,
                        observed,
                        offset: (r.time - *valid).num_minutes(),
                    })
                })
                .collect();
            let way = match (small, m.cut()) {
                (true, _) => ", nearest grid point",
                (false, Some(_)) => ", whole field",
                (false, None) => "",
            };
            ui.add_space(6.0);
            ui.label(RichText::new(format!("{}{way}", m.label())).color(model_color(*m)));
            let lost = hours.len() - pairs.len();
            if !pairs.is_empty() {
                scores(ui, (*m, *small), &pairs, unit, convert);
                let off =
                    |f: fn(i64, i64) -> i64, z: i64| pairs.iter().map(|p| p.offset).fold(z, f);
                let (a, b) = (off(i64::min, i64::MAX), off(i64::max, i64::MIN));
                ui.weak(match a == b {
                    true => format!("Reports are {} the hour.", minutes(a)),
                    false => format!(
                        "Reports are from {} to {} the hour.",
                        minutes(a),
                        minutes(b)
                    ),
                });
            }
            if lost > 0 {
                let s = if lost == 1 { "hour has" } else { "hours have" };
                ui.weak(format!(
                    "{lost} forecast {s} no report within {NEAR_VALID_MIN} minutes."
                ));
            }
            if !pairs.is_empty() {
                let salt = ("point_models_pairs", m.id(), *small);
                touch_rows(ui);
                egui::CollapsingHeader::new(format!("Latest hours, {}", m.label()))
                    .id_salt(salt)
                    .show(ui, |ui| latest(ui, &pairs, tz, decimals, convert));
            }
        }
        ui.add_space(6.0);
        ui.weak(format!(
            "Error is forecast minus report, in {unit}. A station is one spot and a grid point \
             stands for some square kilometres. Hours in a row share their weather, so fewer than \
             {FEW} pairs say little. Models are not ranked."
        ));
        if ahead > 0 {
            ui.weak(format!("{ahead} forecast hours are still ahead."));
        }
        ui.weak(format!(
            "Reports: Aviation Weather Center, read {}.",
            section::ago(now - held.at)
        ));
        if other.is_some() {
            self.verify.station = other;
        }
    }
}

/// "7 min before", "on".
fn minutes(offset: i64) -> String {
    match offset {
        0 => "on".into(),
        m if m < 0 => format!("{} min before", -m),
        m => format!("{m} min after"),
    }
}

/// Errors by how far ahead the forecast was.
fn scores(
    ui: &mut egui::Ui,
    id: (PointModel, bool),
    pairs: &[Pair],
    unit: &str,
    convert: &dyn Fn(f32) -> f32,
) {
    egui::Grid::new(("point_models_scores", id.0.id(), id.1))
        .striped(true)
        .num_columns(4)
        .show(ui, |ui| {
            for head in ["Ahead", "Pairs", "Mean error", "Mean miss"] {
                ui.weak(head);
            }
            ui.end_row();
            for (a, b) in BANDS {
                let own: Vec<&Pair> = pairs.iter().filter(|p| (a..=b).contains(&p.lead)).collect();
                if own.is_empty() {
                    continue;
                }
                let (bias, mae) = errors(&own, convert);
                ui.label(match b {
                    384 => format!("over {} h", a - 1),
                    _ => format!("{a}\u{2013}{b} h"),
                });
                ui.label(match own.len() {
                    n if n < FEW => format!("{n}, few"),
                    n => n.to_string(),
                });
                ui.label(signed(bias));
                ui.label(format!("{mae:.1} {unit}"));
                ui.end_row();
            }
        });
}

/// The last hours one by one.
fn latest(
    ui: &mut egui::Ui,
    pairs: &[Pair],
    tz: Option<wxdata::tz::Tz>,
    decimals: usize,
    convert: &dyn Fn(f32) -> f32,
) {
    egui::Grid::new("point_models_pairs_grid")
        .striped(true)
        .num_columns(4)
        .show(ui, |ui| {
            for head in ["Hour", "Ahead", "Forecast", "Report"] {
                ui.weak(head);
            }
            ui.end_row();
            for p in pairs.iter().take(12) {
                let day = p.valid.with_timezone(&tz.unwrap_or(wxdata::tz::Tz::UTC));
                ui.label(format!("{} {}", day.format("%a"), card_time(p.valid, tz)));
                ui.label(format!("{} h", p.lead));
                ui.label(format!("{:.decimals$}", convert(p.forecast)));
                ui.label(format!(
                    "{:.decimals$}, {}",
                    convert(p.observed),
                    minutes(p.offset)
                ));
                ui.end_row();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(m: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_791_763_200 + m * 60, 0).unwrap()
    }

    fn rep(icao: &str, m: i64, temp: Option<f32>) -> Report {
        Report {
            icao: icao.into(),
            name: icao.into(),
            lat: 35.0,
            lon: -97.0,
            time: t(m),
            temp_c: temp,
            wspd_kt: None,
        }
    }

    #[test]
    fn a_report_goes_with_an_hour_only_when_near_and_complete() {
        let all = [
            rep("KAAA", -7, Some(10.0)),
            rep("KAAA", 2, None),
            rep("KAAA", 44, Some(12.0)),
            rep("KBBB", 0, Some(30.0)),
        ];
        let of = |s: &str, m| report(&all, s, t(m), |r| r.temp_c).map(|r| r.1);
        assert_eq!(
            of("KAAA", 0),
            Some(10.0),
            "the nearer one has no temperature"
        );
        assert_eq!(of("KAAA", 60), None, "16 minutes off");
        assert_eq!(of("KBBB", 0), Some(30.0));
        assert_eq!(of("KCCC", 0), None);
        assert!(report(&all, "KBBB", t(0), |r| r.wspd_kt).is_none());
    }

    #[test]
    fn errors_are_forecast_minus_report_in_the_unit_shown() {
        let p = |f, o| Pair {
            valid: t(0),
            lead: 1,
            forecast: f,
            observed: o,
            offset: 0,
        };
        let (a, b) = (p(12.0, 10.0), p(9.0, 10.0));
        let (bias, mae) = errors(&[&a, &b], &|c| c);
        assert_eq!((bias, mae), (0.5, 1.5));
        let (bias, mae) = errors(&[&a, &b], &|c| c * 1.8 + 32.0);
        assert!((bias - 0.9).abs() < 1e-4 && (mae - 2.7).abs() < 1e-4);
        assert_eq!(signed(2.0), "2.0 too high");
        assert_eq!(signed(-0.44), "0.4 too low");
        assert_eq!(signed(0.01), "even");
    }
}

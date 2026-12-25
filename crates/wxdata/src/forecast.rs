//! NWS point forecast: the plain "what's the weather going to do here" product.
//!
//! Everything else in this app answers a radar question. This one answers the question a person
//! actually asks when they open a weather app, and it's the only NWS endpoint we use that returns
//! a forecast rather than an observation or a warning.
//!
//! The NWS grid stops at the US border, so when `/points` doesn't answer, [`fetch`] falls back to
//! the global [`crate::openmeteo`] forecast. That also covers a transient NWS 500 for a US point,
//! which now yields somebody's forecast instead of an error — the `office` field says which.

use crate::alerts::USER_AGENT;
use chrono::{DateTime, Utc};

const API: &str = "https://api.weather.gov";

/// One forecast period — a named half-day for the daily view, or one hour for the hourly strip.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Period {
    pub start: DateTime<Utc>,
    /// "This Afternoon", "Tuesday Night" — empty for hourly periods.
    pub name: String,
    pub temp_f: f32,
    /// Chance of precipitation, when the grid publishes one.
    pub precip_pct: Option<u8>,
    /// "Scattered Showers And Thunderstorms".
    pub short: String,
    /// "10 to 15 mph".
    pub wind: String,
    /// Sustained wind in mph, parsed out of [`Period::wind`] for charting.
    ///
    /// This endpoint publishes wind as prose, not numbers, and it publishes no gust at all —
    /// gusts live in the raw gridpoint product, which is a different fetch. A range ("10 to 15")
    /// reads as its upper bound, which is what a wind chart should show.
    pub wind_mph: Option<f32>,
    /// Wind direction in degrees the wind blows *from*, parsed from the compass point.
    pub wind_deg: Option<f32>,
    pub is_day: bool,
}

/// Largest number of mph in a National Weather Service wind string.
///
/// The strings are "10 mph", "10 to 15 mph", or empty. Taking the maximum makes a plain speed
/// and the top of a range read the same way.
fn parse_wind_mph(s: &str) -> Option<f32> {
    s.split(|c: char| !c.is_ascii_digit())
        .filter(|t| !t.is_empty())
        .filter_map(|t| t.parse::<f32>().ok())
        .fold(None, |acc: Option<f32>, v| {
            Some(acc.map_or(v, |a| a.max(v)))
        })
}

/// A compass point ("NNW") as degrees the wind blows from.
fn parse_wind_deg(s: &str) -> Option<f32> {
    const POINTS: [&str; 16] = [
        "N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW",
        "NW", "NNW",
    ];
    let s = s.trim();
    POINTS
        .iter()
        .position(|p| p.eq_ignore_ascii_case(s))
        .map(|i| i as f32 * 22.5)
}

/// A point forecast: named periods out ~7 days, plus hour-by-hour for the near term.
#[derive(Debug, Clone, Default)]
pub struct PointForecast {
    /// Which office and grid cell answered — worth showing, it's the provenance.
    pub office: String,
    pub time_zone: Option<crate::tz::Tz>,
    pub daily_issued: Option<DateTime<Utc>>,
    pub hourly_issued: Option<DateTime<Utc>>,
    pub daily: Vec<Period>,
    pub hourly: Vec<Period>,
    /// Why the National Weather Service's own forecast is not this one, at a place it covers.
    pub instead_of_nws: Option<String>,
}

fn parse_periods(body: &str) -> anyhow::Result<Vec<Period>> {
    let v: serde_json::Value = serde_json::from_str(body)?;
    let arr = v
        .pointer("/properties/periods")
        .and_then(|p| p.as_array())
        .ok_or_else(|| anyhow::anyhow!("forecast has no periods"))?;
    let mut periods: Vec<_> = arr
        .iter()
        .filter_map(|p| {
            let start = p
                .get("startTime")
                .and_then(|s| s.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())?
                .with_timezone(&Utc);
            Some(Period {
                start,
                name: p
                    .get("name")
                    .and_then(|s| s.as_str())
                    .unwrap_or_default()
                    .to_string(),
                // Hourly periods are always °F from this API; the unit field says so explicitly.
                temp_f: p
                    .get("temperature")
                    .and_then(|t| t.as_f64())
                    .unwrap_or(f64::NAN) as f32,
                precip_pct: p
                    .pointer("/probabilityOfPrecipitation/value")
                    .and_then(|x| x.as_u64())
                    .filter(|&n| n <= 100)
                    .map(|x| x as u8),
                short: p
                    .get("shortForecast")
                    .and_then(|s| s.as_str())
                    .unwrap_or_default()
                    .to_string(),
                wind: match (
                    p.get("windSpeed").and_then(|s| s.as_str()),
                    p.get("windDirection").and_then(|s| s.as_str()),
                ) {
                    (Some(s), Some(d)) if !d.is_empty() => format!("{d} {s}"),
                    (Some(s), _) => s.to_string(),
                    _ => String::new(),
                },
                wind_mph: p
                    .get("windSpeed")
                    .and_then(|s| s.as_str())
                    .and_then(parse_wind_mph),
                wind_deg: p
                    .get("windDirection")
                    .and_then(|s| s.as_str())
                    .and_then(parse_wind_deg),
                is_day: p.get("isDaytime").and_then(|b| b.as_bool()).unwrap_or(true),
            })
        })
        .collect();
    periods.sort_by_key(|p| p.start);
    periods.dedup_by_key(|p| p.start);
    Ok(periods)
}

fn grid_periods(body: Option<&str>) -> (Option<DateTime<Utc>>, Vec<Period>) {
    let Some(body) = body else {
        return (None, Vec::new());
    };
    let rows = parse_periods(body).unwrap_or_default();
    if rows.is_empty() {
        return (None, rows);
    }
    let issued = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            ["/properties/updateTime", "/properties/generatedAt"]
                .iter()
                .find_map(|path| {
                    DateTime::parse_from_rfc3339(v.pointer(path)?.as_str()?)
                        .ok()
                        .map(|t| t.with_timezone(&Utc))
                })
        });
    (issued, rows)
}

/// Why a request got no answer, in a few words. Never the address asked: it is long, and it has the
/// tapped place in it.
pub fn reason(e: &anyhow::Error) -> String {
    match e.downcast_ref::<reqwest::Error>() {
        Some(r) if r.is_timeout() => "timed out".into(),
        Some(r) => match r.status() {
            Some(s) => format!("HTTP {}", s.as_u16()),
            None => "no connection".into(),
        },
        None => format!("{e:#}"),
    }
}

async fn get(http: &reqwest::Client, url: &str) -> anyhow::Result<String> {
    http.get(crate::net::fetch_url(url))
        .timeout(crate::net::FEED_TIMEOUT)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/geo+json")
        .send()
        .await?
        .error_for_status()?
        .text()
        .await
        .map_err(anyhow::Error::from)
}

/// What the NWS says about a place: its grid cell and stations. The forecast ([`fetch_with`]) and
/// the nearest observation ([`crate::obs::fetch_nearest_at`]) both start from it, so one answer
/// serves both.
#[derive(Debug, Clone)]
pub enum Place {
    /// The `/points` body.
    Nws(String),
    /// The NWS does not forecast here (its 404).
    Outside,
    /// It did not answer, and why.
    Down(String),
}

pub async fn place(http: &reqwest::Client, lat: f64, lon: f64) -> Place {
    match get(http, &format!("{API}/points/{lat:.4},{lon:.4}")).await {
        Ok(body) if serde_json::from_str::<serde_json::Value>(&body).is_ok() => Place::Nws(body),
        Ok(_) => Place::Down("unreadable answer".into()),
        Err(e) => match e.downcast_ref::<reqwest::Error>().and_then(|r| r.status()) {
            Some(s) if s.as_u16() == 404 => Place::Outside,
            _ => Place::Down(reason(&e)),
        },
    }
}

/// Fetch the forecast for `(lat, lon)`: `/points` resolves the grid cell, then the two forecast
/// URLs it hands back. Two round trips, same shape as [`crate::obs::fetch_nearest`].
pub async fn fetch(http: &reqwest::Client, lat: f64, lon: f64) -> anyhow::Result<PointForecast> {
    let place = place(http, lat, lon).await;
    fetch_with(http, lat, lon, &place, |_| {}).await
}

/// [`fetch`] at a `place` already looked up. The daily and hourly grids are separate products and
/// either can take most of a minute, so `part` gets the forecast with only the first of them as
/// soon as that is in.
pub async fn fetch_with(
    http: &reqwest::Client,
    lat: f64,
    lon: f64,
    place: &Place,
    part: impl Fn(PointForecast),
) -> anyhow::Result<PointForecast> {
    use futures_util::future::{select, Either};
    // Open-Meteo in the NWS's place, saying so where the NWS has a forecast of its own.
    let instead = |nws: Option<String>| async move {
        match (crate::openmeteo::fetch(http, lat, lon).await, nws) {
            (Ok(f), nws) => Ok(PointForecast {
                instead_of_nws: nws,
                ..f
            }),
            (Err(e), Some(why)) => {
                anyhow::bail!(
                    "National Weather Service: {why}. Open-Meteo: {}.",
                    reason(&e)
                )
            }
            (Err(e), None) => anyhow::bail!("Open-Meteo: {}.", reason(&e)),
        }
    };
    let points = match place {
        Place::Nws(body) => body,
        Place::Outside => return instead(None).await,
        Place::Down(why) => {
            log::info!("the NWS did not answer for a point ({why}); using Open-Meteo");
            return instead(Some(why.clone())).await;
        }
    };
    let pv: serde_json::Value = serde_json::from_str(points)?;
    let str_at = |ptr: &str| pv.pointer(ptr).and_then(|v| v.as_str()).map(str::to_string);
    // Provenance the window prints verbatim, so it has to name the provider, not just the office.
    let office = match str_at("/properties/cwa") {
        Some(cwa) if !cwa.is_empty() => format!("NWS {cwa}"),
        _ => "NWS".to_string(),
    };
    let mut out = PointForecast {
        office,
        time_zone: str_at("/properties/timeZone").and_then(|name| name.parse().ok()),
        ..Default::default()
    };

    // Independent products share the point lookup. Neither requires the other to succeed.
    let product = |url: Option<String>| async move {
        let Some(url) = url else {
            return (grid_periods(None), "no such forecast here".to_string());
        };
        match get(http, &url).await {
            Ok(body) => (grid_periods(Some(&body)), "no usable periods".to_string()),
            Err(e) => {
                log::warn!("NWS forecast product unavailable: {}", reason(&e));
                (grid_periods(None), reason(&e))
            }
        }
    };
    let daily = std::pin::pin!(product(str_at("/properties/forecast")));
    let hourly = std::pin::pin!(product(str_at("/properties/forecastHourly")));
    let (d, h) = match select(daily, hourly).await {
        Either::Left((d, hourly)) => {
            if !d.0 .1.is_empty() {
                let (daily_issued, daily) = d.0.clone();
                part(PointForecast {
                    daily_issued,
                    daily,
                    ..out.clone()
                });
            }
            (d, hourly.await)
        }
        Either::Right((h, daily)) => {
            if !h.0 .1.is_empty() {
                let (hourly_issued, hourly) = h.0.clone();
                part(PointForecast {
                    hourly_issued,
                    hourly,
                    ..out.clone()
                });
            }
            (daily.await, h)
        }
    };
    if d.0 .1.is_empty() && h.0 .1.is_empty() {
        return instead(Some(d.1)).await;
    }
    (out.daily_issued, out.daily) = d.0;
    (out.hourly_issued, out.hourly) = h.0;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a person reads about a failure has no address in it: the tapped place is part of it.
    #[test]
    fn a_reason_never_has_the_address_in_it() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = "http://127.0.0.1:9/points/35.3000,-97.3000";
        let e = rt.block_on(get(&http, url)).unwrap_err();
        assert!(format!("{e:?}").contains("35.3000"));
        assert_eq!(reason(&e), "no connection");
    }

    #[test]
    fn grid_products_keep_source_update_time_and_deduplicate_instants() {
        let (issued, rows) = grid_periods(Some(
            r#"{"properties":{
            "updateTime":"2026-10-31T20:00:00Z","generatedAt":"2026-10-31T21:00:00Z",
            "periods":[{"startTime":"2026-11-01T01:00:00-06:00"},
                       {"startTime":"2026-11-01T01:00:00-05:00"},
                       {"startTime":"2026-11-01T06:00:00Z"}]}}"#,
        ));
        assert_eq!(issued.unwrap().to_rfc3339(), "2026-10-31T20:00:00+00:00");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].start - rows[0].start, chrono::Duration::hours(1));
        assert!(grid_periods(Some("broken")).1.is_empty());
        assert!(grid_periods(None).1.is_empty());
    }

    const SAMPLE: &str = r#"{
      "properties": {
        "periods": [
          {
            "number": 1,
            "name": "This Afternoon",
            "startTime": "2026-07-25T15:00:00-05:00",
            "isDaytime": true,
            "temperature": 96,
            "temperatureUnit": "F",
            "probabilityOfPrecipitation": { "unitCode": "wmoUnit:percent", "value": 40 },
            "windSpeed": "10 to 15 mph",
            "windDirection": "S",
            "shortForecast": "Scattered Showers And Thunderstorms"
          },
          {
            "number": 2,
            "name": "Tonight",
            "startTime": "2026-07-25T19:00:00-05:00",
            "isDaytime": false,
            "temperature": 74,
            "temperatureUnit": "F",
            "probabilityOfPrecipitation": { "unitCode": "wmoUnit:percent", "value": null },
            "windSpeed": "5 mph",
            "windDirection": "",
            "shortForecast": "Mostly Clear"
          }
        ]
      }
    }"#;

    #[test]
    fn parses_periods() {
        let p = parse_periods(SAMPLE).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].name, "This Afternoon");
        assert_eq!(p[0].temp_f, 96.0);
        assert_eq!(p[0].precip_pct, Some(40));
        assert_eq!(p[0].wind, "S 10 to 15 mph");
        assert!(p[0].is_day);
        assert_eq!(p[0].short, "Scattered Showers And Thunderstorms");
    }

    #[test]
    fn null_precip_and_blank_direction_survive() {
        let p = parse_periods(SAMPLE).unwrap();
        assert_eq!(
            p[1].precip_pct, None,
            "null probability is absent, not zero"
        );
        assert_eq!(p[1].wind, "5 mph", "no direction, no leading space");
        assert!(!p[1].is_day);
    }

    #[test]
    fn start_times_are_utc_normalized() {
        let p = parse_periods(SAMPLE).unwrap();
        assert_eq!(p[0].start.to_rfc3339(), "2026-07-25T20:00:00+00:00");
    }

    #[test]
    fn missing_periods_is_an_error_not_a_panic() {
        assert!(parse_periods("{}").is_err());
        assert!(parse_periods("not json").is_err());
    }

    /// A range reads as its top; a plain speed reads as itself; prose without a number is None,
    /// not zero — a chart must not draw calm where the feed said nothing.
    #[test]
    fn wind_speed_comes_out_of_the_prose() {
        assert_eq!(parse_wind_mph("10 mph"), Some(10.0));
        assert_eq!(parse_wind_mph("10 to 15 mph"), Some(15.0));
        assert_eq!(parse_wind_mph(""), None);
        assert_eq!(parse_wind_mph("calm"), None);
    }

    #[test]
    fn compass_points_become_degrees() {
        assert_eq!(parse_wind_deg("N"), Some(0.0));
        assert_eq!(parse_wind_deg("E"), Some(90.0));
        assert_eq!(parse_wind_deg("SW"), Some(225.0));
        assert_eq!(parse_wind_deg("NNW"), Some(337.5));
        assert_eq!(parse_wind_deg(""), None);
        assert_eq!(parse_wind_deg("variable"), None);
    }
}

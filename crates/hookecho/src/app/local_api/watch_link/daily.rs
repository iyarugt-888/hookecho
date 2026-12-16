//! A point-only, activity-independent snapshot. Observation failure must not discard the forecast.
use super::{Duration, ForecastRequest, Utc, Value, json};
use wxdata::{forecast, obs};

fn period(p: &forecast::Period) -> Value {
    json!({"at":p.start.timestamp(), "day":p.is_day, "f":p.temp_f,
        "pop":p.precip_pct, "text":p.short.chars().take(72).collect::<String>(),
        "mph":p.wind_mph,"dir":p.wind_deg})
}

pub(super) async fn snapshot(http: &reqwest::Client, q: &ForecastRequest) -> String {
    let (fc, station) = futures_util::future::join(
        tokio::time::timeout(Duration::from_secs(40), forecast::fetch(http, q.lat, q.lon)),
        tokio::time::timeout(
            Duration::from_secs(25),
            obs::fetch_nearest(http, q.lat, q.lon),
        ),
    )
    .await;
    let now = Utc::now().timestamp();
    let mut result = json!({"v":1,"id":q.id,"lat":q.lat,"lon":q.lon,"now":now});
    if let Ok(Ok(f)) = fc {
        // The fallback's daily maxima use UTC calendar days. Regroup its hourly values
        // on the watch instead of assigning those maxima to a different local date.
        let fallback = f.office == "Open-Meteo";
        let hourly: Vec<_> = f
            .hourly
            .iter()
            .filter(|p| p.start.timestamp() + 3600 > now)
            .take(if fallback { 168 } else { 48 })
            .map(period)
            .collect();
        let daily: Vec<_> = f
            .daily
            .iter()
            .filter(|_| !fallback)
            .take(14)
            .map(period)
            .collect();
        if !hourly.is_empty() || !daily.is_empty() {
            result["forecast"] = json!({"source":f.office,"hourly":hourly,"daily":daily,
                "issued":f.daily_issued.map(|t|t.timestamp()),"hourlyIssued":f.hourly_issued.map(|t|t.timestamp())});
        }
    }
    if let Ok(Ok(s)) = station {
        let rows: Vec<_> = s
            .obs
            .iter()
            .filter_map(|o| {
                let at = o.time?.timestamp();
                if !(now - 86400..=now).contains(&at) {
                    return None;
                }
                Some(
                    json!({"at":at,"c":o.temp_c,"dew":o.dewpoint_c,"rh":o.rh,"kmh":o.wind_kmh,
                "gust":o.gust_kmh,"dir":o.wind_dir_deg,"pa":o.pressure_pa}),
                )
            })
            .take(72)
            .collect();
        if !rows.is_empty() {
            result["station"] =
                json!({"id":s.station_id,"name":s.name,"xy":s.coordinates,"rows":rows});
        }
    }
    if result["forecast"].is_null() && result["station"].is_null() {
        return String::new();
    }
    result["done"] = json!(
        result["forecast"]["hourly"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
            && !result["station"].is_null()
    );
    result.to_string()
}

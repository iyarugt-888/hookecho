//! Surface observations (METAR) from aviationweather.gov, for station-plot overlays.
//!
//! A bounding-box query returns the current METARs; each becomes a [`SurfaceOb`] the app draws as
//! a station circle (flight-category colored) with a wind barb and temperature / dewpoint. Barb
//! geometry is generated in a unit frame by [`barb_segments`] and rotated to the wind direction at
//! draw time.

use crate::alerts::USER_AGENT;

const METAR_URL: &str = "https://aviationweather.gov/api/data/metar";
const TAF_URL: &str = "https://aviationweather.gov/api/data/taf";

/// One surface observation (station plot).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SurfaceOb {
    pub icao: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub temp_c: Option<f32>,
    pub dewp_c: Option<f32>,
    /// Wind direction (° from north); `None` for variable ("VRB") or calm.
    pub wdir_deg: Option<f32>,
    pub wspd_kt: f32,
    /// Gust (kt); `None` when the station reported no gust.
    pub wgst_kt: Option<f32>,
    /// Altimeter setting (mb).
    pub altim_mb: Option<f32>,
    /// Field elevation (m).
    pub elev_m: Option<f32>,
    /// Observation time (Unix seconds).
    pub obs_time: Option<i64>,
    /// Flight category: VFR / MVFR / IFR / LIFR (empty if unreported).
    pub flt_cat: String,
    /// Significant wave height (ft) — buoys only; airports never report it.
    pub wvht_ft: Option<f32>,
    /// Dominant wave period (s) — buoys only.
    pub dpd_s: Option<f32>,
    pub raw: String,
}

/// Parse an aviationweather.gov METAR JSON array. Tolerant: skips entries missing lat/lon.
pub fn parse(json: &str) -> Vec<SurfaceOb> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in arr {
        let (Some(lat), Some(lon)) = (num(m, "lat"), num(m, "lon")) else {
            continue;
        };
        // wdir arrives as an int, or the string "VRB" for variable wind.
        let wdir_deg = m.get("wdir").and_then(|w| w.as_f64()).map(|d| d as f32);
        out.push(SurfaceOb {
            icao: str_of(m, "icaoId"),
            name: str_of(m, "name"),
            lat,
            lon,
            temp_c: num(m, "temp").map(|t| t as f32),
            dewp_c: num(m, "dewp").map(|t| t as f32),
            wdir_deg,
            wspd_kt: num(m, "wspd").map(|s| s as f32).unwrap_or(0.0),
            wgst_kt: num(m, "wgst").map(|s| s as f32),
            altim_mb: num(m, "altim").map(|s| s as f32),
            elev_m: num(m, "elev").map(|s| s as f32),
            obs_time: m.get("obsTime").and_then(|v| v.as_i64()),
            flt_cat: str_of(m, "fltCat"),
            // Waves are a buoy field; airports never report them.
            wvht_ft: None,
            dpd_s: None,
            raw: str_of(m, "rawOb"),
        });
    }
    out
}

fn str_of(m: &serde_json::Value, k: &str) -> String {
    m.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn num(m: &serde_json::Value, k: &str) -> Option<f64> {
    m.get(k).and_then(|v| v.as_f64())
}

/// Fetch the METARs within a lat/lon bounding box `(lat0, lon0, lat1, lon1)`. Capped at 200
/// stations. `USER_AGENT` identifies the app to NOAA.
pub async fn fetch_bbox(
    client: &reqwest::Client,
    lat0: f64,
    lon0: f64,
    lat1: f64,
    lon1: f64,
) -> anyhow::Result<Vec<SurfaceOb>> {
    let mut obs = Vec::new();
    for (w, e) in crate::regions::lon_spans(lon0, lon1) {
        obs.extend(fetch_span(client, lat0, w, lat1, e).await?);
    }
    Ok(obs)
}

/// [`fetch_bbox`] on one side of the antimeridian.
async fn fetch_span(
    client: &reqwest::Client,
    lat0: f64,
    lon0: f64,
    lat1: f64,
    lon1: f64,
) -> anyhow::Result<Vec<SurfaceOb>> {
    let bbox = format!("{lat0},{lon0},{lat1},{lon1}");
    let resp = client
        .get(crate::net::fetch_url(METAR_URL))
        .timeout(crate::net::FEED_TIMEOUT)
        .query(&[("bbox", bbox.as_str()), ("format", "json")])
        .header("User-Agent", USER_AGENT)
        .send()
        .await?
        .error_for_status()?;
    // The API answers a box with no stations 204 No Content: an honest nothing.
    if resp.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(Vec::new());
    }
    let body = resp.text().await?;
    // Anything but a JSON array (an error page, an empty 200) is a failed fetch, not "no
    // observations" — read as empty it would pass for a healthy feed (tests/network_injection.rs).
    if !serde_json::from_str::<serde_json::Value>(&body).is_ok_and(|v| v.is_array()) {
        anyhow::bail!("METARs: the reply is not a JSON array");
    }
    let mut obs = parse(&body);
    obs.truncate(200);
    Ok(obs)
}

/// How far from a valid time a report may be and still stand for it, minutes: a routine METAR
/// goes out a few minutes before the hour it is filed for.
pub const NEAR_VALID_MIN: i64 = 15;

/// The most reports the API returns for one query: a reply this long may be cut short.
const API_CAP: usize = 400;

/// Most queries one [`fetch_near`] makes before giving up on an area too dense to cover.
const MAX_QUERIES: usize = 48;

/// Each reporting station's report nearest `valid` (within [`NEAR_VALID_MIN`]), over the area
/// `(west, south, east, north)`, from the archive the API keeps. The API returns at most
/// [`API_CAP`] reports per query, so a box that fills it is split in four and asked again;
/// an area needing more than [`MAX_QUERIES`] queries is refused rather than scored on a part.
pub async fn fetch_near(
    client: &reqwest::Client,
    area: (f64, f64, f64, f64),
    valid: chrono::DateTime<chrono::Utc>,
) -> anyhow::Result<Vec<SurfaceOb>> {
    // The API's `date` ends a window of `hours` before it.
    let end = (valid + chrono::Duration::minutes(NEAR_VALID_MIN)).format("%Y-%m-%dT%H:%M:%SZ");
    let end = end.to_string();
    let mut todo = vec![area];
    let mut all = Vec::new();
    let mut queries = 0;
    while let Some((w, s, e, n)) = todo.pop() {
        queries += 1;
        anyhow::ensure!(
            queries <= MAX_QUERIES,
            "too many stations to fetch for that area; score a smaller one (the map view)"
        );
        let bbox = format!("{s},{w},{n},{e}");
        let resp = client
            .get(crate::net::fetch_url(METAR_URL))
            .timeout(crate::net::FEED_TIMEOUT)
            .query(&[
                ("bbox", bbox.as_str()),
                ("format", "json"),
                ("date", end.as_str()),
                ("hours", "1"),
            ])
            .header("User-Agent", USER_AGENT)
            .send()
            .await?
            .error_for_status()?;
        if resp.status() == reqwest::StatusCode::NO_CONTENT {
            continue;
        }
        let body = resp.text().await?;
        if !serde_json::from_str::<serde_json::Value>(&body).is_ok_and(|v| v.is_array()) {
            anyhow::bail!("METARs: the reply is not a JSON array");
        }
        let got = parse(&body);
        if got.len() >= API_CAP {
            let (mx, my) = ((w + e) / 2.0, (s + n) / 2.0);
            todo.extend([
                (w, s, mx, my),
                (mx, s, e, my),
                (w, my, mx, n),
                (mx, my, e, n),
            ]);
        } else {
            all.extend(got);
        }
    }
    Ok(nearest_per_station(all, valid))
}

/// One report per station: the one nearest `valid`, if within [`NEAR_VALID_MIN`]; the earlier on
/// a tie. Sorted by station.
pub fn nearest_per_station(
    obs: Vec<SurfaceOb>,
    valid: chrono::DateTime<chrono::Utc>,
) -> Vec<SurfaceOb> {
    let t = valid.timestamp();
    let mut best: std::collections::BTreeMap<String, (i64, SurfaceOb)> = Default::default();
    for o in obs {
        let Some(at) = o.obs_time else { continue };
        let off = at - t;
        if off.abs() > NEAR_VALID_MIN * 60 {
            continue;
        }
        let key = (off.abs(), off);
        match best.get(&o.icao) {
            Some((b, _)) if (b.abs(), *b) <= key => {}
            _ => {
                best.insert(o.icao.clone(), (off, o));
            }
        }
    }
    best.into_values().map(|(_, o)| o).collect()
}

/// One report, with nothing put where a value is missing.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub icao: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub time: chrono::DateTime<chrono::Utc>,
    pub temp_c: Option<f32>,
    pub wspd_kt: Option<f32>,
}

/// The reports in an answer, newest first as the API sends them.
pub fn reports(json: &str) -> anyhow::Result<Vec<Report>> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    let rows = v
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("METARs: the reply is not a JSON array"))?;
    let one = |m: &serde_json::Value| {
        Some(Report {
            icao: str_of(m, "icaoId"),
            name: str_of(m, "name"),
            lat: num(m, "lat")?,
            lon: num(m, "lon")?,
            time: chrono::DateTime::from_timestamp(m.get("obsTime")?.as_i64()?, 0)?,
            temp_c: num(m, "temp").map(|t| t as f32),
            wspd_kt: num(m, "wspd").map(|s| s as f32),
        })
    };
    Ok(rows.iter().filter_map(one).collect())
}

/// Every report of the last `hours` over `(west, south, east, north)`. The API ends an answer at
/// [`API_CAP`] reports, the newest first, so where there are more the next query goes back from the
/// oldest that came, a few times at most.
pub async fn fetch_hours(
    client: &reqwest::Client,
    (w, s, e, n): (f64, f64, f64, f64),
    hours: u32,
) -> anyhow::Result<Vec<Report>> {
    let bbox = format!("{s:.3},{w:.3},{n:.3},{e:.3}");
    let start = chrono::Utc::now() - chrono::Duration::hours(hours.into());
    let mut all: Vec<Report> = Vec::new();
    let mut end = None::<chrono::DateTime<chrono::Utc>>;
    for _ in 0..4 {
        let left = end.map_or(hours.into(), |t| (t - start).num_hours() + 1);
        let mut query = vec![
            ("bbox", bbox.clone()),
            ("format", "json".to_owned()),
            ("hours", left.to_string()),
        ];
        query.extend(end.map(|t| ("date", t.format("%Y-%m-%dT%H:%M:%SZ").to_string())));
        let request = client
            .get(crate::net::fetch_url(METAR_URL))
            .timeout(crate::net::FEED_TIMEOUT)
            .query(&query)
            .header("User-Agent", USER_AGENT);
        let body = crate::net::feed_body(request).await?;
        // A box with no reports is answered with nothing at all.
        let got = match body.is_empty() {
            true => Vec::new(),
            false => reports(&String::from_utf8_lossy(&body))?,
        };
        let (full, oldest) = (got.len() >= API_CAP, got.iter().map(|r| r.time).min());
        for r in got {
            if !all.iter().any(|o| o.icao == r.icao && o.time == r.time) {
                all.push(r);
            }
        }
        match oldest {
            Some(t) if full && t > start && end != Some(t) => end = Some(t),
            _ => break,
        }
    }
    Ok(all)
}

/// Fetch the current TAFs over the same bbox as [`fetch_bbox`], as `ICAO -> raw TAF text`.
///
/// Raw text, not the decoded `fcsts` array: a TAF is written to be read as a TAF, and every pilot
/// and chaser who wants one can already read it. Decoding it into rows would be a second forecast
/// renderer for no extra information.
pub async fn fetch_tafs(
    client: &reqwest::Client,
    lat0: f64,
    lon0: f64,
    lat1: f64,
    lon1: f64,
) -> anyhow::Result<std::collections::HashMap<String, String>> {
    let mut out = std::collections::HashMap::new();
    for (w, e) in crate::regions::lon_spans(lon0, lon1) {
        out.extend(fetch_tafs_span(client, format!("{lat0},{w},{lat1},{e}")).await?);
    }
    Ok(out)
}

async fn fetch_tafs_span(
    client: &reqwest::Client,
    bbox: String,
) -> anyhow::Result<std::collections::HashMap<String, String>> {
    let body = client
        .get(crate::net::fetch_url(TAF_URL))
        .timeout(crate::net::FEED_TIMEOUT)
        .query(&[("bbox", bbox.as_str()), ("format", "json")])
        .header("User-Agent", USER_AGENT)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    Ok(parse_tafs(&body))
}

/// Parse the TAF JSON array into `ICAO -> raw text`. Tolerant, like [`parse`]: an entry missing
/// either field is skipped rather than failing the batch.
pub fn parse_tafs(json: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return out;
    };
    for t in v.as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let icao = str_of(t, "icaoId");
        let raw = str_of(t, "rawTAF");
        if icao.is_empty() || raw.is_empty() {
            continue;
        }
        // Several bulletins can share a station; `mostRecent` marks the one to keep, and where it
        // is absent the later entry is the newer one.
        let recent = t.get("mostRecent").and_then(|m| m.as_i64()).unwrap_or(1);
        if recent != 0 || !out.contains_key(&icao) {
            out.insert(icao, raw);
        }
    }
    out
}

/// Generate wind-barb segments in a unit frame: origin at the station, shaft along +Y. US
/// convention — pennant/flag = 50 kt, full barb = 10 kt, half barb = 5 kt, rounded to nearest 5.
/// Calm (< 2.5 kt) returns no segments (the caller draws a hollow calm ring instead).
pub fn barb_segments(wspd_kt: f32) -> Vec<([f32; 2], [f32; 2])> {
    if wspd_kt < 2.5 {
        return Vec::new();
    }
    let mut segs = Vec::new();
    // Shaft from the station toward the wind source (drawn +Y here; rotated to wdir by the caller).
    const LEN: f32 = 1.0;
    segs.push(([0.0, 0.0], [0.0, LEN]));

    let mut speed = ((wspd_kt / 5.0).round() * 5.0) as i32;
    let flags = speed / 50;
    speed -= flags * 50;
    let fulls = speed / 10;
    speed -= fulls * 10;
    let halves = speed / 5;

    // Barbs hang off the tip end, marching back toward the station.
    let mut y = LEN;
    const STEP: f32 = 0.16;
    const BARB: f32 = 0.45; // half-length in −X
    for _ in 0..flags {
        // Pennant: a filled triangle, rendered as two outline segments (tip → base, base → shaft).
        let tip = [-BARB, y];
        let base = [0.0, y - STEP];
        segs.push(([0.0, y], tip));
        segs.push((tip, base));
        y -= STEP * 1.3;
    }
    for _ in 0..fulls {
        segs.push(([0.0, y], [-BARB, y + STEP * 0.5]));
        y -= STEP;
    }
    for _ in 0..halves {
        segs.push(([0.0, y], [-BARB * 0.5, y + STEP * 0.25]));
        y -= STEP;
    }
    segs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taf_parse_keeps_the_most_recent_bulletin() {
        let json = r#"[
            {"icaoId":"KOKC","rawTAF":"TAF KOKC 101120Z old","mostRecent":0},
            {"icaoId":"KOKC","rawTAF":"TAF KOKC 102320Z new","mostRecent":1},
            {"icaoId":"KTIK","rawTAF":"TAF KTIK 110100Z ..."},
            {"icaoId":"KBAD"},
            {"rawTAF":"TAF ... no station"}
        ]"#;
        let tafs = parse_tafs(json);
        assert_eq!(tafs.len(), 2, "entries missing a field are skipped");
        assert!(tafs["KOKC"].contains("new"), "superseded bulletin won");
        assert!(tafs.contains_key("KTIK"));
        assert!(parse_tafs("not json").is_empty());
    }

    #[test]
    fn each_station_keeps_its_report_nearest_the_hour() {
        let valid = chrono::DateTime::from_timestamp(1_791_385_200, 0).unwrap(); // 15:00Z
        let ob = |icao: &str, min: i64, t: f32| {
            let mut o = parse(&format!(
                r#"[{{"icaoId":"{icao}","lat":35.0,"lon":-97.0,"temp":{t}}}]"#
            ))
            .remove(0);
            o.obs_time = Some(valid.timestamp() + min * 60);
            o
        };
        let kept = nearest_per_station(
            vec![
                ob("KOKC", -25, 1.0), // too early
                ob("KOKC", -7, 2.0),  // the routine report
                ob("KOKC", 9, 3.0),
                ob("KTIK", 5, 4.0),
                ob("KTIK", -5, 5.0), // a tie goes to the earlier
                ob("KLAW", 20, 6.0), // nothing near enough
            ],
            valid,
        );
        let got: Vec<(&str, Option<f32>)> =
            kept.iter().map(|o| (o.icao.as_str(), o.temp_c)).collect();
        assert_eq!(got, [("KOKC", Some(2.0)), ("KTIK", Some(5.0))]);
    }

    /// Reports around an hour six hours ago over Oklahoma and Kansas, live.
    /// `cargo test -p wxdata metar_near_live -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "network"]
    async fn metar_near_live() {
        use chrono::Timelike;
        let http = reqwest::Client::new();
        let valid = (chrono::Utc::now() - chrono::Duration::hours(6))
            .with_minute(0)
            .and_then(|t| t.with_second(0))
            .and_then(|t| t.with_nanosecond(0))
            .unwrap();
        // A whole-CONUS box fills the API's cap several times over: the split must cover it.
        let obs = fetch_near(&http, (-125.0, 24.0, -66.0, 50.0), valid)
            .await
            .unwrap();
        let with_temp = obs.iter().filter(|o| o.temp_c.is_some()).count();
        println!(
            "{valid}: {} stations, {with_temp} with a temperature",
            obs.len()
        );
        assert!(obs.len() > 1000, "{}", obs.len());
        assert!(obs
            .iter()
            .all(|o| (o.obs_time.unwrap() - valid.timestamp()).abs() <= NEAR_VALID_MIN * 60));
    }

    #[test]
    fn parses_vrb_wind_and_missing_temp() {
        let json = r#"[
            {"icaoId":"KRQO","lat":35.47,"lon":-98.0,"temp":34,"dewp":19,"wdir":170,"wspd":11,"fltCat":"VFR","rawOb":"METAR KRQO ..."},
            {"icaoId":"KVRB","lat":36.0,"lon":-97.5,"wdir":"VRB","wspd":3,"rawOb":"METAR KVRB ... VRB03KT"}
        ]"#;
        let obs = parse(json);
        assert_eq!(obs.len(), 2);
        assert_eq!(obs[0].icao, "KRQO");
        assert_eq!(obs[0].temp_c, Some(34.0));
        assert_eq!(obs[0].wdir_deg, Some(170.0));
        // VRB wind → no numeric direction; missing temp → None.
        assert_eq!(obs[1].wdir_deg, None);
        assert_eq!(obs[1].temp_c, None);
    }

    #[test]
    fn barb_counts() {
        // Calm → nothing.
        assert!(barb_segments(1.0).is_empty());
        // 5 kt → shaft + one half barb.
        assert_eq!(barb_segments(5.0).len(), 2);
        // 20 kt → shaft + two full barbs.
        assert_eq!(barb_segments(20.0).len(), 3);
        // 65 kt → shaft + one flag (2 segs) + one full + one half.
        assert_eq!(barb_segments(65.0).len(), 5);
    }
}

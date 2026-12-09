//! Joint Typhoon Warning Center warnings: the western Pacific, Indian Ocean and southern
//! hemisphere storms that NHC's ATCF directory does not carry.
//!
//! JTWC's RSS feed (`jtwc.rss`) links each active warning's "JMV 3.0" track file (`*.tcw`). That
//! file has three parts:
//! - a header line `YYYYMMDDHH ID NAME WARNING# …`;
//! - forecast lines `Tnnn LATx LONx VMAX` (tenths of a degree, knots), followed by wind radii;
//! - after `//`, the past track `NNYYMMDDHH LATx LONx VMAX`.
//!
//! A warning becomes an `atcf::Guidance`: its official forecast is an aid named `JTWC`, and its
//! past track is the best track. The tropical tools then draw it like any NHC storm.

use crate::atcf::{Aid, AidPoint, BestPoint, Guidance};
use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};

const RSS: &str = "https://www.metoc.navy.mil/jtwc/rss/jtwc.rss";

/// One wind radius group: the threshold (kt) and the radius in each quadrant (NE, SE, SW, NW),
/// nautical miles.
#[derive(Debug, Clone, PartialEq)]
pub struct Radii {
    pub kt: u16,
    pub nm: [u16; 4],
}

/// One forecast position from a warning.
#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    pub tau: u16,
    pub lat: f64,
    pub lon: f64,
    pub vmax_kt: f32,
    pub radii: Vec<Radii>,
}

/// A parsed JTWC warning.
#[derive(Debug, Clone, PartialEq)]
pub struct Warning {
    /// `06B`, `05S`, `27W`.
    pub storm: String,
    /// The storm's name as written (`KAANI`), or empty.
    pub name: String,
    pub issued: DateTime<Utc>,
    pub number: u16,
    pub forecast: Vec<Forecast>,
    /// Past fixes, oldest first, de-duplicated: (time, lat, lon, vmax kt).
    pub past: Vec<(DateTime<Utc>, f64, f64, f32)>,
}

/// A latitude written as tenths with a hemisphere (`014N`, `075S`, `51S`).
fn lat(s: &str) -> Option<f64> {
    let (n, h) = s.split_at(s.len().checked_sub(1)?);
    let v = n.trim().parse::<f64>().ok()? / 10.0;
    match h {
        "N" => Some(v),
        "S" => Some(-v),
        _ => None,
    }
}

/// A longitude written as tenths with a hemisphere (`0773E`, `1000E`, `1795W`).
fn lon(s: &str) -> Option<f64> {
    let (n, h) = s.split_at(s.len().checked_sub(1)?);
    let v = n.trim().parse::<f64>().ok()? / 10.0;
    match h {
        "E" => Some(v),
        "W" => Some(-v),
        _ => None,
    }
}

fn utc(s: &str, fmt: &str) -> Option<DateTime<Utc>> {
    NaiveDateTime::parse_from_str(&format!("{s}00"), fmt)
        .ok()
        .map(|t| Utc.from_utc_datetime(&t))
}

/// Parse a `.tcw` track file.
pub fn parse_tcw(text: &str) -> Option<Warning> {
    let mut lines = text.lines();
    // The header line is the first that starts with a ten-digit time.
    let header = lines
        .by_ref()
        .find(|l| l.len() > 10 && l.as_bytes()[..10].iter().all(u8::is_ascii_digit))?;
    let mut h = header.split_whitespace();
    let issued = utc(h.next()?, "%Y%m%d%H%M")?;
    let storm = h.next()?.to_string();
    // The name may be missing; the warning number is the first purely numeric field after it.
    let rest: Vec<&str> = h.collect();
    let (name, number) = match rest.first() {
        Some(t) if t.parse::<u16>().is_ok() => (String::new(), t.parse().ok()?),
        Some(t) => (t.to_string(), rest.get(1)?.parse().ok()?),
        None => return None,
    };
    let mut forecast = Vec::new();
    let mut past: Vec<(DateTime<Utc>, f64, f64, f32)> = Vec::new();
    let mut in_past = false;
    for l in text.lines() {
        let t = l.trim();
        if t == "//" {
            in_past = true;
            continue;
        }
        if in_past {
            // `0526112706  39S 985E  20`: storm number, YYMMDDHH, lat, lon, vmax. Longitudes
            // past 99.9° run into the latitude field's spacing (`43S1000E`), so split on the
            // hemisphere letter rather than on spaces.
            let Some(time) = t.get(2..10).and_then(|s| utc(s, "%y%m%d%H%M")) else {
                continue;
            };
            let body = t[10..].trim();
            let Some(ns) = body.find(['N', 'S']) else {
                continue;
            };
            let Some(ew) = body[ns + 1..].find(['E', 'W']).map(|i| i + ns + 1) else {
                continue;
            };
            let (Some(la), Some(lo), Ok(v)) = (
                lat(body[..=ns].trim()),
                lon(body[ns + 1..=ew].trim()),
                body[ew + 1..].trim().parse::<f32>(),
            ) else {
                continue;
            };
            if past.last().map(|p| p.0) != Some(time) {
                past.push((time, la, lo, v));
            }
            continue;
        }
        let f: Vec<&str> = t.split_whitespace().collect();
        if f.len() >= 4 && f[0].len() == 4 && f[0].starts_with('T') {
            let (Ok(tau), Some(la), Some(lo), Ok(v)) = (
                f[0][1..].parse::<u16>(),
                lat(f[1]),
                lon(f[2]),
                f[3].parse::<f32>(),
            ) else {
                continue;
            };
            let mut radii = Vec::new();
            let mut i = 4;
            while i < f.len() {
                if let Some(kt) = f[i].strip_prefix('R').and_then(|k| k.parse::<u16>().ok()) {
                    // R034 050 NE QD 050 SE QD 060 SW QD 070 NW QD
                    let nm: Vec<u16> = (0..4)
                        .filter_map(|q| f.get(i + 1 + q * 3).and_then(|x| x.parse().ok()))
                        .collect();
                    if let Ok(nm) = <[u16; 4]>::try_from(nm) {
                        radii.push(Radii { kt, nm });
                    }
                    i += 13;
                } else {
                    i += 1;
                }
            }
            forecast.push(Forecast {
                tau,
                lat: la,
                lon: lo,
                vmax_kt: v,
                radii,
            });
        }
    }
    past.sort_by_key(|p| p.0);
    past.dedup_by_key(|p| p.0);
    Some(Warning {
        storm,
        name,
        issued,
        number,
        forecast,
        past,
    })
}

/// The `.tcw` links in the RSS feed.
pub fn tcw_links(rss: &str) -> Vec<String> {
    let mut out: Vec<String> = rss
        .split(['\'', '"'])
        .filter(|s| s.starts_with("https://") && s.ends_with(".tcw"))
        .map(str::to_string)
        .collect();
    out.dedup();
    out
}

impl Warning {
    /// The ATCF id this storm has (`io062026`, `sh052026`, `wp272026`), from the file name stem
    /// (`io0626`) and the warning's year.
    pub fn atcf_id(&self, stem: &str) -> String {
        let basin = stem.get(..2).unwrap_or("xx").to_ascii_lowercase();
        let num = self.storm.get(..2).unwrap_or("00");
        format!("{basin}{num}{}", self.issued.format("%Y"))
    }

    /// As the tropical tools' guidance: the official forecast as aid `JTWC`, the past track as
    /// the best track.
    pub fn guidance(&self, stem: &str) -> Guidance {
        let points = self
            .forecast
            .iter()
            .map(|f| AidPoint {
                tau: f.tau,
                lat: f.lat,
                lon: f.lon,
                vmax_kt: Some(f.vmax_kt),
                mslp_mb: None,
            })
            .collect();
        Guidance {
            id: self.atcf_id(stem),
            name: if self.name.is_empty() {
                "INVEST".into()
            } else {
                self.name.clone()
            },
            aids: vec![Aid {
                tech: "JTWC".into(),
                cycle: self.issued,
                points,
            }],
            best: self
                .past
                .iter()
                .map(|&(time, lat, lon, v)| BestPoint {
                    time,
                    lat,
                    lon,
                    vmax_kt: Some(v),
                    mslp_mb: None,
                    stage: String::new(),
                })
                .collect(),
        }
    }
}

/// metoc.navy.mil refuses requests without a User-Agent (403).
fn get(client: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
    let req = client.get(url);
    #[cfg(not(target_arch = "wasm32"))]
    let req = req.header(reqwest::header::USER_AGENT, crate::alerts::USER_AGENT);
    req
}

/// Every active JTWC warning as guidance. A warning that fails to load is skipped.
pub async fn fetch_active(client: &reqwest::Client) -> anyhow::Result<Vec<Guidance>> {
    let rss = get(client, RSS)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let mut out = Vec::new();
    for url in tcw_links(&rss) {
        let stem = url
            .rsplit('/')
            .next()
            .and_then(|f| f.strip_suffix(".tcw"))
            .unwrap_or_default()
            .to_string();
        let text = match get(client, &url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
        {
            Ok(r) => r.text().await?,
            Err(e) => {
                log::warn!("JTWC warning {url}: {e}");
                continue;
            }
        };
        match parse_tcw(&text) {
            Some(w) => out.push(w.guidance(&stem)),
            None => log::warn!("JTWC warning {url}: not a track file"),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/data/jtwc/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn north_indian_warning() {
        let w = parse_tcw(&fixture("io0626.tcw")).unwrap();
        assert_eq!(
            (w.storm.as_str(), w.name.as_str(), w.number),
            ("06B", "KAANI", 7)
        );
        assert_eq!(w.issued.to_rfc3339(), "2026-12-09T18:00:00+00:00");
        let t0 = &w.forecast[0];
        // The warning text says 091800Z near 1.4N 77.3E, 55 kt.
        assert_eq!((t0.tau, t0.lat, t0.lon, t0.vmax_kt), (0, 1.4, 77.3, 55.0));
        assert_eq!(
            t0.radii[0],
            Radii {
                kt: 50,
                nm: [25, 25, 25, 25]
            }
        );
        assert_eq!(
            t0.radii[1],
            Radii {
                kt: 34,
                nm: [50, 50, 60, 70]
            }
        );
        let last = w.forecast.last().unwrap();
        assert_eq!(
            (last.tau, last.lat, last.lon, last.vmax_kt),
            (72, 3.0, 67.5, 30.0)
        );
        assert!(last.radii.is_empty());
        assert_eq!(w.forecast.len(), 7);
    }

    #[test]
    fn southern_warning_with_past_track() {
        let w = parse_tcw(&fixture("sh0527.tcw")).unwrap();
        assert_eq!(
            (w.storm.as_str(), w.name.as_str(), w.number),
            ("05S", "BERTRAND", 15)
        );
        assert_eq!(w.forecast[0].lat, -7.5);
        assert_eq!(w.forecast.last().unwrap().tau, 120);
        // Past fixes de-duplicated, oldest first, longitudes past 100°E read right.
        assert!(w.past.windows(2).all(|p| p[0].0 < p[1].0));
        let p = w
            .past
            .iter()
            .find(|p| p.0.to_rfc3339().starts_with("2026-11-27T18"))
            .unwrap();
        assert_eq!((p.1, p.2, p.3), (-4.3, 100.0, 20.0));
        let last = w.past.last().unwrap();
        assert_eq!((last.1, last.2, last.3), (-7.5, 79.6, 120.0));
        let g = w.guidance("sh0527");
        assert_eq!(g.id, "sh052026");
        assert_eq!(g.short_id(), "SH05");
        assert_eq!(g.aids[0].tech, "JTWC");
        assert_eq!(g.best.len(), w.past.len());
    }

    /// The live feed: every linked warning parses into guidance with a forecast.
    #[test]
    #[ignore = "network: www.metoc.navy.mil"]
    fn live_feed_parses() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let client = reqwest::Client::new();
        let rss = rt
            .block_on(async { get(&client, RSS).send().await?.text().await })
            .unwrap();
        let links = tcw_links(&rss);
        let storms = rt.block_on(fetch_active(&client)).unwrap();
        eprintln!(
            "JTWC live: {} links, {:?}",
            links.len(),
            storms
                .iter()
                .map(|g| (
                    g.id.clone(),
                    g.name.clone(),
                    g.aids[0].points.len(),
                    g.best.len()
                ))
                .collect::<Vec<_>>()
        );
        assert_eq!(storms.len(), links.len());
        assert!(storms.iter().all(|g| !g.aids[0].points.is_empty()));
    }

    #[test]
    fn rss_links_and_rejects() {
        let rss = "<a href='https://www.metoc.navy.mil/jtwc/products/io0626.tcw' target='x'>\
                   <a href='https://www.metoc.navy.mil/jtwc/products/io0626web.txt'>";
        assert_eq!(
            tcw_links(rss),
            vec!["https://www.metoc.navy.mil/jtwc/products/io0626.tcw"]
        );
        assert!(parse_tcw("not a warning").is_none());
        assert_eq!(lat("014N"), Some(1.4));
        assert_eq!(lon("1795W"), Some(-179.5));
    }
}

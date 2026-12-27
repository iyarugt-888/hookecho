//! Which volumes the public Level II archive really holds for a radar and a UTC day, with their
//! sizes: what an archive browser needs to know before anything is downloaded.
//!
//! [`crate::level2::list_volumes`] answers the live timeline: names only, topped up from the day
//! before while today is young. This one answers for exactly the day asked, keeps the listing of
//! a finished day on the device (it does not change any more), and never takes an error page for
//! an empty day.

use crate::objcache::{self, Space, ARCHIVE_DAYS};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

const BUCKET: &str = "https://unidata-nexrad-level2.s3.amazonaws.com";

/// Listing pages followed for one day. A radar writes under 300 volumes a day, so one page of a
/// thousand holds it; this only bounds a server that never stops.
const PAGES: usize = 4;

/// One volume the archive holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredVolume {
    pub name: String,
    /// When the radar began it, as its name says.
    pub time: DateTime<Utc>,
    /// Its size in the archive; `0` when it is only known from a file on this device.
    pub bytes: u64,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    version: u32,
    volumes: Vec<StoredVolume>,
}

fn key(site: &str, day: NaiveDate) -> String {
    format!("{site}/{day}")
}

/// Whether nothing can be added to `day` any more. Uploads trail the scan by minutes, never by
/// most of a day.
fn finished(day: NaiveDate, now: DateTime<Utc>) -> bool {
    day.succ_opt()
        .and_then(|d| d.and_hms_opt(12, 0, 0))
        .is_some_and(|t| now > t.and_utc())
}

/// When the volume called `name` began. `None` for the sidecar files kept beside the volumes.
pub fn volume_time(name: &str) -> Option<DateTime<Utc>> {
    if name.ends_with("_MDM") || name.ends_with(".md5") {
        return None;
    }
    crate::level2::Identifier::new(name.to_string()).date_time()
}

struct Page {
    volumes: Vec<StoredVolume>,
    more: Option<String>,
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let rest = &text[text.find(open)? + open.len()..];
    Some(&rest[..rest.find(close)?])
}

fn page(xml: &str) -> anyhow::Result<Page> {
    anyhow::ensure!(
        xml.contains("<ListBucketResult") && xml.contains("</ListBucketResult>"),
        "the archive did not answer with a listing"
    );
    let volumes = xml
        .split("<Contents>")
        .skip(1)
        .filter_map(|c| {
            let name = between(c, "<Key>", "</Key>")?.rsplit('/').next()?;
            Some(StoredVolume {
                time: volume_time(name)?,
                name: name.to_string(),
                bytes: between(c, "<Size>", "</Size>")?.trim().parse().ok()?,
            })
        })
        .collect();
    let more = xml
        .contains("<IsTruncated>true</IsTruncated>")
        .then(|| between(xml, "<NextContinuationToken>", "</NextContinuationToken>"))
        .flatten()
        .map(str::to_string);
    Ok(Page { volumes, more })
}

/// Where the archive keeps the volume `name`.
pub fn volume_url(name: &str) -> Option<String> {
    let day = volume_time(name)?.format("%Y/%m/%d");
    Some(format!("{BUCKET}/{day}/{}/{name}", name.get(..4)?))
}

/// Every volume the archive holds for `site` on the UTC day `day`, oldest first. An empty answer
/// means the archive has none; anything that went wrong is an error.
pub async fn list_day(
    http: &reqwest::Client,
    site: &str,
    day: NaiveDate,
) -> anyhow::Result<Vec<StoredVolume>> {
    anyhow::ensure!(
        !site.is_empty() && site.bytes().all(|b| b.is_ascii_alphanumeric()),
        "not a radar id"
    );
    let site = site.to_ascii_uppercase();
    let (store, space): (_, &Space) = (objcache::store(), &ARCHIVE_DAYS);
    let key = key(&site, day);
    if let Some(store) = store {
        let kept = store.get(space, &key).await;
        let kept = kept.and_then(|b| serde_json::from_slice::<Kept>(&b).ok());
        if let Some(kept) = kept.filter(|k| k.version == 1) {
            return Ok(kept.volumes);
        }
    }
    let prefix = format!("{}/{site}/", day.format("%Y/%m/%d"));
    let mut volumes: Vec<StoredVolume> = Vec::new();
    let mut token: Option<String> = None;
    for _ in 0..PAGES {
        let mut url = format!("{BUCKET}/?list-type=2&prefix={prefix}");
        if let Some(t) = &token {
            url.push_str("&continuation-token=");
            for b in t.bytes() {
                url.push_str(&format!("%{b:02X}"));
            }
        }
        let xml = http
            .get(crate::net::fetch_url(&url))
            .timeout(crate::net::FEED_TIMEOUT)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        let got = page(&xml)?;
        volumes.extend(got.volumes);
        token = got.more;
        if token.is_none() {
            break;
        }
    }
    anyhow::ensure!(token.is_none(), "the archive's listing did not end");
    volumes.sort_by(|a, b| (a.time, &a.name).cmp(&(b.time, &b.name)));
    volumes.dedup_by(|a, b| a.name == b.name);
    // An empty day is not kept: a radar's files have been added to old days after the fact.
    if let Some(store) = store.filter(|_| finished(day, Utc::now()) && !volumes.is_empty()) {
        let kept = Kept {
            version: 1,
            volumes: volumes.clone(),
        };
        if let Ok(bytes) = serde_json::to_vec(&kept) {
            store.put(space, &key, bytes).await;
        }
    }
    Ok(volumes)
}

/// The UTC days `[from, to]` touches, oldest first.
pub fn days(from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<NaiveDate> {
    let mut out = vec![from.date_naive()];
    while let Some(next) = out[out.len() - 1]
        .succ_opt()
        .filter(|d| *d <= to.date_naive())
    {
        out.push(next);
    }
    out
}

/// Stretches of `[from, to]` in which the archive holds no scan.
///
/// A radar in clear air starts a volume every ten minutes and in a storm every four or five, so
/// a hole is one longer than twelve minutes and than two and a half times the usual step of the
/// scans around it.
pub fn gaps(
    volumes: &[StoredVolume],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
    let times: Vec<_> = volumes.iter().map(|v| v.time).collect();
    let mut steps: Vec<Duration> = times.windows(2).map(|w| w[1] - w[0]).collect();
    steps.sort();
    let usual = steps
        .get(steps.len() / 2)
        .copied()
        .unwrap_or(Duration::zero());
    let hole = (usual * 5 / 2).max(Duration::minutes(12));
    let inside = times.into_iter().filter(|t| *t >= from && *t <= to);
    let mut out = Vec::new();
    let mut last = from;
    for t in inside.chain([to]) {
        if t - last > hole {
            out.push((last, t));
        }
        last = t;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(h: u32, m: u32) -> DateTime<Utc> {
        let day = NaiveDate::from_ymd_opt(2013, 5, 20).unwrap();
        day.and_hms_opt(h, m, 0).unwrap().and_utc()
    }

    fn v(h: u32, m: u32) -> StoredVolume {
        StoredVolume {
            name: format!("KTLX20130520_{h:02}{m:02}00_V06.gz"),
            time: t(h, m),
            bytes: 9,
        }
    }

    #[test]
    fn a_listing_gives_volumes_with_sizes_and_an_error_page_gives_neither() {
        let xml = "<ListBucketResult><IsTruncated>true</IsTruncated>\
            <NextContinuationToken>a+b=</NextContinuationToken>\
            <Contents><Key>2013/05/20/KTLX/KTLX20130520_200356_V06.gz</Key><Size>7340032</Size></Contents>\
            <Contents><Key>2013/05/20/KTLX/KTLX20130520_200400_V06_MDM</Key><Size>9</Size></Contents>\
            <Contents><Key>2013/05/20/KTLX/NWS_NEXRAD_NXL2DP.tar</Key><Size>9</Size></Contents>\
            </ListBucketResult>";
        let p = page(xml).unwrap();
        assert_eq!(p.volumes.len(), 1, "sidecars are not scans");
        assert_eq!(p.volumes[0].bytes, 7_340_032);
        assert_eq!(p.volumes[0].time, t(20, 3) + Duration::seconds(56));
        assert_eq!(p.more.as_deref(), Some("a+b="));
        assert!(page("<html>Service Unavailable</html>").is_err());
        assert!(
            page("<ListBucketResult><Contents><Key>a").is_err(),
            "cut off"
        );
    }

    #[test]
    fn only_a_finished_day_is_kept() {
        let day = NaiveDate::from_ymd_opt(2013, 5, 20).unwrap();
        assert!(!finished(day, t(23, 59)));
        assert!(!finished(day, t(23, 59) + Duration::hours(6)));
        assert!(finished(day, t(23, 59) + Duration::hours(13)));
    }

    #[test]
    fn a_hole_is_judged_by_the_scans_around_it() {
        let all = [v(20, 0), v(20, 4), v(20, 8), v(20, 40), v(20, 44)];
        assert_eq!(
            gaps(&all, t(20, 0), t(20, 50)),
            [(t(20, 8), t(20, 40))],
            "six minutes to the end of the span is no hole"
        );
        // Clear air: ten minutes between scans is the usual step, not a hole.
        let slow = [v(1, 0), v(1, 10), v(1, 20), v(1, 30)];
        assert!(gaps(&slow, t(1, 0), t(1, 35)).is_empty());
        assert_eq!(gaps(&[], t(1, 0), t(2, 0)), [(t(1, 0), t(2, 0))]);
    }

    #[test]
    fn a_span_over_midnight_is_two_days() {
        let d = |d| NaiveDate::from_ymd_opt(2013, 5, d).unwrap();
        assert_eq!(days(t(23, 30), t(23, 50)), [d(20)]);
        assert_eq!(
            days(t(23, 30), t(23, 30) + Duration::hours(1)),
            [d(20), d(21)]
        );
    }
}

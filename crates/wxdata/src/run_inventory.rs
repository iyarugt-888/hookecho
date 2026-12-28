//! Which forecast hours of a model run have really been published, from the provider's own
//! directory listing: a cycle that is due is not a cycle that is out, and one that is posting
//! has only its first hours.

use crate::global::GlobalModel;
use crate::hrrr::Model;
use chrono::{DateTime, Utc};
use std::collections::BTreeSet;

/// The files a run is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Files {
    Regional(Model),
    /// The HRRR's quarter-hourly file, four steps in each.
    QuarterHours,
    Global(GlobalModel),
}

/// The leads (in minutes) looked for, and which of them are there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Published {
    pub asked: BTreeSet<u16>,
    pub there: BTreeSet<u16>,
}

/// At most this many pages of a listing.
const PAGES: usize = 3;

impl Files {
    /// The object a reader opens first for `lead`: the index where there is one, for without it
    /// the file beside it cannot be read either.
    fn object(self, run: DateTime<Utc>, lead: u16) -> String {
        match self {
            Files::Regional(m) => m.idx_url(run, (lead / 60) as u8),
            Files::QuarterHours => crate::hrrr::subhourly_idx_url(run, lead),
            Files::Global(m) => crate::global::index_url(m, run, lead / 60),
        }
    }

    /// Whether one short listing covers the run. The others are asked for one file at a time.
    pub fn listed(self) -> bool {
        bucket(&self.object(DateTime::UNIX_EPOCH, 60)).is_some()
    }
}

/// An object's bucket and key.
fn bucket(url: &str) -> Option<(&str, &str)> {
    let host = url.find(".amazonaws.com/")? + ".amazonaws.com".len();
    Some((&url[..host], &url[host + 1..]))
}

fn common_prefix(keys: &[(String, u16)]) -> &str {
    let Some((first, _)) = keys.first() else {
        return "";
    };
    let n = keys.iter().fold(first.len(), |n, (k, _)| {
        first
            .bytes()
            .zip(k.bytes())
            .take(n)
            .take_while(|(a, b)| a == b)
            .count()
    });
    &first[..n]
}

/// Look for `leads` of `run`. Where the provider keeps no listing, only `wanted` is looked for.
pub async fn published(
    http: &reqwest::Client,
    files: Files,
    run: DateTime<Utc>,
    leads: &[u16],
    wanted: u16,
) -> anyhow::Result<Published> {
    if !files.listed() {
        let url = files.object(run, wanted);
        let answer = http
            .head(crate::net::fetch_url(&url))
            .timeout(crate::net::FEED_TIMEOUT)
            .send()
            .await?;
        let there = match answer.status().as_u16() {
            404 | 403 => BTreeSet::new(),
            _ => {
                answer.error_for_status()?;
                BTreeSet::from([wanted])
            }
        };
        return Ok(Published {
            asked: BTreeSet::from([wanted]),
            there,
        });
    }
    let urls: Vec<(String, u16)> = leads.iter().map(|l| (files.object(run, *l), *l)).collect();
    let Some((host, _)) = urls.first().and_then(|(u, _)| bucket(u)) else {
        return Ok(Published::default());
    };
    let keys: Vec<(String, u16)> = urls
        .iter()
        .filter_map(|(u, l)| Some((bucket(u)?.1.to_owned(), *l)))
        .collect();
    let found = list(http, host, common_prefix(&keys), "", &keys).await?;
    Ok(Published {
        asked: leads.iter().copied().collect(),
        there: keys
            .iter()
            .filter(|(k, _)| found.contains(k))
            .map(|(_, l)| *l)
            .collect(),
    })
}

/// The keys under `prefix`, of those looked for in `keys`; `extra` narrows the listing.
async fn list(
    http: &reqwest::Client,
    host: &str,
    prefix: &str,
    extra: &str,
    keys: &[(String, u16)],
) -> anyhow::Result<BTreeSet<String>> {
    let last = keys.iter().map(|(k, _)| k.as_str()).max().unwrap_or("");
    let mut found = BTreeSet::new();
    let mut after = String::new();
    for _ in 0..PAGES {
        let url = format!("{host}/?list-type=2&prefix={prefix}{extra}{after}");
        let xml = page(http, &url).await?;
        let names = crate::level3::keys_in_listing(&xml);
        let end = names.last().map(|k| k.to_string());
        found.extend(names.into_iter().map(str::to_owned));
        // With a delimiter, a file and its index are told once, by the file's name.
        found.extend(rolled(&xml).map(str::to_owned));
        match end {
            Some(end) if xml.contains("<IsTruncated>true") && end.as_str() < last => {
                after = format!("&start-after={end}");
            }
            _ => break,
        }
    }
    Ok(found)
}

/// The common prefixes of a listing.
fn rolled(xml: &str) -> impl Iterator<Item = &str> {
    xml.split("<CommonPrefixes><Prefix>")
        .skip(1)
        .filter_map(|s| s.split_once("</Prefix>").map(|(p, _)| p))
}

/// Hours of a long run asked about at one time, where each takes half a kilobyte.
const FEW_FILES: usize = 26;

/// Which of `leads` of `run` are out, by the files themselves and in as few bytes as the listing
/// allows: two kilobytes for a run of the HRRR or RAP, half a kilobyte for each hour of the
/// GFS. Of many hours of a long run only the first and the last are asked about; `asked` says which.
pub async fn files_out(
    http: &reqwest::Client,
    files: Files,
    run: DateTime<Utc>,
    leads: &[u16],
) -> anyhow::Result<Published> {
    let mut keys = Vec::new();
    let mut host = String::new();
    for l in leads {
        let url = files.object(run, *l);
        let Some((h, k)) = bucket(&url) else {
            return Ok(Published::default());
        };
        host = h.to_owned();
        keys.push((k.strip_suffix(".idx").unwrap_or(k).to_owned(), *l));
    }
    let whole = |keys: &[(String, u16)], found: &BTreeSet<String>| Published {
        asked: keys.iter().map(|k| k.1).collect(),
        there: keys
            .iter()
            .filter(|k| found.contains(&k.0))
            .map(|k| k.1)
            .collect(),
    };
    if keys.iter().all(|(k, _)| k.ends_with(".grib2")) {
        let prefix = common_prefix(&keys);
        // One hour alone leaves nothing to roll up.
        let prefix = prefix.strip_suffix(".grib2").unwrap_or(prefix);
        let found = list(http, &host, prefix, "&delimiter=.grib2", &keys).await?;
        return Ok(whole(&keys, &found));
    }
    let parts = match keys.len() {
        0..=FEW_FILES => vec![keys.as_slice()],
        n => vec![&keys[..12], &keys[n - 1..]],
    };
    let mut all = Published::default();
    for part in parts {
        let (Some((first, a)), Some((_, b))) = (part.first(), part.last()) else {
            continue;
        };
        // Everything up to the file before it in the order of the alphabet.
        let (stem, last) = first.split_at(first.len() - 1);
        let before = format!("{stem}{}~", char::from(last.as_bytes()[0] - 1));
        let most = 2 * (usize::from((b - a) / 60) + 1);
        let extra = format!("&start-after={before}&max-keys={most}");
        let dir = &first[..=first.rfind('/').unwrap_or(0)];
        let stem = first.rfind(".f").map_or(dir, |i| &first[..i + 2]);
        let url = format!("{host}/?list-type=2&prefix={stem}{extra}");
        let xml = page(http, &url).await?;
        let found = crate::level3::keys_in_listing(&xml);
        let got = whole(part, &found.into_iter().map(str::to_owned).collect());
        all.asked.extend(got.asked);
        all.there.extend(got.there);
    }
    Ok(all)
}

async fn page(http: &reqwest::Client, url: &str) -> anyhow::Result<String> {
    let xml = crate::net::feed_body(
        http.get(crate::net::fetch_url(url))
            .timeout(crate::net::FEED_TIMEOUT),
    )
    .await?;
    let xml = String::from_utf8_lossy(&xml).into_owned();
    anyhow::ensure!(
        xml.contains("<ListBucketResult"),
        "the listing was not a listing"
    );
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn run() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 26, 12, 0, 0).unwrap()
    }

    #[test]
    fn a_run_is_listed_by_what_its_files_have_in_common() {
        let keys: Vec<_> = [0, 60, 2880]
            .map(|l| {
                let url = Files::Regional(Model::Hrrr).object(run(), l);
                (bucket(&url).unwrap().1.to_owned(), l)
            })
            .into();
        assert_eq!(
            common_prefix(&keys),
            "hrrr.20261226/conus/hrrr.t12z.wrfsfcf"
        );
        assert!(keys[2].0.ends_with("wrfsfcf48.grib2.idx"));
        // Four quarter hours to a file.
        let q = |l| Files::QuarterHours.object(run(), l);
        assert_eq!(q(15), q(60));
        assert_ne!(q(60), q(75));
        // The ECMWF mirror lists its portal's files; NOMADS and the Canadian server have none.
        assert!(Files::Global(GlobalModel::Ecmwf).listed());
        assert!(!Files::Global(GlobalModel::Gdps).listed());
        assert!(!Files::Regional(Model::Rrfs).listed());
    }

    /// What S3 answered on 2026-12-28, cut to two files.
    #[test]
    fn a_file_and_its_index_are_told_once() {
        let xml = "<ListBucketResult><KeyCount>2</KeyCount><Delimiter>.grib2</Delimiter>\
            <CommonPrefixes><Prefix>hrrr.20261227/conus/hrrr.t17z.wrfsfcf00.grib2</Prefix></CommonPrefixes>\
            <CommonPrefixes><Prefix>hrrr.20261227/conus/hrrr.t17z.wrfsfcf02.grib2</Prefix></CommonPrefixes>\
            </ListBucketResult>";
        let names: Vec<_> = rolled(xml).collect();
        assert_eq!(names.len(), 2);
        assert!(names[1].ends_with("wrfsfcf02.grib2"));
    }

    /// `cargo test -p wxdata run_inventory -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "network"]
    async fn short_listings_say_what_long_ones_do() {
        let http = reqwest::Client::new();
        let day = (Utc::now() - chrono::Duration::days(1)).date_naive();
        let run = day.and_hms_opt(12, 0, 0).unwrap().and_utc();
        for (files, hours) in [
            (Files::Regional(Model::Hrrr), (0..=48).collect::<Vec<u16>>()),
            (Files::Regional(Model::Rap), (0..=21).collect()),
            (Files::Global(GlobalModel::Gfs), (6..=12).collect()),
            (Files::Global(GlobalModel::Gfs), (6..=54).collect()),
        ] {
            let leads: Vec<u16> = hours.iter().map(|h| h * 60).collect();
            let tally = std::sync::Arc::<crate::net::Tally>::default();
            let short = crate::net::tallied(tally.clone(), files_out(&http, files, run, &leads));
            let short = short.await.unwrap();
            println!("{files:?}: {} bytes in {}", tally.bytes(), tally.requests());
            let long = published(&http, files, run, &leads, 0).await.unwrap();
            assert_eq!(short.asked, short.there);
            assert!(short.there.is_subset(&long.there) && !short.there.is_empty());
        }
    }

    /// The real buckets. `cargo test -p wxdata run_inventory -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "network"]
    async fn yesterdays_runs_are_out_and_tomorrows_are_not() {
        let http = reqwest::Client::new();
        let day = (Utc::now() - chrono::Duration::days(1)).date_naive();
        let run = day.and_hms_opt(12, 0, 0).unwrap().and_utc();
        for (files, leads) in [
            (Files::Regional(Model::Hrrr), vec![0, 60, 2880]),
            (Files::QuarterHours, vec![15, 45, 1080]),
            (Files::Regional(Model::Rap), vec![0, 1260]),
            (Files::Regional(Model::Nbm), vec![60, 2160]),
            (Files::Global(GlobalModel::Gfs), vec![0, 180, 23040]),
            (Files::Global(GlobalModel::Gefs), vec![180, 23040]),
            (Files::Global(GlobalModel::Ecmwf), vec![0, 21600]),
        ] {
            let p = published(&http, files, run, &leads, leads[0])
                .await
                .unwrap();
            println!("{files:?}: {:?}", p.there);
            assert_eq!(p.there, p.asked, "{files:?}");
            let next = run + chrono::Duration::days(3);
            let p = published(&http, files, next, &leads, leads[0])
                .await
                .unwrap();
            assert!(p.there.is_empty(), "{files:?}");
        }
    }
}

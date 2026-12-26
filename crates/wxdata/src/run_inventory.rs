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
    let prefix = common_prefix(&keys);
    let last = keys.iter().map(|(k, _)| k.as_str()).max().unwrap_or("");
    let mut found = BTreeSet::new();
    let mut after = String::new();
    for _ in 0..PAGES {
        let url = format!("{host}/?list-type=2&prefix={prefix}{after}");
        let xml = crate::net::feed_body(
            http.get(crate::net::fetch_url(&url))
                .timeout(crate::net::FEED_TIMEOUT),
        )
        .await?;
        let xml = String::from_utf8_lossy(&xml);
        anyhow::ensure!(
            xml.contains("<ListBucketResult"),
            "the listing was not a listing"
        );
        let page = crate::level3::keys_in_listing(&xml);
        let end = page.last().map(|k| k.to_string());
        found.extend(page.into_iter().map(str::to_owned));
        match end {
            Some(end) if xml.contains("<IsTruncated>true") && end.as_str() < last => {
                after = format!("&start-after={end}");
            }
            _ => break,
        }
    }
    Ok(Published {
        asked: leads.iter().copied().collect(),
        there: keys
            .iter()
            .filter(|(k, _)| found.contains(k))
            .map(|(_, l)| *l)
            .collect(),
    })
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

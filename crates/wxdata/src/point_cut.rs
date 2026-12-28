//! Model values at one place, from the few grid points around it. NOAA's NOMADS cuts a field of
//! the HRRR, RAP and GFS down to a small box, so an hour of one quantity is a few hundred bytes
//! where the whole field is a megabyte (the watch reads the same service, `PointRuns.kt`).
//!
//! The answer is a GRIB2 file like any other, and is believed only after its own headers say it is
//! the run, hour, level and kind of value asked for. The value is the nearest grid point's own,
//! found by the grid's projection; nothing is interpolated.
//!
//! NOMADS blocks an address that asks more than 120 times a minute, so every reader here waits its
//! turn at one gate ([`turn`]).

use crate::model_inventory::{vetted, Level, Stat, TimingKind};
use chrono::{DateTime, Datelike, TimeZone, Timelike, Utc};
use std::time::Duration;

const NOMADS: &str = "https://nomads.ncep.noaa.gov/cgi-bin";
/// The most an answer may be: a box of points is under a kilobyte a message.
const MAX_BYTES: usize = 200_000;
/// Requests that may go at once before the pace holds, and that pace: under a hundred a minute.
const BURST: u32 = 6;
const PACE: Duration = Duration::from_millis(650);

/// A model the service cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cut {
    Hrrr,
    Rap,
    Gfs,
}

/// What to read: how the model's files name it, as in their inventory.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    /// Abbreviations. More than one is a wind's two components, read as a speed.
    pub vars: Vec<String>,
    pub level: String,
    pub kind: TimingKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// In the quantity's vetted display unit; a wind's speed is in m/s.
    pub value: f32,
    /// The grid point it belongs to, and how far off that is.
    pub at: (f64, f64),
    pub km: f64,
}

/// The run has no such file yet, or no longer. NOMADS says so with a 404, or with a 500 when the
/// whole directory is missing; it also answers 500 for a field it does not know.
#[derive(Debug)]
pub struct NotThere;

impl std::fmt::Display for NotThere {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("not published")
    }
}

impl std::error::Error for NotThere {}

impl Cut {
    fn script(self) -> &'static str {
        match self {
            Cut::Hrrr => "filter_hrrr_2d.pl",
            Cut::Rap => "filter_rap.pl",
            Cut::Gfs => "filter_gfs_0p25.pl",
        }
    }

    /// Half the box's height in degrees, wide enough to hold the nearest point anywhere.
    fn half(self) -> f64 {
        match self {
            Cut::Hrrr => 0.04,
            Cut::Rap => 0.15,
            Cut::Gfs => 0.25,
        }
    }

    /// The farthest the nearest point can be from a place on the grid, km.
    fn reach_km(self) -> f64 {
        match self {
            Cut::Hrrr => 2.4,
            Cut::Rap => 10.5,
            Cut::Gfs => 20.5,
        }
    }

    /// Hours between runs.
    pub fn cycle_hours(self) -> i64 {
        match self {
            Cut::Hrrr | Cut::Rap => 1,
            Cut::Gfs => 6,
        }
    }

    /// The runs that can be out at `now` by the model's usual delay, newest first.
    pub fn cycles(self, now: DateTime<Utc>) -> impl Iterator<Item = DateTime<Utc>> {
        let late = match self {
            Cut::Hrrr => 60,
            Cut::Rap => 60,
            Cut::Gfs => 210,
        };
        let step = self.cycle_hours() * 3600;
        let first = (now.timestamp() - late * 60).div_euclid(step) * step;
        (0..).filter_map(move |n| DateTime::from_timestamp(first - n * step, 0))
    }

    /// The box around a place in one file, for `want` alone.
    pub fn url(self, run: DateTime<Utc>, lead: u16, want: &Want, lon: f64, lat: f64) -> String {
        let day = format!("{:04}{:02}{:02}", run.year(), run.month(), run.day());
        let z = run.hour();
        let (dir, file) = match self {
            Cut::Hrrr => (
                format!("%2Fhrrr.{day}%2Fconus"),
                format!("hrrr.t{z:02}z.wrfsfcf{lead:02}.grib2"),
            ),
            Cut::Rap => (
                format!("%2Frap.{day}"),
                format!("rap.t{z:02}z.awp130pgrbf{lead:02}.grib2"),
            ),
            Cut::Gfs => (
                format!("%2Fgfs.{day}%2F{z:02}%2Fatmos"),
                format!("gfs.t{z:02}z.pgrb2.0p25.f{lead:03}"),
            ),
        };
        let vars: String = want.vars.iter().map(|v| format!("&var_{v}=on")).collect();
        // The column goes by two names, one model using both.
        let levels = match Level::parse(&want.level) {
            Level::Column => vec![
                "entire atmosphere",
                "entire atmosphere (considered as a single layer)",
            ],
            _ => vec![want.level.as_str()],
        };
        let levels: String = levels
            .iter()
            .map(|l| {
                let l = l.replace(' ', "_").replace('(', "%28").replace(')', "%29");
                format!("&lev_{l}=on")
            })
            .collect();
        // As wide on the ground as it is high.
        let half = self.half();
        let wide = half / lat.to_radians().cos().max(0.05);
        format!(
            "{NOMADS}/{}?dir={dir}&file={file}{vars}{levels}&subregion=\
             &toplat={:.2}&bottomlat={:.2}&leftlon={:.2}&rightlon={:.2}",
            self.script(),
            (lat + half).min(90.0),
            (lat - half).max(-90.0),
            lon - wide,
            lon + wide,
        )
    }
}

/// Wait until NOMADS may be asked again. A turn is given up by dropping the wait.
async fn turn() {
    use std::sync::Mutex;
    static NEXT: Mutex<Option<crate::clock::Instant>> = Mutex::new(None);
    let wait = {
        let mut next = NEXT.lock().unwrap_or_else(|e| e.into_inner());
        let now = crate::clock::Instant::now();
        // The time the pace has reached; it may run ahead of now by the burst.
        let at = next.filter(|t| *t > now).unwrap_or(now);
        *next = Some(at + PACE);
        (at - now).saturating_sub(PACE * (BURST - 1))
    };
    if !wait.is_zero() {
        crate::task::sleep(wait).await;
    }
}

/// One hour's value. [`NotThere`] where the run has no such file; a reason for anything else.
pub async fn fetch(
    http: &reqwest::Client,
    cut: Cut,
    run: DateTime<Utc>,
    lead: u16,
    want: &Want,
    (lon, lat): (f64, f64),
) -> anyhow::Result<Sample> {
    anyhow::ensure!(
        !cfg!(target_arch = "wasm32"),
        "the browser cannot reach NOMADS"
    );
    turn().await;
    let request = http
        .get(crate::net::fetch_url(&cut.url(run, lead, want, lon, lat)))
        .timeout(crate::net::FEED_TIMEOUT)
        .header("User-Agent", crate::alerts::USER_AGENT);
    let body = match crate::net::feed_body(request).await {
        Ok(b) => b,
        Err(e) => {
            let status = e.downcast_ref::<reqwest::Error>().and_then(|e| e.status());
            return Err(match status.map(|s| s.as_u16()) {
                Some(404 | 500) => NotThere.into(),
                Some(403 | 429) => anyhow::anyhow!("NOMADS asks us to wait a few minutes"),
                _ => e,
            });
        }
    };
    anyhow::ensure!(
        body.len() <= MAX_BYTES,
        "more than the few points asked for"
    );
    crate::task::guarded(|| read(&body, cut, run, lead, want, (lon, lat)))
        .unwrap_or_else(|_| anyhow::bail!("the answer could not be read"))
}

/// What a message's own headers say it is.
#[derive(Debug, PartialEq)]
struct Head {
    run: DateTime<Utc>,
    /// Hours from the run to the value, or to the ends of the time it covers.
    from: i64,
    to: i64,
    stat: Option<u8>,
    param: (u8, u8),
    /// The surface's code and value.
    level: (u8, f64),
}

fn head(b: &[u8]) -> anyhow::Result<Head> {
    let mut q = 16;
    let mut run = None;
    while q + 5 <= b.len().saturating_sub(4) {
        let s = &b[q..];
        let n = u32::from_be_bytes(s[..4].try_into()?) as usize;
        anyhow::ensure!(n >= 5 && q + n <= b.len(), "cut short");
        let s = &s[..n];
        let (u8_, u16_) = (
            |i: usize| {
                s.get(i)
                    .copied()
                    .ok_or_else(|| anyhow::anyhow!("cut short"))
            },
            |i: usize| {
                Ok::<_, anyhow::Error>(u16::from_be_bytes(
                    s.get(i..i + 2)
                        .ok_or_else(|| anyhow::anyhow!("cut short"))?
                        .try_into()?,
                ))
            },
        );
        let u32_ = |i: usize| {
            Ok::<_, anyhow::Error>((u32::from(u16_(i)?) << 16) | u32::from(u16_(i + 2)?))
        };
        match s[4] {
            1 => {
                run = Utc
                    .with_ymd_and_hms(
                        u16_(12)?.into(),
                        u8_(14)?.into(),
                        u8_(15)?.into(),
                        u8_(16)?.into(),
                        u8_(17)?.into(),
                        u8_(18)?.into(),
                    )
                    .single();
            }
            4 => {
                let template = u16_(7)?;
                anyhow::ensure!(template == 0 || template == 8, "an unknown kind of value");
                let hours = |unit: u8, n: u32| match unit {
                    0 if n.is_multiple_of(60) => Ok(i64::from(n / 60)),
                    1 => Ok(i64::from(n)),
                    11 => Ok(i64::from(n) * 6),
                    12 => Ok(i64::from(n) * 12),
                    2 => Ok(i64::from(n) * 24),
                    10 => Ok(i64::from(n) * 3),
                    _ => Err(anyhow::anyhow!("an unknown time unit")),
                };
                let from = hours(u8_(17)?, u32_(18)?)?;
                let (scale, value) = (u8_(23)?, u32_(24)?);
                let sign = if scale & 0x80 != 0 { 1.0 } else { -1.0 };
                let level = f64::from(value) * 10f64.powf(sign * f64::from(scale & 0x7f));
                let (to, stat) = if template == 8 {
                    anyhow::ensure!(u8_(41)? == 1, "several time ranges");
                    (from + hours(u8_(48)?, u32_(49)?)?, Some(u8_(46)?))
                } else {
                    (from, None)
                };
                return Ok(Head {
                    run: run.ok_or_else(|| anyhow::anyhow!("no run time"))?,
                    from,
                    to,
                    stat,
                    param: (u8_(9)?, u8_(10)?),
                    level: (u8_(22)?, level),
                });
            }
            _ => {}
        }
        q += n;
    }
    anyhow::bail!("no product in the answer")
}

impl Head {
    fn is(&self, lead: u16, want: &Want) -> bool {
        let lead = i64::from(lead);
        let stat = |s: Stat| {
            Some(match s {
                Stat::Mean => 0,
                Stat::Accumulation => 1,
                Stat::Max => 2,
                Stat::Min => 3,
            })
        };
        let time = match want.kind {
            TimingKind::Instant => self.stat.is_none() && self.to == lead,
            TimingKind::SinceRun(s) => self.stat == stat(s) && self.from == 0 && self.to == lead,
            TimingKind::Window { stat: s, hours } => {
                self.stat == stat(s) && self.to == lead && self.to - self.from == i64::from(hours)
            }
        };
        let near = |v: f32| (self.level.1 - f64::from(v)).abs() < 0.01 * f64::from(v).max(1.0);
        let level = match Level::parse(&want.level) {
            Level::Pressure(p) => self.level.0 == 100 && near(p * 100.0),
            Level::AboveGround(m) => self.level.0 == 103 && near(m),
            Level::Surface => self.level.0 == 1,
            Level::MeanSeaLevel => self.level.0 == 101,
            Level::Column => matches!(self.level.0, 10 | 200),
            // Only the level asked for was asked for.
            _ => true,
        };
        time && level
    }
}

/// The value of `want` in an answer, or why it is not there.
fn read(
    body: &[u8],
    cut: Cut,
    run: DateTime<Utc>,
    lead: u16,
    want: &Want,
    at: (f64, f64),
) -> anyhow::Result<Sample> {
    let mut found: Vec<((u8, u8), Sample)> = Vec::new();
    let mut p = 0;
    while p + 16 <= body.len() {
        anyhow::ensure!(&body[p..p + 4] == b"GRIB", "the answer is not GRIB");
        let n = usize::try_from(u64::from_be_bytes(body[p + 8..p + 16].try_into()?))?;
        anyhow::ensure!(n > 20 && n <= body.len() - p, "the answer is cut short");
        let one = &body[p..p + n];
        p += n;
        let head = head(one)?;
        anyhow::ensure!(head.run == run, "the answer is from another run");
        if head.is(lead, want) && !found.iter().any(|(q, _)| *q == head.param) {
            found.push((head.param, nearest(one, cut, at)?));
        }
    }
    anyhow::ensure!(p > 0, "an empty answer");
    match (want.vars.as_slice(), found.as_slice()) {
        ([var], [(_, s), ..]) => {
            let q = vetted(var).ok_or_else(|| anyhow::anyhow!("{var} has no vetted unit"))?;
            Ok(Sample {
                value: q.to_display(s.value),
                ..*s
            })
        }
        ([_, _], [(a, u), (b, v)]) if a != b => Ok(Sample {
            value: u.value.hypot(v.value),
            ..*u
        }),
        ([_, _], [_]) => anyhow::bail!("only one of the wind's components came"),
        _ => anyhow::bail!("not in this run's file at this hour"),
    }
}

/// The grid point nearest a place, by the grid's own projection.
fn nearest(message: &[u8], cut: Cut, (lon, lat): (f64, f64)) -> anyhow::Result<Sample> {
    use gribberish::{data_message::DataMessage, message::read_message};
    let msg = read_message(message, 0).ok_or_else(|| anyhow::anyhow!("no GRIB2 message"))?;
    let grid = DataMessage::try_from(&msg).map_err(|e| anyhow::anyhow!("unreadable: {e:?}"))?;
    let (lats, lons) = grid.metadata.latlng();
    let values = unpack(message, lats.len().min(lons.len()))?;
    let km = |i: &usize| crate::route::haversine_m([lon, lat], [lons[*i], lats[*i]]) / 1000.0;
    let i = (0..values.len())
        .min_by(|a, b| km(a).total_cmp(&km(b)))
        .ok_or_else(|| anyhow::anyhow!("no grid points came"))?;
    anyhow::ensure!(
        km(&i) <= cut.reach_km(),
        "this place is outside the model's grid"
    );
    let value = values[i].ok_or_else(|| anyhow::anyhow!("the model has no value here"))?;
    Ok(Sample {
        value: value as f32,
        at: ((lons[i] + 180.0).rem_euclid(360.0) - 180.0, lats[i]),
        km: km(&i),
    })
}

/// The `n` values of a message packed simply, as the service packs all it cuts, `None` where the
/// bitmap has none. (Read here because `gribberish` gives none at all for a field that is the same
/// everywhere, which an hour without rain is.)
fn unpack(b: &[u8], n: usize) -> anyhow::Result<Vec<Option<f64>>> {
    let short = |s: &[u8], i: usize| {
        let b = s
            .get(i..i + 2)
            .ok_or_else(|| anyhow::anyhow!("cut short"))?;
        let v = i32::from(u16::from_be_bytes(b.try_into()?));
        anyhow::Ok(if v & 0x8000 != 0 { -(v & 0x7fff) } else { v })
    };
    let bit = |s: &[u8], i: usize| {
        let byte = s.get(i / 8).ok_or_else(|| anyhow::anyhow!("cut short"))?;
        anyhow::Ok(byte >> (7 - i % 8) & 1)
    };
    let (mut q, mut pack, mut map) = (16, None, None);
    while q + 5 <= b.len().saturating_sub(4) {
        let len = u32::from_be_bytes(b[q..q + 4].try_into()?) as usize;
        anyhow::ensure!(len >= 5 && q + len <= b.len(), "cut short");
        let s = &b[q..q + len];
        match s[4] {
            5 => {
                anyhow::ensure!(short(s, 9)? == 0 && len >= 21, "an unknown packing");
                let first = f64::from(f32::from_be_bytes(s[11..15].try_into()?));
                pack = Some((first, short(s, 15)?, short(s, 17)?, usize::from(s[19])));
            }
            6 if s.get(5) == Some(&0) => map = Some(&s[6..]),
            6 => anyhow::ensure!(s.get(5) == Some(&255), "an unknown bitmap"),
            7 => {
                let (first, two, ten, bits) = pack.ok_or_else(|| anyhow::anyhow!("no packing"))?;
                anyhow::ensure!(bits <= 32, "an unknown packing");
                let mut at = 0;
                return (0..n)
                    .map(|i| {
                        if let Some(m) = map {
                            if bit(m, i)? == 0 {
                                return Ok(None);
                            }
                        }
                        let mut x = 0u64;
                        for _ in 0..bits {
                            x = x << 1 | u64::from(bit(&s[5..], at)?);
                            at += 1;
                        }
                        let v = (first + x as f64 * 2f64.powi(two)) / 10f64.powi(ten);
                        Ok(Some(v).filter(|v| v.is_finite()))
                    })
                    .collect();
            }
            _ => {}
        }
        q += len;
    }
    anyhow::bail!("no values in the answer")
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: (f64, f64) = (-97.44, 35.18);

    fn want(vars: &[&str], level: &str, kind: TimingKind) -> Want {
        Want {
            vars: vars.iter().map(|v| v.to_string()).collect(),
            level: level.into(),
            kind,
        }
    }

    /// NOMADS' own answers of 2026-12-27 for lead 12: the 12Z HRRR and RAP and the 06Z GFS.
    const FILES: [(&str, &[u8]); 6] = [
        ("t2m", include_bytes!("../testdata/point_cut/hr-t2m")),
        ("rain", include_bytes!("../testdata/point_cut/hr-apcp")),
        ("wind", include_bytes!("../testdata/point_cut/ra-wind")),
        ("cloud", include_bytes!("../testdata/point_cut/gf-tcdc")),
        ("pwat", include_bytes!("../testdata/point_cut/gf-pwat")),
        ("t850", include_bytes!("../testdata/point_cut/hr-t850")),
    ];

    fn file(name: &str) -> &'static [u8] {
        FILES.iter().find(|f| f.0 == name).unwrap().1
    }

    fn run(h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 27, h, 0, 0).unwrap()
    }

    #[test]
    fn a_real_answer_is_read_and_checked() {
        let t = want(&["TMP"], "2 m above ground", TimingKind::Instant);
        let hr = |lead, r, w: &Want| read(file("t2m"), Cut::Hrrr, r, lead, w, HERE);
        let s = hr(12, run(12), &t).unwrap();
        assert!((-20.0..35.0).contains(&s.value) && s.km < 2.2, "{s:?}");
        // Another run, hour, level or place is not this one.
        assert!(hr(12, run(11), &t)
            .unwrap_err()
            .to_string()
            .contains("another run"));
        assert!(hr(11, run(12), &t).is_err());
        assert!(hr(
            12,
            run(12),
            &want(&["TMP"], "80 m above ground", TimingKind::Instant)
        )
        .is_err());
        let far = read(file("t2m"), Cut::Hrrr, run(12), 12, &t, (-97.0, 35.18));
        assert!(far.unwrap_err().to_string().contains("outside"));
        for cut in [0, 3, 40, 100, 180] {
            assert!(read(&file("t2m")[..cut], Cut::Hrrr, run(12), 12, &t, HERE).is_err());
        }
        assert!(read(
            b"<html>busy</html> and more",
            Cut::Hrrr,
            run(12),
            12,
            &t,
            HERE
        )
        .is_err());
    }

    /// A file holds the total since the run began and the last hour's: each only for itself.
    #[test]
    fn accumulations_and_averages_are_told_apart() {
        let since = TimingKind::SinceRun(Stat::Accumulation);
        let hour = TimingKind::Window {
            stat: Stat::Accumulation,
            hours: 1,
        };
        for kind in [since, hour] {
            let s = read(
                file("rain"),
                Cut::Hrrr,
                run(12),
                12,
                &want(&["APCP"], "surface", kind),
                HERE,
            );
            assert!(s.unwrap().value >= 0.0);
        }
        let six = TimingKind::Window {
            stat: Stat::Accumulation,
            hours: 6,
        };
        assert!(read(
            file("rain"),
            Cut::Hrrr,
            run(12),
            12,
            &want(&["APCP"], "surface", six),
            HERE
        )
        .is_err());
        let now = want(&["TCDC"], "entire atmosphere", TimingKind::Instant);
        let s = read(file("cloud"), Cut::Gfs, run(6), 12, &now, HERE).unwrap();
        assert!((0.0..=100.0).contains(&s.value));
        let water = want(
            &["PWAT"],
            "entire atmosphere (considered as a single layer)",
            TimingKind::Instant,
        );
        let s = read(file("pwat"), Cut::Gfs, run(6), 12, &water, HERE).unwrap();
        assert!((0.0..80.0).contains(&s.value) && s.km < 20.0);
        let up = want(&["TMP"], "850 mb", TimingKind::Instant);
        assert!(read(file("t850"), Cut::Hrrr, run(12), 12, &up, HERE).is_ok());
    }

    #[test]
    fn a_wind_needs_both_components() {
        let w = want(&["UGRD", "VGRD"], "10 m above ground", TimingKind::Instant);
        let whole = file("wind");
        let s = read(whole, Cut::Rap, run(12), 12, &w, HERE).unwrap();
        assert!(s.value > 0.0 && s.value < 60.0 && s.km < 10.0, "{s:?}");
        let first = u64::from_be_bytes(whole[8..16].try_into().unwrap()) as usize;
        let half = read(&whole[..first], Cut::Rap, run(12), 12, &w, HERE);
        assert!(half.unwrap_err().to_string().contains("one of the wind"));
    }

    #[test]
    fn runs_start_from_the_usual_delay() {
        let now = Utc.with_ymd_and_hms(2026, 12, 27, 3, 20, 0).unwrap();
        let first = |c: Cut| c.cycles(now).next().unwrap();
        assert_eq!(first(Cut::Hrrr), run(2));
        assert_eq!(first(Cut::Gfs), run(0) - chrono::Duration::hours(6));
    }

    /// The small read and the whole field at the same grid point, from the live services.
    #[tokio::test]
    #[ignore = "network"]
    async fn small_and_whole_agree_live() {
        use crate::hrrr::Model;
        let http = reqwest::Client::new();
        let t = want(&["TMP"], "2 m above ground", TimingKind::Instant);
        for (cut, model, places) in [
            (
                Cut::Hrrr,
                Some(Model::Hrrr),
                &[HERE, (-122.3, 47.6), (-80.2, 25.8)][..],
            ),
            (Cut::Rap, Some(Model::Rap), &[HERE, (-71.0, 42.3)][..]),
            (
                Cut::Gfs,
                None,
                &[HERE, (0.05, 51.5), (179.95, -17.0), (-0.05, 51.5)][..],
            ),
        ] {
            let run = cut.cycles(Utc::now()).nth(2).unwrap();
            for at in places {
                let s = fetch(&http, cut, run, 6, &t, *at).await.unwrap();
                let whole = match model {
                    Some(m) => {
                        crate::hrrr::fetch_inventory_field(
                            &http,
                            m,
                            Some(run),
                            6,
                            "TMP",
                            &t.level,
                            t.kind,
                        )
                        .await
                        .unwrap()
                        .field
                    }
                    None => {
                        crate::global::fetch_global_inventory_field(
                            &http,
                            crate::global::GlobalModel::Gfs,
                            Some(run),
                            6,
                            "TMP",
                            &t.level,
                            t.kind,
                        )
                        .await
                        .unwrap()
                        .field
                    }
                };
                let Some(v) = whole.sample_bilinear(s.at.0, s.at.1) else {
                    assert!(s.at.0.abs() > 179.0, "only at the edge of the drawn field");
                    continue;
                };
                println!("{cut:?} {at:?}: {s:?}, whole field {v}");
                assert!((v - s.value).abs() < 1.5, "{cut:?} {at:?}");
            }
        }
    }
}

//! How often the estimates of `storm_impact` came true over one recorded event, beside the same
//! with the core taken as a circle of its area and followed by its centres alone, as it was before.
//!
//! `HOOKECHO_EVENT_DIR` holds the Level II volumes of one radar. Which events were looked at while
//! this was made, and which was kept for later, is in `docs/certification/storm-footprints`.

use crate::storm_impact::{basis, Basis, Outlook, Withheld};
use crate::storm_scans::{follow, Link, Record, Row, Seed, Watch, CELL_DBZ};
use std::collections::BTreeMap;
use std::sync::Arc;
use wxdata::footprint::Footprint;
use wxdata::level2::{self, Moment};

/// Places are this far apart, and looked at this far from the storm.
const GRID_KM: f64 = 6.0;
const REACH_KM: f64 = 66.0;
/// Said of the next hour, where the storm was followed that long; no less than this.
const LEAST_MIN: f64 = 15.0;
const MOST_MIN: f64 = 60.0;

fn read(path: &std::path::Path) -> Option<Record> {
    let scan = level2::decode_volume(std::fs::read(path).ok()?).ok()?;
    let sweep = level2::bin_scan(&scan, Moment::Reflectivity, 0).ok()?;
    let cc = level2::bin_scan(&scan, Moment::CorrelationCoefficient, 0).ok();
    let clock = wxdata::clock::Instant::now();
    let plain = wxdata::celltrack::find_cells(&sweep, CELL_DBZ);
    let t1 = clock.elapsed();
    let cores = wxdata::celltrack::find_cores(&sweep, CELL_DBZ, cc.as_ref());
    let t2 = clock.elapsed() - t1;
    assert_eq!(plain, cores.iter().map(|c| c.0).collect::<Vec<_>>());
    let name = path.file_name()?.to_string_lossy().into_owned();
    let stamp = format!("{}{}", &name[4..12], &name[13..19]);
    let time = chrono::NaiveDateTime::parse_from_str(&stamp, "%Y%m%d%H%M%S").ok()?;
    let bytes: usize = cores.iter().flat_map(|c| &c.1).map(Footprint::bytes).sum();
    let open = |c: &&(_, Option<Footprint>)| c.1.as_ref().is_some_and(|f| f.open_share > 0.0);
    println!(
        "{name}: {} cores, {} gaps, {} with an open edge, {} kB; cells {:.1} ms, with outlines \
         {:.1} ms",
        cores.len(),
        cores
            .iter()
            .flat_map(|c| &c.1)
            .map(Footprint::holes)
            .sum::<usize>(),
        cores.iter().filter(open).count(),
        bytes / 1000,
        t1.as_secs_f64() * 1e3,
        t2.as_secs_f64() * 1e3,
    );
    let (cells, outlines) = cores.into_iter().map(|(b, o)| (b, o.map(Arc::new))).unzip();
    Some(Record {
        site: name[..4].into(),
        time: time.and_utc().timestamp(),
        volume: name,
        cells,
        outlines,
        ..Default::default()
    })
}

fn watch(seed: Seed, rows: Vec<Row>) -> Watch {
    Watch {
        id: 1,
        name: String::new(),
        site: String::new(),
        seeds: vec![seed],
        fixed: false,
        pinned: false,
        rows,
        by_hand: None,
    }
}

/// When the storm of `rows` first covers `p` after the first of them, in minutes, looked for in
/// each scan and between them as the outline moves from one to the next.
fn covered(rows: &[Row], p: [f64; 2]) -> Option<f64> {
    for w in rows.windows(2) {
        let (a, b) = (w[0].outline.as_ref()?, w[1].outline.as_ref()?);
        let hours = (w[1].time - w[0].time) as f64 / 3600.0;
        let (pa, pb) = (a.plane(w[0].ll), a.plane(w[1].ll));
        let way = [(pb[0] - pa[0]) / hours, (pb[1] - pa[1]) / hours];
        let from = (w[0].time - rows[0].time) as f64 / 60.0;
        if let (Some(h), _, _) = a.sweep(p, way, hours) {
            return Some(from + h * 60.0);
        }
        if b.near(p).inside {
            return Some(from + hours * 60.0);
        }
    }
    None
}

/// The share of the motions that must reach a place for "could reach it", from any to every one.
/// The app's is a quarter, or the plain motion alone.
const RULES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

const SAID: [&str; 4] = [
    "every motion takes it there",
    "could reach it, or miss",
    "would pass it by, a few reach it",
    "no motion reaches it",
];

#[derive(Default)]
struct Score {
    storms: usize,
    places: usize,
    came: usize,
    /// It could reach the place, or as it goes it does.
    said: [usize; 2],
    /// Said, and the storm did not come; not said, and it did.
    wrong: [usize; 2],
    missed: [usize; 2],
    /// What a rule on how many of the motions reach the place would have said, not come and
    /// missed: [`RULES`], the same places each.
    rules: [[usize; 3]; RULES.len()],
    /// What the app says of a place, how often, and how often the storm came: [`SAID`].
    grades: [[usize; 2]; SAID.len()],
    /// Minutes: how wide the range was, how far outside it the storm came, and how far from the
    /// time the plain motion gives.
    wide: Vec<f64>,
    outside: Vec<f64>,
    off: Vec<f64>,
}

impl Score {
    fn add(&mut self, b: &Basis, rows: &[Row], until: f64) {
        self.storms += 1;
        let f = &b.outline;
        let c = f.plane(b.ll);
        let v = b.motions().next().unwrap();
        let n = (REACH_KM / GRID_KM) as i64;
        for i in -n..=n {
            for j in -n..=n {
                let p = [c[0] + i as f64 * GRID_KM, c[1] + j as f64 * GRID_KM];
                // In it already by what was measured: nothing to say.
                if rows[0].outline.as_ref().unwrap().near(p).inside {
                    continue;
                }
                self.places += 1;
                let came = covered(rows, p).filter(|m| *m <= until);
                self.came += usize::from(came.is_some());
                let told = b.estimate(f.lonlat([p[0] as f32, p[1] as f32]));
                let grade = match told.outlook {
                    // As the range below: nothing past the end of what was seen is counted.
                    Outlook::Reaches { from, .. } if from > until => None,
                    Outlook::Reaches { all, .. } => Some(usize::from(!all)),
                    Outlook::Over => Some(0),
                    _ => Some(2 + usize::from(!told.may_touch())),
                };
                if let Some(g) = grade {
                    self.grades[g][0] += 1;
                    self.grades[g][1] += usize::from(came.is_some());
                }
                let range = match told.outlook {
                    Outlook::Reaches { from, to, .. } if from <= until => Some((from, to)),
                    Outlook::Over => Some((0.0, 0.0)),
                    _ => None,
                };
                let plain = f.sweep(p, v, until / 60.0).0.map(|h| h * 60.0);
                for (k, said) in [range.is_some(), plain.is_some()].into_iter().enumerate() {
                    self.said[k] += usize::from(said);
                    self.wrong[k] += usize::from(said && came.is_none());
                    self.missed[k] += usize::from(!said && came.is_some());
                }
                let all: Vec<_> = b
                    .motions()
                    .map(|v| f.sweep(p, v, until / 60.0).0.is_some())
                    .collect();
                let hit = all.iter().filter(|h| **h).count() as f64 / all.len() as f64;
                for (least, got) in RULES.iter().zip(&mut self.rules) {
                    let said = hit > 0.0 && hit >= *least;
                    got[0] += usize::from(said);
                    got[1] += usize::from(said && came.is_none());
                    got[2] += usize::from(!said && came.is_some());
                }
                if let (Some((from, to)), Some(m)) = (range, came) {
                    self.wide.push(to - from);
                    self.outside.push((from - m).max(m - to).max(0.0));
                }
                if let (Some(at), Some(m)) = (plain, came) {
                    self.off.push(at - m);
                }
            }
        }
    }

    fn print(&self, name: &str) {
        let share = |n: usize, of: usize| 100.0 * n as f64 / of.max(1) as f64;
        let mid = |v: &[f64], q: f64| {
            let mut v = v.to_vec();
            v.sort_by(f64::total_cmp);
            v.get((v.len().max(1) - 1) * (q * 100.0) as usize / 100)
                .copied()
        };
        println!(
            "{name}: {} estimates, {} places, {} reached",
            self.storms, self.places, self.came
        );
        for (k, what) in ["could reach it", "plain motion"].iter().enumerate() {
            println!(
                "   {what}: said {}, false {} ({:.0}% of said), missed {} ({:.0}% of reached)",
                self.said[k],
                self.wrong[k],
                share(self.wrong[k], self.said[k]),
                self.missed[k],
                share(self.missed[k], self.came),
            );
        }
        for (what, [said, came]) in SAID.iter().zip(&self.grades) {
            println!(
                "   told {what}: {said}, came {came} ({:.0}%)",
                share(*came, *said)
            );
        }
        for (least, [said, wrong, missed]) in RULES.iter().zip(&self.rules) {
            println!(
                "   if {:>3.0}% of the motions reach it: said {said}, false {wrong} ({:.0}%), missed \
                 {missed} ({:.0}%)",
                100.0 * least,
                share(*wrong, *said),
                share(*missed, self.came),
            );
        }
        let inside = self.outside.iter().filter(|o| **o == 0.0).count();
        let abs: Vec<f64> = self.off.iter().map(|o| o.abs()).collect();
        println!(
            "   time: in the range {:.0}%, range {:.1?} min wide (median), outside by {:.1?} (90th); \
             plain motion off by {:.1?} (median), {:.1?} (90th), bias {:.1}",
            share(inside, self.outside.len()),
            mid(&self.wide, 0.5),
            mid(&self.outside, 0.9),
            mid(&abs, 0.5),
            mid(&abs, 0.9),
            self.off.iter().sum::<f64>() / self.off.len().max(1) as f64,
        );
    }
}

fn reason(w: &Withheld) -> String {
    let s = format!("{w:?}");
    let end = s.find([' ', '{']).unwrap_or(s.len());
    match w {
        Withheld::Unsure { why, .. } => format!("Unsure {why:?}"),
        _ => s[..end].to_string(),
    }
}

#[test]
#[ignore = "HOOKECHO_EVENT_DIR: a folder of Level II volumes of one radar"]
fn outlines_against_circles_over_a_recorded_event() {
    let dir = std::env::var("HOOKECHO_EVENT_DIR").expect("HOOKECHO_EVENT_DIR");
    let only = std::env::var("HOOKECHO_EVENT_PREFIX").unwrap_or_default();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy();
            n.starts_with(&only) && n.contains("_V0")
        })
        .collect();
    files.sort();
    let records: Vec<Record> = files.iter().filter_map(|p| read(p)).collect();
    // As it was: no outlines to look at.
    let bare: Vec<Record> = records
        .iter()
        .map(|r| Record {
            outlines: Vec::new(),
            ..r.clone()
        })
        .collect();
    let all: Vec<&Record> = records.iter().collect();
    let all_bare: Vec<&Record> = bare.iter().collect();

    let (mut both, mut both_round) = (Score::default(), Score::default());
    let mut round_only = Score::default();
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    let mut why_round: BTreeMap<String, usize> = BTreeMap::new();
    let (mut cases, mut short) = (0, 0);
    let mut lineage: BTreeMap<String, usize> = BTreeMap::new();
    for r in &records {
        for c in &r.cells {
            let seed = Seed {
                time: r.time,
                ll: [c.lon, c.lat],
            };
            let path = follow(&all, &[seed], false);
            let then: Vec<Row> = path
                .rows
                .iter()
                .skip_while(|q| q.time < r.time)
                .take_while(|q| q.link != Link::Missing)
                .take_while(|q| q.time - r.time <= (MOST_MIN * 60.0) as i64)
                .cloned()
                .collect();
            let until = then.last().map_or(0, |q| q.time - r.time) as f64 / 60.0;
            if let Some(d) = path
                .rows
                .iter()
                .find(|q| q.time == r.time)
                .and_then(|q| q.doubt)
            {
                *lineage.entry(format!("{d:?}")).or_default() += 1;
            }
            if until < LEAST_MIN {
                short += 1;
                continue;
            }
            cases += 1;
            let now = basis(&watch(seed, path.rows.clone()), Some(&path), r.time, None);

            let old = follow(&all_bare, &[seed], false);
            let mut rows = old.rows.clone();
            for q in &mut rows {
                let radius = crate::storm_scans::radius_km(q.area_km2.unwrap_or(28.3));
                let radar = then[0].outline.as_ref().unwrap().radar;
                q.outline = Some(Arc::new(Footprint::circle(radar, q.ll, radius)));
            }
            let mut was = basis(&watch(seed, rows), Some(&old), r.time, None);
            if let Ok(b) = &mut was {
                b.ways.clear();
            }
            match (&now, &was) {
                (Ok(a), Ok(b)) => {
                    both.add(a, &then, until);
                    both_round.add(b, &then, until);
                }
                (Err(_), Ok(b)) => round_only.add(b, &then, until),
                _ => {}
            }
            if let Err(w) = &now {
                *why.entry(reason(w)).or_default() += 1;
            }
            if let Err(w) = &was {
                *why_round.entry(reason(w)).or_default() += 1;
            }
        }
    }
    println!("\n{cases} times a storm was followed {LEAST_MIN} min or more on; {short} shorter");
    println!("links doubted for the outlines: {lineage:?}");
    println!("withheld, outlines: {why:?}\nwithheld, circles: {why_round:?}");
    both.print("outlines");
    both_round.print("circles, the same storms");
    round_only.print("circles where the outlines withhold");
}

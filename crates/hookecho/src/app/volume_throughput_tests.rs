//! How fast complete sets follow one another when somebody steps, reverses or scrubs, with
//! nothing built yet ("cold") and with everything seen once ("warm"). The scans are decoded
//! before the clock starts: getting them is `strict_archive_tests`' subject.
use super::*;

const FORWARD: [usize; 6] = [1, 2, 3, 4, 5, 0];
const REVERSE: [usize; 6] = [5, 4, 3, 2, 1, 0];
const SCRUB: [usize; 6] = [3, 1, 4, 2, 5, 0];
const LAPS: usize = 4;

/// The KINX scan nearest in time to a KTLX one.
fn beside(lead: &str) -> &'static str {
    let at = |n: &str| Identifier::new(n.to_string()).date_time().unwrap();
    KINX.into_iter()
        .min_by_key(|n| (at(n) - at(lead)).num_seconds().abs())
        .unwrap()
}

/// Step through `path`, waiting at each scan for the whole set, `laps` times.
fn walk(
    rig: &mut Rig,
    label: &str,
    path: &[usize],
    laps: usize,
    linked: bool,
) -> serde_json::Value {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    let before = mem_mib("VmRSS");
    crate::stage_clock::take();
    let from = rig.passes.len();
    let smooth = rig.app.views[0].map_3d.enabled;
    let t = wxdata::clock::Instant::now();
    let mut sets = Vec::new();
    for _ in 0..laps {
        for &i in path {
            let asked = wxdata::clock::Instant::now();
            rig.app.views[0].timeline.playhead = i;
            rig.until(label, 60, |r| {
                let p = r.passes.last().unwrap();
                let lead = p.lead_scans();
                lead.len() == 3 + usize::from(smooth)
                    && lead.iter().all(|s| s.0 == KTLX[i])
                    && (!linked || p.maps[1].as_ref().is_some_and(|m| m.0 == beside(KTLX[i])))
            });
            sets.push(asked.elapsed().as_secs_f64() * 1e3);
        }
    }
    let took = t.elapsed().as_secs_f64();
    assert_never_mixed(rig, from);
    let run = &rig.passes[from..];
    let changed = run
        .windows(2)
        .filter(|w| w[1].maps[0].is_some() && w[0].maps[0] != w[1].maps[0])
        .count();
    assert_eq!(
        changed,
        laps * path.len(),
        "{label}: a scan was missed or shown twice"
    );
    let mut by_stage = std::collections::BTreeMap::<_, Vec<f64>>::new();
    for (stage, ms) in crate::stage_clock::take() {
        by_stage.entry(stage).or_default().push(ms);
    }
    let stages: serde_json::Map<_, _> = by_stage
        .into_iter()
        .map(|(stage, mut ms)| {
            let per_set = ms.iter().sum::<f64>() / sets.len() as f64;
            let row = serde_json::json!({
                "runs": ms.len(),
                "median_ms": quantile(&mut ms, 0.5),
                "p95_ms": quantile(&mut ms, 0.95),
                "ms_per_set": per_set,
            });
            (stage.to_string(), row)
        })
        .collect();
    let mut total: Vec<f64> = run.iter().map(|p| p.total_ms).collect();
    serde_json::json!({
        "label": label,
        "sets": sets.len(),
        "scan_changes_per_second": sets.len() as f64 / took,
        "set_ms": {
            "each": sets.iter().map(|v| v.round()).collect::<Vec<_>>(),
            "median": quantile(&mut sets.clone(), 0.5),
            "p95": quantile(&mut sets, 0.95),
        },
        "passes": run.len(),
        "pass_ms": { "median": quantile(&mut total, 0.5), "p95": quantile(&mut total, 0.95) },
        "missing_scans": laps * path.len() - changed,
        "passes_mixed_scans": run.iter().filter(|p| p.mixed()).count(),
        "passes_blank_map": run.iter().filter(|p| p.maps.iter().any(Option::is_none)).count(),
        "passes_blank_3d": run.iter().filter(|p| p.grid.is_none()).count(),
        "passes_blank_section": run.iter().filter(|p| p.section.is_none()).count(),
        "passes_blank_smooth": if smooth {
            run.iter().filter(|p| p.smooth.is_none()).count()
        } else {
            0
        },
        "bytes_retained": {
            "smooth_and_shells": rig.app.loop3d.iter().map(|c| c.bytes()).sum::<usize>(),
        },
        "stages": stages,
        "rss_mib": { "before": before, "after": mem_mib("VmRSS"), "peak": mem_mib("VmHWM") },
    })
}

/// Every path cold, then the same path again with what that left behind.
fn all_paths(rig: &mut Rig, linked: bool) -> Vec<serde_json::Value> {
    let mut runs = Vec::new();
    for (name, path) in [("forward", FORWARD), ("reverse", REVERSE), ("scrub", SCRUB)] {
        rig.app.loop3d.iter_mut().for_each(|c| c.clear());
        runs.push(walk(rig, &format!("{name} cold"), &path, 1, linked));
        runs.push(walk(rig, &format!("{name} warm"), &path, LAPS - 1, linked));
    }
    runs
}

#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_volume_throughput_linked() {
    let mut rig = Rig::new(true);
    rig.open_views();
    rig.until("the linked pane", 60, |r| r.app.views[1].volume.is_some());
    rig.app.vol3d.strict = true;
    let runs = all_paths(&mut rig, true);
    rig.report("throughput-linked", runs);
}

#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_volume_throughput_smooth() {
    let mut rig = Rig::new(false);
    rig.open_views();
    rig.app.vol3d.strict = true;
    rig.app.views[0].map_3d.enabled = true;
    rig.app.views[0].map_3d.representation = Map3dRepresentation::SmoothVolume;
    rig.until("the first smooth volume", 60, |r| {
        r.passes.last().unwrap().smooth.is_some()
    });
    let runs = all_paths(&mut rig, false);
    rig.report("throughput-smooth", runs);
}

/// Inspecting the smooth volume along every path, whole and cut: when something of the scan
/// asked for is first drawn, when all of it is, and that all of it is what a build of its own
/// gives, byte for byte, whatever stood in before.
#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR + dead proxy: run in its own process"]
fn gpu_volume_inspect_paths() {
    let mut rig = Rig::new(false);
    rig.app.views[0].map_3d.representation = Map3dRepresentation::SmoothVolume;
    rig.app.set_volume_inspect(0, true);
    let whole = rig.app.views[0].map_3d.plane.take();
    let mut runs = Vec::new();
    for cut in [false, true] {
        let m = &mut rig.app.views[0].map_3d;
        m.plane = whole.filter(|_| cut);
        m.clip[5] = if cut { 0.5 } else { 1.0 };
        for (name, path) in [("forward", FORWARD), ("reverse", REVERSE), ("scrub", SCRUB)] {
            rig.app.loop3d[0].clear();
            rig.app.loop3d_jobs.release();
            for lap in ["cold", "warm"] {
                let _ = std::fs::write("/proc/self/clear_refs", "5");
                let (mut first, mut full, mut previews) = (Vec::new(), Vec::new(), 0);
                for &i in &path {
                    rig.app.views[0].timeline.playhead = i;
                    let asked = wxdata::clock::Instant::now();
                    let mut seen = None;
                    rig.until(name, 60, |r| {
                        let app = &r.app;
                        let shown = app.smooth_vol_key[0]
                            .as_ref()
                            .or(app.smooth_vol_preview[0].as_ref())
                            .filter(|_| app.current_smooth_key(0).is_some());
                        let now = app.current_smooth_key(0);
                        // What the pane drew: only ever the key it holds now.
                        if now.is_some()
                            && shown == now.as_ref()
                            && now.unwrap().source.name == KTLX[i]
                        {
                            seen.get_or_insert(asked.elapsed().as_secs_f64() * 1e3);
                            previews += usize::from(app.smooth_vol_preview[0].is_some());
                        }
                        app.smooth_vol_key[0].is_some()
                            && app.smooth_vol_key[0] == app.current_smooth_key(0)
                            && app.views[0]
                                .volume
                                .as_ref()
                                .is_some_and(|v| v.name == KTLX[i])
                    });
                    first.push(seen.unwrap());
                    full.push(asked.elapsed().as_secs_f64() * 1e3);
                }
                let round = |v: &Vec<f64>| v.iter().map(|v| v.round()).collect::<Vec<_>>();
                runs.push(serde_json::json!({
                    "path": name, "lap": lap, "cut": cut,
                    "first_ms": round(&first), "first_median": quantile(&mut first.clone(), 0.5),
                    "full_ms": round(&full), "full_median": quantile(&mut full.clone(), 0.5),
                    "passes_showing_a_preview": previews,
                    "cache_mib": rig.app.loop3d[0].bytes() >> 20,
                    "peak_rss_mib": mem_mib("VmHWM"),
                }));
            }
        }
    }
    let key = rig.app.current_smooth_key(0).unwrap();
    let shown = rig.app.loop3d[0].smooth.get(&key).cloned().unwrap();
    let scan = Arc::clone(&rig.app.views[0].volume.as_ref().unwrap().scan);
    let spec = rig.app.smooth_spec(0, false).unwrap();
    let sweeps = crate::loop3d::Sweeps::Scan(scan);
    let alone = crate::loop3d::build_smooth_covered(sweeps, &spec, key.source.policy).unwrap();
    assert_eq!(
        (shown.upload.n, shown.upload.nz),
        (alone.upload.n, alone.upload.nz)
    );
    assert!(
        shown.upload.data == alone.upload.data,
        "the full volume is the full volume"
    );
    rig.report("inspect-paths", runs);
}

/// What the views are built from is what it was when each tilt was binned on its own.
#[test]
#[ignore = "HOOKECHO_MOORE_DIR"]
fn moore_tilts_binned_together_are_the_tilts_binned_one_by_one() {
    let moore = std::path::PathBuf::from(std::env::var("HOOKECHO_MOORE_DIR").unwrap());
    for name in [KTLX[0], KINX[0]] {
        let bytes = std::fs::read(moore.join(name)).unwrap();
        let scan = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(wxdata::level2::scan_from_volume_bytes(name, bytes))
            .unwrap();
        let scan = Arc::new(scan);
        for moment in [Moment::Reflectivity, Moment::Velocity] {
            crate::view::tests::assert_tilts_agree(&scan, moment);
        }
    }
}

//! Open Radar Volume: local NEXRAD Level II and ODIM_H5 files on the timeline, beside live panes.
//!
//! The decoders and every analysis path already exist; what was missing is getting a file the
//! user holds into them. The design keeps an opened file indistinguishable, to the rest of the
//! app, from an archived volume:
//!
//! - Each radar seen in the files is registered as a [`wxdata::sites::Network::Local`] site
//!   (`KTLX-F`, `BEWI-F`). Every one of the app's site lookups resolves it, and it can never be
//!   mistaken for the live radar of the same code: nothing polls, lists or streams it.
//! - Each volume becomes a timeline frame named like an archive object
//!   (`KTLX20130520_200356_F7`), so the timeline, the scan cache, prefetch, the gate inspector,
//!   the cross-section, 3D and every export run unchanged. [`crate::volume::fetch`] asks
//!   [`load`] first; a local name is decoded from its files, never fetched.
//! - Memory is bounded the way the archive's is: an import decodes one file at a time and keeps
//!   only its [`SourceRecord`]; a frame is decoded again from disk when the playhead reaches it,
//!   and the app's scan LRU is the only place decoded volumes live. Content handed over as bytes
//!   (a browser pick, a drag from a browser) is held, up to [`MAX_HELD_BYTES`].
//!
//! The record of what each file said — identifiers, position, times, sweep geometry, packing,
//! missing-value conventions and processing attributes — is kept beside the frame for the
//! source page and for every export's stamp.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use wxdata::level2::{Identifier, Scan};
use wxdata::radar_file::{self, SourceRecord};

/// Files one import will take. A folder of a season's volumes is a few thousand; past this the
/// rest are reported as not opened rather than silently dropped.
pub const MAX_FILES: usize = 2_000;
/// The largest single file read. A Level II volume is ~5–20 MB and an ODIM volume ~1–30 MB; a
/// multi-gigabyte "radar file" is something else, and reading it whole would be the problem.
pub const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Content held in memory for sources that have no path (browser picks and drops).
pub const MAX_HELD_BYTES: usize = 768 * 1024 * 1024;

/// One file to open: a path where the platform has one, else the content itself.
#[derive(Clone, Debug)]
pub struct Source {
    pub name: String,
    pub path: Option<PathBuf>,
    pub bytes: Option<Arc<Vec<u8>>>,
}

impl Source {
    pub fn path(path: PathBuf) -> Self {
        Source {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            path: Some(path),
            bytes: None,
        }
    }

    pub fn bytes(name: String, bytes: Vec<u8>) -> Self {
        Source {
            name,
            path: None,
            bytes: Some(Arc::new(bytes)),
        }
    }

    fn read(&self) -> anyhow::Result<Vec<u8>> {
        if let Some(b) = &self.bytes {
            return Ok(b.as_ref().clone());
        }
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("nothing to read"))?;
        let len = std::fs::metadata(path)
            .map_err(|e| anyhow::anyhow!("cannot read: {e}"))?
            .len();
        if len > MAX_FILE_BYTES {
            anyhow::bail!(
                "{} MB is larger than any radar volume this opens ({} MB)",
                len / (1024 * 1024),
                MAX_FILE_BYTES / (1024 * 1024)
            );
        }
        std::fs::read(path).map_err(|e| anyhow::anyhow!("cannot read: {e}"))
    }
}

/// Every file in `dir` (not recursive), sorted by name, up to [`MAX_FILES`] + 1 so the caller
/// can say the folder was cut short. Hidden files are skipped.
pub fn folder(dir: &std::path::Path) -> Vec<Source> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    paths.sort();
    paths.truncate(MAX_FILES + 1);
    paths.into_iter().map(Source::path).collect()
}

/// One volume on a local timeline.
#[derive(Clone, Debug)]
pub struct LocalFrame {
    /// The timeline/cache name.
    pub name: String,
    pub site: &'static str,
    pub time: chrono::DateTime<chrono::Utc>,
    pub sources: Vec<Source>,
    pub records: Vec<SourceRecord>,
}

static FRAMES: Mutex<Vec<LocalFrame>> = Mutex::new(Vec::new());
static SEQ: AtomicUsize = AtomicUsize::new(1);

fn frames() -> std::sync::MutexGuard<'static, Vec<LocalFrame>> {
    FRAMES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The frame a timeline name refers to, if it is a local one.
pub fn frame(name: &str) -> Option<LocalFrame> {
    frames().iter().find(|f| f.name == name).cloned()
}

/// A local radar's frames, oldest first, as timeline identifiers.
pub fn identifiers(site: &str) -> Vec<Identifier> {
    let mut v: Vec<(chrono::DateTime<chrono::Utc>, String)> = frames()
        .iter()
        .filter(|f| f.site == site)
        .map(|f| (f.time, f.name.clone()))
        .collect();
    v.sort();
    v.into_iter().map(|(_, n)| Identifier::new(n)).collect()
}

/// Every radar with opened frames: id, frame count, the first file's display name.
pub fn radars() -> Vec<(&'static str, usize, String)> {
    let mut out: Vec<(&'static str, usize, String)> = Vec::new();
    for f in frames().iter() {
        match out.iter_mut().find(|r| r.0 == f.site) {
            Some(r) => r.1 += 1,
            None => out.push((
                f.site,
                1,
                f.records
                    .first()
                    .map(|r| r.source_id.clone())
                    .unwrap_or_default(),
            )),
        }
    }
    out
}

/// Forget every frame of `site` (the page's Close). Panes still showing it keep what they hold.
pub fn close(site: &str) {
    frames().retain(|f| f.site != site);
}

fn held_bytes() -> usize {
    frames()
        .iter()
        .flat_map(|f| &f.sources)
        .filter_map(|s| s.bytes.as_ref().map(|b| b.len()))
        .sum()
}

/// Decode a local frame again from its files. `None` when `name` is not a local frame.
pub fn decode(name: &str) -> Option<anyhow::Result<Scan>> {
    let f = frame(name)?;
    Some((|| {
        let mut scans = Vec::new();
        for s in &f.sources {
            let bytes = s.read().map_err(|e| anyhow::anyhow!("{}: {e}", s.name))?;
            let opened = guarded_open(bytes, &s.name)?;
            scans.push(opened.scan);
        }
        radar_file::merge(scans)
    })())
}

/// [`decode`] off the UI thread: the hook [`crate::volume::fetch`] asks before any network.
pub async fn load(name: &str) -> Option<anyhow::Result<Scan>> {
    frame(name)?;
    let name = name.to_string();
    Some(
        wxdata::task::blocking(move || decode(&name).expect("checked above"))
            .await
            .and_then(|r| r),
    )
}

/// A decoder that panics on hostile input is a failed file, not a crashed app.
fn guarded_open(bytes: Vec<u8>, name: &str) -> anyhow::Result<radar_file::Opened> {
    match wxdata::task::guarded(|| radar_file::open(bytes, name)) {
        Ok(r) => r,
        Err(_) => anyhow::bail!("the decoder could not make sense of this file"),
    }
}

/// What happened to one file.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// On the timeline, as (part of) this frame of this radar.
    Opened {
        file: String,
        site: &'static str,
        frame: String,
    },
    /// Not opened, and why.
    Failed { file: String, reason: String },
    /// The same volume as a file already open.
    Duplicate { file: String, of: String },
    /// The import was cancelled before this file.
    NotRead { file: String },
}

impl Outcome {
    pub fn file(&self) -> &str {
        match self {
            Outcome::Opened { file, .. }
            | Outcome::Failed { file, .. }
            | Outcome::Duplicate { file, .. }
            | Outcome::NotRead { file } => file,
        }
    }
}

/// One import in progress or finished: shared with the worker that runs it.
#[derive(Debug, Default)]
pub struct Job {
    pub total: usize,
    pub done: AtomicUsize,
    pub cancel: AtomicBool,
    pub finished: AtomicBool,
    pub current: Mutex<String>,
    pub outcomes: Mutex<Vec<Outcome>>,
    /// The radar whose frames should go to the active pane: the one with the most frames.
    pub primary: Mutex<Option<&'static str>>,
    /// The app has put `primary` on a pane.
    pub applied: AtomicBool,
}

impl Job {
    pub fn outcomes(&self) -> Vec<Outcome> {
        self.outcomes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn primary(&self) -> Option<&'static str> {
        *self.primary.lock().unwrap_or_else(|e| e.into_inner())
    }
}

static JOB: Mutex<Option<Arc<Job>>> = Mutex::new(None);

/// The latest import, running or finished.
pub fn job() -> Option<Arc<Job>> {
    JOB.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Begin importing `sources` on `spawner`. A running import is cancelled first.
pub fn start(sources: Vec<Source>, spawner: &crate::rt::Spawner, ctx: egui::Context) -> Arc<Job> {
    if let Some(j) = job() {
        j.cancel.store(true, Ordering::Relaxed);
    }
    let job = Arc::new(Job {
        total: sources.len(),
        ..Default::default()
    });
    *JOB.lock().unwrap_or_else(|e| e.into_inner()) = Some(job.clone());
    let j = job.clone();
    #[cfg(not(target_arch = "wasm32"))]
    spawner.spawn_blocking(move || {
        run(&j, sources, &|| ctx.request_repaint());
    });
    #[cfg(target_arch = "wasm32")]
    spawner.spawn(async move {
        // No threads: one file per turn of the event loop, so the page keeps drawing.
        run_async(&j, sources, &ctx).await;
    });
    job
}

#[cfg(target_arch = "wasm32")]
async fn run_async(job: &Job, sources: Vec<Source>, ctx: &egui::Context) {
    // The same steps as `run`, with a yield between files.
    let mut state = Run::default();
    for s in sources {
        if job.cancel.load(Ordering::Relaxed) {
            state.not_read.push(s.name.clone());
            continue;
        }
        state.one(job, s);
        ctx.request_repaint();
        wxdata::task::sleep(std::time::Duration::from_millis(1)).await;
    }
    state.finish(job);
    ctx.request_repaint();
}

/// Run an import to completion on this thread. Public for tests and the headless harness.
pub fn run(job: &Job, sources: Vec<Source>, repaint: &dyn Fn()) {
    let mut state = Run::default();
    for s in sources {
        if job.cancel.load(Ordering::Relaxed) {
            state.not_read.push(s.name.clone());
            continue;
        }
        state.one(job, s);
        repaint();
    }
    state.finish(job);
    repaint();
}

#[derive(Default)]
struct Run {
    opened: Vec<(Source, SourceRecord)>,
    failed: Vec<(String, String)>,
    not_read: Vec<String>,
    held: usize,
}

impl Run {
    fn one(&mut self, job: &Job, s: Source) {
        *job.current.lock().unwrap_or_else(|e| e.into_inner()) = s.name.clone();
        let n = self.opened.len() + self.failed.len();
        if n >= MAX_FILES {
            self.failed.push((
                s.name.clone(),
                format!("past the {MAX_FILES}-file limit of one import"),
            ));
        } else if s
            .bytes
            .as_ref()
            .is_some_and(|b| self.held + held_bytes() + b.len() > MAX_HELD_BYTES)
        {
            self.failed.push((
                s.name.clone(),
                format!(
                    "over the {} MB this keeps in memory for files without a path",
                    MAX_HELD_BYTES / (1024 * 1024)
                ),
            ));
        } else {
            match s.read().and_then(|b| guarded_open(b, &s.name)) {
                // Only the record is kept; the scan is decoded again when it is shown.
                Ok(o) => {
                    self.held += s.bytes.as_ref().map_or(0, |b| b.len());
                    self.opened.push((s, o.record));
                }
                Err(e) => self.failed.push((s.name.clone(), e.to_string())),
            }
        }
        job.done.fetch_add(1, Ordering::Relaxed);
    }

    fn finish(self, job: &Job) {
        let records: Vec<&SourceRecord> = self.opened.iter().map(|(_, r)| r).collect();
        let (grouped, dups) = radar_file::group(&records);
        let mut outcomes: Vec<Outcome> = Vec::new();
        let mut new_frames = Vec::new();
        let mut counts: Vec<(&'static str, usize)> = Vec::new();
        for g in grouped {
            let first = &self.opened[g.members[0]].1;
            let site = wxdata::sites::register_local(
                &first.site_code,
                &format!("{} ({})", first.source_id, first.format.label()),
                first.lat,
                first.lon,
                first.height_m,
            );
            let mut code: String = first.site_code.chars().take(4).collect();
            while code.len() < 4 {
                code.push('_');
            }
            let name = format!(
                "{code}{}_F{}",
                g.time.format("%Y%m%d_%H%M%S"),
                SEQ.fetch_add(1, Ordering::Relaxed)
            );
            for &m in &g.members {
                outcomes.push(Outcome::Opened {
                    file: self.opened[m].0.name.clone(),
                    site,
                    frame: name.clone(),
                });
            }
            match counts.iter_mut().find(|c| c.0 == site) {
                Some(c) => c.1 += 1,
                None => counts.push((site, 1)),
            }
            new_frames.push(LocalFrame {
                name,
                site,
                time: g.time,
                sources: g
                    .members
                    .iter()
                    .map(|&m| self.opened[m].0.clone())
                    .collect(),
                records: g
                    .members
                    .iter()
                    .map(|&m| self.opened[m].1.clone())
                    .collect(),
            });
        }
        for d in dups {
            outcomes.push(Outcome::Duplicate {
                file: self.opened[d.index].0.name.clone(),
                of: self.opened[d.same_as].0.name.clone(),
            });
        }
        for (file, reason) in self.failed {
            outcomes.push(Outcome::Failed { file, reason });
        }
        for file in self.not_read {
            outcomes.push(Outcome::NotRead { file });
        }
        frames().extend(new_frames);
        counts.sort_by_key(|c| std::cmp::Reverse(c.1));
        *job.primary.lock().unwrap_or_else(|e| e.into_inner()) = counts.first().map(|c| c.0);
        *job.outcomes.lock().unwrap_or_else(|e| e.into_inner()) = outcomes;
        job.finished.store(true, Ordering::Release);
    }
}

/// The provenance stamp for a pane showing `frame_name`: what file(s), what format,
/// what radar as the file names it, and the observation time. `None` for a non-local frame.
pub fn stamp(frame_name: &str) -> Option<String> {
    let f = frame(frame_name)?;
    let r = f.records.first()?;
    let files = match f.records.len() {
        1 => r.file_name.clone(),
        n => format!("{} + {} more", r.file_name, n - 1),
    };
    Some(format!(
        // Two lines: a pane narrower than one long line would clip the file name.
        "Source: {files}\n{} · {} · {}",
        r.format.label(),
        r.source_id,
        r.time.format("%Y-%m-%d %H:%M:%SZ")
    ))
}

/// A local frame's files for an export's provenance: per file, what it recorded. `None` for a
/// frame that is not local.
pub fn provenance(frame_name: &str) -> Option<serde_json::Value> {
    let f = frame(frame_name)?;
    Some(serde_json::Value::Array(
        f.records
            .iter()
            .map(|r| {
                serde_json::json!({
                    "file": r.file_name,
                    "format": r.format.label(),
                    "bytes": r.size_bytes,
                    "radar_as_written": r.source_id,
                    "shown_as": f.site,
                    "object": r.object,
                    "position_as_recorded": {
                        "lat": r.lat, "lon": r.lon, "height_m_msl": r.height_m,
                    },
                    "start_utc": r.time.to_rfc3339(),
                    "end_utc": r.end.map(|t| t.to_rfc3339()),
                    "sweeps": r.sweeps.iter().map(|s| serde_json::json!({
                        "elevation_deg": s.elevation_deg,
                        "rays": s.rays,
                        "gates": s.gates,
                        "gate_m": s.gate_m,
                        "first_gate_m": s.first_gate_m,
                        "quantities": s.quantities,
                    })).collect::<Vec<_>>(),
                    "missing_values": r.missing,
                    "conversion_notes": r.notes,
                    "attributes": r.attributes.iter()
                        .map(|(k, v)| serde_json::json!([k, v]))
                        .collect::<Vec<_>>(),
                })
            })
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(rel: &str) -> PathBuf {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/..")).join(rel)
    }

    fn sources(paths: &[&str]) -> Vec<Source> {
        paths.iter().map(|p| Source::path(fixture(p))).collect()
    }

    #[test]
    fn an_import_reports_every_file_and_orders_frames_by_observation_time() {
        let dir = std::env::temp_dir().join(format!("hookecho-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let junk = dir.join("notes.h5");
        std::fs::write(&junk, b"\x89HDF\r\n\x1a\nthen nothing useful").unwrap();
        let empty = dir.join("empty.ar2v");
        std::fs::write(&empty, b"").unwrap();
        let mut src = sources(&[
            "wxdata/tests/data/dwd-boo-tilt05.h5",
            "hdf5lite/tests/data/bewid.h5",
            "wxdata/tests/data/dwd-boo-tilt00.h5",
            "wxdata/tests/data/corpus/mayfield-2021-first-records.ar2",
            "hdf5lite/tests/data/bewid.h5",
        ]);
        src.push(Source::path(junk));
        src.push(Source::path(empty));
        let job = Job {
            total: src.len(),
            ..Default::default()
        };
        run(&job, src, &|| {});
        assert!(job.finished.load(Ordering::Acquire));
        assert_eq!(job.done.load(Ordering::Relaxed), 7);
        let out = job.outcomes();
        assert_eq!(out.len(), 7, "{out:#?}");
        let failed: Vec<&str> = out
            .iter()
            .filter_map(|o| match o {
                Outcome::Failed { file, .. } => Some(file.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(failed, vec!["notes.h5", "empty.ar2v"]);
        assert!(out
            .iter()
            .any(|o| matches!(o, Outcome::Duplicate { file, .. } if file == "bewid.h5")));
        // The two DWD tilts are one frame of one radar.
        let dwd: Vec<&Outcome> = out
            .iter()
            .filter(|o| o.file().starts_with("dwd-boo"))
            .collect();
        let (a, b) = match (dwd[0], dwd[1]) {
            (Outcome::Opened { frame: a, .. }, Outcome::Opened { frame: b, .. }) => (a, b),
            other => panic!("{other:?}"),
        };
        assert_eq!(a, b);
        let merged = decode(a).unwrap().unwrap();
        assert_eq!(merged.sweeps().len(), 2);
        // Each radar its own file site; Mayfield is not the live KPAH.
        let sites: Vec<&str> = radars().iter().map(|r| r.0).collect();
        assert!(sites.contains(&"KPAH-F"), "{sites:?}");
        assert_eq!(
            wxdata::sites::network("KPAH"),
            wxdata::sites::Network::Nexrad
        );
        let ids = identifiers("BEWI-F");
        assert_eq!(ids.len(), 1);
        assert_eq!(
            ids[0].date_time().unwrap().to_rfc3339(),
            "2013-04-29T04:30:00+00:00"
        );
        assert!(stamp(ids[0].name()).unwrap().contains("ODIM_H5"));
        // Not a local name: nothing to say, nothing to decode.
        assert!(decode("KTLX20130520_200356_V06").is_none());
    }

    #[test]
    fn a_cancelled_import_reads_nothing_more_and_says_so() {
        let src = sources(&[
            "hdf5lite/tests/data/bewid.h5",
            "wxdata/tests/data/dwd-boo-tilt00.h5",
        ]);
        let job = Job {
            total: 2,
            ..Default::default()
        };
        job.cancel.store(true, Ordering::Relaxed);
        run(&job, src, &|| {});
        let out = job.outcomes();
        assert!(
            out.iter().all(|o| matches!(o, Outcome::NotRead { .. })),
            "{out:?}"
        );
        assert_eq!(job.done.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn held_content_is_bounded() {
        let job = Job::default();
        let big = Source::bytes("huge.h5".into(), vec![0; 8]);
        let mut run_ = Run {
            held: MAX_HELD_BYTES,
            ..Default::default()
        };
        run_.one(&job, big);
        assert!(run_.failed[0].1.contains("in memory"), "{:?}", run_.failed);
        assert!(run_.opened.is_empty());
    }

    /// Peak resident memory, kB (Linux).
    fn vm_hwm_kb() -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmHWM:"))
                    .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
            })
            .unwrap_or(0)
    }

    /// Bounded memory: importing every Moore volume (13 files, ~105 MB, each decoding to a
    /// multi-hundred-MB volume) peaks at about what decoding one costs, because an import keeps
    /// records, not scans. Run alone (`--test-threads 1`): the peak is per process.
    #[test]
    #[ignore = "needs HOOKECHO_MOORE_DIR; measures this process's peak memory"]
    fn importing_many_volumes_peaks_near_one_decode() {
        let dir = PathBuf::from(std::env::var("HOOKECHO_MOORE_DIR").expect("HOOKECHO_MOORE_DIR"));
        let src = folder(&dir);
        let n = src.len();
        assert!(n >= 10, "the Moore volumes: {n}");
        let base = vm_hwm_kb();
        let one = decode_one(&src[0]);
        let after_one = vm_hwm_kb();
        drop(one);
        let job = Job {
            total: src.len(),
            ..Default::default()
        };
        run(&job, src, &|| {});
        let after_all = vm_hwm_kb();
        let opened = job
            .outcomes()
            .iter()
            .filter(|o| matches!(o, Outcome::Opened { .. }))
            .count();
        assert_eq!(opened, n);
        let (one_mb, all_mb) = (
            (after_one - base) as f64 / 1024.0,
            (after_all - base) as f64 / 1024.0,
        );
        eprintln!("peak over baseline: one decode {one_mb:.0} MB, {n}-file import {all_mb:.0} MB");
        assert!(
            all_mb < one_mb * 1.5 + 64.0,
            "an import of {n} held more than one decode: {all_mb:.0} MB vs {one_mb:.0} MB"
        );
    }

    fn decode_one(s: &Source) -> radar_file::Opened {
        radar_file::open(s.read().unwrap(), &s.name).unwrap()
    }

    #[test]
    fn cfradial_sigmet_and_uf_files_from_another_tool_import_together() {
        let src = sources(&[
            "wxdata/tests/data/pyart/example_sigmet_ppi.sigmet",
            "wxdata/tests/data/pyart/example_cfradial_rhi.nc",
            "wxdata/tests/data/pyart/example_uf_ppi.uf",
            "wxdata/tests/data/pyart/example_cfradial_ppi.nc",
            "wxdata/tests/data/pyart/example_sigmet_rhi.sigmet",
        ]);
        let job = Job {
            total: src.len(),
            ..Default::default()
        };
        run(&job, src, &|| {});
        let out = job.outcomes();
        assert_eq!(out.len(), 5, "{out:#?}");
        let mut opened = Vec::new();
        for o in &out {
            match o {
                Outcome::Opened { frame, .. } => opened.push(frame.clone()),
                Outcome::Failed { file, reason } => {
                    assert!(file.contains("rhi"), "{file}: {reason}");
                    assert!(reason.contains("RHI"), "{file}: {reason}");
                }
                // Py-ART's UF and CF/Radial examples are one XSAPR volume written twice: same
                // radar, same start. Whichever arrives second is reported, not stacked.
                Outcome::Duplicate { file, of } => {
                    let pair = [file.as_str(), of.as_str()];
                    assert!(
                        pair.contains(&"example_uf_ppi.uf")
                            && pair.contains(&"example_cfradial_ppi.nc"),
                        "{pair:?}"
                    );
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(opened.len(), 2, "{out:#?}");
        let mut labels = Vec::new();
        for f in &opened {
            let scan = decode(f).unwrap().unwrap();
            assert!(!scan.sweeps().is_empty());
            labels.push(stamp(f).unwrap());
        }
        assert!(labels.iter().any(|l| l.contains("SIGMET")), "{labels:?}");
        assert!(
            labels
                .iter()
                .any(|l| l.contains("UF") || l.contains("CF/Radial")),
            "{labels:?}"
        );
    }
}

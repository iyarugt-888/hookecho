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
    /// A file inside the zip archive that `path` or `bytes` holds, read from it on demand.
    pub member: Option<String>,
    /// NEXRAD real-time chunks of one volume, in sequence order: this source is their
    /// concatenation, read part by part on demand (nothing joined is held).
    pub parts: Vec<Source>,
    /// What joining [`Self::parts`] found (range, gaps, end), for the record's notes.
    pub join: Option<radar_file::ChunkJoin>,
    /// The hash of a file of a saved case, checked on every read.
    pub sha256: Option<String>,
    /// Other notes on how [`Self::parts`] were joined (DORADE sweep files of one volume).
    pub joined: Vec<String>,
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
            member: None,
            parts: Vec::new(),
            join: None,
            sha256: None,
            joined: Vec::new(),
        }
    }

    pub fn bytes(name: String, bytes: Vec<u8>) -> Self {
        Source {
            name,
            path: None,
            bytes: Some(Arc::new(bytes)),
            member: None,
            parts: Vec::new(),
            join: None,
            sha256: None,
            joined: Vec::new(),
        }
    }

    fn read(&self) -> anyhow::Result<Vec<u8>> {
        if !self.parts.is_empty() {
            let mut out = Vec::new();
            for p in &self.parts {
                out.extend(p.read().map_err(|e| anyhow::anyhow!("{}: {e}", p.name))?);
                if out.len() as u64 > MAX_FILE_BYTES {
                    anyhow::bail!(
                        "the joined parts pass {} MB",
                        MAX_FILE_BYTES / (1024 * 1024)
                    );
                }
            }
            return Ok(out);
        }
        let Some(member) = &self.member else {
            return self.read_container();
        };
        let zip = match &self.bytes {
            Some(b) => b.clone(),
            None => Arc::new(self.read_container()?),
        };
        archive_member(&zip, member)
    }

    /// Content held for this source (its own, or its parts') when it has no path.
    fn held(&self) -> usize {
        if self.member.is_some() {
            return 0;
        }
        self.bytes.as_ref().map_or(0, |b| b.len())
            + self.parts.iter().map(Source::held).sum::<usize>()
    }

    /// The first bytes, enough to tell a chunk's kind (a member is inflated to get them).
    fn head(&self) -> anyhow::Result<Vec<u8>> {
        if self.member.is_some() {
            return self.read().map(|b| b[..b.len().min(8)].to_vec());
        }
        if let Some(b) = &self.bytes {
            return Ok(b[..b.len().min(8)].to_vec());
        }
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("nothing to read"))?;
        let mut f = std::fs::File::open(path).map_err(|e| anyhow::anyhow!("cannot read: {e}"))?;
        let mut head = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(&mut f, 8), &mut head)
            .map_err(|e| anyhow::anyhow!("cannot read: {e}"))?;
        Ok(head)
    }

    /// The file itself (for a member, the archive).
    fn read_container(&self) -> anyhow::Result<Vec<u8>> {
        if let Some(b) = &self.bytes {
            return Ok(b.as_ref().clone());
        }
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("nothing to read"))?;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(sha) = &self.sha256 {
            return crate::offline_case::read_checked(path, sha);
        }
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
    /// A position set by hand, `(lat, lon, height m MSL)`, used in place of the file's. The
    /// file's own stays in `records` and is shown and exported beside it.
    pub position: Option<(f64, f64, f64)>,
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

/// Put every frame of `site` at a position set by hand (or back at the file's with `None`).
///
/// The frames become a new file radar at that position, with new names, so every pane, cache and
/// map marker that held the old position lets go of it, and nothing drawn at the old position is
/// passed off as the new one. Returns the new radar id.
pub fn set_position(site: &str, position: Option<(f64, f64, f64)>) -> Option<&'static str> {
    let mut all = frames();
    let first = all.iter().find(|f| f.site == site)?;
    let r = first.records.first()?.clone();
    let (lat, lon, h) = position.unwrap_or((r.lat, r.lon, r.height_m));
    if !(lat.abs() <= 90.0 && lon.abs() <= 180.0 && h.is_finite()) {
        return None;
    }
    let label = match position {
        Some(_) => format!(
            "{} ({}, position set by hand)",
            r.source_id,
            r.format.label()
        ),
        None => format!("{} ({})", r.source_id, r.format.label()),
    };
    let new_site = wxdata::sites::register_local(&r.site_code, &label, lat, lon, h);
    for f in all.iter_mut().filter(|f| f.site == site) {
        f.site = new_site;
        f.position = position;
        let stem = f
            .name
            .rsplit_once("_F")
            .map_or(f.name.as_str(), |(a, _)| a)
            .to_string();
        f.name = format!("{stem}_F{}", SEQ.fetch_add(1, Ordering::Relaxed));
    }
    Some(new_site)
}

/// Put a saved case's volumes of the archive radar `site` on a local timeline, without reading
/// them: what they are is known. Ones already there are left. Returns the local radar.
#[cfg(not(target_arch = "wasm32"))]
pub fn add_saved(
    site: &str,
    saved: impl IntoIterator<Item = (crate::offline_case::Item, PathBuf)>,
) -> Option<&'static str> {
    let at = wxdata::sites::site_by_id(site)?;
    let label = format!("{site} (saved offline)");
    let (lat, lon) = (f64::from(at.latitude), f64::from(at.longitude));
    let height = f64::from(at.elevation_meters);
    let local = wxdata::sites::register_local(site, &label, lat, lon, height);
    let mut all = frames();
    for (item, path) in saved {
        let there = |f: &LocalFrame| {
            f.site == local && f.sources.iter().any(|s| s.path.as_ref() == Some(&path))
        };
        if all.iter().any(there) {
            continue;
        }
        let mut source = Source::path(path);
        source.name = item.name.clone();
        source.sha256 = item.sha256.clone();
        let mut attributes = vec![("Archive file".to_string(), item.source.clone())];
        attributes.extend(item.sha256.map(|s| ("SHA-256".to_string(), s)));
        attributes.extend(item.saved.map(|t| ("Saved".to_string(), t.to_rfc3339())));
        all.push(LocalFrame {
            name: format!(
                "{site}{}_F{}",
                item.time.format("%Y%m%d_%H%M%S"),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ),
            site: local,
            time: item.time,
            sources: vec![source],
            records: vec![SourceRecord {
                format: radar_file::Format::NexradLevel2,
                file_name: item.name,
                size_bytes: item.bytes,
                source_id: site.into(),
                site_code: site.into(),
                lat,
                lon,
                height_m: height,
                time: item.time,
                end: None,
                object: "VOLUME".into(),
                sweeps: Vec::new(),
                attributes,
                missing: Vec::new(),
                notes: Vec::new(),
            }],
            position: None,
        });
    }
    Some(local)
}

/// Forget the frames read from any of `paths`, which are gone.
#[cfg(not(target_arch = "wasm32"))]
pub fn forget(paths: &[PathBuf]) {
    let gone = |s: &Source| s.path.as_ref().is_some_and(|p| paths.contains(p));
    frames().retain(|f| !f.sources.iter().any(gone));
}

/// Forget every frame of `site` (the page's Close). Panes still showing it keep what they hold.
pub fn close(site: &str) {
    frames().retain(|f| f.site != site);
}

fn held_bytes() -> usize {
    // Members of one held archive share its bytes; count them once.
    let mut seen = std::collections::HashSet::new();
    frames()
        .iter()
        .flat_map(|f| &f.sources)
        .filter_map(|s| s.bytes.as_ref())
        .filter(|b| seen.insert(Arc::as_ptr(b)))
        .map(|b| b.len())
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
        let scan = radar_file::merge(scans)?;
        Ok(match f.position {
            Some((lat, lon, h)) => radar_file::with_position(scan, lat, lon, h),
            None => scan,
        })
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

fn guarded_open_rhi(bytes: Vec<u8>, name: &str) -> anyhow::Result<radar_file::OpenedRhi> {
    match wxdata::task::guarded(|| radar_file::open_rhi(bytes, name)) {
        Ok(r) => r,
        Err(_) => anyhow::bail!("the decoder could not make sense of this file"),
    }
}

fn guarded_open_grid(bytes: Vec<u8>, name: &str) -> anyhow::Result<radar_file::OpenedGrid> {
    match wxdata::task::guarded(|| radar_file::open_grid(bytes, name)) {
        Ok(r) => r,
        Err(_) => anyhow::bail!("the decoder could not make sense of this file"),
    }
}

/// Projected grids opened this session, newest last; the oldest is dropped past
/// [`MAX_GRID_FILES`] (a grid holds every cell of every field).
static GRIDS: Mutex<Vec<(String, Arc<radar_file::OpenedGrid>)>> = Mutex::new(Vec::new());
/// Grid files kept at once.
pub const MAX_GRID_FILES: usize = 4;
static GRID_REQUEST: Mutex<Option<String>> = Mutex::new(None);

fn keep_grid(file: String, o: radar_file::OpenedGrid) {
    let mut all = GRIDS.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(f, _)| *f != file);
    all.push((file, Arc::new(o)));
    let over = all.len().saturating_sub(MAX_GRID_FILES);
    all.drain(..over);
}

/// The opened grid file called `file`.
pub fn grid(file: &str) -> Option<Arc<radar_file::OpenedGrid>> {
    GRIDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .find(|(f, _)| f == file)
        .map(|(_, o)| o.clone())
}

/// Ask the app to open `file`'s grid view.
pub fn request_grid(file: &str) {
    *GRID_REQUEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(file.to_string());
}

/// The pending grid view request, taken.
pub fn take_grid_request() -> Option<String> {
    GRID_REQUEST
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
}

/// RHI files opened this session, newest last. Bounded: the oldest is dropped past
/// [`MAX_RHI_FILES`]; each holds only its sweeps' physical values.
static RHI: Mutex<Vec<(String, Arc<radar_file::OpenedRhi>)>> = Mutex::new(Vec::new());
/// RHI files kept at once.
pub const MAX_RHI_FILES: usize = 32;
/// An RHI view the app should open on its next frame.
static RHI_REQUEST: Mutex<Option<String>> = Mutex::new(None);

fn keep_rhi(file: String, o: radar_file::OpenedRhi) {
    let mut all = RHI.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(f, _)| *f != file);
    all.push((file, Arc::new(o)));
    let over = all.len().saturating_sub(MAX_RHI_FILES);
    all.drain(..over);
}

/// The opened RHI file called `file`.
pub fn rhi(file: &str) -> Option<Arc<radar_file::OpenedRhi>> {
    RHI.lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .find(|(f, _)| f == file)
        .map(|(_, o)| o.clone())
}

/// Ask the app to open `file`'s RHI view.
pub fn request_rhi(file: &str) {
    *RHI_REQUEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(file.to_string());
}

/// The pending RHI view request, taken.
pub fn take_rhi_request() -> Option<String> {
    RHI_REQUEST.lock().unwrap_or_else(|e| e.into_inner()).take()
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
    /// No plan-position sweep, but RHI or vertically pointing sweeps: opened in the native RHI
    /// view and the time × height view.
    Rhi {
        file: String,
        sweeps: usize,
        profiles: usize,
    },
    /// A projected grid: opened in the grid view, not on the timeline.
    Grid {
        file: String,
        fields: usize,
        dims: (usize, usize, usize),
    },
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
            | Outcome::Rhi { file, .. }
            | Outcome::Grid { file, .. }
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

/// The file name a URL names: its last path segment, else its host.
pub fn url_name(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    path.rsplit('/')
        .find(|s| !s.is_empty())
        .unwrap_or(path)
        .to_string()
}

/// Download one radar file (or zip of them) over HTTP(S), refusing anything past
/// [`MAX_FILE_BYTES`] before or while it arrives.
pub async fn fetch(client: &reqwest::Client, url: &str) -> anyhow::Result<Source> {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        anyhow::bail!("only http:// and https:// addresses can be opened");
    }
    let resp = client
        .get(url.trim())
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("download failed: {e}"))?;
    if !resp.status().is_success() {
        anyhow::bail!("the server answered {}", resp.status());
    }
    if resp.content_length().is_some_and(|n| n > MAX_FILE_BYTES) {
        anyhow::bail!(
            "{} MB is larger than any radar volume this opens ({} MB)",
            resp.content_length().unwrap_or(0) / (1024 * 1024),
            MAX_FILE_BYTES / (1024 * 1024)
        );
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| anyhow::anyhow!("download cut off: {e}"))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        anyhow::bail!("the download is larger than any radar volume this opens");
    }
    Ok(Source::bytes(url_name(url), bytes.to_vec()))
}

/// Download `url` and import it; a failed download is reported on the job like a bad file.
pub fn start_url(
    url: String,
    client: reqwest::Client,
    spawner: &crate::rt::Spawner,
    ctx: egui::Context,
) {
    if let Some(j) = job() {
        j.cancel.store(true, Ordering::Relaxed);
    }
    let job = Arc::new(Job {
        total: 1,
        ..Default::default()
    });
    *job.current.lock().unwrap_or_else(|e| e.into_inner()) = format!("Downloading {url}");
    *JOB.lock().unwrap_or_else(|e| e.into_inner()) = Some(job.clone());
    let sp = spawner.clone();
    spawner.spawn(async move {
        let got = fetch(&client, &url).await;
        if job.cancel.load(Ordering::Relaxed) {
            job.outcomes
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Outcome::NotRead { file: url });
        } else {
            match got {
                Ok(src) => {
                    start(vec![src], &sp, ctx.clone());
                    return;
                }
                Err(e) => {
                    job.outcomes
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(Outcome::Failed {
                            file: url,
                            reason: e.to_string(),
                        })
                }
            }
        }
        job.done.store(1, Ordering::Relaxed);
        job.finished.store(true, Ordering::Release);
        ctx.request_repaint();
    });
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

/// DORADE writes one sweep per file. Files named as one radar's sweeps of one volume
/// (`swp.<time>.<radar>.<ms>.<angle>_<mode>_v<N>`, same folder) become one source whose parts
/// are read end to end in time order, which the reader takes as a multi-sweep volume.
fn join_sweep_files(sources: Vec<Source>) -> Vec<Source> {
    type Key = (String, String, String);
    let mut out = Vec::new();
    let mut groups: Vec<(Key, Vec<(wxdata::dorade::SweepFileName, Source)>)> = Vec::new();
    for s in sources {
        let parsed = (s.parts.is_empty())
            .then(|| wxdata::dorade::sweep_file_name(&s.name))
            .flatten()
            .and_then(|n| n.volume.clone().map(|v| (n, v)));
        let Some((n, vol)) = parsed else {
            out.push(s);
            continue;
        };
        let dir = match (&s.path, &s.member) {
            (Some(p), None) => p
                .parent()
                .map(|d| d.display().to_string())
                .unwrap_or_default(),
            (_, Some(m)) => m
                .rsplit_once('/')
                .map(|d| d.0.to_string())
                .unwrap_or_default(),
            _ => String::new(),
        };
        let key = (dir, n.radar.clone(), vol);
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push((n, s)),
            None => groups.push((key, vec![(n, s)])),
        }
    }
    for ((_, radar, vol), mut files) in groups {
        if files.len() == 1 {
            out.extend(files.into_iter().map(|f| f.1));
            continue;
        }
        files.sort_by(|a, b| a.0.time.cmp(&b.0.time));
        let n = files.len();
        out.push(Source {
            name: format!("{radar} {vol} ({n} DORADE sweep files)"),
            path: None,
            bytes: None,
            member: None,
            sha256: None,
            joined: vec![format!(
                "joined from {n} DORADE sweep files of {radar} volume {vol}, in the time order \
                 their names give: {}",
                files
                    .iter()
                    .map(|f| f.1.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )],
            parts: files.into_iter().map(|f| f.1).collect(),
            join: None,
        });
    }
    out
}

/// Run an import to completion on this thread. Public for tests and the headless harness.
pub fn run(job: &Job, sources: Vec<Source>, repaint: &dyn Fn()) {
    let mut state = Run::default();
    let given = sources.len();
    let sources = state.join_chunks(sources);
    // A volume's chunks count as read once joined, so progress still ends at the total.
    job.done
        .fetch_add(given.saturating_sub(sources.len()), Ordering::Relaxed);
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

/// A volume of real-time chunks: the folder they came from and the volume's start.
type ChunkVolume = (String, String);

#[derive(Default)]
struct Run {
    opened: Vec<(Source, SourceRecord)>,
    rhi: Vec<(String, radar_file::OpenedRhi)>,
    grids: Vec<(String, radar_file::OpenedGrid)>,
    failed: Vec<(String, String)>,
    not_read: Vec<String>,
    held: usize,
}

/// Whether a source is a zip archive (to be opened member by member), reading only its head.
/// The archive forms an import opens member by member, told apart by content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Archive {
    Zip,
    Tar,
    TarGz,
}

fn archive_kind(head: &[u8]) -> Option<Archive> {
    if wxdata::zip::is_zip(head) {
        Some(Archive::Zip)
    } else if wxdata::tar::is_tar(head) {
        Some(Archive::Tar)
    } else if wxdata::tar::is_tar_gz(head) {
        Some(Archive::TarGz)
    } else {
        None
    }
}

/// Every member of an archive as `(name, is a directory)`, in archive order.
fn archive_members(container: &[u8]) -> anyhow::Result<Vec<(String, bool)>> {
    let head = &container[..container.len().min(4096)];
    match archive_kind(head) {
        Some(Archive::Zip) => Ok(wxdata::zip::entries(container)?
            .into_iter()
            .map(|e| {
                let dir = e.is_dir();
                (e.name, dir)
            })
            .collect()),
        Some(Archive::Tar) => Ok(wxdata::tar::entries(container)?
            .into_iter()
            .map(|e| (e.name, false))
            .collect()),
        Some(Archive::TarGz) => Ok(wxdata::tar::entries(&wxdata::tar::gunzip(
            container,
            MAX_FILE_BYTES,
        )?)?
        .into_iter()
        .map(|e| (e.name, false))
        .collect()),
        None => anyhow::bail!("not a zip or tar archive"),
    }
}

/// One member's bytes, capped like a file. A `.tar.gz` is inflated again for each member, so
/// nothing but the archive itself is held.
fn archive_member(container: &[u8], member: &str) -> anyhow::Result<Vec<u8>> {
    let gone = || anyhow::anyhow!("{member} is no longer in the archive");
    let head = &container[..container.len().min(4096)];
    match archive_kind(head) {
        Some(Archive::Zip) => {
            let e = wxdata::zip::entries(container)?
                .into_iter()
                .find(|e| e.name == member)
                .ok_or_else(gone)?;
            wxdata::zip::read(container, &e, MAX_FILE_BYTES)
        }
        Some(kind) => {
            let inflated;
            let tar = if kind == Archive::TarGz {
                inflated = wxdata::tar::gunzip(container, MAX_FILE_BYTES)?;
                inflated.as_slice()
            } else {
                container
            };
            let e = wxdata::tar::entries(tar)?
                .into_iter()
                .find(|e| e.name == member)
                .ok_or_else(gone)?;
            wxdata::tar::read(tar, &e, MAX_FILE_BYTES)
        }
        None => anyhow::bail!("not a zip or tar archive"),
    }
}

fn is_archive(s: &Source) -> bool {
    if s.member.is_some() {
        return false;
    }
    if let Some(b) = &s.bytes {
        return archive_kind(&b[..b.len().min(4096)]).is_some();
    }
    let mut head = Vec::with_capacity(4096);
    s.path
        .as_ref()
        .and_then(|p| std::fs::File::open(p).ok())
        .and_then(|f| std::io::Read::read_to_end(&mut std::io::Read::take(f, 4096), &mut head).ok())
        .is_some_and(|_| archive_kind(&head).is_some())
}

impl Run {
    /// Gather NEXRAD real-time chunk files (`YYYYMMDD-HHMMSS-NNN-S|I|E`, as the Unidata chunks
    /// bucket names them) into one source per volume: same folder (or archive folder), same
    /// volume start. A volume whose chunks cannot be joined is reported once, with the reason;
    /// every other source passes through unchanged and in order.
    fn join_chunks(&mut self, sources: Vec<Source>) -> Vec<Source> {
        let mut out = Vec::new();
        let mut volumes: Vec<(ChunkVolume, Vec<(radar_file::ChunkName, Source)>)> = Vec::new();
        for s in sources {
            let Some(c) = radar_file::chunk_name(&s.name) else {
                out.push(s);
                continue;
            };
            let dir = match (&s.path, &s.member) {
                (Some(p), None) => p
                    .parent()
                    .map(|d| d.display().to_string())
                    .unwrap_or_default(),
                _ => s.name[..s.name.len() - 21].to_string(),
            };
            let key = (dir, c.volume.clone());
            match volumes.iter_mut().find(|v| v.0 == key) {
                Some(v) => v.1.push((c, s)),
                None => volumes.push((key, vec![(c, s)])),
            }
        }
        for ((dir, volume), chunks) in volumes {
            let shown = if dir.is_empty() {
                volume.clone()
            } else {
                format!("{}/{volume}", dir.trim_end_matches(['/', '\\']))
            };
            let heads: anyhow::Result<Vec<Vec<u8>>> =
                chunks.iter().map(|(_, s)| s.head()).collect();
            let planned = heads.and_then(|heads| {
                let parts: Vec<(radar_file::ChunkName, &[u8])> = chunks
                    .iter()
                    .zip(&heads)
                    .map(|((c, _), h)| (c.clone(), h.as_slice()))
                    .collect();
                radar_file::plan_chunks(&parts)
            });
            match planned {
                Ok((order, join)) => {
                    let mut by_place: Vec<Option<Source>> =
                        chunks.into_iter().map(|(_, s)| Some(s)).collect();
                    let parts = order
                        .into_iter()
                        .filter_map(|i| by_place[i].take())
                        .collect();
                    out.push(Source {
                        name: format!("{shown} ({} chunks)", join.count),
                        path: None,
                        bytes: None,
                        member: None,
                        parts,
                        join: Some(join),
                        sha256: None,
                        joined: Vec::new(),
                    });
                }
                Err(e) => self
                    .failed
                    .push((format!("{shown} ({} chunks)", chunks.len()), e.to_string())),
            }
        }
        join_sweep_files(out)
    }

    fn one(&mut self, job: &Job, s: Source) {
        *job.current.lock().unwrap_or_else(|e| e.into_inner()) = s.name.clone();
        if is_archive(&s) {
            self.archive(job, s);
        } else {
            self.open(s);
        }
        job.done.fetch_add(1, Ordering::Relaxed);
    }

    /// Open every file of a zip, tar or `.tar.gz` archive, each named `archive.zip/member`. The archive's index is
    /// read once; each member is inflated when opened (capped like a file) and again when shown,
    /// so no member is held. Directories, hidden files and macOS resource forks are skipped.
    fn archive(&mut self, job: &Job, s: Source) {
        let listed = s
            .read_container()
            .and_then(|z| Ok((archive_members(&z)?, z.len())));
        let (entries, size) = match listed {
            Ok(v) => v,
            Err(e) => {
                self.failed.push((s.name.clone(), format!("archive: {e}")));
                return;
            }
        };
        if s.bytes.is_some() {
            if self.held + held_bytes() + size > MAX_HELD_BYTES {
                self.failed.push((
                    s.name.clone(),
                    format!(
                        "over the {} MB this keeps in memory for files without a path",
                        MAX_HELD_BYTES / (1024 * 1024)
                    ),
                ));
                return;
            }
            self.held += size;
        }
        let files: Vec<String> = entries
            .into_iter()
            .filter(|(_, dir)| !dir)
            .map(|(name, _)| name)
            .filter(|name| {
                let leaf = name.rsplit('/').next().unwrap_or_default();
                !leaf.starts_with('.') && !name.starts_with("__MACOSX/")
            })
            .collect();
        if files
            .iter()
            .any(|name| name.to_ascii_lowercase().ends_with(".shp"))
        {
            self.failed.push((
                s.name.clone(),
                "a zipped shapefile, not radar volumes: open it with Import GIS file".into(),
            ));
            return;
        }
        if files.is_empty() {
            self.failed
                .push((s.name.clone(), "the archive holds no files".into()));
            return;
        }
        let members: Vec<Source> = files
            .into_iter()
            .map(|name| Source {
                name: format!("{}/{name}", s.name),
                member: Some(name),
                ..s.clone()
            })
            .collect();
        for m in self.join_chunks(members) {
            if job.cancel.load(Ordering::Relaxed) {
                self.not_read.push(m.name.clone());
                continue;
            }
            *job.current.lock().unwrap_or_else(|e| e.into_inner()) = m.name.clone();
            self.open(m);
        }
    }

    fn open(&mut self, s: Source) {
        let n = self.opened.len() + self.failed.len();
        if n >= MAX_FILES {
            self.failed.push((
                s.name.clone(),
                format!("past the {MAX_FILES}-file limit of one import"),
            ));
        } else if s.held() > 0 && self.held + held_bytes() + s.held() > MAX_HELD_BYTES {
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
                Ok(mut o) => {
                    self.held += s.held();
                    if let Some(j) = &s.join {
                        o.record.notes.extend(j.notes());
                    }
                    o.record.notes.extend(s.joined.iter().cloned());
                    self.opened.push((s, o.record));
                }
                Err(e)
                    if e.to_string()
                        .contains(wxdata::polar_build::NO_PLAN_POSITION) =>
                {
                    // No plan view, but perhaps RHI sweeps: those have a view of their own.
                    match s.read().and_then(|b| guarded_open_rhi(b, &s.name)) {
                        Ok(o) => self.rhi.push((s.name.clone(), o)),
                        Err(_) => self.failed.push((s.name.clone(), e.to_string())),
                    }
                }
                Err(e) if e.to_string().contains(radar_file::IS_GRID) => {
                    match s.read().and_then(|b| guarded_open_grid(b, &s.name)) {
                        Ok(o) => self.grids.push((s.name.clone(), o)),
                        Err(g) => self.failed.push((s.name.clone(), g.to_string())),
                    }
                }
                Err(e) => self.failed.push((s.name.clone(), e.to_string())),
            }
        }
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
                position: None,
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
        let first_rhi = self.rhi.first().map(|(f, _)| f.clone());
        for (file, o) in self.rhi {
            outcomes.push(Outcome::Rhi {
                file: file.clone(),
                sweeps: o.sweeps.len(),
                profiles: o.profiles.len(),
            });
            keep_rhi(file, o);
        }
        let first_grid = self.grids.first().map(|(f, _)| f.clone());
        for (file, o) in self.grids {
            outcomes.push(Outcome::Grid {
                file: file.clone(),
                fields: o.grid.fields.len(),
                dims: o.grid.dims(),
            });
            keep_grid(file, o);
        }
        // An import of RHI or grid files only opens the first one's view straight away.
        if counts.is_empty() {
            if let Some(f) = first_rhi {
                request_rhi(&f);
            }
            if let Some(f) = first_grid {
                request_grid(&f);
            }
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
    if f.sources.iter().all(|s| s.sha256.is_some()) {
        return None; // a saved case: the archive's own scan, said on its bar
    }
    let r = f.records.first()?;
    let files = match f.records.len() {
        1 => r.file_name.clone(),
        n => format!("{} + {} more", r.file_name, n - 1),
    };
    let moved = match f.position {
        Some((lat, lon, _)) => format!(
            "\nPosition set by hand: {lat:.4}, {lon:.4} (file: {:.4}, {:.4})",
            r.lat, r.lon
        ),
        None => String::new(),
    };
    Some(format!(
        // Two lines: a pane narrower than one long line would clip the file name.
        "Source: {files}\n{} · {} · {}{moved}",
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
                    "position_used": match f.position {
                        Some((lat, lon, h)) => serde_json::json!({
                            "lat": lat, "lon": lon, "height_m_msl": h, "set_by": "hand",
                        }),
                        None => serde_json::json!("as recorded"),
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
    fn level_iii_files_import_in_time_order_and_a_storm_product_is_refused() {
        // Two real KTLX products months apart, given newest first, and a storm-tracking product.
        let src = sources(&[
            "nexrad-level3/tests/data/n0c_tlx.l3",
            "nexrad-level3/tests/data/nst_tlx.l3",
            "nexrad-level3/tests/data/n0g_tlx.l3",
        ]);
        let job = Job {
            total: src.len(),
            ..Default::default()
        };
        run(&job, src, &|| {});
        let out = job.outcomes();
        assert_eq!(out.len(), 3, "{out:#?}");
        let failed: Vec<(&str, &str)> = out
            .iter()
            .filter_map(|o| match o {
                Outcome::Failed { file, reason } => Some((file.as_str(), reason.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(failed.len(), 1, "{out:#?}");
        assert_eq!(failed[0].0, "nst_tlx.l3");
        assert!(failed[0].1.contains("storm-attribute"), "{}", failed[0].1);
        let site = out
            .iter()
            .find_map(|o| match o {
                Outcome::Opened { site, .. } => Some(*site),
                _ => None,
            })
            .expect("opened");
        assert!(site.starts_with("KTLX"), "{site}");
        // The frame registry is process-wide and other tests import KTLX files too: count
        // only this import's Level III frames.
        let ids: Vec<_> = identifiers(site)
            .into_iter()
            .filter(|i| stamp(i.name()).is_some_and(|s| s.contains("NEXRAD Level III")))
            .collect();
        assert_eq!(ids.len(), 2, "one frame per product");
        let t: Vec<_> = ids.iter().map(|i| i.date_time().unwrap()).collect();
        assert!(t[0] < t[1], "observation-time order: {t:?}");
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
    fn dorade_sweep_files_of_one_volume_join_in_time_order() {
        let f = |n: &str| Source::bytes(n.into(), vec![0; 4]);
        let out = join_sweep_files(vec![
            f("swp.1261210020412.SPOL.0.1.5_SUR_v41"),
            f("swp.1261210020300.SPOL.0.0.5_SUR_v41"),
            f("swp.1261210020300.SPOL.0.0.5_SUR_v42"),
            f("KTLX20261210_020300_V06"),
        ]);
        assert_eq!(out.len(), 3);
        let j = out.iter().find(|s| !s.parts.is_empty()).unwrap();
        assert_eq!(j.name, "SPOL v41 (2 DORADE sweep files)");
        assert_eq!(j.parts[0].name, "swp.1261210020300.SPOL.0.0.5_SUR_v41");
        assert!(j.joined[0].contains("2 DORADE sweep files"));
        assert_eq!(j.read().unwrap().len(), 8);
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
                Outcome::Rhi { file, sweeps, .. } => {
                    assert!(file.contains("rhi"), "{file}");
                    assert!(*sweeps >= 1);
                    let o = rhi(file).expect("kept for the view");
                    assert_eq!(o.sweeps.len(), *sweeps);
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

    /// A ustar archive of `(name, bytes)` files.
    fn tar(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, b) in files {
            let mut h = [0u8; 512];
            h[..name.len()].copy_from_slice(name.as_bytes());
            h[100..108].copy_from_slice(b"0000644\0");
            h[124..136].copy_from_slice(format!("{:011o}\0", b.len()).as_bytes());
            h[136..148].copy_from_slice(b"00000000000\0");
            h[156] = b'0';
            h[257..263].copy_from_slice(b"ustar\0");
            h[263..265].copy_from_slice(b"00");
            h[148..156].copy_from_slice(b"        ");
            let sum: u32 = h.iter().map(|&c| u32::from(c)).sum();
            h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
            out.extend(h);
            out.extend(b);
            out.resize(out.len().next_multiple_of(512), 0);
        }
        out.extend([0u8; 1024]);
        out
    }

    #[test]
    fn tar_and_tar_gz_archives_open_member_by_member() {
        use std::io::Write;
        let read = |p: &str| std::fs::read(fixture(p)).unwrap();
        let t = tar(&[
            (
                "vols/uf.uf",
                read("wxdata/tests/data/pyart/example_uf_ppi.uf"),
            ),
            ("vols/notes.txt", b"not radar".to_vec()),
        ]);
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&t).unwrap();
        let tgz = z.finish().unwrap();
        let src = vec![
            Source::bytes("vols.tar".into(), t),
            Source::bytes("vols.tar.gz".into(), tgz),
        ];
        let job = Job {
            total: src.len(),
            ..Default::default()
        };
        run(&job, src, &|| {});
        let out = job.outcomes();
        assert!(
            out.iter().any(|o| matches!(o,
                Outcome::Opened { file, .. } if file == "vols.tar/vols/uf.uf")),
            "{out:#?}"
        );
        assert!(out.iter().any(|o| matches!(o,
            Outcome::Failed { file, reason } if file == "vols.tar/vols/notes.txt"
                && reason.contains("not a radar file"))));
        // The gzipped copy is the same volume, read through its own inflation.
        assert!(
            out.iter().any(|o| matches!(o,
            Outcome::Duplicate { file, .. } if file == "vols.tar.gz/vols/uf.uf")),
            "{out:#?}"
        );
        let opened = out.iter().find_map(|o| match o {
            Outcome::Opened { frame, .. } => Some(frame.clone()),
            _ => None,
        });
        assert!(!decode(&opened.unwrap())
            .unwrap()
            .unwrap()
            .sweeps()
            .is_empty());
    }

    #[test]
    fn a_zip_of_volumes_opens_member_by_member_without_holding_them() {
        let read = |p: &str| std::fs::read(fixture(p)).unwrap();
        let zip = crate::zipwrite::zip(
            &[
                ("vols/".into(), Vec::new()),
                (
                    "vols/uf.uf".into(),
                    read("wxdata/tests/data/pyart/example_uf_ppi.uf"),
                ),
                (
                    "vols/sig.sigmet".into(),
                    read("wxdata/tests/data/pyart/example_sigmet_ppi.sigmet"),
                ),
                ("vols/readme.txt".into(), b"not radar".to_vec()),
                ("__MACOSX/vols/._uf.uf".into(), b"resource fork".to_vec()),
            ],
            chrono::Utc::now(),
        );
        let dir = std::env::temp_dir().join(format!("hookecho-zip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("volumes.zip");
        std::fs::write(&path, &zip).unwrap();
        let shp = crate::zipwrite::zip(&[("roads.shp".into(), vec![0; 8])], chrono::Utc::now());
        // One archive on disk, one held (as a browser pick is), and a zipped shapefile.
        let src = vec![
            Source::path(path),
            Source::bytes("held.zip".into(), zip.clone()),
            Source::bytes("roads.zip".into(), shp),
        ];
        let job = Job {
            total: src.len(),
            ..Default::default()
        };
        run(&job, src, &|| {});
        assert_eq!(job.done.load(Ordering::Relaxed), 3, "one step per archive");
        let out = job.outcomes();
        let files: Vec<&str> = out.iter().map(|o| o.file()).collect();
        assert!(files.contains(&"volumes.zip/vols/uf.uf"), "{files:?}");
        assert!(!files.iter().any(|f| f.contains("__MACOSX")), "{files:?}");
        let opened: Vec<&Outcome> = out
            .iter()
            .filter(
                |o| matches!(o, Outcome::Opened { file, .. } if file.starts_with("volumes.zip/")),
            )
            .collect();
        assert_eq!(opened.len(), 2, "{out:#?}");
        assert!(out.iter().any(|o| matches!(o,
            Outcome::Failed { file, reason } if file == "volumes.zip/vols/readme.txt"
                && reason.contains("not a radar file"))));
        // The held copy is the same volumes again.
        assert!(out.iter().any(
            |o| matches!(o, Outcome::Duplicate { file, .. } if file.starts_with("held.zip/"))
        ));
        assert!(out.iter().any(|o| matches!(o,
            Outcome::Failed { file, reason } if file == "roads.zip" && reason.contains("shapefile"))));
        // A member is decoded again from the archive when shown.
        if let Some(Outcome::Opened { frame, .. }) = opened.first() {
            assert!(!decode(frame).unwrap().unwrap().sweeps().is_empty());
        }
    }

    #[test]
    fn a_url_names_its_file_and_only_web_addresses_are_fetched() {
        assert_eq!(
            url_name("https://x.org/a/b/KTLX20130520_200356_V06.gz?sig=1"),
            "KTLX20130520_200356_V06.gz"
        );
        assert_eq!(url_name("https://x.org/dir/"), "dir");
        assert_eq!(url_name("https://x.org"), "x.org");
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let e = rt
            .block_on(fetch(&reqwest::Client::new(), "file:///etc/passwd"))
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("http"), "{e}");
    }

    #[test]
    fn a_volume_downloaded_from_a_url_imports_and_an_error_status_is_reported() {
        use std::io::{Read as _, Write as _};
        let body =
            std::fs::read(fixture("wxdata/tests/data/pyart/example_sigmet_ppi.sigmet")).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for conn in listener.incoming().take(2) {
                let mut c = conn.unwrap();
                let mut req = [0u8; 2048];
                let n = c.read(&mut req).unwrap();
                let req = String::from_utf8_lossy(&req[..n]).to_string();
                if req.starts_with("GET /vol/xsapr.sigmet") {
                    write!(
                        c,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .unwrap();
                    c.write_all(&body).unwrap();
                } else {
                    c.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .unwrap();
                }
            }
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let src = rt
            .block_on(fetch(
                &client,
                &format!("http://127.0.0.1:{port}/vol/xsapr.sigmet?x=1"),
            ))
            .unwrap();
        assert_eq!(src.name, "xsapr.sigmet");
        let job = Job {
            total: 1,
            ..Default::default()
        };
        run(&job, vec![src], &|| {});
        assert!(
            matches!(&job.outcomes()[0], Outcome::Opened { file, .. } if file == "xsapr.sigmet"),
            "{:?}",
            job.outcomes()
        );
        let e = rt
            .block_on(fetch(
                &client,
                &format!("http://127.0.0.1:{port}/missing.uf"),
            ))
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("404"), "{e}");
    }

    #[test]
    fn a_position_set_by_hand_moves_the_radar_and_keeps_the_files_on_record() {
        let src = sources(&["wxdata/tests/data/pyart/example_uf_ppi.uf"]);
        let job = Job {
            total: 1,
            ..Default::default()
        };
        run(&job, src, &|| {});
        let Outcome::Opened { site, frame, .. } = job.outcomes()[0].clone() else {
            panic!("{:?}", job.outcomes())
        };
        let moved = set_position(site, Some((36.6, -97.4, 320.0))).unwrap();
        assert_ne!(
            moved, site,
            "a new radar id, so nothing keeps the old position"
        );
        assert!(identifiers(site).is_empty());
        let ids = identifiers(moved);
        assert_eq!(ids.len(), 1);
        assert_ne!(
            ids[0].name(),
            frame,
            "a new frame name, so no cache serves the old decode"
        );
        let scan = decode(ids[0].name()).unwrap().unwrap();
        let s = scan.site().unwrap();
        assert!((s.latitude() - 36.6).abs() < 1e-4 && (s.longitude() + 97.4).abs() < 1e-4);
        assert!(stamp(ids[0].name()).unwrap().contains("set by hand"));
        let p = provenance(ids[0].name()).unwrap();
        assert_eq!(p[0]["position_used"]["set_by"], "hand");
        assert!((p[0]["position_as_recorded"]["lat"].as_f64().unwrap() - 36.49).abs() < 0.01);
        // Back to the file's own.
        let back = set_position(moved, None).unwrap();
        let scan = decode(identifiers(back)[0].name()).unwrap().unwrap();
        assert!((scan.site().unwrap().latitude() - 36.49).abs() < 0.01);
        assert!(
            set_position(back, Some((95.0, 0.0, 0.0))).is_none(),
            "not a place"
        );
    }

    /// Real KTLX real-time chunks (volume 370, 2026-12-08 02:03:20Z: the start chunk and
    /// 049–055) open as one volume, from a folder or as dropped content in any order; without
    /// the start chunk they are one clear failure, not eight.
    #[test]
    fn real_time_chunks_open_as_one_volume_with_their_gaps_noted() {
        let dir = fixture("wxdata/tests/data/chunks/KTLX-370");
        let src = folder(&dir);
        assert_eq!(src.len(), 8);
        let job = Job {
            total: src.len(),
            ..Default::default()
        };
        run(&job, src.clone(), &|| {});
        assert_eq!(job.done.load(Ordering::Relaxed), 8);
        let out = job.outcomes();
        assert_eq!(out.len(), 1, "{out:#?}");
        let Outcome::Opened { file, frame, .. } = &out[0] else {
            panic!("{out:#?}")
        };
        assert!(
            file.ends_with("KTLX-370/20261208-020320 (8 chunks)"),
            "{file}"
        );
        let f = super::frame(frame).unwrap();
        assert_eq!(
            f.time.format("%Y%m%d-%H%M%S").to_string(),
            "20261208-020320"
        );
        let notes = &f.records[0].notes;
        assert!(
            notes
                .iter()
                .any(|n| n.contains("joined from 8 NEXRAD real-time chunks (001–055)")),
            "{notes:?}"
        );
        assert!(
            notes.iter().any(|n| n.contains("chunks missing: 002–048")),
            "{notes:?}"
        );
        assert!(!decode(frame).unwrap().unwrap().sweeps().is_empty());

        // Dropped in a browser: content without paths, shuffled.
        let mut dropped: Vec<Source> = src
            .iter()
            .map(|s| {
                Source::bytes(
                    s.name.clone(),
                    std::fs::read(s.path.as_ref().unwrap()).unwrap(),
                )
            })
            .collect();
        dropped.reverse();
        dropped.swap(2, 5);
        let job = Job {
            total: dropped.len(),
            ..Default::default()
        };
        run(&job, dropped, &|| {});
        let out = job.outcomes();
        assert_eq!(out.len(), 1, "{out:#?}");
        assert!(
            matches!(&out[0], Outcome::Opened { file, .. } if file == "20261208-020320 (8 chunks)")
        );

        // No start chunk: one failure naming the volume and why.
        let job = Job {
            total: 7,
            ..Default::default()
        };
        run(&job, src[1..].to_vec(), &|| {});
        let out = job.outcomes();
        assert_eq!(out.len(), 1, "{out:#?}");
        match &out[0] {
            Outcome::Failed { file, reason } => {
                assert!(file.ends_with("20261208-020320 (7 chunks)"), "{file}");
                assert!(reason.contains("no start chunk"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// A whole real volume of chunks against the archive file NOAA made of the same volume:
    /// the joined source is that file byte for byte and decodes to the same sweeps.
    /// `HOOKECHO_CHUNKS_DIR` holds the chunks, `HOOKECHO_CHUNKS_ARCHIVE` the `_V06` file.
    #[test]
    #[ignore = "needs a full chunk volume and its archive file (HOOKECHO_CHUNKS_DIR, HOOKECHO_CHUNKS_ARCHIVE)"]
    fn a_whole_chunk_volume_is_the_archive_file() {
        let (Ok(dir), Ok(archive)) = (
            std::env::var("HOOKECHO_CHUNKS_DIR"),
            std::env::var("HOOKECHO_CHUNKS_ARCHIVE"),
        ) else {
            return;
        };
        let src = folder(std::path::Path::new(&dir));
        let n = src.len();
        let job = Job {
            total: n,
            ..Default::default()
        };
        run(&job, src, &|| {});
        let out = job.outcomes();
        assert_eq!(out.len(), 1, "{out:#?}");
        let Outcome::Opened { frame, .. } = &out[0] else {
            panic!("{out:#?}")
        };
        let f = super::frame(frame).unwrap();
        let joined = f.sources[0].read().unwrap();
        let file = std::fs::read(&archive).unwrap();
        assert!(
            joined == file,
            "joined {} bytes, archive {} bytes",
            joined.len(),
            file.len()
        );
        let notes = &f.records[0].notes;
        assert!(
            !notes
                .iter()
                .any(|n| n.contains("missing") || n.contains("no end chunk")),
            "{notes:?}"
        );
        let a = decode(frame).unwrap().unwrap();
        let b = radar_file::open(file, "archive").unwrap().scan;
        assert_eq!(a.sweeps().len(), b.sweeps().len());
        eprintln!(
            "{n} chunks → {} bytes, {} sweeps, identical to {archive}",
            joined.len(),
            a.sweeps().len()
        );
    }
}

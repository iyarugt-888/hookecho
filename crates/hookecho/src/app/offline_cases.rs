//! Saving an archive event to this device and playing it from there: the downloads and the other
//! long jobs of [`crate::offline_case`], and what the Event Library asks of them.
//!
//! A download can be paused, called off or cut by the app closing at any point: each file counts
//! once it is whole and in place, and going on takes up what is missing.

use super::*;
use crate::archive_events::Event;
use crate::offline_case::{self as store, Item, Kind, Progress, Refused, SavedCase};
use futures_util::future::{AbortHandle, Abortable};
use futures_util::StreamExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// Files of one case downloaded at once.
const AT_ONCE: usize = 2;
/// A download that brings nothing for this long has failed.
const STALL: Duration = Duration::from_secs(30);
/// Waits before asking again for a file that failed.
const AGAIN: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(6)];
/// This many files in a row failing means there is no connection, and the rest can wait.
const GIVE_UP: u32 = 3;

/// What the Event Library asks for.
#[derive(Clone)]
pub enum Action {
    Save(Box<SavedCase>),
    Play(String),
    /// Stop the download, keeping what has come.
    Pause(String),
    /// Go on with it, or try again what failed.
    Resume(String),
    Remove(String),
    Export(String),
    Check(String),
    /// Pick a case file to open.
    Import,
    /// Stop a job that is not a download.
    Stop(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Work {
    Download,
    Export,
    Import,
    Check,
}

/// One job under way.
pub(crate) struct Job {
    pub id: String,
    pub work: Work,
    pub progress: Arc<Progress>,
    abort: Option<AbortHandle>,
}

enum Done {
    Download(String, Option<String>),
    Export(String, PathBuf, Result<u64, String>),
    Import(Result<store::Imported, String>),
    Check(String, Result<usize, String>),
}

pub(crate) struct Desk {
    pub jobs: Vec<Job>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Default for Desk {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            jobs: Vec::new(),
            tx,
            rx,
        }
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        for j in &self.jobs {
            j.stop();
        }
    }
}

impl Job {
    fn stop(&self) {
        self.progress.stop.store(true, Ordering::Relaxed);
        if let Some(a) = &self.abort {
            a.abort();
        }
    }
}

impl Desk {
    pub fn job(&self, id: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    fn end(&mut self, id: &str) {
        self.jobs.retain(|j| j.id != id);
    }

    fn begin(&mut self, id: &str, work: Work, abort: Option<AbortHandle>) -> Arc<Progress> {
        let progress = Arc::new(Progress::default());
        self.jobs.push(Job {
            id: id.into(),
            work,
            progress: progress.clone(),
            abort,
        });
        progress
    }
}

/// The saved case `e` asks for, on local radars. Its files are put on their timelines; nothing of
/// it is read or fetched yet.
pub(crate) fn on_files(e: Event) -> Result<(Event, Option<wxdata::level2::Moment>), String> {
    let id = e.offline.clone().unwrap_or_default();
    let got = store::with(|l| {
        let c = l.case(&id)?;
        let of = |site: &str| {
            let here = |i: &&Item| i.site() == Some(site) && i.sha256.is_some();
            let mine = c.items.iter().filter(here).cloned();
            let files = mine.map(|i| {
                let path = l.object(i.sha256.as_deref().unwrap_or_default());
                (i, path)
            });
            files.collect::<Vec<_>>()
        };
        let sites: Vec<_> = c.sites().into_iter().map(|s| (of(&s), s)).collect();
        Some((c.event.clone(), c.moment, sites))
    });
    let gone = "That saved case is not on this device any more.";
    let (saved, moment, sites) = got.flatten().ok_or(gone)?;
    if sites.iter().all(|s| s.0.is_empty()) {
        return Err("None of its scans are saved yet.".into());
    }
    let local = sites
        .into_iter()
        .map(|(files, site)| crate::open_volume::add_saved(&site, files).map(String::from));
    let mut local = local.collect::<Option<Vec<_>>>().ok_or(gone)?.into_iter();
    let e = Event {
        site: local.next().ok_or(gone)?,
        partner: local.next(),
        offline: Some(id),
        at: e.at,
        tolerance_min: e.tolerance_min,
        ..saved
    };
    Ok((e, moment))
}

/// Why a file did not come.
enum Miss {
    /// The archive says it has no such file.
    Absent,
    /// No answer, or not this one. Another try may do.
    Net(String),
    /// Trying the others is no use either.
    Stop(String),
}

async fn download(http: &reqwest::Client, item: &Item, p: &Progress) -> Result<Vec<u8>, Miss> {
    if item.kind == Kind::Radar {
        // One that was watched already is likely still in the cache.
        let file = crate::paths::cache_dir().map(|d| d.join("volumes").join(&item.name));
        let read = file.and_then(|f| std::fs::read(f).ok());
        if let Some(b) = read.filter(|b| item.bytes > 0 && b.len() as u64 == item.bytes) {
            p.done.fetch_add(b.len() as u64, Ordering::Relaxed);
            return Ok(b);
        }
    }
    let net = |e: reqwest::Error| {
        log::debug!("offline {}: {e}", item.name);
        Miss::Net("no answer".into())
    };
    let slow = |_| Miss::Net("no answer".into());
    let ask = http.get(wxdata::net::fetch_url(&item.source));
    let ask = ask.header("User-Agent", wxdata::alerts::USER_AGENT).send();
    let mut answer = wxdata::task::timeout(STALL, ask)
        .await
        .map_err(slow)?
        .map_err(net)?;
    match answer.status().as_u16() {
        200 => {}
        404 if item.kind == Kind::Radar => return Err(Miss::Absent),
        n => return Err(Miss::Net(format!("the server answered {n}"))),
    }
    let most = if item.bytes > 0 { item.bytes } else { 1 << 25 };
    let mut out = Vec::with_capacity(item.bytes.min(1 << 25) as usize);
    let undo = |n: usize| p.done.fetch_sub(n as u64, Ordering::Relaxed);
    loop {
        let more = wxdata::task::timeout(STALL, answer.chunk()).await;
        match more.map_err(slow).and_then(|m| m.map_err(net)) {
            Ok(None) => return Ok(out),
            Ok(Some(b)) => {
                out.extend_from_slice(&b);
                p.done.fetch_add(b.len() as u64, Ordering::Relaxed);
                if out.len() as u64 > most {
                    undo(out.len());
                    return Err(Miss::Net("the answer was not the file".into()));
                }
            }
            Err(e) => {
                undo(out.len());
                return Err(e);
            }
        }
    }
}

/// Bring one item of case `id` here.
async fn bring(
    http: &reqwest::Client,
    id: &str,
    item: &Item,
    cap: u64,
    p: &Progress,
) -> Result<(), Miss> {
    let mut waits = AGAIN.iter();
    loop {
        let miss = match download(http, item, p).await {
            Err(m) => m,
            Ok(bytes) => {
                let n = bytes.len() as u64;
                let (id, name) = (id.to_string(), item.name.clone());
                let put = move || store::with(|l| l.put(&id, &name, &bytes, cap));
                match wxdata::task::blocking(put).await.ok().flatten() {
                    Some(Ok(())) => return Ok(()),
                    Some(Err(Refused::Bad(why))) => {
                        p.done.fetch_sub(n, Ordering::Relaxed);
                        Miss::Net(why)
                    }
                    Some(Err(e)) => return Err(Miss::Stop(e.to_string())),
                    None => return Err(Miss::Stop("this device has nowhere to keep it".into())),
                }
            }
        };
        match (&miss, waits.next()) {
            (Miss::Net(_), Some(d)) => wxdata::task::sleep(*d).await,
            _ => return Err(miss),
        }
    }
}

/// Bring everything `id` lacks. Says why it stopped, if it did before the end.
async fn fill(http: reqwest::Client, id: String, cap: u64, p: Arc<Progress>) -> Option<String> {
    let items = match store::with(|l| (l.pending(&id), l.case(&id).map(SavedCase::tally))) {
        Some((Ok(items), Some(t))) => {
            p.done.store(t.bytes, Ordering::Relaxed);
            p.total.store(t.all_bytes, Ordering::Relaxed);
            items
        }
        Some((Err(e), _)) => return Some(e.to_string()),
        _ => return Some("this device has nowhere to keep it".into()),
    };
    let missed = AtomicU32::new(0);
    let stop = std::sync::Mutex::new(None::<String>);
    let (http, id, p) = (&http, id.as_str(), &*p);
    let (missed, stop) = (&missed, &stop);
    let said = || stop.lock().unwrap_or_else(|e| e.into_inner()).clone();
    futures_util::stream::iter(&items)
        .for_each_concurrent(AT_ONCE, |item| async move {
            if stop.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
                return;
            }
            let halt = |why: String| {
                stop.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_or_insert(why);
            };
            match bring(http, id, item, cap, p).await {
                Ok(()) => missed.store(0, Ordering::Relaxed),
                Err(Miss::Absent) => {
                    let why = "the archive does not have it";
                    store::with(|l| l.failed(id, &item.name, why, true));
                }
                Err(Miss::Net(why)) => {
                    store::with(|l| l.failed(id, &item.name, &why, false));
                    if missed.fetch_add(1, Ordering::Relaxed) + 1 >= GIVE_UP {
                        halt("There is no connection to the archive.".into());
                    }
                }
                Err(Miss::Stop(why)) => halt(why),
            }
        })
        .await;
    said()
}

impl HookEchoApp {
    /// The room for saved cases, in bytes.
    fn offline_cap(&self) -> u64 {
        u64::from(self.settings.archive.offline_gb.clamp(1, 500)) << 30
    }

    pub(crate) fn offline_action(&mut self, what: Action, ctx: &egui::Context) {
        match what {
            Action::Save(case) => {
                let (id, name) = (case.id.clone(), case.event.name.clone());
                match store::with(|l| l.add(*case)) {
                    Some(Ok(())) => {
                        self.toast(
                            ToastKind::Info,
                            format!("Saving \u{201c}{name}\u{201d} to this device"),
                        );
                        self.offline_download(id, ctx);
                    }
                    Some(Err(e)) => self.toast(ToastKind::Error, format!("Not saved: {e}")),
                    None => self.toast(ToastKind::Error, "This device has nowhere to keep it"),
                }
            }
            Action::Play(id) => {
                let event = store::with(|l| l.case(&id).map(|c| c.event.clone())).flatten();
                if let Some(e) = event {
                    let e = Event {
                        offline: Some(id),
                        ..e
                    };
                    self.close_browser();
                    self.start_replay(e, false, ctx);
                }
            }
            Action::Pause(id) | Action::Stop(id) => {
                if let Some(j) = self.archive.offline.job(&id) {
                    j.stop();
                    if j.work == Work::Download {
                        self.archive.offline.end(&id);
                    }
                }
            }
            Action::Resume(id) => self.offline_download(id, ctx),
            Action::Remove(id) => self.offline_remove(&id, ctx),
            Action::Import => self.import_case(),
            Action::Check(id) => {
                let p = self.archive.offline.begin(&id, Work::Check, None);
                let (tx, ctx) = (self.archive.offline.tx.clone(), ctx.clone());
                self.spawner.spawn_blocking(move || {
                    let got = store::verify(&id, &p);
                    let _ = tx.send(Done::Check(id, got));
                    ctx.request_repaint();
                });
            }
            Action::Export(id) => {
                let name = store::with(|l| l.case(&id).map(SavedCase::file_name)).flatten();
                let Some(name) = name else { return };
                // On Android it goes on to the share sheet, out of a folder that may share.
                #[cfg(target_os = "android")]
                let to = crate::paths::cache_dir().map(|d| {
                    let dir = d.join("case-exports");
                    let _ = std::fs::remove_dir_all(&dir);
                    let _ = std::fs::create_dir_all(&dir);
                    dir.join(name)
                });
                #[cfg(not(target_os = "android"))]
                let to = crate::dialog::save_path(&name, store::EXTENSION);
                if let Some(to) = to {
                    self.export_offline(id, to, ctx);
                }
            }
        }
    }

    pub(crate) fn export_offline(&mut self, id: String, to: PathBuf, ctx: &egui::Context) {
        let p = self.archive.offline.begin(&id, Work::Export, None);
        let (tx, ctx) = (self.archive.offline.tx.clone(), ctx.clone());
        self.spawner.spawn_blocking(move || {
            let got = store::export(&id, &to, &p);
            let _ = tx.send(Done::Export(id, to, got));
            ctx.request_repaint();
        });
    }

    fn offline_download(&mut self, id: String, ctx: &egui::Context) {
        if self.archive.offline.job(&id).is_some() {
            return;
        }
        let (abort, registration) = AbortHandle::new_pair();
        let p = self.archive.offline.begin(&id, Work::Download, Some(abort));
        let (tx, ctx) = (self.archive.offline.tx.clone(), ctx.clone());
        let (http, cap) = (self.http.clone(), self.offline_cap());
        self.spawner.spawn(async move {
            let work = fill(http, id.clone(), cap, p);
            if let Ok(stopped) = Abortable::new(work, registration).await {
                let _ = tx.send(Done::Download(id, stopped));
                ctx.request_repaint();
            }
        });
    }

    fn offline_remove(&mut self, id: &str, ctx: &egui::Context) {
        if let Some(j) = self.archive.offline.job(id) {
            j.stop();
        }
        self.archive.offline.end(id);
        if self.offline_replay() == Some(id) {
            self.end_replay(ctx);
        }
        match store::with(|l| l.remove(id)) {
            Some(Ok(files)) => crate::open_volume::forget(&files),
            Some(Err(e)) => return self.toast(ToastKind::Error, format!("Not removed: {e}")),
            None => return,
        }
        let its = |e: &Event| e.offline.as_deref() == Some(id);
        self.settings.archive.recent.retain(|e| !its(e));
        for b in &mut self.settings.bookmarks {
            if let Some(e) = b.event.as_mut().filter(|e| its(e)) {
                e.offline = None;
            }
        }
        self.settings.save();
    }

    /// Bring in the case file at `path` when it is one with its data. False when it is not, which
    /// leaves it to [`Self::open_case`].
    pub(crate) fn import_offline(&mut self, path: &Path, ctx: &egui::Context) -> bool {
        let mut head = [0u8; 512];
        let read = std::fs::File::open(path)
            .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head));
        let named = path.extension().is_some_and(|e| e == store::EXTENSION);
        if !(read.is_ok() && store::is_package(&head)) && !named {
            return false;
        }
        const ID: &str = "import";
        if self.archive.offline.job(ID).is_some() {
            self.toast(ToastKind::Info, "Another case is still being added");
            return true;
        }
        self.event_window.open = true;
        let p = self.archive.offline.begin(ID, Work::Import, None);
        let (tx, ctx) = (self.archive.offline.tx.clone(), ctx.clone());
        let (path, cap) = (path.to_path_buf(), self.offline_cap());
        self.spawner.spawn_blocking(move || {
            let got = store::import(&path, cap, &p);
            // The picker's own copy.
            if cfg!(target_os = "android") {
                let _ = std::fs::remove_file(&path);
            }
            let _ = tx.send(Done::Import(got));
            ctx.request_repaint();
        });
        true
    }

    /// Take in what the jobs have to say, once a pass.
    pub(super) fn drive_offline(&mut self, ctx: &egui::Context) {
        if !self.archive.offline.jobs.is_empty() && self.event_window.open {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        while let Ok(done) = self.archive.offline.rx.try_recv() {
            let name = |id: &str| {
                let name = store::with(|l| l.case(id).map(|c| c.event.name.clone()));
                name.flatten().unwrap_or_default()
            };
            let (kind, words) = match done {
                Done::Download(id, stopped) => {
                    self.archive.offline.end(&id);
                    let tally = store::with(|l| l.case(&id).map(SavedCase::tally)).flatten();
                    let Some(t) = tally else { continue };
                    let n = name(&id);
                    match stopped {
                        Some(why) => (ToastKind::Error, format!("{n}: {why}")),
                        None if t.whole() => (
                            ToastKind::Success,
                            format!("\u{201c}{n}\u{201d} is saved and plays with no signal"),
                        ),
                        None => (
                            ToastKind::Error,
                            format!("{n}: {} files could not be downloaded", t.failed),
                        ),
                    }
                }
                Done::Export(id, to, got) => {
                    self.archive.offline.end(&id);
                    match got {
                        Ok(bytes) => {
                            let size = crate::storage::human(bytes);
                            #[cfg(target_os = "android")]
                            if let Err(e) = crate::platform::share_file(&to) {
                                self.toast(ToastKind::Error, format!("Not shared: {e}"));
                                continue;
                            }
                            let file = to.file_name().unwrap_or_default().to_string_lossy();
                            (ToastKind::Success, format!("Exported {file}, {size}"))
                        }
                        Err(why) if why == "called off" => continue,
                        Err(why) => (ToastKind::Error, format!("Not exported: {why}")),
                    }
                }
                Done::Import(got) => {
                    self.archive.offline.end("import");
                    match got {
                        Ok(i) if i.damaged + i.missing == 0 => (ToastKind::Success, i.words()),
                        Ok(i) => (ToastKind::Error, i.words()),
                        Err(why) if why == "called off" => continue,
                        Err(why) => (ToastKind::Error, format!("Case not added: {why}")),
                    }
                }
                Done::Check(id, got) => {
                    self.archive.offline.end(&id);
                    let n = name(&id);
                    match got {
                        Ok(0) => (ToastKind::Success, format!("{n}: every file is intact")),
                        Ok(k) => (
                            ToastKind::Error,
                            format!("{n}: {k} damaged and taken out. Download again to mend it."),
                        ),
                        Err(_) => continue,
                    }
                }
            };
            self.toast(kind, words);
        }
    }
}

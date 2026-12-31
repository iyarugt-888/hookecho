//! Saving an archive event to this device and playing it from there: the downloads and the other
//! long jobs of [`crate::offline_case`], and what the Event Library asks of them.
//!
//! A download can be paused, called off or cut by the app closing at any point: each file counts
//! once it is whole and in place, and going on takes up what is missing.

use super::*;
use crate::archive_events::Event;
use crate::map_pack;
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

/// The map service asks to be told which app is saving an area.
const MAP_AGENT: &str = concat!("HookEcho/", env!("CARGO_PKG_VERSION"), " (offline map)");

/// What the Event Library asks for.
#[derive(Clone)]
pub enum Action {
    /// Keep a case, with a map if one is wanted.
    Save(Box<SavedCase>, Option<(map_pack::Area, map_pack::Shown)>),
    Play(String),
    /// Stop the download, keeping what has come.
    Pause(String),
    /// Go on with it, or try again what failed.
    Resume(String),
    Remove(String),
    /// To one file, with its map or without.
    Export(String, bool),
    Check(String),
    /// Give the case a map, or add this area to the one it has.
    AddMap(String, map_pack::Area, map_pack::Shown),
    /// What its map shows.
    ShowMap(String, map_pack::Shown),
    /// Remove the map and keep the rest.
    RemoveMap(String),
    /// Keep an area for itself.
    SaveArea(Box<map_pack::MapPack>),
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
    /// The case or area the map is drawn for, and [`store::map_rev`] when that was looked up.
    map_for: Option<(String, u64)>,
    /// [`store::map_rev`] when the saved tiles were last counted.
    tiles_at: u64,
    /// The library is being opened, off this thread.
    opening: bool,
    tx: Sender<Done>,
    rx: Receiver<Done>,
}

impl Default for Desk {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Self {
            jobs: Vec::new(),
            map_for: None,
            tiles_at: 0,
            opening: false,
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

/// `read`, if it is a radar volume to its last radial. The case keeps the hash of what it is
/// given, so a cached copy that went bad would be vouched for from then on.
async fn whole(read: Option<Vec<u8>>) -> Option<Vec<u8>> {
    use wxdata::level2::{decode_volume, scan_complete};
    let bytes = read?;
    let look = move || {
        let whole = decode_volume(bytes.clone()).is_ok_and(|s| scan_complete(&s));
        whole.then_some(bytes)
    };
    wxdata::task::blocking(look).await.ok().flatten()
}

async fn download(http: &reqwest::Client, item: &Item, p: &Progress) -> Result<Vec<u8>, Miss> {
    if item.kind == Kind::Radar {
        // One that was watched already is likely still in the cache.
        let file = crate::paths::cache_dir().map(|d| d.join("volumes").join(&item.name));
        let read = file.and_then(|f| std::fs::read(f).ok());
        let read = read.filter(|b| item.bytes > 0 && b.len() as u64 == item.bytes);
        if let Some(b) = whole(read).await {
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
    if store::is_area(&id) {
        return fill_map(&http, &id, cap, &p).await;
    }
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
    match said() {
        Some(why) => Some(why),
        None => fill_map(http, id, cap, p).await,
    }
}

/// Bring what the map of `id` lacks, as much as one download may. Says why it stopped, if it did
/// before that.
async fn fill_map(http: &reqwest::Client, id: &str, cap: u64, p: &Progress) -> Option<String> {
    use crate::vector_tiles::{fetch_tilejson, fill_template};
    use std::sync::atomic::AtomicU64;
    let mut left = match store::with(|l| l.map_pending(id))? {
        Ok(left) if left.is_empty() => return fill_relief(http, id, cap, p).await,
        Ok(left) => left,
        Err(e) => return Some(e.to_string()),
    };
    left.truncate(map_pack::PART_TILES);
    p.done.store(0, Ordering::Relaxed);
    p.total.store(map_pack::estimate(&left), Ordering::Relaxed);
    let stop = |why: String| {
        store::with(|l| l.map_stopped(id, Some(why.clone())));
        Some(why)
    };
    if let Some(why) = no_room(map_pack::estimate(&left)) {
        return stop(why);
    }
    // Asked anew: an address kept from last week may be of a map that is gone.
    let template = wxdata::task::timeout(STALL, fetch_tilejson(http, None)).await;
    let Some(template) = template.ok().flatten() else {
        return stop(NONE.into());
    };
    let build = map_pack::build_of(&template);
    let (template, build) = (&template, build.as_deref());
    let (came, missed) = (&AtomicU64::new(0), &AtomicU32::new(0));
    let halted = &std::sync::Mutex::new(None::<String>);
    let halt = &|why: String| {
        let mut h = halted.lock().unwrap_or_else(|e| e.into_inner());
        h.get_or_insert(why);
    };
    futures_util::stream::iter(&left)
        .for_each_concurrent(map_pack::AT_ONCE, |&tile| async move {
            let over = halted.lock().unwrap_or_else(|e| e.into_inner()).is_some();
            if over || came.load(Ordering::Relaxed) > store::PART_STOP {
                return;
            }
            let url = fill_template(template, tile.0, tile.1, tile.2);
            let mut waits = AGAIN.iter();
            let got = loop {
                match (map_tile(http, &url, MAP_TILE, came, p).await, waits.next()) {
                    (Err(_), Some(d)) if came.load(Ordering::Relaxed) <= store::PART_STOP => {
                        wxdata::task::sleep(*d).await
                    }
                    (got, _) => break got,
                }
            };
            let Ok(bytes) = got else {
                if missed.fetch_add(1, Ordering::Relaxed) + 1 >= GIVE_UP {
                    halt(NONE.into());
                }
                return;
            };
            missed.store(0, Ordering::Relaxed);
            let (id, build) = (id.to_string(), build.map(String::from));
            let put = move || {
                let at = (store::Part::Map, tile);
                store::with(|l| l.put_tile(&id, at, &bytes, build.as_deref(), cap))
            };
            match wxdata::task::blocking(put).await.ok().flatten() {
                Some(Ok(())) => {}
                Some(Err(e)) => halt(e.to_string()),
                None => halt("this device has nowhere to keep it".into()),
            }
        })
        .await;
    let why = halted.lock().unwrap_or_else(|e| e.into_inner()).clone();
    store::with(|l| l.map_stopped(id, why.clone()));
    let whole = store::with(|l| l.map(id).is_some_and(|m| m.missing().is_empty()));
    if why.is_none() && whole == Some(true) {
        return fill_relief(http, id, cap, p).await;
    }
    why
}

/// One download for the area `id`, with no window. Why it stopped, if it did before its end.
pub(crate) async fn save_part(id: &str) -> Option<String> {
    let cap = u64::from(crate::settings::Settings::load().archive.offline_gb) << 30;
    fill(reqwest::Client::new(), id.into(), cap, Default::default()).await
}

/// Bring the terrain the map of `id` lacks, once the map itself is here.
async fn fill_relief(http: &reqwest::Client, id: &str, cap: u64, p: &Progress) -> Option<String> {
    let mut left = store::with(|l| l.map(id).map(|m| m.missing_relief()))
        .flatten()
        .filter(|l| !l.is_empty())?;
    left.truncate(map_pack::PART_TILES);
    let need = left.len() as u64 * map_pack::RELIEF_BYTES;
    p.done.store(0, Ordering::Relaxed);
    p.total.store(need, Ordering::Relaxed);
    let came = &std::sync::atomic::AtomicU64::new(0);
    let missed = &AtomicU32::new(0);
    let halted = &std::sync::Mutex::new(no_room(need));
    let said = || halted.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let halt = &|why: String| {
        let mut h = halted.lock().unwrap_or_else(|e| e.into_inner());
        h.get_or_insert(why);
    };
    futures_util::stream::iter(&left)
        .for_each_concurrent(map_pack::AT_ONCE, |&tile| async move {
            if said().is_some() {
                return;
            }
            let url = crate::elevation::tile_url(tile);
            let mut waits = AGAIN.iter();
            let got = loop {
                match (map_tile(http, &url, HEIGHTS, came, p).await, waits.next()) {
                    (Err(_), Some(d)) => wxdata::task::sleep(*d).await,
                    (got, _) => break got,
                }
            };
            let Ok(bytes) = got else {
                if missed.fetch_add(1, Ordering::Relaxed) + 1 >= GIVE_UP {
                    halt("There is no connection to the terrain service.".into());
                }
                return;
            };
            missed.store(0, Ordering::Relaxed);
            let id = id.to_string();
            let at = (store::Part::Terrain, tile);
            let put = move || store::with(|l| l.put_tile(&id, at, &bytes, None, cap));
            match wxdata::task::blocking(put).await.ok().flatten() {
                Some(Ok(())) => {}
                Some(Err(e)) => halt(e.to_string()),
                None => halt("this device has nowhere to keep it".into()),
            }
        })
        .await;
    let why = said();
    store::with(|l| l.map_stopped(id, why.clone()));
    why
}

const NONE: &str = "There is no connection to the map service.";

/// Why `need` more bytes do not go on this device, if they do not.
fn no_room(need: u64) -> Option<String> {
    let free = store::free_space()?;
    let human = crate::storage::human;
    (free < need + store::RESERVE).then(|| {
        format!(
            "This device has {} free and about {} is needed, with some left over.",
            human(free),
            human(need)
        )
    })
}

/// A tile as it is kept, or `None` for what is not one.
type Sound = fn(Vec<u8>) -> Option<Vec<u8>>;
const MAP_TILE: Sound = map_pack::packed;
const HEIGHTS: Sound = |b| crate::elevation::decode(&b).map(|_| b);

/// Requests for areas out at once, whatever they are for and however many downloads there are.
static LINES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(map_pack::AT_ONCE);

/// One tile, as it is kept. What came of it counts, kept or not.
async fn map_tile(
    http: &reqwest::Client,
    url: &str,
    sound: Sound,
    came: &std::sync::atomic::AtomicU64,
    p: &Progress,
) -> Result<Vec<u8>, String> {
    let get = async {
        let ask = http.get(wxdata::net::fetch_url(url));
        let ask = ask.header("User-Agent", MAP_AGENT).send().await;
        let mut answer = ask.map_err(|e| e.to_string())?;
        if answer.status().as_u16() != 200 {
            return Err(format!("the server answered {}", answer.status()));
        }
        let mut out = Vec::new();
        while let Some(b) = answer.chunk().await.map_err(|e| e.to_string())? {
            out.extend_from_slice(&b);
            if out.len() as u64 > 8 * store::TILE_MAX {
                return Err("the answer was not a map tile".into());
            }
        }
        Ok(out)
    };
    let _line = LINES.acquire().await.map_err(|e| e.to_string())?;
    let raw = wxdata::task::timeout(STALL, get)
        .await
        .map_err(|_| "no answer".to_string())??;
    let bytes = wxdata::task::blocking(move || sound(raw))
        .await
        .ok()
        .flatten()
        .ok_or("the answer was not a map tile")?;
    let n = bytes.len() as u64;
    came.fetch_add(n, Ordering::Relaxed);
    p.done.fetch_add(n, Ordering::Relaxed);
    if n > store::TILE_MAX {
        return Err("the tile is too large".into());
    }
    Ok(bytes)
}

impl HookEchoApp {
    /// The room for saved cases, in bytes.
    fn offline_cap(&self) -> u64 {
        u64::from(self.settings.archive.offline_gb.clamp(1, 500)) << 30
    }

    pub(crate) fn offline_action(&mut self, what: Action, ctx: &egui::Context) {
        match what {
            Action::Save(case, map) => {
                let (id, name) = (case.id.clone(), case.event.name.clone());
                let add = |l: &mut store::Library| {
                    l.add(*case)?;
                    match map {
                        Some((area, shown)) => l.add_map(&id, area, shown),
                        None => Ok(()),
                    }
                };
                match store::with(add) {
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
                        store::with(|l| l.save_map(&id).ok());
                    }
                }
            }
            Action::Resume(id) => self.offline_download(id, ctx),
            Action::SaveArea(m) => {
                let name = m.name.clone().unwrap_or_default();
                match store::with(|l| l.add_area(*m)) {
                    Some(Ok(id)) => {
                        let words = format!("Saving the map \u{201c}{name}\u{201d}");
                        self.toast(ToastKind::Info, words);
                        self.offline_download(id, ctx);
                    }
                    Some(Err(e)) => self.toast(ToastKind::Error, format!("Not saved: {e}")),
                    None => self.toast(ToastKind::Error, "This device has nowhere to keep it"),
                }
            }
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
            Action::AddMap(id, area, shown) => match store::with(|l| l.add_map(&id, area, shown)) {
                Some(Ok(())) => self.offline_download(id, ctx),
                Some(Err(e)) => self.toast(ToastKind::Error, format!("No map added: {e}")),
                None => {}
            },
            Action::ShowMap(id, shown) => {
                store::with(|l| l.show_map(&id, shown).ok());
            }
            Action::RemoveMap(id) => {
                if let Some(j) = self
                    .archive
                    .offline
                    .job(&id)
                    .filter(|_| store::is_area(&id))
                {
                    j.stop();
                    self.archive.offline.end(&id);
                }
                if self.settings.archive.areas.used.as_ref() == Some(&id) {
                    self.settings.archive.areas.used = None;
                }
                if let Some(Err(e)) = store::with(|l| l.remove_map(&id)) {
                    self.toast(ToastKind::Error, format!("The map was not removed: {e}"));
                }
            }
            Action::Export(id, map) => {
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
                    self.export_offline(id, to, map, ctx);
                }
            }
        }
    }

    pub(crate) fn export_offline(
        &mut self,
        id: String,
        to: PathBuf,
        map: bool,
        ctx: &egui::Context,
    ) {
        let p = self.archive.offline.begin(&id, Work::Export, None);
        let (tx, ctx) = (self.archive.offline.tx.clone(), ctx.clone());
        self.spawner.spawn_blocking(move || {
            let got = store::export(&id, &to, map, &p);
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

    /// Draw the map from the saved case on screen, if that has one, or else from the area picked
    /// to be used. True if that changed, and the tiles on the GPU are of the other one.
    pub(super) fn drive_saved_map(&mut self, ctx: &egui::Context) -> bool {
        let desk = &mut self.archive.offline;
        if !store::ready() {
            // Read from the disk off this thread; drawn from as soon as it is open.
            if !std::mem::replace(&mut desk.opening, true) {
                let ctx = ctx.clone();
                self.spawner.spawn_blocking(move || {
                    store::with(|_| ());
                    ctx.request_repaint();
                });
            }
            return false;
        }
        desk.opening = false;
        let rev = store::map_rev();
        if std::mem::replace(&mut desk.tiles_at, rev) != rev {
            let tiles = store::with(|l| l.saved_tiles()).unwrap_or_default();
            self.vtiles.set_saved(tiles);
        }
        let case = self.offline_replay();
        let used = self.settings.archive.areas.used.as_deref();
        let now = case.or(used).map(|id| (id.to_string(), rev));
        if now == self.archive.offline.map_for {
            return false;
        }
        let pack = now.as_ref().and_then(|(id, _)| store::drawn(id));
        self.archive.offline.map_for = now;
        self.vtiles.set_pack(pack)
    }

    /// Take in what the jobs have to say, once a pass.
    pub(super) fn drive_offline(&mut self, ctx: &egui::Context) {
        let seen = self.event_window.open || self.offline_areas.open;
        if !self.archive.offline.jobs.is_empty() && seen {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        while let Ok(done) = self.archive.offline.rx.try_recv() {
            let name = |id: &str| {
                let name = store::with(|l| match l.map(id).and_then(|m| m.name.clone()) {
                    Some(n) => Some(n),
                    None => l.case(id).map(|c| c.event.name.clone()),
                });
                name.flatten().unwrap_or_default()
            };
            let (kind, words) = match done {
                Done::Download(id, stopped) => {
                    self.archive.offline.end(&id);
                    if store::is_area(&id) {
                        let left = store::with(|l| {
                            let m = l.map(&id)?;
                            Some(m.missing().len() + m.missing_relief().len())
                        });
                        let Some(left) = left.flatten() else { continue };
                        let n = name(&id);
                        let (kind, words) = match stopped {
                            Some(why) => (ToastKind::Error, format!("{n}: {why}")),
                            None if left > 0 => (
                                ToastKind::Info,
                                format!("{n}: this part is saved. Continue for the rest."),
                            ),
                            None => (
                                ToastKind::Success,
                                format!("\u{201c}{n}\u{201d} is saved and works with no signal"),
                            ),
                        };
                        self.toast(kind, words);
                        continue;
                    }
                    let tally = store::with(|l| l.case(&id).map(SavedCase::tally)).flatten();
                    let Some(t) = tally else { continue };
                    let map = store::with(|l| l.map(&id).map(|m| m.missing().len()));
                    let map = map.flatten().unwrap_or(0);
                    let n = name(&id);
                    match stopped {
                        Some(why) => (ToastKind::Error, format!("{n}: {why}")),
                        None if t.whole() && map > 0 => (
                            ToastKind::Info,
                            format!("{n}: this part of the map is saved. Continue for the rest."),
                        ),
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
                        Ok(i) if i.damaged + i.missing + i.map_missing == 0 => {
                            (ToastKind::Success, i.words())
                        }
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

#[cfg(test)]
mod live {
    use super::*;

    /// A small area from the real service, as the app asks for it: within its terms, by one hand.
    #[tokio::test]
    #[ignore = "network: OpenFreeMap"]
    async fn live_a_small_map_comes_whole() {
        let root = std::env::temp_dir().join(format!("hookecho-live-map-{}", std::process::id()));
        store::reopen(&root);
        let at = Utc::now() - chrono::Duration::days(1);
        let event = Event {
            name: "Live".into(),
            site: "KTLX".into(),
            partner: None,
            from: at.timestamp() - 1800,
            to: at.timestamp(),
            at: at.timestamp(),
            tolerance_min: 5,
            lon: -97.48,
            lat: 35.33,
            zoom: 9.0,
            offline: None,
        };
        let none = store::Choice {
            partner: false,
            warnings: false,
            reports: false,
            discussions: false,
        };
        let case = SavedCase::plan(&event, &[], &[], none, None, Utc::now());
        let id = case.id.clone();
        let area = map_pack::Area::around(-97.48, 35.33, 15.0, 11);
        let (cap, shown) = (1 << 30, Default::default());
        store::with(|l| l.add(case).and_then(|()| l.add_map(&id, area, shown)))
            .unwrap()
            .unwrap();
        let http = reqwest::Client::new();
        let p = Progress::default();
        let why = fill_map(&http, &id, cap, &p).await;
        let m = store::with(|l| l.map(&id).cloned()).unwrap().unwrap();
        eprintln!(
            "{} tiles, {} bytes, {:?}",
            m.tiles.len(),
            m.bytes(),
            m.dated()
        );
        assert_eq!((why, m.missing().len()), (None, 0));
        assert!(m.dated().is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of the right name and length is not enough for a cached volume to go into a case.
    #[tokio::test]
    async fn a_damaged_cached_volume_does_not_go_into_a_case() {
        const WHOLE: &[u8] = include_bytes!("../../tests/data/tgftp/KFTG_20261013_002258.bz2");
        let name = format!("KFTG20261013_002258_T{}", std::process::id());
        let volumes = crate::paths::cache_dir().unwrap().join("volumes");
        std::fs::create_dir_all(&volumes).unwrap();
        let file = volumes.join(&name);
        // Nothing answers there: what comes is from the cache.
        let item: Item = serde_json::from_value(serde_json::json!({
            "kind": "radar", "name": name, "time": "2026-10-13T00:22:58Z",
            "source": "http://127.0.0.1:9/volume", "bytes": WHOLE.len(),
        }))
        .unwrap();
        let http = reqwest::Client::new();
        let mut damaged = WHOLE.to_vec();
        let middle = damaged.len() / 2;
        damaged[middle..].fill(0);
        for (bytes, good) in [(WHOLE.to_vec(), true), (damaged, false)] {
            std::fs::write(&file, &bytes).unwrap();
            let p = Progress::default();
            let got = download(&http, &item, &p).await;
            assert_eq!(got.is_ok_and(|b| b == bytes), good);
            assert_eq!(p.done.load(Ordering::Relaxed) > 0, good);
        }
        std::fs::remove_file(&file).unwrap();
    }
}

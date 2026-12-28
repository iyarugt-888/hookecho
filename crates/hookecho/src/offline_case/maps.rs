//! The maps of the saved cases: `maps/<case id>.json` beside the manifests, their tiles among the
//! objects. A case without one is as it always was.
//!
//! An area saved for itself is a map with no case, `areas/area-<id>.json`, and shares its tiles
//! with every other. Between two writings of a map each tile that came is a line of
//! `<id>.log` beside it, so an app killed at any point asks for none of them again.

use super::*;
use crate::map_pack::{Area, Drawn, MapPack, Shown, Tile, AT_ONCE, PART_BYTES};
use crate::render::TileId;

/// The most one tile may be.
pub const TILE_MAX: u64 = 2 * 1000 * 1000;
/// A download asks for no more tiles once it has this much: those under way still fit.
pub const PART_STOP: u64 = PART_BYTES - AT_ONCE as u64 * TILE_MAX;
/// Tiles between two writings of the pack.
const WRITE_EVERY: u32 = 64;
/// What the name of an area that is no case's begins with.
const AREA: &str = "area-";
/// Room left to the rest of the device.
pub const RESERVE: u64 = 100 << 20;

/// Whether `id` is of a saved area, not of a case.
pub fn is_area(id: &str) -> bool {
    id.starts_with(AREA)
}

/// Which part of a map a tile is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Map,
    Terrain,
}

/// Raised whenever what a map has to draw from may have changed.
static REV: AtomicU64 = AtomicU64::new(1);

pub fn map_rev() -> u64 {
    REV.load(Ordering::Relaxed)
}

pub(super) fn changed() {
    REV.fetch_add(1, Ordering::Relaxed);
}

impl Library {
    /// Read the packs of the cases that are here. `sizes`: the objects on the disk.
    pub(super) fn open_maps(&mut self, sizes: &HashMap<String, u64>) {
        let files = |dir| std::fs::read_dir(self.root.join(dir)).into_iter().flatten();
        let all: Vec<_> = files("maps").chain(files("areas")).flatten().collect();
        for f in all {
            let path = f.path();
            let id = path.file_stem().unwrap_or_default().to_string_lossy();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            if !is_area(&id) && self.case(&id).is_none() {
                if self.unreadable == 0 {
                    let _ = std::fs::remove_file(&path); // its case went just before a crash
                }
                continue;
            }
            match std::fs::read(&path).ok().and_then(|b| MapPack::read(&b)) {
                Some(mut m) => {
                    let log = path.with_extension("log");
                    let late = std::fs::read_to_string(&log).unwrap_or_default();
                    late.lines().filter_map(line).for_each(|(p, id, t)| {
                        keep(&mut m, p, id, t);
                    });
                    m.retain(|t| sizes.get(&t.sha) == Some(&t.bytes));
                    self.maps.insert(id.into_owned(), m);
                }
                None => self.unreadable_maps += 1,
            }
        }
        changed();
    }

    pub fn map(&self, id: &str) -> Option<&MapPack> {
        self.maps.get(id)
    }

    fn map_mut(&mut self, id: &str) -> Result<&mut MapPack, Refused> {
        self.maps.get_mut(id).ok_or(Refused::Gone)
    }

    /// The saved areas, by name.
    pub fn areas(&self) -> Vec<(&str, &MapPack)> {
        let mine = self.maps.iter().filter(|(id, _)| is_area(id));
        let mut all: Vec<_> = mine.map(|(id, m)| (id.as_str(), m)).collect();
        all.sort_by_key(|(_, m)| m.name.clone().unwrap_or_default().to_lowercase());
        all
    }

    fn map_file(&self, id: &str, ext: &str) -> PathBuf {
        let dir = if is_area(id) { "areas" } else { "maps" };
        self.root.join(dir).join(format!("{id}.{ext}"))
    }

    /// Keep a new area with nothing downloaded yet. Its id.
    pub fn add_area(&mut self, m: MapPack) -> Result<String, Refused> {
        let stamp = Sha256::digest(format!("{:?} {}", m, Utc::now().timestamp_micros()));
        let id = format!("{AREA}{}", &hex(&stamp)[..16]);
        self.maps.insert(id.clone(), m);
        if let Err(e) = self.save_map(&id) {
            self.maps.remove(&id);
            return Err(e);
        }
        Ok(id)
    }

    /// Write the pack of `id` as it is now.
    pub fn save_map(&mut self, id: &str) -> Result<(), Refused> {
        let m = self.maps.get(id).ok_or(Refused::Gone)?;
        let json = serde_json::to_vec(m).map_err(|e| Refused::Disk(e.to_string()))?;
        let to = self.map_file(id, "json");
        std::fs::create_dir_all(to.parent().unwrap_or(&self.root)).map_err(disk)?;
        self.unsaved = 0;
        crate::settings::atomic_write(&to, &json).map_err(disk)?;
        let _ = std::fs::remove_file(self.map_file(id, "log"));
        changed();
        Ok(())
    }

    /// Give `id` a map of `area`, or add that to the one it has.
    pub fn add_map(&mut self, id: &str, area: Area, shown: Shown) -> Result<(), Refused> {
        self.case(id).ok_or(Refused::Gone)?;
        match self.maps.get_mut(id) {
            Some(m) => {
                m.add(area);
                m.shown = shown;
            }
            None => {
                self.maps.insert(id.into(), MapPack::new(area, shown));
            }
        }
        self.save_map(id)
    }

    /// What the map of `id` shows.
    pub fn show_map(&mut self, id: &str, shown: Shown) -> Result<(), Refused> {
        self.map_mut(id)?.shown = shown;
        self.save_map(id)
    }

    /// Remove only the map of `id`. What nothing else names goes with it.
    pub fn remove_map(&mut self, id: &str) -> Result<(), Refused> {
        let _ = std::fs::remove_file(self.map_file(id, "json"));
        let _ = std::fs::remove_file(self.map_file(id, "log"));
        let gone = self.maps.remove(id).ok_or(Refused::Gone)?;
        self.reclaim(gone.pieces().map(|t| t.sha.clone()));
        changed();
        Ok(())
    }

    /// Delete the files no case names any more. Which they were.
    pub(super) fn reclaim(&self, shas: impl Iterator<Item = String>) -> Vec<PathBuf> {
        let named: HashSet<&str> = self.files(|_| true).map(|f| f.0).collect();
        let mut gone: Vec<String> = shas.filter(|s| !named.contains(s.as_str())).collect();
        gone.sort_unstable();
        gone.dedup();
        let paths = gone.iter().map(|s| self.object(s)).collect::<Vec<_>>();
        for p in &paths {
            let _ = std::fs::remove_file(p);
        }
        paths
    }

    /// Every file named by the cases `which` allows, as often as it is named.
    pub(super) fn files<'a>(
        &'a self,
        which: impl Fn(&str) -> bool + 'a + Copy,
    ) -> impl Iterator<Item = (&'a str, u64)> + 'a {
        let items = self.cases.iter().filter(move |c| which(&c.id));
        let items = items.flat_map(|c| &c.items);
        let maps = self.maps.iter().filter(move |(id, _)| which(id));
        items
            .filter_map(|i| Some((i.sha256.as_deref()?, i.bytes)))
            .chain(
                maps.flat_map(|(_, m)| m.pieces())
                    .map(|t| (t.sha.as_str(), t.bytes)),
            )
    }

    /// The bytes only the map of `id` holds.
    pub fn map_alone(&self, id: &str) -> u64 {
        let Some(m) = self.maps.get(id) else { return 0 };
        let mut rest: HashSet<&str> = self.files(|c| c != id).map(|f| f.0).collect();
        let once = m.pieces().filter(|t| rest.insert(&t.sha));
        once.map(|t| t.bytes).sum()
    }

    fn tile_held(&self, id: &TileId) -> Option<(&Tile, &MapPack)> {
        self.maps
            .values()
            .find_map(|m| m.tiles.get(id).map(|t| (t, m)))
    }

    fn relief_held(&self, id: &TileId) -> Option<&Tile> {
        let ground = self.maps.values().filter_map(|m| m.relief.as_ref());
        ground.filter_map(|r| r.tiles.get(id)).next()
    }

    /// The tiles `m` asks for that no map here has: of the map, and of the terrain.
    pub fn new_tiles(&self, m: &MapPack) -> (Vec<TileId>, Vec<TileId>) {
        let map = m.wanted().into_iter();
        let ground = m.wanted_relief().into_iter();
        (
            map.filter(|t| self.tile_held(t).is_none()).collect(),
            ground.filter(|t| self.relief_held(t).is_none()).collect(),
        )
    }

    /// Every map tile any map here has.
    pub fn saved_tiles(&self) -> HashSet<TileId> {
        self.maps
            .values()
            .flat_map(|m| m.tiles.keys())
            .copied()
            .collect()
    }

    /// What is left to download of the map of `id`, once what other maps have is taken.
    pub fn map_pending(&mut self, id: &str) -> Result<Vec<TileId>, Refused> {
        let Some(m) = self.maps.get(id) else {
            return Ok(Vec::new());
        };
        let mut left = Vec::new();
        let mut got = Vec::new();
        let mut builds = std::collections::BTreeSet::new();
        for t in m.missing() {
            match self.tile_held(&t) {
                Some((tile, from)) => {
                    got.push((t, tile.clone()));
                    builds.extend(from.builds.iter().cloned());
                }
                None => left.push(t),
            }
        }
        let ground: Vec<_> = m
            .missing_relief()
            .into_iter()
            .filter_map(|t| Some((t, self.relief_held(&t)?.clone())))
            .collect();
        let m = self.map_mut(id)?;
        if let Some(r) = &mut m.relief {
            r.tiles.extend(ground);
        }
        m.tiles.extend(got);
        m.builds.extend(builds);
        m.error = None;
        self.save_map(id)?;
        Ok(left)
    }

    /// Keep a tile that came, as [`crate::map_pack::packed`] left it.
    pub fn put_tile(
        &mut self,
        id: &str,
        (part, tile): (Part, TileId),
        bytes: &[u8],
        build: Option<&str>,
        cap: u64,
    ) -> Result<(), Refused> {
        self.maps.get(id).ok_or(Refused::Gone)?;
        if free_space().is_some_and(|f| f < RESERVE + bytes.len() as u64) {
            return Err(Refused::Disk("this device is almost full".into()));
        }
        let mut w = Writer::new(&self.root).map_err(disk)?;
        w.write(bytes).map_err(disk)?;
        // Not forced out to the disk one by one: a tile is checked whenever it is read.
        let file = w.close();
        if let Some(b) = build {
            self.map_mut(id)?.builds.insert(b.into());
        }
        self.adopt_tile(id, part, &[tile], file, cap)
    }

    pub(super) fn adopt_tile(
        &mut self,
        id: &str,
        part: Part,
        tiles: &[TileId],
        file: Finished,
        cap: u64,
    ) -> Result<(), Refused> {
        self.maps.get(id).ok_or(Refused::Gone)?;
        self.place(&file, cap)?;
        let mut late = String::new();
        let m = self.map_mut(id)?;
        for t in tiles {
            let (sha, bytes) = (file.sha.clone(), file.bytes);
            let p = if part == Part::Map { 'm' } else { 't' };
            late += &format!("{p} {} {} {} {bytes} {sha}\n", t.0, t.1, t.2);
            keep(m, part, *t, Tile { bytes, sha });
        }
        m.updated = Some(Utc::now());
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.map_file(id, "log"));
        let _ = log.and_then(|mut f| f.write_all(late.as_bytes()));
        self.unsaved += 1;
        if self.unsaved >= WRITE_EVERY {
            self.save_map(id)?;
        }
        Ok(())
    }

    /// Note why the map of `id` is not whole, and write what it has.
    pub fn map_stopped(&mut self, id: &str, why: Option<String>) {
        if let Some(m) = self.maps.get_mut(id) {
            m.error = why;
            let _ = self.save_map(id);
        }
    }

    pub(super) fn tile_damaged(&mut self, sha: &str) {
        let has = |m: &&mut MapPack| m.pieces().any(|t| t.sha == sha);
        let mut hit = Vec::new();
        for (id, m) in self.maps.iter_mut().filter(|(_, m)| has(m)) {
            m.retain(|t| t.sha != sha);
            m.error = Some(DAMAGED.into());
            hit.push(id.clone());
        }
        for id in hit {
            let _ = self.save_map(&id);
        }
    }

    /// Take in the pack of an imported case: what it covers, and none of its tiles yet.
    pub(super) fn import_map(&mut self, id: &str, m: &MapPack) -> Result<(), Refused> {
        self.case(id).ok_or(Refused::Gone)?;
        let mine = self.maps.entry(id.into()).or_insert_with(|| MapPack {
            tiles: Default::default(),
            error: None,
            name: None,
            relief: None,
            ..m.clone()
        });
        for a in &m.areas {
            mine.add(*a);
        }
        mine.builds.extend(m.builds.iter().cloned());
        self.map_pending(id).map(|_| ())
    }
}

/// A line of the log of tiles that came since the map was written. One cut short is none.
fn line(l: &str) -> Option<(Part, TileId, Tile)> {
    let mut w = l.split(' ');
    let part = match w.next()? {
        "m" => Part::Map,
        "t" => Part::Terrain,
        _ => return None,
    };
    let id = (
        w.next()?.parse().ok()?,
        w.next()?.parse().ok()?,
        w.next()?.parse().ok()?,
    );
    let bytes = w.next()?.parse().ok()?;
    let sha = w
        .next()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let sha = sha.to_string();
    Some((part, id, Tile { bytes, sha }))
}

fn keep(m: &mut MapPack, part: Part, id: TileId, t: Tile) {
    match part {
        Part::Map => {
            m.tiles.insert(id, t);
        }
        Part::Terrain => {
            if let Some(r) = &mut m.relief {
                r.tiles.insert(id, t);
            }
        }
    }
}

/// Whether the library is open already, so that asking it waits for no disk.
pub fn ready() -> bool {
    LIBRARY.try_lock().is_ok_and(|l| l.is_some())
}

/// One saved tile of whatever map has it, whole and as it was.
pub fn any_tile(part: Part, tile: TileId) -> Option<Vec<u8>> {
    let (path, sha) = with(|l| {
        let t = match part {
            Part::Map => l.tile_held(&tile)?.0,
            Part::Terrain => l.relief_held(&tile)?,
        };
        Some((l.object(&t.sha), t.sha.clone()))
    })??;
    read_checked(&path, &sha).ok()
}

/// What the map is drawn from while case `id` is played.
pub fn drawn(id: &str) -> Option<Drawn> {
    with(|l| l.map(id).map(|m| Drawn::of(id, m))).flatten()
}

/// One saved tile, whole and as it was, read off the UI's thread.
pub fn tile(id: &str, tile: TileId) -> anyhow::Result<Vec<u8>> {
    let at = with(|l| {
        let sha = l.map(id)?.tiles.get(&tile)?.sha.clone();
        Some((l.object(&sha), sha))
    });
    let (path, sha) = at
        .flatten()
        .ok_or_else(|| anyhow::anyhow!("it is not in the pack"))?;
    read_checked(&path, &sha)
}

/// The room a test says there is.
#[cfg(test)]
pub static TEST_FREE: Mutex<Option<u64>> = Mutex::new(None);

/// Room left on the disk the library is on, where the system says.
pub fn free_space() -> Option<u64> {
    #[cfg(test)]
    if let Some(n) = *TEST_FREE.lock().unwrap_or_else(|e| e.into_inner()) {
        return Some(n);
    }
    let dir = root()?;
    #[cfg(unix)]
    {
        let s = rustix::fs::statvfs(dir.as_path()).ok()?;
        Some(s.f_bavail.saturating_mul(s.f_frsize))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0u64;
        // SAFETY: `wide` ends in a zero and lives through the call, as does `free`.
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(free)
    }
    #[cfg(not(any(unix, windows)))]
    None
}

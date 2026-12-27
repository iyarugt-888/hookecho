//! The maps of the saved cases: `maps/<case id>.json` beside the manifests, their tiles among the
//! objects. A case without one is as it always was.

use super::*;
use crate::map_pack::{Area, Drawn, MapPack, Shown, Tile, AT_ONCE, PART_BYTES};
use crate::render::TileId;

/// The most one tile may be.
pub const TILE_MAX: u64 = 2 * 1000 * 1000;
/// A download asks for no more tiles once it has this much: those under way still fit.
pub const PART_STOP: u64 = PART_BYTES - AT_ONCE as u64 * TILE_MAX;
/// Tiles between two writings of the pack.
const WRITE_EVERY: u32 = 64;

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
        for f in std::fs::read_dir(self.root.join("maps"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = f.path();
            let id = path.file_stem().unwrap_or_default().to_string_lossy();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            if self.case(&id).is_none() {
                if self.unreadable == 0 {
                    let _ = std::fs::remove_file(&path); // its case went just before a crash
                }
                continue;
            }
            match std::fs::read(&path).ok().and_then(|b| MapPack::read(&b)) {
                Some(mut m) => {
                    m.tiles.retain(|_, t| sizes.get(&t.sha) == Some(&t.bytes));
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

    /// Write the pack of `id` as it is now.
    pub fn save_map(&mut self, id: &str) -> Result<(), Refused> {
        let m = self.maps.get(id).ok_or(Refused::Gone)?;
        let json = serde_json::to_vec(m).map_err(|e| Refused::Disk(e.to_string()))?;
        let dir = self.root.join("maps");
        std::fs::create_dir_all(&dir).map_err(disk)?;
        self.unsaved = 0;
        crate::settings::atomic_write(&dir.join(format!("{id}.json")), &json).map_err(disk)?;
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
        let _ = std::fs::remove_file(self.root.join("maps").join(format!("{id}.json")));
        let gone = self.maps.remove(id).ok_or(Refused::Gone)?;
        self.reclaim(gone.tiles.into_values().map(|t| t.sha));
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
                maps.flat_map(|(_, m)| m.tiles.values())
                    .map(|t| (t.sha.as_str(), t.bytes)),
            )
    }

    /// The bytes only the map of `id` holds.
    pub fn map_alone(&self, id: &str) -> u64 {
        let Some(m) = self.maps.get(id) else { return 0 };
        let mut rest: HashSet<&str> = self.files(|c| c != id).map(|f| f.0).collect();
        let once = m.tiles.values().filter(|t| rest.insert(&t.sha));
        once.map(|t| t.bytes).sum()
    }

    fn tile_held(&self, id: &TileId) -> Option<(&Tile, &MapPack)> {
        self.maps
            .values()
            .find_map(|m| m.tiles.get(id).map(|t| (t, m)))
    }

    /// The tiles of `area` that no map here has.
    pub fn new_tiles(&self, area: Area) -> Vec<TileId> {
        let all = MapPack::new(area, Shown::default()).wanted().into_iter();
        all.filter(|t| self.tile_held(t).is_none()).collect()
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
        let m = self.map_mut(id)?;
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
        tile: TileId,
        bytes: &[u8],
        build: Option<&str>,
        cap: u64,
    ) -> Result<(), Refused> {
        self.maps.get(id).ok_or(Refused::Gone)?;
        let mut w = Writer::new(&self.root).map_err(disk)?;
        w.write(bytes).map_err(disk)?;
        // Not forced out to the disk one by one: a tile is checked whenever it is read.
        let file = w.close();
        if let Some(b) = build {
            self.map_mut(id)?.builds.insert(b.into());
        }
        self.adopt_tile(id, &[tile], file, cap)
    }

    pub(super) fn adopt_tile(
        &mut self,
        id: &str,
        tiles: &[TileId],
        file: Finished,
        cap: u64,
    ) -> Result<(), Refused> {
        self.maps.get(id).ok_or(Refused::Gone)?;
        self.place(&file, cap)?;
        let m = self.map_mut(id)?;
        for t in tiles {
            let (sha, bytes) = (file.sha.clone(), file.bytes);
            m.tiles.insert(*t, Tile { bytes, sha });
        }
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
        let has = |m: &&mut MapPack| m.tiles.values().any(|t| t.sha == sha);
        let mut hit = Vec::new();
        for (id, m) in self.maps.iter_mut().filter(|(_, m)| has(m)) {
            m.tiles.retain(|_, t| t.sha != sha);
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
            ..m.clone()
        });
        for a in &m.areas {
            mine.add(*a);
        }
        mine.builds.extend(m.builds.iter().cloned());
        self.map_pending(id).map(|_| ())
    }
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

/// Room left on the disk the library is on, where the system says.
pub fn free_space() -> Option<u64> {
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

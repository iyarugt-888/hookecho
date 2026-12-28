//! The map kept with a saved case: which part of the world, to what detail, and which tiles of it
//! are here.
//!
//! The tiles are OpenFreeMap's vector tiles, the ones the Dark and Light maps are drawn from. It
//! is the one source used, whatever map is on screen: its terms let an app save an area for use
//! with no signal, [`PART_TILES`] tiles and [`PART_BYTES`] at a time, [`AT_ONCE`] requests at
//! once, each part started by the user. The data is OpenStreetMap's under the ODbL, which may be
//! passed on with its credit, so a case file can carry it.
//!
//! A pack is `maps/<case id>.json` beside the cases and its tiles are objects like any other
//! file of a case, by hash. Any case's tile serves every case.

use crate::render::TileId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The pack this build writes, and the newest it reads.
pub const VERSION: u32 = 1;
pub const SOURCE: &str = "OpenFreeMap";
pub const CREDIT: &str = "OpenFreeMap © OpenMapTiles, data from OpenStreetMap";
/// The most one download may be.
pub const PART_TILES: usize = 3000;
pub const PART_BYTES: u64 = 50 * 1000 * 1000;
pub const AT_ONCE: usize = 4;
/// Zooms offered as the deepest. All shallower ones come along: they are few and shared.
pub const DEPTHS: [(u8, &str); 4] = [
    (9, "Highways and cities"),
    (11, "Main roads and towns"),
    (12, "Local roads"),
    (14, "Streets"),
];
const MAX_Z: u8 = 14;
const MAX_AREAS: usize = 16;
/// The most tiles a pack may name.
const MAX_TILES: usize = 40_000;
/// What a tile of each zoom weighs over land, in thousands of bytes, from tiles sampled over
/// Oklahoma, Dallas, Ohio and western Kansas. A dense city comes to twice this, open country to a
/// tenth.
const WEIGHT: [u64; 15] = [
    49, 111, 331, 203, 193, 178, 110, 80, 60, 45, 22, 13, 25, 25, 25,
];

/// A box to a depth.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
    pub depth: u8,
}

impl Area {
    /// `half` kilometres each way from a point.
    pub fn around(lon: f64, lat: f64, half: f64, depth: u8) -> Self {
        let dy = half / 111.2;
        let dx = dy / lat.to_radians().cos().max(0.2);
        Self {
            west: lon - dx,
            south: lat - dy,
            east: lon + dx,
            north: lat + dy,
            depth,
        }
        .tidy()
    }

    /// Inside the map, west before east, at least a kilometre across.
    pub fn tidy(mut self) -> Self {
        if self.west > self.east {
            std::mem::swap(&mut self.west, &mut self.east);
        }
        if self.south > self.north {
            std::mem::swap(&mut self.south, &mut self.north);
        }
        self.west = self.west.clamp(-180.0, 179.98);
        self.east = self.east.clamp(self.west + 0.01, 180.0);
        self.south = self.south.clamp(-84.0, 83.98);
        self.north = self.north.clamp(self.south + 0.01, 84.0);
        self.depth = self.depth.min(MAX_Z);
        self
    }

    pub fn center(&self) -> (f64, f64) {
        (
            (self.west + self.east) / 2.0,
            (self.south + self.north) / 2.0,
        )
    }

    /// Kilometres across and down.
    pub fn size(&self) -> (f64, f64) {
        let (_, lat) = self.center();
        let y = 111.2;
        (
            (self.east - self.west) * y * lat.to_radians().cos(),
            (self.north - self.south) * y,
        )
    }

    pub fn holds(&self, lon: f64, lat: f64) -> bool {
        lon >= self.west && lon <= self.east && lat >= self.south && lat <= self.north
    }

    /// How many tiles it is, without listing them.
    pub fn count(&self) -> u64 {
        crate::tiles::pack_tile_count(self.west, self.south, self.east, self.north, 0, self.depth)
    }

    fn tiles(&self) -> Vec<TileId> {
        crate::tiles::pack_tile_ids(self.west, self.south, self.east, self.north, 0, self.depth)
    }
}

/// The strip along a road: [`Self::half`] kilometres to each side of a line of points.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Route {
    /// Longitude and latitude.
    pub points: Vec<[f64; 2]>,
    pub half: f64,
    pub depth: u8,
}

impl Route {
    /// Points one route may have.
    pub const MOST: usize = 100;
    /// Boxes one route may come to.
    const BOXES: f64 = 1500.0;

    pub fn km(&self) -> f64 {
        let of = |w: &[[f64; 2]]| crate::geo::great_circle(w[0], w[1]).0;
        self.points.windows(2).map(of).sum()
    }

    fn sound(&self) -> bool {
        let there = |p: &[f64; 2]| p[0].abs() <= 180.0 && p[1].abs() <= 84.0;
        (2..=Self::MOST).contains(&self.points.len())
            && (1.0..=200.0).contains(&self.half)
            && self.points.iter().all(there)
            && self.km() / self.half <= Self::BOXES
    }

    /// The strip as boxes that overlap, each around a point on the line.
    pub fn boxes(&self) -> Vec<Area> {
        let around = |p: [f64; 2]| Area::around(p[0], p[1], self.half, self.depth);
        let mut out = Vec::new();
        for w in self.points.windows(2) {
            let n = (crate::geo::great_circle(w[0], w[1]).0 / self.half).ceil();
            let n = n.clamp(1.0, Self::BOXES) as usize;
            for i in 0..n {
                let t = i as f64 / n as f64;
                out.push(around([0, 1].map(|k| w[0][k] + (w[1][k] - w[0][k]) * t)));
            }
        }
        out.extend(self.points.last().map(|p| around(*p)));
        out
    }
}

/// Terrain heights kept with an area, at one zoom.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relief {
    pub zoom: u8,
    #[serde(default, with = "listed")]
    pub tiles: BTreeMap<TileId, Tile>,
}

/// One tile that is here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub bytes: u64,
    pub sha: String,
}

/// What the map shows while it is drawn from the pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shown {
    pub sites: bool,
    pub borders: bool,
    pub names: bool,
}

impl Default for Shown {
    fn default() -> Self {
        Self {
            sites: true,
            borders: true,
            names: true,
        }
    }
}

/// The map last chosen to go with a case.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapChoice {
    pub on: bool,
    /// Kilometres across.
    pub width: f64,
    pub depth: u8,
    pub shown: Shown,
}

impl Default for MapChoice {
    fn default() -> Self {
        Self {
            on: false,
            width: 200.0,
            depth: 11,
            shown: Shown::default(),
        }
    }
}

/// The area last chosen to be saved for itself, and the one in use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AreaChoice {
    pub map: MapChoice,
    /// A strip along a route, this many kilometres wide, in place of a square.
    pub along: bool,
    pub strip: f64,
    pub terrain: bool,
    /// The saved area the map is drawn from, whatever style is picked.
    pub used: Option<String>,
}

impl Default for AreaChoice {
    fn default() -> Self {
        Self {
            map: MapChoice {
                on: true,
                ..MapChoice::default()
            },
            along: false,
            strip: 40.0,
            terrain: true,
            used: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapPack {
    pub version: u32,
    /// What a saved area is called. A case's map has the case's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// When its last piece came.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<chrono::DateTime<chrono::Utc>>,
    pub source: String,
    pub credit: String,
    /// The snapshots of the source its tiles came from.
    #[serde(default)]
    pub builds: BTreeSet<String>,
    pub areas: Vec<Area>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<Route>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relief: Option<Relief>,
    #[serde(default)]
    pub shown: Shown,
    #[serde(default, with = "listed")]
    pub tiles: BTreeMap<TileId, Tile>,
    /// Why the rest is not here, when that was tried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The tiles as a list: JSON has no keys of three numbers.
mod listed {
    use super::{BTreeMap, Tile, TileId};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(m: &BTreeMap<TileId, Tile>, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(m.iter().map(|(id, t)| (id, t.bytes, &t.sha)))
    }

    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<BTreeMap<TileId, Tile>, D::Error> {
        let all = Vec::<(TileId, u64, String)>::deserialize(d)?.into_iter();
        Ok(all
            .map(|(id, bytes, sha)| (id, Tile { bytes, sha }))
            .collect())
    }
}

impl MapPack {
    pub fn new(area: Area, shown: Shown) -> Self {
        Self {
            version: VERSION,
            name: None,
            updated: None,
            route: None,
            relief: None,
            source: SOURCE.into(),
            credit: CREDIT.into(),
            builds: BTreeSet::new(),
            areas: vec![area.tidy()],
            shown,
            tiles: BTreeMap::new(),
            error: None,
        }
    }

    /// The strip along `route`.
    pub fn along(route: Route, shown: Shown) -> Self {
        let mut m = Self::new(Area::around(0.0, 0.0, 1.0, 0), shown);
        m.areas.clear();
        m.route = Some(route);
        m
    }

    /// Everything it covers, as boxes.
    pub fn boxes(&self) -> Vec<Area> {
        let strip = self.route.iter().flat_map(Route::boxes);
        self.areas.iter().copied().chain(strip).collect()
    }

    /// A pack from anywhere, with only what this build can vouch for.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let mut m: Self = serde_json::from_slice(bytes).ok()?;
        let sound = |a: &Area| {
            [a.west, a.south, a.east, a.north]
                .iter()
                .all(|x| x.is_finite())
        };
        if m.version > VERSION
            || m.source != SOURCE
            || (m.areas.is_empty() && m.route.is_none())
            || !m.route.as_ref().is_none_or(Route::sound)
            || m.relief
                .as_ref()
                .is_some_and(|r| r.zoom > MAX_Z || r.tiles.len() > MAX_TILES)
            || m.areas.len() > MAX_AREAS
            || m.tiles.len() > MAX_TILES
            || !m.areas.iter().all(sound)
        {
            return None;
        }
        m.credit = CREDIT.into();
        m.areas = m.areas.into_iter().map(Area::tidy).collect();
        m.name = m.name.map(|n| n.chars().take(60).collect());
        if m.count() > 4 * MAX_TILES as u64 {
            return None;
        }
        let wanted = m.wanted();
        let hash = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        let ground = m.wanted_relief();
        let sound = |t: &Tile| hash(&t.sha) && t.bytes <= 8 << 20;
        m.tiles.retain(|id, t| wanted.contains(id) && sound(t));
        if let Some(r) = &mut m.relief {
            r.tiles.retain(|id, t| ground.contains(id) && sound(t));
        }
        for t in m.pieces_mut() {
            t.sha.make_ascii_lowercase();
        }
        m.builds = m.builds.into_iter().filter(|b| build(b)).take(20).collect();
        Some(m)
    }

    /// How many tiles its boxes come to, those in two of them twice.
    fn count(&self) -> u64 {
        self.boxes().iter().map(Area::count).sum()
    }

    /// Whether it is small enough to work out tile by tile.
    pub fn bounded(&self) -> bool {
        self.route.as_ref().is_none_or(Route::sound) && self.count() <= 4 * MAX_TILES as u64
    }

    /// Every file it has, map and terrain.
    pub fn pieces(&self) -> impl Iterator<Item = &Tile> {
        let ground = self.relief.iter().flat_map(|r| r.tiles.values());
        self.tiles.values().chain(ground)
    }

    fn pieces_mut(&mut self) -> impl Iterator<Item = &mut Tile> {
        let ground = self.relief.iter_mut().flat_map(|r| r.tiles.values_mut());
        self.tiles.values_mut().chain(ground)
    }

    /// Keep only the files `keep` allows.
    pub fn retain(&mut self, keep: impl Fn(&Tile) -> bool) {
        self.tiles.retain(|_, t| keep(t));
        if let Some(r) = &mut self.relief {
            r.tiles.retain(|_, t| keep(t));
        }
    }

    /// Every tile its areas need.
    pub fn wanted(&self) -> BTreeSet<TileId> {
        self.boxes().iter().flat_map(Area::tiles).collect()
    }

    pub fn missing(&self) -> Vec<TileId> {
        let all = self.wanted().into_iter();
        all.filter(|id| !self.tiles.contains_key(id)).collect()
    }

    /// Every terrain tile it asks for.
    pub fn wanted_relief(&self) -> BTreeSet<TileId> {
        let Some(z) = self.relief.as_ref().map(|r| r.zoom) else {
            return BTreeSet::new();
        };
        let of = |a: &Area| crate::tiles::pack_tile_ids(a.west, a.south, a.east, a.north, z, z);
        self.boxes().iter().flat_map(of).collect()
    }

    pub fn missing_relief(&self) -> Vec<TileId> {
        let Some(r) = &self.relief else {
            return Vec::new();
        };
        let all = self.wanted_relief().into_iter();
        all.filter(|id| !r.tiles.contains_key(id)).collect()
    }

    pub fn bytes(&self) -> u64 {
        self.pieces().map(|t| t.bytes).sum()
    }

    /// The deepest zoom any of it has.
    pub fn depth(&self) -> u8 {
        let strip = self.route.iter().map(|r| r.depth);
        self.areas
            .iter()
            .map(|a| a.depth)
            .chain(strip)
            .max()
            .unwrap_or(0)
    }

    pub fn holds(&self, lon: f64, lat: f64) -> bool {
        self.boxes().iter().any(|a| a.holds(lon, lat))
    }

    /// Add a further area. One that lies inside what is there, no deeper, changes nothing.
    pub fn add(&mut self, area: Area) -> bool {
        let a = area.tidy();
        let inside =
            |b: &Area| b.holds(a.west, a.south) && b.holds(a.east, a.north) && b.depth >= a.depth;
        if self.areas.iter().any(inside) || self.areas.len() >= MAX_AREAS {
            return false;
        }
        self.areas.push(a);
        true
    }

    /// When its oldest snapshot was made, as `20 Dec 2026`.
    pub fn dated(&self) -> Option<String> {
        let day = self.builds.first()?.get(..8)?;
        let day = chrono::NaiveDate::parse_from_str(day, "%Y%m%d").ok()?;
        Some(day.format("%-d %b %Y").to_string())
    }
}

/// A snapshot's name: `20261220_080001_pt`.
fn build(b: &str) -> bool {
    b.len() <= 32 && b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// The snapshot a tile address is of.
pub fn build_of(template: &str) -> Option<String> {
    let name = template.split("/planet/").nth(1)?.split('/').next()?;
    build(name).then(|| name.to_string())
}

/// About how many bytes these tiles are.
pub fn estimate<'a>(ids: impl IntoIterator<Item = &'a TileId>) -> u64 {
    let of = |id: &TileId| WEIGHT.get(id.0 as usize).copied().unwrap_or(25) * 1000;
    ids.into_iter().map(of).sum()
}

/// What a terrain tile weighs, sampled over Oklahoma and Colorado.
pub const RELIEF_BYTES: u64 = 70_000;

/// A tile as it is kept: gzipped, however it came. `None` for what is not a map tile.
pub fn packed(bytes: Vec<u8>) -> Option<Vec<u8>> {
    use std::io::{Read as _, Write as _};
    let zipped = bytes.starts_with(&[0x1f, 0x8b]);
    let raw = if zipped {
        let mut out = Vec::new();
        let mut from = flate2::read::GzDecoder::new(&bytes[..]).take(64 << 20);
        from.read_to_end(&mut out).ok()?;
        out
    } else {
        bytes.clone()
    };
    // An empty tile is open sea or bare land. An error page is neither.
    mvt_reader::Reader::new(raw.clone()).ok()?;
    if zipped {
        return Some(bytes);
    }
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&raw).ok()?;
    z.finish().ok()
}

/// What the map is drawn from, while a case with a map is played.
#[derive(Debug, Clone)]
pub struct Drawn {
    pub case: String,
    /// Which map this is, for one that is not a case's.
    pub title: Option<String>,
    pub areas: Vec<Area>,
    pub depth: u8,
    pub shown: Shown,
    pub have: std::sync::Arc<std::collections::HashSet<TileId>>,
}

impl PartialEq for Drawn {
    fn eq(&self, o: &Self) -> bool {
        self.case == o.case
            && self.areas == o.areas
            && self.shown == o.shown
            && self.have.len() == o.have.len()
    }
}

impl Drawn {
    pub fn of(case: &str, m: &MapPack) -> Self {
        Self {
            case: case.into(),
            title: m.name.as_ref().map(|n| match m.dated() {
                Some(day) => format!("{n}, saved map of {day}"),
                None => format!("{n}, saved map"),
            }),
            areas: m.boxes(),
            depth: m.depth(),
            shown: m.shown,
            have: std::sync::Arc::new(m.tiles.keys().copied().collect()),
        }
    }

    pub fn holds(&self, lon: f64, lat: f64) -> bool {
        self.areas.iter().any(|a| a.holds(lon, lat))
    }

    /// Whether one of its areas goes to the depth of tile `id` and touches it.
    pub fn wants(&self, id: TileId) -> bool {
        use crate::render::mercator::lonlat_to_world;
        let n = (1u32 << id.0) as f64;
        self.areas.iter().filter(|a| a.depth >= id.0).any(|a| {
            let (x0, y0) = lonlat_to_world(a.west, a.north);
            let (x1, y1) = lonlat_to_world(a.east, a.south);
            let (tx, ty) = (id.1 as f64, id.2 as f64);
            x0 * n < tx + 1.0 && x1 * n > tx && y0 * n < ty + 1.0 && y1 * n > ty
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_area_is_whole_tiles_at_every_zoom() {
        let a = Area::around(-97.5, 35.3, 60.0, 11);
        let (w, h) = a.size();
        assert!(
            (w - 120.0).abs() < 1.0 && (h - 120.0).abs() < 1.0,
            "{w} {h}"
        );
        let m = MapPack::new(a, Shown::default());
        let all = m.wanted();
        assert_eq!(all.len() as u64, a.count());
        assert!((0..=11).all(|z| all.iter().any(|t| t.0 == z)));
        assert!(
            all.len() < 200 && estimate(&all) < 12_000_000,
            "{}",
            all.len()
        );
        let d = Drawn::of("x", &m);
        assert!(all.iter().all(|t| d.wants(*t)));
        assert!(!d.wants((12, 938, 1610)) && !d.wants((9, 0, 0)));
        // Streets over a wide area are more than one download may be.
        assert!(Area::around(-97.5, 35.3, 200.0, 14).count() > PART_TILES as u64);
    }

    #[test]
    fn areas_add_up_and_a_smaller_one_adds_nothing() {
        let a = Area::around(-97.5, 35.3, 60.0, 11);
        let mut m = MapPack::new(a, Shown::default());
        assert!(!m.add(Area::around(-97.5, 35.3, 20.0, 9)));
        let n = m.wanted().len();
        assert!(m.add(Area::around(-97.5, 35.3, 10.0, 14)));
        assert!(m.wanted().len() > n && m.depth() == 14);
        assert!(m.holds(-97.5, 35.3) && !m.holds(-95.0, 35.3));
    }

    #[test]
    fn a_route_is_a_strip_and_far_less_than_the_box_around_it() {
        let ends = [[-97.5, 35.3], [-95.99, 36.15]];
        let route = Route {
            points: ends.into(),
            half: 10.0,
            depth: 12,
        };
        let km = route.km();
        assert!((160.0..170.0).contains(&km), "{km}");
        let mut m = MapPack::along(route.clone(), Shown::default());
        m.relief = Some(Relief {
            zoom: 10,
            tiles: BTreeMap::new(),
        });
        for t in [0.0, 0.31, 0.77, 1.0] {
            let at = [0, 1].map(|k: usize| ends[0][k] + (ends[1][k] - ends[0][k]) * t);
            assert!(m.holds(at[0], at[1]), "{t}");
        }
        assert!(!m.holds(-97.5, 36.15), "the corner of the box");
        let whole = Area {
            west: -97.5,
            south: 35.3,
            east: -95.99,
            north: 36.15,
            depth: 12,
        };
        let (strip, all) = (m.missing().len() as u64, whole.count());
        assert!(strip * 3 < all * 2, "{strip} of {all}");
        assert!(!m.missing_relief().is_empty() && m.bounded());
        let back = MapPack::read(&serde_json::to_vec(&m).unwrap()).unwrap();
        assert_eq!(back, m);
        // One across the world a kilometre wide is not worked out at all.
        m.route.as_mut().unwrap().half = 1.0;
        m.route.as_mut().unwrap().points = vec![[-170.0, 0.0], [170.0, 0.0], [-170.0, 1.0]];
        assert!(!m.bounded() && MapPack::read(&serde_json::to_vec(&m).unwrap()).is_none());
    }

    #[test]
    fn a_pack_from_elsewhere_keeps_only_what_it_may() {
        let mut m = MapPack::new(Area::around(-97.5, 35.3, 60.0, 9), Shown::default());
        let id = *m.wanted().last().unwrap();
        let t = |sha: &str| Tile {
            bytes: 5,
            sha: sha.into(),
        };
        m.tiles.insert(id, t(&"AB".repeat(32)));
        m.tiles.insert((9, 0, 0), t(&"ab".repeat(32))); // not in its area
        m.tiles.insert((0, 0, 0), t("../../etc/passwd"));
        m.builds = ["20261220_080001_pt", "../x"].map(String::from).into();
        m.credit = "me".into();
        let back = MapPack::read(&serde_json::to_vec(&m).unwrap()).unwrap();
        assert_eq!(back.tiles.len(), 1);
        assert_eq!(back.tiles[&id].sha, "ab".repeat(32));
        assert_eq!((back.credit.as_str(), back.builds.len()), (CREDIT, 1));
        assert_eq!(back.dated().as_deref(), Some("20 Dec 2026"));
        let bad = |f: fn(&mut MapPack)| {
            let mut n = m.clone();
            f(&mut n);
            MapPack::read(&serde_json::to_vec(&n).unwrap())
        };
        assert!(bad(|m| m.version = 2).is_none());
        assert!(bad(|m| m.source = "elsewhere".into()).is_none());
        assert!(bad(|m| m.areas[0] = Area {
            west: -170.0,
            south: -80.0,
            east: 170.0,
            north: 80.0,
            depth: 14
        })
        .is_none());
    }

    #[test]
    fn only_a_map_tile_is_kept() {
        assert!(packed(b"<html>Access denied</html>".to_vec()).is_none());
        let sea = packed(Vec::new()).unwrap();
        assert_eq!(packed(sea.clone()).unwrap(), sea, "kept as it is");
        let t = "https://tiles.openfreemap.org/planet/20261220_080001_pt/{z}/{x}/{y}.pbf";
        assert_eq!(build_of(t).as_deref(), Some("20261220_080001_pt"));
    }
}

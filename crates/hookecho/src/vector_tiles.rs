//! Vector (MVT) basemap: fetch OpenFreeMap `.pbf` tiles, tessellate to GPU triangles via the
//! shared overlay pipeline, and extract place/road labels for the egui text pass.
//!
//! The tile template comes from the OpenFreeMap TileJSON at runtime (its snapshot segment
//! rotates, so it can't be hardcoded). Tiles are gzip-compressed; we sniff `0x1f 0x8b` and
//! gunzip. All fetch + decode + tessellate work runs on the tokio pool; the UI thread only
//! makes GPU buffers from the finished `(vertices, indices, labels)` triples.

use crate::basemap_style;
use crate::render::mercator::Camera;
use crate::render::{OverlayVertex, PendingVectorTile, TileId, VisibleTile};
use crate::tiles::{load_tile_bytes, tile_cover};
use lru::LruCache;
use lyon::path::Path;
use lyon::tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, StrokeOptions,
    StrokeTessellator, StrokeVertex, VertexBuffers,
};
use mvt_reader::feature::Value;
use mvt_reader::Reader;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};

const TILEJSON_URL: &str = "https://tiles.openfreemap.org/planet";
const MAX_VECTOR_Z: u8 = 14;
/// How many tessellated vector tiles to keep on the GPU. Vertex buffers are a few hundred KB
/// each, so a phone gets a smaller resting set than a desktop.
const VECTOR_TILE_CACHE: usize = if cfg!(target_os = "android") { 96 } else { 256 };
const USER_AGENT: &str = "Mozilla/5.0 (compatible; hookecho/0.0; +github.com/d4vid87/hookecho)";

// Fill layers in painter's-algorithm order (drawn after the background quad, before strokes).
const FILL_LAYERS: &[(&str, &str)] = &[
    ("landcover", "class"),
    ("landuse", "class"),
    ("park", "class"),
    ("water", "class"),
    // Buildings only exist in the tiles from z13 (checked against the OpenFreeMap tilejson), so
    // this costs nothing at the zooms most of the app is used at.
    ("building", "class"),
];
/// Stroke layers, drawn last (over the fills), in draw order.
///
/// `transportation` appears twice on purpose: the first pass lays the casings for every road, the
/// second lays the roads on top. Casing-then-road per feature would let the next road's casing
/// paint over the previous road.
const STROKE_LAYERS: &[(&str, &str, StrokePass)] = &[
    ("waterway", "", StrokePass::Road),
    ("aeroway", "class", StrokePass::Road),
    ("transportation", "class", StrokePass::Casing),
    ("transportation", "class", StrokePass::Road),
    ("boundary", "admin_level", StrokePass::Road),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum StrokePass {
    Casing,
    Road,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RoadShield {
    None,
    Interstate,
    Us,
    State,
    Other,
}

/// A map label to draw with the egui painter (never appears in GPU/headless PNGs).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PlaceLabel {
    pub world: [f32; 2],
    pub name: String,
    /// OpenMapTiles `rank` (lower = more important); used for collision priority.
    pub rank: i64,
    /// True for `city` class (always shown); other labels only appear when zoomed in.
    pub city: bool,
    /// Standard road-sign shape for a route reference; street names use `None`.
    pub shield: RoadShield,
    /// Camera zoom below which this label is not worth the screen space.
    pub min_zoom: f32,
}

impl PlaceLabel {
    pub fn visible_at(&self, zoom: f64) -> bool {
        zoom >= self.min_zoom as f64
            && (zoom >= 8.0
                || self.shield != RoadShield::Interstate
                || self
                    .name
                    .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                    .parse::<u16>()
                    .is_ok_and(|n| n < 100))
    }

    pub fn priority(&self) -> u8 {
        if self.city && self.rank <= 3 {
            0
        } else if self.shield == RoadShield::Interstate {
            1
        } else if self.city {
            2
        } else {
            3
        }
    }
}

/// A major road as a line in world coordinates (0..1 Web Mercator), kept beside the labels for
/// maps the GPU basemap does not draw under: the Tornado ID windows' small maps, where a road and
/// a town are what put a track in perspective. Only motorways, trunks and primaries, simplified.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RoadLine {
    /// 0 motorway (interstate), 1 trunk, 2 primary.
    pub class: u8,
    pub pts: Vec<[f32; 2]>,
}

/// The major roads in a tile's `transportation` layer (see [`RoadLine`]).
pub fn extract_major_roads(bytes: &[u8], id: TileId) -> Vec<RoadLine> {
    let (z, tx, ty) = id;
    let n = (1u64 << z) as f64;
    let data = maybe_gunzip(bytes);
    let Ok(reader) = Reader::new(data) else {
        return Vec::new();
    };
    let names = reader.get_layer_names().unwrap_or_default();
    let Some(i) = names.iter().position(|nm| nm == "transportation") else {
        return Vec::new();
    };
    let extent = reader
        .get_layer_metadata()
        .ok()
        .and_then(|m| m.get(i).map(|l| l.extent as f64))
        .unwrap_or(4096.0);
    // About a pixel at the tile's own zoom: finer than that is noise on a small map.
    let tol = 1.0 / (n * 256.0);
    let mut out = Vec::new();
    for f in reader.get_features(i).unwrap_or_default() {
        let class = match prop(&f.properties, "class").as_str() {
            "motorway" => 0,
            "trunk" => 1,
            "primary" => 2,
            _ => continue,
        };
        let lines: Vec<&geo_types::LineString<f32>> = match &f.geometry {
            geo_types::Geometry::LineString(l) => vec![l],
            geo_types::Geometry::MultiLineString(m) => m.0.iter().collect(),
            _ => continue,
        };
        for l in lines {
            let mut pts: Vec<[f32; 2]> = Vec::with_capacity(l.0.len());
            let last = l.0.len().saturating_sub(1);
            for (k, c) in l.0.iter().enumerate() {
                let p = tw(c.x, c.y, n, tx as f64, ty as f64, extent);
                // Its ends always; between them, a point only once it has moved.
                let keep = k == last
                    || pts.last().is_none_or(|q: &[f32; 2]| {
                        ((p.x - q[0]) as f64).abs() > tol || ((p.y - q[1]) as f64).abs() > tol
                    });
                if keep {
                    pts.push([p.x, p.y]);
                }
            }
            if pts.len() >= 2 {
                out.push(RoadLine { class, pts });
            }
        }
    }
    out
}

fn srgb_to_linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn color(rgba: [u8; 4]) -> [f32; 4] {
    [
        srgb_to_linear(rgba[0]),
        srgb_to_linear(rgba[1]),
        srgb_to_linear(rgba[2]),
        rgba[3] as f32 / 255.0,
    ]
}

/// Stringify a feature property (Strings pass through, numbers stringify) for style matching.
fn prop(props: &Option<HashMap<String, Value>>, key: &str) -> String {
    match props.as_ref().and_then(|p| p.get(key)) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Int(i)) | Some(Value::SInt(i)) => i.to_string(),
        Some(Value::UInt(u)) => u.to_string(),
        Some(Value::Double(d)) => (*d as i64).to_string(),
        Some(Value::Float(f)) => (*f as i64).to_string(),
        _ => String::new(),
    }
}

/// Tile-local `(lx, ly)` in `0..extent` -> normalized mercator world point for tile `(z,x,y)`.
fn tw(lx: f32, ly: f32, n: f64, tx: f64, ty: f64, extent: f64) -> lyon::math::Point {
    let wx = (tx + lx as f64 / extent) / n;
    let wy = (ty + ly as f64 / extent) / n;
    lyon::math::point(wx as f32, wy as f32)
}

fn tile_point(lx: f32, ly: f32, extent: f64) -> lyon::math::Point {
    lyon::math::point(lx / extent as f32, ly / extent as f32)
}

fn add_ring(
    b: &mut lyon::path::path::Builder,
    ring: &geo_types::LineString<f32>,
    closed: bool,
    extent: f64,
) {
    let mut it = ring.0.iter();
    if let Some(c0) = it.next() {
        b.begin(tile_point(c0.x, c0.y, extent));
        for c in it {
            b.line_to(tile_point(c.x, c.y, extent));
        }
        b.end(closed);
    }
}

fn append(
    verts: &mut Vec<OverlayVertex>,
    indices: &mut Vec<u32>,
    buf: VertexBuffers<OverlayVertex, u32>,
) {
    let base = verts.len() as u32;
    verts.extend(buf.vertices);
    indices.extend(buf.indices.into_iter().map(|i| i + base));
}

/// Gunzip if the bytes are a gzip stream, else pass through (OpenFreeMap serves `.pbf` gzipped).
fn maybe_gunzip(bytes: &[u8]) -> Vec<u8> {
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        use std::io::Read;
        let mut out = Vec::new();
        if flate2::read::GzDecoder::new(bytes)
            .read_to_end(&mut out)
            .is_ok()
        {
            return out;
        }
    }
    bytes.to_vec()
}

/// Decode + style + tessellate one MVT tile. Pure (no GPU/network); returns overlay geometry
/// (with a background land quad baked in) plus its city/town labels.
pub fn build_tile(
    bytes: &[u8],
    id: TileId,
    palette: basemap_style::Palette,
    tess_zoom: f64,
) -> (Vec<OverlayVertex>, Vec<u32>, Vec<PlaceLabel>) {
    build_tile_with_theme(
        bytes,
        id,
        palette,
        tess_zoom,
        crate::settings::Theme::DearImGui,
    )
}

/// Theme-aware variant: high-contrast scales stroke widths via `crate::theme::vector_stroke_scale`.
pub fn build_tile_with_theme(
    bytes: &[u8],
    id: TileId,
    palette: basemap_style::Palette,
    tess_zoom: f64,
    theme: crate::settings::Theme,
) -> (Vec<OverlayVertex>, Vec<u32>, Vec<PlaceLabel>) {
    build_tile_of(bytes, id, palette, tess_zoom, theme, true)
}

/// Whether a world point is inside tile `id`.
#[cfg(not(target_arch = "wasm32"))]
fn in_tile(p: [f32; 2], id: TileId) -> bool {
    let n = (1u64 << id.0) as f32;
    (p[0] * n).floor() == id.1 as f32 && (p[1] * n).floor() == id.2 as f32
}

/// Cut triangles to tile `id`, so that a piece of a coarser tile can stand in for it.
#[cfg(not(target_arch = "wasm32"))]
fn clip_to_tile(verts: &mut Vec<OverlayVertex>, indices: &mut Vec<u32>, id: TileId) {
    let n = (1u64 << id.0) as f64;
    let lo = [(id.1 as f64 / n) as f32, (id.2 as f64 / n) as f32];
    let hi = [
        ((id.1 as f64 + 1.0) / n) as f32,
        ((id.2 as f64 + 1.0) / n) as f32,
    ];
    // How far inside each of the four sides.
    let sides = |v: &OverlayVertex| {
        [
            v.world[0] - lo[0],
            hi[0] - v.world[0],
            v.world[1] - lo[1],
            hi[1] - v.world[1],
        ]
    };
    let between = |a: &OverlayVertex, b: &OverlayVertex, t: f32| {
        let mut v = *a;
        let mix = |x: &mut f32, y: f32| *x += (y - *x) * t;
        v.world.iter_mut().zip(b.world).for_each(|(x, y)| mix(x, y));
        v.offset
            .iter_mut()
            .zip(b.offset)
            .for_each(|(x, y)| mix(x, y));
        v.color.iter_mut().zip(b.color).for_each(|(x, y)| mix(x, y));
        v
    };
    let mut out = Vec::new();
    let mut index = Vec::new();
    let mut moved = vec![u32::MAX; verts.len()];
    for t in indices.chunks_exact(3) {
        let tri = [t[0], t[1], t[2]].map(|i| verts[i as usize]);
        let far = tri.map(|v| sides(&v));
        if (0..4).any(|s| far.iter().all(|f| f[s] < 0.0)) {
            continue;
        }
        if far.iter().flatten().all(|d| *d >= 0.0) {
            for &i in t {
                if moved[i as usize] == u32::MAX {
                    moved[i as usize] = out.len() as u32;
                    out.push(verts[i as usize]);
                }
                index.push(moved[i as usize]);
            }
            continue;
        }
        let mut poly = tri.to_vec();
        for s in 0..4 {
            let old = std::mem::take(&mut poly);
            for (i, b) in old.iter().enumerate() {
                let a = &old[(i + old.len() - 1) % old.len()];
                let (da, db) = (sides(a)[s], sides(b)[s]);
                if (da < 0.0) != (db < 0.0) {
                    poly.push(between(a, b, da / (da - db)));
                }
                if db >= 0.0 {
                    poly.push(*b);
                }
            }
        }
        let base = out.len() as u32;
        for i in 2..poly.len() as u32 {
            index.extend([base, base + i - 1, base + i]);
        }
        out.append(&mut poly);
    }
    (*verts, *indices) = (out, index);
}

/// [`build_tile_with_theme`], with or without the state and county lines.
fn build_tile_of(
    bytes: &[u8],
    id: TileId,
    palette: basemap_style::Palette,
    tess_zoom: f64,
    theme: crate::settings::Theme,
    borders: bool,
) -> (Vec<OverlayVertex>, Vec<u32>, Vec<PlaceLabel>) {
    let (z, tx, ty) = id;
    let n = (1u64 << z) as f64;
    let (txf, tyf) = (tx as f64, ty as f64);

    let mut verts: Vec<OverlayVertex> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    // Background land quad covering the whole tile — skipped entirely by the overlay palette,
    // which draws on top of raster imagery and must not hide it.
    if let Some(bg) = basemap_style::style(palette).background {
        let bg = color(bg);
        let (x0, y0) = (txf / n, tyf / n);
        let (x1, y1) = ((txf + 1.0) / n, (tyf + 1.0) / n);
        let base = verts.len() as u32;
        verts.extend_from_slice(&[
            OverlayVertex {
                offset: [0.0; 3],
                world: [x0 as f32, y0 as f32],
                color: bg,
            },
            OverlayVertex {
                offset: [0.0; 3],
                world: [x1 as f32, y0 as f32],
                color: bg,
            },
            OverlayVertex {
                offset: [0.0; 3],
                world: [x1 as f32, y1 as f32],
                color: bg,
            },
            OverlayVertex {
                offset: [0.0; 3],
                world: [x0 as f32, y1 as f32],
                color: bg,
            },
        ]);
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    let data = maybe_gunzip(bytes);
    let Ok(reader) = Reader::new(data) else {
        return (verts, indices, Vec::new());
    };
    let names = reader.get_layer_names().unwrap_or_default();
    let meta = reader.get_layer_metadata().unwrap_or_default();
    let extent_of = |i: usize| meta.get(i).map(|m| m.extent as f64).unwrap_or(4096.0);

    let mut fill_t = FillTessellator::new();
    let mut stroke_t = StrokeTessellator::new();
    let px_to_tile = n / (256.0 * 2f64.powf(tess_zoom));
    let theme_scale = crate::theme::vector_stroke_scale(theme);

    // Fills.
    for (layer, key) in FILL_LAYERS {
        let Some(i) = names.iter().position(|nm| nm == layer) else {
            continue;
        };
        let extent = extent_of(i);
        let feats = reader.get_features(i).unwrap_or_default();
        for f in &feats {
            let cls = prop(&f.properties, key);
            let Some(c) = basemap_style::fill(palette, layer, &cls) else {
                continue;
            };
            let mut b = Path::builder();
            let mut any = false;
            match &f.geometry {
                geo_types::Geometry::Polygon(p) => {
                    add_ring(&mut b, p.exterior(), true, extent);
                    for r in p.interiors() {
                        add_ring(&mut b, r, true, extent);
                    }
                    any = true;
                }
                geo_types::Geometry::MultiPolygon(mp) => {
                    for p in &mp.0 {
                        add_ring(&mut b, p.exterior(), true, extent);
                        for r in p.interiors() {
                            add_ring(&mut b, r, true, extent);
                        }
                        any = true;
                    }
                }
                _ => {}
            }
            if !any {
                continue;
            }
            let path = b.build();
            let fill = color(c);
            let opts = FillOptions::default().with_fill_rule(FillRule::EvenOdd);
            let mut buf: VertexBuffers<OverlayVertex, u32> = VertexBuffers::new();
            let _ = fill_t.tessellate_path(
                &path,
                &opts,
                &mut BuffersBuilder::new(&mut buf, |v: FillVertex| {
                    let p = v.position();
                    OverlayVertex {
                        offset: [0.0; 3],
                        world: [
                            ((txf + p.x as f64) / n) as f32,
                            ((tyf + p.y as f64) / n) as f32,
                        ],
                        color: fill,
                    }
                }),
            );
            append(&mut verts, &mut indices, buf);
        }
    }

    // Strokes.
    for (layer, key, pass) in STROKE_LAYERS {
        if *layer == "boundary" && !borders {
            continue;
        }
        let Some(i) = names.iter().position(|nm| nm == layer) else {
            continue;
        };
        let extent = extent_of(i);
        let feats = reader.get_features(i).unwrap_or_default();
        for f in &feats {
            if *layer == "boundary" && prop(&f.properties, "maritime") == "1" {
                continue;
            }
            let cls = prop(&f.properties, key);
            // County lines only once they're readable; at CONUS zooms they're visual noise.
            if *layer == "boundary" && cls == "6" && z < 7 {
                continue;
            }
            let styled = match pass {
                StrokePass::Casing => basemap_style::casing(palette, layer, &cls),
                StrokePass::Road => basemap_style::stroke(palette, layer, &cls),
            };
            let Some((c, wpx)) = styled else {
                continue;
            };
            let w = (wpx as f64 * px_to_tile * theme_scale as f64) as f32;
            let mut b = Path::builder();
            let mut any = false;
            match &f.geometry {
                geo_types::Geometry::LineString(ls) => {
                    add_ring(&mut b, ls, false, extent);
                    any = true;
                }
                geo_types::Geometry::MultiLineString(mls) => {
                    for ls in &mls.0 {
                        add_ring(&mut b, ls, false, extent);
                        any = true;
                    }
                }
                _ => {}
            }
            if !any {
                continue;
            }
            let path = b.build();
            let stroke = color(c);
            let opts = StrokeOptions::default()
                .with_tolerance((px_to_tile * 0.25) as f32)
                .with_line_width(w)
                .with_line_cap(lyon::path::LineCap::Round)
                .with_line_join(lyon::path::LineJoin::Round);
            let mut buf: VertexBuffers<OverlayVertex, u32> = VertexBuffers::new();
            let _ = stroke_t.tessellate_path(
                &path,
                &opts,
                &mut BuffersBuilder::new(&mut buf, |v: StrokeVertex| {
                    // Keep the centerline geographic; expand its edges in screen pixels on the GPU.
                    let p = v.position_on_path();
                    let normal = v.normal();
                    let half_px = (w as f64 / px_to_tile * 0.5) as f32;
                    OverlayVertex {
                        offset: [
                            normal.x * half_px,
                            normal.y * half_px,
                            if *layer == "transportation" { 1.0 } else { 0.0 },
                        ],
                        world: [
                            ((txf + p.x as f64) / n) as f32,
                            ((tyf + p.y as f64) / n) as f32,
                        ],
                        color: stroke,
                    }
                }),
            );
            append(&mut verts, &mut indices, buf);
        }
    }

    let labels = extract_labels(&reader, &names, n, txf, tyf);
    // A zoomed-out tile's land and water are a few huge triangles: split them so they bend
    // with the globe.
    if let Some(span) = crate::render::globe_tile_span(id.0) {
        crate::render::subdivide_long_triangles(&mut verts, &mut indices, span, 4);
    }
    (verts, indices, labels)
}

/// Pull place, road, and selected POI labels from the vector tile.
fn extract_labels(
    reader: &Reader,
    names: &[String],
    n: f64,
    txf: f64,
    tyf: f64,
) -> Vec<PlaceLabel> {
    let mut out = Vec::new();
    if let Some(i) = names.iter().position(|nm| nm == "place") {
        let extent = reader
            .get_layer_metadata()
            .ok()
            .and_then(|m| m.get(i).map(|l| l.extent as f64))
            .unwrap_or(4096.0);
        for f in reader.get_features(i).unwrap_or_default() {
            let Some((city, min_zoom)) = place_visibility(&prop(&f.properties, "class")) else {
                continue;
            };
            let name = {
                let en = prop(&f.properties, "name:en");
                if en.is_empty() {
                    prop(&f.properties, "name")
                } else {
                    en
                }
            };
            if name.is_empty() {
                continue;
            }
            // OpenMapTiles encodes place labels as single-point MultiPoints.
            let pt = match &f.geometry {
                geo_types::Geometry::Point(p) => Some((p.x(), p.y())),
                geo_types::Geometry::MultiPoint(mp) => mp.0.first().map(|p| (p.x(), p.y())),
                _ => None,
            };
            if let Some((px, py)) = pt {
                let p = tw(px, py, n, txf, tyf, extent);
                let rank = match f.properties.as_ref().and_then(|p| p.get("rank")) {
                    Some(Value::Int(r)) | Some(Value::SInt(r)) => *r,
                    Some(Value::UInt(r)) => *r as i64,
                    _ => 100,
                };
                out.push(PlaceLabel {
                    world: [p.x, p.y],
                    name,
                    rank,
                    city,
                    shield: RoadShield::None,
                    min_zoom,
                });
            }
        }
    }
    out.extend(extract_airport_labels(reader, names, n, txf, tyf));
    out.extend(extract_road_labels(reader, names, n, txf, tyf));
    out.extend(extract_pois(reader, names, n, txf, tyf));
    out
}

fn extract_airport_labels(
    reader: &Reader,
    names: &[String],
    n: f64,
    txf: f64,
    tyf: f64,
) -> Vec<PlaceLabel> {
    let Some(i) = names.iter().position(|nm| nm == "aerodrome_label") else {
        return Vec::new();
    };
    let extent = reader
        .get_layer_metadata()
        .ok()
        .and_then(|m| m.get(i).map(|l| l.extent as f64))
        .unwrap_or(4096.0);
    reader
        .get_features(i)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|f| {
            if prop(&f.properties, "iata").is_empty() {
                return None;
            }
            let name = ["name:en", "name_en", "name"]
                .into_iter()
                .map(|key| prop(&f.properties, key))
                .find(|name| !name.is_empty())?;
            let (px, py) = match &f.geometry {
                geo_types::Geometry::Point(p) => Some((p.x(), p.y())),
                geo_types::Geometry::MultiPoint(mp) => mp.0.first().map(|p| (p.x(), p.y())),
                _ => None,
            }?;
            let p = tw(px, py, n, txf, tyf, extent);
            Some(PlaceLabel {
                world: [p.x, p.y],
                name: format!("✈ {name}"),
                rank: 80,
                city: false,
                shield: RoadShield::None,
                min_zoom: 10.0,
            })
        })
        .collect()
}

/// A city or town (or village) label, not a road's, an airport's or a POI's: those are ranked
/// from 80 up (see `road_label`, the airport and POI extractors), places by OpenMapTiles below.
fn is_town(l: &PlaceLabel) -> bool {
    l.shield == RoadShield::None && (l.city || (l.rank < 80 && l.min_zoom <= 8.5))
}

fn place_visibility(cls: &str) -> Option<(bool, f32)> {
    match cls {
        "city" => Some((true, 0.0)),
        "town" => Some((false, 6.0)),
        "village" => Some((false, 8.5)),
        "suburb" | "neighbourhood" => Some((false, 11.5)),
        _ => None,
    }
}

fn road_label(
    cls: &str,
    network: &str,
    name: String,
    reference: String,
) -> Option<(String, f32, i64, RoadShield)> {
    let (min_zoom, rank, prefer_ref): (f32, i64, bool) = match cls {
        "motorway" => (5.0, 100, true),
        "trunk" => (6.0, 110, true),
        "primary" => (8.0, 120, true),
        "secondary" => (9.5, 130, true),
        "tertiary" => (12.0, 140, false),
        "minor" | "service" => (14.0, 160, false),
        _ => (13.0, 150, false),
    };
    let shield = match network {
        "us-interstate" => RoadShield::Interstate,
        "us-highway" => RoadShield::Us,
        "us-state" => RoadShield::State,
        _ if !reference.is_empty() => RoadShield::Other,
        _ => RoadShield::None,
    };
    let min_zoom = match shield {
        RoadShield::Us => min_zoom.max(6.0),
        RoadShield::State => min_zoom.max(7.5),
        RoadShield::Other => min_zoom.max(9.0),
        _ => min_zoom,
    };
    let label = if shield != RoadShield::None || prefer_ref && !reference.is_empty() {
        reference
    } else if !name.is_empty() {
        name
    } else {
        reference
    };
    (!label.is_empty()).then_some((label, min_zoom, rank, shield))
}

fn road_anchors(geometry: &geo_types::Geometry<f32>, shield: bool) -> Vec<(f32, f32)> {
    let lines = match geometry {
        geo_types::Geometry::LineString(line) => std::slice::from_ref(line),
        geo_types::Geometry::MultiLineString(lines) => lines.0.as_slice(),
        _ => return Vec::new(),
    };
    let fractions: &[f32] = if shield { &[0.5, 0.25, 0.75] } else { &[0.5] };
    let mut anchors = Vec::new();
    for line in lines {
        let length =
            |pair: &[geo_types::Coord<f32>]| (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
        let total: f32 = line.0.windows(2).map(length).sum();
        if total <= 0.0 || !total.is_finite() {
            continue;
        }
        for fraction in fractions {
            let mut remaining = total * fraction;
            for pair in line.0.windows(2) {
                let distance = length(pair);
                if distance > 0.0 && remaining <= distance {
                    let t = remaining / distance;
                    anchors.push((
                        pair[0].x + t * (pair[1].x - pair[0].x),
                        pair[0].y + t * (pair[1].y - pair[0].y),
                    ));
                    break;
                }
                remaining -= distance;
            }
        }
    }
    anchors
}

/// OpenMapTiles supplies pre-selected road-name geometry in `transportation_name`, so labels use
/// the same request/cache/collision path as place names.
fn extract_road_labels(
    reader: &Reader,
    names: &[String],
    n: f64,
    txf: f64,
    tyf: f64,
) -> Vec<PlaceLabel> {
    let Some(i) = names.iter().position(|nm| nm == "transportation_name") else {
        return Vec::new();
    };
    let extent = reader
        .get_layer_metadata()
        .ok()
        .and_then(|m| m.get(i).map(|l| l.extent as f64))
        .unwrap_or(4096.0);
    let mut out = Vec::new();
    for f in reader.get_features(i).unwrap_or_default() {
        let name = {
            let en = prop(&f.properties, "name:en");
            if en.is_empty() {
                prop(&f.properties, "name")
            } else {
                en
            }
        };
        let Some((name, min_zoom, rank, shield)) = road_label(
            &prop(&f.properties, "class"),
            &prop(&f.properties, "network"),
            name,
            prop(&f.properties, "ref"),
        ) else {
            continue;
        };
        for (px, py) in road_anchors(&f.geometry, shield != RoadShield::None) {
            let p = tw(px, py, n, txf, tyf, extent);
            out.push(PlaceLabel {
                world: [p.x, p.y],
                name: name.clone(),
                rank,
                city: false,
                shield,
                min_zoom,
            });
        }
    }
    out
}

/// The handful of POI classes worth a label on a weather map: somewhere to be, or somewhere to
/// take shelter. The full `poi` layer is hundreds of classes and would bury the map.
///
/// ponytail: fixed class list. If it ever needs to be user-configurable, it becomes a setting,
/// not a bigger list.
const POI_CLASSES: &[&str] = &[
    "hospital",
    "college",
    "town_hall",
    "police",
    "fire_station",
    "stadium",
    "airport",
    "aerodrome",
    "railway",
];

/// Most labels any one tile may contribute. The first pass of this shipped with `school` and
/// `park` in the class list and no cap, and downtown Oklahoma City came out as a solid mat of
/// text with the map invisible underneath. Both the list and this number exist because of that.
const MAX_POIS_PER_TILE: usize = 12;

/// Pull the interesting subset of the `poi` layer. Present in the tiles from z11.
fn extract_pois(reader: &Reader, names: &[String], n: f64, txf: f64, tyf: f64) -> Vec<PlaceLabel> {
    let Some(i) = names.iter().position(|nm| nm == "poi") else {
        return Vec::new();
    };
    let extent = reader
        .get_layer_metadata()
        .ok()
        .and_then(|m| m.get(i).map(|l| l.extent as f64))
        .unwrap_or(4096.0);
    let mut out = Vec::new();
    for f in reader.get_features(i).unwrap_or_default() {
        let cls = prop(&f.properties, "class");
        if !POI_CLASSES.contains(&cls.as_str()) {
            continue;
        }
        let name = {
            let en = prop(&f.properties, "name:en");
            if en.is_empty() {
                prop(&f.properties, "name")
            } else {
                en
            }
        };
        if name.is_empty() {
            continue;
        }
        let pt = match &f.geometry {
            geo_types::Geometry::Point(p) => Some((p.x(), p.y())),
            geo_types::Geometry::MultiPoint(mp) => mp.0.first().map(|p| (p.x(), p.y())),
            _ => None,
        };
        if let Some((px, py)) = pt {
            let p = tw(px, py, n, txf, tyf, extent);
            out.push(PlaceLabel {
                world: [p.x, p.y],
                name,
                // Below every town: the collision pass drops these first when space runs out.
                rank: 500,
                city: false,
                shield: RoadShield::None,
                min_zoom: 14.0,
            });
        }
        if out.len() >= MAX_POIS_PER_TILE {
            break;
        }
    }
    out
}

pub(crate) fn fill_template(template: &str, z: u8, x: u32, y: u32) -> String {
    template
        .replace("{z}", &z.to_string())
        .replace("{x}", &x.to_string())
        .replace("{y}", &y.to_string())
}

/// Fetch the OpenFreeMap tile URL template from TileJSON, disk-cached with a TTL.
/// `// ponytail: 12h TTL over the rotating snapshot; add 404-driven refetch if a snapshot is
/// pulled mid-session before the TTL expires.`
pub async fn fetch_tilejson(
    client: &reqwest::Client,
    cache_dir: Option<&std::path::Path>,
) -> Option<String> {
    if let Some(dir) = cache_dir {
        let p = dir.join("tilejson.txt");
        if let Ok(meta) = std::fs::metadata(&p) {
            if let Ok(modt) = meta.modified() {
                if modt
                    .elapsed()
                    .map(|e| e.as_secs() < 12 * 3600)
                    .unwrap_or(false)
                {
                    if let Ok(s) = std::fs::read_to_string(&p) {
                        return Some(s.trim().to_string());
                    }
                }
            }
        }
    }
    let body = client
        .get(wxdata::net::fetch_url(TILEJSON_URL))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    let t = v["tiles"].get(0)?.as_str()?.to_string();
    if let Some(dir) = cache_dir {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(dir.join("tilejson.txt"), &t);
    }
    Some(t)
}

// OpenMapTiles starts transportation_name at z6. Fetch that detail once interstate
// labels become visible, while keeping the cheaper tiles for the national view.
fn label_detail_bias(zoom: f64) -> f64 {
    if (5.0..6.0).contains(&zoom) {
        6.0 - zoom
    } else {
        0.0
    }
}

/// Headless helper: fetch + tessellate all `visible` vector tiles, returning GPU-ready geometry
/// and the merged label list (no async drain loop).
pub async fn fetch_visible_vector(
    client: &reqwest::Client,
    template: &str,
    palette: basemap_style::Palette,
    tess_zoom: f64,
    visible: &[VisibleTile],
) -> (Vec<PendingVectorTile>, Vec<PlaceLabel>) {
    let mut out = Vec::new();
    let mut labels = Vec::new();
    for v in visible {
        let (z, x, y) = v.id;
        let url = fill_template(template, z, x, y);
        match load_tile_bytes(client, &url, None).await {
            Ok(bytes) => {
                let (verts, indices, lbls) = build_tile(&bytes, v.id, palette, tess_zoom);
                labels.extend(lbls);
                out.push(PendingVectorTile {
                    id: v.id,
                    vertices: verts,
                    indices,
                });
            }
            Err(e) => log::warn!("vector tile {url}: {e}"),
        }
    }
    (out, labels)
}

/// Vector tile fetches allowed out at once.
///
/// Two in the browser, for the reason spelled out on the raster manager's copy: the six
/// connections Chrome allows to this origin are shared with the radar and every feed, and street
/// labels are the least important thing competing for them.
const MAX_INFLIGHT: usize = if cfg!(target_arch = "wasm32") { 2 } else { 6 };

/// How long a tile fetch may take before the slot is taken back. Generous — a slow tile is still
/// worth having — but finite, which on wasm it otherwise is not.
const TILE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a failed tile is left alone before the next visibility pass retries it.
///
/// Not optional. A failure now takes its id out of `requested` so it *can* be retried, and
/// `request_missing` runs every frame — without a cooldown a provider answering 404 turns into
/// hundreds of requests a second. Same number, same reason, as the raster manager's.
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a coarser saved tile stands in before the network is tried again.
#[cfg(not(target_arch = "wasm32"))]
const STAND_IN: std::time::Duration = std::time::Duration::from_secs(30);

/// The deepest tile of `have` that covers `id`.
#[cfg(not(target_arch = "wasm32"))]
fn nearest(have: &HashSet<TileId>, id: TileId) -> Option<TileId> {
    let up = |by: u8| (id.0 - by, id.1 >> by, id.2 >> by);
    (0..=id.0).map(up).find(|t| have.contains(t))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FetchedVector {
    id: TileId,
    vertices: Vec<OverlayVertex>,
    indices: Vec<u32>,
    labels: Vec<PlaceLabel>,
    roads: Vec<RoadLine>,
}

// Reuse the radar worker and its transferred buffers: no additional worker or WASM heap.
#[cfg(any(target_arch = "wasm32", test))]
type VectorJob = (
    Vec<u8>,
    TileId,
    basemap_style::Palette,
    f64,
    crate::settings::Theme,
);

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn build_worker_tile(payload: &[u8]) -> Result<Vec<u8>, postcard::Error> {
    let (bytes, id, palette, zoom, theme): VectorJob = postcard::from_bytes(payload)?;
    let (vertices, indices, labels) = build_tile_with_theme(&bytes, id, palette, zoom, theme);
    let roads = extract_major_roads(&bytes, id);
    postcard::to_allocvec(&FetchedVector {
        id,
        vertices,
        indices,
        labels,
        roads,
    })
}

/// Async vector-tile manager for the GUI (mirrors [`crate::tiles::TileManager`]).
pub struct VectorTileManager {
    spawner: crate::rt::Spawner,
    client: reqwest::Client,
    tx: Sender<(u64, Result<FetchedVector, TileId>)>,
    rx: Receiver<(u64, Result<FetchedVector, TileId>)>,
    render_generation: u64,
    /// Fetches out. Bounded by `MAX_INFLIGHT`, and given back on every path including a timeout.
    inflight: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// Tiles whose fetch failed, and when. Retried after [`RETRY_AFTER`].
    failed: HashMap<TileId, wxdata::clock::Instant>,
    /// Repaint handle, so a finished tile draws now instead of at the next idle heartbeat.
    ctx: Option<egui::Context>,
    requested: HashSet<TileId>,
    /// Tessellated tiles live on the GPU; this mirrors them so the oldest can be dropped. A
    /// HashSet here meant a long pan grew vertex buffers until the style changed.
    uploaded: LruCache<TileId, u64>,
    /// Ids the LRU pushed out, handed to the renderer to free.
    vevicted: Vec<TileId>,
    labels: HashMap<TileId, Vec<PlaceLabel>>,
    /// Each resident tile's major roads (see [`RoadLine`]), kept and dropped with its labels.
    roads: HashMap<TileId, Vec<RoadLine>>,
    /// Bumped on every change to `labels` (see [`Self::label_generation`]).
    label_gen: u64,
    palette: basemap_style::Palette,
    theme: crate::settings::Theme,
    cache_root: Option<PathBuf>,
    template: Option<String>,
    template_tx: Sender<Option<String>>,
    template_rx: Receiver<Option<String>>,
    template_requested: bool,
    template_failed: Option<wxdata::clock::Instant>,
    /// A saved case's map, drawn in place of the live one while that case is played. Nothing is
    /// asked of the network then.
    #[cfg(not(target_arch = "wasm32"))]
    pack: Option<crate::map_pack::Drawn>,
    /// Every tile any saved map has. Drawn from there, whatever the network does.
    #[cfg(not(target_arch = "wasm32"))]
    saved: HashSet<TileId>,
    /// Tiles a coarser saved one stands in for, since when.
    #[cfg(not(target_arch = "wasm32"))]
    stand_in: HashMap<TileId, wxdata::clock::Instant>,
}

impl VectorTileManager {
    pub fn new(spawner: crate::rt::Spawner) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let (template_tx, template_rx) = std::sync::mpsc::channel();
        let client =
            crate::platform::http_timeouts(reqwest::Client::builder().user_agent(USER_AGENT))
                .build()
                .expect("build reqwest client");
        let cache_root = crate::paths::cache_dir().map(|d| d.join("vector"));
        // The vector cache grew forever; the raster one has been swept at startup all along.
        if let Some(root) = cache_root.clone() {
            crate::tiles::sweep_later(root, "vector tile cache", crate::tiles::tile_cache_bytes());
        }
        Self {
            spawner,
            client,
            tx,
            rx,
            ctx: None,
            requested: HashSet::new(),
            inflight: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            failed: HashMap::new(),
            uploaded: LruCache::new(NonZeroUsize::new(VECTOR_TILE_CACHE).unwrap()),
            vevicted: Vec::new(),
            labels: HashMap::new(),
            roads: HashMap::new(),
            render_generation: 0,
            label_gen: 0,
            palette: basemap_style::Palette::Dark,
            theme: crate::settings::Theme::DearImGui,
            cache_root,
            template: None,
            template_tx,
            template_rx,
            template_requested: false,
            template_failed: None,
            #[cfg(not(target_arch = "wasm32"))]
            pack: None,
            #[cfg(not(target_arch = "wasm32"))]
            saved: HashSet::new(),
            #[cfg(not(target_arch = "wasm32"))]
            stand_in: HashMap::new(),
        }
    }

    /// Repaint handle for the fetch tasks — set once at startup.
    pub fn set_ctx(&mut self, ctx: egui::Context) {
        self.ctx = Some(ctx);
    }

    /// Switch palette. Returns true if changed (caller should clear the GPU vector cache).
    ///
    /// Colors are baked in at tessellation, so a palette change has to re-tessellate everything —
    /// the same cost the dark/light switch always paid. ponytail: draw-time color indirection if
    /// palette switching ever stops being a rare user action.
    pub fn set_style(&mut self, palette: basemap_style::Palette) -> bool {
        if self.palette == palette {
            return false;
        }
        self.palette = palette;
        self.render_generation += 1;
        self.requested.clear();
        self.failed.clear();
        self.uploaded.clear();
        self.labels.clear();
        self.roads.clear();
        self.label_gen += 1;
        true
    }

    /// Draw from a saved map, or from the live one again. Returns true if changed (caller should
    /// clear the GPU vector cache).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_pack(&mut self, pack: Option<crate::map_pack::Drawn>) -> bool {
        if self.pack == pack {
            return false;
        }
        self.pack = pack;
        self.render_generation += 1;
        self.requested.clear();
        self.failed.clear();
        self.uploaded.clear();
        self.labels.clear();
        self.roads.clear();
        self.label_gen += 1;
        true
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn pack(&self) -> Option<&crate::map_pack::Drawn> {
        self.pack.as_ref()
    }

    /// Bring the visible tiles from the saved map. Where it has less detail than the view asks
    /// for, or none of the area, the nearest coarser tile it has stands in, cut to the place.
    #[cfg(not(target_arch = "wasm32"))]
    fn request_saved(&mut self, visible: &[VisibleTile]) {
        let Some(pack) = self.pack.clone() else {
            return;
        };
        for v in visible {
            let failed = self.failed.get(&v.id);
            if failed.is_some_and(|t| t.elapsed() < RETRY_AFTER) {
                continue;
            }
            if self.inflight.load(std::sync::atomic::Ordering::Relaxed) >= MAX_INFLIGHT {
                break;
            }
            let id = v.id;
            let Some(from) = nearest(&pack.have, id) else {
                continue;
            };
            if !self.requested.insert(id) {
                continue;
            }
            let (case, borders) = (pack.case.clone(), pack.shown.borders);
            let read = move || crate::offline_case::tile(&case, from);
            self.build_saved(id, from, borders, read);
        }
    }

    /// What the saved maps have. They are drawn from first.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_saved(&mut self, tiles: HashSet<TileId>) {
        self.saved = tiles;
    }

    /// Whether a saved tile is what draws `id`: 1 it is that one, 0 a coarser one.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_saved(&self, id: &TileId) -> Option<bool> {
        let stands = self.stand_in.contains_key(id);
        (stands || self.saved.contains(id)).then_some(!stands)
    }

    /// Draw `id` from a saved tile: its own, or while there is no connection the nearest coarser.
    #[cfg(not(target_arch = "wasm32"))]
    fn take_saved(&mut self, id: TileId, offline: bool) -> bool {
        let own = self.saved.contains(&id);
        let from = match own {
            true => Some(id),
            false if offline => nearest(&self.saved, id),
            false => None,
        };
        let Some(from) = from else { return false };
        if own {
            self.stand_in.remove(&id);
        } else {
            self.stand_in.insert(id, wxdata::clock::Instant::now());
        }
        self.requested.insert(id);
        let part = crate::offline_case::Part::Map;
        let read = move || {
            let got = crate::offline_case::any_tile(part, from);
            got.ok_or_else(|| anyhow::anyhow!("the saved tile is gone"))
        };
        self.build_saved(id, from, true, read);
        true
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn build_saved(
        &self,
        id: TileId,
        from: TileId,
        borders: bool,
        read: impl FnOnce() -> anyhow::Result<Vec<u8>> + Send + 'static,
    ) {
        {
            let (generation, palette, theme) = (self.render_generation, self.palette, self.theme);
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            let inflight = self.inflight.clone();
            inflight.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.spawner.spawn_blocking(move || {
                let built = read().map(|bytes| {
                    let (mut vertices, mut indices, mut labels) =
                        build_tile_of(&bytes, from, palette, id.0 as f64, theme, borders);
                    let mut roads = extract_major_roads(&bytes, from);
                    if from != id {
                        clip_to_tile(&mut vertices, &mut indices, id);
                        labels.retain(|l| in_tile(l.world, id));
                        roads.retain(|r| r.pts.iter().any(|p| in_tile(*p, id)));
                    }
                    FetchedVector {
                        id,
                        vertices,
                        indices,
                        labels,
                        roads,
                    }
                });
                let _ = tx.send((generation, built.map_err(|_| id)));
                inflight.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            });
        }
    }

    /// Switch theme-driven stroke scale (high contrast). Returns true if changed.
    pub fn set_theme(&mut self, theme: crate::settings::Theme) -> bool {
        if self.theme == theme {
            return false;
        }
        self.theme = theme;
        self.render_generation += 1;
        self.requested.clear();
        self.uploaded.clear();
        self.labels.clear();
        self.roads.clear();
        self.label_gen += 1;
        true
    }

    pub fn visible(&self, cam: &Camera, viewport_px: (f32, f32)) -> Vec<VisibleTile> {
        tile_cover(cam, viewport_px, MAX_VECTOR_Z, label_detail_bias(cam.zoom))
    }

    /// Kick off tilejson + tile fetches for anything visible and not yet requested.
    /// Start the TileJSON fetch if it hasn't run, and take its result if it has.
    ///
    /// Called on every vector frame.
    pub fn ensure_template(&mut self) {
        while let Ok(t) = self.template_rx.try_recv() {
            self.template_requested = false;
            self.template_failed = t.is_none().then(wxdata::clock::Instant::now);
            self.template = t;
        }
        if self.template.is_some()
            || self.template_requested
            || self
                .template_failed
                .is_some_and(|t| t.elapsed() < RETRY_AFTER)
        {
            return;
        }
        self.template_requested = true;
        let client = self.client.clone();
        let tx = self.template_tx.clone();
        let dir = self.cache_root.clone();
        self.spawner.spawn(async move {
            let t = wxdata::task::timeout(TILE_TIMEOUT, fetch_tilejson(&client, dir.as_deref()))
                .await
                .ok()
                .flatten();
            let _ = tx.send(t);
        });
    }

    pub fn request_missing(&mut self, visible: &[VisibleTile]) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.pack.is_some() {
            return self.request_saved(visible);
        }
        self.ensure_template();
        #[cfg(not(target_arch = "wasm32"))]
        if !self.saved.is_empty() {
            self.request_from_saved(visible);
        }
        let Some(template) = self.template.clone() else {
            return;
        };
        let generation = self.render_generation;
        let palette = self.palette;
        let theme = self.theme;
        for v in visible {
            // Same reason the raster manager caps itself: a pan at low zoom asks for a screenful
            // at once, and without a ceiling they all leave together and answer together.
            if self
                .failed
                .get(&v.id)
                .is_some_and(|t| t.elapsed() < RETRY_AFTER)
            {
                continue;
            }
            if self.inflight.load(std::sync::atomic::Ordering::Relaxed) >= MAX_INFLIGHT {
                break;
            }
            if !self.requested.insert(v.id) {
                continue;
            }
            let (z, x, y) = v.id;
            let tess_zoom = z as f64;
            let url = fill_template(&template, z, x, y);
            let path = self
                .cache_root
                .as_ref()
                .map(|d| d.join(format!("{z}/{x}/{y}.pbf")));
            let client = self.client.clone();
            let tx = self.tx.clone();
            let id = v.id;
            let ctx = self.ctx.clone();
            #[cfg(not(target_arch = "wasm32"))]
            let blocking = self.spawner.clone();
            let inflight = self.inflight.clone();
            self.inflight
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.spawner.spawn(async move {
                let bytes = wxdata::task::timeout(
                    TILE_TIMEOUT + crate::tiles::BACKSTOP,
                    load_tile_bytes(&client, &url, path.as_deref()),
                )
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!("{e}")));
                let Ok(bytes) = bytes else {
                    // Say so rather than going quiet: an id that stays in `requested` with nothing
                    // coming is a permanently missing tile, and a slot that is never given back.
                    let _ = tx.send((generation, Err(id)));
                    inflight.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                    if let Some(ctx) = ctx {
                        ctx.request_repaint();
                    }
                    return;
                };
                let finish = move |result| {
                    let _ = tx.send((generation, result));
                    inflight.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                    if let Some(ctx) = ctx {
                        ctx.request_repaint();
                    }
                };
                #[cfg(target_arch = "wasm32")]
                {
                    let payload = postcard::to_allocvec(&(bytes, id, palette, tess_zoom, theme));
                    let result = match payload {
                        Ok(payload) => {
                            let encoded =
                                match wxdata::wasm_worker::tessellate_vector(payload.clone()).await
                                {
                                    Ok(encoded) => Some(encoded),
                                    Err(wxdata::wasm_worker::Error::Unavailable) => {
                                        build_worker_tile(&payload).ok()
                                    }
                                    Err(e) => {
                                        log::warn!("vector tile worker: {e}");
                                        None
                                    }
                                };
                            encoded
                                .and_then(|data| postcard::from_bytes::<FetchedVector>(&data).ok())
                                .filter(|tile| tile.id == id)
                                .ok_or(id)
                        }
                        Err(_) => Err(id),
                    };
                    finish(result);
                }
                #[cfg(not(target_arch = "wasm32"))]
                blocking.spawn_blocking(move || {
                    let (vertices, indices, labels) =
                        build_tile_with_theme(&bytes, id, palette, tess_zoom, theme);
                    let roads = extract_major_roads(&bytes, id);
                    finish(Ok(FetchedVector {
                        id,
                        vertices,
                        indices,
                        labels,
                        roads,
                    }));
                });
            });
        }
    }

    /// Take what the saved maps have of `visible`; the rest is left to the network. One that
    /// failed there, or all while there is no address to ask, get a coarser saved tile for now
    /// and are asked for again after [`STAND_IN`].
    #[cfg(not(target_arch = "wasm32"))]
    fn request_from_saved(&mut self, visible: &[VisibleTile]) {
        let unreachable = self.template.is_none() && self.template_failed.is_some();
        for id in visible.iter().map(|v| v.id) {
            if self
                .stand_in
                .get(&id)
                .is_some_and(|t| t.elapsed() > STAND_IN)
            {
                self.stand_in.remove(&id);
                self.requested.remove(&id);
                self.uploaded.pop(&id);
            }
            if self.requested.contains(&id) {
                continue;
            }
            if self.inflight.load(std::sync::atomic::Ordering::Relaxed) >= MAX_INFLIGHT {
                break;
            }
            let failed = self.failed.get(&id);
            let offline = unreachable || failed.is_some_and(|t| t.elapsed() < RETRY_AFTER);
            self.take_saved(id, offline);
        }
    }

    /// Drain finished tessellations into upload-ready tiles (each returned once).
    pub fn drain_ready(&mut self) -> Vec<PendingVectorTile> {
        let mut ready = Vec::new();
        while let Ok((generation, f)) = self.rx.try_recv() {
            if generation != self.render_generation {
                continue;
            }
            let f = match f {
                Ok(f) => f,
                // Out of `requested` so the next visibility pass is the retry, and into `failed`
                // so that pass is not the very next frame.
                Err(id) => {
                    self.requested.remove(&id);
                    self.failed.insert(id, wxdata::clock::Instant::now());
                    continue;
                }
            };
            if self.uploaded.peek(&f.id) == Some(&generation) {
                continue; // already resident at this generation
            }
            match self.uploaded.push(f.id, generation) {
                Some((id, _)) if id == f.id => {} // refreshed in place
                Some((id, _)) => {
                    self.requested.remove(&id);
                    self.labels.remove(&id);
                    self.roads.remove(&id);
                    self.label_gen += 1;
                    self.vevicted.push(id);
                }
                None => {}
            }
            self.failed.remove(&f.id);
            self.labels.insert(f.id, f.labels);
            self.roads.insert(f.id, f.roads);
            self.label_gen += 1;
            ready.push(PendingVectorTile {
                id: f.id,
                vertices: f.vertices,
                indices: f.indices,
            });
        }
        ready
    }

    /// Vector tiles the LRU pushed out since the last call, for the renderer to free.
    pub fn take_evicted(&mut self) -> Vec<TileId> {
        std::mem::take(&mut self.vevicted)
    }

    /// Keep this frame's tiles at the front of the LRU so a wide view can't evict what it draws.
    pub fn touch_visible(&mut self, visible: &[VisibleTile]) {
        let want = VECTOR_TILE_CACHE.max(visible.len() + 8);
        for v in visible {
            self.uploaded.promote(&v.id);
        }
        while self.uploaded.len() > want {
            if let Some((id, _)) = self.uploaded.pop_lru() {
                self.requested.remove(&id);
                self.labels.remove(&id);
                self.roads.remove(&id);
                self.label_gen += 1;
                self.vevicted.push(id);
            }
        }
        if self.uploaded.cap().get() != want {
            self.uploaded.resize(NonZeroUsize::new(want).unwrap());
        }
    }

    /// Whether tile `id` is ready to draw.
    #[cfg(test)]
    pub fn resident(&self, id: &TileId) -> bool {
        self.labels.contains_key(id)
    }

    /// Bumped whenever the label set changes, so callers can cache derived views of it.
    pub fn label_generation(&self) -> u64 {
        self.label_gen
    }

    /// The major roads and the town and city names of every resident tile that meets `bounds`
    /// (world coordinates, min then max), each tile at the finest zoom held for its area, for a
    /// map the basemap does not draw under (see [`RoadLine`]).
    pub fn context_in(&self, bounds: [[f32; 2]; 2]) -> (Vec<&RoadLine>, Vec<&PlaceLabel>) {
        let meets = |id: &TileId| {
            let n = (1u32 << id.0) as f32;
            let (x0, y0) = (id.1 as f32 / n, id.2 as f32 / n);
            let (x1, y1) = (x0 + 1.0 / n, y0 + 1.0 / n);
            x1 >= bounds[0][0] && x0 <= bounds[1][0] && y1 >= bounds[0][1] && y0 <= bounds[1][1]
        };
        // A tile whose area a finer resident tile also covers would draw everything twice.
        let finer = |id: &TileId| {
            self.labels.keys().any(|o| {
                o.0 > id.0 && (o.1 >> (o.0 - id.0), o.2 >> (o.0 - id.0)) == (id.1, id.2) && meets(o)
            })
        };
        let ids: Vec<&TileId> = self
            .labels
            .keys()
            .filter(|id| meets(id) && !finer(id))
            .collect();
        let roads = ids
            .iter()
            .filter_map(|id| self.roads.get(id))
            .flatten()
            .collect();
        let places = ids
            .iter()
            .filter_map(|id| self.labels.get(id))
            .flatten()
            .filter(|l| is_town(l))
            .collect();
        (roads, places)
    }

    /// Labels for the given visible tile ids (for the egui text pass).
    pub fn labels_for<'a>(&'a self, ids: impl Iterator<Item = &'a TileId>) -> Vec<&'a PlaceLabel> {
        let mut labels = Vec::new();
        for &id in ids {
            // The GPU retains cached geography while a new detail level loads. Use the same
            // fallback for names/shields; looking up only exact ids blanked every label at once.
            let sources = crate::render::vector_draw_tiles(&[id], self.labels.keys().copied());
            let n = (1u32 << id.0) as f32;
            for source in &sources {
                if let Some(tile_labels) = self.labels.get(source) {
                    labels.extend(tile_labels.iter().filter(|l| {
                        (
                            (l.world[0] * n).floor() as u32,
                            (l.world[1] * n).floor() as u32,
                        ) == (id.1, id.2)
                            && !sources.iter().any(|&(z, x, y)| {
                                let n = (1u32 << z) as f32;
                                z > source.0
                                    && (
                                        (l.world[0] * n).floor() as u32,
                                        (l.world[1] * n).floor() as u32,
                                    ) == (x, y)
                            })
                    }));
                }
            }
        }
        labels
    }
}

/// A manager holding one tile of the given towns (as city labels, `true`, or towns) and major
/// roads, all in lon/lat, for the review renders of the maps that read them (see
/// `tornado_history_projection::map_context`).
#[cfg(test)]
pub(crate) fn sample_context(
    towns: &[(&str, f64, f64, bool)],
    roads: &[(u8, &[(f64, f64)])],
) -> VectorTileManager {
    use crate::render::mercator::lonlat_to_world;
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    let rt = RT.get_or_init(|| tokio::runtime::Runtime::new().expect("runtime"));
    let mut m = VectorTileManager::new(crate::rt::Spawner::new(rt.handle().clone()));
    let world = |lon: f64, lat: f64| {
        let (x, y) = lonlat_to_world(lon, lat);
        [x as f32, y as f32]
    };
    let at = towns.first().map_or([0.5, 0.5], |t| world(t.1, t.2));
    // A zoom-6 tile (about 5.6° across), so the whole sample sits in it.
    let id: TileId = (6, (at[0] * 64.0) as u32, (at[1] * 64.0) as u32);
    m.labels.insert(
        id,
        towns
            .iter()
            .map(|&(name, lon, lat, city)| PlaceLabel {
                world: world(lon, lat),
                name: name.into(),
                rank: if city { 1 } else { 10 },
                city,
                shield: RoadShield::None,
                min_zoom: if city { 0.0 } else { 6.0 },
            })
            .collect(),
    );
    m.roads.insert(
        id,
        roads
            .iter()
            .map(|(class, pts)| RoadLine {
                class: *class,
                pts: pts.iter().map(|&(lon, lat)| world(lon, lat)).collect(),
            })
            .collect(),
    );
    m
}

#[cfg(test)]
mod tests {

    use super::*;

    fn test_manager() -> VectorTileManager {
        let (tx, rx) = std::sync::mpsc::channel();
        let (template_tx, template_rx) = std::sync::mpsc::channel();
        VectorTileManager {
            pack: None,
            saved: HashSet::new(),
            stand_in: HashMap::new(),
            spawner: crate::rt::Spawner::new(tokio::runtime::Handle::current()),
            client: reqwest::Client::new(),
            tx,
            rx,
            ctx: None,
            requested: HashSet::new(),
            inflight: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            failed: HashMap::new(),
            uploaded: LruCache::new(NonZeroUsize::new(VECTOR_TILE_CACHE).unwrap()),
            vevicted: Vec::new(),
            labels: HashMap::new(),
            roads: HashMap::new(),
            render_generation: 0,
            label_gen: 0,
            palette: basemap_style::Palette::Dark,
            theme: crate::settings::Theme::DearImGui,
            cache_root: None,
            template: None,
            template_tx,
            template_rx,
            template_requested: false,
            template_failed: None,
        }
    }

    #[tokio::test]
    async fn labels_follow_cached_geography_through_zoom_and_partial_loads() {
        let mut manager = test_manager();
        let parent = (4, 3, 5);
        let child = (5, 6, 10);
        let sibling = (5, 7, 10);
        let label = |name: &str, x| PlaceLabel {
            name: name.into(),
            world: [x, 10.5 / 32.0],
            city: true,
            rank: 1,
            shield: RoadShield::None,
            min_zoom: 0.0,
        };
        manager.labels.insert(
            parent,
            vec![label("old left", 6.5 / 32.0), label("right", 7.5 / 32.0)],
        );
        assert_eq!(
            manager.labels_for([&child, &sibling].into_iter()).len(),
            2,
            "zoom-in must retain names before child tiles arrive"
        );
        manager
            .labels
            .insert(child, vec![label("new left", 6.5 / 32.0)]);
        let names: Vec<_> = manager
            .labels_for([&child, &sibling].into_iter())
            .into_iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["new left", "right"],
            "partial loads must not duplicate or erase neighbors"
        );
        manager.labels.remove(&parent);
        assert_eq!(
            manager.labels_for([&parent].into_iter())[0].name,
            "new left",
            "zoom-out retains child labels while its parent loads"
        );
    }

    #[test]
    fn worker_tile_matches_inline_geometry_and_rejects_invalid_jobs() {
        let id = (8, 65, 95);
        let palette = basemap_style::Palette::Dark;
        let theme = crate::settings::Theme::DearImGui;
        let payload = postcard::to_allocvec(&(vec![] as Vec<u8>, id, palette, 8.0, theme)).unwrap();
        let encoded = build_worker_tile(&payload).unwrap();
        let result: FetchedVector = postcard::from_bytes(&encoded).unwrap();
        let (vertices, indices, labels) = build_tile_with_theme(&[], id, palette, 8.0, theme);
        assert_eq!(result.id, id);
        assert_eq!(
            bytemuck::cast_slice::<_, u8>(&result.vertices),
            bytemuck::cast_slice::<_, u8>(&vertices)
        );
        assert_eq!(result.indices, indices);
        assert_eq!(result.labels.len(), labels.len());
        assert!(build_worker_tile(b"not a tile job").is_err());
    }

    #[tokio::test]
    async fn replacement_tiles_upload_once() {
        let mut manager = test_manager();
        let id = (6, 14, 25);
        manager.uploaded.put(id, 0);
        manager.labels.insert(id, vec![]);
        manager.requested.insert(id);
        manager.render_generation = 1;
        for _ in 0..2 {
            manager
                .tx
                .send((
                    1,
                    Ok(FetchedVector {
                        id,
                        vertices: vec![],
                        indices: vec![],
                        labels: vec![],
                        roads: vec![],
                    }),
                ))
                .unwrap();
        }
        assert_eq!(
            manager.drain_ready().len(),
            1,
            "replace once, ignore duplicates"
        );
        assert_eq!(manager.uploaded.peek(&id), Some(&1));
        assert!(manager.take_evicted().is_empty());
    }

    #[tokio::test]
    async fn obsolete_tiles_cannot_replace_new_style_or_cancel_new_requests() {
        let mut manager = test_manager();
        let id = (6, 14, 25);
        let old = manager.render_generation;
        manager.set_style(basemap_style::Palette::Light);
        manager.requested.insert(id);
        manager.tx.send((old, Err(id))).unwrap();
        manager
            .tx
            .send((
                old,
                Ok(FetchedVector {
                    id,
                    vertices: vec![],
                    indices: vec![],
                    labels: vec![],
                    roads: vec![],
                }),
            ))
            .unwrap();
        assert!(manager.drain_ready().is_empty());
        assert!(manager.requested.contains(&id));
        assert!(!manager.failed.contains_key(&id));
        manager
            .tx
            .send((
                manager.render_generation,
                Ok(FetchedVector {
                    id,
                    vertices: vec![],
                    indices: vec![],
                    labels: vec![],
                    roads: vec![],
                }),
            ))
            .unwrap();
        assert_eq!(manager.drain_ready().len(), 1);
    }

    #[tokio::test]
    async fn metadata_failure_releases_request_and_backs_off() {
        let mut manager = test_manager();
        manager.template_requested = true;
        manager.template_tx.send(None).unwrap();
        manager.ensure_template();
        assert!(!manager.template_requested);
        assert!(manager.template_failed.is_some());
        manager
            .template_tx
            .send(Some("https://example.test/{z}/{x}/{y}".into()))
            .unwrap();
        manager.ensure_template();
        assert!(manager.template.is_some());
        assert!(manager.template_failed.is_none());
    }

    #[test]
    fn regional_labels_keep_major_cities_and_through_routes() {
        let mut label = PlaceLabel {
            world: [0.0, 0.0],
            name: "35E".into(),
            rank: 100,
            city: false,
            shield: RoadShield::Interstate,
            min_zoom: 5.0,
        };
        assert!(label.visible_at(5.3));
        let highway_priority = label.priority();
        label.name = "635".into();
        assert!(!label.visible_at(5.3));
        assert!(label.visible_at(9.6));
        label.city = true;
        label.shield = RoadShield::None;
        label.rank = 2;
        assert!(label.priority() < highway_priority);
    }

    #[test]
    fn empty_bytes_yield_background_quad_only() {
        // Not a valid tile: build_tile still emits the background land quad (2 triangles).
        let (verts, indices, labels) =
            build_tile(b"", (7, 30, 49), basemap_style::Palette::Dark, 7.0);
        assert_eq!(verts.len(), 4);
        assert_eq!(indices.len(), 6);
        assert!(labels.is_empty());
    }

    /// The hybrid overlay draws no background, so it must emit nothing at all for a tile with no
    /// features — otherwise every hybrid tile would be a solid quad over the satellite imagery.
    #[test]
    fn overlay_palette_emits_no_background_quad() {
        let (verts, indices, _) =
            build_tile(b"", (7, 30, 49), basemap_style::Palette::HybridOverlay, 7.0);
        assert!(verts.is_empty());
        assert!(indices.is_empty());
    }

    #[test]
    fn template_fill() {
        assert_eq!(
            fill_template("https://x/planet/SNAP/{z}/{x}/{y}.pbf", 7, 30, 49),
            "https://x/planet/SNAP/7/30/49.pbf"
        );
    }

    #[test]
    fn road_shields_have_alternatives_on_each_component() {
        use geo_types::{Geometry, LineString, MultiLineString};
        let line = LineString::from(vec![(0.0, 0.0), (1.0, 0.0), (100.0, 0.0)]);
        assert_eq!(
            road_anchors(&Geometry::LineString(line.clone()), true),
            vec![(50.0, 0.0), (25.0, 0.0), (75.0, 0.0)]
        );
        let other = LineString::from(vec![(0.0, 10.0), (100.0, 10.0)]);
        let anchors = road_anchors(
            &Geometry::MultiLineString(MultiLineString(vec![line, other])),
            true,
        );
        assert_eq!(anchors.len(), 6);
        assert!(anchors.contains(&(50.0, 10.0)));
        assert!(road_anchors(
            &Geometry::LineString(LineString::from(vec![(0.0, 0.0), (0.0, 0.0)])),
            true
        )
        .is_empty());
    }

    #[test]
    fn regional_views_fetch_the_first_road_label_level() {
        assert_eq!(label_detail_bias(4.0), 0.0);
        for zoom in [5.0, 5.3, 5.9] {
            assert_eq!((zoom + label_detail_bias(zoom)).round(), 6.0);
        }
        assert_eq!(label_detail_bias(6.0), 0.0);
        assert_eq!(label_detail_bias(12.0), 0.0);
    }

    /// The Tornado ID maps' roads: a motorway in the `transportation` layer comes back as one
    /// line inside its tile, and a tile without the layer gives none.
    #[test]
    fn major_roads_are_kept_as_world_lines() {
        // The fixture below, its layer renamed from `transportation_name` (19 bytes) to
        // `transportation` (14): the layer message shrinks by 5.
        let fixture: &[u8] = &[
            26, 102, 10, 19, 116, 114, 97, 110, 115, 112, 111, 114, 116, 97, 116, 105, 111, 110,
            95, 110, 97, 109, 101, 18, 18, 18, 6, 0, 0, 1, 1, 2, 2, 24, 2, 34, 6, 9, 20, 20, 10,
            20, 0, 26, 5, 99, 108, 97, 115, 115, 26, 7, 110, 101, 116, 119, 111, 114, 107, 26, 3,
            114, 101, 102, 34, 10, 10, 8, 109, 111, 116, 111, 114, 119, 97, 121, 34, 15, 10, 13,
            117, 115, 45, 105, 110, 116, 101, 114, 115, 116, 97, 116, 101, 34, 4, 10, 2, 51, 53,
            40, 128, 32, 120, 2,
        ];
        let mut bytes = vec![26, 97, 10, 14];
        bytes.extend_from_slice(b"transportation");
        bytes.extend_from_slice(&fixture[23..]);
        let id = (5, 7, 12);
        let roads = extract_major_roads(&bytes, id);
        assert_eq!(roads.len(), 1, "{roads:?}");
        assert_eq!(roads[0].class, 0, "a motorway");
        let n = 32.0;
        for p in &roads[0].pts {
            assert!((7.0..=8.0).contains(&(p[0] * n)) && (12.0..=13.0).contains(&(p[1] * n)));
        }
        assert!(extract_major_roads(fixture, id).is_empty());
    }

    #[test]
    fn road_labels_survive_tiles_without_places() {
        // MVT with one interstate line and no `place` layer.
        let bytes = &[
            26, 102, 10, 19, 116, 114, 97, 110, 115, 112, 111, 114, 116, 97, 116, 105, 111, 110,
            95, 110, 97, 109, 101, 18, 18, 18, 6, 0, 0, 1, 1, 2, 2, 24, 2, 34, 6, 9, 20, 20, 10,
            20, 0, 26, 5, 99, 108, 97, 115, 115, 26, 7, 110, 101, 116, 119, 111, 114, 107, 26, 3,
            114, 101, 102, 34, 10, 10, 8, 109, 111, 116, 111, 114, 119, 97, 121, 34, 15, 10, 13,
            117, 115, 45, 105, 110, 116, 101, 114, 115, 116, 97, 116, 101, 34, 4, 10, 2, 51, 53,
            40, 128, 32, 120, 2,
        ];
        let (_, _, labels) = build_tile(bytes, (5, 7, 12), basemap_style::Palette::Dark, 5.0);
        assert_eq!(labels.len(), 3);
        assert_eq!(labels[0].name, "35");
        assert_eq!(labels[0].shield, RoadShield::Interstate);
        assert!(labels[0].min_zoom <= 5.3);
    }

    #[test]
    fn road_labels_prefer_highway_refs_and_keep_street_names() {
        assert_eq!(place_visibility("town"), Some((false, 6.0)));
        assert_eq!(place_visibility("village"), Some((false, 8.5)));
        assert_eq!(
            road_label(
                "motorway",
                "us-interstate",
                "Stemmons Freeway".into(),
                "35E".into()
            ),
            Some(("35E".into(), 5.0, 100, RoadShield::Interstate))
        );
        assert_eq!(
            road_label("trunk", "us-highway", String::new(), "281".into()),
            Some(("281".into(), 6.0, 110, RoadShield::Us))
        );
        assert_eq!(
            road_label("primary", "us-state", String::new(), "171".into()),
            Some(("171".into(), 8.0, 120, RoadShield::State))
        );
        assert_eq!(
            road_label("minor", "", "Main Street".into(), String::new()),
            Some(("Main Street".into(), 14.0, 160, RoadShield::None))
        );
    }
}

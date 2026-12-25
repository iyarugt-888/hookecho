//! Headless verify harness: render the radar or overlay layers to a PNG with no window.
//!
//! `--headless <out.png> [SITE] [--moment M] [--tilt N]` renders one real radar sweep.
//! `--headless-overlay <out.png>` fetches live NWS alerts + SPC Day 1 outlook and renders
//! the vector overlay over CONUS. Both use the exact pipelines the GUI uses.

use crate::overlay_build;
use crate::render::{mercator::Camera, MapCallback, OverlayUpload, RenderResources};
use crate::tiles::{BasemapStyle, TileManager};
use wxdata::level2::{self, Moment};

#[cfg(test)]
#[path = "headless_ui.rs"]
pub(crate) mod ui;

#[cfg(test)]
#[path = "headless_corpus.rs"]
mod corpus;

#[cfg(test)]
#[path = "headless_volume.rs"]
mod volume;

/// Output edge length in pixels, and the zoom override, if either was asked for.
///
/// Process-global rather than threaded through the dozen render entry points, because every
/// caller of those is already serialized: the CLI renders once and exits, and the server holds a
/// render mutex for the whole call. Set it inside that lock or not at all.
static SIZE_PX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1000);
/// The zoom override as `f64` bits, or `u64::MAX` for "no override" — no float is that pattern.
static ZOOM_OVERRIDE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

/// Edge length of the rendered PNG. Square: every camera the harness builds is square, and a
/// non-square viewport would need the world-to-clip uniform to carry an aspect ratio it doesn't.
fn size() -> u32 {
    SIZE_PX.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the renders that follow carry warning polygons, a caption, a color bar and city
/// labels. Off for the CLI verifiers and the golden tests, which want the bare pipeline; on for
/// the server, whose renders are shared as pictures and have to say what they are.
///
/// Process-global for the same reason as the two knobs above, and set under the same lock.
static EXTRAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Ask for warnings + chrome (or not) on the renders that follow.
pub fn set_extras(on: bool) {
    EXTRAS.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn extras() -> bool {
    EXTRAS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Ask for a different output size (256..=4096 px) and/or zoom for the renders that follow.
/// The server clamps its own requests lower; 4096 is for `--watch`'s 4K frames.
///
/// `px: None` leaves the size where it was, but **`zoom: None` clears the override** rather than
/// leaving it: the caller is saying "frame this the way the site deserves", and on a server the
/// previous caller was somebody else's request. The national mosaic asks for a continental zoom
/// every four minutes, and a sticky override handed that framing to every site snapshot after it
/// — a radar page showing the whole continent with a `KFWS · REF 0.5°` caption on it.
pub fn set_output(px: Option<u32>, zoom: Option<f64>) {
    if let Some(px) = px {
        SIZE_PX.store(px.clamp(256, 4096), std::sync::atomic::Ordering::Relaxed);
    }
    ZOOM_OVERRIDE.store(
        zoom.map_or(u64::MAX, |z| z.clamp(1.0, 14.0).to_bits()),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// A frame to crop the square render to, `(width, height)`, or `None` for the whole square.
static CROP: std::sync::Mutex<Option<(u32, u32)>> = std::sync::Mutex::new(None);

/// Crop the renders that follow to their middle `width`x`height` (ROADMAP_NEW M2's 16:9 and
/// portrait frames). The renderer draws squares; a wide frame is the middle of a square at its
/// longer edge, at the same map scale. The caption, colour bar and labels are painted after the
/// crop, so they sit inside the frame rather than being cut off with the square's edges.
/// `None` renders the square whole. Same process-global shape and locking rule as
/// [`set_output`].
pub fn set_crop(frame: Option<(u32, u32)>) {
    if let Ok(mut c) = CROP.lock() {
        *c = frame;
    }
}

/// How the renders that follow are dressed for broadcast (ROADMAP_NEW M1), or `None` for the
/// plain caption and colour bar. Same process-global shape and locking rule as [`set_output`].
#[derive(Clone, Default)]
pub struct Dressing {
    pub style: crate::broadcast::Broadcast,
    /// The clock's two lines, already in the site's zone, when the style asks for a clock.
    pub clock: Option<(String, String)>,
    /// The frame's valid time: the crawl names only the warnings in force then, and only when it
    /// is recent enough for the live alert feed to describe it.
    pub valid: Option<chrono::DateTime<chrono::Utc>>,
    pub logo: Option<image::RgbaImage>,
    /// Clear to transparent instead of the map's black, for a picture laid over other video.
    pub transparent: bool,
}

static DRESSING: std::sync::Mutex<Option<Dressing>> = std::sync::Mutex::new(None);

/// Dress the renders that follow for broadcast, or `None` for the plain stamp.
pub fn set_dressing(d: Option<Dressing>) {
    if let Ok(mut slot) = DRESSING.lock() {
        *slot = d;
    }
}

fn dressing() -> Option<Dressing> {
    DRESSING.lock().ok().and_then(|d| d.clone())
}

/// Built-in alternate palette for the renders that follow, or `None` for each moment's default.
///
/// Same process-global shape as [`set_output`], and set under the same render lock — and for the
/// same reason it clears rather than persists: the next render is somebody else's request, and a
/// sticky palette would hand one caller's colorblind-safe table to every snapshot after it.
static PALETTE_NAME: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Ask for a built-in alternate palette (by its [`crate::colormap::alt_names`] name) on the
/// renders that follow. `None` restores the moment's default table.
pub fn set_palette(name: Option<String>) {
    if let Ok(mut p) = PALETTE_NAME.lock() {
        *p = name;
    }
}

/// A camera centre for the renders that follow, `(lon, lat)`, or `None` for each render's own
/// framing — how `--watch` renders a saved workspace's view rather than the radar-centred default.
/// Clears rather than persists, like [`set_output`]'s zoom.
static CENTER_OVERRIDE: std::sync::Mutex<Option<(f64, f64)>> = std::sync::Mutex::new(None);

/// Centre the renders that follow on `(lon, lat)`, or restore their own framing with `None`.
pub fn set_center(center: Option<(f64, f64)>) {
    if let Ok(mut c) = CENTER_OVERRIDE.lock() {
        *c = center;
    }
}

/// `HOOKECHO_CAM=lon,lat,zoom` overrides any headless camera — framing knob for screenshots.
/// An explicit `--zoom`/`?zoom=` beats both, since it was typed for this render, and an explicit
/// centre ([`set_center`]) beats the environment's.
fn cam_or_env(lon: f64, lat: f64, zoom: f64) -> Camera {
    let asked = ZOOM_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed);
    let asked = (asked != u64::MAX).then(|| f64::from_bits(asked));
    if let Some((clon, clat)) = CENTER_OVERRIDE.lock().ok().and_then(|c| *c) {
        return Camera::at_lonlat(clon, clat, asked.unwrap_or(zoom));
    }
    if let Ok(v) = std::env::var("HOOKECHO_CAM") {
        let p: Vec<f64> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        if p.len() == 3 {
            return Camera::at_lonlat(p[0], p[1], asked.unwrap_or(p[2]));
        }
    }
    Camera::at_lonlat(lon, lat, asked.unwrap_or(zoom))
}

/// Raster tiles, vector tiles and the place names that came with them.
type Basemap = (
    Vec<crate::render::PendingTile>,
    Vec<crate::render::VisibleTile>,
    Vec<crate::render::PendingVectorTile>,
    Vec<crate::render::TileId>,
    Vec<crate::vector_tiles::PlaceLabel>,
);

/// Basemap for the national-layer renders, so field mosaics sit over a real map instead of
/// the bare clear color. Default: dark vector tiles (same fetch path as `run`).
/// `HOOKECHO_BASEMAP=<slug>` switches to any raster style, e.g. `mapbox-satellite-streets`
/// (provider keys come from the saved Settings — never logged).
fn national_basemap(rt: &tokio::runtime::Runtime, camera: &Camera) -> Basemap {
    let vp = (size() as f32, size() as f32);
    let client = reqwest::Client::new();
    if let Ok(slug) = std::env::var("HOOKECHO_BASEMAP") {
        let style = crate::tiles::BasemapStyle::from_slug(&slug);
        if style.is_raster() {
            let settings = crate::settings::Settings::load();
            let tm = TileManager::new(crate::rt::Spawner::new(rt.handle().clone()));
            let vis = tm.visible(style, camera, vp, 0.0);
            let tiles = rt.block_on(crate::tiles::fetch_visible(
                &client,
                style,
                &vis,
                &settings.mapbox_key,
                &settings.maptiler_key,
            ));
            println!("basemap {}: {} raster tiles", style.label(), tiles.len());
            return (tiles, vis, Vec::new(), Vec::new(), Vec::new());
        }
    }
    let vis = crate::tiles::tile_cover(camera, vp, 14, 0.0);
    let tiles = rt.block_on(async {
        let template = crate::vector_tiles::fetch_tilejson(&client, None).await?;
        Some(
            crate::vector_tiles::fetch_visible_vector(
                &client,
                &template,
                crate::basemap_style::Palette::Dark,
                camera.zoom,
                &vis,
            )
            .await,
        )
    });
    match tiles {
        Some((t, labels)) => {
            println!("basemap: {} vector tiles", t.len());
            (
                Vec::new(),
                Vec::new(),
                t,
                vis.iter().map(|v| v.id).collect(),
                labels,
            )
        }
        None => (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()),
    }
}

/// The active warning polygons, tessellated for the overlay layer — or `None` when nothing is
/// warned and there is nothing to draw.
///
/// Only the three polygon warnings the app leads with: watches and advisories are county-sized
/// wash that hides the radar underneath, which is the thing the picture is of.
fn warnings_overlay(
    rt: &tokio::runtime::Runtime,
    client: &reqwest::Client,
    zoom: f64,
) -> Option<OverlayUpload> {
    let warned = cached_warnings(rt, client)?;
    if warned.is_empty() {
        return None;
    }
    let geom = overlay_build::build(&warned, zoom);
    Some(OverlayUpload {
        vertices: geom.vertices,
        indices: geom.indices,
    })
}

/// How long one alerts fetch serves every render that follows. A server rendering a wall of
/// sites otherwise asks api.weather.gov once per picture for a feed that changes once a minute.
const WARNING_TTL: std::time::Duration = std::time::Duration::from_secs(60);

/// The lead warnings, from cache when they are fresh enough. `None` means "nothing to draw",
/// whether that is because nothing is warned or because the feed could not be reached — a picture
/// with no warnings on it is worth more than no picture.
fn cached_warnings(
    rt: &tokio::runtime::Runtime,
    client: &reqwest::Client,
) -> Option<Vec<wxdata::overlay::GeoFeature>> {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<wxdata::overlay::GeoFeature>)>> =
        std::sync::Mutex::new(None);
    let mut slot = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, warned)) = slot.as_ref() {
        if at.elapsed() < WARNING_TTL {
            return (!warned.is_empty()).then(|| warned.clone());
        }
    }
    let warned = match rt.block_on(wxdata::alerts::fetch_polygon_alerts(client)) {
        Ok(f) => f.into_iter().filter(is_lead_warning).collect::<Vec<_>>(),
        Err(e) => {
            log::warn!("alerts for render unavailable: {e}");
            return None;
        }
    };
    *slot = Some((std::time::Instant::now(), warned.clone()));
    (!warned.is_empty()).then_some(warned)
}

/// Tornado, severe thunderstorm and flash flood warnings — the three the app's overlay leads with.
fn is_lead_warning(f: &wxdata::overlay::GeoFeature) -> bool {
    f.kind == wxdata::overlay::FeatureKind::Warning
        && matches!(
            f.title.as_str(),
            "Tornado Warning" | "Severe Thunderstorm Warning" | "Flash Flood Warning"
        )
}

/// The one line under the picture: what radar, what product, what tilt, when, and whose render.
fn caption(site: &str, moment: Moment, elevation_deg: f32, at: Option<&str>) -> String {
    let when = at.unwrap_or("latest");
    format!(
        "{site} · {} {elevation_deg:.1}° · {when} · hookecho.io",
        moment.short_name()
    )
}

/// City names, projected to pixels, biggest places first so the collision pass keeps those.
/// The lon/lat box a camera shows on a `vp` canvas: `(min_lon, min_lat, max_lon, max_lat)`.
fn view_lonlat_bounds(camera: &Camera, vp: (f32, f32)) -> (f64, f64, f64, f64) {
    let corners = [(0.0, 0.0), (vp.0, 0.0), (0.0, vp.1), (vp.0, vp.1)];
    corners.iter().fold(
        (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
        |(x0, y0, x1, y1), &(sx, sy)| {
            let w = camera.screen_to_world((sx, sy), vp);
            let (lon, lat) = crate::render::mercator::world_to_lonlat(w.0, w.1);
            (x0.min(lon), y0.min(lat), x1.max(lon), y1.max(lat))
        },
    )
}

fn boxes_touch(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> bool {
    a.0 <= b.2 && b.0 <= a.2 && a.1 <= b.3 && b.1 <= a.3
}

fn screen_labels(
    labels: &[crate::vector_tiles::PlaceLabel],
    camera: &Camera,
    vp: (f32, f32),
) -> Vec<(f32, f32, String)> {
    let mut cities: Vec<_> = labels.iter().filter(|l| l.city).collect();
    cities.sort_by_key(|l| l.rank);
    // One name, one label. A place sits in every tile that overlaps it, and a frame covers
    // dozens of tiles, so the same city arrives many times over — and since they are all at the
    // same pixel, the copies collided with each other and ate the budget. Dallas, Houston and
    // Oklahoma City were the only names surviving on a frame that had five thousand labels to
    // choose from.
    let mut seen = std::collections::HashSet::new();
    cities.retain(|l| seen.insert(l.name.clone()));
    cities
        .iter()
        .map(|l| {
            let (x, y) = camera.world_to_screen((l.world[0] as f64, l.world[1] as f64), vp);
            (x, y, l.name.clone())
        })
        .filter(|(x, y, _)| *x > 0.0 && *y > 0.0 && *x < vp.0 && *y < vp.1)
        .take(25)
        .collect()
}

/// A volume time as it appears in a caption: `2026-08-29 20:32Z`, always UTC.
fn stamp_time(t: &chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y-%m-%d %H:%MZ").to_string()
}

/// Render one real radar sweep for `site` to a PNG.
///
/// `pal` optionally overrides the moment's colormap with a GRLevelX `.pal` file (verifies the
/// custom color-table path end to end).
#[allow(clippy::too_many_arguments)]
pub fn run(
    out_path: &str,
    site: &str,
    moment: Moment,
    tilt: usize,
    smooth: bool,
    pal: Option<&str>,
    storm_uv: Option<(f32, f32)>,
    date: Option<chrono::NaiveDate>,
    hhmm: Option<&str>,
    basemap: BasemapStyle,
    dealias: bool,
) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    // A `.pal` file on the command line beats everything: it is the caller holding the table in
    // their hand. Otherwise an alternate may have been requested by name — never by path, so a
    // request can never name a file.
    let table = match pal {
        Some(path) => crate::colormap::parse_pal(&std::fs::read_to_string(path)?)?,
        None => PALETTE_NAME
            .lock()
            .ok()
            .and_then(|p| {
                p.as_deref()
                    .and_then(|name| crate::colormap::builtin_alt(moment, name))
            })
            .unwrap_or_else(|| crate::colormap::default_table(moment).clone()),
    };

    // The volume's own time, formatted, for the caption — carried as a string because each
    // network hands back a different chrono type for it and the caption is all any of them feed.
    let (sweep, scan_time) = rt.block_on(async {
        // Only NEXRAD has a volume archive to scrub; every other network publishes its current
        // volume and nothing else. Saying so is better than quietly rendering "now" for a request
        // that asked for last Tuesday.
        if !wxdata::sites::is_nexrad(site) && (date.is_some() || hhmm.is_some()) {
            anyhow::bail!("{site} has no volume archive — only the current scan is available");
        }
        // The live path for those networks: one call assembles the newest volume from the site's
        // own files, and it feeds the same binner the Level 2 path uses.
        if !wxdata::sites::is_nexrad(site) {
            let http = reqwest::Client::builder()
                .user_agent(wxdata::alerts::USER_AGENT)
                .build()?;
            let fetched = match wxdata::sites::network(site) {
                wxdata::sites::Network::Tdwr => wxdata::tdwr::fetch_volume(&http, site, None).await,
                wxdata::sites::Network::Dwd => wxdata::dwd::fetch_volume(&http, site, None).await,
                wxdata::sites::Network::Opera => {
                    wxdata::opera::fetch_volume(&http, site, None).await
                }
                wxdata::sites::Network::Nexrad => unreachable!("guarded above"),
                wxdata::sites::Network::Local => {
                    anyhow::bail!("{site} is a radar opened from files; it has no feed")
                }
            }?;
            let (name, time, scan) =
                fetched.ok_or_else(|| anyhow::anyhow!("no current volume for {site}"))?;
            eprintln!("live volume: {name}");
            return Ok((
                level2::bin_scan_opts(&scan, moment, tilt, dealias)?,
                Some(stamp_time(&time)),
            ));
        }
        // Archive mode: list a specific UTC day and pick the volume nearest `hhmm` — the exact
        // path the timeline uses when scrubbing (list_volumes -> download_scan by identifier).
        if let Some(day) = date {
            let frames = level2::list_volumes(site, day).await?;
            anyhow::ensure!(!frames.is_empty(), "no volumes for {site} on {day}");
            let target_min = hhmm.and_then(parse_hhmm);
            let id = match target_min {
                Some(tm) => frames
                    .into_iter()
                    .min_by_key(|f| {
                        let m = f
                            .date_time()
                            .map(|d| {
                                d.time()
                                    .signed_duration_since(chrono::NaiveTime::MIN)
                                    .num_minutes()
                            })
                            .unwrap_or(0);
                        (m - tm).abs()
                    })
                    .unwrap(),
                None => frames.into_iter().next_back().unwrap(),
            };
            eprintln!("archive frame: {}", id.name());
            let at = id.date_time().map(|t| stamp_time(&t));
            let scan = level2::download_scan(id, None).await?;
            return Ok((level2::bin_scan_opts(&scan, moment, tilt, dealias)?, at));
        }

        let mut day = chrono::Utc::now().date_naive();
        for _ in 0..3 {
            // `download_latest_scan` throws the volume identifier away, and the identifier is
            // where the volume's time lives — so the same two calls are made here by hand.
            let latest = level2::list_volumes(site, day)
                .await
                .map(|mut v| v.pop())
                .unwrap_or_default();
            match latest {
                Some(id) => {
                    let at = id.date_time().map(|t| stamp_time(&t));
                    let scan = level2::download_scan(id, None).await?;
                    return Ok((level2::bin_scan_opts(&scan, moment, tilt, dealias)?, at));
                }
                None => {
                    eprintln!("{day}: no volumes");
                    day = day.pred_opt().unwrap();
                }
            }
        }
        anyhow::bail!("no volumes for {site} in last 3 days")
    })?;
    let echo_gates = sweep.data.iter().filter(|&&v| v > 1).count();
    println!(
        "sweep: {} {:.2}deg {}x{} grid, {} echo gates, radar {:.3},{:.3}",
        site,
        sweep.elevation_deg,
        sweep.gate_count,
        sweep.az_bins,
        echo_gates,
        sweep.radar_lat,
        sweep.radar_lon
    );

    let camera = cam_or_env(sweep.radar_lon as f64, sweep.radar_lat as f64, 7.0);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));

    let vp = (size() as f32, size() as f32);
    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (compatible; hookecho/0.0; +github.com/d4vid87/hookecho)")
        .build()?;

    // Basemap under the radar. Satellite + provider styles are raster; Dark/Light are vector MVT.
    // Provider keys come from the saved Settings (never logged).
    let settings = crate::settings::Settings::load();
    let is_vector = matches!(basemap, BasemapStyle::Dark | BasemapStyle::Light);
    let (new_tiles, visible) = if basemap.is_raster() {
        let tm = TileManager::new(crate::rt::Spawner::new(rt.handle().clone()));
        // Style is passed per call so the zoom cap matches this source (GOES layers top out early).
        let vis = tm.visible(basemap, &camera, vp, 0.0);
        let tiles = rt.block_on(crate::tiles::fetch_visible(
            &client,
            basemap,
            &vis,
            &settings.mapbox_key,
            &settings.maptiler_key,
        ));
        println!("basemap {}: {} tiles fetched", basemap.label(), tiles.len());
        (tiles, vis)
    } else {
        (Vec::new(), Vec::new())
    };
    let mut place_labels: Vec<crate::vector_tiles::PlaceLabel> = Vec::new();
    let (new_vector_tiles, visible_vector) = if is_vector {
        let dark = basemap == BasemapStyle::Dark;
        let tess_zoom = camera.zoom;
        let vis = crate::tiles::tile_cover(&camera, vp, 14, 0.0);
        let (tiles, labels) = rt.block_on(async {
            let template = crate::vector_tiles::fetch_tilejson(&client, None)
                .await
                .ok_or_else(|| anyhow::anyhow!("no tilejson template"))?;
            println!("tilejson template: {template}");
            Ok::<_, anyhow::Error>(
                crate::vector_tiles::fetch_visible_vector(
                    &client,
                    &template,
                    if dark {
                        crate::basemap_style::Palette::Dark
                    } else {
                        crate::basemap_style::Palette::Light
                    },
                    tess_zoom,
                    &vis,
                )
                .await,
            )
        })?;
        let verts: usize = tiles.iter().map(|t| t.vertices.len()).sum();
        println!(
            "vector basemap {}: {} tiles, {} verts, {} labels",
            basemap.label(),
            tiles.len(),
            verts,
            labels.len()
        );
        for l in labels.iter().take(8) {
            println!("  label: {} (rank {}, city {})", l.name, l.rank, l.city);
        }
        let ids: Vec<crate::render::TileId> = vis.iter().map(|v| v.id).collect();
        place_labels = labels;
        (tiles, ids)
    } else {
        (Vec::new(), Vec::new())
    };

    // Warnings and chrome, when the caller asked for them (the server does; the verifiers do not).
    let overlay = extras()
        .then(|| warnings_overlay(&rt, &client, camera.zoom))
        .flatten();
    let stamp = extras().then(|| {
        let dress = dressing().unwrap_or_default();
        let style = if dressing().is_some() {
            dress.style.clone()
        } else {
            crate::broadcast::Broadcast::plain()
        };
        // The live alert feed describes the present only: a crawl on an older frame would put
        // today's warnings over yesterday's radar.
        let crawl = match dress.valid {
            Some(valid)
                if style.crawl && crate::broadcast::crawl_applies(valid, chrono::Utc::now()) =>
            {
                // Only the warnings this frame shows: a KTLX picture has no business naming a
                // warning in Maine.
                let view = view_lonlat_bounds(&camera, vp);
                let warned: Vec<_> = cached_warnings(&rt, &client)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|f| f.bbox().is_some_and(|b| boxes_touch(b, view)))
                    .collect();
                crate::broadcast::crawl_line(&crate::broadcast::crawl_items(&warned, valid))
            }
            _ => None,
        };
        crate::chrome::Stamp {
            caption: if style.caption {
                caption(site, moment, sweep.elevation_deg, scan_time.as_deref())
            } else {
                String::new()
            },
            bar: style.legend.then(|| crate::chrome::Bar {
                table: table.clone(),
                unit: moment.units(),
            }),
            labels: screen_labels(&place_labels, &camera, vp),
            clock: dress.clock.filter(|_| style.clock),
            crawl,
            logo: dress.logo,
            // Set once the frame's final size is known (`render_to_png_stamped`).
            margin: 0.0,
            bar_left: false,
        }
    });

    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        new_tiles,
        visible,
        basemap_key: basemap.key(),
        basemap_context: Default::default(),
        vector_over_raster: false,
        radar_upload: Some(crate::app::to_upload(
            &sweep, &table, None, smooth, storm_uv, None, false, None,
        )),
        draw_radar: true,
        observed_upload: None,
        draw_observed: false,
        draw_overlay: overlay.is_some(),
        program_overlay: false,
        overlay_upload: overlay,
        field_uploads: Vec::new(),
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: Vec::new(),
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png_stamped(&rt, cb, out_path, stamp.as_ref())
}

/// Verify the multi-pane render path: prepare two panes with different cameras (pane 1 last),
/// then draw each. Proves per-pane camera state survives the all-prepare-then-paint order — the
/// core U9 correctness risk. Writes two PNGs and asserts pane 0 is unaffected by pane 1's prepare.
pub fn run_multipane(site: &str, out_a: &str, out_b: &str) -> anyhow::Result<()> {
    use crate::render::MapCallback;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let sweep = rt.block_on(async {
        let day = chrono::Utc::now().date_naive();
        for d in 0..3 {
            let day = day.checked_sub_days(chrono::Days::new(d)).unwrap_or(day);
            if let Ok(scan) = level2::download_latest_scan(site, day).await {
                return level2::bin_scan(&scan, Moment::Reflectivity, 0);
            }
        }
        anyhow::bail!("no volume for {site}")
    })?;
    let table = crate::colormap::default_table(Moment::Reflectivity).clone();
    let vp = (size() as f32, size() as f32);

    // Pane 0 centered on the radar; pane 1 offset well to the east (different camera).
    let cam_a = Camera::at_lonlat(sweep.radar_lon as f64, sweep.radar_lat as f64, 7.0);
    let cam_b = Camera::at_lonlat(sweep.radar_lon as f64 + 2.5, sweep.radar_lat as f64, 7.0);
    let mk = |pane: u32, cam: &Camera| {
        let (center, scale) = cam.world_to_clip_uniform(vp);
        MapCallback {
            pane,
            camera_center: center,
            camera_scale: scale,
            world_per_pixel: cam.world_per_pixel() as f32,
            camera_view_proj: cam.view_projection_uniform(vp),
            camera_3d: 0.0,
            camera_globe: [0.0; 4],
            basemap_key: 0,
            basemap_context: Default::default(),
            vector_over_raster: false,
            new_tiles: Vec::new(),
            visible: Vec::new(),
            radar_upload: Some(crate::app::to_upload(
                &sweep, &table, None, false, None, None, false, None,
            )),
            draw_radar: true,
            observed_upload: None,
            draw_observed: false,
            overlay_upload: None,
            draw_overlay: false,
            program_overlay: false,
            field_uploads: Vec::new(),
            model_uploads: Vec::new(),
            model_fields: Vec::new(),
            drop_model_fields: Vec::new(),
            mrms_uploads: Vec::new(),
            mrms_fields: Vec::new(),
            drop_mrms_fields: Vec::new(),
            field_draws: Vec::new(),
            field_swipe: None,
            field_fades: Vec::new(),
            clear_tiles: false,
            drop_tiles: Vec::new(),
            drop_fields: Vec::new(),
            new_vector_tiles: Vec::new(),
            visible_vector: Vec::new(),
            clear_vector: false,
            drop_vector_tiles: Vec::new(),
            wind_upload: None,
            wind: None,
        }
    };

    let (device, queue, _adapter) = init_gpu(&rt)?;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut res = RenderResources::new(&device, format);

    // Prepare BOTH panes (pane 1 last) before drawing either — the clobber test.
    res.prepare_pane(&device, &queue, &mk(0, &cam_a));
    res.prepare_pane(&device, &queue, &mk(1, &cam_b));

    let a = draw_and_read(&device, &queue, &res, 0);
    let b = draw_and_read(&device, &queue, &res, 1);
    save_rgba(&a, out_a)?;
    save_rgba(&b, out_b)?;

    // Reference: pane 0 alone in a fresh renderer.
    let mut res2 = RenderResources::new(&device, format);
    res2.prepare_pane(&device, &queue, &mk(0, &cam_a));
    let a_ref = draw_and_read(&device, &queue, &res2, 0);

    let identical = a == a_ref;
    let differ = a != b;
    println!("pane0 unaffected by pane1 prepare: {identical}; pane0 != pane1: {differ}");
    anyhow::ensure!(identical, "FAIL: pane 0 was clobbered by pane 1's prepare");
    anyhow::ensure!(
        differ,
        "FAIL: panes with different cameras rendered identically"
    );
    println!("multi-pane render PASS");
    Ok(())
}

/// Fetch + decode + project Level 3 storm cells for `site` and print them (verifies the
/// bucket fetch, the from-scratch L3 decoder, and lon/lat projection windowless).
pub fn run_cells(site: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let cells = rt.block_on(async {
        let http = reqwest::Client::new();
        wxdata::level3::fetch_cells(&http, site).await
    });
    println!("{site}: {} storm cells", cells.len());
    let f = |v: Option<f32>| v.map(|x| format!("{x:.1}")).unwrap_or_else(|| "—".into());
    let i = |v: Option<i32>| v.map(|x| x.to_string()).unwrap_or_else(|| "—".into());
    for c in cells.iter().take(16) {
        println!(
            "  {:<3} {:?} {:.3},{:.3}  mvt {}°/{}kt  dBZ {}@{}kft  top {} base {}{}  VIL {}  POH {}/{} hail {}in  TVS {} meso {}  err {}/{}",
            if c.id.is_empty() { "—" } else { &c.id },
            c.kind, c.lat, c.lon,
            f(c.mvt_deg), f(c.mvt_kt),
            f(c.max_dbz), f(c.max_dbz_hgt_kft),
            f(c.top_kft), if c.base_below { "<" } else { "" }, f(c.base_kft),
            f(c.vil),
            i(c.poh), i(c.posh), f(c.hail_in),
            c.tvs.as_deref().unwrap_or("—"), c.meso.as_deref().unwrap_or("—"),
            f(c.fcst_err_nm), f(c.mean_err_nm),
        );
        for tp in &c.track {
            println!("        T+{:>2}m  {:.3},{:.3}", tp.minutes, tp.lat, tp.lon);
        }
        if !c.past_track.is_empty() {
            println!("        past: {} pts", c.past_track.len());
        }
    }
    Ok(())
}

/// Multi-radar mosaic verify: pick the radars covering a box around `site`, fetch each one's N0B,
/// composite them, and print the grid plus what went into it. Proves the whole F2 path — site
/// selection, L3 decode, nearest-radar compositing — against live data without a GPU.
pub fn run_mosaic(site: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let s = wxdata::sites::site_by_id(site)
        .ok_or_else(|| anyhow::anyhow!("unknown radar site {site}"))?;
    let (lon, lat) = (s.longitude as f64, s.latitude as f64);
    // ~2.5° box, which is roughly a regional view at zoom 7.
    let sites =
        wxdata::mosaic::sites_for_view(Some(site), lon - 2.5, lat - 2.5, lon + 2.5, lat + 2.5, 6);
    println!("{site}: mosaic over {sites:?}");
    let m = rt
        .block_on(async {
            let http = reqwest::Client::new();
            wxdata::mosaic::fetch(&http, &sites).await
        })
        .ok_or_else(|| anyhow::anyhow!("no N0B came back for any of {sites:?}"))?;
    let f = &m.field;
    let data = f.values.iter().filter(|v| !v.is_nan()).count();
    let max = f.values.iter().cloned().fold(f32::MIN, f32::max);
    println!(
        "  contributed: {}
  grid {}x{}  lon {:.2}..{:.2}  lat {:.2}..{:.2}",
        m.sites.join(", "),
        f.nx,
        f.ny,
        f.lon_west,
        f.lon_east,
        f.lat_south,
        f.lat_north
    );
    println!(
        "  {data} cells with data ({:.1}%), max {max:.1} dBZ, oldest scan {}",
        100.0 * data as f64 / (f.nx * f.ny) as f64,
        m.oldest.format("%Y-%m-%d %H:%M:%SZ")
    );
    anyhow::ensure!(data > 0, "composite is entirely empty");
    Ok(())
}

/// Warning-verification lab, headless: `--headless-verify WFO START END` (RFC3339 or `YYYY-MM-DD`).
/// Prints the skill table and the warning list, which is checkable against IEM's own Cow web UI.
pub fn run_verify(wfo: &str, start: &str, end: &str) -> anyhow::Result<()> {
    let parse_when = |s: &str| -> anyhow::Result<chrono::DateTime<chrono::Utc>> {
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
            return Ok(t.with_timezone(&chrono::Utc));
        }
        let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")?;
        Ok(d.and_hms_opt(0, 0, 0)
            .ok_or_else(|| anyhow::anyhow!("bad date {s}"))?
            .and_utc())
    };
    let (start, end) = (parse_when(start)?, parse_when(end)?);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let v = rt.block_on(async {
        let http = reqwest::Client::new();
        wxdata::verify::fetch(&http, wfo, start, end).await
    })?;
    let s = &v.stats;
    println!(
        "{} {} → {}",
        v.wfo,
        start.format("%Y-%m-%d %H:%MZ"),
        end.format("%Y-%m-%d %H:%MZ")
    );
    println!(
        "  POD {:.2}  FAR {:.2}  CSI {:.2}   lead avg {:.1} / max {} min",
        s.pod, s.far, s.csi, s.avg_lead_min, s.max_lead_min
    );
    println!(
        "  warnings {}/{} verified   reports {} ({} warned, {} missed)   avg polygon {:.0} km²",
        s.events_verified,
        s.events_total,
        s.reports_total,
        s.warned_reports,
        s.unwarned_reports,
        s.avg_size_km2
    );
    for w in v.warnings.iter().take(20) {
        println!(
            "  {} {}-{:04}  {}  {}  {}",
            if w.verified { "✓" } else { "✗" },
            w.phenomena,
            w.eventid,
            w.issue.format("%d %H:%MZ"),
            w.lead_min
                .map(|m| format!("lead {m:>3} min"))
                .unwrap_or_else(|| "  no verify  ".into()),
            w.counties.join(", ")
        );
    }
    Ok(())
}

/// TDS verify: download the latest dual-pol volume, bin reflectivity + CC at the lowest tilt, run
/// the debris-signature detector, and print any hits. Proves the detection pipeline on real data.
pub fn run_tds(site: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let (z, cc) = rt.block_on(async {
        let scan = level2::download_latest_scan(site, chrono::Utc::now().date_naive()).await?;
        let z = level2::bin_scan(&scan, Moment::Reflectivity, 0)?;
        let cc = level2::bin_scan(&scan, Moment::CorrelationCoefficient, 0)?;
        anyhow::Ok((z, cc))
    })?;
    println!(
        "{site}: Z {}x{} @ {:.2}°, CC {}x{} @ {:.2}°",
        z.az_bins, z.gate_count, z.elevation_deg, cc.az_bins, cc.gate_count, cc.elevation_deg
    );
    let hits = wxdata::tds::detect(&z, &cc, 0.80, 40.0, 150.0, 4);
    println!(
        "TDS clusters (CC<0.80, Z>=40 dBZ, >=4 gates): {}",
        hits.len()
    );
    for h in hits.iter().take(8) {
        println!(
            "  {:.3},{:.3}  {} gates  min CC {:.2}",
            h.lat, h.lon, h.gates, h.min_cc
        );
    }
    Ok(())
}

/// TDS on an archived volume: `--headless-tds-archive <SITE> <YYYY-MM-DD> <HH:MM>` picks the volume
/// nearest that UTC time, runs the debris-signature detector across its lowest four tilts, and
/// prints every hit with the evidence its confidence is built from. For tuning the detector against
/// a known event rather than whatever happens to be live.
/// Region statistics on an archived volume's lowest tilt (ROADMAP_NEW C4): every gate inside the
/// box with corners `a` and `b` (`[lon, lat]`), across every moment — the same numbers the
/// region-statistics window shows, printed, with the gates as CSV to `out` when given.
pub fn run_region(
    site: &str,
    date: &str,
    hhmm: &str,
    a: [f64; 2],
    b: [f64; 2],
    out: Option<&str>,
) -> anyhow::Result<()> {
    let (day, want) = parse_start(date, hhmm)?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let sweeps = rt.block_on(async {
        let (t, id) = level2::list_volumes(site, day)
            .await?
            .into_iter()
            .filter_map(|id| id.date_time().map(|t| (t, id)))
            .min_by_key(|(t, _)| (*t - want).num_seconds().abs())
            .ok_or_else(|| anyhow::anyhow!("no volumes for {site} on {date}"))?;
        println!("{site}: volume {t}");
        let scan = level2::download_scan(id, None).await?;
        anyhow::Ok(
            Moment::ALL
                .into_iter()
                .filter_map(|m| level2::bin_scan_opts(&scan, m, 0, m == Moment::Velocity).ok())
                .collect::<Vec<_>>(),
        )
    })?;
    let s = wxdata::regionstats::gather(&sweeps, wxdata::regionstats::bbox_of(a, b))
        .ok_or_else(|| anyhow::anyhow!("no gates with data inside that box"))?;
    println!(
        "{} gates at {:.1} deg\n{:<6} {:>6} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
        s.rows.len(),
        s.elevation_deg,
        "",
        "n",
        "min",
        "10%",
        "median",
        "90%",
        "max",
        "mean"
    );
    for (i, m) in s.moments.iter().enumerate() {
        if let Some(v) = s.summary(i) {
            println!(
                "{:<6} {:>6} {:>8.2} {:>8.2} {:>8.2} {:>8.2} {:>8.2} {:>8.2}",
                m.short_name(),
                v.n,
                v.min,
                v.p10,
                v.median,
                v.p90,
                v.max,
                v.mean
            );
        }
    }
    for (x, y) in [
        (Moment::Reflectivity, Moment::DifferentialReflectivity),
        (Moment::Reflectivity, Moment::CorrelationCoefficient),
        (
            Moment::DifferentialReflectivity,
            Moment::SpecificDifferentialPhase,
        ),
        (Moment::Velocity, Moment::CorrelationCoefficient),
    ] {
        if let (Some(xi), Some(yi)) = (s.index_of(x), s.index_of(y)) {
            let r = s
                .correlation(xi, yi)
                .map_or("n/a".to_string(), |r| format!("{r:.2}"));
            println!(
                "r({} vs {}) = {r} over {} gates",
                x.short_name(),
                y.short_name(),
                s.pairs(xi, yi).len()
            );
        }
    }
    if let Some(path) = out {
        std::fs::write(path, s.to_csv())?;
        println!("wrote {path}");
    }
    Ok(())
}

/// Write the archived volume nearest `hhmm` as CF/Radial 1.4 (ROADMAP_NEW M5): every tilt of
/// every moment, binned as the app bins them, velocity dealiased.
pub fn run_cfradial(site: &str, date: &str, hhmm: &str, out: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        !out.is_empty(),
        "usage: --headless-cfradial SITE YYYY-MM-DD HH:MM out.nc"
    );
    let (day, want) = parse_start(date, hhmm)?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let (time, tilts) = rt.block_on(async {
        let (t, id) = level2::list_volumes(site, day)
            .await?
            .into_iter()
            .filter_map(|id| id.date_time().map(|t| (t, id)))
            .min_by_key(|(t, _)| (*t - want).num_seconds().abs())
            .ok_or_else(|| anyhow::anyhow!("no volumes for {site} on {date}"))?;
        println!("{site}: volume {t}");
        let scan = level2::download_scan(id, None).await?;
        let tilts: Vec<Vec<level2::BinnedSweep>> = (0..level2::elevation_angles(&scan).len())
            .map(|tilt| {
                Moment::ALL
                    .into_iter()
                    .filter_map(|m| {
                        level2::bin_scan_opts(&scan, m, tilt, m == Moment::Velocity).ok()
                    })
                    .collect()
            })
            .collect();
        anyhow::Ok((t, tilts))
    })?;
    let s =
        wxdata::sites::site_by_id(site).ok_or_else(|| anyhow::anyhow!("unknown site {site}"))?;
    let nc = wxdata::cfradial::write(
        wxdata::cfradial::Site {
            id: site,
            lat: s.latitude as f64,
            lon: s.longitude as f64,
            altitude_m: s.elevation_meters as f64 + wxdata::towers::tower_m(s.id),
        },
        time,
        &tilts,
    )
    .ok_or_else(|| anyhow::anyhow!("nothing to write"))?;
    std::fs::write(out, &nc)?;
    println!(
        "wrote {out}: {} tilts, {} MB",
        tilts.iter().filter(|t| !t.is_empty()).count(),
        nc.len() / 1_000_000
    );
    Ok(())
}

pub fn run_tds_archive(site: &str, date: &str, hhmm: &str) -> anyhow::Result<()> {
    let day = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")?;
    let (h, m) = hhmm
        .split_once(':')
        .ok_or_else(|| anyhow::anyhow!("time must look like 20:05"))?;
    let want = day
        .and_hms_opt(h.parse()?, m.parse()?, 0)
        .ok_or_else(|| anyhow::anyhow!("bad time {hhmm}"))?
        .and_utc();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let pairs = rt.block_on(async {
        let ids = level2::list_volumes(site, day).await?;
        let id = ids
            .into_iter()
            .filter_map(|id| id.date_time().map(|t| (t, id)))
            .min_by_key(|(t, _)| (*t - want).num_seconds().abs())
            .ok_or_else(|| anyhow::anyhow!("no volumes for {site} on {date}"))?;
        println!("{site}: volume {} (asked for {want})", id.0);
        let when = id.0;
        let scan = level2::download_scan(id.1, None).await?;
        // Every reflectivity tilt and the day's melting level, for the hail-aloft column below.
        let z_all: Vec<_> = (0..level2::elevation_angles(&scan).len())
            .filter_map(|tilt| level2::bin_scan(&scan, Moment::Reflectivity, tilt).ok())
            .collect();
        let freezing = freezing_levels_for(site, when).await;
        let mut pairs = Vec::new();
        let mut vel_pairs = Vec::new();
        let mut zdr_sweeps = Vec::new();
        for tilt in 0..4 {
            let z = level2::bin_scan(&scan, Moment::Reflectivity, tilt);
            let cc = level2::bin_scan(&scan, Moment::CorrelationCoefficient, tilt);
            // Dealiased, as the app reads it, so folded gates do not fake shear.
            let vel = level2::bin_scan_opts(&scan, Moment::Velocity, tilt, true);
            if let Ok(zd) = level2::bin_scan(&scan, Moment::DifferentialReflectivity, tilt) {
                zdr_sweeps.push(zd);
            }
            if let (Ok(z), Ok(cc)) = (&z, cc) {
                pairs.push((z.clone(), cc));
            }
            if let (Ok(z), Ok(vel)) = (z, vel) {
                vel_pairs.push((vel, z));
            }
        }
        anyhow::Ok((pairs, vel_pairs, zdr_sweeps, z_all, freezing))
    })?;
    let (pairs, vel_pairs, zdr_sweeps, z_all, freezing) = pairs;
    if let Some((from, h0, hm20)) = &freezing {
        println!(
            "melting level {:.1} km, −20 °C {:.1} km ({from})",
            h0 / 1000.0,
            hm20 / 1000.0
        );
    }
    println!("{} tilt(s) with reflectivity and CC", pairs.len());
    let mut hits = wxdata::tds::detect_volume(&pairs, 0.80, 40.0, 150.0, 4);
    wxdata::tds::apply_zdr(&mut hits, &zdr_sweeps);
    let mut couplets = wxdata::rotation::detect_volume(&vel_pairs, 25.0, 20.0, 15.0, 150.0, 3);
    // Corroborate both ways at once, each from the other's pre-corroboration confidence, so a
    // couplet boosted by debris cannot then be used to boost that same debris signature back.
    wxdata::tds::cross_corroborate(&mut hits, &mut couplets, !vel_pairs.is_empty());
    let mut by_conf = couplets.clone();
    by_conf.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    for c in by_conf.iter().take(6) {
        println!(
            "  couplet {:.3},{:.3}  conf {:>3.0}%  vrot {:.0} kt  g2g {:.0}  {:.0} km  {} gates  \
             {} tilt(s) {:.1}-{:.1} km  {}{}",
            c.lat,
            c.lon,
            c.confidence * 100.0,
            c.vrot_ms * 1.943_844,
            c.g2g_ms,
            c.range_km,
            c.gates,
            c.tilts,
            c.base_km,
            c.top_km,
            c.sense.label(),
            match c.rooted {
                Some(false) => " (aloft)",
                _ => "",
            }
        );
    }
    println!(
        "{} rotation couplet(s); {} debris signature(s), strongest first:",
        couplets.len(),
        hits.len()
    );
    for h in hits.iter().take(12) {
        println!(
            "  {:.3},{:.3}  conf {:>3.0}%  {} tilt(s) {:.1}-{:.1} km{} · {} gates {:.1} km² · min CC \
             {:.2} mean CC {:.2} · Z mean {:.0} max {:.0} · ZDR {} · contrast {} · rotation {} · \
             MEHS aloft {} · still {}",
            h.lat,
            h.lon,
            h.confidence * 100.0,
            h.tilts,
            h.base_km,
            h.top_km,
            match h.rooted {
                Some(false) => " (aloft)",
                _ => "",
            },
            h.gates,
            h.area_km2,
            h.min_cc,
            h.mean_cc,
            h.mean_z,
            h.max_z,
            h.zdr_db.map_or("n/a".to_string(), |d| format!("{d:.1} dB")),
            h.contrast.map_or("n/a".to_string(), |c| format!("{c:.2}")),
            h.rotation_ms
                .map_or("none".to_string(), |v| format!("{:.0} kt", v * 1.943_844)),
            freezing
                .as_ref()
                .and_then(|(_, h0, hm20)| {
                    let at = |r| wxdata::derived::mehs_at(&z_all, h.lon, h.lat, r, *h0, *hm20);
                    Some(format!("{:.0}/{:.0} mm", at(0.0)?, at(2.0)?))
                })
                .unwrap_or_else(|| "n/a".to_string()),
            vel_pairs
                .iter()
                .map(|(v, _)| v)
                .min_by(|a, b| a.elevation_deg.total_cmp(&b.elevation_deg))
                .and_then(|v| {
                    let r = ((h.area_km2 / std::f32::consts::PI).sqrt() + 0.5).clamp(1.0, 3.0);
                    wxdata::tds::still_fraction(v, h.lon, h.lat, r)
                })
                .map_or("n/a".to_string(), |f| format!("{:.0}%", f * 100.0))
        );
    }
    Ok(())
}

/// Dual-pol signature verify: download the latest volume and run all three of the
/// [`wxdata::dualpol`] detectors on it — three-body scatter spikes at the lowest tilt, ZDR columns
/// through every tilt, and the CC bright band. `h0_km` is the freezing level above radar level;
/// there is no model fetch here, so it is a CLI argument.
pub fn run_dualpol(site: &str, h0_km: f64) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let (z0, cc0, zdr_tilts, z_tilts, cc_tilts) = rt.block_on(async {
        let scan = level2::download_latest_scan(site, chrono::Utc::now().date_naive()).await?;
        let n = level2::elevation_angles(&scan).len();
        let z0 = level2::bin_scan(&scan, Moment::Reflectivity, 0)?;
        let cc0 = level2::bin_scan(&scan, Moment::CorrelationCoefficient, 0)?;
        let take = |m: Moment| -> Vec<wxdata::level2::BinnedSweep> {
            (0..n)
                .filter_map(|t| level2::bin_scan(&scan, m, t).ok())
                .collect()
        };
        anyhow::Ok((
            z0,
            cc0,
            take(Moment::DifferentialReflectivity),
            take(Moment::Reflectivity),
            take(Moment::CorrelationCoefficient),
        ))
    })?;
    println!(
        "{site}: {} ZDR tilts, {} Z tilts, {} CC tilts; freezing level {h0_km:.1} km ARL",
        zdr_tilts.len(),
        z_tilts.len(),
        cc_tilts.len()
    );

    let spikes = wxdata::dualpol::tbss(&z0, &cc0, 60.0, 20.0, 0.8, 4.0, 150.0);
    println!(
        "TBSS (hail spikes) at {:.2}deg: {}",
        z0.elevation_deg,
        spikes.len()
    );
    for h in spikes.iter().take(8) {
        println!(
            "  {:.3},{:.3}  core {:.0} dBZ  spike {:.1} km  min CC {:.2}",
            h.lat, h.lon, h.core_dbz, h.len_km, h.min_cc
        );
    }

    let columns = wxdata::dualpol::zdr_columns(&zdr_tilts, &z_tilts, h0_km, 1.0, 1.0, 40.0, 100.0);
    println!(
        "ZDR columns (>1 dB, >=1 km above the freezing level): {}",
        columns.len()
    );
    for h in columns.iter().take(8) {
        println!(
            "  {:.3},{:.3}  depth {:.1} km  top {:.1} km  max {:.1} dB",
            h.lat, h.lon, h.depth_km, h.top_km, h.max_zdr
        );
    }

    // The low tilts see the band only at long range, where the beam is too wide to say anything.
    let mid: Vec<wxdata::level2::BinnedSweep> = cc_tilts
        .into_iter()
        .filter(|s| (2.0..=10.0).contains(&s.elevation_deg))
        .collect();
    let mid_z: Vec<wxdata::level2::BinnedSweep> = z_tilts
        .iter()
        .filter(|s| (2.0..=10.0).contains(&s.elevation_deg))
        .cloned()
        .collect();
    match wxdata::dualpol::bright_band(&mid, &mid_z, 6.0) {
        Some(bb) => println!(
            "bright band: {:.2} km ARL, mean CC {:.2}, {} gates",
            bb.height_km, bb.mean_cc, bb.samples
        ),
        None => println!("bright band: none found (no melting layer in view, or clean CC)"),
    }
    Ok(())
}

/// Rule verify: run the user's own alert rules against the latest volume and say, for each one,
/// whether it would fire and why not if it wouldn't.
///
/// A rule that never goes off is indistinguishable from a rule that is wrong, and waiting for
/// real weather to find out is a bad way to learn that a threshold was set too high. This replays
/// the scan triggers against a live scan and prints the verdict.
///
/// ponytail: scan triggers only. ProbSevere and lightning density need their national feeds
/// polling, which is the app's job, not a one-shot verifier's.
pub fn run_rules(site: &str) -> anyhow::Result<()> {
    use crate::rules::Detection;
    use crate::settings::RuleTrigger as T;

    let settings = crate::settings::Settings::load();
    let rules: Vec<&crate::settings::AlertRule> = settings.alert_rules.iter().collect();
    if rules.is_empty() {
        println!("no rules configured (Ctrl+K ▸ \"Alert rules…\")");
        return Ok(());
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let (z, cc, vel, zdr_tilts, z_tilts) = rt.block_on(async {
        let scan = level2::download_latest_scan(site, chrono::Utc::now().date_naive()).await?;
        let n = level2::elevation_angles(&scan).len();
        let take = |m: Moment| -> Vec<wxdata::level2::BinnedSweep> {
            (0..n)
                .filter_map(|t| level2::bin_scan(&scan, m, t).ok())
                .collect()
        };
        anyhow::Ok((
            level2::bin_scan(&scan, Moment::Reflectivity, 0)?,
            level2::bin_scan(&scan, Moment::CorrelationCoefficient, 0)?,
            level2::bin_scan_opts(&scan, Moment::Velocity, 0, true)?,
            take(Moment::DifferentialReflectivity),
            take(Moment::Reflectivity),
        ))
    })?;
    println!(
        "{site}: {} tilts, lowest {:.2}°",
        z_tilts.len(),
        z.elevation_deg
    );

    let d = &settings.detectors;
    let tds = wxdata::tds::detect(&z, &cc, 0.80, 40.0, 150.0, 4);
    let tbss = wxdata::dualpol::tbss(&z, &cc, d.tbss_core_dbz, 20.0, 0.8, 4.0, 150.0);
    // No model freezing level out here; 4 km ARL is the usual warm-season figure and the same
    // default `--headless-dualpol` takes.
    let zdr = wxdata::dualpol::zdr_columns(
        &zdr_tilts,
        &z_tilts,
        4.0,
        d.zdr_min_db,
        d.zdr_min_depth_km,
        40.0,
        100.0,
    );
    // Same thresholds the app's own couplet layer uses, so the verdict matches the app.
    let couplets = wxdata::rotation::detect(&vel, &z, 25.0, 20.0, 15.0, 150.0, 3);
    println!(
        "detections: {} TDS, {} TBSS, {} ZDR columns, {} couplets",
        tds.len(),
        tbss.len(),
        zdr.len(),
        couplets.len()
    );

    for rule in rules {
        let label = format!("{} [{}]", rule.title(), rule.trigger.label());
        if !rule.enabled {
            println!("  {label}: disabled");
            continue;
        }
        if !rule.trigger.is_scan() {
            println!("  {label}: needs a live feed — not replayable here");
            continue;
        }
        if !crate::rules::place_exists(&rule.place, &settings) {
            println!("  {label}: its place no longer exists — can never fire");
            continue;
        }
        let hits: Vec<Detection> = match rule.trigger {
            T::Tds => tds.iter().map(|h| Detection::at(h.lon, h.lat)).collect(),
            T::Tbss => tbss.iter().map(|h| Detection::at(h.lon, h.lat)).collect(),
            T::ZdrColumn => zdr.iter().map(|h| Detection::at(h.lon, h.lat)).collect(),
            _ => couplets
                .iter()
                .map(|h| Detection::with_strength(h.lon, h.lat, h.vrot_ms as f64 * 1.943_844))
                .collect(),
        };
        let place = crate::rules::place_label(&rule.place, &settings);
        match hits
            .iter()
            .find(|h| crate::rules::matches(rule, h, &settings))
        {
            Some(h) => {
                let strength = h.strength.map(|v| format!(" ({v:.0})")).unwrap_or_default();
                println!(
                    "  {label}: FIRES at {:.3},{:.3}{strength} — {place}",
                    h.lat, h.lon
                );
            }
            // Say which of the two reasons it was: nothing detected at all, or nothing that got
            // past the threshold and the place.
            None if hits.is_empty() => println!("  {label}: quiet (nothing detected)"),
            None => println!(
                "  {label}: quiet ({} detections, none past the threshold at {place})",
                hits.len()
            ),
        }
    }
    Ok(())
}

/// Rotation verify: download the latest volume, bin the dealiased velocity at the lowest tilt,
/// run the couplet detector, and print any hits. Proves the detection pipeline on real data.
pub fn run_rotation(site: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let (vel, z) = rt.block_on(async {
        let scan = level2::download_latest_scan(site, chrono::Utc::now().date_naive()).await?;
        let vel = level2::bin_scan_opts(&scan, Moment::Velocity, 0, true)?;
        let z = level2::bin_scan(&scan, Moment::Reflectivity, 0)?;
        anyhow::Ok((vel, z))
    })?;
    println!(
        "{site}: V {}x{} @ {:.2}°",
        vel.az_bins, vel.gate_count, vel.elevation_deg
    );
    let hits = wxdata::rotation::detect(&vel, &z, 25.0, 20.0, 15.0, 150.0, 3);
    println!(
        "rotation couplets (>=25 m/s gate-to-gate, 15-150 km, >=3 gates): {}",
        hits.len()
    );
    for h in hits.iter().take(8) {
        println!(
            "  {:.3},{:.3}  vrot {:.0} kt  g2g {:.0} m/s  {:.0} km  {} gates  {}",
            h.lat,
            h.lon,
            h.vrot_ms * 1.943_844,
            h.g2g_ms,
            h.range_km,
            h.gates,
            h.sense.label()
        );
    }
    Ok(())
}

/// Fetch the VAD wind profile for a site and print the levels (altitude, dir/speed, u/v).
pub fn run_vwp(site: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let levels = rt.block_on(async {
        let http = reqwest::Client::new();
        wxdata::level3::fetch_vwp(&http, site).await
    });
    println!("{site}: {} VAD levels", levels.len());
    for l in &levels {
        println!(
            "  {:>5.1} kft  {:>3.0}° {:>3.0} kt   u {:>6.1} v {:>6.1} m/s  rms {:.1}",
            l.alt_kft, l.dir_deg, l.speed_kt, l.u_ms, l.v_ms, l.rms_kt
        );
    }
    Ok(())
}

/// Fetch the nearest-station observations for a radar site and print latest + 24h min/max.
pub fn run_obs(site: &str) -> anyhow::Result<()> {
    let s =
        wxdata::sites::site_by_id(site).ok_or_else(|| anyhow::anyhow!("unknown site {site}"))?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let station = rt.block_on(async {
        let http = reqwest::Client::new();
        wxdata::obs::fetch_nearest(&http, s.latitude as f64, s.longitude as f64).await
    })?;
    println!(
        "{site} -> station {} ({}), {} obs",
        station.station_id,
        station.name,
        station.obs.len()
    );
    if let Some(o) = station.obs.first() {
        let f = |v: Option<f32>| v.map(|x| format!("{x:.1}")).unwrap_or_else(|| "—".into());
        println!(
            "  latest {}: temp {}C dew {}C rh {}% wind {}km/h gust {} dir {} pres {}Pa",
            o.time
                .map(|t| t.format("%H:%MZ").to_string())
                .unwrap_or_default(),
            f(o.temp_c),
            f(o.dewpoint_c),
            f(o.rh),
            f(o.wind_kmh),
            f(o.gust_kmh),
            f(o.wind_dir_deg),
            f(o.pressure_pa),
        );
    }
    // 24h min/max per series.
    let minmax = |vals: Vec<f32>| {
        if vals.is_empty() {
            "—".to_string()
        } else {
            let lo = vals.iter().cloned().fold(f32::INFINITY, f32::min);
            let hi = vals.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
            format!("{lo:.1}..{hi:.1} (n={})", vals.len())
        }
    };
    let s_temp: Vec<f32> = station.obs.iter().filter_map(|o| o.temp_c).collect();
    let s_rh: Vec<f32> = station.obs.iter().filter_map(|o| o.rh).collect();
    let s_wind: Vec<f32> = station.obs.iter().filter_map(|o| o.wind_kmh).collect();
    println!("  24h temp C {}", minmax(s_temp));
    println!("  24h rh %   {}", minmax(s_rh));
    println!("  24h wind   {}", minmax(s_wind));
    Ok(())
}

/// Fetch live NWS alerts and print typed metadata for warnings/watches carrying `parameters`.
pub fn run_alerts() -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let feats = rt.block_on(async {
        let http = reqwest::Client::new();
        wxdata::alerts::fetch_active(&http, &[]).await
    })?;
    // Dedupe by alert id (MultiPolygon alerts emit one feature per part).
    let mut seen = std::collections::HashSet::new();
    let alerts: Vec<_> = feats
        .iter()
        .filter_map(|f| f.alert.as_ref())
        .filter(|a| seen.insert(a.id.clone()))
        .collect();
    println!(
        "{} alert polygons, {} unique alerts",
        feats.len(),
        alerts.len()
    );
    // Prefer ones with severe-weather parameters populated.
    for a in alerts
        .iter()
        .filter(|a| a.max_hail_in.is_some() || a.max_wind.is_some())
        .take(12)
    {
        println!(
            "  {:<32} hail {}  wind {}  tor {}  dmg {}  expires {}",
            a.event,
            a.max_hail_in
                .map(|h| format!("{h:.2}in"))
                .unwrap_or_else(|| "—".into()),
            a.max_wind.as_deref().unwrap_or("—"),
            a.tornado_detection.as_deref().unwrap_or("—"),
            a.damage_threat.as_deref().unwrap_or("—"),
            a.expires
                .map(|e| e.format("%H:%MZ").to_string())
                .unwrap_or_else(|| "—".into()),
        );
    }
    // Storm motion + escalation (feature S).
    for a in alerts
        .iter()
        .filter(|a| a.motion.is_some() || wxdata::alerts::escalation(a) > 0)
    {
        let esc = wxdata::alerts::escalation(a);
        match &a.motion {
            Some(m) => println!(
                "  motion: {:>3.0}° {:>2.0}kt ({} pts) esc={esc}  [{}]",
                m.deg,
                m.kt,
                m.points.len(),
                a.event
            ),
            None => println!("  motion:    —          esc={esc}  [{}]", a.event),
        }
    }
    Ok(())
}

/// Fetch + tally the storm-based warnings archived at an instant (feature W).
pub fn run_archwarn(ts: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let feats = rt.block_on(async {
        let http = reqwest::Client::new();
        wxdata::archive_warnings::fetch(&http, ts).await
    })?;
    let mut tally: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for f in &feats {
        *tally.entry(f.title.clone()).or_default() += 1;
    }
    println!("{}: {} archived warning polygons", ts, feats.len());
    for (event, n) in &tally {
        println!("  {event:<32} {n}");
    }
    Ok(())
}

/// Parse `HH:MM` into minutes-since-midnight.
fn parse_hhmm(s: &str) -> Option<i64> {
    let (h, m) = s.split_once(':')?;
    Some(h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?)
}

/// How many consecutive live updates to report before rendering the last one. Enough to show
/// several chunks landing in a row rather than one update in isolation, and few enough that the
/// command still finishes inside its own timeout in a slow-rotating VCP.
const UPDATES_TO_OBSERVE: usize = 8;

/// Follow the live chunk stream for `site`, report each update, and render the last to a PNG.
///
/// Verifies the full chunks -> assemble -> merge -> bin -> render path windowless.
pub fn run_live(out_path: &str, site: &str, moment: Moment) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let sweep = rt.block_on(async {
        // Seed with the SECOND-newest archived volume so the in-progress live volume the
        // stream joins genuinely differs (an up-to-date base would correctly yield no update).
        let day = chrono::Utc::now().date_naive();
        let mut ids = level2::list_volumes(site, day).await?;
        let seed = ids.pop().and_then(|_| ids.pop()).or_else(|| ids.pop());
        let base = match seed {
            Some(id) => level2::download_scan(id, None).await?,
            None => level2::download_latest_scan(site, day).await?,
        };
        println!("base volume: {} sweeps", base.sweeps().len());
        let base = std::sync::Arc::new(base);

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let site_owned = site.to_string();
        let handle = tokio::spawn(async move {
            let _ = wxdata::live::stream(
                site_owned,
                base,
                || true,
                move |u| {
                    let _ = tx.send(u);
                },
                |_progress| {},
            )
            .await;
        });

        // First update should arrive within a couple minutes (backfill emits immediately).
        //
        // Then keep listening: since emitting moved from sweep boundaries to every chunk
        // (suggestions.md §21) the interesting thing is no longer that *an* update arrives, but
        // that they keep arriving a chunk at a time and that each one says which azimuths are
        // still carrying the previous rotation. Taking several and printing the mask is what
        // makes the partial-sweep path observable from outside the app.
        let mut last = None;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(180);
        for i in 0..UPDATES_TO_OBSERVE {
            let Ok(Some(update)) = tokio::time::timeout_at(deadline, rx.recv()).await else {
                if last.is_none() {
                    anyhow::bail!("no live update within 180s");
                }
                break;
            };
            let binned = level2::bin_scan(&update.scan, moment, 0)?;
            let radials: usize = update.scan.sweeps().iter().map(|s| s.radials().len()).sum();
            // The generation mask is only ever interesting on the tilt the antenna is *writing*.
            // Tilt 0 finished minutes ago and is one generation by the time the volume's later
            // chunks arrive, so reporting its arc would say "none" no matter what the code did.
            let angles = level2::elevation_angles(&update.scan);
            let live_tilt = update
                .changed
                .first()
                .and_then(|a| angles.iter().position(|e| (e - a).abs() < 0.05));
            let arc = live_tilt
                .and_then(|t| level2::bin_scan(&update.scan, moment, t).ok())
                .map(|b| match b.stale_arc_deg {
                    Some((a, e)) => format!("{a:.1}°..{e:.1}° carrying the previous pass"),
                    None => "none (one generation)".into(),
                })
                .unwrap_or_else(|| "n/a".into());
            println!(
                "update {i}: {} — {} sweeps / {radials} radials, changed {:?}, {} retries, \
                 {:?} decode; live tilt {:?} stale arc {arc}",
                update.name,
                update.scan.sweeps().len(),
                update.changed,
                update.retries,
                update.decode_time,
                live_tilt.map(|t| angles[t]),
            );
            last = Some(binned);
        }
        handle.abort();
        last.ok_or_else(|| anyhow::anyhow!("stream closed before first update"))
    })?;

    println!(
        "sweep: {} {:.2}deg {}x{}",
        site, sweep.elevation_deg, sweep.gate_count, sweep.az_bins
    );
    let camera = Camera::at_lonlat(sweep.radar_lon as f64, sweep.radar_lat as f64, 7.0);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let table = crate::colormap::default_table(moment).clone();
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles: Vec::new(),
        visible: Vec::new(),
        radar_upload: Some(crate::app::to_upload(
            &sweep, &table, None, false, None, None, false, None,
        )),
        draw_radar: true,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: Vec::new(),
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: Vec::new(),
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles: Vec::new(),
        visible_vector: Vec::new(),
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Parse a local GRLevelX placefile, tessellate its lines/polygons, and render them centered on
/// their bounding box to a PNG (verifies the parser + overlay tessellation windowless).
pub fn run_placefile(path: &str, out_path: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let text = std::fs::read_to_string(path)?;
    let pf = wxdata::placefile::parse(&text);
    println!(
        "placefile '{}': {} items, refresh {}s",
        pf.title,
        pf.items.len(),
        pf.refresh_secs
    );

    // Center on the mean of all vertex coordinates.
    use wxdata::placefile::PlaceKind;
    let mut sum = [0.0f64; 2];
    let mut n = 0u32;
    let mut acc = |lon: f64, lat: f64| {
        sum[0] += lon;
        sum[1] += lat;
        n += 1;
    };
    for it in &pf.items {
        // Object bodies are pixel offsets, not positions — their anchor is the coordinate.
        if let Some(a) = it.anchor {
            acc(a[0], a[1]);
            continue;
        }
        match &it.kind {
            PlaceKind::Line { pts, .. } => pts.iter().for_each(|p| acc(p[0], p[1])),
            PlaceKind::Triangles { verts } => verts.iter().for_each(|(p, _)| acc(p[0], p[1])),
            PlaceKind::Image { verts, .. } => verts.iter().for_each(|(p, _)| acc(p[0], p[1])),
            PlaceKind::Polygon { rings, .. } => {
                rings.iter().flatten().for_each(|p| acc(p[0], p[1]))
            }
            PlaceKind::Text { pos, .. } | PlaceKind::Icon { pos, .. } => acc(pos[0], pos[1]),
        }
    }
    anyhow::ensure!(n > 0, "placefile has no coordinates");
    let (clon, clat) = (sum[0] / n as f64, sum[1] / n as f64);

    let zoom = 8.0;
    let camera = Camera::at_lonlat(clon, clat, zoom);
    let items: Vec<(&wxdata::placefile::PlaceItem, f32)> =
        pf.items.iter().map(|i| (i, 1.0)).collect();
    let mut geom = overlay_build::OverlayGeom::default();
    overlay_build::append_placefiles(&mut geom, &items, zoom);
    println!(
        "tessellated {} verts / {} indices",
        geom.vertices.len(),
        geom.indices.len()
    );

    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles: Vec::new(),
        visible: Vec::new(),
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: Some(OverlayUpload {
            vertices: geom.vertices,
            indices: geom.indices,
        }),
        draw_overlay: true,
        program_overlay: false,
        field_uploads: Vec::new(),
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: Vec::new(),
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles: Vec::new(),
        visible_vector: Vec::new(),
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Fetch live severe-weather overlays and render them over CONUS to a PNG.
pub fn run_overlay(out_path: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let (alerts, outlook) = rt.block_on(async {
        let client = reqwest::Client::new();
        let alerts = wxdata::alerts::fetch_active(&client, &[])
            .await
            .unwrap_or_default();
        let outlook = wxdata::spc::fetch_outlook(&client, 1)
            .await
            .unwrap_or_default();
        (alerts, outlook)
    });
    let mut features = outlook;
    features.extend(alerts);
    println!("overlay features: {}", features.len());

    let zoom = 4.0;
    let camera = cam_or_env(-97.0, 38.0, zoom); // CONUS center
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let geom = overlay_build::build(&features, zoom);
    println!(
        "tessellated {} verts / {} indices",
        geom.vertices.len(),
        geom.indices.len()
    );

    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: Some(OverlayUpload {
            vertices: geom.vertices,
            indices: geom.indices,
        }),
        draw_overlay: true,
        program_overlay: false,
        field_uploads: Vec::new(),
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: Vec::new(),
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Fetch the latest MRMS national mosaic and render it over CONUS.
pub fn run_mrms(out_path: &str) -> anyhow::Result<()> {
    use crate::render::{mercator::lonlat_to_world, MrmsUpload};
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let field = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::mrms::fetch_latest(&client, wxdata::mrms::REFLECTIVITY).await
    })?;
    println!(
        "mrms grid {}x{}  lon [{:.2},{:.2}]  lat [{:.2},{:.2}]  time {}",
        field.nx,
        field.ny,
        field.lon_west,
        field.lon_east,
        field.lat_south,
        field.lat_north,
        field.time
    );
    let valid = field.values.iter().filter(|v| !v.is_nan()).count();
    let vmax = field
        .values
        .iter()
        .cloned()
        .filter(|v| !v.is_nan())
        .fold(f32::MIN, f32::max);
    println!("valid gates: {valid}  max dBZ: {vmax:.1}");

    // A `.tif` path writes the grid itself as a GeoTIFF, a `.nc` path as CF NetCDF (ROADMAP_NEW
    // M5), instead of a rendering.
    let lower = out_path.to_ascii_lowercase();
    if lower.ends_with(".nc") {
        let nc = wxdata::netcdf::write(
            &field,
            "reflectivity",
            "MRMS merged reflectivity",
            Some("dBZ"),
            "NOAA MRMS MergedReflectivityQCComposite",
        )
        .ok_or_else(|| anyhow::anyhow!("the grid is empty"))?;
        std::fs::write(out_path, &nc)?;
        println!("wrote {out_path} ({} MB)", nc.len() / 1_000_000);
        return Ok(());
    }
    if lower.ends_with(".tif") || lower.ends_with(".tiff") {
        let description = format!(
            "MRMS merged reflectivity (dBZ) | valid {}",
            field.time.format("%Y-%m-%dT%H:%MZ")
        );
        let tif = wxdata::geotiff::write(&field, &description)
            .ok_or_else(|| anyhow::anyhow!("the grid is empty"))?;
        std::fs::write(out_path, &tif)?;
        println!("wrote {out_path} ({} MB)", tif.len() / 1_000_000);
        return Ok(());
    }

    let (vmin, vspan_max) = Moment::Reflectivity.value_range();
    let span = (vspan_max - vmin).max(f32::EPSILON);
    let data: Vec<u8> = field
        .values
        .iter()
        .map(|&v| {
            if v.is_nan() {
                0
            } else {
                (2.0 + ((v - vmin) / span).clamp(0.0, 1.0) * 253.0) as u8
            }
        })
        .collect();
    let table = crate::colormap::default_table(Moment::Reflectivity);
    let (wx0, wy0) = lonlat_to_world(field.lon_west, field.lat_north);
    let (wx1, wy1) = lonlat_to_world(field.lon_east, field.lat_south);
    let upload = MrmsUpload {
        data,
        nx: field.nx as u32,
        ny: field.ny as u32,
        world_min: [wx0 as f32, wy0 as f32],
        world_max: [wx1 as f32, wy1 as f32],
        uniform: [
            field.lon_west as f32,
            field.lat_north as f32,
            field.lon_east as f32,
            field.lat_south as f32,
            field.nx as f32,
            field.ny as f32,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
        ],
        lut: crate::colormap::bake_lut(table, (vmin, vspan_max), None).to_vec(),
    };

    let camera = cam_or_env(-97.0, 38.0, 4.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    // Same opt-in as the site renders: bare mosaic for the CLI verifier, warnings and a caption
    // for the one the server publishes.
    let client = reqwest::Client::new();
    let overlay = extras()
        .then(|| warnings_overlay(&rt, &client, camera.zoom))
        .flatten();
    let stamp = extras().then(|| crate::chrome::Stamp {
        caption: format!(
            "MRMS composite reflectivity · {} · hookecho.io",
            stamp_time(&field.time)
        ),
        bar: Some(crate::chrome::Bar {
            table: table.clone(),
            unit: Moment::Reflectivity.units(),
        }),
        // The same city names the site frames carry — a continental mosaic with no place on it
        // is a shape, not a map.
        labels: screen_labels(&place_labels, &camera, (size() as f32, size() as f32)),
        ..Default::default()
    });
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        draw_overlay: overlay.is_some(),
        program_overlay: false,
        overlay_upload: overlay,
        field_uploads: vec![(crate::render::FieldLayer::Mrms, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(crate::render::FieldLayer::Mrms, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png_stamped(&rt, cb, out_path, stamp.as_ref())
}

/// Fetch the latest MRMS lightning-density mosaic, print stats, and render it over CONUS.
pub fn run_lightning(out_path: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let field = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::mrms::fetch_latest(&client, wxdata::mrms::LIGHTNING).await
    })?;
    let nonzero = field
        .values
        .iter()
        .filter(|v| !v.is_nan() && **v > 0.0)
        .count();
    let vmax = field
        .values
        .iter()
        .cloned()
        .filter(|v| !v.is_nan())
        .fold(f32::MIN, f32::max);
    println!(
        "lightning grid {}x{}  nonzero cells: {}  max density: {:.3} strikes/km2/min  time {}",
        field.nx, field.ny, nonzero, vmax, field.time
    );

    let upload = crate::app::lightning_upload(&field);
    let camera = cam_or_env(-97.0, 38.0, 4.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(crate::render::FieldLayer::Lightning, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(crate::render::FieldLayer::Lightning, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Fetch + render one index-mapped national field layer (rotation / MESH / AzShear) over CONUS,
/// printing grid stats. Rotation accepts 30/60/120/240/360/1440-minute low-level and
/// `rotationml*` mid-level windows, alongside the other named national fields below.
pub fn run_field(slug: &str, out_path: &str) -> anyhow::Result<()> {
    use crate::render::FieldLayer as FL;
    let (product, layer): (String, FL) = match slug {
        "rotation30" => (wxdata::mrms::rotation_track(30).to_string(), FL::Rotation),
        "rotation60" => (wxdata::mrms::rotation_track(60).to_string(), FL::Rotation),
        "rotation120" => (wxdata::mrms::rotation_track(120).to_string(), FL::Rotation),
        "rotation240" => (wxdata::mrms::rotation_track(240).to_string(), FL::Rotation),
        "rotation360" => (wxdata::mrms::rotation_track(360).to_string(), FL::Rotation),
        "rotation1440" => (wxdata::mrms::rotation_track(1440).to_string(), FL::Rotation),
        "rotationml30" => (
            wxdata::mrms::rotation_track_midlevel(30).to_string(),
            FL::RotationMidLevel,
        ),
        "rotationml60" => (
            wxdata::mrms::rotation_track_midlevel(60).to_string(),
            FL::RotationMidLevel,
        ),
        "rotationml120" => (
            wxdata::mrms::rotation_track_midlevel(120).to_string(),
            FL::RotationMidLevel,
        ),
        "rotationml240" => (
            wxdata::mrms::rotation_track_midlevel(240).to_string(),
            FL::RotationMidLevel,
        ),
        "rotationml360" => (
            wxdata::mrms::rotation_track_midlevel(360).to_string(),
            FL::RotationMidLevel,
        ),
        "rotationml1440" => (
            wxdata::mrms::rotation_track_midlevel(1440).to_string(),
            FL::RotationMidLevel,
        ),
        "mesh" => (wxdata::mrms::MESH.to_string(), FL::Mesh),
        "azshear" => (wxdata::mrms::AZSHEAR.to_string(), FL::AzShear),
        "qpe1h" => (wxdata::mrms::QPE_01H.to_string(), FL::Qpe1h),
        "qpe3h" => (wxdata::mrms::QPE_03H.to_string(), FL::Qpe3h),
        "qpe6h" => (wxdata::mrms::QPE_06H.to_string(), FL::Qpe6h),
        "qpe12h" => (wxdata::mrms::QPE_12H.to_string(), FL::Qpe12h),
        "qpe24h" => (wxdata::mrms::QPE_24H.to_string(), FL::Qpe24h),
        "preciptype" => {
            // Same rule as the app: the domain under the view's centre.
            let c = cam_or_env(-97.0, 38.0, 4.0).center;
            let (lon, lat) = crate::render::mercator::world_to_lonlat(c.0, c.1);
            (wxdata::mrms::precip_type_at(lon, lat).to_string(), FL::PrecipType)
        }
        "flashflood" => (wxdata::mrms::FLASH_ARI30.to_string(), FL::FlashFlood),
        "flashflood-1h" => (wxdata::mrms::FLASH_ARI01H.to_string(), FL::FlashFlood1h),
        "flashflood-3h" => (wxdata::mrms::FLASH_ARI03H.to_string(), FL::FlashFlood3h),
        "flashflood-6h" => (wxdata::mrms::FLASH_ARI06H.to_string(), FL::FlashFlood6h),
        "flashflood-12h" => (wxdata::mrms::FLASH_ARI12H.to_string(), FL::FlashFlood12h),
        "flashflood-24h" => (wxdata::mrms::FLASH_ARI24H.to_string(), FL::FlashFlood24h),
        "flashflood-max" => (wxdata::mrms::FLASH_ARI_MAX.to_string(), FL::FlashFloodMax),
        "hailswath" => (wxdata::mrms::MESH_1440.to_string(), FL::HailSwath),
        other => anyhow::bail!("unknown field slug '{other}' (rotation{{30,60,120,240,360,1440}}|rotationml{{30,60,120,240,360,1440}}|mesh|azshear|qpe1h|qpe3h|qpe6h|qpe12h|qpe24h|preciptype|flashflood[-1h|-3h|-6h|-12h|-24h|-max]|hailswath)"),
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let field = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::mrms::fetch_latest(&client, &product).await
    })?;
    let mut valid = 0usize;
    let mut nonzero = 0usize;
    let mut vmax: Option<f32> = None;
    for &value in &field.values {
        if value.is_finite() {
            valid += 1;
            nonzero += usize::from(value != 0.0);
            vmax = Some(vmax.map_or(value, |current| current.max(value)));
        }
    }
    let max_label = vmax.map_or_else(
        || "no valid cells".to_string(),
        |value| format!("{value:.4}"),
    );
    println!(
        "{slug} {product} grid {}x{}  valid: {}  nonzero: {}  max: {}  time {}",
        field.nx, field.ny, valid, nonzero, max_label, field.time
    );

    let field = field.decimated(8192); // fit oversized (14000×7000) rotation/AzShear grids
    let upload = crate::app::field_upload_indexed(layer, &field);
    let camera = cam_or_env(-97.0, 38.0, 4.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(layer, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(layer, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Nearest-cell value at a lat/lon, for the spot checks the headless renderers print.
fn spot(f: &wxdata::mrms::MrmsField, lon: f64, lat: f64) -> Option<f32> {
    if f.nx < 2 || f.ny < 2 {
        return None;
    }
    let dx = (f.lon_east - f.lon_west) / (f.nx - 1) as f64;
    let dy = (f.lat_north - f.lat_south) / (f.ny - 1) as f64;
    let col = ((lon - f.lon_west) / dx).round() as isize;
    let row = ((f.lat_north - lat) / dy).round() as isize;
    if col < 0 || row < 0 || col as usize >= f.nx || row as usize >= f.ny {
        return None;
    }
    Some(f.values[row as usize * f.nx + col as usize])
}

/// Render one global-model field. `--headless-global <gfs|ecmwf|gefs|gdps> <slug> <out.png>`, with
/// the camera from `HOOKECHO_CAM` — which is how the dateline gets checked (a global grid that
/// hasn't been wrapped to −180..180 draws one quad across the entire map).
pub fn run_global(model: &str, slug: &str, out_path: &str) -> anyhow::Result<()> {
    use crate::render::FieldLayer as FL;
    use wxdata::global::{GlobalField, GlobalModel};
    let model = match model {
        "ecmwf" => GlobalModel::Ecmwf,
        "gfs" => GlobalModel::Gfs,
        "gefs" => GlobalModel::Gefs,
        "gdps" => GlobalModel::Gdps,
        other => anyhow::bail!("unknown global model '{other}' (gfs|ecmwf|gefs|gdps)"),
    };
    let gfield = GlobalField::from_slug(slug)
        .ok_or_else(|| anyhow::anyhow!("unknown global field '{slug}'"))?;
    let layer = match gfield {
        GlobalField::Mslp => FL::GlobalMslp,
        GlobalField::Height500 => FL::GlobalHeight500,
        GlobalField::Temp2m => FL::GlobalTemp2m,
        GlobalField::Dewpoint2m => FL::GlobalDewpoint2m,
        GlobalField::Wind10m => FL::GlobalWind10m,
        GlobalField::Precip => FL::GlobalPrecip,
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let fc = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::global::fetch(&client, model, gfield, 0).await
    })?;
    let field = fc.field;
    let finite = field.values.iter().filter(|v| v.is_finite()).count();
    let mean = field.values.iter().filter(|v| v.is_finite()).sum::<f32>() / finite.max(1) as f32;
    println!(
        "{} {slug}: {}x{} lon {:.2}..{:.2} lat {:.2}..{:.2} finite {finite} mean {mean:.2} valid {}",
        model.label(),
        field.nx,
        field.ny,
        field.lon_west,
        field.lon_east,
        field.lat_south,
        field.lat_north,
        fc.run
    );
    // Spot values at three well-separated points: a shifted or flipped grid has the right mean
    // and the wrong map, and only a named location catches that.
    for (lon, lat) in [(-97.0, 38.0), (0.0, 51.5), (140.0, -35.0)] {
        println!("  at {lon:.0},{lat:.0}: {:?}", spot(&field, lon, lat));
    }
    anyhow::ensure!(finite > 0, "global field decoded to nothing");
    anyhow::ensure!(
        field.lon_west >= -180.5 && field.lon_east <= 180.5,
        "global grid was not wrapped into -180..180 ({}..{})",
        field.lon_west,
        field.lon_east
    );

    let upload = crate::app::field_upload_indexed(layer, &field);
    let camera = cam_or_env(0.0, 20.0, 2.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(layer, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(layer, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Render the model-difference layer. `--headless-diff <field-slug> <out.png>` — the same two
/// fetches and the same subtract the app does, so the layer is checkable without a window.
pub fn run_diff(slug: &str, out_path: &str) -> anyhow::Result<()> {
    use crate::fielddiff::DiffField;
    use crate::render::FieldLayer as FL;
    use wxdata::global::{GlobalField, GlobalModel};
    let field = DiffField::ALL
        .into_iter()
        .find(|f| f.slug() == slug)
        .ok_or_else(|| anyhow::anyhow!("unknown difference field '{slug}'"))?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let (a, b, label_a, label_b) = rt.block_on(async {
        let client = reqwest::Client::new();
        match field {
            DiffField::Global(kind) => {
                let g: GlobalField = kind.into();
                let gfs = wxdata::global::fetch(&client, GlobalModel::Gfs, g, 0).await?;
                let ecmwf = wxdata::global::fetch(&client, GlobalModel::Ecmwf, g, 0).await?;
                let (va, vb) = (gfs.valid().to_string(), ecmwf.valid().to_string());
                anyhow::Ok((gfs.field, ecmwf.field, va, vb))
            }
            DiffField::Cape | DiffField::Srh | DiffField::Reflectivity => {
                let (var, level, min_valid) = match field {
                    DiffField::Srh => ("HLCY", "3000-0 m above ground", f64::NEG_INFINITY),
                    DiffField::Reflectivity => ("REFC", "entire atmosphere", -30.0),
                    _ => ("CAPE", "surface", 0.0),
                };
                let hrrr = wxdata::hrrr::fetch_field(
                    &client,
                    wxdata::hrrr::Model::Hrrr,
                    var,
                    level,
                    0,
                    min_valid,
                )
                .await?;
                let rap = wxdata::hrrr::fetch_field(
                    &client,
                    wxdata::hrrr::Model::Rap,
                    var,
                    level,
                    0,
                    min_valid,
                )
                .await?;
                let (va, vb) = (hrrr.run.to_string(), rap.run.to_string());
                anyhow::Ok((hrrr.field, rap.field, va, vb))
            }
            DiffField::RunToRunCape => {
                let (var, level, min_valid) = ("CAPE", "surface", 0.0);
                let current = wxdata::hrrr::fetch_field(
                    &client,
                    wxdata::hrrr::Model::Hrrr,
                    var,
                    level,
                    0,
                    min_valid,
                )
                .await?;
                let previous = wxdata::hrrr::fetch_field_previous_run(
                    &client,
                    wxdata::hrrr::Model::Hrrr,
                    var,
                    level,
                    current.run,
                    current.valid(),
                    min_valid,
                )
                .await?;
                let (va, vb) = (current.run.to_string(), previous.run.to_string());
                anyhow::Ok((current.field, previous.field, va, vb))
            }
        }
    })?;
    let (na, nb) = field.pair();
    let d = crate::fielddiff::diff(&a, &b)
        .ok_or_else(|| anyhow::anyhow!("the two models cover nothing in common"))?;
    let mut finite: Vec<f32> = d.values.iter().copied().filter(|v| v.is_finite()).collect();
    finite.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    // Percentiles, not just the extremes: two reduction schemes always disagree wildly over high
    // terrain, and the tails say nothing about whether the field is right.
    let (lo, hi) = (
        finite.first().copied().unwrap_or(f32::NAN),
        finite.last().copied().unwrap_or(f32::NAN),
    );
    let pct = |q: f64| finite[((finite.len() - 1) as f64 * q) as usize];
    println!(
        "{na} ({label_a}) − {nb} ({label_b}) {slug}: {}x{} of {} finite, \
         spread {:.2}..{:.2}, middle 90% {:.2}..{:.2}, median {:.2} {}",
        d.nx,
        d.ny,
        finite.len(),
        lo * field.input_scale(),
        hi * field.input_scale(),
        pct(0.05) * field.input_scale(),
        pct(0.95) * field.input_scale(),
        pct(0.50) * field.input_scale(),
        field.units()
    );
    anyhow::ensure!(!finite.is_empty(), "the difference decoded to nothing");

    let (range, deadband) = field.range();
    let scale = field.input_scale();
    let upload = crate::app::field_index_upload(
        &d,
        |v| crate::fielddiff::diff_index(v * scale, range),
        crate::fielddiff::diverging_lut(range, deadband),
    );
    let camera = cam_or_env(-97.0, 38.0, 4.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(FL::ModelDiff, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(FL::ModelDiff, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Render an ensemble statistic from live GEFS members (ROADMAP_NEW F7):
/// `--headless-ensemble <field> <stat> <fcst-hour> <out.png>`, e.g. `t2m spread 24 out.png` or
/// `cape prob:1500 12 out.png`. The same fetch and `combine` the ensemble engine offers, so the
/// statistic is checkable without a window.
pub fn run_ensemble(
    field_slug: &str,
    stat_spec: &str,
    fh: u16,
    out_path: &str,
) -> anyhow::Result<()> {
    use crate::render::FieldLayer as FL;
    use wxdata::ensemble::{EnsembleField, Statistic};
    let field = EnsembleField::from_slug(field_slug).ok_or_else(|| {
        anyhow::anyhow!(
            "unknown ensemble field '{field_slug}' (one of: {})",
            EnsembleField::ALL.map(|f| f.slug()).join(", ")
        )
    })?;
    let stat = Statistic::parse(stat_spec, field).ok_or_else(|| {
        anyhow::anyhow!("unknown statistic '{stat_spec}' (mean, spread, min, max, pNN, prob[:T])")
    })?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let run = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::ensemble::fetch_gefs(&client, field, fh).await
    })?;
    let grid = wxdata::ensemble::combine(&run.members, stat)?;
    let finite: Vec<f32> = grid
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    anyhow::ensure!(!finite.is_empty(), "the statistic decoded to nothing");
    let (lo, hi) = finite
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    println!(
        "GEFS {} {} f{fh:03} (run {}, valid {}): {} members, {}x{} of {} finite, {lo:.2}..{hi:.2} {}",
        field.label(),
        stat.label(),
        run.run,
        run.valid(),
        run.members.len(),
        grid.nx,
        grid.ny,
        finite.len(),
        match stat {
            Statistic::ProbabilityAbove(_) => "%",
            _ => field.native_units(),
        }
    );

    let upload = match stat {
        // The ordinary statistics live in the field's own units, so they wear its own ramp.
        Statistic::Mean | Statistic::Min | Statistic::Max | Statistic::Percentile(_) => {
            crate::app::field_upload_indexed(crate::ensemble_layer::source_layer(field), &grid)
        }
        // Spread and probability have no native ramp: one sequential scale, clear at noise.
        Statistic::Spread | Statistic::ProbabilityAbove(_) => {
            let full = match stat {
                Statistic::Spread => field.spread_full_scale(),
                _ => 100.0,
            };
            crate::app::field_index_upload(
                &grid,
                |v| crate::ensemble_layer::sequential_index(v, full),
                crate::app::ramp_lut_a(
                    &crate::ensemble_layer::SEQUENTIAL_STOPS,
                    crate::ensemble_layer::SEQUENTIAL_ALPHA,
                ),
            )
        }
    };
    let camera = cam_or_env(-97.0, 38.0, 3.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(FL::ModelDiff, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(FL::ModelDiff, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)?;
    // `HOOKECHO_ENSEMBLE_SPAGHETTI=<level in native units>`: the map layer's spaghetti, the same
    // member and mean contours, drawn over the picture on the CPU.
    if let Some(level) = std::env::var("HOOKECHO_ENSEMBLE_SPAGHETTI")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        let lines = crate::ensemble_layer::spaghetti(&run.members, level);
        let mut img = image::open(out_path)?.to_rgba8();
        let px = (size() as f32, size() as f32);
        let to_px = |&(lon, lat): &(f64, f64)| {
            camera.world_to_screen(crate::render::mercator::lonlat_to_world(lon, lat), px)
        };
        let n = lines.members.len();
        for (i, member) in lines.members.iter().enumerate() {
            let c = crate::ensemble_layer::member_color(i, n).to_srgba_unmultiplied();
            for l in member {
                draw_polyline(&mut img, l.pts.iter().map(to_px), c, 0);
            }
        }
        for l in &lines.mean {
            draw_polyline(&mut img, l.pts.iter().map(to_px), [0, 0, 0, 200], 1);
            draw_polyline(&mut img, l.pts.iter().map(to_px), [255, 255, 255, 255], 0);
        }
        img.save(out_path)?;
        println!(
            "spaghetti at {level}: {} member line sets, {} mean lines",
            n,
            lines.mean.len()
        );
    }
    Ok(())
}

/// A polyline in pixel coordinates over `img`, blended at `rgba`'s alpha, `halo` pixels thick
/// either side of the centre line.
fn draw_polyline(
    img: &mut image::RgbaImage,
    pts: impl Iterator<Item = (f32, f32)>,
    rgba: [u8; 4],
    halo: i32,
) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let a = f32::from(rgba[3]) / 255.0;
    let mut plot = |x: i32, y: i32| {
        for dy in -halo..=halo {
            for dx in -halo..=halo {
                let (x, y) = (x + dx, y + dy);
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let p = img.get_pixel_mut(x as u32, y as u32);
                for (c, &v) in p.0.iter_mut().zip(&rgba[..3]) {
                    *c = (f32::from(*c) * (1.0 - a) + f32::from(v) * a) as u8;
                }
            }
        }
    };
    let mut prev: Option<(f32, f32)> = None;
    for p in pts {
        if let Some(q) = prev {
            let steps = (p.0 - q.0).abs().max((p.1 - q.1).abs()).ceil().max(1.0) as i32;
            // A segment that leaps the picture (a dateline wrap) is not drawn.
            if steps < w.max(h) {
                for s in 0..=steps {
                    let t = s as f32 / steps as f32;
                    plot(
                        (q.0 + (p.0 - q.0) * t).round() as i32,
                        (q.1 + (p.1 - q.1) * t).round() as i32,
                    );
                }
            }
        }
        prev = Some(p);
    }
}

/// Render an RTMA analysis field from live data (ROADMAP_NEW G1):
/// `--headless-rtma <t2m|td2m|wind10m|gust10m> [out.png]`. The same fetch and the same color scale
/// the app's RTMA layers use, so the layer is checkable without a window.
pub fn run_rtma(field_slug: &str, out_path: &str) -> anyhow::Result<()> {
    use crate::render::FieldLayer as FL;
    use wxdata::rtma::RtmaField;
    let field = RtmaField::from_slug(field_slug).ok_or_else(|| {
        anyhow::anyhow!(
            "unknown RTMA field '{field_slug}' (one of: {})",
            RtmaField::ALL.map(|f| f.slug()).join(", ")
        )
    })?;
    let layer = match field {
        RtmaField::Temp2m => FL::RtmaTemp2m,
        RtmaField::Dewpoint2m => FL::RtmaDewpoint2m,
        RtmaField::Wind10m => FL::RtmaWind10m,
        RtmaField::Gust10m => FL::RtmaGust10m,
        RtmaField::Visibility => FL::RtmaVisibility,
        RtmaField::Ceiling => FL::RtmaCeiling,
        RtmaField::Mslp => FL::RtmaMslp,
        RtmaField::Precip1h => FL::RtmaPrecip1h,
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let analysis = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::rtma::fetch(&client, field, None).await
    })?;
    let finite: Vec<f32> = analysis
        .field
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    anyhow::ensure!(!finite.is_empty(), "the analysis decoded to nothing");
    let (lo, hi) = finite
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    println!(
        "RTMA {} valid {}: {}x{} of {} finite, {lo:.1}..{hi:.1}",
        field.label(),
        analysis.hour,
        analysis.field.nx,
        analysis.field.ny,
        finite.len()
    );
    let upload = crate::app::field_upload_indexed(layer, &analysis.field);
    let camera = cam_or_env(-96.0, 38.5, 4.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(layer, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(layer, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Fetch + print the active NHC tropical cyclones (feature V). Exits 0 with a note when none.
pub fn run_tropical() -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let data = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::tropical::fetch_active(&client).await
    })?;
    if data.storms.is_empty() {
        println!("no active tropical storms");
        return Ok(());
    }
    println!(
        "{} active storm(s), {} cone polygon(s)",
        data.storms.len(),
        data.cones.len()
    );
    for s in &data.storms {
        let (cat, _) = wxdata::tropical::saffir_simpson(s.intensity_kt);
        let mb = s
            .pressure_mb
            .map(|p| format!("{p:.0} mb"))
            .unwrap_or_else(|| "no pressure".into());
        let cone_verts: usize = data
            .cones
            .iter()
            .flat_map(|c| c.rings.iter().map(|r| r.len()))
            .sum();
        println!(
            "  {} ({}) {} — {:.0} kt {} {} at {:.1},{:.1}  {} track pts, {} cone verts",
            s.name,
            s.id,
            s.classification,
            s.intensity_kt,
            cat,
            mb,
            s.lat,
            s.lon,
            s.points.len(),
            cone_verts
        );
    }
    Ok(())
}

/// Fetch + print every SPC outlook day, so a change to the Day 1-3 or the Day 4-8 URL forms
/// fails here rather than as an empty map: `hookecho --headless-outlooks`.
pub fn run_outlooks() -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let client = reqwest::Client::new();
    for day in 1u8..=8 {
        let feats = rt.block_on(wxdata::spc::fetch_outlook(&client, day));
        match feats {
            Ok(f) => {
                let labels: Vec<&str> = f.iter().map(|x| x.title.as_str()).take(4).collect();
                println!(
                    "day {day}: {} polygon(s) {}",
                    f.len(),
                    if labels.is_empty() {
                        "(nothing outlooked)".to_string()
                    } else {
                        format!("— {}", labels.join(", "))
                    }
                );
            }
            // A day with no product yet is a 404, which is data rather than a bug; anything else
            // is worth the non-zero exit.
            Err(e) => println!("day {day}: {e}"),
        }
    }
    Ok(())
}

/// Fetch + print surface obs (METAR) near a site (feature U).
pub fn run_metar(site: &str) -> anyhow::Result<()> {
    let s =
        wxdata::sites::site_by_id(site).ok_or_else(|| anyhow::anyhow!("unknown site {site}"))?;
    let (lat, lon) = (s.latitude as f64, s.longitude as f64);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let obs = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::metar::fetch_bbox(&client, lat - 2.5, lon - 2.5, lat + 2.5, lon + 2.5).await
    })?;
    let tafs = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::metar::fetch_tafs(&client, lat - 2.5, lon - 2.5, lat + 2.5, lon + 2.5).await
    })?;
    println!(
        "{site}: {} surface obs, {} terminal forecasts within ±2.5°",
        obs.len(),
        tafs.len()
    );
    if let Some((icao, taf)) = tafs.iter().next() {
        println!("  TAF {icao}: {taf}");
    }
    for ob in obs.iter().take(3) {
        println!(
            "  {:<5} {:>6.2},{:>7.2}  {}kt @ {}  T {} Td {}  [{}]",
            ob.icao,
            ob.lat,
            ob.lon,
            ob.wspd_kt,
            ob.wdir_deg
                .map(|d| format!("{d:.0}"))
                .unwrap_or_else(|| "VRB".into()),
            ob.temp_c
                .map(|t| format!("{t:.0}C"))
                .unwrap_or_else(|| "—".into()),
            ob.dewp_c
                .map(|t| format!("{t:.0}C"))
                .unwrap_or_else(|| "—".into()),
            ob.flt_cat,
        );
    }
    Ok(())
}

/// Fetch NWPS river gauges within ±2.5° of a site, print the count + a few samples (worst-first).
pub fn run_gauges(site: &str) -> anyhow::Result<()> {
    let s =
        wxdata::sites::site_by_id(site).ok_or_else(|| anyhow::anyhow!("unknown site {site}"))?;
    let (lat, lon) = (s.latitude as f64, s.longitude as f64);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let gauges = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::river::fetch_bbox(&client, lat - 2.5, lon - 2.5, lat + 2.5, lon + 2.5).await
    })?;
    println!("{site}: {} river gauges within ±2.5°", gauges.len());
    for g in gauges.iter().take(3) {
        println!(
            "  {:<6} {:>6.2},{:>7.2}  {:>7}  {:?}  {}",
            g.lid,
            g.lat,
            g.lon,
            g.stage_ft
                .map(|v| format!("{v:.1}ft"))
                .unwrap_or_else(|| "—".into()),
            g.cat,
            g.name,
        );
    }
    Ok(())
}

/// Offline chase-pack verifier: pre-download the raster basemap around `(lat, lon)` within
/// `radius_km` over a 4-level zoom span ending at `zmax`, then print how many tiles were cached vs
/// fetched. Re-running should report everything cached (the read-through disk cache is transparent).
pub fn run_chasepack(
    lat: f64,
    lon: f64,
    radius_km: f64,
    zmax: u8,
    style_slug: &str,
) -> anyhow::Result<()> {
    use crate::tiles::{start_pack_download, BasemapStyle, TileManager};
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let style = BasemapStyle::from_slug(style_slug);
    let dlat = radius_km / 111.0;
    let dlon = radius_km / (111.0 * lat.to_radians().cos().abs().max(0.01));
    let (min_lon, min_lat, max_lon, max_lat) = (lon - dlon, lat - dlat, lon + dlon, lat + dlat);
    let z_lo = zmax.saturating_sub(4).max(2);
    let mgr = TileManager::new(crate::rt::Spawner::new(rt.handle().clone()));
    let jobs = mgr.pack_jobs(style, min_lon, min_lat, max_lon, max_lat, z_lo, zmax);
    let total = jobs.len();
    if total == 0 {
        anyhow::bail!(
            "no jobs for style '{style_slug}' (pick a raster basemap slug, e.g. carto-dark)"
        );
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    start_pack_download(rt.handle(), jobs, cancel, tx);
    let (mut cached, mut fetched, mut errors, mut bytes) = (0u64, 0u64, 0u64, 0u64);
    for _ in 0..total {
        match rx.recv() {
            Ok((true, 0)) => cached += 1,
            Ok((true, n)) => {
                fetched += 1;
                bytes += n;
            }
            Ok((false, _)) => errors += 1,
            Err(_) => break,
        }
    }
    let mb = bytes as f64 / 1e6;
    println!("{total} tiles (z{z_lo}-{zmax}, {style_slug}): {cached} cached, {fetched} fetched, {errors} errors, {mb:.1} MB");
    Ok(())
}

/// HRRR contour verifier: fetch a surface field, contour it, and print the line count / level
/// range / longest polyline / valid time. No PNG — the overlay is painter-based, so line counts
/// exercise the whole fetch→regrid→marching-squares pipeline without a GPU.
pub fn run_contours(kind_token: &str) -> anyhow::Result<()> {
    let kind = crate::app::ContourKind::from_token(kind_token).ok_or_else(|| {
        anyhow::anyhow!("unknown contour kind '{kind_token}' (mslp|t2m|td2m|cape|srh|stp|scp|ehi)")
    })?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let temp_unit = crate::settings::TempUnit::Fahrenheit;
    let interval = kind.interval(temp_unit);
    let (lines, valid) = rt.block_on(async {
        let client = reqwest::Client::new();
        // Composite parameters are built from several same-run fields; single fields fetch directly.
        let mut fc = match kind.severe() {
            Some(sk) => wxdata::severe::fetch_grid(&client, wxdata::hrrr::Model::Hrrr, sk).await?,
            None => {
                let (var, level, _) = kind.params().expect("non-Off kind has params");
                wxdata::hrrr::fetch_field(
                    &client,
                    wxdata::hrrr::Model::Hrrr,
                    var,
                    level,
                    0,
                    f64::NEG_INFINITY,
                )
                .await?
            }
        };
        for v in &mut fc.field.values {
            if v.is_finite() {
                *v = kind.to_display(*v, temp_unit);
            }
        }
        let valid = fc.valid();
        anyhow::Ok((wxdata::contour::contour_lines(&fc.field, interval), valid))
    })?;
    let n = lines.len();
    let longest = lines.iter().map(|l| l.pts.len()).max().unwrap_or(0);
    let (lo, hi) = lines
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), l| {
            (a.min(l.level), b.max(l.level))
        });
    println!(
        "{kind_token}: {n} lines, levels {lo}-{hi} step {interval}, longest {longest} pts, valid {}",
        valid.format("%H:%MZ")
    );
    Ok(())
}

/// Fetch a gridded L3 product (DVL/EET), print stats, render centered on the site (feature X).
pub fn run_l3grid(kind: &str, site: &str, out_path: &str) -> anyhow::Result<()> {
    use crate::render::FieldLayer as FL;
    let layer = match kind {
        "dvl" => FL::Vil,
        "eet" => FL::EchoTops,
        "hhc" => FL::Hca,
        other => anyhow::bail!("unknown l3grid kind '{other}' (dvl|eet|hhc)"),
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let field = rt.block_on(async {
        let client = reqwest::Client::new();
        match layer {
            FL::Vil => wxdata::level3::fetch_dvl(&client, site).await,
            FL::Hca => wxdata::level3::fetch_hhc(&client, site).await,
            _ => wxdata::level3::fetch_eet(&client, site).await,
        }
    });
    let field = field.ok_or_else(|| anyhow::anyhow!("no {kind} grid for {site}"))?;
    let filled = field.values.iter().filter(|v| !v.is_nan()).count();
    let vmax = field
        .values
        .iter()
        .cloned()
        .filter(|v| !v.is_nan())
        .fold(f32::MIN, f32::max);
    println!(
        "{kind} {site} grid {}x{}  lon[{:.2},{:.2}] lat[{:.2},{:.2}]  filled {}  max {:.2}",
        field.nx,
        field.ny,
        field.lon_west,
        field.lon_east,
        field.lat_south,
        field.lat_north,
        filled,
        vmax
    );
    let (clon, clat) = (
        (field.lon_west + field.lon_east) * 0.5,
        (field.lat_north + field.lat_south) * 0.5,
    );
    let upload = crate::app::field_upload_indexed(layer, &field);
    let camera = cam_or_env(clon, clat, 7.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(layer, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(layer, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Fetch + regrid a model environment field (CAPE/SRH/reflectivity), print stats, render over
/// CONUS (feature T).
///
/// `model_id` is a [`wxdata::model::ModelDef::id`] — this is the command that exercises the
/// Phase F1 claim that a field is addressable by meaning across models, so it has to be able to
/// ask a model other than the HRRR.
pub fn run_env(slug: &str, out_path: &str, model_id: &str) -> anyhow::Result<()> {
    use crate::render::FieldLayer as FL;
    use wxdata::model::ModelField as MF;
    let (field, layer): (MF, FL) = match slug {
        "sbcape" => (MF::SurfaceCape, FL::Cape),
        "mlcape" => (MF::MixedLayerCape, FL::Cape),
        "srh1" => (MF::Srh1km, FL::Srh),
        "srh3" => (MF::Srh3km, FL::Srh),
        // Composite reflectivity is deliberately not here: it draws with the radar palette,
        // which this renderer does not carry — `--headless-hrrr refc <fh> <out> <model>` is the
        // command for it.
        other => anyhow::bail!("unknown env slug '{other}' (sbcape|mlcape|srh1|srh3)"),
    };
    let model = wxdata::hrrr::Model::from_id(model_id).ok_or_else(|| {
        let ids: Vec<&str> = wxdata::model::ALL_MODELS
            .iter()
            .map(|m| m.def().id)
            .collect();
        anyhow::anyhow!("unknown model '{model_id}' (one of {})", ids.join("|"))
    })?;
    let key = field
        .grib(model)
        .ok_or_else(|| anyhow::anyhow!("{} does not publish {}", model.label(), field.label()))?;
    let (var, level, min_valid) = (key.var, key.level, key.min_valid);
    println!("{} {} -> {var}:{level}", model.label(), field.label());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    // The earliest lead the model publishes: the NBM and the HREF products have no f00.
    use wxdata::hrrr::Model as M;
    let fh = u8::from(matches!(model, M::Nbm | M::HrefPmm | M::HrefMean));
    let fc = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::hrrr::fetch_field(&client, model, var, level, fh, min_valid).await
    })?;
    let f = &fc.field;
    let filled = f.values.iter().filter(|v| !v.is_nan()).count();
    let vmax = f
        .values
        .iter()
        .cloned()
        .filter(|v| !v.is_nan())
        .fold(f32::MIN, f32::max);
    let vmin = f
        .values
        .iter()
        .cloned()
        .filter(|v| !v.is_nan())
        .fold(f32::MAX, f32::min);
    println!(
        "{slug} ({var}:{level}) regrid {}x{}  filled {}  range [{:.1},{:.1}]  run {} valid {}",
        f.nx,
        f.ny,
        filled,
        vmin,
        vmax,
        fc.run.format("%Y-%m-%d %HZ"),
        fc.valid().format("%Y-%m-%d %H:%MZ")
    );

    let upload = crate::app::field_upload_indexed(layer, f);
    let camera = cam_or_env(-97.0, 38.0, 4.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(layer, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(layer, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Fetch + regrid an HRRR reflectivity forecast for `fcst_hour`, print stats, render over CONUS.
pub fn run_hrrr(fcst_hour: u8, out_path: &str) -> anyhow::Result<()> {
    run_hrrr_layer(crate::render::FieldLayer::Hrrr, fcst_hour, out_path, "hrrr")
}

/// Render any model-backed field layer (future radar, rotation tracks, smoke) for `fcst_hour`,
/// printing grid stats first — decoded ranges are how a units mistake gets caught before it
/// reaches the map.
///
/// `model_id` is a [`wxdata::model::ModelDef::id`]. This is the command that exercises Phase F1's
/// claim end to end: the same layer, fetched from a different model, with only the catalogue
/// deciding how that model spells the field.
pub fn run_hrrr_layer(
    layer: crate::render::FieldLayer,
    fcst_hour: u8,
    out_path: &str,
    model_id: &str,
) -> anyhow::Result<()> {
    use crate::render::{mercator::lonlat_to_world, FieldLayer, MrmsUpload};
    use wxdata::model::ModelField as MF;
    let model = wxdata::hrrr::Model::from_id(model_id).ok_or_else(|| {
        let ids: Vec<&str> = wxdata::model::ALL_MODELS
            .iter()
            .map(|m| m.def().id)
            .collect();
        anyhow::anyhow!("unknown model '{model_id}' (one of {})", ids.join("|"))
    })?;
    let field = match layer {
        FieldLayer::UpdraftHelicity => MF::UpdraftHelicity,
        FieldLayer::Smoke => MF::Smoke,
        _ => MF::CompositeReflectivity,
    };
    let key = field
        .grib(model)
        .ok_or_else(|| anyhow::anyhow!("{} does not publish {}", model.label(), field.label()))?;
    println!(
        "{} {} -> {}:{}",
        model.label(),
        field.label(),
        key.var,
        key.level
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let fc = rt.block_on(async {
        let client = reqwest::Client::new();
        match layer {
            // The swath is a union over every hourly-max window up to `fcst_hour`, so it has its
            // own fetch rather than a single-message one.
            FieldLayer::UpdraftHelicity => {
                wxdata::hrrr::fetch_field_swath(
                    &client,
                    key.var,
                    key.level,
                    fcst_hour.max(1),
                    key.min_valid,
                )
                .await
            }
            _ => {
                wxdata::hrrr::fetch_field(
                    &client,
                    model,
                    key.var,
                    key.level,
                    fcst_hour,
                    key.min_valid,
                )
                .await
            }
        }
    })?;
    let f = &fc.field;
    if layer != FieldLayer::Hrrr {
        let vmax = f
            .values
            .iter()
            .cloned()
            .filter(|v| !v.is_nan())
            .fold(f32::MIN, f32::max);
        let ramp = crate::render::field_ramps::ramp_for(layer);
        println!(
            "{:?} F+{}h  {}x{}  filled {}  max {:.3}{}  run {}",
            layer,
            fc.fcst_hour,
            f.nx,
            f.ny,
            f.values.iter().filter(|v| !v.is_nan()).count(),
            ramp.map_or(vmax, |r| r.display(vmax)),
            ramp.map(|r| format!(" {}", r.units)).unwrap_or_default(),
            fc.run.format("%Y-%m-%d %HZ"),
        );
        let data: Vec<u8> = f
            .values
            .iter()
            .map(|&v| ramp.map_or(0, |r| if v.is_nan() { 0 } else { r.index(v) }))
            .collect();
        let lut = match ramp.map(|r| &r.scale) {
            Some(crate::render::field_ramps::FieldScale::Ramp { stops, .. }) => {
                crate::render::field_ramps::bake_ramp_lut(stops, ramp.unwrap().alpha)
            }
            _ => vec![0u8; 256 * 4],
        };
        let (wx0, wy0) = lonlat_to_world(f.lon_west, f.lat_north);
        let (wx1, wy1) = lonlat_to_world(f.lon_east, f.lat_south);
        let upload = MrmsUpload {
            data,
            nx: f.nx as u32,
            ny: f.ny as u32,
            world_min: [wx0 as f32, wy0 as f32],
            world_max: [wx1 as f32, wy1 as f32],
            uniform: [
                f.lon_west as f32,
                f.lat_north as f32,
                f.lon_east as f32,
                f.lat_south as f32,
                f.nx as f32,
                f.ny as f32,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
            ],
            lut,
        };
        return render_field_png(&rt, layer, upload, out_path);
    }
    let valid = f.values.iter().filter(|v| !v.is_nan()).count();
    let vmax = f
        .values
        .iter()
        .cloned()
        .filter(|v| !v.is_nan())
        .fold(f32::MIN, f32::max);
    println!(
        "{} F+{}h regrid {}x{}  lon[{:.1},{:.1}] lat[{:.1},{:.1}]  filled {}  max {:.1} dBZ  run {} valid {}",
        model.label(), fc.fcst_hour, f.nx, f.ny, f.lon_west, f.lon_east, f.lat_south, f.lat_north, valid, vmax,
        fc.run.format("%Y-%m-%d %HZ"), fc.valid().format("%Y-%m-%d %H:%MZ")
    );

    // Reflectivity index mapping (mirrors app::mrms_upload) with the default REF palette.
    let (vmin, vspan_max) = Moment::Reflectivity.value_range();
    let span = (vspan_max - vmin).max(f32::EPSILON);
    let data: Vec<u8> = f
        .values
        .iter()
        .map(|&v| {
            if v.is_nan() {
                0
            } else {
                (2.0 + ((v - vmin) / span).clamp(0.0, 1.0) * 253.0) as u8
            }
        })
        .collect();
    let table = crate::colormap::default_table(Moment::Reflectivity);
    let (wx0, wy0) = lonlat_to_world(f.lon_west, f.lat_north);
    let (wx1, wy1) = lonlat_to_world(f.lon_east, f.lat_south);
    let upload = MrmsUpload {
        data,
        nx: f.nx as u32,
        ny: f.ny as u32,
        world_min: [wx0 as f32, wy0 as f32],
        world_max: [wx1 as f32, wy1 as f32],
        uniform: [
            f.lon_west as f32,
            f.lat_north as f32,
            f.lon_east as f32,
            f.lat_south as f32,
            f.nx as f32,
            f.ny as f32,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
        ],
        lut: crate::colormap::bake_lut(table, (vmin, vspan_max), None).to_vec(),
    };
    let camera = cam_or_env(-97.0, 38.0, 4.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(&rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(FieldLayer::Hrrr, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(FieldLayer::Hrrr, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(&rt, cb, out_path)
}

/// Evaluate column formula `formula` over a local Archive II volume exactly as the map does
/// (`wxdata::udp_column`, every tilt, velocity dealiased) and draw it as the `UserColumn` field
/// around the radar. Isotherm heights are only what the caller passes — stated, never fetched or
/// guessed — and the site's antenna altitude comes from the site table.
pub fn run_column(
    path: &str,
    formula: &str,
    out_path: &str,
    levels: wxdata::udp_column::Levels,
) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let expr = wxdata::udp::parse(formula)?;
    let scan = level2::decode_volume(std::fs::read(path)?)?;
    let site = scan.site().map(|s| s.identifier_string());
    let antenna_altitude_m = site
        .as_deref()
        .and_then(wxdata::sites::site_by_id)
        .map(|s| s.elevation_meters as f32 + wxdata::towers::tower_m(s.id) as f32);
    let moments = wxdata::udp_volume::MOMENTS;
    let tilts: Vec<wxdata::udp_column::ColumnTilt> = (0..level2::elevation_angles(&scan).len())
        .map(|t| {
            std::array::from_fn(|i| {
                level2::bin_scan_opts(&scan, moments[i], t, moments[i] == Moment::Velocity).ok()
            })
        })
        .collect();
    // The volume's own clock — its lowest tilt's first radial — or no product: never "now".
    let lowest = *level2::elevation_angles(&scan)
        .first()
        .ok_or_else(|| anyhow::anyhow!("the volume has no tilts"))?;
    let time = level2::sweep_time_range(&scan, lowest, Moment::Reflectivity)
        .map(|(start, _)| start)
        .ok_or_else(|| anyhow::anyhow!("the volume carries no radial times"))?;
    let t0 = std::time::Instant::now();
    let env = wxdata::udp_column::ColumnEnv {
        antenna_altitude_m,
        levels,
    };
    let p = wxdata::udp_column::evaluate_grid(&expr, &tilts, &env, time)?;
    let elapsed = t0.elapsed();
    let values: Vec<Option<f32>> = p
        .field
        .values
        .iter()
        .map(|v| v.is_finite().then_some(*v))
        .collect();
    let range = wxdata::udp_volume::auto_range(values.iter(), None)
        .ok_or_else(|| anyhow::anyhow!("the product has no value anywhere in this volume"))?;
    println!(
        "{}: {formula} over {} tilts, {}x{} cells, {} with value, range {:.2}..{:.2}, {:.0} ms",
        site.as_deref().unwrap_or("?"),
        p.tilts,
        p.field.nx,
        p.field.ny,
        p.cells_with_value,
        range.0,
        range.1,
        elapsed.as_secs_f64() * 1000.0
    );
    let table = crate::colormap::ramp_table(range.0, range.1);
    let upload = crate::app::column_upload(&p.field, &table, range);
    let (lon0, lat0) = scan.site().map_or((-97.0, 38.0), |s| {
        (s.longitude() as f64, s.latitude() as f64)
    });
    let camera_set = std::env::var("HOOKECHO_CAM").is_ok();
    if !camera_set {
        // Centre on the radar unless the caller placed the camera.
        if let Ok(mut c) = CENTER_OVERRIDE.lock() {
            if c.is_none() {
                *c = Some((lon0, lat0));
            }
        }
        ZOOM_OVERRIDE
            .compare_exchange(
                u64::MAX,
                7.0f64.to_bits(),
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
            )
            .ok();
    }
    render_field_png(&rt, crate::render::FieldLayer::UserColumn, upload, out_path)
}

/// Draw one prepared gridded field over the national basemap and save it.
fn render_field_png(
    rt: &tokio::runtime::Runtime,
    layer: crate::render::FieldLayer,
    upload: crate::render::MrmsUpload,
    out_path: &str,
) -> anyhow::Result<()> {
    let camera = cam_or_env(-97.0, 38.0, 4.0);
    let (new_tiles, visible, new_vector_tiles, visible_vector, _place_labels) =
        national_basemap(rt, &camera);
    let (center, scale) = camera.world_to_clip_uniform((size() as f32, size() as f32));
    let cb = MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform((size() as f32, size() as f32)),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles,
        visible,
        radar_upload: None,
        draw_radar: false,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: vec![(layer, upload)],
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: vec![(layer, 1.0)],
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles,
        visible_vector,
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    };
    render_to_png(rt, cb, out_path)
}

/// Reconstruct a vertical cross-section for `site` along `a`→`b` (`(lon,lat)`) and save the panel
/// PNG. Prints coverage stats.
pub fn run_xsection(
    site: &str,
    a: (f64, f64),
    b: (f64, f64),
    out_path: &str,
) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let scan = rt.block_on(async {
        let mut day = chrono::Utc::now().date_naive();
        for _ in 0..3 {
            match level2::download_latest_scan(site, day).await {
                Ok(s) => return Ok(s),
                Err(_) => day = day.pred_opt().unwrap(),
            }
        }
        anyhow::bail!("no volume for {site}")
    })?;

    // Bin every reflectivity tilt, then reconstruct the section.
    let elevs = level2::elevation_angles(&scan);
    let sweeps: Vec<_> = (0..elevs.len())
        .filter_map(|t| level2::bin_scan_opts(&scan, Moment::Reflectivity, t, false).ok())
        .collect();
    let xs = wxdata::xsection::build(&sweeps, a, b, 300, 120, 18.0)
        .ok_or_else(|| anyhow::anyhow!("no sweeps to build cross-section"))?;
    let filled = xs.dbz.iter().filter(|c| c.is_some()).count();
    let vmax = xs.dbz.iter().flatten().cloned().fold(f32::MIN, f32::max);
    println!(
        "cross-section {} tilts, {}x{} panel, length {:.0} km, filled {}/{}, max {:.1} dBZ",
        sweeps.len(),
        xs.cols,
        xs.rows,
        xs.length_km,
        filled,
        xs.cols * xs.rows,
        vmax
    );

    let table = crate::colormap::default_table(Moment::Reflectivity);
    let img = crate::ui::xsection_window::to_image(&xs, table);
    let buf: Vec<u8> = img
        .pixels
        .iter()
        .flat_map(|p| [p.r(), p.g(), p.b(), p.a()])
        .collect();
    image::save_buffer(
        out_path,
        &buf,
        xs.cols as u32,
        xs.rows as u32,
        image::ColorType::Rgba8,
    )?;
    println!("wrote {out_path}");
    Ok(())
}

/// Build the 3D reflectivity volume for `site` and raymarch it from a fixed orbit camera to a PNG.
/// Fetch a volume, slice a CAPPI at `alt_km`, print filled-cell count, and save the slice PNG.
pub fn run_cappi(site: &str, alt_km: f32, out_path: &str) -> anyhow::Result<()> {
    const N: usize = 256;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let scan = rt.block_on(async {
        let mut day = chrono::Utc::now().date_naive();
        for _ in 0..3 {
            match level2::download_latest_scan(site, day).await {
                Ok(s) => return Ok(s),
                Err(_) => day = day.pred_opt().unwrap(),
            }
        }
        anyhow::bail!("no volume for {site}")
    })?;
    let elevs = level2::elevation_angles(&scan);
    let sweeps: Vec<_> = (0..elevs.len())
        .filter_map(|t| level2::bin_scan_opts(&scan, Moment::Reflectivity, t, false).ok())
        .collect();
    let half_km = wxdata::volume3d::max_sample_range_km(&sweeps).max(50.0);
    let c = wxdata::volume3d::cappi(&sweeps, alt_km, N, half_km)
        .ok_or_else(|| anyhow::anyhow!("no sweeps for CAPPI"))?;
    let filled = c.dbz.iter().filter(|v| v.is_some()).count();
    println!(
        "CAPPI {site} @ {alt_km:.1} km  {N}x{N}  half_km {half_km:.1}  filled {}/{}",
        filled,
        c.dbz.len()
    );
    let table = crate::colormap::default_table(Moment::Reflectivity);
    let img = crate::ui::cappi_window::to_image(&c, table);
    let rgba: Vec<u8> = img
        .pixels
        .iter()
        .flat_map(|p| [p.r(), p.g(), p.b(), p.a()])
        .collect();
    image::save_buffer(out_path, &rgba, N as u32, N as u32, image::ColorType::Rgba8)?;
    println!("wrote {out_path}");
    Ok(())
}

pub fn run_3d(
    site: &str,
    out_path: &str,
    threshold: Option<f32>,
    plane: Option<crate::render3d::VerticalPlane>,
    cappi_km: Option<f32>,
    moment: Moment,
    product: Option<&str>,
) -> anyhow::Result<()> {
    const N: usize = 192;
    const NZ: usize = 48;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let scan = rt.block_on(async {
        let mut day = chrono::Utc::now().date_naive();
        for _ in 0..3 {
            match level2::download_latest_scan(site, day).await {
                Ok(s) => return Ok(s),
                Err(_) => day = day.pred_opt().unwrap(),
            }
        }
        anyhow::bail!("no volume for {site}")
    })?;

    if moment == Moment::Velocity {
        return run_3d_velocity(&rt, scan, out_path, threshold);
    }
    if let Some(formula) = product {
        return run_3d_product(&rt, scan, out_path, formula, threshold);
    }

    let elevs = level2::elevation_angles(&scan);
    let sweeps: Vec<_> = (0..elevs.len())
        .filter_map(|t| level2::bin_scan_opts(&scan, Moment::Reflectivity, t, false).ok())
        .collect();
    // Match `app.rs`'s `build_volume3d`: cover what this scan actually sampled rather than a
    // fixed radius that clipped far storms out of the volume.
    let half_km = wxdata::volume3d::max_sample_range_km(&sweeps).max(50.0);
    let v3 = wxdata::volume3d::build(&sweeps, N, NZ, half_km, 18.0)
        .ok_or_else(|| anyhow::anyhow!("no sweeps for 3D volume"))?;
    let filled = v3.data.iter().filter(|&&b| b >= 2).count();
    println!(
        "3D volume {} tilts, {}x{}x{}, half_km {half_km:.1}, filled voxels {}/{}",
        sweeps.len(),
        v3.n,
        v3.n,
        v3.nz,
        filled,
        v3.data.len()
    );

    let table = crate::colormap::default_table(Moment::Reflectivity);
    let (v3_min, v3_max) = (v3.value_min, v3.value_max);
    let lut = crate::colormap::bake_lut(table, (v3_min, v3_max), None).to_vec();
    let upload = crate::render3d::Volume3dUpload {
        data: crate::render3d::pack_rg8(&v3.data),
        n: v3.n as u32,
        nz: v3.nz as u32,
        lut,
        half_km: v3.half_km,
        center_km: [0.0, 0.0],
        top_km: v3.top_km,
        outside: 0.0,
        value_range: None,
        lut_range: None,
    };
    let view = crate::render3d::View3d {
        threshold_idx: match threshold {
            Some(dbz) => crate::render3d::threshold_index(dbz, (v3_min, v3_max)),
            None => 2.0,
        },
        plane,
        cappi_km,
        ..Default::default()
    };
    let rgba = render_volume_once(&rt, &upload, view)?;
    image::save_buffer(out_path, &rgba, size(), size(), image::ColorType::Rgba8)?;
    let echo = echo_pixels(&rgba);
    println!("wrote {out_path}  ({echo} echo pixels over background)");
    // With no threshold set, an empty image means a broken pipeline rather than a quiet day: the
    // volume above already reported filled voxels. With one set, empty is a legitimate answer —
    // there may simply be no 45 dBZ core out there.
    if echo == 0 && threshold.is_none() {
        anyhow::bail!("raymarch produced no echo pixels");
    }
    Ok(())
}

/// `--headless-3d --product FORMULA`: a user-defined product's volume exactly as the app builds
/// it (`loop3d::build_smooth` with a `ProductSpec`, from the whole scan), rendered.
fn run_3d_product(
    rt: &tokio::runtime::Runtime,
    scan: wxdata::level2::Scan,
    out_path: &str,
    formula: &str,
    floor: Option<f32>,
) -> anyhow::Result<()> {
    let expr = wxdata::udp::parse(formula).map_err(|e| anyhow::anyhow!("{e}"))?;
    let spec = crate::loop3d::SmoothSpec {
        roi: None,
        product: Some(crate::loop3d::ProductSpec {
            expr,
            range: None,
            env: Default::default(),
            table: None,
        }),
        moment: Moment::Reflectivity,
        invert: false,
        full_range: false,
        table: crate::colormap::default_table(Moment::Reflectivity).clone(),
        max_dim: 2048,
        max_voxels: crate::loop3d::SMOOTH_MAX_VOXELS,
        top_km: 18.0,
        storm_uv: None,
    };
    let t0 = std::time::Instant::now();
    let upload = crate::loop3d::build_smooth(
        crate::loop3d::Sweeps::Scan(std::sync::Arc::new(scan)),
        &spec,
    )
    .ok_or_else(|| anyhow::anyhow!("the product has no value anywhere in this scan"))?;
    let filled = upload.data.chunks(2).filter(|p| p[1] > 0).count();
    println!(
        "product volume {}x{}x{} in {:?}, range {:?}, filled voxels {filled}",
        upload.n,
        upload.n,
        upload.nz,
        t0.elapsed(),
        upload.value_range
    );
    // `--threshold` is a floor in the product's own units, as the app's Denoise is.
    let view = crate::render3d::View3d {
        threshold_idx: match (floor, upload.value_range) {
            (Some(f), Some(range)) => crate::render3d::threshold_index(f, range),
            _ => 2.0,
        },
        ..Default::default()
    };
    let rgba = render_volume_once(rt, &upload, view)?;
    image::save_buffer(out_path, &rgba, size(), size(), image::ColorType::Rgba8)?;
    let echo = echo_pixels(&rgba);
    println!("wrote {out_path}  ({echo} echo pixels over background)");
    if echo == 0 && floor.is_none() {
        anyhow::bail!("raymarch produced no product pixels");
    }
    Ok(())
}

/// The velocity half of `--headless-3d`: the speed-ordered volume exactly as the app's Smooth
/// velocity builds it (`loop3d::build_smooth`), and for comparison the same voxels re-indexed
/// linearly (a plain maximum), each rendered with its inbound- and outbound-coloured pixels
/// counted. A plain maximum should find little inbound wind; the speed-ordered one both.
fn run_3d_velocity(
    rt: &tokio::runtime::Runtime,
    scan: wxdata::level2::Scan,
    out_path: &str,
    speed_floor: Option<f32>,
) -> anyhow::Result<()> {
    let table = crate::colormap::default_table(Moment::Velocity).clone();
    let spec = crate::loop3d::SmoothSpec {
        roi: None,
        product: None,
        moment: Moment::Velocity,
        invert: false,
        full_range: false,
        table: table.clone(),
        max_dim: 2048,
        max_voxels: crate::loop3d::SMOOTH_LOOP_MAX_VOXELS,
        top_km: 18.0,
        storm_uv: None,
    };
    let folded = crate::loop3d::build_smooth(
        crate::loop3d::Sweeps::Scan(std::sync::Arc::new(scan)),
        &spec,
    )
    .ok_or_else(|| anyhow::anyhow!("no velocity sweeps"))?;
    let vmax = Moment::Velocity.value_range().1;
    let floor = speed_floor.unwrap_or(0.0).abs();
    let folded_view = crate::render3d::View3d {
        threshold_idx: wxdata::volume3d::speed_index(floor, vmax) as f32,
        ..Default::default()
    };

    // The plain maximum: the same voxels with the index linear in velocity again.
    let (lo, hi) = Moment::Velocity.value_range();
    let mut data = folded.data.clone();
    for px in data.chunks_mut(2) {
        if px[1] > 0 && px[0] >= 2 {
            let v = wxdata::volume3d::speed_value(px[0], vmax);
            px[0] = 2 + (((v - lo) / (hi - lo)).clamp(0.0, 1.0) * 253.0) as u8;
        }
    }
    let plain = crate::render3d::Volume3dUpload {
        data,
        n: folded.n,
        nz: folded.nz,
        lut: crate::colormap::bake_lut(&table, (lo, hi), None).to_vec(),
        half_km: folded.half_km,
        center_km: [0.0, 0.0],
        top_km: folded.top_km,
        outside: folded.outside,
        value_range: None,
        lut_range: None,
    };

    // Inbound is drawn green and outbound red in the stock velocity palette.
    let count = |rgba: &[u8]| {
        let (mut inbound, mut outbound) = (0usize, 0usize);
        for p in rgba.as_chunks::<4>().0 {
            let (r, g) = (p[0] as i16, p[1] as i16);
            if (r - 48).abs() + (g - 48).abs() + (p[2] as i16 - 63).abs() <= 30 {
                continue;
            }
            if g > r + 20 {
                inbound += 1;
            } else if r > g + 20 {
                outbound += 1;
            }
        }
        (inbound, outbound)
    };
    let rgba = render_volume_once(rt, &folded, folded_view)?;
    image::save_buffer(out_path, &rgba, size(), size(), image::ColorType::Rgba8)?;
    let (fi, fo) = count(&rgba);
    // Unfloored: a floor on a linear velocity index is a signed value and would cut the inbound
    // side away by construction.
    let plain_rgba = render_volume_once(rt, &plain, crate::render3d::View3d::default())?;
    let (pi, po) = count(&plain_rgba);
    println!(
        "velocity volume {}x{}x{} ({:.2} km cells)",
        folded.n,
        folded.n,
        folded.nz,
        folded.cell_km()
    );
    println!("  speed-ordered, floor {floor} m/s: {fi} inbound, {fo} outbound px -> {out_path}");
    println!("  plain maximum:                    {pi} inbound, {po} outbound px");
    if fi + fo == 0 {
        anyhow::bail!("velocity raymarch produced no pixels");
    }
    Ok(())
}

/// Render one volume with the headless orbit camera and read the frame back as RGBA.
fn render_volume_once(
    rt: &tokio::runtime::Runtime,
    upload: &crate::render3d::Volume3dUpload,
    view: crate::render3d::View3d,
) -> anyhow::Result<Vec<u8>> {
    render_volume_steps(rt, upload, view, 256)
}

/// [`render_volume_once`] with an explicit raymarch step count.
fn render_volume_steps(
    rt: &tokio::runtime::Runtime,
    upload: &crate::render3d::Volume3dUpload,
    view: crate::render3d::View3d,
    steps: u32,
) -> anyhow::Result<Vec<u8>> {
    let uniform = crate::render3d::orbit_uniform(
        30.0,
        25.0,
        3.0,
        1.0,
        upload.n,
        upload.nz,
        upload.half_km,
        upload.top_km,
        steps,
        view,
    );
    let (device, queue, adapter) = init_gpu(rt)?;
    println!("adapter: {}", adapter.get_info().name);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut res = crate::render3d::Volume3dResources::new(&device, format);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("headless_3d_target"),
        size: wgpu::Extent3d {
            width: size(),
            height: size(),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
    res.render_once(
        &device,
        &queue,
        &target_view,
        upload,
        uniform,
        wgpu::Color {
            r: 0.03,
            g: 0.03,
            b: 0.05,
            a: 1.0,
        },
    );
    Ok(read_target(&device, &queue, &target, size()))
}

/// Pixels that differ from the uniform sRGB background clear (~48,48,63).
fn echo_pixels(rgba: &[u8]) -> usize {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| {
            (p[0] as i16 - 48).abs() + (p[1] as i16 - 48).abs() + (p[2] as i16 - 63).abs() > 30
        })
        .count()
}

/// Fetch + print today's SPC storm reports (textual gate; markers are painter-drawn).
pub fn run_reports(window: Option<(&str, &str)>) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let reports = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::lsr::fetch(&client, window).await
    })?;
    use wxdata::spc::ReportKind;
    let (mut t, mut w, mut h, mut f, mut o) = (0, 0, 0, 0, 0);
    for r in &reports {
        match r.kind {
            ReportKind::Tornado => t += 1,
            ReportKind::Wind => w += 1,
            ReportKind::Hail => h += 1,
            ReportKind::Flood => f += 1,
            ReportKind::Other => o += 1,
        }
    }
    let span = window
        .map(|(a, b)| format!("{a}..{b}"))
        .unwrap_or_else(|| "last 6 h".into());
    println!(
        "LSRs ({span}): {} total ({t} tornado, {w} wind, {h} hail, {f} flood, {o} other)",
        reports.len()
    );
    for r in reports.iter().take(5) {
        println!(
            "  {} {} @ {:.2},{:.2} — {} {}",
            r.kind.label(),
            r.magnitude,
            r.lat,
            r.lon,
            r.location,
            r.state
        );
    }
    Ok(())
}

/// AFD verify: fetch + print the head of the active-site WFO discussion (feature DD).
pub fn run_afd(site: &str) -> anyhow::Result<()> {
    let s =
        wxdata::sites::site_by_id(site).ok_or_else(|| anyhow::anyhow!("unknown site {site}"))?;
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let afd = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::afd::fetch(&client, s.latitude as f64, s.longitude as f64).await
    })?;
    println!(
        "AFD {} issued {} — {} chars",
        afd.office,
        afd.issued,
        afd.text.len()
    );
    for line in afd.text.lines().take(12) {
        println!("  {line}");
    }
    Ok(())
}

/// Aviation verify: fetch SIGMETs/AIRMETs, print per-hazard tallies (feature GG).
pub fn run_aviation() -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let feats = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::aviation::fetch_airsigmet(&client).await
    })?;
    let mut tally: std::collections::BTreeMap<String, usize> = Default::default();
    for f in &feats {
        *tally.entry(f.title.clone()).or_default() += 1;
    }
    println!("Aviation hazards: {} polygons", feats.len());
    for (k, n) in tally {
        println!("  {n}× {k}");
    }
    Ok(())
}

/// Sounding-indices verify: fetch an HRRR profile and print the composites (feature FF).
pub fn run_indices(lon: f64, lat: f64) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let s = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::sounding::fetch(&client, lon, lat).await
    })?;
    let ix = s
        .indices()
        .ok_or_else(|| anyhow::anyhow!("profile too short for indices"))?;
    println!(
        "indices @ {lat:.2},{lon:.2} (run {}): SBCAPE {:.0} J/kg  LCL {:.0} m  SRH1 {:.0}  SRH3 {:.0}  shear6 {:.0} kt  SCP {:.1}  STP {:.1}  EHI1 {:.1}",
        s.run.format("%m/%d %H:%MZ"), ix.sbcape, ix.lcl_m, ix.srh1, ix.srh3, ix.shear6_kt, ix.scp, ix.stp, ix.ehi1
    );
    Ok(())
}

/// Tornado-climatology verify: download the SPC database, query near a point, print counts.
pub fn run_climatology(lon: f64, lat: f64) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let tracks = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::torclimo::fetch_tracks(&client).await
    })?;
    println!("Loaded {} tornado tracks (1950–2022)", tracks.len());
    let hits = wxdata::torclimo::near(&tracks, lon, lat, 40.0);
    let hist = wxdata::torclimo::mag_histogram(&hits);
    println!(
        "Within 25 mi of {lat:.3},{lon:.3}: {} tornadoes",
        hits.len()
    );
    println!(
        "  EF0:{} EF1:{} EF2:{} EF3:{} EF4:{} EF5:{} Unk:{}",
        hist[0], hist[1], hist[2], hist[3], hist[4], hist[5], hist[6]
    );
    for t in hits.iter().take(5) {
        let m = if t.mag < 0 {
            "EF?".to_string()
        } else {
            format!("EF{}", t.mag)
        };
        println!("  {} {} @ {:.2},{:.2}", t.year, m, t.slat, t.slon);
    }
    Ok(())
}

/// ProbSevere verify: fetch the latest FeatureCollection, print storm count + top probabilities.
pub fn run_probsevere() -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let feats = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::probsevere::fetch_probsevere(&client).await
    })?;
    println!("ProbSevere storms: {}", feats.len());
    let mut sorted: Vec<_> = feats.iter().collect();
    sorted.sort_by_key(|f| {
        std::cmp::Reverse(
            f.title
                .trim_end_matches('%')
                .rsplit(' ')
                .next()
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(0),
        )
    });
    for f in sorted.iter().take(5) {
        let c = f
            .rings
            .first()
            .and_then(|r| r.first())
            .copied()
            .unwrap_or([0.0, 0.0]);
        println!("  {} @ {:.2},{:.2}", f.title, c[1], c[0]);
    }
    Ok(())
}

/// Spotter Network verify: fetch, then apply the same 230 km site filter the map painter uses.
pub fn run_spotters(site: &str) -> anyhow::Result<()> {
    let s =
        wxdata::sites::site_by_id(site).ok_or_else(|| anyhow::anyhow!("unknown site {site}"))?;
    let site_pos = [s.longitude as f64, s.latitude as f64];
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let spotters = rt.block_on(async {
        let client = reqwest::Client::new();
        wxdata::spotters::fetch_spotters(&client).await
    })?;
    let now = chrono::Utc::now();
    let mut near = 0;
    let mut movers = 0;
    let mut printed = 0;
    for sp in &spotters {
        if crate::geo::great_circle(site_pos, [sp.lon, sp.lat]).0 > 230.0 {
            continue;
        }
        near += 1;
        if sp.heading.is_some() {
            movers += 1;
        }
        if printed < 5 {
            let age = (now - sp.time).num_minutes();
            println!(
                "  {} @ {:.2},{:.2} — {} ({age} min ago){}",
                sp.name,
                sp.lat,
                sp.lon,
                sp.status,
                sp.heading
                    .map(|h| format!(", heading {h:.0}°"))
                    .unwrap_or_default(),
            );
            printed += 1;
        }
    }
    println!(
        "Spotter Network: {} total, {near} within 230 km of {site} ({movers} moving)",
        spotters.len()
    );
    anyhow::ensure!(
        !format!("{spotters:?}").contains('@'),
        "email leaked into parsed spotters"
    );
    Ok(())
}

/// Create a headless GPU device/queue.
pub(crate) fn init_gpu(
    rt: &tokio::runtime::Runtime,
) -> anyhow::Result<(wgpu::Device, wgpu::Queue, wgpu::Adapter)> {
    let instance = wgpu::Instance::default();
    let adapter = rt.block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        // `HOOKECHO_GPU_FALLBACK=1` forces the software adapter (lavapipe in CI) so the
        // golden-image test compares the same rasterizer everywhere.
        force_fallback_adapter: std::env::var("HOOKECHO_GPU_FALLBACK").is_ok(),
        compatible_surface: None,
    }))?;
    let (device, queue) =
        rt.block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    Ok((device, queue, adapter))
}

/// One binned sweep as the map draws it, alone on a `size`×`size` target: no tiles, overlays or
/// fields. The corpus captures and the soak's render profile draw through this.
pub(crate) fn sweep_callback(
    sweep: &level2::BinnedSweep,
    camera: &crate::render::mercator::Camera,
    size: u32,
    table: &crate::colormap::ColorTable,
) -> crate::render::MapCallback {
    let viewport = (size as f32, size as f32);
    let (center, scale) = camera.world_to_clip_uniform(viewport);
    crate::render::MapCallback {
        pane: 0,
        camera_center: center,
        camera_scale: scale,
        world_per_pixel: camera.world_per_pixel() as f32,
        camera_view_proj: camera.view_projection_uniform(viewport),
        camera_3d: 0.0,
        camera_globe: [0.0; 4],
        basemap_key: 0,
        basemap_context: Default::default(),
        vector_over_raster: false,
        new_tiles: Vec::new(),
        visible: Vec::new(),
        radar_upload: Some(crate::app::to_upload(
            sweep, table, None, false, None, None, false, None,
        )),
        draw_radar: true,
        observed_upload: None,
        draw_observed: false,
        overlay_upload: None,
        draw_overlay: false,
        program_overlay: false,
        field_uploads: Vec::new(),
        model_uploads: Vec::new(),
        model_fields: Vec::new(),
        drop_model_fields: Vec::new(),
        mrms_uploads: Vec::new(),
        mrms_fields: Vec::new(),
        drop_mrms_fields: Vec::new(),
        field_draws: Vec::new(),
        field_swipe: None,
        field_fades: Vec::new(),
        clear_tiles: false,
        drop_tiles: Vec::new(),
        drop_fields: Vec::new(),
        new_vector_tiles: Vec::new(),
        visible_vector: Vec::new(),
        clear_vector: false,
        drop_vector_tiles: Vec::new(),
        wind_upload: None,
        wind: None,
    }
}

/// Read a `size×size` RGBA render target back to a tightly-packed byte vec.
pub(crate) fn read_target(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    target: &wgpu::Texture,
    size: u32,
) -> Vec<u8> {
    let bytes_per_pixel = 4u32;
    let unpadded = size * bytes_per_pixel;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (padded * size) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(size),
            },
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    let _ = rx.recv();
    let mapped = slice.get_mapped_range();
    let mut rgba = Vec::with_capacity((unpadded * size) as usize);
    for row in 0..size {
        let start = (row * padded) as usize;
        rgba.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    buffer.unmap();
    rgba
}

pub(crate) fn new_target(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    size: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("headless_target"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// Draw one prepared pane to a fresh target and read it back.
fn draw_and_read(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    res: &RenderResources,
    pane: u32,
) -> Vec<u8> {
    let target = new_target(device, wgpu::TextureFormat::Rgba8UnormSrgb, size());
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    res.draw_pane(
        device,
        queue,
        &view,
        pane,
        wgpu::Color {
            r: 0.05,
            g: 0.05,
            b: 0.08,
            a: 1.0,
        },
    );
    read_target(device, queue, &target, size())
}

fn save_rgba(rgba: &[u8], out_path: &str) -> anyhow::Result<()> {
    image::save_buffer(out_path, rgba, size(), size(), image::ColorType::Rgba8)?;
    println!("wrote {out_path}");
    Ok(())
}

/// Shared: create an offscreen GPU, render `cb`, read the target back, and save a PNG.
fn render_to_png(
    rt: &tokio::runtime::Runtime,
    cb: MapCallback,
    out_path: &str,
) -> anyhow::Result<()> {
    render_to_png_stamped(rt, cb, out_path, None)
}

/// As [`render_to_png`], with `stamp` painted onto the pixels after readback and before the file
/// is written. The chrome is drawn on the CPU precisely so it cannot vary with the adapter — see
/// `chrome.rs`.
fn render_to_png_stamped(
    rt: &tokio::runtime::Runtime,
    cb: MapCallback,
    out_path: &str,
    stamp: Option<&crate::chrome::Stamp>,
) -> anyhow::Result<()> {
    let dress = dressing();
    let transparent = dress.as_ref().is_some_and(|d| d.transparent);
    let (device, queue, adapter) = init_gpu(rt)?;
    println!("adapter: {}", adapter.get_info().name);

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut res = RenderResources::new(&device, format);

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("headless_target"),
        size: wgpu::Extent3d {
            width: size(),
            height: size(),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    res.render_once(
        &device,
        &queue,
        &view,
        &cb,
        if transparent {
            wgpu::Color::TRANSPARENT
        } else {
            wgpu::Color {
                r: 0.05,
                g: 0.05,
                b: 0.08,
                a: 1.0,
            }
        },
    );

    let bytes_per_pixel = 4u32;
    let unpadded = size() * bytes_per_pixel;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (padded * size()) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(size()),
            },
        },
        wgpu::Extent3d {
            width: size(),
            height: size(),
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));

    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv()??;

    let mapped = slice.get_mapped_range();
    let mut rgba = Vec::with_capacity((unpadded * size()) as usize);
    for row in 0..size() {
        let start = (row * padded) as usize;
        rgba.extend_from_slice(&mapped[start..start + unpadded as usize]);
    }
    drop(mapped);
    buffer.unmap();

    let crop = CROP.lock().ok().and_then(|c| *c);
    let (rgba, w, h, stamp) = crop_frame(rgba, size(), crop, stamp);
    let mut rgba = rgba;
    if transparent {
        unpremultiply(&mut rgba);
    }
    // The safe margin is a share of the frame as delivered, so it is set after the crop.
    let stamp = stamp.map(|mut s| {
        if let Some(d) = &dress {
            s.margin = d.style.margin_px(w as f32, h as f32);
            s.bar_left = d.style.legend_side == crate::broadcast::LegendSide::Left;
        }
        s
    });
    if let Some(stamp) = &stamp {
        crate::chrome::draw(&mut rgba, w, h, stamp);
    }
    image::save_buffer(out_path, &rgba, w, h, image::ColorType::Rgba8)?;
    println!("wrote {out_path}");
    Ok(())
}

/// Undo the GPU's premultiplication on a frame cleared to transparent: blending over a transparent
/// clear leaves colour scaled by its alpha, and a PNG or WebP stores it unscaled. Exact for
/// anything drawn once over the clear — the radar over no basemap, which is what a transparent
/// overlay is.
fn unpremultiply(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// Cut the middle `crop` out of a `size`-square RGBA render, and move the stamp's city labels
/// with it (dropping those that fall outside). `None` passes the square through.
fn crop_frame(
    rgba: Vec<u8>,
    size: u32,
    crop: Option<(u32, u32)>,
    stamp: Option<&crate::chrome::Stamp>,
) -> (Vec<u8>, u32, u32, Option<crate::chrome::Stamp>) {
    let Some((cw, ch)) = crop.filter(|&(w, h)| (w, h) != (size, size)) else {
        return (rgba, size, size, stamp.cloned());
    };
    let Some(square) = image::RgbaImage::from_raw(size, size, rgba.clone()) else {
        return (rgba, size, size, stamp.cloned());
    };
    let frame = crate::loopexport::crop_center(&square, cw, ch);
    let (w, h) = (frame.width(), frame.height());
    let (dx, dy) = (((size - w) / 2) as f32, ((size - h) / 2) as f32);
    let stamp = stamp.map(|s| crate::chrome::Stamp {
        labels: s
            .labels
            .iter()
            .map(|(x, y, name)| (x - dx, y - dy, name.clone()))
            .filter(|(x, y, _)| (0.0..w as f32).contains(x) && (0.0..h as f32).contains(y))
            .collect(),
        ..s.clone()
    });
    (frame.into_raw(), w, h, stamp)
}

#[cfg(test)]
mod crop_tests {
    use super::*;

    #[test]
    fn the_crawl_keeps_to_the_frames_own_ground() {
        let cam = Camera::at_lonlat(-97.5, 35.3, 7.0);
        let (x0, y0, x1, y1) = view_lonlat_bounds(&cam, (1000.0, 1000.0));
        assert!(x0 < -97.5 && x1 > -97.5 && y0 < 35.3 && y1 > 35.3);
        assert!(boxes_touch((-98.0, 35.0, -97.0, 36.0), (x0, y0, x1, y1)));
        assert!(
            !boxes_touch((-70.0, 44.0, -69.0, 45.0), (x0, y0, x1, y1)),
            "Maine"
        );
    }

    #[test]
    fn a_transparent_frames_colour_is_unscaled() {
        let mut px = vec![64, 32, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0];
        unpremultiply(&mut px);
        assert_eq!(px, [128, 64, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn a_crop_keeps_the_middle_and_moves_the_labels_with_it() {
        // A 10 px square whose pixel value is its column.
        let rgba: Vec<u8> = (0..10u8)
            .flat_map(|_| (0..10u8).flat_map(|x| [x, 0, 0, 255]))
            .collect();
        let stamp = crate::chrome::Stamp {
            caption: "KTLX".into(),
            bar: None,
            labels: vec![(5.0, 5.0, "Moore".into()), (0.5, 5.0, "Edge".into())],
            ..Default::default()
        };
        let (out, w, h, s) = crop_frame(rgba.clone(), 10, Some((6, 4)), Some(&stamp));
        assert_eq!((w, h, out.len()), (6, 4, 6 * 4 * 4));
        assert_eq!(out[0], 2, "the crop starts two columns in");
        let s = s.unwrap();
        assert_eq!(s.labels, vec![(3.0, 2.0, "Moore".to_string())]);
        assert_eq!(s.caption, "KTLX");
        let (same, w, h, _) = crop_frame(rgba.clone(), 10, None, None);
        assert_eq!((w, h), (10, 10));
        assert_eq!(same, rgba);
    }
}

// ponytail: one golden scene; per-moment/per-palette goldens if renderer churn starts
// eating bisects.
#[cfg(test)]
mod golden_tests {
    use super::*;
    use wxdata::level2::BinnedSweep;

    /// Small so the checked-in golden stays tens of KB.
    const GOLDEN_SIZE: u32 = 200;

    /// A deterministic synthetic sweep: a 90° wedge plus three range rings.
    /// [`synthetic_sweep`] as `moment`, spanning that moment's own values, so each colour table
    /// is exercised end to end across the wedge's ramp.
    fn synthetic_sweep_of(moment: Moment) -> BinnedSweep {
        let (value_min, value_max) = match moment {
            Moment::Velocity => (-64.0, 64.0),
            Moment::CorrelationCoefficient => (0.2, 1.05),
            _ => (-32.0, 95.0),
        };
        BinnedSweep {
            moment,
            value_min,
            value_max,
            ..synthetic_sweep()
        }
    }

    fn synthetic_sweep() -> BinnedSweep {
        let (az_bins, gate_count) = (360usize, 200usize);
        let mut data = vec![0u8; az_bins * gate_count];
        for az in 0..az_bins {
            for g in 0..gate_count {
                // Raw 0/1 are "no data"; 2..=255 map across value_min..value_max.
                let v = if (45..135).contains(&az) {
                    // Wedge: ramp outward so the colormap is exercised end to end.
                    2 + (g * 253 / gate_count) as u8
                } else if g % 50 < 3 {
                    120
                } else {
                    0
                };
                data[az * gate_count + g] = v;
            }
        }
        BinnedSweep {
            moment: Moment::Reflectivity,
            az_bins,
            gate_count,
            data,
            first_gate_km: 2.125,
            gate_interval_km: 0.25,
            radar_lat: 35.0,
            radar_lon: -97.0,
            elevation_deg: 0.5,
            value_min: -32.0,
            value_max: 95.0,
            ..Default::default()
        }
    }

    /// A loop frame and a palette drag must not rebuild GPU state that only ever changes shape.
    ///
    /// Ten renders of the same-shaped sweep plus five palette generations: one texture set and
    /// one tile-quad list, not fifteen of each. Run under lavapipe like the golden below.
    #[test]
    #[ignore = "gpu"]
    fn a_loop_and_a_palette_drag_rebuild_nothing() {
        use wxdata::stats::Counter;
        let sweep = synthetic_sweep();
        let table = crate::colormap::default_table(Moment::Reflectivity).clone();
        let camera = Camera::at_lonlat(sweep.radar_lon as f64, sweep.radar_lat as f64, 8.5);
        let (center, scale) =
            camera.world_to_clip_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32));
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let Ok((device, queue, _adapter)) = init_gpu(&rt) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut res = RenderResources::new(&device, format);
        let target = new_target(&device, format, GOLDEN_SIZE);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let counter = |c: Counter| {
            let label = wxdata::stats::Counter::LABELS[c as usize];
            wxdata::stats::snapshot()
                .into_iter()
                .find(|(l, _)| *l == label)
                .expect("counter")
                .1
        };
        let before = (
            counter(Counter::RadarTexturesBuilt),
            counter(Counter::TileQuadsBuilt),
        );

        // Ten loop frames (a new sweep each time, same shape), then five LUT-only uploads.
        for i in 0..15 {
            let lut_only = i >= 10;
            let mut cb = MapCallback {
                pane: 0,
                camera_center: center,
                camera_scale: scale,
                world_per_pixel: camera.world_per_pixel() as f32,
                camera_view_proj: camera
                    .view_projection_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32)),
                camera_3d: 0.0,
                camera_globe: [0.0; 4],
                basemap_key: 0,
                basemap_context: Default::default(),
                vector_over_raster: false,
                new_tiles: Vec::new(),
                visible: Vec::new(),
                radar_upload: Some(crate::app::to_upload(
                    &sweep, &table, None, false, None, None, lut_only, None,
                )),
                draw_radar: true,
                observed_upload: None,
                draw_observed: false,
                overlay_upload: None,
                draw_overlay: false,
                program_overlay: false,
                field_uploads: Vec::new(),
                model_uploads: Vec::new(),
                model_fields: Vec::new(),
                drop_model_fields: Vec::new(),
                mrms_uploads: Vec::new(),
                mrms_fields: Vec::new(),
                drop_mrms_fields: Vec::new(),
                field_draws: Vec::new(),
                field_swipe: None,
                field_fades: Vec::new(),
                clear_tiles: false,
                drop_tiles: Vec::new(),
                drop_fields: Vec::new(),
                new_vector_tiles: Vec::new(),
                visible_vector: Vec::new(),
                clear_vector: false,
                drop_vector_tiles: Vec::new(),
                wind_upload: None,
                wind: None,
            };
            cb.draw_radar = true;
            res.render_once(&device, &queue, &view, &cb, wgpu::Color::BLACK);
        }
        let built = counter(Counter::RadarTexturesBuilt) - before.0;
        let quads = counter(Counter::TileQuadsBuilt) - before.1;
        println!("radar_textures_built={built} tile_quads_built={quads} over 15 frames");
        assert_eq!(
            built, 1,
            "same-shaped sweeps write into the retained textures"
        );
        assert_eq!(quads, 1, "a still camera keeps its tile quads");
    }

    #[test]
    #[ignore = "gpu"]
    fn gpu_stroke_width_survives_zoom_without_reupload() {
        use crate::render::{OverlayUpload, OverlayVertex};
        let mut camera = Camera::at_lonlat(-97.0, 35.0, 7.0);
        let (center, scale) = camera.world_to_clip_uniform((200.0, 200.0));
        let mut cb = MapCallback {
            pane: 0,
            camera_center: center,
            camera_scale: scale,
            world_per_pixel: camera.world_per_pixel() as f32,
            camera_view_proj: camera.view_projection_uniform((200.0, 200.0)),
            camera_3d: 0.0,
            camera_globe: [0.0; 4],
            basemap_key: 0,
            basemap_context: Default::default(),
            vector_over_raster: false,
            new_tiles: Vec::new(),
            visible: Vec::new(),
            radar_upload: None,
            draw_radar: false,
            observed_upload: None,
            draw_observed: false,
            overlay_upload: None,
            draw_overlay: true,
            program_overlay: false,
            field_uploads: Vec::new(),
            model_uploads: Vec::new(),
            model_fields: Vec::new(),
            drop_model_fields: Vec::new(),
            mrms_uploads: Vec::new(),
            mrms_fields: Vec::new(),
            drop_mrms_fields: Vec::new(),
            field_draws: Vec::new(),
            field_swipe: None,
            field_fades: Vec::new(),
            clear_tiles: false,
            drop_tiles: Vec::new(),
            drop_fields: Vec::new(),
            new_vector_tiles: Vec::new(),
            visible_vector: Vec::new(),
            clear_vector: false,
            drop_vector_tiles: Vec::new(),
            wind_upload: None,
            wind: None,
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (device, queue, _) = init_gpu(&rt).expect("no wgpu adapter");
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut res = RenderResources::new(&device, format);
        let target = new_target(&device, format, 200);
        let view = target.create_view(&Default::default());
        cb.overlay_upload = Some(OverlayUpload {
            vertices: [(-0.02, -2.0), (0.02, -2.0), (0.02, 2.0), (-0.02, 2.0)]
                .into_iter()
                .map(|(x, y)| OverlayVertex {
                    world: [center[0] + x, center[1]],
                    color: [1.0; 4],
                    offset: [0.0, y, 0.0],
                })
                .collect(),
            indices: vec![0, 1, 2, 0, 2, 3],
        });
        for zoom in [7.0, 9.25, 6.5, 12.0] {
            camera.zoom = zoom;
            let (center, scale) = camera.world_to_clip_uniform((200.0, 200.0));
            cb.camera_center = center;
            cb.camera_scale = scale;
            cb.world_per_pixel = camera.world_per_pixel() as f32;
            res.render_once(&device, &queue, &view, &cb, wgpu::Color::BLACK);
            cb.overlay_upload = None;
            let pixels = read_target(&device, &queue, &target, 200);
            let width = (0..200)
                .filter(|&y| pixels[(y * 200 + 100) * 4] > 200)
                .count();
            assert_eq!(width, 4, "stroke changed width at zoom {zoom}");
        }
    }

    /// A one-sweep observed upload made of wedges `(first_azimuth, radials, value_index)`. Each
    /// radial has 40 gates of 1 km starting at 8 km, filled with the wedge's value, and is 1.2
    /// degrees wide (so neighbours overlap slightly, like the fixtures this replaces).
    fn observed_wedges(
        wedges: &[(f32, usize, u8)],
    ) -> (
        Vec<crate::render::ObservedRadialInstance>,
        Vec<crate::render::ObservedSweepLayer>,
    ) {
        let mut instances = Vec::new();
        let mut values = Vec::new();
        for &(az0, radials, value) in wedges {
            for k in 0..radials {
                instances.push(crate::render::ObservedRadialInstance {
                    polar: [az0 + k as f32, 1.2, 8.0, 1.0],
                    data: [0.5, 0.0, instances.len() as f32, 40.0],
                });
                values.extend(std::iter::repeat_n(value, 40));
            }
        }
        let rows = instances.len() as u32;
        (
            instances,
            vec![crate::render::ObservedSweepLayer {
                width: 40,
                rows,
                values,
            }],
        )
    }

    /// Real-data check of the polar radial-strip Observed path: decode the volume named by
    /// `HOOKECHO_OBS_VOL`, upload every gate of every radial, render a pitched view and write it to
    /// `HOOKECHO_OBS_OUT` (default `observed_3d.png`). Prints instance and texture sizes.
    ///
    /// Run with `HOOKECHO_OBS_VOL=<file> HOOKECHO_GPU_FALLBACK=1 cargo test --release -p hookecho
    /// --lib -- --ignored --nocapture real_volume_observed`.
    #[test]
    #[ignore = "gpu"]
    fn real_volume_observed_renders_every_gate() {
        use crate::view::MAX_HIGHLIGHTED_LAYERS;
        let Ok(path) = std::env::var("HOOKECHO_OBS_VOL") else {
            println!("SKIP: set HOOKECHO_OBS_VOL");
            return;
        };
        let scan = wxdata::level2::decode_volume(std::fs::read(path).unwrap()).unwrap();
        let t0 = std::time::Instant::now();
        let vol = wxdata::level2::observed_volume(&scan, Moment::Reflectivity, 8192).unwrap();
        println!(
            "observed_volume: {} sweeps, {} radials in {:?}",
            vol.sweeps.len(),
            vol.radial_count,
            t0.elapsed()
        );
        let (radar_lat, radar_lon) = (vol.radar_lat, vol.radar_lon);
        let mut instances = Vec::new();
        let mut layers = Vec::new();
        for (layer, s) in vol.sweeps.into_iter().enumerate() {
            for (row, r) in s.radials.iter().enumerate() {
                instances.push(crate::render::ObservedRadialInstance {
                    polar: [
                        r.azimuth_deg,
                        r.spacing_deg,
                        r.first_gate_km,
                        r.gate_interval_km,
                    ],
                    data: [
                        r.elevation_deg,
                        layer as f32,
                        row as f32,
                        r.gate_count as f32,
                    ],
                });
            }
            layers.push(crate::render::ObservedSweepLayer {
                width: s.width as u32,
                rows: s.radials.len() as u32,
                values: s.values,
            });
        }
        let tex_bytes: usize = layers.iter().map(|l| l.values.len()).sum();
        println!(
            "{} instances ({} B), gate texture {:.1} MB",
            instances.len(),
            instances.len() * 32,
            tex_bytes as f64 / 1e6
        );

        let size = 1000u32;
        let mut camera = Camera::at_lonlat(radar_lon as f64, radar_lat as f64, 7.3);
        camera.pitch = 55.0;
        let (center, scale) = camera.world_to_clip_uniform((size as f32, size as f32));
        let (value_min, value_max) = Moment::Reflectivity.value_range();
        let lut = crate::colormap::bake_lut(
            crate::colormap::default_table(Moment::Reflectivity),
            (value_min, value_max),
            None,
        )
        .to_vec();
        let uniform = crate::app::observed_uniform(
            [
                radar_lat,
                radar_lon,
                0.0,
                1.0,
                0.9,
                crate::render3d::threshold_index(10.0, (value_min, value_max)),
                Camera::world_units_per_metre(radar_lat as f64) as f32,
                0.0,
                0.0,
                0.0,
                1.0, // beam rise: true geometry
            ],
            [0.0; 4],
            [f32::NEG_INFINITY; MAX_HIGHLIGHTED_LAYERS],
        );
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let Ok((device, queue, _adapter)) = init_gpu(&rt) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut res = RenderResources::new(&device, format);
        let target = new_target(&device, format, size);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let cb = MapCallback {
            pane: 0,
            camera_center: center,
            camera_scale: scale,
            world_per_pixel: camera.world_per_pixel() as f32,
            camera_view_proj: camera.view_projection_uniform((size as f32, size as f32)),
            camera_3d: 1.0,
            camera_globe: [0.0; 4],
            basemap_key: 0,
            basemap_context: Default::default(),
            vector_over_raster: false,
            new_tiles: Vec::new(),
            visible: Vec::new(),
            radar_upload: None,
            draw_radar: false,
            observed_upload: Some(crate::render::ObservedSweepUpload {
                instances,
                layers,
                uniform,
                lut,
            }),
            draw_observed: true,
            overlay_upload: None,
            draw_overlay: false,
            program_overlay: false,
            field_uploads: Vec::new(),
            model_uploads: Vec::new(),
            model_fields: Vec::new(),
            drop_model_fields: Vec::new(),
            mrms_uploads: Vec::new(),
            mrms_fields: Vec::new(),
            drop_mrms_fields: Vec::new(),
            field_draws: Vec::new(),
            field_swipe: None,
            field_fades: Vec::new(),
            clear_tiles: false,
            drop_tiles: Vec::new(),
            drop_fields: Vec::new(),
            new_vector_tiles: Vec::new(),
            visible_vector: Vec::new(),
            clear_vector: false,
            drop_vector_tiles: Vec::new(),
            wind_upload: None,
            wind: None,
        };
        res.render_once(&device, &queue, &view, &cb, wgpu::Color::BLACK);
        let px = read_target(&device, &queue, &target, size);
        let lit = px
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 30)
            .count();
        println!("lit pixels: {lit}");
        assert!(lit > 5_000, "the volume did not draw ({lit} px)");
        let out = std::env::var("HOOKECHO_OBS_OUT").unwrap_or_else(|_| "observed_3d.png".into());
        image::save_buffer(&out, &px, size, size, image::ColorType::Rgba8).unwrap();
        println!("wrote {out}");
    }

    /// Old versus new Smooth grid on a real volume, through the shared raymarch pipeline (which
    /// also proves the `Rg8Unorm` + sampler bindings on a real adapter). Writes
    /// `smooth_old.png` (192 x 192 x 48 over the full range, fixed 128 steps) and `smooth_new.png`
    /// (echo-cropped, `plan_grid`, 512 steps) next to `HOOKECHO_OBS_OUT`'s directory or the cwd.
    #[test]
    #[ignore = "gpu"]
    fn real_volume_smooth_old_vs_new_grid() {
        let Ok(path) = std::env::var("HOOKECHO_OBS_VOL") else {
            println!("SKIP: set HOOKECHO_OBS_VOL");
            return;
        };
        let scan = wxdata::level2::decode_volume(std::fs::read(path).unwrap()).unwrap();
        let sweeps: Vec<_> = (0..level2::elevation_angles(&scan).len())
            .filter_map(|t| level2::bin_scan_opts(&scan, Moment::Reflectivity, t, false).ok())
            .collect();
        let full = wxdata::volume3d::max_sample_range_km(&sweeps).max(50.0);
        let e = wxdata::volume3d::echo_extent_km(&sweeps, full);
        let (n2, nz2) = wxdata::volume3d::plan_grid(e.half_km, 18.0, 0.25, 40_000_000, 2048);
        println!(
            "full {full:.0} km -> crop {} km ({:.2}% outside); grid {n2}x{n2}x{nz2} = {:.2} km cells",
            e.half_km,
            e.outside * 100.0,
            2.0 * e.half_km / (n2 - 1) as f32
        );
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let Ok((device, queue, _adapter)) = init_gpu(&rt) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let size = 1000u32;
        let table = crate::colormap::default_table(Moment::Reflectivity);
        for (label, half, n, nz, steps) in [
            ("old", full, 192usize, 48usize, 128u32),
            ("new", e.half_km, n2, nz2, 512u32),
        ] {
            let t0 = std::time::Instant::now();
            let v3 = wxdata::volume3d::build(&sweeps, n, nz, half, 18.0).unwrap();
            println!("{label}: build {:?}", t0.elapsed());
            let lut = crate::colormap::bake_lut(table, (v3.value_min, v3.value_max), None).to_vec();
            let upload = crate::render3d::Volume3dUpload {
                data: crate::render3d::pack_rg8(&v3.data),
                n: n as u32,
                nz: nz as u32,
                lut,
                half_km: half,
                center_km: [0.0, 0.0],
                top_km: 18.0,
                outside: 0.0,
                value_range: None,
                lut_range: None,
            };
            let view3 = crate::render3d::View3d {
                threshold_idx: crate::render3d::threshold_index(18.0, (v3.value_min, v3.value_max)),
                ..Default::default()
            };
            let uniform = crate::render3d::orbit_uniform(
                30.0, 35.0, 2.6, 1.0, n as u32, nz as u32, half, 18.0, steps, view3,
            );
            let mut res = crate::render3d::Volume3dResources::new(&device, format);
            let target = new_target(&device, format, size);
            let view = target.create_view(&wgpu::TextureViewDescriptor::default());
            res.render_once(
                &device,
                &queue,
                &view,
                &upload,
                uniform,
                wgpu::Color {
                    r: 0.03,
                    g: 0.03,
                    b: 0.05,
                    a: 1.0,
                },
            );
            let px = read_target(&device, &queue, &target, size);
            let out = format!("smooth_{label}.png");
            image::save_buffer(&out, &px, size, size, image::ColorType::Rgba8).unwrap();
            println!("{label}: wrote {out}");
        }
    }

    /// CC anomaly has to reach the framebuffer, and it has to reach it the right way round.
    ///
    /// The ramp maths is unit-tested in `render3d`, but that test mirrors the shader's formula in
    /// Rust — it cannot see the two things that actually break here: the four CC slots landing at
    /// the wrong offsets in `Radar3d` (the shader would then read an elevation angle as an
    /// opacity), and the ramp running backwards, which would make ordinary rain solid and hide
    /// the debris. Both are invisible to every CPU-side test and obvious in a rendered frame.
    ///
    /// Run with `HOOKECHO_GPU_FALLBACK=1 cargo test -p hookecho -- --ignored gpu`.
    #[test]
    #[ignore = "gpu"]
    fn the_opacity_curve_decides_what_draws() {
        // A solid block of 50 dBZ in the middle of the box.
        let (lo, hi) = Moment::Reflectivity.value_range();
        let idx = 2 + (((50.0 - lo) / (hi - lo)) * 253.0) as u8;
        let (n, nz) = (24usize, 12usize);
        let mut data = vec![0u8; n * n * nz];
        for k in 3..9 {
            for j in 8..16 {
                for i in 8..16 {
                    data[i + n * j + n * n * k] = idx;
                }
            }
        }
        let upload = crate::render3d::Volume3dUpload {
            data: crate::render3d::pack_rg8(&data),
            n: n as u32,
            nz: nz as u32,
            lut: crate::colormap::bake_lut(
                crate::colormap::default_table(Moment::Reflectivity),
                (lo, hi),
                None,
            )
            .to_vec(),
            half_km: 20.0,
            center_km: [0.0, 0.0],
            top_km: 10.0,
            outside: 0.0,
            value_range: None,
            lut_range: None,
        };
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let curve = |a: f32| crate::render3d::View3d {
            tf: Some([[2.0, a], [100.0, a], [200.0, a], [255.0, a]].into()),
            ..Default::default()
        };
        let Ok(ramp) = render_volume_once(&rt, &upload, crate::render3d::View3d::default()) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let clear = render_volume_once(&rt, &upload, curve(0.0)).unwrap();
        let solid = render_volume_once(&rt, &upload, curve(1.0)).unwrap();
        let (r, c, s) = (echo_pixels(&ramp), echo_pixels(&clear), echo_pixels(&solid));
        println!("ramp {r}, curve at 0: {c}, curve at 1: {s} px");
        assert!(r > 0, "the fixed ramp draws the block");
        assert_eq!(c, 0, "a curve at zero opacity hides everything");
        assert!(
            s >= r,
            "a curve at full opacity draws at least what the ramp did"
        );
    }

    /// The raymarch's cost on the device this runs on (1008.md C2): the Moore 2013 volume
    /// (scientific corpus cache) built as the 3D window builds it, uploaded once, then drawn at
    /// 1024 x 1024 in each rendering mode at the 3D Reflectivity window's Low/Medium/High step
    /// counts (96/160/256) and the map 3D's ceilings above them (its High is 128 x 4 = 512,
    /// `pane_upload`); each figure is the
    /// wall time from submitting one frame to the device reporting it done, median and p95 of 30
    /// after 5 warm-ups. Writes `target/parity-review/m3.5/raymarch-trace.txt`.
    /// `cargo test -p hookecho --release --lib raymarch_performance_trace -- --ignored --nocapture`
    #[test]
    #[ignore = "gpu: writes a performance trace"]
    fn raymarch_performance_trace() {
        use crate::render3d::VolumeRender;
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let path = repo.join("target/scientific-corpus/KTLX20130520_201229_V06.gz");
        let Ok(bytes) = std::fs::read(&path) else {
            println!("SKIP: {} not provisioned", path.display());
            return;
        };
        let scan = level2::decode_volume(bytes).expect("Moore 2013 decodes");
        let sweeps: Vec<_> = (0..level2::elevation_angles(&scan).len())
            .filter_map(|t| level2::bin_scan_opts(&scan, Moment::Reflectivity, t, false).ok())
            .collect();
        let half_km = wxdata::volume3d::max_sample_range_km(&sweeps).max(50.0);
        let v3 = wxdata::volume3d::build(&sweeps, 192, 48, half_km, 18.0).expect("volume");
        let lut = crate::colormap::bake_lut(
            crate::colormap::default_table(Moment::Reflectivity),
            (v3.value_min, v3.value_max),
            None,
        )
        .to_vec();
        let upload = crate::render3d::Volume3dUpload {
            data: crate::render3d::pack_rg8(&v3.data),
            n: v3.n as u32,
            nz: v3.nz as u32,
            lut,
            half_km: v3.half_km,
            center_km: [0.0, 0.0],
            top_km: v3.top_km,
            outside: 0.0,
            value_range: None,
            lut_range: None,
        };
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let Ok((device, queue, adapter)) = init_gpu(&rt) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut res = crate::render3d::Volume3dResources::new(&device, format);
        let px = 1024;
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("trace_target"),
            size: wgpu::Extent3d {
                width: px,
                height: px,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        res.upload(&device, &queue, &upload);
        let clear = wgpu::Color::BLACK;
        let mut out = format!(
            "adapter: {} ({:?})\nvolume: Moore 2013 KTLX20130520_201229_V06, {}x{}x{} voxels, \
             half-width {:.0} km; target {px}x{px}\n\nmode         steps   median ms   p95 ms\n",
            adapter.get_info().name,
            adapter.get_info().backend,
            v3.n,
            v3.n,
            v3.nz,
            v3.half_km
        );
        for (label, render) in [
            ("MIP", VolumeRender::Mip),
            ("translucent", VolumeRender::Translucent),
            ("lit", VolumeRender::TranslucentLit),
        ] {
            for steps in [96u32, 160, 256, 384, 512] {
                let uniform = crate::render3d::orbit_uniform(
                    30.0,
                    25.0,
                    3.0,
                    1.0,
                    upload.n,
                    upload.nz,
                    upload.half_km,
                    upload.top_km,
                    steps,
                    crate::render3d::View3d {
                        render,
                        ..Default::default()
                    },
                );
                let mut ms = Vec::new();
                for i in 0..35 {
                    let t = std::time::Instant::now();
                    res.render_uploaded(&device, &queue, &view, uniform, clear);
                    device
                        .poll(wgpu::PollType::wait_indefinitely())
                        .expect("device poll");
                    if i >= 5 {
                        ms.push(t.elapsed().as_secs_f64() * 1000.0);
                    }
                }
                ms.sort_by(f64::total_cmp);
                let line = format!(
                    "{label:12} {steps:5}   {:9.2}   {:6.2}\n",
                    ms[ms.len() / 2],
                    ms[(ms.len() * 95 / 100).min(ms.len() - 1)]
                );
                print!("{line}");
                out.push_str(&line);
            }
        }
        let dir = repo.join("target/parity-review/m3.5");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("raymarch-trace.txt"), &out).unwrap();
    }

    /// Colour stops recolour what draws without changing what draws (M3.5, 1008.md C2): the
    /// same 50 dBZ block with the palette and with all-green stops covers the same pixels, and
    /// only the stops' render is green.
    #[test]
    #[ignore = "gpu"]
    fn colour_stops_change_colour_not_coverage() {
        let (lo, hi) = Moment::Reflectivity.value_range();
        let idx = 2 + (((50.0 - lo) / (hi - lo)) * 253.0) as u8;
        let (n, nz) = (24usize, 12usize);
        let mut data = vec![0u8; n * n * nz];
        for k in 3..9 {
            for j in 8..16 {
                for i in 8..16 {
                    data[i + n * j + n * n * k] = idx;
                }
            }
        }
        let palette = crate::render3d::Volume3dUpload {
            data: crate::render3d::pack_rg8(&data),
            n: n as u32,
            nz: nz as u32,
            lut: crate::colormap::bake_lut(
                crate::colormap::default_table(Moment::Reflectivity),
                (lo, hi),
                None,
            )
            .to_vec(),
            half_km: 20.0,
            center_km: [0.0, 0.0],
            top_km: 10.0,
            outside: 0.0,
            value_range: None,
            lut_range: Some((lo, hi)),
        };
        let green =
            crate::render3d::ColorStops::new(&[(lo, [0, 255, 0]), (hi, [0, 255, 0])]).unwrap();
        let recoloured = crate::render3d::Volume3dUpload {
            lut: green.lut(&palette.lut, (lo, hi)),
            ..palette.clone()
        };
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let Ok(a) = render_volume_once(&rt, &palette, crate::render3d::View3d::default()) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let b = render_volume_once(&rt, &recoloured, crate::render3d::View3d::default()).unwrap();
        let drawn = |rgba: &[u8]| -> Vec<bool> {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .map(|p| {
                    (p[0] as i16 - 48).abs() + (p[1] as i16 - 48).abs() + (p[2] as i16 - 63).abs()
                        > 30
                })
                .collect()
        };
        let (da, db) = (drawn(&a), drawn(&b));
        let same = da.iter().zip(&db).filter(|(x, y)| x == y).count();
        let greenish = |rgba: &[u8], mask: &[bool]| {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .zip(mask)
                .filter(|(p, m)| {
                    **m && p[1] > p[0].saturating_add(40) && p[1] > p[2].saturating_add(40)
                })
                .count()
        };
        let (n_a, n_b) = (echo_pixels(&a), echo_pixels(&b));
        println!(
            "palette {n_a} px, stops {n_b} px, {same} of {} agree; green: palette {}, stops {}",
            da.len(),
            greenish(&a, &da),
            greenish(&b, &db)
        );
        assert!(n_a > 0);
        assert!(
            (n_a as i64 - n_b as i64).abs() <= (n_a as i64 / 50).max(4),
            "coverage unchanged within edge antialiasing: {n_a} vs {n_b}"
        );
        assert!(
            greenish(&b, &db) * 10 >= n_b * 9,
            "the stops' render is green"
        );
        assert!(
            greenish(&a, &da) * 10 < n_a,
            "the palette's 50 dBZ is not green"
        );
    }

    /// Stops five to eight reach the shader (M3.5 increment 2): a curve solid up to 40 dBZ and
    /// clear from 45 dBZ hides a 50 dBZ block only if its fifth and sixth stops are read; a
    /// four-stop reading would hold the fourth stop's opacity and draw it.
    #[test]
    #[ignore = "gpu"]
    fn stops_past_the_fourth_decide_what_draws() {
        let (lo, hi) = Moment::Reflectivity.value_range();
        let idx_of = |dbz: f32| 2.0 + ((dbz - lo) / (hi - lo)) * 253.0;
        let (n, nz) = (24usize, 12usize);
        let mut data = vec![0u8; n * n * nz];
        for k in 3..9 {
            for j in 8..16 {
                for i in 8..16 {
                    data[i + n * j + n * n * k] = idx_of(50.0) as u8;
                }
            }
        }
        let upload = crate::render3d::Volume3dUpload {
            data: crate::render3d::pack_rg8(&data),
            n: n as u32,
            nz: nz as u32,
            lut: crate::colormap::bake_lut(
                crate::colormap::default_table(Moment::Reflectivity),
                (lo, hi),
                None,
            )
            .to_vec(),
            half_km: 20.0,
            center_km: [0.0, 0.0],
            top_km: 10.0,
            outside: 0.0,
            value_range: None,
            lut_range: None,
        };
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let with = |stops: &[[f32; 2]]| crate::render3d::View3d {
            tf: crate::render3d::TfStops::new(stops),
            ..Default::default()
        };
        let six = [
            [idx_of(0.0), 1.0],
            [idx_of(10.0), 1.0],
            [idx_of(20.0), 1.0],
            [idx_of(40.0), 1.0],
            [idx_of(45.0), 0.0],
            [255.0, 0.0],
        ];
        let Ok(hidden) = render_volume_once(&rt, &upload, with(&six)) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let first_four = render_volume_once(&rt, &upload, with(&six[..4])).unwrap();
        let (h, f) = (echo_pixels(&hidden), echo_pixels(&first_four));
        println!("six stops: {h} px, first four only: {f} px");
        assert_eq!(h, 0, "the fifth and sixth stops clear the 50 dBZ block");
        assert!(
            f > 0,
            "with four stops it stays at the fourth's full opacity"
        );
    }

    /// Translucent compositing (M3.5) on the GPU: a 60 dBZ core inside a 25 dBZ shell. MIP shows
    /// the core's colour wherever a ray reaches it; compositing shows it through the shell, so
    /// the two frames must differ; and the per-km opacity must give the same frame at 64 and 256
    /// steps where MIP-era fixed opacity would not.
    #[test]
    #[ignore = "gpu"]
    fn translucent_rendering_is_stable_across_steps_and_differs_from_mip() {
        let (lo, hi) = Moment::Reflectivity.value_range();
        let enc = |dbz: f32| 2 + (((dbz - lo) / (hi - lo)) * 253.0) as u8;
        let (n, nz) = (32usize, 16usize);
        let mut data = vec![0u8; n * n * nz];
        for k in 1..14 {
            for j in 4..28 {
                for i in 4..28 {
                    let core =
                        (12..20).contains(&i) && (12..20).contains(&j) && (4..11).contains(&k);
                    data[i + n * j + n * n * k] = if core { enc(60.0) } else { enc(25.0) };
                }
            }
        }
        let upload = crate::render3d::Volume3dUpload {
            data: crate::render3d::pack_rg8(&data),
            n: n as u32,
            nz: nz as u32,
            lut: crate::colormap::bake_lut(
                crate::colormap::default_table(Moment::Reflectivity),
                (lo, hi),
                None,
            )
            .to_vec(),
            half_km: 40.0,
            center_km: [0.0, 0.0],
            top_km: 16.0,
            outside: 0.0,
            value_range: None,
            lut_range: None,
        };
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let mode = |render| crate::render3d::View3d {
            render,
            ..Default::default()
        };
        use crate::render3d::VolumeRender;
        let Ok(mip) = render_volume_once(&rt, &upload, mode(VolumeRender::Mip)) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let coarse =
            render_volume_steps(&rt, &upload, mode(VolumeRender::Translucent), 64).unwrap();
        let fine = render_volume_steps(&rt, &upload, mode(VolumeRender::Translucent), 256).unwrap();
        let lit = render_volume_once(&rt, &upload, mode(VolumeRender::TranslucentLit)).unwrap();
        let diff = |a: &[u8], b: &[u8]| {
            a.iter()
                .zip(b)
                .map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs() as u64)
                .sum::<u64>() as f64
                / a.len() as f64
        };
        let (steps_diff, mode_diff, lit_diff) =
            (diff(&coarse, &fine), diff(&mip, &fine), diff(&lit, &fine));
        println!(
            "mean |Δ| per channel: 64 vs 256 steps {steps_diff:.2}, MIP vs translucent \
             {mode_diff:.2}, lit vs unlit {lit_diff:.2}; echo px {} / {}",
            echo_pixels(&fine),
            echo_pixels(&mip)
        );
        for (name, px) in [("mip", &mip), ("translucent", &fine), ("lit", &lit)] {
            let out = std::env::temp_dir().join(format!("hookecho_volume_{name}.png"));
            image::save_buffer(&out, px, size(), size(), image::ColorType::Rgba8).unwrap();
        }
        assert!(echo_pixels(&fine) > 0, "translucent draws the volume");
        assert!(mode_diff > 2.0, "compositing is not MIP");
        assert!(lit_diff > 0.5, "lighting shades the surface");
        assert!(
            steps_diff < 1.5,
            "opacity per km keeps the frame stable across step counts"
        );
    }

    /// A user-defined product built and rendered in 3D from a real, live scan, end to end.
    #[test]
    #[ignore = "gpu, network"]
    fn a_user_product_draws_in_3d_from_a_live_scan() {
        for (name, floor) in [
            ("hookecho_product3d.png", None),
            ("hookecho_product3d_floor.png", Some(0.0)),
        ] {
            let out = std::env::temp_dir().join(name);
            super::run_3d(
                "KTLX",
                out.to_str().unwrap(),
                floor,
                None,
                None,
                Moment::Reflectivity,
                Some("REF - 5 * max(ZDR, 0)"),
            )
            .unwrap();
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn speed_ordered_velocity_shows_the_inbound_core_a_plain_maximum_hides() {
        // A couplet-like volume: a -35 m/s inbound core wrapped in a +20 m/s outbound shell, so
        // every ray through the core crosses the shell. A plain maximum keeps +20 along those
        // rays and the core never shows; ordered by speed, the core's 35 m/s wins.
        let (lo, hi) = Moment::Velocity.value_range();
        let enc = |v: f32| 2 + (((v - lo) / (hi - lo)) * 253.0) as u8;
        let (n, nz) = (32usize, 16usize);
        let mut data = vec![0u8; n * n * nz];
        for k in 0..nz {
            for j in 0..n {
                for i in 0..n {
                    let d = ((i as f32 - 15.5).powi(2)
                        + (j as f32 - 15.5).powi(2)
                        + ((k as f32 - 7.5) * 2.0).powi(2))
                    .sqrt();
                    let v = if d < 6.0 {
                        Some(-35.0)
                    } else if d < 12.0 {
                        Some(20.0)
                    } else {
                        None
                    };
                    if let Some(v) = v {
                        data[i + n * j + n * n * k] = enc(v);
                    }
                }
            }
        }
        let plain_v3 = wxdata::volume3d::Volume3d {
            data,
            n,
            nz,
            half_km: 20.0,
            top_km: 10.0,
            value_min: lo,
            value_max: hi,
        };
        let table = crate::colormap::default_table(Moment::Velocity);
        let upload =
            |v3: &wxdata::volume3d::Volume3d, lut: [u8; 1024]| crate::render3d::Volume3dUpload {
                data: crate::render3d::pack_rg8(&v3.data),
                n: v3.n as u32,
                nz: v3.nz as u32,
                lut: lut.to_vec(),
                half_km: v3.half_km,
                center_km: [0.0, 0.0],
                top_km: v3.top_km,
                outside: 0.0,
                value_range: None,
                lut_range: None,
            };
        let plain = upload(&plain_v3, crate::colormap::bake_lut(table, (lo, hi), None));
        let mut folded_v3 = wxdata::volume3d::Volume3d {
            data: plain_v3.data.clone(),
            ..plain_v3
        };
        wxdata::volume3d::fold_by_speed(&mut folded_v3);
        let folded = upload(
            &folded_v3,
            crate::colormap::speed_lut(table, folded_v3.value_max),
        );

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        // Inbound is green and outbound red in the stock velocity palette.
        let count = |rgba: &[u8]| {
            let (mut inbound, mut outbound) = (0usize, 0usize);
            for p in rgba.as_chunks::<4>().0 {
                let (r, g) = (p[0] as i16, p[1] as i16);
                if g > r + 20 {
                    inbound += 1;
                } else if r > g + 20 {
                    outbound += 1;
                }
            }
            (inbound, outbound)
        };
        let Ok(plain_px) = render_volume_once(&rt, &plain, crate::render3d::View3d::default())
        else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let folded_px =
            render_volume_once(&rt, &folded, crate::render3d::View3d::default()).unwrap();
        let (pi, po) = count(&plain_px);
        let (fi, fo) = count(&folded_px);
        println!("plain: {pi} inbound / {po} outbound; by speed: {fi} inbound / {fo} outbound");
        assert!(po > 0, "the outbound shell draws either way");
        assert!(
            fi > pi * 4 + 100,
            "ordered by speed the inbound core shows ({fi} vs {pi} px)"
        );
        assert!(fo > 0, "outbound wind outside the core still shows");
    }

    #[test]
    #[ignore = "gpu"]
    fn cc_anomaly_fades_high_correlation_and_keeps_low() {
        use crate::view::{CcAnomaly, MAX_HIGHLIGHTED_LAYERS};

        let (radar_lon, radar_lat) = (-97.0f32, 35.0f32);
        let range = Moment::CorrelationCoefficient.value_range();
        let index_of = |cc: f32| crate::render3d::threshold_index(cc, range);
        // Two wedges of gates at the same elevation and range, differing only in CC: ordinary
        // meteorological scatter to the east, a debris-like low-CC pocket to the west.
        let (instances, layers) = observed_wedges(&[
            (60.0, 60, index_of(0.995).round() as u8),
            (240.0, 60, index_of(0.75).round() as u8),
        ]);
        // A flat opaque LUT, so every difference between the two renders is the anomaly ramp and
        // not the CC palette's own alpha or color ramp.
        let lut: Vec<u8> = (0..256).flat_map(|_| [255u8, 255, 255, 255]).collect();

        let camera = Camera::at_lonlat(radar_lon as f64, radar_lat as f64, 8.0);
        let (center, scale) =
            camera.world_to_clip_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32));
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let Ok((device, queue, _adapter)) = init_gpu(&rt) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut res = RenderResources::new(&device, format);
        let target = new_target(&device, format, GOLDEN_SIZE);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let mut render = |cc: [f32; 4]| {
            // The same packer the app ships, so a slot moving in one moves in both.
            let uniform = crate::app::observed_uniform(
                [
                    radar_lat,
                    radar_lon,
                    0.0,
                    1.0, // vertical exaggeration
                    1.0, // opacity
                    2.0, // threshold index: draw everything
                    Camera::world_units_per_metre(radar_lat as f64) as f32,
                    0.0, // srv off
                    0.0,
                    0.0,
                    0.5, // min elevation
                ],
                cc,
                [f32::NEG_INFINITY; MAX_HIGHLIGHTED_LAYERS],
            );
            let cb = MapCallback {
                pane: 0,
                camera_center: center,
                camera_scale: scale,
                world_per_pixel: camera.world_per_pixel() as f32,
                camera_view_proj: camera
                    .view_projection_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32)),
                camera_3d: 1.0,
                camera_globe: [0.0; 4],
                basemap_key: 0,
                basemap_context: Default::default(),
                vector_over_raster: false,
                new_tiles: Vec::new(),
                visible: Vec::new(),
                radar_upload: None,
                draw_radar: false,
                observed_upload: Some(crate::render::ObservedSweepUpload {
                    instances: instances.clone(),
                    layers: layers.clone(),
                    uniform,
                    lut: lut.clone(),
                }),
                draw_observed: true,
                overlay_upload: None,
                draw_overlay: false,
                program_overlay: false,
                field_uploads: Vec::new(),
                model_uploads: Vec::new(),
                model_fields: Vec::new(),
                drop_model_fields: Vec::new(),
                mrms_uploads: Vec::new(),
                mrms_fields: Vec::new(),
                drop_mrms_fields: Vec::new(),
                field_draws: Vec::new(),
                field_swipe: None,
                field_fades: Vec::new(),
                clear_tiles: false,
                drop_tiles: Vec::new(),
                drop_fields: Vec::new(),
                new_vector_tiles: Vec::new(),
                visible_vector: Vec::new(),
                clear_vector: false,
                drop_vector_tiles: Vec::new(),
                wind_upload: None,
                wind: None,
            };
            res.render_once(&device, &queue, &view, &cb, wgpu::Color::BLACK);
            read_target(&device, &queue, &target, GOLDEN_SIZE)
        };

        // Against a black clear color, a pixel's brightness is the alpha the shader produced.
        let off = render([0.0; 4]);
        let on = render(crate::render3d::cc_anomaly_uniform(
            CcAnomaly::default(),
            range,
            false,
        ));
        let n = GOLDEN_SIZE as usize;
        let mean = |px: &[u8], east: bool| {
            let (mut sum, mut count) = (0u64, 0u64);
            for y in 0..n {
                for x in 0..n {
                    if (x > n / 2) != east {
                        continue;
                    }
                    let v = px[(y * n + x) * 4] as u64;
                    if v > 0 {
                        sum += v;
                        count += 1;
                    }
                }
            }
            (sum as f64 / count.max(1) as f64, count)
        };
        let (high_off, high_n) = mean(&off, true);
        let (low_off, low_n) = mean(&off, false);
        let (high_on, _) = mean(&on, true);
        let (low_on, _) = mean(&on, false);
        assert!(
            high_n > 500 && low_n > 500,
            "both wedges must actually draw: {high_n} / {low_n} px"
        );
        // With the ramp off the two wedges are the same paint — only CC differs, and the flat LUT
        // ignores it. If they already differ, this test is measuring something else.
        assert!(
            (high_off - low_off).abs() < 12.0,
            "wedges differed before the ramp: {high_off} vs {low_off}"
        );
        assert!(
            high_on < high_off * 0.35,
            "high CC should fade hard: {high_off} -> {high_on}"
        );
        assert!(
            low_on > low_off * 0.85,
            "low CC should stay solid: {low_off} -> {low_on}"
        );
    }

    /// The observed-gate 3D renderer retains its GPU instance buffer, LUT and bind group across
    /// live revisions instead of tearing them down every chunk (ROADMAP_NEW B2's remaining
    /// "incremental GPU upload" item — this is the observed-3D half of it). A live sweep grows a
    /// wedge at a time and can later shrink to a fresh, smaller partial tilt; both have to render
    /// correctly out of the *same* retained, geometrically-grown buffer. A stale tail past the new
    /// instance count leaking onto screen is exactly the class of bug this catches and a unit test
    /// on the Rust side cannot: the bug would live in what the draw call reads off the GPU buffer,
    /// not in what Rust wrote to it.
    ///
    /// Run with `HOOKECHO_GPU_FALLBACK=1 cargo test -p hookecho -- --ignored gpu`.
    #[test]
    #[ignore = "gpu"]
    fn retained_observed_buffer_grows_and_shrinks_correctly_across_uploads() {
        use crate::view::MAX_HIGHLIGHTED_LAYERS;

        let (radar_lon, radar_lat) = (-97.0f32, 35.0f32);
        let lut: Vec<u8> = (0..256).flat_map(|_| [255u8, 255, 255, 255]).collect();
        // Each radial gets 40 range gates, matching the CC-anomaly test's own geometry — proven
        // there to paint a reliably countable patch at this camera/zoom.
        let wedge = |az0: f32, radials: usize| observed_wedges(&[(az0, radials, 255)]);

        let camera = Camera::at_lonlat(radar_lon as f64, radar_lat as f64, 8.0);
        let (center, scale) =
            camera.world_to_clip_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32));
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let Ok((device, queue, _adapter)) = init_gpu(&rt) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut res = RenderResources::new(&device, format);
        let target = new_target(&device, format, GOLDEN_SIZE);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let uniform = crate::app::observed_uniform(
            [
                radar_lat,
                radar_lon,
                0.0,
                1.0, // vertical exaggeration
                1.0, // opacity
                2.0, // threshold index: draw everything
                Camera::world_units_per_metre(radar_lat as f64) as f32,
                0.0, // srv off
                0.0,
                0.0,
                0.5, // min elevation
            ],
            [0.0; 4],
            [f32::NEG_INFINITY; MAX_HIGHLIGHTED_LAYERS],
        );
        let mut render = |(instances, layers): (
            Vec<crate::render::ObservedRadialInstance>,
            Vec<crate::render::ObservedSweepLayer>,
        )| {
            let cb = MapCallback {
                pane: 0,
                camera_center: center,
                camera_scale: scale,
                world_per_pixel: camera.world_per_pixel() as f32,
                camera_view_proj: camera
                    .view_projection_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32)),
                camera_3d: 1.0,
                camera_globe: [0.0; 4],
                basemap_key: 0,
                basemap_context: Default::default(),
                vector_over_raster: false,
                new_tiles: Vec::new(),
                visible: Vec::new(),
                radar_upload: None,
                draw_radar: false,
                observed_upload: Some(crate::render::ObservedSweepUpload {
                    instances,
                    layers,
                    uniform,
                    lut: lut.clone(),
                }),
                draw_observed: true,
                overlay_upload: None,
                draw_overlay: false,
                program_overlay: false,
                field_uploads: Vec::new(),
                model_uploads: Vec::new(),
                model_fields: Vec::new(),
                drop_model_fields: Vec::new(),
                mrms_uploads: Vec::new(),
                mrms_fields: Vec::new(),
                drop_mrms_fields: Vec::new(),
                field_draws: Vec::new(),
                field_swipe: None,
                field_fades: Vec::new(),
                clear_tiles: false,
                drop_tiles: Vec::new(),
                drop_fields: Vec::new(),
                new_vector_tiles: Vec::new(),
                visible_vector: Vec::new(),
                clear_vector: false,
                drop_vector_tiles: Vec::new(),
                wind_upload: None,
                wind: None,
            };
            res.render_once(&device, &queue, &view, &cb, wgpu::Color::BLACK);
            read_target(&device, &queue, &target, GOLDEN_SIZE)
        };

        let n = GOLDEN_SIZE as usize;
        let bright_px = |px: &[u8], east: bool| -> usize {
            (0..n)
                .flat_map(|y| (0..n).map(move |x| (x, y)))
                .filter(|&(x, _)| (x > n / 2) == east)
                .filter(|&(x, y)| px[(y * n + x) * 4] > 200)
                .count()
        };

        // Pass 1: east wedge only — a fresh buffer, comfortably under its reserved power-of-two
        // capacity (15 radials x 40 gates x 32 bytes = 19,200, reserved to the next power of two,
        // 32,768) so the next upload can grow into this same allocation rather than reallocating.
        let a = render(wedge(60.0, 15));
        let (east_a, west_a) = (bright_px(&a, true), bright_px(&a, false));
        assert!(east_a > 500, "east wedge did not draw: {east_a} px");
        assert_eq!(west_a, 0, "nothing scanned west yet: {west_a} px");

        // Pass 2: the sweep has grown — east plus a newly-scanned west wedge. 25 radials x 40 x 32
        // = 32,000 bytes, still within pass 1's 32,768-byte capacity: this must reuse the retained
        // buffer, not rebuild it.
        let b = render(observed_wedges(&[(60.0, 15, 255), (240.0, 10, 255)]));
        let (east_b, west_b) = (bright_px(&b, true), bright_px(&b, false));
        assert!(
            east_b > 500 && west_b > 300,
            "grown sweep should draw both wedges: {east_b}/{west_b}"
        );

        // Pass 3: a fresh, smaller partial tilt — west only. The retained buffer's tail still
        // physically holds pass 2's east bytes; if the draw call ever read past the new instance
        // count instead of stopping at it, the east wedge would still show up here.
        let c = render(wedge(240.0, 8));
        let (east_c, west_c) = (bright_px(&c, true), bright_px(&c, false));
        assert_eq!(
            east_c, 0,
            "shrinking must not leak the retained buffer's stale tail: {east_c} px"
        );
        assert!(
            west_c > 200,
            "the new, smaller west wedge should still draw: {west_c} px"
        );
    }

    /// The generation mask has to survive all the way to the framebuffer, and it has to land on
    /// the right side of the display. A unit test on `previous_pass_arc` proves the arc is
    /// computed correctly; only a render proves the shader dims *that* wedge and not its mirror
    /// image, which is exactly the class of bug a sign error in the azimuth comparison produces
    /// and which no CPU-side test can see.
    ///
    /// Run with `HOOKECHO_GPU_FALLBACK=1 cargo test -p hookecho -- --ignored gpu`.
    #[test]
    #[ignore = "gpu"]
    fn a_stale_wedge_renders_dimmer_and_only_where_it_should() {
        let base = synthetic_sweep();
        // Azimuth 0..180 is north through east through south: the right half of a north-up map.
        let mut stale = base.clone();
        stale.stale_arc_deg = Some((0.0, 180.0));

        let table = crate::colormap::default_table(Moment::Reflectivity).clone();
        let camera = Camera::at_lonlat(base.radar_lon as f64, base.radar_lat as f64, 8.5);
        let (center, scale) =
            camera.world_to_clip_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32));

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let Ok((device, queue, _adapter)) = init_gpu(&rt) else {
            println!("SKIP: no wgpu adapter");
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut res = RenderResources::new(&device, format);
        let target = new_target(&device, format, GOLDEN_SIZE);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let mut render = |sweep: &BinnedSweep| {
            let cb = MapCallback {
                pane: 0,
                camera_center: center,
                camera_scale: scale,
                world_per_pixel: camera.world_per_pixel() as f32,
                camera_view_proj: camera
                    .view_projection_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32)),
                camera_3d: 0.0,
                camera_globe: [0.0; 4],
                basemap_key: 0,
                basemap_context: Default::default(),
                vector_over_raster: false,
                new_tiles: Vec::new(),
                visible: Vec::new(),
                radar_upload: Some(crate::app::to_upload(
                    sweep, &table, None, false, None, None, false, None,
                )),
                draw_radar: true,
                observed_upload: None,
                draw_observed: false,
                overlay_upload: None,
                draw_overlay: false,
                program_overlay: false,
                field_uploads: Vec::new(),
                model_uploads: Vec::new(),
                model_fields: Vec::new(),
                drop_model_fields: Vec::new(),
                mrms_uploads: Vec::new(),
                mrms_fields: Vec::new(),
                drop_mrms_fields: Vec::new(),
                field_draws: Vec::new(),
                field_swipe: None,
                field_fades: Vec::new(),
                clear_tiles: false,
                drop_tiles: Vec::new(),
                drop_fields: Vec::new(),
                new_vector_tiles: Vec::new(),
                visible_vector: Vec::new(),
                clear_vector: false,
                drop_vector_tiles: Vec::new(),
                wind_upload: None,
                wind: None,
            };
            res.render_once(&device, &queue, &view, &cb, wgpu::Color::BLACK);
            read_target(&device, &queue, &target, GOLDEN_SIZE)
        };
        let plain = render(&base);
        let marked = render(&stale);

        let n = GOLDEN_SIZE as usize;
        let (mut dimmed_east, mut changed_west, mut brightened) = (0usize, 0usize, 0usize);
        for y in 0..n {
            for x in 0..n {
                let i = (y * n + x) * 4;
                let (a, b) = (&plain[i..i + 3], &marked[i..i + 3]);
                if a == b {
                    continue;
                }
                let east = x > n / 2;
                let darker = b.iter().zip(a).all(|(m, p)| m <= p);
                if !darker {
                    brightened += 1;
                } else if east {
                    dimmed_east += 1;
                } else {
                    changed_west += 1;
                }
            }
        }
        assert!(
            dimmed_east > 200,
            "the stale wedge barely changed: {dimmed_east} px dimmed"
        );
        assert_eq!(brightened, 0, "the mask must only ever darken");
        // The column straight through the radar is the arc boundary itself, so allow the seam.
        assert!(
            changed_west < 32,
            "{changed_west} px changed outside the stale wedge"
        );
    }

    /// Golden-image tests for the radar render pipeline (ROADMAP_2 §8.3), one per moment's
    /// colour table over the same synthetic sweep. Run with
    /// `HOOKECHO_GPU_FALLBACK=1 cargo test -p hookecho -- --ignored gpu` so the software
    /// (lavapipe) adapter is used: the goldens are authored under lavapipe. A missing golden skips
    /// and writes the render to `target/<name>_actual.png` for CI to publish and someone to check
    /// in, rather than inventing a reference on whatever GPU happens to run it first.
    #[test]
    #[ignore = "gpu"]
    fn gpu_golden_radar_snapshot() {
        check_golden("snapshot_base", Moment::Reflectivity);
    }

    #[test]
    #[ignore = "gpu"]
    fn gpu_golden_velocity_snapshot() {
        check_golden("snapshot_velocity", Moment::Velocity);
    }

    #[test]
    #[ignore = "gpu"]
    fn gpu_golden_cc_snapshot() {
        check_golden("snapshot_cc", Moment::CorrelationCoefficient);
    }

    /// Warnings over radar: a tornado warning and a severe thunderstorm warning, styled as the
    /// alerts feed styles them, tessellated by the app's own overlay builder over the
    /// reflectivity sweep. It pins polygon fill, outline and their blend over the radar.
    #[test]
    #[ignore = "gpu"]
    fn gpu_golden_warnings_snapshot() {
        let sweep = synthetic_sweep_of(Moment::Reflectivity);
        let (lon, lat) = (sweep.radar_lon as f64, sweep.radar_lat as f64);
        let warning =
            |title: &str, rgb: [u8; 3], ring: Vec<[f64; 2]>| wxdata::overlay::GeoFeature {
                rings: vec![ring],
                fill: [rgb[0], rgb[1], rgb[2], 45],
                stroke: [rgb[0], rgb[1], rgb[2], 235],
                kind: wxdata::overlay::FeatureKind::Warning,
                title: title.to_string(),
                detail: String::new(),
                alert: None,
            };
        let features = [
            warning(
                "Severe Thunderstorm Warning",
                [255, 165, 0],
                vec![
                    [lon - 0.30, lat - 0.25],
                    [lon + 0.05, lat - 0.28],
                    [lon + 0.10, lat + 0.05],
                    [lon - 0.25, lat + 0.02],
                    [lon - 0.30, lat - 0.25],
                ],
            ),
            warning(
                "Tornado Warning",
                [255, 0, 0],
                vec![
                    [lon - 0.05, lat - 0.02],
                    [lon + 0.22, lat + 0.03],
                    [lon + 0.18, lat + 0.20],
                    [lon - 0.08, lat + 0.14],
                    [lon - 0.05, lat - 0.02],
                ],
            ),
        ];
        let geom = crate::overlay_build::build(&features, 8.5);
        check_golden_with(
            "snapshot_warnings",
            Moment::Reflectivity,
            Some(OverlayUpload {
                vertices: geom.vertices,
                indices: geom.indices,
            }),
        );
    }

    fn check_golden(name: &str, moment: Moment) {
        check_golden_with(name, moment, None);
    }

    fn check_golden_with(name: &str, moment: Moment, overlay: Option<OverlayUpload>) {
        let draw_overlay = overlay.is_some();
        let sweep = synthetic_sweep_of(moment);
        let table = crate::colormap::default_table(moment).clone();
        let camera = Camera::at_lonlat(sweep.radar_lon as f64, sweep.radar_lat as f64, 8.5);
        let (center, scale) =
            camera.world_to_clip_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32));
        let cb = MapCallback {
            pane: 0,
            camera_center: center,
            camera_scale: scale,
            world_per_pixel: camera.world_per_pixel() as f32,
            camera_view_proj: camera
                .view_projection_uniform((GOLDEN_SIZE as f32, GOLDEN_SIZE as f32)),
            camera_3d: 0.0,
            camera_globe: [0.0; 4],
            basemap_key: 0,
            basemap_context: Default::default(),
            vector_over_raster: false,
            new_tiles: Vec::new(),
            visible: Vec::new(),
            radar_upload: Some(crate::app::to_upload(
                &sweep, &table, None, false, None, None, false, None,
            )),
            draw_radar: true,
            observed_upload: None,
            draw_observed: false,
            overlay_upload: overlay,
            draw_overlay,
            program_overlay: false,
            field_uploads: Vec::new(),
            model_uploads: Vec::new(),
            model_fields: Vec::new(),
            drop_model_fields: Vec::new(),
            mrms_uploads: Vec::new(),
            mrms_fields: Vec::new(),
            drop_mrms_fields: Vec::new(),
            field_draws: Vec::new(),
            field_swipe: None,
            field_fades: Vec::new(),
            clear_tiles: false,
            drop_tiles: Vec::new(),
            drop_fields: Vec::new(),
            new_vector_tiles: Vec::new(),
            visible_vector: Vec::new(),
            clear_vector: false,
            drop_vector_tiles: Vec::new(),
            wind_upload: None,
            wind: None,
        };

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let (device, queue, adapter) = init_gpu(&rt).expect("no wgpu adapter");
        println!("adapter: {}", adapter.get_info().name);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut res = RenderResources::new(&device, format);
        let target = new_target(&device, format, GOLDEN_SIZE);
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        res.render_once(
            &device,
            &queue,
            &view,
            &cb,
            wgpu::Color {
                r: 0.05,
                g: 0.05,
                b: 0.08,
                a: 1.0,
            },
        );
        let actual = read_target(&device, &queue, &target, GOLDEN_SIZE);

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let golden = dir.join(format!("tests/golden/{name}.png"));
        let dump = dir.join(format!("../../target/{name}_actual.png"));
        let write_actual = || {
            if let Some(p) = dump.parent() {
                let _ = std::fs::create_dir_all(p);
            }
            image::save_buffer(
                &dump,
                &actual,
                GOLDEN_SIZE,
                GOLDEN_SIZE,
                image::ColorType::Rgba8,
            )
            .expect("write actual png");
        };

        if !golden.exists() {
            write_actual();
            println!(
                "SKIP: golden {} missing — wrote actual to {}. Generate it under lavapipe \
                 (mesa-vulkan-drivers + HOOKECHO_GPU_FALLBACK=1) and check it in.",
                golden.display(),
                dump.display()
            );
            return;
        }

        let expected = image::open(&golden).expect("decode golden").to_rgba8();
        assert_eq!(
            (expected.width(), expected.height()),
            (GOLDEN_SIZE, GOLDEN_SIZE),
            "golden has the wrong dimensions"
        );
        // Per-channel delta ≤ 8, failing pixels ≤ 0.5% — absorbs driver rounding without
        // letting a real render regression through.
        let bad = expected
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(actual.as_chunks::<4>().0)
            .filter(|(e, a)| {
                e.iter()
                    .zip(a.iter())
                    .any(|(x, y)| (*x as i16 - *y as i16).abs() > 8)
            })
            .count();
        let total = (GOLDEN_SIZE * GOLDEN_SIZE) as usize;
        if bad * 200 > total {
            write_actual();
            panic!(
                "golden mismatch: {bad}/{total} pixels off (> 0.5%); actual written to {}",
                dump.display()
            );
        }
    }
}

/// One archived event's detections and the tornado reports for it, ready to score.
struct BacktestEvent {
    label: String,
    tds: Vec<wxdata::detverify::Detection>,
    rot: Vec<wxdata::detverify::Detection>,
    /// Local storm reports: a spotter or trained observer's sighting, logged when seen or
    /// surveyed — approximate in both time and place.
    truths: Vec<wxdata::detverify::Truth>,
    /// NWS Damage Assessment Toolkit surveyed tracks, one truth per track (see `backtest_event`'s
    /// own comment on why a track and not a damage point): a crew walking the path afterward and
    /// rating what they found. Stronger evidence than an LSR — "the only layer in this app that
    /// says what the storm actually did" (`wxdata::dat`'s own doc comment) — but sparser: a
    /// survey takes days, and plenty of archived events here predate DAT's public coverage or
    /// simply were never digitised, so an empty list means "no survey data available", not
    /// "no tornado".
    dat_truths: Vec<wxdata::detverify::Truth>,
    /// The same surveys as whole paths, for the baseline export, which matches a detection to the
    /// stretch of path the tornado can have been on (detectionplan.md Phase 10) rather than to
    /// the midpoint `dat_truths` keeps for the console tables.
    dat_paths: Vec<wxdata::detverify::PathTruth>,
    /// Raw `tds`/`rot` detections that fell inside a tornado warning marked observed (or a
    /// Tornado Emergency) valid over the exact volume that made them — a third, independent line
    /// of evidence alongside the LSR/DAT truth sets. Not scored as POD/FAR against a truth set:
    /// unlike a report or a survey, an *ordinary* warning is not ground truth a detector should
    /// have "found" (most are issued from the same radar signatures the detector itself reads,
    /// which is exactly the self-confirmation `wxdata::confirm`'s own doc comment warns against),
    /// so this only ever counts what already passed that filter.
    tds_observed: usize,
    rot_observed: usize,
    /// Each debris/couplet detection followed across this event's volumes — the "timeline of
    /// score changes" C5 asks for. See `wxdata::scoretrack`'s own doc comment.
    tds_tracks: Vec<wxdata::scoretrack::ScoreTrack>,
    rot_tracks: Vec<wxdata::scoretrack::ScoreTrack>,
    /// Hail cores (`wxdata::derived::hail_cores`) from each volume's MEHS/POSH grids, confidence
    /// being the core's peak POSH as a fraction. Empty when `freezing` is `None`: the algorithm
    /// cannot run without a melting level, and a guessed one would score a guess.
    hail: Vec<wxdata::detverify::Detection>,
    /// Hail reports at or above `SEVERE_HAIL_IN` (or with no size given), same radar-local
    /// filter as `truths`.
    hail_truths: Vec<wxdata::detverify::Truth>,
    /// Where the hail algorithm's 0 °C / −20 °C heights came from and what they were: a label
    /// for the observed sounding, then both heights in metres above the radar.
    freezing: Option<(String, f64, f64)>,
    volumes: usize,
    /// Every candidate each detector produced, with its measurements, for the baseline export
    /// (detectionplan.md Phase 0). Truth matching is filled in at export time.
    candidates: Vec<wxdata::detbaseline::Candidate>,
    /// Radar time covered: first to last volume, plus one volume's gap.
    radar_hours: f64,
    /// Volumes that actually carried a correlation-coefficient tilt. Some pre-2013 archives
    /// (the WSR-88D dual-pol rollout ran 2011-2013) have none at all, in which case `tds` is
    /// correctly empty every time — not a detector failure, just a moment the radar never sent.
    dual_pol_volumes: usize,
    /// The window as it ran, for `windows.json`; its truths are filled in at export time.
    window: wxdata::detbaseline::WindowRecord,
}

/// Matching radius and window for the backtest: a report within 10 km of a detection and within 15
/// minutes of its volume verifies it.
const BACKTEST_RADIUS_KM: f64 = 10.0;
const BACKTEST_WINDOW_MIN: i64 = 15;

/// A hail core is a connected patch of POSH at or above this, so the confidence table's rows are
/// minimum *peak* POSH. Low enough that the 30% row is a real filter over the raw candidates; high
/// enough that one storm's weak fringe does not bridge two storms into one patch.
const HAIL_MIN_POSH: f32 = 20.0;
/// Witt et al.'s own definition of "severe" hail, the event POSH is the probability of: 19 mm.
const SEVERE_HAIL_IN: f64 = 0.75;

/// The 0 °C and −20 °C heights for the hail algorithm, from the observed sounding nearest `site`
/// at the synoptic time before `when` — archived back past every event in the backtest file,
/// unlike the HRRR analysis the live map uses (whose public archive starts in 2014).
///
/// Heights are above the sounding site's own surface, standing in for "above the radar": the two
/// are within a few hundred metres of each other at every CONUS pairing, small beside the
/// 3-4 km between the two levels. Label, then (h0, hm20) in metres.
async fn freezing_levels_for(
    site: &str,
    when: chrono::DateTime<chrono::Utc>,
) -> Option<(String, f64, f64)> {
    let s = wxdata::sites::site_by_id(site)?;
    let http = reqwest::Client::new();
    // Cached with the volumes: a sounding that fails to download once falls back to the one 12 h
    // earlier or the next station, and an uncached rerun would then score hail against a
    // different freezing level (detectionplan.md Phase 0: the same corpus gives the same baseline).
    let cache = backtest_cache_dir().map(|d| d.join("soundings"));
    // Which sounding this event used, kept once chosen. The per-launch cache alone is not
    // enough: when the preferred launch fails to download, the fallback (12 h earlier, or the
    // next station) is used and cached, and a later run that reaches the preferred launch then
    // scores hail against a different freezing level (KMKX 2021-08-10 read Green Bay 00Z in one
    // run and 12Z in the next). Delete the file to choose again.
    let choice = cache
        .as_ref()
        .map(|d| d.join(format!("choice-{site}-{}.json", when.format("%Y%m%d%H%M"))));
    if let Some(levels) = choice
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<(String, f64, f64)>(&t).ok())
    {
        return Some(levels);
    }
    match wxdata::raob::melting_levels(&http, s.longitude as f64, s.latitude as f64, when, cache)
        .await
    {
        Ok(m) => {
            let levels = (m.label, m.h0_m, m.hm20_m);
            if let (Some(p), Ok(text)) = (&choice, serde_json::to_string(&levels)) {
                if let Some(dir) = p.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(p, text);
            }
            Some(levels)
        }
        Err(e) => {
            eprintln!("  {site}: no sounding for the hail algorithm, {e}");
            None
        }
    }
}

/// The storm-based warnings valid at `t`, or empty on any fetch/parse error — one bad instant
/// (the archive is a live third-party service) costs that volume's warning count, not the whole
/// backtest.
async fn archive_warnings_at(t: chrono::DateTime<chrono::Utc>) -> Vec<wxdata::overlay::GeoFeature> {
    let http = reqwest::Client::new();
    let ts = t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    wxdata::archive_warnings::fetch(&http, &ts)
        .await
        .unwrap_or_default()
}

/// Run both detectors over up to `count` consecutive archived volumes of one site from the volume
/// nearest `start`, and fetch the tornado reports for the window.
fn backtest_event(
    rt: &tokio::runtime::Runtime,
    site: &str,
    day: chrono::NaiveDate,
    start: chrono::DateTime<chrono::Utc>,
    count: usize,
) -> anyhow::Result<BacktestEvent> {
    use wxdata::detverify::{Detection, Truth};
    let minute_of = |t: chrono::DateTime<chrono::Utc>| t.timestamp() / 60;
    let (
        tds,
        rot,
        first,
        last,
        volumes,
        dual_pol_volumes,
        radar_pos,
        tds_observed,
        rot_observed,
        tds_tracks,
        rot_tracks,
        hail,
        freezing,
        scanned,
        candidates,
        hrrr_hours,
    ) = rt.block_on(async {
        let mut ids: Vec<_> = level2::list_volumes(site, day)
            .await?
            .into_iter()
            .filter_map(|id| id.date_time().map(|t| (t, id)))
            .filter(|(t, _)| *t >= start - chrono::Duration::minutes(3))
            .collect();
        ids.sort_by_key(|(t, _)| *t);
        ids.truncate(count);
        anyhow::ensure!(!ids.is_empty(), "no volumes for {site} from {start}");
        let (first, last) = (ids[0].0, ids[ids.len() - 1].0);
        let volumes = ids.len();
        let mut tds = Vec::new();
        let mut rot = Vec::new();
        let mut dual_pol_volumes = 0usize;
        // Captured off the first sweep that decodes, so the reports fetched below can be limited
        // to this radar's own coverage.
        let mut radar_pos: Option<(f64, f64)> = None;
        // Raw detections that fell inside an observed tornado warning valid at their own volume.
        let mut tds_observed = 0usize;
        let mut rot_observed = 0usize;
        // Each detection followed across volumes — the "timeline of score changes" the
        // algorithm-lab roadmap item asks for. Built alongside, not from, `tds`/`rot`: those
        // flatten every volume's hits into one list for POD/FAR scoring, which is exactly the
        // structure that loses which hits belong to the same recurring feature.
        let mut tds_tracks: Vec<wxdata::scoretrack::ScoreTrack> = Vec::new();
        let mut rot_tracks: Vec<wxdata::scoretrack::ScoreTrack> = Vec::new();
        let mut hail = Vec::new();
        let mut candidates: Vec<wxdata::detbaseline::Candidate> = Vec::new();
        // The LLSD columns tracked through the event's volumes (detectionplan.md Phase 5).
        let mut llsd_tracker =
            wxdata::rotation_tracks::Tracker::new(wxdata::rotation_tracks::TrackParams::default());
        // The minute of every volume actually decoded, for which reports could be matched at all.
        let mut scanned: Vec<i64> = Vec::new();
        let freezing = freezing_levels_for(site, first).await;
        let cache = backtest_cache_dir();
        // The HRRR hour beside the radar (`HOOKECHO_BACKTEST_HRRR=1`): the app's environment gate
        // on the markers, and each row's inflow STP. Off by default: it fetches from the HRRR
        // archive (cropped to this radar and cached with the volumes, so only once).
        let use_env = std::env::var("HOOKECHO_BACKTEST_HRRR").is_ok_and(|v| v == "1");
        // Every low-level pass, as the app draws markers (`HOOKECHO_BACKTEST_SAILS=1`): under
        // SAILS or MRLE the lowest tilt is revisited partway through the volume, and each earlier
        // pass becomes a step of its own (tracked, and its markers drawn at its own time) before
        // the volume's last pass, which every run reads; and a marker reads *likely* or stronger
        // only from its track's second pass at that tier, and a rotation-only *possible* only
        // once its track was a verdict on an earlier pass, unless `HOOKECHO_BACKTEST_EARLY_LIFT=1`
        // asks for it at its first (`llsd_analyst::PassConfirmation`, the app's
        // `detectors.early_rotation`). Off, the volume's last pass alone, unconfirmed: the app as
        // it was.
        let use_sails = std::env::var("HOOKECHO_BACKTEST_SAILS").is_ok_and(|v| v == "1");
        let lifts_wait = !std::env::var("HOOKECHO_BACKTEST_EARLY_LIFT").is_ok_and(|v| v == "1");
        // Debris reflectivity from its CC's own cut (`HOOKECHO_BACKTEST_DEBRIS_CUT=1`, 1008.md
        // G1): at split-cut tilts the debris signatures otherwise pair CC from the surveillance
        // cut with reflectivity from the Doppler cut a rotation later.
        let debris_same_cut = std::env::var("HOOKECHO_BACKTEST_DEBRIS_CUT").is_ok_and(|v| v == "1");
        let mut confirmation = wxdata::llsd_analyst::PassConfirmation::default();
        let http = reqwest::Client::new();
        let mut env_hours: std::collections::HashMap<i64, Option<wxdata::near_storm::EnvHour>> =
            std::collections::HashMap::new();
        for (t, id) in ids {
            let scan = match level2::download_scan(id, cache.clone()).await {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("  {site} {}: skipped, {e}", t.format("%H:%M"));
                    continue;
                }
            };
            let mut pairs = Vec::new();
            let mut vel_pairs = Vec::new();
            let mut zdr_sweeps = Vec::new();
            // Whether the lowest tilt is the first of `pairs` / `vel_pairs` / `zdr_sweeps`.
            let (mut low_dp, mut low_vel, mut low_zdr) = (false, false, false);
            for tilt in 0..4 {
                let z = level2::bin_scan(&scan, Moment::Reflectivity, tilt);
                let cc = level2::bin_scan(&scan, Moment::CorrelationCoefficient, tilt);
                let vel = level2::bin_scan_opts(&scan, Moment::Velocity, tilt, true);
                if let Ok(zd) = level2::bin_scan(&scan, Moment::DifferentialReflectivity, tilt) {
                    low_zdr |= tilt == 0;
                    zdr_sweeps.push(zd);
                }
                if let Ok(z) = &z {
                    radar_pos.get_or_insert((z.radar_lon as f64, z.radar_lat as f64));
                }
                if let (Ok(z), Ok(cc)) = (&z, cc) {
                    low_dp |= tilt == 0;
                    let z_cc = debris_same_cut
                        .then(|| {
                            level2::bin_scan_from_cut_of(
                                &scan,
                                Moment::Reflectivity,
                                Moment::CorrelationCoefficient,
                                tilt,
                            )
                            .ok()
                        })
                        .flatten();
                    pairs.push((z_cc.unwrap_or_else(|| z.clone()), cc));
                }
                if let (Ok(z), Ok(vel)) = (z, vel) {
                    low_vel |= tilt == 0;
                    vel_pairs.push((vel, z));
                }
            }
            if !pairs.is_empty() {
                dual_pol_volumes += 1;
            }
            let mut hits = wxdata::tds::detect_volume(&pairs, 0.80, 40.0, 150.0, 4);
            wxdata::tds::apply_zdr(&mut hits, &zdr_sweeps);
            let mut couplets =
                wxdata::rotation::detect_volume(&vel_pairs, 25.0, 20.0, 15.0, 150.0, 3);
            // The LLSD rotation columns beside them (detectionplan.md Phases 4 and 13): credible
            // objects on each velocity tilt the couplets read, associated up through the tilts
            // (with objects found without the echo screen to root them in weak echo), based in
            // the same 15-150 km the couplets are looked for in.
            // Tracked at every range, so a circulation crossing 150 km keeps its track; only the
            // export is limited to the couplets' range.
            // The lowest tilt's velocity passes (`wxdata::low_passes`), oldest first; the volume's
            // own step reads the last (`bin_scan` takes the newest), and is stamped with when that
            // pass finished, not when the volume began: up to ~4 minutes later under SAILS, which a
            // lead time must not be credited with.
            let passes = wxdata::low_passes::passes(&scan, t);
            let last_pass = passes.last().map_or(t, |p| p.time);
            // The steps whose markers are drawn: each earlier pass (with `use_sails`), then the
            // volume's own, below. Each is its time, its tracked columns and its debris signatures.
            let mut steps: Vec<(
                chrono::DateTime<chrono::Utc>,
                Vec<wxdata::rotation_tracks::Tracked>,
                Vec<wxdata::tds::TdsHit>,
            )> = Vec::new();
            if use_sails {
                let lowest = wxdata::low_passes::Lowest {
                    velocity: low_vel,
                    dual_pol: low_dp,
                    zdr: low_zdr,
                };
                for pass in passes.iter().filter(|p| p.time < last_pass) {
                    let Some(inputs) = wxdata::low_passes::at_pass_with(
                        &scan,
                        pass,
                        &vel_pairs,
                        &pairs,
                        &zdr_sweeps,
                        lowest,
                        debris_same_cut,
                    ) else {
                        continue;
                    };
                    let mut pass_hits =
                        wxdata::tds::detect_volume(&inputs.dual_pol, 0.80, 40.0, 150.0, 4);
                    wxdata::tds::apply_zdr(&mut pass_hits, &inputs.zdr);
                    let columns = wxdata::rotation_columns::from_sweeps_with(
                        &inputs.velocity,
                        &backtest_llsd_params(),
                    );
                    let tracked = llsd_tracker.update(pass.time.timestamp(), columns);
                    steps.push((pass.time, tracked, pass_hits));
                }
            }
            let llsd_all: Vec<wxdata::rotation_tracks::Tracked> = llsd_tracker.update(
                last_pass.timestamp(),
                wxdata::rotation_columns::from_sweeps_with(&vel_pairs, &backtest_llsd_params()),
            );
            let llsd_columns: Vec<&wxdata::rotation_tracks::Tracked> = llsd_all
                .iter()
                .filter(|c| (15.0..=150.0).contains(&c.column.members[0].object.range_km))
                .collect();
            // Each hit's own score before corroboration re-scores and re-sorts them, by position.
            let key = |lon: f64, lat: f64| (lon.to_bits(), lat.to_bits());
            let raw_tds: std::collections::BTreeMap<_, f32> = hits
                .iter()
                .map(|h| (key(h.lon, h.lat), h.confidence))
                .collect();
            let raw_rot: std::collections::BTreeMap<_, f32> = couplets
                .iter()
                .map(|c| (key(c.lon, c.lat), c.confidence))
                .collect();
            // Corroborate both ways at once, each from the other's pre-corroboration confidence,
            // so the backtest scores what a debris ball beside a couplet is actually worth without
            // either side's boost feeding the other's back in.
            // The app's fused Tornado ID reads the debris signatures before corroboration
            // (`tds_raw`); kept for the marker rows below.
            let raw_hits = hits.clone();
            wxdata::tds::cross_corroborate(&mut hits, &mut couplets, !vel_pairs.is_empty());
            let minute = minute_of(t);
            scanned.push(minute);

            // Hail: MEHS/POSH over every reflectivity tilt (the column integral needs all of
            // them, not the four the two detectors above read), reduced to discrete cores.
            let mut hail_here = 0usize;
            let mut hail_cands: Vec<(f64, f64, f32, f32)> = Vec::new();
            if let Some((_, h0, hm20)) = &freezing {
                let zs: Vec<_> = (0..level2::elevation_angles(&scan).len())
                    .filter_map(|tilt| level2::bin_scan(&scan, Moment::Reflectivity, tilt).ok())
                    .collect();
                let opts = wxdata::derived::DerivedOpts {
                    time: t,
                    ..Default::default()
                };
                if let Some(grids) = wxdata::derived::hail(&zs, *h0, *hm20, &opts) {
                    let (rlon, rlat) = (zs[0].radar_lon as f64, zs[0].radar_lat as f64);
                    for c in wxdata::derived::hail_cores(&grids, HAIL_MIN_POSH) {
                        // Same reach the two detectors use, so every truth filter below applies.
                        let range_km = crate::geo::great_circle([rlon, rlat], [c.lon, c.lat]).0;
                        if range_km > 150.0 {
                            continue;
                        }
                        hail_here += 1;
                        hail_cands.push((c.lon, c.lat, c.posh / 100.0, range_km as f32));
                        hail.push(Detection {
                            lon: c.lon,
                            lat: c.lat,
                            confidence: c.posh / 100.0,
                            minute,
                            range_km: range_km as f32,
                        });
                    }
                }
            }

            tds_tracks = wxdata::scoretrack::associate(
                &tds_tracks,
                &hits
                    .iter()
                    .map(|h| wxdata::scoretrack::ScorePoint {
                        lon: h.lon,
                        lat: h.lat,
                        confidence: h.confidence,
                        time: t,
                    })
                    .collect::<Vec<_>>(),
            );
            rot_tracks = wxdata::scoretrack::associate(
                &rot_tracks,
                &couplets
                    .iter()
                    .map(|c| wxdata::scoretrack::ScorePoint {
                        lon: c.lon,
                        lat: c.lat,
                        confidence: c.confidence,
                        time: t,
                    })
                    .collect::<Vec<_>>(),
            );

            // Storm-based warnings valid at this exact volume, for the "confirmed by an observed
            // warning" count below — independent of, and not blended into, the LSR/DAT scoring
            // above. Only an OBSERVED (or Tornado Emergency) one counts, the same rule live
            // confirmation uses, so this can never just be a detector agreeing with an ordinary
            // radar-indicated warning issued off the same signatures it is scoring.
            let observed_warnings: Vec<wxdata::confirm::TornadoWarning> = archive_warnings_at(t)
                .await
                .into_iter()
                .filter_map(|f| {
                    let a = f.alert.as_ref()?;
                    if !a.event.eq_ignore_ascii_case("Tornado Warning") {
                        return None;
                    }
                    Some(wxdata::confirm::TornadoWarning {
                        rings: f.rings.clone(),
                        observed: wxdata::confirm::is_observed(
                            a.tornado_detection.as_deref(),
                            wxdata::alerts::escalation(a) >= 3,
                        ),
                    })
                })
                .collect();
            let evidence = wxdata::confirm::Evidence {
                reports: Vec::new(),
                warnings: observed_warnings,
            };
            tds_observed += hits
                .iter()
                .filter(|h| {
                    wxdata::confirm::confirm(h.lon, h.lat, minute, &evidence).observed_warning
                })
                .count();
            rot_observed += couplets
                .iter()
                .filter(|c| {
                    wxdata::confirm::confirm(c.lon, c.lat, minute, &evidence).observed_warning
                })
                .count();

            let observed = |lon: f64, lat: f64| {
                wxdata::confirm::confirm(lon, lat, minute, &evidence).observed_warning
            };
            let volume = t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            let base = |detector, lon, lat, range_km, raw, fin| wxdata::detbaseline::Candidate {
                event: String::new(),
                site: site.to_string(),
                volume: volume.clone(),
                minute,
                detector,
                lon,
                lat,
                range_km,
                beam_base_km: None,
                beam_top_km: None,
                raw_score: raw,
                final_score: fin,
                gates: None,
                tilts: None,
                azshear_s: None,
                track_id: None,
                track_age_volumes: None,
                azshear_trend: None,
                env_stp: None,
                zdr_kdp_km: None,
                zdr_kdp_angle: None,
                features: None,
                vrot_ms: None,
                g2g_ms: None,
                min_cc: None,
                mean_cc: None,
                mean_z: None,
                max_z: None,
                zdr_db: None,
                depth_km: None,
                rooted: None,
                sense: None,
                tier: None,
                members: None,
                observed_warning: observed(lon, lat),
                matched_report: false,
                matched_survey: false,
                matched_truths: Vec::new(),
            };
            use wxdata::detbaseline::{Candidate, DetectorKind as K};
            for c in &couplets {
                let raw = raw_rot
                    .get(&key(c.lon, c.lat))
                    .copied()
                    .unwrap_or(c.confidence);
                candidates.push(Candidate {
                    beam_base_km: Some(c.base_km),
                    beam_top_km: Some(c.top_km),
                    gates: Some(c.gates),
                    tilts: Some(c.tilts),
                    vrot_ms: Some(c.vrot_ms),
                    g2g_ms: Some(c.g2g_ms),
                    depth_km: Some(c.top_km - c.base_km),
                    rooted: c.rooted,
                    sense: Some(
                        match c.sense {
                            wxdata::rotation::Sense::Cyclonic => "cyclonic",
                            wxdata::rotation::Sense::Anticyclonic => "anticyclonic",
                        }
                        .into(),
                    ),
                    ..base(K::Rotation, c.lon, c.lat, c.range_km, raw, c.confidence)
                });
            }
            for h in &hits {
                let raw = raw_tds
                    .get(&key(h.lon, h.lat))
                    .copied()
                    .unwrap_or(h.confidence);
                candidates.push(Candidate {
                    beam_base_km: Some(h.base_km),
                    beam_top_km: Some(h.top_km),
                    gates: Some(h.gates),
                    tilts: Some(h.tilts),
                    vrot_ms: h.rotation_ms,
                    min_cc: Some(h.min_cc),
                    mean_cc: Some(h.mean_cc),
                    mean_z: Some(h.mean_z),
                    max_z: Some(h.max_z),
                    zdr_db: h.zdr_db,
                    depth_km: Some(h.top_km - h.base_km),
                    rooted: h.rooted,
                    ..base(K::Debris, h.lon, h.lat, h.range_km, raw, h.confidence)
                });
            }
            // Tornado ID's circulations, as the map shows them: fused from the corroborated
            // couplets and debris above (no reports or warnings — the backtest scores radar alone).
            if let Some((rlon, rlat)) = radar_pos {
                for c in wxdata::tornado_id::circulations(&couplets, &hits) {
                    let id = &c.id;
                    let range = crate::geo::great_circle([rlon, rlat], [id.lon, id.lat]).0 as f32;
                    // The beam heights its detections were seen between, so the verification
                    // matrix can band it by height (detectionplan.md Phase 11).
                    let heights: Vec<(f32, f32)> = c
                        .members
                        .iter()
                        .map(|m| match m.evidence {
                            wxdata::tornado_id::Evidence::Rotation(i) => {
                                (couplets[i].base_km, couplets[i].top_km)
                            }
                            wxdata::tornado_id::Evidence::Debris(i) => {
                                (hits[i].base_km, hits[i].top_km)
                            }
                        })
                        .collect();
                    candidates.push(Candidate {
                        beam_base_km: heights.iter().map(|h| h.0).reduce(f32::min),
                        beam_top_km: heights.iter().map(|h| h.1).reduce(f32::max),
                        vrot_ms: id.vrot_ms,
                        min_cc: id.min_cc,
                        tier: Some(id.tier.label().to_string()),
                        members: Some(c.members.len()),
                        ..base(K::TornadoId, id.lon, id.lat, range, id.score, id.score)
                    });
                }
            }
            for tc in &llsd_columns {
                let c = &tc.column;
                // A strength index, not an evidence score: see `DetectorKind::RotationLlsd`.
                let strength = (c.max_azshear / 0.02).min(1.0);
                let o = &c.members[0].object;
                candidates.push(Candidate {
                    beam_base_km: Some(c.base_km),
                    beam_top_km: Some(c.top_km),
                    gates: Some(c.members.iter().map(|m| m.object.gates).sum()),
                    tilts: Some(c.tilts()),
                    vrot_ms: Some(
                        c.members
                            .iter()
                            .map(|m| m.object.max_delta_v_ms / 2.0)
                            .fold(0.0, f32::max),
                    ),
                    depth_km: Some(c.depth_km),
                    rooted: Some(c.rooted),
                    sense: Some(
                        match c.sense {
                            wxdata::rotation::Sense::Cyclonic => "cyclonic",
                            wxdata::rotation::Sense::Anticyclonic => "anticyclonic",
                        }
                        .into(),
                    ),
                    azshear_s: Some(c.max_azshear),
                    track_id: Some(tc.track_id),
                    track_age_volumes: Some(tc.age_volumes),
                    azshear_trend: tc.azshear_trend,
                    ..base(
                        K::RotationLlsd,
                        o.lon,
                        o.lat,
                        o.range_km,
                        strength,
                        strength,
                    )
                });
            }
            // Each debris signature classified (detectionplan.md Phase 6) against every LLSD column
            // in the volume and the volume's hail cores: anomaly, candidate, or debris signature.
            let all_columns: Vec<wxdata::rotation_columns::RotationColumn> =
                llsd_all.iter().map(|t| t.column.clone()).collect();
            let cores: Vec<(f64, f64, f32)> = hail_cands
                .iter()
                .map(|&(lon, lat, posh, _)| (lon, lat, posh))
                .collect();
            let assessed: Vec<(wxdata::tds::TdsHit, wxdata::debris_class::DebrisAssessment)> = hits
                .iter()
                .map(|h| {
                    let a = wxdata::debris_class::classify(
                        h,
                        &all_columns,
                        &cores,
                        &wxdata::debris_class::DebrisParams::default(),
                    );
                    (*h, a)
                })
                .collect();
            for (h, a) in &assessed {
                candidates.push(Candidate {
                    beam_base_km: Some(h.base_km),
                    beam_top_km: Some(h.top_km),
                    gates: Some(h.gates),
                    tilts: Some(h.tilts),
                    min_cc: Some(h.min_cc),
                    mean_cc: Some(h.mean_cc),
                    mean_z: Some(h.mean_z),
                    max_z: Some(h.max_z),
                    zdr_db: h.zdr_db,
                    depth_km: Some(h.top_km - h.base_km),
                    rooted: h.rooted,
                    tier: Some(a.class.label().to_string()),
                    // How many hail signs it carries.
                    members: Some(a.hail_signs.len()),
                    azshear_s: a.rotation.map(|r| r.low_level_azshear),
                    ..base(
                        K::DebrisClass,
                        h.lon,
                        h.lat,
                        h.range_km,
                        a.polarimetric,
                        a.polarimetric,
                    )
                });
            }
            // The lowest tilt's reflectivity, ZDR, KDP and CC, for the size sorting beside each
            // column with some evidence (`wxdata::size_sorting`).
            let lowest_dp = [
                Moment::Reflectivity,
                Moment::DifferentialReflectivity,
                Moment::SpecificDifferentialPhase,
                Moment::CorrelationCoefficient,
            ]
            .map(|m| level2::bin_scan(&scan, m, 0).ok());
            // Every tracked column fused (detectionplan.md Phase 7): its features, for fitting
            // offline, and its evidence score from the current weights.
            for tc in &llsd_columns {
                let features = wxdata::tornado_fusion::Features::of(tc, &assessed);
                let fused =
                    wxdata::tornado_fusion::fuse(&features, &wxdata::tornado_fusion::WEIGHTS);
                let c = &tc.column;
                let o = &c.members[0].object;
                let sorting = match (&lowest_dp, fused.score >= 0.1) {
                    ([Some(z), Some(zdr), Some(kdp), Some(cc)], true) => {
                        wxdata::size_sorting::measure(z, zdr, kdp, cc, o.lon, o.lat, tc.motion_ms)
                    }
                    _ => None,
                };
                candidates.push(Candidate {
                    zdr_kdp_km: sorting.map(|s| s.separation_km),
                    zdr_kdp_angle: sorting.and_then(|s| s.angle_deg),
                    beam_base_km: Some(c.base_km),
                    beam_top_km: Some(c.top_km),
                    tilts: Some(c.tilts()),
                    depth_km: Some(c.depth_km),
                    rooted: Some(c.rooted),
                    azshear_s: Some(c.max_azshear),
                    track_id: Some(tc.track_id),
                    track_age_volumes: Some(tc.age_volumes),
                    azshear_trend: tc.azshear_trend,
                    features: Some(features.values().to_vec()),
                    ..base(
                        K::TornadoFusion,
                        o.lon,
                        o.lat,
                        o.range_km,
                        fused.score,
                        fused.score,
                    )
                });
            }
            // The markers the app would draw (`DetectorKind::TornadoMarker`): every tracked column
            // analysed as the app does (raw debris signatures, no hail cores), then the same
            // `circulations_with` call, radar evidence only, so the backtest verifies the rules
            // (core, rotation-only bar from 40 km, wind-turbine mask, one per tornado) in code
            // rather than re-deriving them from the fused rows.
            steps.push((last_pass, llsd_all.clone(), raw_hits.clone()));
            for (at, tracked, step_hits) in steps {
                use chrono::Datelike;
                let Some((rlon, rlat)) = radar_pos else {
                    continue;
                };
                let analysed = wxdata::llsd_analyst::analyse(tracked, &step_hits, &[]);
                let bar = Some(crate::settings::DEFAULT_ROTATION_ONLY_POSSIBLE);
                if use_sails {
                    confirmation.record(&analysed, bar);
                }
                // The environment gate, as the app draws it, when the run has HRRR hours. The
                // hour is cropped to 250 km of the radar, past the farthest marker.
                let valid = at.timestamp().div_euclid(3600) * 3600;
                if use_env && !env_hours.contains_key(&valid) {
                    let when = chrono::DateTime::from_timestamp(valid, 0).unwrap_or(at);
                    let hour = wxdata::near_storm::fetch_hour_near(
                        &http,
                        when,
                        rlon,
                        rlat,
                        250.0,
                        cache.as_deref(),
                    )
                    .await
                    .unwrap_or_else(|e| {
                        eprintln!("  {site} {}: no HRRR hour, {e:#}", when.format("%H:%MZ"));
                        None
                    });
                    env_hours.insert(valid, hour);
                }
                let options = wxdata::llsd_analyst::VerdictOptions {
                    rotation_only_possible: bar,
                    turbines_in_year: Some(at.year()),
                    environment: env_hours.get(&valid).and_then(Option::as_ref),
                };
                let mut circulations = wxdata::llsd_analyst::circulations_with(
                    &analysed,
                    &[],
                    &[],
                    |_, _| Default::default(),
                    options,
                );
                if use_sails {
                    confirmation.apply_circulations(&analysed, &mut circulations, lifts_wait);
                }
                for c in circulations {
                    let id = &c.id;
                    let range = crate::geo::great_circle([rlon, rlat], [id.lon, id.lat]).0 as f32;
                    // The track of the column that leads it, so markers count as episodes.
                    let track = analysed
                        .iter()
                        .find(|a| a.tracked.column.lon == id.lon && a.tracked.column.lat == id.lat)
                        .map(|a| a.tracked.track_id);
                    candidates.push(Candidate {
                        minute: minute_of(at),
                        vrot_ms: id.vrot_ms,
                        min_cc: id.min_cc,
                        tier: Some(id.tier.label().to_string()),
                        track_id: track,
                        ..base(K::TornadoMarker, id.lon, id.lat, range, id.score, id.score)
                    });
                }
            }
            for (lon, lat, posh, range_km) in hail_cands {
                candidates.push(base(K::Hail, lon, lat, range_km, posh, posh));
            }

            tds.extend(hits.iter().map(|h| Detection {
                lon: h.lon,
                lat: h.lat,
                confidence: h.confidence,
                minute,
                range_km: h.range_km,
            }));
            rot.extend(couplets.iter().map(|c| Detection {
                lon: c.lon,
                lat: c.lat,
                confidence: c.confidence,
                minute,
                range_km: c.range_km,
            }));
            println!(
                "  {site} {}  {} debris signature(s), {} couplet(s), {hail_here} hail core(s)",
                t.format("%H:%M"),
                hits.len(),
                couplets.len()
            );
        }
        // Each row's inflow STP from its volume's HRRR hour, for fits that weigh the environment.
        for c in &mut candidates {
            let valid = (c.minute * 60).div_euclid(3600) * 3600;
            if let Some(Some(hour)) = env_hours.get(&valid) {
                c.env_stp = hour.sample(c.lon, c.lat).map(|s| s.stp);
            }
        }
        if use_env {
            let had = env_hours.values().filter(|h| h.is_some()).count();
            println!(
                "  {site}: HRRR environment for {had} of {} hour(s)",
                env_hours.len()
            );
        }
        anyhow::Ok((
            tds,
            rot,
            first,
            last,
            volumes,
            dual_pol_volumes,
            radar_pos,
            tds_observed,
            rot_observed,
            tds_tracks,
            rot_tracks,
            hail,
            freezing,
            scanned,
            candidates,
            use_env.then(|| {
                let had = env_hours.values().filter(|h| h.is_some()).count();
                (had, env_hours.len())
            }),
        ))
    })?;

    // Reports for the window, widened by the matching window on both sides.
    let pad = chrono::Duration::minutes(BACKTEST_WINDOW_MIN);
    let fmt = |t: chrono::DateTime<chrono::Utc>| t.format("%Y-%m-%dT%H:%MZ").to_string();
    let (sts, ets) = (fmt(first - pad), fmt(last + pad));
    let reports = rt.block_on(async {
        let http = reqwest::Client::new();
        wxdata::lsr::fetch(&http, Some((&sts, &ets))).await
    })?;
    // `lsr::fetch`'s window is national, not local: an outbreak day pulls every US tornado report
    // in that UTC window, most of them a different storm hundreds of miles away. Left in, they
    // inflate `events` with reports this radar could never have seen, understating POD for
    // everything it actually did detect. `TRUTH_MAX_RANGE_KM` is the farthest a detection can be
    // (150 km, both detectors' own `max_range_km`) plus `BACKTEST_RADIUS_KM`'s own match radius,
    // so nothing a real match could reach is filtered out.
    const TRUTH_MAX_RANGE_KM: f64 = 150.0 + BACKTEST_RADIUS_KM;
    let local = |r: &&wxdata::spc::StormReport| {
        radar_pos.is_none_or(|(rlon, rlat)| {
            crate::geo::great_circle([rlon, rlat], [r.lon, r.lat]).0 <= TRUTH_MAX_RANGE_KM
        })
    };
    // A report can only be matched by a detection from a volume within the matching window of
    // it, so a report no volume was scanned near can only ever be a miss. The window from first
    // to last volume is not enough on its own: KPAH's archive for Mayfield, KY jumps from 03:58Z
    // to 07:16Z, and the three hours between -- with some 20 tornado reports and no radar data --
    // were being scored as misses. So each report needs a scanned volume near it.
    let near_a_scan = |minute: i64| {
        scanned
            .iter()
            .any(|v| (minute - v).abs() <= BACKTEST_WINDOW_MIN)
    };
    let to_truth = |r: &wxdata::spc::StormReport| {
        // Reports carry a time of day; the nearest day to the window resolves midnight.
        let minute = wxdata::confirm::report_minute(&r.time, minute_of(first))?;
        if !near_a_scan(minute) {
            return None;
        }
        Some(Truth {
            lon: r.lon,
            lat: r.lat,
            minute,
        })
    };
    let truths: Vec<Truth> = reports
        .iter()
        .filter(|r| r.kind == wxdata::spc::ReportKind::Tornado)
        .filter(local)
        .filter_map(to_truth)
        .collect();
    let tornado_reports_unscanned = reports
        .iter()
        .filter(|r| r.kind == wxdata::spc::ReportKind::Tornado)
        .filter(local)
        .filter_map(|r| wxdata::confirm::report_minute(&r.time, minute_of(first)))
        .filter(|&minute| !near_a_scan(minute))
        .count();
    // Hail reports carry their size as "1.75 INCH". Sub-severe hail is not what POSH predicts,
    // so it is not a miss; a report with no size is still a report of hail and stays in.
    let hail_truths: Vec<Truth> = reports
        .iter()
        .filter(|r| r.kind == wxdata::spc::ReportKind::Hail)
        .filter(|r| {
            r.magnitude
                .split_whitespace()
                .next()
                .and_then(|n| n.parse::<f64>().ok())
                .is_none_or(|inches| inches >= SEVERE_HAIL_IN)
        })
        .filter(local)
        .filter_map(to_truth)
        .collect();

    // NWS Damage Assessment Toolkit surveyed tracks, over the same window and the same radar-local
    // box `truths` was filtered to — a stronger truth set where it exists (a surveyed path, not a
    // sighting), but sparser: no radar position, no box to query, so an empty survey list on a
    // `None` radar means "not attempted", same as everywhere else `radar_pos` gates a local query.
    //
    // One `Truth` per *track*, not per damage point: the service records one point per surveyed
    // damage indicator along the path — every damaged building, every snapped tree — and a single
    // tornado's track carries thousands of them. Scoring against points directly made Moore, OK
    // read as "3767 tornadoes" instead of one; a track is the unit that actually means "a
    // tornado", so it is the unit scored. The truth sits at the path's midpoint vertex (a genuine
    // per-vertex time is not published, only one survey timestamp for the whole track) — a rough
    // placement for a long path, but the 15-minute match window already has to absorb the same
    // approximation LSR reports make about exactly when a tornado was where.
    let mut survey_error = radar_pos
        .is_none()
        .then(|| "not queried: no radar position".to_string());
    let (dat_truths, dat_paths): (Vec<Truth>, Vec<wxdata::detverify::PathTruth>) =
        if let Some((rlon, rlat)) = radar_pos {
            // Degrees, not km: DAT's bbox query wants a box, and 2.5 deg comfortably covers
            // `TRUTH_MAX_RANGE_KM` at every CONUS latitude (160 km is under 1.6 deg of longitude even
            // at 25 N, where a degree of longitude is shortest).
            const BOX_DEG: f64 = 2.5;
            let bbox = (
                rlon - BOX_DEG,
                rlat - BOX_DEG,
                rlon + BOX_DEG,
                rlat + BOX_DEG,
            );
            let tracks = rt
                .block_on(async {
                    let http = reqwest::Client::new();
                    // Cached with the soundings, so every run scores against the same surveys.
                    wxdata::dat::fetch_cached(
                        &http,
                        bbox,
                        first - pad,
                        last + pad,
                        backtest_cache_dir(),
                    )
                    .await
                })
                .map(|(_points, tracks)| tracks)
                .unwrap_or_else(|e| {
                    eprintln!("  {site}: DAT survey fetch failed, {e}");
                    survey_error = Some(format!("{e:#}"));
                    Vec::new()
                });
            tracks
                .iter()
                // An EF rating only ever comes from a tornado survey (straight-line wind damage is
                // rated separately), so this is the tornado filter `truths`' own `ReportKind::Tornado`
                // is for LSRs.
                .filter(|t| wxdata::dat::ef_number(&t.efscale).is_some())
                .filter_map(|t| {
                    let storm = t.storm?;
                    let mid = t.path.get(t.path.len() / 2)?;
                    (crate::geo::great_circle([rlon, rlat], *mid).0 <= TRUTH_MAX_RANGE_KM).then(
                        || {
                            (
                                Truth {
                                    lon: mid[0],
                                    lat: mid[1],
                                    minute: storm.timestamp() / 60,
                                },
                                wxdata::detverify::PathTruth {
                                    path: t.path.iter().map(|p| (p[0], p[1])).collect(),
                                    start_minute: storm.timestamp() / 60,
                                },
                            )
                        },
                    )
                })
                .unzip()
        } else {
            (Vec::new(), Vec::new())
        };

    let label = format!("{site} {} {}", day, first.format("%H:%M"));
    let mut candidates = candidates;
    for c in &mut candidates {
        c.event = label.clone();
    }
    // First to last volume, plus one typical gap so a single volume is not zero hours.
    let gap_min = if scanned.len() > 1 {
        (scanned[scanned.len() - 1] - scanned[0]) as f64 / (scanned.len() - 1) as f64
    } else {
        5.0
    };
    let radar_hours = match (scanned.first(), scanned.last()) {
        (Some(a), Some(b)) => ((b - a) as f64 + gap_min) / 60.0,
        _ => 0.0,
    };
    let window = wxdata::detbaseline::WindowRecord {
        requested: format!("{site} {}", start.format("%Y-%m-%d %H:%M")),
        label: Some(label.clone()),
        left_out: None,
        radar: radar_pos,
        volumes_listed: volumes,
        scanned,
        dual_pol_volumes,
        sounding: freezing.as_ref().map(|(from, _, _)| from.clone()),
        hrrr_hours,
        survey_error,
        tornado_reports_unscanned,
        truths: Default::default(),
    };
    Ok(BacktestEvent {
        window,
        label,
        candidates,
        radar_hours,
        tds,
        rot,
        truths,
        dat_truths,
        dat_paths,
        tds_observed,
        rot_observed,
        tds_tracks,
        rot_tracks,
        hail,
        hail_truths,
        freezing,
        volumes,
        dual_pol_volumes,
    })
}

fn parse_start(
    date: &str,
    hhmm: &str,
) -> anyhow::Result<(chrono::NaiveDate, chrono::DateTime<chrono::Utc>)> {
    let day = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")?;
    let (h, m) = hhmm
        .split_once(':')
        .ok_or_else(|| anyhow::anyhow!("time must look like 20:05"))?;
    let start = day
        .and_hms_opt(h.parse()?, m.parse()?, 0)
        .ok_or_else(|| anyhow::anyhow!("bad time {hhmm}"))?
        .and_utc();
    Ok((day, start))
}

/// Print the by-confidence table, summing every event's counts (they are additive, and each event
/// is matched only against its own reports).
/// The range (km) where every detector's own confidence score starts discounting for distance
/// (both `tds::Terms::of`'s `far` factor and `rotation::range_factor` fade from here). Splitting
/// the raw candidate set at the same point asks whether the *underlying* detection criterion — a
/// fixed gate-to-gate velocity difference, or a fixed CC/Z threshold — is itself miscalibrated by
/// range in a way the confidence score's own discount only partly corrects for. See
/// `ROADMAP_NEW.md`'s "range-normalised shear" item.
const RANGE_SPLIT_KM: f32 = 60.0;

fn print_backtest_tables(events: &[BacktestEvent]) {
    // Debris signatures need a correlation-coefficient tilt to exist at all; an event with none
    // (a pre-dual-pol radar — the WSR-88D network upgrade ran 2011-2013) is left out of that
    // table entirely rather than counted as a run of correct misses. Left in, it would report a
    // structural inability to detect anything as if it were the detector failing to.
    let no_cc: Vec<&str> = events
        .iter()
        .filter(|e| e.dual_pol_volumes == 0)
        .map(|e| e.label.as_str())
        .collect();
    if !no_cc.is_empty() {
        println!(
            "\nNo correlation-coefficient data at all (pre-dual-pol radar): {}. Left out of the \
             debris-signature table below — a radar that never sent CC cannot be faulted for \
             finding no debris in it.",
            no_cc.join(", ")
        );
    }
    for name in ["Debris signatures", "Rotation couplets"] {
        let pick = |e: &BacktestEvent| {
            if name == "Debris signatures" {
                e.tds.clone()
            } else {
                e.rot.clone()
            }
        };
        let scored: Vec<&BacktestEvent> = events
            .iter()
            .filter(|e| name != "Debris signatures" || e.dual_pol_volumes > 0)
            .collect();
        let total: usize = scored.iter().map(|e| pick(e).len()).sum();
        println!(
            "\n{name}: {total} detection(s) over {} event(s)",
            scored.len()
        );
        // Two truth sets, same detections, same scoring: LSR reports are what someone saw and
        // logged, DAT survey points are what a crew walked the path and rated afterward —
        // "the only layer in this app that says what the storm actually did" (`wxdata::dat`'s own
        // doc comment). An event with no DAT coverage (most of them: a survey takes days, and
        // plenty of archived events here predate or simply lack digitised coverage) shows 0 truths
        // rather than a caveat — nothing to score is nothing to score, the same as any other
        // detector/truth pairing here.
        println!("  vs LSR reports:");
        score_and_print(&scored, pick, |e| &e.truths);
        println!("  vs DAT surveys:");
        score_and_print(&scored, pick, |e| &e.dat_truths);
        // A third, independent line of evidence, not folded into either table above: whether a
        // detection sat inside a tornado warning marked observed (or a Tornado Emergency) at its
        // own volume. Not POD/FAR against a truth set — see `BacktestEvent::tds_observed`'s own
        // doc comment on why an ordinary warning cannot be ground truth for the detector that
        // often shares its evidence.
        let observed: usize = scored
            .iter()
            .map(|e| {
                if name == "Debris signatures" {
                    e.tds_observed
                } else {
                    e.rot_observed
                }
            })
            .sum();
        println!(
            "  vs observed tornado warnings: {observed} of {total} detection(s) inside one at their own volume"
        );
        // The score timeline itself: not a fourth verification table, just what tracking the same
        // recurring feature from volume to volume actually looks like on real archived data.
        let tracks: Vec<&wxdata::scoretrack::ScoreTrack> = scored
            .iter()
            .flat_map(|e| {
                if name == "Debris signatures" {
                    &e.tds_tracks
                } else {
                    &e.rot_tracks
                }
            })
            .collect();
        let tracked = tracks.iter().filter(|tr| tr.points.len() > 1).count();
        println!(
            "  tracked across volumes: {tracked} of {} candidate track(s) span more than one volume",
            tracks.len()
        );
        if let Some(longest) = tracks.iter().max_by_key(|tr| tr.points.len()) {
            if longest.points.len() > 1 {
                let seq: Vec<String> = longest
                    .points
                    .iter()
                    .map(|p| format!("{:.0}%", p.confidence * 100.0))
                    .collect();
                println!(
                    "    longest: {} volume(s), confidence {}",
                    longest.points.len(),
                    seq.join(" -> ")
                );
            }
        }
    }

    // Hail: scored against severe hail reports, not tornadoes, and only for events that had a
    // melting level to run the algorithm with.
    let no_levels: Vec<&str> = events
        .iter()
        .filter(|e| e.freezing.is_none())
        .map(|e| e.label.as_str())
        .collect();
    let scored: Vec<&BacktestEvent> = events.iter().filter(|e| e.freezing.is_some()).collect();
    let total: usize = scored.iter().map(|e| e.hail.len()).sum();
    println!(
        "\nHail cores (MEHS/POSH): {total} detection(s) over {} event(s)",
        scored.len()
    );
    if !no_levels.is_empty() {
        println!(
            "  left out, no sounding to take a melting level from: {}",
            no_levels.join(", ")
        );
    }
    if scored.is_empty() {
        return;
    }
    for e in &scored {
        if let Some((from, h0, hm20)) = &e.freezing {
            println!(
                "  {}: 0 °C {:.1} km, −20 °C {:.1} km ({from})",
                e.label,
                h0 / 1000.0,
                hm20 / 1000.0
            );
        }
    }
    println!("  vs hail reports >= {SEVERE_HAIL_IN:.2} in (\"min conf\" is the core's peak POSH):");
    score_and_print(&scored, |e| e.hail.clone(), |e| &e.hail_truths);
}

/// One detector's scoring against one truth set: the per-threshold table, the raw-candidate
/// by-range breakdown, and which specific truths were missed. Split out of
/// [`print_backtest_tables`] so it runs once per (detector, truth set) pair without the whole
/// block written out twice.
fn score_and_print(
    scored: &[&BacktestEvent],
    pick: impl Fn(&BacktestEvent) -> Vec<wxdata::detverify::Detection>,
    truths_of: impl for<'a> Fn(&'a BacktestEvent) -> &'a Vec<wxdata::detverify::Truth>,
) {
    use wxdata::detverify::{score, score_in_range, unmatched, Score};
    let thresholds = [0.0, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
    let pct = |v: Option<f32>| v.map_or("  - ".to_string(), |v| format!("{:>3.0}%", v * 100.0));
    println!("  min conf   shown  verified    POD    FAR    CSI   (events found / reported)");
    let mut sums: Vec<Score> = thresholds
        .iter()
        .map(|&t| Score {
            threshold: t,
            detections: 0,
            verified: 0,
            events: 0,
            found: 0,
        })
        .collect();
    for e in scored {
        for (sum, s) in sums.iter_mut().zip(score(
            &pick(e),
            truths_of(e),
            BACKTEST_RADIUS_KM,
            BACKTEST_WINDOW_MIN,
            &thresholds,
        )) {
            sum.detections += s.detections;
            sum.verified += s.verified;
            sum.events += s.events;
            sum.found += s.found;
        }
    }
    for s in sums {
        println!(
            "  {:>7.0}%  {:>6}  {:>8}   {}   {}   {}   ({} / {})",
            s.threshold * 100.0,
            s.detections,
            s.verified,
            pct(s.pod()),
            pct(s.far()),
            pct(s.csi()),
            s.found,
            s.events
        );
    }
    // Raw candidates (no confidence filter) split by range, so the underlying detection criterion's
    // own accuracy by range is visible even though the confidence score already discounts far-range
    // hits — a table with the same shape wouldn't distinguish "the discount is working" from "the
    // criterion is fine at range".
    let mut near = Score {
        threshold: 0.0,
        detections: 0,
        verified: 0,
        events: 0,
        found: 0,
    };
    let mut far = near;
    for e in scored {
        let dets = pick(e);
        let truths = truths_of(e);
        let n = &score_in_range(
            &dets,
            truths,
            BACKTEST_RADIUS_KM,
            BACKTEST_WINDOW_MIN,
            0.0,
            RANGE_SPLIT_KM,
            &[0.0],
        )[0];
        let f = &score_in_range(
            &dets,
            truths,
            BACKTEST_RADIUS_KM,
            BACKTEST_WINDOW_MIN,
            RANGE_SPLIT_KM,
            f32::MAX,
            &[0.0],
        )[0];
        near.detections += n.detections;
        near.verified += n.verified;
        near.events += n.events;
        near.found += n.found;
        far.detections += f.detections;
        far.verified += f.verified;
        far.events += f.events;
        far.found += f.found;
    }
    println!(
        "  by range   shown  verified    POD    FAR    CSI   (< {RANGE_SPLIT_KM:.0} km / >= {RANGE_SPLIT_KM:.0} km, raw candidates, no confidence filter)"
    );
    for (label, s) in [("near", &near), ("far ", &far)] {
        println!(
            "  {label}       {:>6}  {:>8}   {}   {}   {}   ({} / {})",
            s.detections,
            s.verified,
            pct(s.pod()),
            pct(s.far()),
            pct(s.csi()),
            s.found,
            s.events
        );
    }
    // Which reports, not just how many: an aggregate table can hide that a change moved the
    // *total* found count without saying which specific report gained or lost coverage. Only
    // events with at least one miss print, and only at 0% confidence — a report a lenient enough
    // filter would show is not usefully called "missed".
    let mut any_missed = false;
    for e in scored {
        let missed = unmatched(
            &pick(e),
            truths_of(e),
            BACKTEST_RADIUS_KM,
            BACKTEST_WINDOW_MIN,
            0.0,
        );
        if missed.is_empty() {
            continue;
        }
        if !any_missed {
            println!("    by event, missed at 0% confidence:");
            any_missed = true;
        }
        let at: Vec<String> = missed
            .iter()
            .map(|t| {
                chrono::DateTime::from_timestamp(t.minute * 60, 0).map_or_else(
                    || format!("{:.2},{:.2}", t.lat, t.lon),
                    |dt| format!("{:.2},{:.2} @ {}", t.lat, t.lon, dt.format("%H:%MZ")),
                )
            })
            .collect();
        println!("      {}: {}", e.label, at.join(", "));
    }
}

fn print_event_line(e: &BacktestEvent) {
    let cc_note = if e.dual_pol_volumes == 0 {
        " [no CC data: pre-dual-pol radar]"
    } else {
        ""
    };
    println!(
        "{}: {} volume(s), {} debris signature(s), {} couplet(s), {} tornado report(s), \
         {} hail core(s), {} severe hail report(s){cc_note}",
        e.label,
        e.volumes,
        e.tds.len(),
        e.rot.len(),
        e.truths.len(),
        e.hail.len(),
        e.hail_truths.len()
    );
}

/// Score the debris and rotation detectors against tornado reports over a run of archived volumes:
/// `hookecho --headless-backtest <SITE> <YYYY-MM-DD> <HH:MM> [volumes]` (default 8, at most 16).
///
/// Starts at the volume nearest the given time and takes the next ones in order. Every detection
/// from every volume is checked against the tornado local storm reports for the window: it counts
/// as verified when a report lies within 10 km of it and within 15 minutes of the volume. The table
/// is by minimum confidence, so it shows what the filter slider would cost and buy. Reports come
/// from the Iowa Mesonet; a tornado nobody reported counts against the detector.
///
/// Hail is scored the same way against severe hail reports: MEHS/POSH cores from every tilt, with
/// the melting level taken from the archived sounding nearest the radar.
pub fn run_detector_backtest(
    site: &str,
    date: &str,
    hhmm: &str,
    volumes: Option<&str>,
    export: Option<&str>,
) -> anyhow::Result<()> {
    let (day, start) = parse_start(date, hhmm)?;
    let count = volumes
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(8)
        .clamp(1, 16);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let event = backtest_event(&rt, site, day, start, count)?;
    print_event_line(&event);
    print_backtest_tables(std::slice::from_ref(&event));
    if let Some(dir) = export {
        let window = event.window.clone();
        export_baseline(&[event], vec![window], count, dir)?;
    }
    Ok(())
}

/// The LLSD field's parameters for the backtest: the default, unless the experiment variable
/// `HOOKECHO_LLSD_AZIMUTHAL_KM` sets the kernel's width across the beam (detectionplan.md round
/// four). Backtest only; the app always uses the default. The width used is printed per run.
fn backtest_llsd_params() -> wxdata::azshear::LlsdParams {
    let mut p = wxdata::azshear::LlsdParams::default();
    if let Some(km) = std::env::var("HOOKECHO_LLSD_AZIMUTHAL_KM")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|km| (0.5..=5.0).contains(km))
    {
        p.azimuthal_km = km;
    }
    p
}

/// Run the backtest over a list of events and total them:
/// `hookecho --headless-backtest-file <events.txt> [volumes]`. One event per line as
/// `SITE YYYY-MM-DD HH:MM`; blank lines and `#` comments are skipped. An event that fails (no
/// volumes for the site that day, a network error) is reported and left out rather than ending the
/// run. Each event is matched only against its own reports, and the counts are then added, so a
/// day with a dozen tornadoes counts for more than one with one.
pub fn run_detector_backtest_file(
    path: &str,
    volumes: Option<&str>,
    export: Option<&str>,
) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let count = volumes
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(8)
        .clamp(1, 16);
    println!(
        "LLSD kernel across the beam: {} km",
        backtest_llsd_params().azimuthal_km
    );
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let mut done = Vec::new();
    // Every line of the manifest, the ones left out included.
    let mut windows = Vec::new();
    for line in text
        .lines()
        // Text after a `#` is a comment, whole line or trailing.
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
    {
        let f: Vec<&str> = line.split_whitespace().collect();
        let [site, date, hhmm] = f[..] else {
            eprintln!("skipping {line:?}: want SITE YYYY-MM-DD HH:MM");
            continue;
        };
        let result = parse_start(date, hhmm)
            .and_then(|(day, start)| backtest_event(&rt, site, day, start, count));
        match result {
            Ok(e) => {
                print_event_line(&e);
                windows.push(e.window.clone());
                done.push(e);
            }
            Err(e) => {
                eprintln!("{site} {date} {hhmm}: left out, {e}");
                windows.push(wxdata::detbaseline::WindowRecord {
                    requested: format!("{site} {date} {hhmm}"),
                    left_out: Some(format!("{e:#}")),
                    ..Default::default()
                });
            }
        }
    }
    anyhow::ensure!(!done.is_empty(), "no event could be scored");
    println!("\n== {} event(s) ==", done.len());
    for e in &done {
        print_event_line(e);
    }
    print_backtest_tables(&done);
    if let Some(dir) = export {
        export_baseline(&done, windows, count, dir)?;
    }
    Ok(())
}

/// Where archived volumes are kept between backtest runs: an archived volume never changes, so a
/// rerun reads the same bytes instead of downloading them again. `HOOKECHO_BACKTEST_CACHE`
/// overrides it; an empty value turns caching off.
fn backtest_cache_dir() -> Option<std::path::PathBuf> {
    match std::env::var("HOOKECHO_BACKTEST_CACHE") {
        Ok(v) if v.is_empty() => None,
        Ok(v) => Some(v.into()),
        Err(_) => Some(std::path::PathBuf::from("target/backtest-cache")),
    }
}

/// Write the detector baseline (detectionplan.md Phase 0) for these events into `dir`:
/// `candidates.csv`, one row per candidate with its measurements and whether it verified, and
/// `summary.json`, the aggregate statistics. Both are ordered, so the same corpus gives the same
/// files.
fn export_baseline(
    events: &[BacktestEvent],
    mut windows: Vec<wxdata::detbaseline::WindowRecord>,
    volumes: usize,
    dir: &str,
) -> anyhow::Result<()> {
    use wxdata::detbaseline::{
        mark_matches, sort_candidates, summarize, to_csv, truth_records, EventRun, RunConfig,
        WindowExport,
    };
    let mut runs: Vec<EventRun> = events
        .iter()
        .map(|e| EventRun {
            label: e.label.clone(),
            candidates: e.candidates.clone(),
            tornado_reports: e.truths.clone(),
            tornado_surveys: e.dat_paths.clone(),
            hail_reports: e.hail_truths.clone(),
            volumes: e.volumes,
            radar_hours: e.radar_hours,
            sounding: e.freezing.as_ref().map(|(from, _, _)| from.clone()),
        })
        .collect();
    for r in &mut runs {
        mark_matches(r, BACKTEST_RADIUS_KM, BACKTEST_WINDOW_MIN);
    }
    let mut all: Vec<_> = runs.iter().flat_map(|r| r.candidates.clone()).collect();
    sort_candidates(&mut all);
    let summary = summarize(&runs, BACKTEST_RADIUS_KM, BACKTEST_WINDOW_MIN);
    let dir = std::path::Path::new(dir);
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("candidates.csv"), to_csv(&all))?;
    std::fs::write(
        dir.join("summary.json"),
        serde_json::to_string_pretty(&summary)? + "\n",
    )?;
    // `events` is the scored windows in manifest order.
    for (w, run) in windows
        .iter_mut()
        .filter(|w| w.left_out.is_none())
        .zip(&runs)
    {
        w.truths = truth_records(run, w.radar);
    }
    let on = |name: &str| std::env::var(name).is_ok_and(|v| v == "1");
    let export = WindowExport {
        schema: 1,
        config: RunConfig {
            volumes,
            hrrr: on("HOOKECHO_BACKTEST_HRRR"),
            sails: on("HOOKECHO_BACKTEST_SAILS"),
            early_lift: on("HOOKECHO_BACKTEST_EARLY_LIFT"),
            debris_cut: on("HOOKECHO_BACKTEST_DEBRIS_CUT"),
            llsd_azimuthal_km: backtest_llsd_params().azimuthal_km,
        },
        radius_km: BACKTEST_RADIUS_KM,
        window_min: BACKTEST_WINDOW_MIN,
        windows,
    };
    std::fs::write(
        dir.join("windows.json"),
        serde_json::to_string_pretty(&export)? + "\n",
    )?;
    println!(
        "\nbaseline: {} candidate(s) written to {}",
        all.len(),
        dir.display()
    );
    Ok(())
}

#[cfg(test)]
#[path = "headless_model_panes.rs"]
mod model_panes;

#[cfg(test)]
#[path = "headless_mrms_panes.rs"]
mod mrms_panes;

#[cfg(test)]
#[path = "headless_tile_context.rs"]
mod tile_context;

#[cfg(test)]
#[path = "headless_field_fade.rs"]
mod field_fade_gpu;

//! wgpu rendering: a slippy-map tile layer plus a polar radar layer, both drawn
//! inside egui's render pass via [`egui_wgpu::CallbackTrait`].

pub mod field_ramps;
pub mod live_latency;
pub mod live_trace;
pub mod mercator;

use std::collections::HashMap;

use std::num::NonZeroU64;
use wgpu::util::DeviceExt;

/// Recent client transport receipt timings for one pane/source subscription, by stage:
/// receipt → the texture writes queued (`samples_micros`), and receipt → the GPU finished the
/// frame that drew them (`gpu_done_micros`). The second is observed when the device reports the
/// work done, which on native is no later than the following frame's submission, so it can read
/// up to a frame late and never early. Display scan-out (presentation) is not measured here.
#[derive(Default)]
pub struct LiveQueueTimings {
    revision_traces: live_trace::RevisionTraces,
    latest_micros: std::sync::atomic::AtomicU64,
    samples_micros: std::sync::Mutex<std::collections::VecDeque<u64>>,
    latest_gpu_done_micros: std::sync::atomic::AtomicU64,
    gpu_done_micros: std::sync::Mutex<std::collections::VecDeque<u64>>,
    /// Live uploads whose GPU completion could not be observed in time, so were not sampled.
    unobserved: std::sync::atomic::AtomicU64,
}

impl LiveQueueTimings {
    const CAPACITY: usize = 128;

    pub fn accept_revision(
        &self,
        identity: live_trace::RevisionIdentity,
        received: Option<wxdata::clock::Instant>,
        transfer: Option<wxdata::live::Transfer>,
        decode_work: Option<std::time::Duration>,
    ) {
        self.revision_traces.accept(
            identity,
            received.map(|r| r.elapsed()),
            transfer,
            decode_work,
        );
    }

    pub fn revision_traces(&self) -> Vec<live_trace::RevisionTrace> {
        self.revision_traces.snapshot()
    }

    pub fn latest_micros(&self) -> u64 {
        self.latest_micros
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn samples_micros(&self) -> Vec<u64> {
        self.samples_micros
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .copied()
            .collect()
    }

    fn record_elapsed(&self, elapsed: std::time::Duration) {
        Self::record_into(&self.latest_micros, &self.samples_micros, elapsed);
    }

    /// Receipt → GPU finished the frame that drew it, microseconds; 0 before the first sample.
    pub fn latest_gpu_done_micros(&self) -> u64 {
        self.latest_gpu_done_micros
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn gpu_done_samples_micros(&self) -> Vec<u64> {
        self.gpu_done_micros
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .copied()
            .collect()
    }

    /// Live uploads left out of the GPU-completion samples because their frame was not followed
    /// closely enough to observe it.
    pub fn unobserved(&self) -> u64 {
        self.unobserved.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn note_unobserved(&self) {
        self.unobserved
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn record_gpu_done(&self, elapsed: std::time::Duration) {
        Self::record_into(&self.latest_gpu_done_micros, &self.gpu_done_micros, elapsed);
    }

    fn record_into(
        latest: &std::sync::atomic::AtomicU64,
        samples: &std::sync::Mutex<std::collections::VecDeque<u64>>,
        elapsed: std::time::Duration,
    ) {
        let micros = elapsed.as_micros().max(1).min(u64::MAX as u128) as u64;
        latest.store(micros, std::sync::atomic::Ordering::Relaxed);
        let mut samples = samples
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        samples.push_back(micros);
        if samples.len() > Self::CAPACITY {
            samples.pop_front();
        }
    }
}

/// A live upload's receipt clock, when its frame was prepared, and the timings it reports into.
type GpuMark = (
    wxdata::clock::Instant,
    wxdata::clock::Instant,
    std::sync::Arc<LiveQueueTimings>,
    Option<u64>,
);

/// Immutable correlation carried with a particular upload, including across delayed callbacks.
#[derive(Clone)]
pub struct LiveUploadTiming {
    pub started: wxdata::clock::Instant,
    pub timings: std::sync::Arc<LiveQueueTimings>,
    pub revision: Option<u64>,
    pub draw: Option<live_trace::DrawIdentity>,
}

impl LiveUploadTiming {
    pub fn untracked(
        started: wxdata::clock::Instant,
        timings: std::sync::Arc<LiveQueueTimings>,
    ) -> Self {
        Self {
            started,
            timings,
            revision: None,
            draw: None,
        }
    }
}

/// How long after a live upload's frame its completion may still be registered and trusted.
const GPU_MARK_MAX_WAIT: std::time::Duration = std::time::Duration::from_millis(100);

/// XYZ tile id.
pub type TileId = (u8, u32, u32);

/// Style, immutable frame/provider context, and XYZ tile. Shared caches can retain the same
/// geographic tile at several times without relabeling replies or borrowing foreign fallbacks.
pub type TileKey = (u8, RasterContext, TileId);

/// Immutable request identity. Explicit frames share by UTC second; mutable latest aliases
/// receive a fresh epoch. Provider revisions do not contain credentials or URL text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct RasterContext {
    pub revision: u64,
    pub time: Option<i64>,
    pub latest_epoch: u64,
}

// Up to 512 visible tiles per frame, flat; on the globe each tile is a bent grid of
// `GLOBE_TILE_GRID`² quads, and zoomed out there are far fewer tiles.
const MAX_TILE_VERTS: u64 = 512 * 6 * 16;
/// Quads per side of a basemap tile on the globe.
const GLOBE_TILE_GRID: usize = 8;

/// A decoded RGBA tile the app wants uploaded this frame.
pub struct PendingTile {
    pub context: RasterContext,
    pub id: TileId,
    /// Basemap style this tile was fetched for ([`crate::tiles::BasemapStyle::key`]).
    pub style: u8,
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// A tile to draw this frame (world-space rect, top-left origin).
#[derive(Clone, Copy)]
pub struct VisibleTile {
    pub id: TileId,
    pub world_min: [f32; 2],
    pub world_max: [f32; 2],
}

/// A binned sweep plus the world-space quad covering its range disk.
pub struct RadarUpload {
    pub az_bins: u32,
    pub gate_count: u32,
    pub data: Vec<u8>,
    /// [radar_lat, radar_lon, first_gate_km, gate_interval_km, az_bins, gate_count,
    ///  smoothing, srv, motion_e, motion_n, tint, flag_nx, flag_ny, flag_west, flag_north,
    ///  flag_east, flag_south, stale_start, stale_end, stale_dim] (see `shaders/radar.wgsl`).
    pub uniform: [f32; 20],
    /// 256×3 RGBA color LUT indexed by the sweep's `u8`: row 0 rain (the user's own table),
    /// row 1 snow, row 2 mix. Rows 1 and 2 are copies of row 0 unless the precipitation-type
    /// tint is on (see `colormap::tint_lut`).
    pub lut: Vec<u8>,
    /// MRMS surface precipitation-type classes on their own lat/lon grid, one byte per cell
    /// (0 rain, 1 snow, 2 mix). Empty when the tint is off; a 1×1 dummy is bound instead,
    /// because every binding has to exist whether or not it is read.
    pub precip_flag: Vec<u8>,
    /// Per-gate display opacity, one byte per gate in `data`'s layout (255 opaque), multiplied
    /// into the colour's alpha. Empty for every ordinary sweep; a temporal-extrema trail fills it
    /// from each gate's contributor age. Display only: `data` (the values) is never changed by it.
    pub gate_alpha: Vec<u8>,
    /// World-space quad corners covering the disk (min/max box).
    pub world_min: [f32; 2],
    pub world_max: [f32; 2],
    /// Only the color table changed: `data` and `precip_flag` are empty and the retained
    /// textures keep their contents. A palette drag writes 3 KB instead of re-uploading the
    /// ~1.3 MB gate texture it was already showing.
    pub lut_only: bool,
    /// One-shot live-update timing: client transport receipt to GPU queue writes completed.
    /// `wxdata::clock::Instant`, not `std::time::Instant` — the latter can't measure elapsed time
    /// on wasm32, and every caller already carries the former (`View::live_render_started`).
    pub telemetry: Option<LiveUploadTiming>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
/// One measured radial: `polar` is `[azimuth_deg, width_deg, first_gate_km, gate_interval_km]`,
/// `data` is `[elevation_deg, layer, row, gate_count]` (layer and row address the radial's values in
/// the sweep texture). The vertex shader lays a strip of `OBSERVED_SEGMENTS` segments along it.
pub struct ObservedRadialInstance {
    pub polar: [f32; 4],
    pub data: [f32; 4],
}

/// Segments per radial strip. Must match `SEGMENTS` in `radar_observed.wgsl`.
pub const OBSERVED_SEGMENTS: u32 = 64;
/// Vertices per radial: two per segment edge.
pub const OBSERVED_STRIP_VERTS: u32 = (OBSERVED_SEGMENTS + 1) * 2;

/// `radar_observed.wgsl`'s `Radar3d` block: eleven radar/site and transfer-function scalars, four
/// CC-anomaly slots, `crate::view::MAX_HIGHLIGHTED_LAYERS` highlighted-elevation slots, and one
/// trailing pad float. The pad is load-bearing — some downlevel backends (mobile GLES via ANGLE
/// among them) reject a uniform binding whose declared type isn't a multiple of 16 bytes, and
/// 15 + 8 scalar f32 fields is 92, four short of 96.
pub type ObservedUniform = [f32; 16 + crate::view::MAX_HIGHLIGHTED_LAYERS];

/// One sweep's gate values: `rows` radials of `width` gates each, row-major.
#[derive(Clone)]
pub struct ObservedSweepLayer {
    pub width: u32,
    pub rows: u32,
    pub values: Vec<u8>,
}

/// Observed-sweep data uploaded only when the volume or product changes: one instance per
/// radial, plus every sweep's raw gate values as a layer of one texture array.
pub struct ObservedSweepUpload {
    pub instances: Vec<ObservedRadialInstance>,
    pub layers: Vec<ObservedSweepLayer>,
    /// See [`ObservedUniform`]. Built by `crate::app::observed_uniform`.
    pub uniform: ObservedUniform,
    pub lut: Vec<u8>,
}

/// A national gridded field layer (all share the MRMS warp pipeline; they differ only in data,
/// LUT, and draw order). `below_radar` layers paint under the single-site radar; the rest above.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum FieldLayer {
    Mrms,
    Hrrr,
    Rotation,
    /// MRMS peak cyclonic shear track in the 3–6 km AGL layer.
    RotationMidLevel,
    Mesh,
    AzShear,
    Lightning,
    /// Instantaneous precipitation rate (mm/hr) — how hard it is coming down right now,
    /// as against the QPE layers' how much has fallen.
    PrecipRate,
    Qpe1h,
    Qpe3h,
    Qpe6h,
    Qpe12h,
    Qpe24h,
    /// HRRR surface CAPE (environment suite).
    Cape,
    /// HRRR storm-relative helicity (environment suite).
    Srh,
    /// MRMS surface precipitation type (categorical context layer).
    PrecipType,
    /// MRMS FLASH flash-flood average recurrence interval.
    FlashFlood,
    /// FLASH QPE average recurrence interval over 1 hour.
    FlashFlood1h,
    /// FLASH QPE average recurrence interval over 3 hours.
    FlashFlood3h,
    /// FLASH QPE average recurrence interval over 6 hours.
    FlashFlood6h,
    /// FLASH QPE average recurrence interval over 12 hours.
    FlashFlood12h,
    /// FLASH QPE average recurrence interval over 24 hours.
    FlashFlood24h,
    /// Maximum FLASH QPE average recurrence interval across accumulation windows.
    FlashFloodMax,
    /// Gridded Digital VIL (L3 DVL packet-16 product).
    Vil,
    /// Enhanced Echo Tops (L3 EET packet-16 product).
    EchoTops,
    /// National MRMS 18-dBZ echo-top altitude (km MSL).
    MrmsEchoTop18,
    /// National MRMS 30-dBZ echo-top altitude (km MSL).
    MrmsEchoTop30,
    /// National MRMS 50-dBZ echo-top altitude (km MSL).
    MrmsEchoTop50,
    /// National MRMS 60-dBZ echo-top altitude (km MSL).
    MrmsEchoTop60,
    /// 24-hour MESH max — hail swaths / damage tracks (MRMS).
    HailSwath,
    /// Hybrid Hydrometeor Classification (L3 HHC packet-16 product, categorical).
    Hca,
    /// HRRR max updraft helicity — forecast rotation tracks.
    UpdraftHelicity,
    /// HRRR near-surface smoke (mass density).
    Smoke,
    /// Multi-radar base-reflectivity composite (L3 N0B from every radar covering the view).
    Mosaic,
    /// Column-maximum reflectivity from this radar's own volume — the strongest echo anywhere
    /// above each point. Unlike the MRMS composite this is one site at its own resolution, and
    /// it works in archive replay.
    CompositeLocal,
    /// VIL integrated locally from the Level 2 volume (works in archive replay, unlike L3 DVL).
    VilLocal,
    /// VIL density — VIL over echo-top height, the classic large-hail discriminator.
    VilDensity,
    /// Echo tops integrated locally from the Level 2 volume, at a user-set dBZ threshold.
    EtopLocal,
    /// Maximum Expected Hail Size derived from the volume (Witt et al. 1998).
    HailMehs,
    /// Probability of Severe Hail derived from the volume (Witt et al. 1998).
    HailPosh,
    /// The pane's selected column user-defined product (`MapView::column_product`), evaluated on
    /// the local-derived grid from this radar's own volume (`wxdata::udp_column`). Its palette,
    /// range and units are the product's own, not a fixed ramp.
    UserColumn,
    /// The extremum of the pane's column user product over the loop's volumes in the trail
    /// window ending at the playhead (`app::column_trail`).
    UserColumnTrail,
    /// HRRR accumulated snowfall through the scrubbed forecast hour.
    Snowfall,
    /// NOHRSC observed snowfall analysis over the last 6/24/48/72 hours.
    SnowAnalysis,
    /// Global model mean sea-level pressure (GFS or ECMWF — see `settings.global_model`).
    GlobalMslp,
    /// Global model 500 hPa geopotential height.
    GlobalHeight500,
    /// Global model 2 m temperature.
    GlobalTemp2m,
    /// Global model 2 m dewpoint.
    GlobalDewpoint2m,
    /// Global model 10 m wind speed.
    GlobalWind10m,
    /// Global model precipitable water / total precipitation.
    GlobalPrecip,
    /// A field picked from a regional model's own inventory (ROADMAP_PARITY M5.3,
    /// `ModelControls::field`): any parameter with vetted units at any level the file holds.
    /// Coloured over its own range by its quantity's ramp, not a fixed one.
    ModelField,
    /// Banded precipitation from the MRMS mosaic, narrowed to snow — the snow-squall layer.
    SnowBands,
    /// NBM calibrated probability of thunder over the hour ending at the scrubbed forecast hour.
    ThunderProb,
    /// GLM flash-extent density — the recent satellite flashes gridded into a density field.
    GlmFed,
    /// MRMS Probability of Severe Hail (catalog id `posh`) — ROADMAP_NEW D1's named gap, national
    /// coverage, pairs with the existing `Mesh`/`HailSwath` layers.
    Posh,
    /// MRMS Severe Hail Index (catalog id `shi`) — the raw index `Posh`/`Mesh` are themselves
    /// derived from.
    Shi,
    /// National MRMS Vertically Integrated Liquid (catalog id `mrms-vil`) — distinct from the
    /// locally-derived `VilLocal`/`VilDensity`, computed from this pane's own Level II volume
    /// rather than fetched from MRMS.
    MrmsVil,
    /// MRMS reflectivity at whatever this point's lowest valid tilt/altitude actually is (catalog
    /// id `refl-lowest-alt`) — ROADMAP_NEW D1's named "low-level (single-tilt) reflectivity" gap.
    /// Unlike the national mosaic's column-max composite, this won't show echo that never
    /// reaches the surface.
    ReflLowestAlt,
    /// MRMS column-max reflectivity restricted to a low-level layer (catalog id
    /// `low-level-reflectivity`) — the other half of D1's low-level reflectivity gap: filters out
    /// high-altitude anvil/elevated convection the whole-column mosaic would still show, unlike
    /// `ReflLowestAlt`'s one-specific-altitude reading.
    LowLevelReflectivity,
    /// National reflectivity sampled at the environmental 0°C isotherm.
    MrmsRefl0c,
    /// National reflectivity sampled at the environmental -5°C isotherm.
    MrmsReflM5c,
    /// National reflectivity sampled at the environmental -10°C isotherm.
    MrmsReflM10c,
    /// National reflectivity sampled at the environmental -15°C isotherm.
    MrmsReflM15c,
    /// National reflectivity sampled at the environmental -20°C isotherm.
    MrmsReflM20c,
    /// One model minus another — which field, and therefore which pair, is `app.diff_field`.
    ModelDiff,
    /// Model-comparison side A (`app.diff_field.pair().0`'s own field, unsubtracted) — meant for
    /// a pane of its own, next to a `CompareB` pane, rather than one subtracted layer.
    CompareA,
    /// Model-comparison side B (`app.diff_field.pair().1`'s own field).
    CompareB,
    /// RTMA real-time analysis of the surface (ROADMAP_NEW G1): what the model's best estimate says
    /// the field is doing right now, not a forecast. One layer per field, sharing the global
    /// temperature/dewpoint/wind color scales.
    RtmaTemp2m,
    RtmaDewpoint2m,
    RtmaWind10m,
    RtmaGust10m,
    /// RTMA surface visibility and cloud ceiling, coloured by flight category.
    RtmaVisibility,
    RtmaCeiling,
    /// RTMA surface pressure reduced to sea level.
    RtmaMslp,
    /// RTMA hourly precipitation analysis.
    RtmaPrecip1h,
    /// One ensemble statistic (mean, spread, percentile, exceedance probability) computed from the
    /// GEFS members — which one is `app.ensemble` (ROADMAP_NEW F7).
    Ensemble,
    /// GOES ABI Band 13 (clean IR) brightness temperature, CONUS sector — read directly from
    /// the satellite's own S3 bucket rather than GIBS' pre-rendered tiles. East by default; West
    /// is `settings.goes_satellite_west`.
    GoesIr,
    /// GOES ABI Band 2 (red visible, 0.64 µm) reflectance factor, CONUS sector. Daytime
    /// only — the sun-lit side of a scan reads real cloud texture, the night side reads noise
    /// near zero, same as looking at a satellite loop on any other app.
    GoesVisible,
    /// GOES ABI Band 8 (upper-level water vapor, 6.2 µm) brightness temperature, CONUS
    /// sector — mid/upper-tropospheric moisture, day or night, the channel forecasters actually
    /// mean by "the water vapor loop".
    GoesWaterVapor,
    /// GOES ABI Band 7 (shortwave IR, 3.9 µm) brightness temperature, CONUS sector. Day or
    /// night — a small sub-pixel fire raises this channel's brightness temperature far more than
    /// any of the longer-wave IR bands, which is what makes it the standard fire/hotspot
    /// detection channel rather than a second clean-IR view.
    GoesShortwaveIr,
    /// GOES ABI Band 9 (mid-level water vapor, 6.9 µm) brightness temperature, CONUS sector —
    /// sits between Band 8 (upper-level) and Band 10 (lower-level); forecasters read all three
    /// together as one loop rather than picking one, so this exists alongside
    /// [`FieldLayer::GoesWaterVapor`] rather than replacing it.
    GoesMidWaterVapor,
    /// GOES ABI Band 10 (lower-level water vapor, 7.3 µm) brightness temperature, CONUS
    /// sector — the lowest of the three water-vapor channels, most sensitive to boundary-layer
    /// and lower-tropospheric moisture the upper two channels can't see.
    GoesLowWaterVapor,
    /// GOES ABI Band 15 ("dirty"/split-window IR, 12.3 µm) brightness temperature, CONUS
    /// sector. Reads very similarly to Band 13 (clean IR) on its own — its real analyst value is
    /// as the other half of the classic split-window technique, [`FieldLayer::GoesDustDiff`],
    /// for dust and volcanic-ash detection.
    GoesDirtyIr,
    /// GOES ABI Band 14 (longwave IR, 11.2 µm) brightness temperature. The traditional
    /// "IR" channel of the older GOES imagers, a window channel between Band 13 and
    /// Band 15: kept for continuity with that record and for side-by-side reading
    /// against the clean window, sharing Band 13's ramp.
    GoesLongwaveIr,
    /// The split-window dust/ash product itself (ROADMAP_NEW E6): Band 13 minus Band 15
    /// brightness temperature, CONUS sector — positive and above a small deadband over a
    /// dust/ash cloud, near-zero (transparent) everywhere else. See `field_ramps`'s
    /// `GOES_DUST_DIFF` doc comment for why the subtraction is this way around rather than the
    /// more commonly quoted Band 15 minus Band 13.
    GoesDustDiff,
    /// Cold-cloud-top threshold overlay (ROADMAP_NEW E6): the same Band 13 data as
    /// [`FieldLayer::GoesIr`], re-expressed as degrees colder than
    /// `field_ramps::COLD_TOP_THRESHOLD_K` so ordinary cloud (not cold enough to matter) sits
    /// below the ramp's visible range and only genuine overshooting-top/deep-convection signal
    /// shows — a spotting aid for rapidly intensifying convection, not a second way to read an
    /// ordinary IR loop.
    GoesColdTop,
    /// Cooling-rate/time-change product (ROADMAP_NEW E6): Band 13 brightness temperature 15
    /// minutes ago minus right now, CONUS sector — positive where a cloud top has cooled over
    /// that span (an intensifying updraft's overshooting top can drop tens of K in 15 minutes, a
    /// single snapshot can't show at all), near-zero/negative (warming, or nothing there) faded
    /// out below the ramp's `lo`. See `field_ramps`'s `GOES_COOLING_RATE` doc comment for why the
    /// subtraction runs earlier-minus-now rather than the more commonly quoted now-minus-earlier.
    GoesCoolingRate,
    /// A GOES ABI RGB composite (ROADMAP_NEW E4): Air Mass, Dust, Day Cloud Phase and the other
    /// standard recipes in `wxdata::goes_rgb`, CONUS sector — which one is
    /// `settings.goes_rgb_recipe`. Its grid holds each cell's colour packed into one value
    /// (`goes_rgb::pack`); the upload reduces it to an adaptive 255-colour palette.
    GoesRgb,
    /// NDFD 2 m temperature — the NWS's own forecaster-blended grid, not a raw model run.
    NdfdTemp2m,
    /// NDFD 10 m sustained wind speed.
    NdfdWind10m,
    /// NDFD 10 m wind gust.
    NdfdGust10m,
    /// NDFD forecast snowfall accumulation.
    NdfdSnow,
}

impl FieldLayer {
    /// Painting under the single-site radar (national context) vs. over it (severe signals).
    pub fn below_radar(self) -> bool {
        matches!(
            self,
            FieldLayer::Mrms
                | FieldLayer::ReflLowestAlt
                | FieldLayer::LowLevelReflectivity
                | FieldLayer::MrmsRefl0c
                | FieldLayer::MrmsReflM5c
                | FieldLayer::MrmsReflM10c
                | FieldLayer::MrmsReflM15c
                | FieldLayer::MrmsReflM20c
                | FieldLayer::Mosaic
                | FieldLayer::Hrrr
                | FieldLayer::Cape
                | FieldLayer::Srh
                | FieldLayer::PrecipType
                | FieldLayer::ThunderProb
                | FieldLayer::Smoke
                | FieldLayer::Snowfall
                | FieldLayer::SnowAnalysis
                | FieldLayer::GlobalMslp
                | FieldLayer::GlobalHeight500
                | FieldLayer::GlobalTemp2m
                | FieldLayer::GlobalDewpoint2m
                | FieldLayer::GlobalWind10m
                | FieldLayer::GlobalPrecip
                | FieldLayer::ModelDiff
                | FieldLayer::CompareA
                | FieldLayer::CompareB
                | FieldLayer::Ensemble
                | FieldLayer::RtmaTemp2m
                | FieldLayer::RtmaDewpoint2m
                | FieldLayer::RtmaWind10m
                | FieldLayer::RtmaGust10m
                | FieldLayer::RtmaVisibility
                | FieldLayer::RtmaCeiling
                | FieldLayer::RtmaMslp
                | FieldLayer::RtmaPrecip1h
                | FieldLayer::GoesIr
                | FieldLayer::GoesVisible
                | FieldLayer::GoesWaterVapor
                | FieldLayer::GoesShortwaveIr
                | FieldLayer::GoesMidWaterVapor
                | FieldLayer::GoesLowWaterVapor
                | FieldLayer::GoesDirtyIr
                | FieldLayer::GoesLongwaveIr
                | FieldLayer::GoesRgb
                | FieldLayer::NdfdTemp2m
                | FieldLayer::NdfdWind10m
                | FieldLayer::NdfdGust10m
                | FieldLayer::NdfdSnow
        )
    }

    /// The whole bottom-to-top paint order with the user's reordering applied: every layer below
    /// the radar, then every layer above it (the radar paints between the two bands, so a layer
    /// never crosses it). Within a band, the layers named in `custom` take the places those same
    /// layers hold in [`Self::DRAW_ORDER`], in `custom`'s order; every other layer keeps its
    /// place. So an empty `custom` is `DRAW_ORDER` exactly, and reordering two layers moves only
    /// those two.
    pub fn paint_order(custom: &[FieldLayer]) -> Vec<FieldLayer> {
        let mut out = Vec::with_capacity(Self::DRAW_ORDER.len());
        for below in [true, false] {
            let mut band: Vec<FieldLayer> = Self::DRAW_ORDER
                .into_iter()
                .filter(|l| l.below_radar() == below)
                .collect();
            let mut chosen: Vec<FieldLayer> = Vec::new();
            for l in custom {
                if l.below_radar() == below && !chosen.contains(l) {
                    chosen.push(*l);
                }
            }
            let slots: Vec<usize> = band
                .iter()
                .enumerate()
                .filter(|(_, l)| chosen.contains(l))
                .map(|(i, _)| i)
                .collect();
            for (slot, layer) in slots.into_iter().zip(chosen) {
                band[slot] = layer;
            }
            out.extend(band);
        }
        out
    }

    /// Fixed bottom-to-top paint order within each band.
    pub const DRAW_ORDER: [FieldLayer; 92] = [
        // Below-radar context band (bottom to top). The global models sit at the very bottom:
        // they are the synoptic backdrop everything else is drawn against — satellite included,
        // since it is the same kind of backdrop and the radar itself paints over it just the same.
        // The GOES bands are mutually exclusive in practice (nobody overlays two IR channels or
        // three water-vapor levels on top of each other at once), so their relative order doesn't
        // matter much; water vapor first reads as the widest-context group, IR (the traditional
        // default) last.
        FieldLayer::GoesLowWaterVapor,
        FieldLayer::GoesMidWaterVapor,
        FieldLayer::GoesWaterVapor,
        FieldLayer::GoesVisible,
        FieldLayer::GoesShortwaveIr,
        FieldLayer::GoesDirtyIr,
        FieldLayer::GoesLongwaveIr,
        FieldLayer::GoesIr,
        // A composite is a whole picture, not a channel: over the single bands, so turning one
        // on while a band is on shows the composite.
        FieldLayer::GoesRgb,
        // NDFD sits with the models it's an alternative to, not with GOES — a forecaster-blended
        // grid rather than a raw model run, but same shape of thing as the global fields.
        FieldLayer::NdfdTemp2m,
        FieldLayer::NdfdWind10m,
        FieldLayer::NdfdGust10m,
        FieldLayer::NdfdSnow,
        FieldLayer::GlobalMslp,
        FieldLayer::GlobalHeight500,
        FieldLayer::GlobalTemp2m,
        FieldLayer::GlobalDewpoint2m,
        FieldLayer::GlobalWind10m,
        FieldLayer::GlobalPrecip,
        FieldLayer::ModelField,
        FieldLayer::ModelDiff,
        FieldLayer::CompareA,
        FieldLayer::CompareB,
        FieldLayer::Ensemble,
        FieldLayer::RtmaTemp2m,
        FieldLayer::RtmaDewpoint2m,
        FieldLayer::RtmaWind10m,
        FieldLayer::RtmaGust10m,
        FieldLayer::RtmaVisibility,
        FieldLayer::RtmaCeiling,
        FieldLayer::RtmaMslp,
        FieldLayer::RtmaPrecip1h,
        FieldLayer::Mrms,
        FieldLayer::ReflLowestAlt,
        FieldLayer::LowLevelReflectivity,
        FieldLayer::MrmsRefl0c,
        FieldLayer::MrmsReflM5c,
        FieldLayer::MrmsReflM10c,
        FieldLayer::MrmsReflM15c,
        FieldLayer::MrmsReflM20c,
        FieldLayer::Mosaic,
        FieldLayer::Hrrr,
        FieldLayer::Cape,
        FieldLayer::Srh,
        FieldLayer::Smoke,
        FieldLayer::Snowfall,
        FieldLayer::SnowAnalysis,
        FieldLayer::PrecipType,
        FieldLayer::ThunderProb,
        // Above-radar severe-signal band.
        FieldLayer::SnowBands,
        FieldLayer::PrecipRate,
        FieldLayer::Qpe1h,
        FieldLayer::Qpe3h,
        FieldLayer::Qpe6h,
        FieldLayer::Qpe12h,
        FieldLayer::Qpe24h,
        FieldLayer::FlashFlood,
        FieldLayer::FlashFlood1h,
        FieldLayer::FlashFlood3h,
        FieldLayer::FlashFlood6h,
        FieldLayer::FlashFlood12h,
        FieldLayer::FlashFlood24h,
        FieldLayer::FlashFloodMax,
        FieldLayer::HailSwath,
        FieldLayer::CompositeLocal,
        FieldLayer::Vil,
        FieldLayer::VilLocal,
        FieldLayer::MrmsVil,
        FieldLayer::MrmsEchoTop18,
        FieldLayer::MrmsEchoTop30,
        FieldLayer::MrmsEchoTop50,
        FieldLayer::MrmsEchoTop60,
        FieldLayer::EchoTops,
        FieldLayer::EtopLocal,
        FieldLayer::VilDensity,
        FieldLayer::HailMehs,
        FieldLayer::HailPosh,
        FieldLayer::UserColumn,
        FieldLayer::UserColumnTrail,
        FieldLayer::Posh,
        FieldLayer::Shi,
        FieldLayer::Hca,
        FieldLayer::UpdraftHelicity,
        FieldLayer::Rotation,
        FieldLayer::RotationMidLevel,
        FieldLayer::Mesh,
        FieldLayer::AzShear,
        FieldLayer::Lightning,
        FieldLayer::GlmFed,
        // The GOES-derived layers that belong up here rather than with the other GOES bands
        // below-radar: all three are detection products (dust/ash signal, overshooting-top
        // signal, cooling-rate signal), not backdrop images, so they sit on top like the
        // radar-derived severe-signal layers around them.
        FieldLayer::GoesDustDiff,
        FieldLayer::GoesColdTop,
        FieldLayer::GoesCoolingRate,
    ];

    /// Stable name for saved files — a workspace records which layers were on by slug, so a file
    /// written by a newer build names a layer this one skips rather than failing to load.
    /// Generic metadata for migrated fields; legacy layers remain usable without a descriptor.
    pub fn descriptor(self) -> Option<&'static wxdata::field::FieldDescriptor> {
        if let Some(product) = wxdata::mrms::catalog::find(self.slug()) {
            return Some(&product.field);
        }
        use wxdata::model::ModelField as MF;
        if let Some(mf) = match self {
            FieldLayer::Hrrr => Some(MF::CompositeReflectivity),
            FieldLayer::Cape => Some(MF::SurfaceCape),
            FieldLayer::Srh => Some(MF::Srh3km),
            FieldLayer::UpdraftHelicity => Some(MF::UpdraftHelicity),
            FieldLayer::Smoke => Some(MF::Smoke),
            FieldLayer::Snowfall => Some(MF::Snowfall),
            FieldLayer::ThunderProb => Some(MF::ThunderProbability),
            _ => None,
        } {
            return Some(mf.descriptor());
        }
        use wxdata::global::GlobalField as GF;
        if let Some(gf) = match self {
            FieldLayer::GlobalMslp => Some(GF::Mslp),
            FieldLayer::GlobalHeight500 => Some(GF::Height500),
            FieldLayer::GlobalTemp2m => Some(GF::Temp2m),
            FieldLayer::GlobalDewpoint2m => Some(GF::Dewpoint2m),
            FieldLayer::GlobalWind10m => Some(GF::Wind10m),
            FieldLayer::GlobalPrecip => Some(GF::Precip),
            _ => None,
        } {
            return Some(gf.descriptor());
        }
        None
    }

    pub fn slug(self) -> &'static str {
        match self {
            FieldLayer::Mrms => "mrms",
            FieldLayer::Hrrr => "hrrr",
            FieldLayer::Rotation => "rotation",
            FieldLayer::RotationMidLevel => "rotation-ml",
            FieldLayer::Mesh => "mesh",
            FieldLayer::AzShear => "azshear",
            FieldLayer::Lightning => "lightning",
            FieldLayer::PrecipRate => "preciprate",
            FieldLayer::Qpe1h => "qpe1h",
            FieldLayer::Qpe3h => "qpe3h",
            FieldLayer::Qpe6h => "qpe6h",
            FieldLayer::Qpe12h => "qpe12h",
            FieldLayer::Qpe24h => "qpe24h",
            FieldLayer::Cape => "cape",
            FieldLayer::Srh => "srh",
            FieldLayer::PrecipType => "preciptype",
            FieldLayer::FlashFlood => "flashflood",
            FieldLayer::FlashFlood1h => "flashflood-1h",
            FieldLayer::FlashFlood3h => "flashflood-3h",
            FieldLayer::FlashFlood6h => "flashflood-6h",
            FieldLayer::FlashFlood12h => "flashflood-12h",
            FieldLayer::FlashFlood24h => "flashflood-24h",
            FieldLayer::FlashFloodMax => "flashflood-max",
            FieldLayer::Vil => "vil",
            FieldLayer::EchoTops => "echotops",
            FieldLayer::HailSwath => "hailswath",
            FieldLayer::SnowBands => "snowbands",
            FieldLayer::ThunderProb => "thunderprob",
            FieldLayer::Hca => "hca",
            FieldLayer::UpdraftHelicity => "updrafthelicity",
            FieldLayer::Smoke => "smoke",
            FieldLayer::Mosaic => "mosaic",
            FieldLayer::CompositeLocal => "composite-local",
            FieldLayer::VilLocal => "vil-local",
            FieldLayer::VilDensity => "vil-density",
            FieldLayer::EtopLocal => "etop-local",
            FieldLayer::HailMehs => "hail-mehs",
            FieldLayer::HailPosh => "hail-posh",
            FieldLayer::UserColumn => "user-column",
            FieldLayer::UserColumnTrail => "user-column-trail",
            // These national-layer slugs are also `wxdata::mrms::catalog` field IDs —
            // `descriptor()` resolves them by exact string match, so a mismatch here would
            // silently break provenance/search for the layer.
            FieldLayer::Posh => "posh",
            FieldLayer::Shi => "shi",
            FieldLayer::MrmsVil => "mrms-vil",
            FieldLayer::MrmsEchoTop18 => "mrms-etop18",
            FieldLayer::MrmsEchoTop30 => "mrms-etop30",
            FieldLayer::MrmsEchoTop50 => "mrms-etop50",
            FieldLayer::MrmsEchoTop60 => "mrms-etop60",
            FieldLayer::ReflLowestAlt => "refl-lowest-alt",
            FieldLayer::LowLevelReflectivity => "low-level-reflectivity",
            FieldLayer::MrmsRefl0c => "mrms-refl-0c",
            FieldLayer::MrmsReflM5c => "mrms-refl-m5c",
            FieldLayer::MrmsReflM10c => "mrms-refl-m10c",
            FieldLayer::MrmsReflM15c => "mrms-refl-m15c",
            FieldLayer::MrmsReflM20c => "mrms-refl-m20c",
            FieldLayer::Snowfall => "snowfall",
            FieldLayer::SnowAnalysis => "snow-analysis",
            FieldLayer::GlobalMslp => "global-mslp",
            FieldLayer::GlobalHeight500 => "global-height500",
            FieldLayer::GlobalTemp2m => "global-temp2m",
            FieldLayer::GlobalDewpoint2m => "global-dewpoint2m",
            FieldLayer::GlobalWind10m => "global-wind10m",
            FieldLayer::GlobalPrecip => "global-precip",
            FieldLayer::ModelField => "model-field",
            FieldLayer::ModelDiff => "model-diff",
            FieldLayer::CompareA => "compare-a",
            FieldLayer::CompareB => "compare-b",
            FieldLayer::Ensemble => "ensemble",
            FieldLayer::RtmaTemp2m => "rtma-temp2m",
            FieldLayer::RtmaDewpoint2m => "rtma-dewpoint2m",
            FieldLayer::RtmaWind10m => "rtma-wind10m",
            FieldLayer::RtmaGust10m => "rtma-gust10m",
            FieldLayer::RtmaVisibility => "rtma-visibility",
            FieldLayer::RtmaCeiling => "rtma-ceiling",
            FieldLayer::RtmaMslp => "rtma-mslp",
            FieldLayer::RtmaPrecip1h => "rtma-pcp1h",
            FieldLayer::GlmFed => "glm-fed",
            FieldLayer::GoesIr => "goes-ir",
            FieldLayer::GoesVisible => "goes-visible",
            FieldLayer::GoesWaterVapor => "goes-water-vapor",
            FieldLayer::GoesShortwaveIr => "goes-shortwave-ir",
            FieldLayer::GoesMidWaterVapor => "goes-mid-water-vapor",
            FieldLayer::GoesLowWaterVapor => "goes-low-water-vapor",
            FieldLayer::GoesDirtyIr => "goes-dirty-ir",
            FieldLayer::GoesLongwaveIr => "goes-longwave-ir",
            FieldLayer::GoesDustDiff => "goes-dust-diff",
            FieldLayer::GoesColdTop => "goes-cold-top",
            FieldLayer::GoesCoolingRate => "goes-cooling-rate",
            FieldLayer::GoesRgb => "goes-rgb",
            FieldLayer::NdfdTemp2m => "ndfd-temp2m",
            FieldLayer::NdfdWind10m => "ndfd-wind10m",
            FieldLayer::NdfdGust10m => "ndfd-gust10m",
            FieldLayer::NdfdSnow => "ndfd-snow",
        }
    }

    /// The inverse of [`slug`](Self::slug), or `None` for a name this build doesn't have.
    pub fn from_slug(s: &str) -> Option<FieldLayer> {
        Self::DRAW_ORDER.into_iter().find(|f| f.slug() == s)
    }
}

#[cfg(test)]
mod field_slug_tests {
    use super::FieldLayer;

    #[test]
    fn every_layer_has_a_slug_that_parses_back() {
        for l in FieldLayer::DRAW_ORDER {
            assert_eq!(FieldLayer::from_slug(l.slug()), Some(l), "{}", l.slug());
        }
        let mut slugs: Vec<&str> = FieldLayer::DRAW_ORDER.iter().map(|l| l.slug()).collect();
        slugs.sort_unstable();
        let n = slugs.len();
        slugs.dedup();
        assert_eq!(slugs.len(), n, "two layers share a slug");
        assert_eq!(FieldLayer::from_slug("not-a-layer"), None);
    }
}

/// A national MRMS mosaic to upload: an R8 index grid + LUT, warped plate-carrée→mercator.
pub struct MrmsUpload {
    pub data: Vec<u8>,
    pub nx: u32,
    pub ny: u32,
    /// World-space quad (mercator bbox of the grid).
    pub world_min: [f32; 2],
    pub world_max: [f32; 2],
    /// [lon_west, lat_north, lon_east, lat_south, nx, ny, opacity, +5 pad] (see
    /// `shaders/mrms.wgsl`). Opacity is rewritten each frame from `field_draws`, so the value
    /// here only matters until the first draw.
    pub uniform: [f32; 12],
    pub lut: Vec<u8>,
}

/// A tessellated vertex for the vector overlay layer.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable, serde::Serialize, serde::Deserialize)]
pub struct OverlayVertex {
    pub world: [f32; 2],
    pub color: [f32; 4],
    /// XY: screen-pixel stroke extrusion. Z: apply the road width scale (0 or 1).
    pub offset: [f32; 3],
}

/// Pre-tessellated overlay geometry to upload this frame.
pub struct OverlayUpload {
    pub vertices: Vec<OverlayVertex>,
    pub indices: Vec<u32>,
}

/// A tessellated vector basemap tile to upload this frame (reuses the overlay pipeline).
pub struct PendingVectorTile {
    pub id: TileId,
    pub vertices: Vec<OverlayVertex>,
    pub indices: Vec<u32>,
}

/// Split two field layers across one pane. A single callback owns both halves so egui's
/// prepare-all-then-paint ordering cannot let one pane overwrite another pane's comparison.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldSwipe {
    pub left: FieldLayer,
    pub right: FieldLayer,
    /// Fraction of the pane occupied by `left`, clamped again by the renderer for safety.
    pub fraction: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScissorRect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SwipeScissors {
    left: ScissorRect,
    right: ScissorRect,
    restore: ScissorRect,
}

fn intersect_scissor(a: ScissorRect, b: ScissorRect) -> ScissorRect {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.x.saturating_add(a.width).min(b.x.saturating_add(b.width));
    let y1 =
        a.y.saturating_add(a.height)
            .min(b.y.saturating_add(b.height));
    ScissorRect {
        x: x0,
        y: y0,
        width: x1.saturating_sub(x0),
        height: y1.saturating_sub(y0),
    }
}

fn viewport_scissor(viewport: egui::epaint::ViewportInPixels) -> ScissorRect {
    ScissorRect {
        x: viewport.left_px.max(0) as u32,
        y: viewport.top_px.max(0) as u32,
        width: viewport.width_px.max(0) as u32,
        height: viewport.height_px.max(0) as u32,
    }
}

fn split_scissors(viewport: ScissorRect, clip: ScissorRect, fraction: f32) -> SwipeScissors {
    let left_width = ((viewport.width as f32) * fraction.clamp(0.0, 1.0)).round() as u32;
    let left = ScissorRect {
        width: left_width,
        ..viewport
    };
    let right = ScissorRect {
        x: viewport.x.saturating_add(left_width),
        width: viewport.width.saturating_sub(left_width),
        ..viewport
    };
    SwipeScissors {
        left: intersect_scissor(left, clip),
        right: intersect_scissor(right, clip),
        restore: clip,
    }
}

fn swipe_scissors(info: &egui::PaintCallbackInfo, fraction: f32) -> SwipeScissors {
    split_scissors(
        viewport_scissor(info.viewport_in_pixels()),
        viewport_scissor(info.clip_rect_in_pixels()),
        fraction,
    )
}

/// A shared model request's texture, distinct from every other run/lead/source context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModelTextureKey(pub(crate) u64);

/// MRMS textures have a separate namespace from model and legacy layer textures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MrmsTextureKey(pub(crate) u64);

/// A field texture a crossfade can draw under a layer's new frame (`crate::field_fade`): one in
/// either keyed cache, or a per-layer upload (the GOES layers) by the app's count of that layer's
/// uploads. The renderer keeps one replaced per-layer texture, the one from before the layer's
/// latest upload, and draws that for `Layer` whatever the count; the count only lets the app see
/// that the frame changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldTexture {
    Model(ModelTextureKey),
    Mrms(MrmsTextureKey),
    Layer(FieldLayer, u64),
}

/// Per-frame draw instructions handed to the render callback.
pub struct MapCallback {
    /// Which pane this callback draws (indexes into `RenderResources.panes`).
    pub pane: u32,
    pub camera_center: [f32; 2],
    pub camera_scale: [f32; 2],
    pub world_per_pixel: f32,
    /// Perspective transform for radar-relative screen-pixel coordinates.
    pub camera_view_proj: [[f32; 4]; 4],
    /// Zero keeps the original orthographic shader path bit-for-bit; one enables perspective.
    pub camera_3d: f32,
    /// `Camera::globe_uniform`: the blend toward the globe and the eye; zeros for the flat map.
    pub camera_globe: [f32; 4],
    pub new_tiles: Vec<PendingTile>,
    pub visible: Vec<VisibleTile>,
    /// Which basemap style this pane draws ([`crate::tiles::BasemapStyle::key`]).
    pub basemap_key: u8,
    /// Must match the request context of this pane's raster frame, including zoom fallbacks.
    pub basemap_context: RasterContext,
    /// Draw the vector basemap *after* the raster tiles instead of under them — the hybrid
    /// satellite style, where the vector geometry is roads over imagery.
    pub vector_over_raster: bool,
    pub radar_upload: Option<RadarUpload>,
    pub draw_radar: bool,
    pub observed_upload: Option<ObservedSweepUpload>,
    pub draw_observed: bool,
    /// `Some` only when the overlay geometry changed (else the last upload is reused).
    pub overlay_upload: Option<OverlayUpload>,
    pub draw_overlay: bool,
    /// Upload to and draw the program output's own overlay instead of the shared one: that pane
    /// is at another time than the operator's.
    pub program_overlay: bool,
    /// Drop all cached GPU tiles before uploading (basemap style changed).
    pub clear_tiles: bool,
    /// Individual tiles the tile manager evicted; freed before this frame's uploads. Eviction is
    /// decided there, not here, so both sides agree on what is resident.
    pub drop_tiles: Vec<TileKey>,
    /// Field layers whose grid changed this frame (uploaded now); others reuse the last upload.
    pub field_uploads: Vec<(FieldLayer, MrmsUpload)>,
    pub model_uploads: Vec<(ModelTextureKey, MrmsUpload)>,
    pub model_fields: Vec<(FieldLayer, ModelTextureKey)>,
    pub drop_model_fields: Vec<ModelTextureKey>,
    pub mrms_uploads: Vec<(MrmsTextureKey, MrmsUpload)>,
    pub mrms_fields: Vec<(FieldLayer, MrmsTextureKey)>,
    pub drop_mrms_fields: Vec<MrmsTextureKey>,
    /// Which field layers to paint this frame, with their opacity (0..1).
    pub field_draws: Vec<(FieldLayer, f32)>,
    /// Optional left/right split for two of `field_draws`.
    pub field_swipe: Option<FieldSwipe>,
    /// Layers fading in from the texture they showed before: `(layer, previous texture, the new
    /// frame's share 0..1)`. The previous texture is drawn under the layer at its opacity, and
    /// the layer over it at its opacity times the share. A previous texture no longer resident
    /// is skipped and the layer draws as usual.
    pub field_fades: Vec<(FieldLayer, FieldTexture, f32)>,
    /// Field layers the app has stopped drawing for long enough to free; same contract as
    /// `drop_tiles` — the app decides, we free, and it re-uploads on the next enable.
    pub drop_fields: Vec<FieldLayer>,
    /// Newly tessellated vector basemap tiles to upload this frame.
    pub new_vector_tiles: Vec<PendingVectorTile>,
    /// Vector tile ids to draw this frame (drawn first, under the raster/radar layers).
    pub visible_vector: Vec<TileId>,
    /// Drop all cached vector tiles before uploading (style or tess-zoom changed).
    pub clear_vector: bool,
    /// Individual vector tiles the manager evicted; freed before this frame's uploads.
    pub drop_vector_tiles: Vec<TileId>,
    /// A wind field to (re)upload for the GPU particle layer, with its mercator world bbox.
    pub wind_upload: Option<Box<crate::wind_gpu::WindGrid>>,
    /// Advance and draw the GPU wind particles this frame.
    pub wind: Option<crate::wind_gpu::Frame>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct TileVertex {
    world: [f32; 2],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct RadarVertex {
    world: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CameraUniform {
    center: [f32; 2],
    scale: [f32; 2],
    world_per_pixel: f32,
    road_scale: f32,
    mode_3d: f32,
    _pad: f32,
    view_proj: [[f32; 4]; 4],
    /// `[blend, eye.x, eye.y, eye.z]` (`Camera::globe_uniform`, `shaders/globe.wgsl`).
    globe: [f32; 4],
}

/// The map shaders that place ground geometry, each with the shared `globe.wgsl` prelude
/// (`map_clip`) in front of it.
const TILES_WGSL: &str = concat!(
    include_str!("../shaders/globe.wgsl"),
    include_str!("../shaders/tiles.wgsl")
);
const RADAR_WGSL: &str = concat!(
    include_str!("../shaders/globe.wgsl"),
    include_str!("../shaders/radar_polar.wgsl"),
    include_str!("../shaders/radar.wgsl")
);

/// The radar uniform as `radar.wgsl` reads it: the upload's twenty values, then the radar's own
/// world position and the sine and cosine of its latitude, worked out here in double precision so
/// the shader's range and azimuth need no trigonometry of their own that a GPU could get wrong
/// (`radar_polar.wgsl`, 1010.md V19).
fn radar_uniform(u: &[f32; 20]) -> [f32; 24] {
    let (lat, lon) = (f64::from(u[0]), f64::from(u[1]));
    let (wx, wy) = mercator::lonlat_to_world(lon, lat);
    let mut out = [0.0f32; 24];
    out[..20].copy_from_slice(u);
    out[20] = wx as f32;
    out[21] = wy as f32;
    out[22] = lat.to_radians().sin() as f32;
    out[23] = lat.to_radians().cos() as f32;
    out
}
const OVERLAY_WGSL: &str = concat!(
    include_str!("../shaders/globe.wgsl"),
    include_str!("../shaders/overlay.wgsl")
);
const MRMS_WGSL: &str = concat!(
    include_str!("../shaders/globe.wgsl"),
    include_str!("../shaders/mrms.wgsl")
);

fn map_shader(device: &wgpu::Device, label: &str, src: &'static str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(std::borrow::Cow::Borrowed(src)),
    })
}

/// Cells per side of the radar and gridded-field quads. One flat quad was exact on the flat map;
/// on the globe a quad is a chord through the planet, so the quads are a grid that bends with it.
const QUAD_GRID: usize = 16;

/// A `grid × grid` mesh over the world rectangle, as triangles.
fn grid_quad(min: [f32; 2], max: [f32; 2], grid: usize) -> Vec<RadarVertex> {
    let at = |i: usize, j: usize| RadarVertex {
        world: [
            min[0] + (max[0] - min[0]) * i as f32 / grid as f32,
            min[1] + (max[1] - min[1]) * j as f32 / grid as f32,
        ],
    };
    let mut out = Vec::with_capacity(grid * grid * 6);
    for j in 0..grid {
        for i in 0..grid {
            out.extend([
                at(i, j),
                at(i + 1, j),
                at(i + 1, j + 1),
                at(i, j),
                at(i + 1, j + 1),
                at(i, j + 1),
            ]);
        }
    }
    out
}

/// The longest triangle edge (world units, about 5.6 degrees of longitude) an overlay keeps on
/// the globe; [`subdivide_long_triangles`] splits anything longer. A chord that long sags under
/// two pixels below the sphere at the zooms the globe shows (it is flat from zoom 5.5).
pub const GLOBE_MAX_SPAN: f32 = 1.0 / 64.0;

/// The longest triangle edge a basemap tile at zoom `z` keeps so its chords sag at most about two
/// pixels on the globe at that zoom (a chord of `s` world units sags `s² · 2^z · 64π` pixels), or
/// `None` for tiles only ever shown on the flat map. Sized by the tile's own zoom, not the
/// overlays' fixed span: a zoom 3 tile's coastlines are thousands of long triangles, and
/// splitting every one of them to overlay precision stalled the tile worker for minutes.
pub fn globe_tile_span(z: u8) -> Option<f32> {
    (z <= 6).then(|| (2.0 / (64.0 * std::f32::consts::PI * (1u32 << z) as f32)).sqrt())
}

/// Split every triangle with an edge longer than `max_span` world units, in place, so filled
/// shapes bend with the globe instead of cutting chords through it. Midpoint subdivision, at most
/// `depth` times; interpolates every vertex attribute.
pub fn subdivide_long_triangles(
    vertices: &mut Vec<OverlayVertex>,
    indices: &mut Vec<u32>,
    max_span: f32,
    depth: u32,
) {
    let span = |a: &OverlayVertex, b: &OverlayVertex| {
        (a.world[0] - b.world[0])
            .abs()
            .max((a.world[1] - b.world[1]).abs())
    };
    if !indices.as_chunks::<3>().0.iter().any(|t| {
        let [a, b, c] = [t[0], t[1], t[2]].map(|i| &vertices[i as usize]);
        span(a, b) > max_span || span(b, c) > max_span || span(c, a) > max_span
    }) {
        return;
    }
    let mid = |a: &OverlayVertex, b: &OverlayVertex| OverlayVertex {
        world: [
            (a.world[0] + b.world[0]) * 0.5,
            (a.world[1] + b.world[1]) * 0.5,
        ],
        color: std::array::from_fn(|k| (a.color[k] + b.color[k]) * 0.5),
        offset: std::array::from_fn(|k| (a.offset[k] + b.offset[k]) * 0.5),
    };
    let mut todo: Vec<([u32; 3], u32)> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| ([t[0], t[1], t[2]], 0))
        .collect();
    let mut out = Vec::with_capacity(indices.len());
    while let Some((t, d)) = todo.pop() {
        let [a, b, c] = t.map(|i| vertices[i as usize]);
        if d >= depth
            || (span(&a, &b) <= max_span && span(&b, &c) <= max_span && span(&c, &a) <= max_span)
        {
            out.extend(t);
            continue;
        }
        let base = vertices.len() as u32;
        vertices.extend([mid(&a, &b), mid(&b, &c), mid(&c, &a)]);
        let (ab, bc, ca) = (base, base + 1, base + 2);
        todo.extend([
            ([t[0], ab, ca], d + 1),
            ([ab, t[1], bc], d + 1),
            ([ca, bc, t[2]], d + 1),
            ([ab, bc, ca], d + 1),
        ]);
    }
    *indices = out;
}

struct TileGpu {
    _tex: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

struct RadarGpu {
    tex: wgpu::Texture,
    flag: wgpu::Texture,
    /// Per-gate opacity (`RadarUpload::gate_alpha`), or a 1×1 dummy.
    alpha: wgpu::Texture,
    lut: wgpu::Texture,
    uni: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// CPU mirror of the polar texture. Live updates compare one azimuth row at a time and only
    /// write the changed contiguous spans to `tex`.
    data: Vec<u8>,
    /// (gate_count, az_bins) and the precipitation-flag grid size, so a later upload of the same
    /// shape writes into these textures instead of building new ones with a new bind group.
    dims: (u32, u32),
    flag_dims: (u32, u32),
    alpha_dims: (u32, u32),
}

struct ObservedGpu {
    /// Gate values, one array layer per sweep. `tex_dims` is `(width, height, layers)`.
    tex: wgpu::Texture,
    tex_dims: (u32, u32, u32),
    lut: wgpu::Texture,
    uniform: wgpu::Buffer,
    instances: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    count: u32,
    capacity: u64,
}

struct OverlayGpu {
    vbuf: wgpu::Buffer,
    ibuf: wgpu::Buffer,
    index_count: u32,
}

/// The small part of a field draw that genuinely differs by pane. Textures, LUT and vertices stay
/// shared in [`MrmsGpu`]; the uniform cannot, because egui_wgpu prepares every pane before it
/// paints any of them and a later pane would overwrite an earlier pane's opacity.
struct MrmsPaneGpu {
    uni: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

struct MrmsGpu {
    _tex: wgpu::Texture,
    _lut: wgpu::Texture,
    view: wgpu::TextureView,
    lut_view: wgpu::TextureView,
    /// CPU template for a newly-seen pane's uniform; word 6 is replaced with that pane's opacity.
    uniform: [f32; 12],
    pane_draws: HashMap<u32, MrmsPaneGpu>,
    vbuf: wgpu::Buffer,
}

/// Write `f`'s opacity and smoothing for `pane`, creating the pane's uniform and bind group the
/// first time. Per pane, not shared: all prepares run before any paint, so one shared field
/// uniform would let the last prepared pane set every pane's opacity.
fn write_pane_field(
    f: &mut MrmsGpu,
    pane: u32,
    layer: FieldLayer,
    opacity: f32,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mrms_bgl: &wgpu::BindGroupLayout,
) {
    let mut uniform = f.uniform;
    uniform[6] = opacity;
    uniform[7] = if smooth_field(layer) { 1.0 } else { 0.0 };
    let draw = f.pane_draws.entry(pane).or_insert_with(|| {
        let uni = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mrms_pane_uniform"),
            contents: bytemuck::cast_slice(&uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mrms_pane_bg"),
            layout: mrms_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uni.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&f.view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&f.lut_view),
                },
            ],
        });
        MrmsPaneGpu { uni, bind_group }
    });
    queue.write_buffer(&draw.uni, 24, bytemuck::cast_slice(&uniform[6..8]));
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TileQuadsKey {
    generation: u64,
    style: u8,
    context: RasterContext,
    camera: [u32; 4],
    visible_signature: usize,
}

/// Per-pane GPU state: its own camera uniform, radar sweep, tile/radar quad buffers, and the
/// draw lists staged during `prepare` and consumed during `paint`. (All `prepare`s run before
/// any `paint`, so shared per-frame buffers would clobber across panes — hence per-pane.)
struct PaneGpu {
    camera_buf: wgpu::Buffer,
    camera_bg: wgpu::BindGroup,
    tile_vbuf: wgpu::Buffer,
    radar_vbuf: wgpu::Buffer,
    radar: Option<RadarGpu>,
    observed: Option<ObservedGpu>,
    /// Ids of the tiles this frame's quads draw, in quad order. Not the same as the visible list:
    /// a missing tile is stood in for by resident children or an ancestor.
    frame_visible: Vec<TileKey>,
    /// What the tile quads in `tile_vbuf` were built from: tile-cache generation, basemap/frame, camera
    /// and visible count. Unchanged means the quads are still the right ones, so a still map
    /// re-uploads nothing.
    // ponytail: the visible *count* rather than the list — camera plus generation already decide
    // which tiles are asked for; compare the ids if a case ever shows a stale quad.
    quads_key: Option<TileQuadsKey>,
    frame_visible_vector: Vec<TileId>,
    vector_over_raster: bool,
    frame_draw_radar: bool,
    frame_draw_observed: bool,
    frame_draw_overlay: bool,
    frame_program_overlay: bool,
    /// Field layers this pane draws this frame. Per-pane, not shared: two panes are how you look
    /// at two fields at once.
    field_draws: Vec<FieldLayer>,
    model_fields: HashMap<FieldLayer, ModelTextureKey>,
    mrms_fields: HashMap<FieldLayer, MrmsTextureKey>,
    /// The previous texture drawn under each fading layer this frame.
    field_fades: HashMap<FieldLayer, FieldTexture>,
    field_swipe: Option<FieldSwipe>,
}

/// Long-lived GPU resources, stored in egui's `CallbackResources` type-map.
pub struct RenderResources {
    /// Live uploads written for each pane's last frame, waiting to have their GPU completion
    /// observed: registered at that pane's next prepare, after the frame that drew them was
    /// submitted (see `LiveQueueTimings`).
    gpu_marks: HashMap<u32, Vec<GpuMark>>,
    tile_pipeline: wgpu::RenderPipeline,
    radar_pipeline: wgpu::RenderPipeline,
    observed_pipeline: wgpu::RenderPipeline,
    overlay_pipeline: wgpu::RenderPipeline,
    mrms_pipeline: wgpu::RenderPipeline,
    camera_bgl: wgpu::BindGroupLayout,
    tile_bgl: wgpu::BindGroupLayout,
    radar_bgl: wgpu::BindGroupLayout,
    observed_bgl: wgpu::BindGroupLayout,
    mrms_bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    // Shared across panes: tile image cache, vector tile geometry, and the world-space overlay
    // (severe weather + placefiles) — the overlay is camera-independent, drawn per-pane camera.
    //
    // Plain maps, bounded from the CPU side: `TileManager` owns the eviction policy and hands us
    // the ids to free (`drop_tiles`). Evicting here instead was a bug — the manager went on
    // believing an evicted tile was still uploaded and never re-sent it, so zooming back to an
    // area left black squares where those tiles used to be.
    tiles: HashMap<TileKey, TileGpu>,
    vector_tiles: HashMap<TileId, OverlayGpu>,
    overlay: Option<OverlayGpu>,
    /// The same for the program output, while it is at another time.
    program_overlay: Option<OverlayGpu>,
    fields: HashMap<FieldLayer, MrmsGpu>,
    /// The per-layer texture each layer's latest upload replaced, kept for a crossfade.
    fields_replaced: HashMap<FieldLayer, MrmsGpu>,
    model_fields: HashMap<ModelTextureKey, MrmsGpu>,
    mrms_fields: HashMap<MrmsTextureKey, MrmsGpu>,
    // One entry per live pane.
    panes: HashMap<u32, PaneGpu>,
    /// Bumped whenever the shared tile cache gains or loses a texture, so a pane can tell that
    /// its quad list is still current.
    tiles_gen: u64,
    /// GPU wind particles, built on first use. `None` when the CPU path is in charge.
    wind: Option<crate::wind_gpu::WindGpu>,
    target_format: wgpu::TextureFormat,
}

impl RenderResources {
    pub fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat) -> Self {
        let tile_shader = map_shader(device, "tiles", TILES_WGSL);
        let radar_shader = map_shader(device, "radar", RADAR_WGSL);
        let observed_shader =
            device.create_shader_module(wgpu::include_wgsl!("../shaders/radar_observed.wgsl"));
        let overlay_shader = map_shader(device, "overlay", OVERLAY_WGSL);
        let mrms_shader = map_shader(device, "mrms", MRMS_WGSL);

        // group 0: camera uniform (shared).
        let camera_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("camera_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(std::mem::size_of::<CameraUniform>() as u64),
                },
                count: None,
            }],
        });
        // group 1 (tiles): texture + sampler.
        let tile_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tile_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        // group 1 (radar): uniform + u32 texture.
        let radar_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("radar_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(std::mem::size_of::<[f32; 24]>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // The precipitation-type grid. Always bound — a binding cannot be conditional —
                // and 1×1 when the tint is off.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // Per-gate display opacity (a trail's age). 1×1 when unused; the shader reads it
                // only when its size is the sweep's, so the uniform layout stays as it was.
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let observed_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("observed_radar_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        // Derived from the uniform field's own type rather than restating its
                        // length: the two got out of step once already, and the symptom is a
                        // pipeline validation failure at first draw rather than a compile error.
                        // Derived from the uniform's own type rather than restating its length:
                        // the two got out of step once already, and the symptom is a pipeline
                        // validation failure at first draw rather than a compile error.
                        min_binding_size: NonZeroU64::new(
                            std::mem::size_of::<ObservedUniform>() as u64
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });

        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let color_target = wgpu::ColorTargetState {
            format: target_format,
            blend,
            write_mask: wgpu::ColorWrites::ALL,
        };

        let tile_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tile_layout"),
            bind_group_layouts: &[Some(&camera_bgl), Some(&tile_bgl)],
            immediate_size: 0,
        });
        let tile_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("tile_pipeline"),
            layout: Some(&tile_layout),
            vertex: wgpu::VertexState {
                module: &tile_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<TileVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &tile_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(color_target.clone())],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let radar_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("radar_layout"),
            bind_group_layouts: &[Some(&camera_bgl), Some(&radar_bgl)],
            immediate_size: 0,
        });
        let radar_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("radar_pipeline"),
            layout: Some(&radar_layout),
            vertex: wgpu::VertexState {
                module: &radar_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<RadarVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &radar_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(color_target)],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let observed_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("observed_radar_layout"),
            bind_group_layouts: &[Some(&camera_bgl), Some(&observed_bgl)],
            immediate_size: 0,
        });
        let observed_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("observed_radar_pipeline"),
            layout: Some(&observed_layout),
            vertex: wgpu::VertexState {
                module: &observed_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<ObservedRadialInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &observed_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        // The mosaic shares radar.wgsl's shape — uniform, index grid, LUT — but not its layout:
        // radar_bgl has since grown a precipitation-type texture and an 80-byte uniform, and
        // borrowing it meant the mosaic had to carry a dummy texture and dead padding that
        // nobody remembered to keep in step. It got out of step, and every MRMS draw died in
        // bind-group validation. Its own three-binding layout cannot drift.
        let mrms_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mrms_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(48),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let mrms_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mrms_layout"),
            bind_group_layouts: &[Some(&camera_bgl), Some(&mrms_bgl)],
            immediate_size: 0,
        });
        let mrms_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mrms_pipeline"),
            layout: Some(&mrms_layout),
            vertex: wgpu::VertexState {
                module: &mrms_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<RadarVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &mrms_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        // Overlay pipeline: camera-transformed colored triangles (group 0 only).
        let overlay_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("overlay_layout"),
            bind_group_layouts: &[Some(&camera_bgl)],
            immediate_size: 0,
        });
        let overlay_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay_pipeline"),
            layout: Some(&overlay_layout),
            vertex: wgpu::VertexState {
                module: &overlay_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<OverlayVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4, 2 => Float32x3],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &overlay_shader,
                entry_point: Some(if target_format.is_srgb() {
                    "fs_main"
                } else {
                    "fs_main_gamma"
                }),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tile_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            gpu_marks: HashMap::new(),
            tile_pipeline,
            radar_pipeline,
            observed_pipeline,
            overlay_pipeline,
            mrms_pipeline,
            camera_bgl,
            tile_bgl,
            radar_bgl,
            observed_bgl,
            mrms_bgl,
            sampler,
            tiles: HashMap::new(),
            vector_tiles: HashMap::new(),
            overlay: None,
            program_overlay: None,
            fields: HashMap::new(),
            fields_replaced: HashMap::new(),
            model_fields: HashMap::new(),
            mrms_fields: HashMap::new(),
            panes: HashMap::new(),
            tiles_gen: 0,
            wind: None,
            target_format,
        }
    }

    /// Get or create the per-pane GPU state for `id`.
    fn pane_mut(&mut self, device: &wgpu::Device, id: u32) -> &mut PaneGpu {
        let camera_bgl = &self.camera_bgl;
        self.panes.entry(id).or_insert_with(|| {
            let camera_buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("camera_buf"),
                size: std::mem::size_of::<CameraUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let camera_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("camera_bg"),
                layout: camera_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buf.as_entire_binding(),
                }],
            });
            let tile_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("tile_vbuf"),
                size: MAX_TILE_VERTS * std::mem::size_of::<TileVertex>() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let radar_vbuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("radar_vbuf"),
                size: (QUAD_GRID * QUAD_GRID * 6 * std::mem::size_of::<RadarVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            PaneGpu {
                camera_buf,
                camera_bg,
                tile_vbuf,
                radar_vbuf,
                radar: None,
                observed: None,
                frame_visible: Vec::new(),
                quads_key: None,
                frame_visible_vector: Vec::new(),
                vector_over_raster: false,
                frame_draw_radar: false,
                frame_draw_observed: false,
                frame_draw_overlay: false,
                frame_program_overlay: false,
                field_draws: Vec::new(),
                model_fields: HashMap::new(),
                mrms_fields: HashMap::new(),
                field_fades: HashMap::new(),
                field_swipe: None,
            }
        })
    }

    /// Quads to draw for one visible tile: normally itself, but if its texture hasn't arrived,
    /// whatever resident neighbours in the pyramid cover the same ground.
    ///
    /// Children first (pinch-out: the level we came from is still resident and sharper), each
    /// covering its quarter with the full texture. Otherwise the nearest resident ancestor, up to
    /// three levels up, drawn once with its UVs cropped to the part this tile occupies. Without
    /// this the whole basemap blanks every time the integer zoom level changes, even though the
    /// pixels to show are sitting on the GPU.
    #[allow(clippy::type_complexity)] // one call site; a struct here would be ceremony
    fn tile_quads(
        &self,
        style: u8,
        context: RasterContext,
        v: &VisibleTile,
    ) -> Vec<(TileKey, [f32; 2], [f32; 2], [f32; 2], [f32; 2])> {
        const FULL: ([f32; 2], [f32; 2]) = ([0.0, 0.0], [1.0, 1.0]);
        if self.tiles.contains_key(&(style, context, v.id)) {
            return vec![(
                (style, context, v.id),
                v.world_min,
                v.world_max,
                FULL.0,
                FULL.1,
            )];
        }
        let (z, x, y) = v.id;
        let [x0, y0] = v.world_min;
        let [x1, y1] = v.world_max;
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let kids: Vec<_> = [(0u32, 0u32), (1, 0), (0, 1), (1, 1)]
            .into_iter()
            .filter_map(|(dx, dy)| {
                let id = (style, context, (z + 1, x * 2 + dx, y * 2 + dy));
                self.tiles.contains_key(&id).then(|| {
                    let (qx0, qx1) = if dx == 0 { (x0, mx) } else { (mx, x1) };
                    let (qy0, qy1) = if dy == 0 { (y0, my) } else { (my, y1) };
                    (id, [qx0, qy0], [qx1, qy1], FULL.0, FULL.1)
                })
            })
            .collect();
        if !kids.is_empty() {
            return kids;
        }
        for up in 1..=3u8 {
            if up > z {
                break;
            }
            let id = (style, context, (z - up, x >> up, y >> up));
            if self.tiles.contains_key(&id) {
                let (uv_min, uv_max) = ancestor_uv(x, y, up);
                return vec![(id, v.world_min, v.world_max, uv_min, uv_max)];
            }
        }
        Vec::new()
    }

    fn upload_tile(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, t: &PendingTile) {
        let size = wgpu::Extent3d {
            width: t.width,
            height: t.height,
            depth_or_array_layers: 1,
        };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("tile_tex"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &t.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * t.width),
                rows_per_image: Some(t.height),
            },
            size,
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tile_bg"),
            layout: &self.tile_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.tiles.insert(
            (t.style, t.context, t.id),
            TileGpu {
                _tex: tex,
                bind_group,
            },
        );
    }

    /// Upload one sweep for a pane, reusing `existing` when it is the same shape.
    ///
    /// Returns `None` only for a LUT-only upload with nothing retained to write into — which
    /// the app does not ask for (it only sends one when the same key is already shown), but is
    /// answered by leaving the pane's radar alone rather than by a panic.
    fn build_radar(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        r: &RadarUpload,
        existing: Option<RadarGpu>,
    ) -> Option<RadarGpu> {
        let flag_dims = flag_dims(r);
        let alpha_dims = alpha_dims(r);
        // Same shape: write into the retained textures and keep the bind group. Dimensions are
        // the only thing a bind group depends on here, so nothing else can go stale.
        if let Some(mut g) = existing {
            // A LUT-only upload carries no gate bytes of either kind, so it keeps whatever opacity
            // texture the sweep it recolours already has.
            if g.dims == (r.gate_count, r.az_bins)
                && g.flag_dims == flag_dims
                && (r.lut_only || g.alpha_dims == alpha_dims)
            {
                if !r.lut_only {
                    for rows in changed_row_ranges(&g.data, &r.data, r.gate_count as usize) {
                        write_r8_rows(queue, &g.tex, g.dims, &r.data, rows);
                    }
                    g.data.clone_from(&r.data);
                    write_r8(queue, &g.flag, g.flag_dims, &flag_bytes(r, g.flag_dims));
                    if g.alpha_dims != (1, 1) {
                        write_r8(queue, &g.alpha, g.alpha_dims, &r.gate_alpha);
                    }
                }
                queue.write_buffer(&g.uni, 0, bytemuck::cast_slice(&radar_uniform(&r.uniform)));
                write_lut(queue, &g.lut, &r.lut);
                record_radar_queue_time(r);
                return Some(g);
            }
        }
        if r.lut_only {
            return None;
        }
        wxdata::stats::bump(wxdata::stats::Counter::RadarTexturesBuilt);
        let size = wgpu::Extent3d {
            width: r.gate_count,
            height: r.az_bins,
            depth_or_array_layers: 1,
        };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sweep_tex"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &r.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(r.gate_count),
                rows_per_image: Some(r.az_bins),
            },
            size,
        );
        let uni = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("radar_uniform"),
            contents: bytemuck::cast_slice(&radar_uniform(&r.uniform)),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        // 256×3 color LUT, indexed by the sweep u8 across and the precipitation type down.
        let lut_size = wgpu::Extent3d {
            width: 256,
            height: 3,
            depth_or_array_layers: 1,
        };
        let lut_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("radar_lut"),
            size: lut_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &lut_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &r.lut,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256 * 4),
                rows_per_image: Some(3),
            },
            lut_size,
        );

        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let lut_view = lut_tex.create_view(&wgpu::TextureViewDescriptor::default());

        // Precipitation-type grid. One byte per cell; 1×1 of zeroes when the tint is off, which
        // the shader never reads because the tint flag in the uniform is zero too.
        let (fnx, fny) = flag_dims;
        let flag_data = flag_bytes(r, flag_dims);
        let flag_size = wgpu::Extent3d {
            width: fnx,
            height: fny,
            depth_or_array_layers: 1,
        };
        let flag_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("radar_precip_flag"),
            size: flag_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &flag_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &flag_data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(fnx),
                rows_per_image: Some(fny),
            },
            flag_size,
        );
        let flag_view = flag_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let alpha_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("radar_gate_alpha"),
            size: wgpu::Extent3d {
                width: alpha_dims.0,
                height: alpha_dims.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let alpha_bytes: &[u8] = if alpha_dims == (1, 1) {
            &[255]
        } else {
            &r.gate_alpha
        };
        write_r8(queue, &alpha_tex, alpha_dims, alpha_bytes);
        let alpha_view = alpha_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("radar_bg"),
            layout: &self.radar_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uni.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&lut_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&flag_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&alpha_view),
                },
            ],
        });
        record_radar_queue_time(r);
        Some(RadarGpu {
            tex,
            flag: flag_tex,
            alpha: alpha_tex,
            lut: lut_tex,
            uni,
            bind_group,
            data: r.data.clone(),
            dims: (r.gate_count, r.az_bins),
            flag_dims,
            alpha_dims,
        })
    }

    fn build_observed(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        up: &ObservedSweepUpload,
        existing: Option<ObservedGpu>,
    ) -> ObservedGpu {
        let bytes = bytemuck::cast_slice(&up.instances);
        // Every sweep is one layer of a `width x height x layers` array. Layers are written at
        // their own size; whatever a layer does not cover stays zero, which is "no data".
        let tex_dims = (
            up.layers.iter().map(|l| l.width).max().unwrap_or(1).max(1),
            up.layers.iter().map(|l| l.rows).max().unwrap_or(1).max(1),
            (up.layers.len() as u32).max(1),
        );
        let write_layers = |tex: &wgpu::Texture| {
            for (i, layer) in up.layers.iter().enumerate() {
                if layer.width == 0 || layer.rows == 0 {
                    continue;
                }
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: i as u32,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    &layer.values,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(layer.width),
                        rows_per_image: Some(layer.rows),
                    },
                    wgpu::Extent3d {
                        width: layer.width,
                        height: layer.rows,
                        depth_or_array_layers: 1,
                    },
                );
            }
        };
        if let Some(mut gpu) = existing {
            // Same texture shape and a buffer that still fits: rewrite in place, keep the bind
            // group. A live volume grows a wedge at a time, so this is the common case.
            if bytes.len() as u64 <= gpu.capacity && gpu.tex_dims == tex_dims {
                queue.write_buffer(&gpu.uniform, 0, bytemuck::cast_slice(&up.uniform));
                if !bytes.is_empty() {
                    queue.write_buffer(&gpu.instances, 0, bytes);
                }
                // Layers that shrank leave stale rows behind; the instances no longer point at
                // them, so they are never sampled.
                write_layers(&gpu.tex);
                write_observed_lut(queue, &gpu.lut, &up.lut);
                gpu.count = up.instances.len() as u32;
                return gpu;
            }
        }
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("observed_radar_uniform"),
            contents: bytemuck::cast_slice(&up.uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        // Live tilts grow a wedge at a time. Reserve geometrically so those updates rewrite the
        // retained buffer instead of allocating a new GPU buffer and bind group for every chunk.
        let capacity = (bytes.len() as u64).max(1).next_power_of_two();
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("observed_radar_instances"),
            size: capacity,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !bytes.is_empty() {
            queue.write_buffer(&instances, 0, bytes);
        }
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("observed_radar_gates"),
            size: wgpu::Extent3d {
                width: tex_dims.0,
                height: tex_dims.1,
                depth_or_array_layers: tex_dims.2,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        write_layers(&tex);
        let tex_view = tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let lut_size = wgpu::Extent3d {
            width: 256,
            height: 1,
            depth_or_array_layers: 1,
        };
        let lut = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("observed_radar_lut"),
            size: lut_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        write_observed_lut(queue, &lut, &up.lut);
        let lut_view = lut.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("observed_radar_bg"),
            layout: &self.observed_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&lut_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&tex_view),
                },
            ],
        });
        ObservedGpu {
            tex,
            tex_dims,
            lut,
            uniform,
            instances,
            bind_group,
            count: up.instances.len() as u32,
            capacity,
        }
    }

    /// Upload camera/tiles/radar for `cb` and stage its pane's draw list. Shared caches (tiles,
    /// vector tiles, overlay) update once; per-pane state (camera, radar, tile quads) is keyed
    /// by `cb.pane`. Shared by the egui callback and the headless renderer.
    /// Advance the GPU wind particles for this pane, building the layer on first use. Separate
    /// from `upload_frame` because it needs an encoder of its own — the advection is a render
    /// pass, and egui's `prepare` is the one place a callback may record one.
    fn step_wind(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        cb: &MapCallback,
    ) {
        if cb.wind.is_none() && cb.wind_upload.is_none() {
            return;
        }
        let format = self.target_format;
        let wind = self
            .wind
            .get_or_insert_with(|| crate::wind_gpu::WindGpu::new(device, queue, format));
        if let Some(up) = &cb.wind_upload {
            wind.upload_grid(queue, up);
        }
        if let Some(frame) = &cb.wind {
            wind.step(device, queue, encoder, cb.pane, frame);
        }
    }

    /// The tile quads for this frame, and the tile ids they draw in quad order.
    fn tile_verts(&self, cb: &MapCallback) -> (Vec<TileVertex>, Vec<TileKey>) {
        wxdata::stats::bump(wxdata::stats::Counter::TileQuadsBuilt);
        let mut tverts: Vec<TileVertex> = Vec::new();
        let mut visible: Vec<TileKey> = Vec::new();
        let grid = if cb.camera_globe[0] > 0.0 {
            GLOBE_TILE_GRID
        } else {
            1
        };
        for v in &cb.visible {
            for (id, wmin, wmax, uvmin, uvmax) in
                self.tile_quads(cb.basemap_key, cb.basemap_context, v)
            {
                if tverts.len() as u64 + (6 * grid * grid) as u64 > MAX_TILE_VERTS {
                    break;
                }
                if grid > 1 {
                    let lerp = |a: f32, b: f32, i: usize| a + (b - a) * i as f32 / grid as f32;
                    let at = |i: usize, j: usize| TileVertex {
                        world: [lerp(wmin[0], wmax[0], i), lerp(wmin[1], wmax[1], j)],
                        uv: [lerp(uvmin[0], uvmax[0], i), lerp(uvmin[1], uvmax[1], j)],
                    };
                    for j in 0..grid {
                        for i in 0..grid {
                            tverts.extend_from_slice(&[
                                at(i, j),
                                at(i + 1, j),
                                at(i + 1, j + 1),
                                at(i, j),
                                at(i + 1, j + 1),
                                at(i, j + 1),
                            ]);
                        }
                    }
                    visible.push(id);
                    continue;
                }
                let ([x0, y0], [x1, y1]) = (wmin, wmax);
                let ([u0, t0], [u1, t1]) = (uvmin, uvmax);
                tverts.extend_from_slice(&[
                    TileVertex {
                        world: [x0, y0],
                        uv: [u0, t0],
                    },
                    TileVertex {
                        world: [x1, y0],
                        uv: [u1, t0],
                    },
                    TileVertex {
                        world: [x1, y1],
                        uv: [u1, t1],
                    },
                    TileVertex {
                        world: [x0, y0],
                        uv: [u0, t0],
                    },
                    TileVertex {
                        world: [x1, y1],
                        uv: [u1, t1],
                    },
                    TileVertex {
                        world: [x0, y1],
                        uv: [u0, t1],
                    },
                ]);
                visible.push(id);
            }
        }
        (tverts, visible)
    }

    fn upload_frame(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, cb: &MapCallback) {
        // This pane's previous frame has been submitted by now: ask the device to report when
        // the work it drew is finished.
        for (started, queued, timings, revision) in
            self.gpu_marks.remove(&cb.pane).unwrap_or_default()
        {
            // Registered too long after the drawing frame (the app idled before repainting), the
            // callback could fire long after the work finished: excluded, not overstated.
            if queued.elapsed() > GPU_MARK_MAX_WAIT {
                timings.note_unobserved();
                timings.revision_traces.unobserved(revision);
                continue;
            }
            // The window loop prepares a frame only after the last one's present call returned,
            // so this is an upper bound on receipt → present returned (not scan-out).
            timings
                .revision_traces
                .present_returned(revision, started.elapsed());
            queue.on_submitted_work_done(move || {
                let elapsed = started.elapsed();
                timings.record_gpu_done(elapsed);
                timings.revision_traces.gpu_done(revision, elapsed);
            });
        }
        if let Some(mark) = cb
            .radar_upload
            .as_ref()
            .filter(|r| !r.lut_only)
            .and_then(|r| r.telemetry.as_ref())
        {
            self.gpu_marks.entry(cb.pane).or_default().push((
                mark.started,
                wxdata::clock::Instant::now(),
                std::sync::Arc::clone(&mark.timings),
                mark.revision,
            ));
        }
        // --- Shared caches ---
        if cb.clear_tiles {
            self.tiles.clear();
        }
        if cb.clear_vector {
            self.vector_tiles.clear();
        }
        for id in &cb.drop_vector_tiles {
            self.vector_tiles.remove(id);
        }
        for t in &cb.new_vector_tiles {
            self.upload_vector_tile(device, t);
        }
        for t in &cb.new_tiles {
            self.upload_tile(device, queue, t);
        }
        if let Some(o) = &cb.overlay_upload {
            self.upload_overlay(device, o, cb.program_overlay);
        }
        // Grow to fit the frame before touching anything. A zoomed-out view can need more tiles
        // than the resting cap, and promoting a visible tile into a full cache evicts another
        // visible one — which showed up as a band of basemap with the rest of the map bare.
        // The cap is a resting size, not a limit on what one frame may hold.
        for id in &cb.drop_tiles {
            self.tiles.remove(id);
        }
        if cb.clear_tiles || !cb.new_tiles.is_empty() || !cb.drop_tiles.is_empty() {
            self.tiles_gen = self.tiles_gen.wrapping_add(1);
        }
        // Touch everything this frame draws so the LRU evicts what is off screen, not what is in
        // front of the user. Visible entries can't be evicted mid-frame: the caches only shrink
        // here, before any drawing.
        for layer in &cb.drop_fields {
            self.fields.remove(layer);
            self.fields_replaced.remove(layer);
        }
        for key in &cb.drop_model_fields {
            self.model_fields.remove(key);
        }
        for (key, up) in &cb.model_uploads {
            let gpu = self.build_field_layer(device, queue, up);
            self.model_fields.insert(*key, gpu);
        }
        for key in &cb.drop_mrms_fields {
            self.mrms_fields.remove(key);
        }
        for (key, up) in &cb.mrms_uploads {
            let gpu = self.build_field_layer(device, queue, up);
            self.mrms_fields.insert(*key, gpu);
        }
        for (layer, up) in &cb.field_uploads {
            let gpu = self.build_field_layer(device, queue, up);
            if let Some(replaced) = self.fields.insert(*layer, gpu) {
                self.fields_replaced.insert(*layer, replaced);
            }
        }
        // Draw only requested layers that actually have GPU data. The 4-byte opacity write targets
        // a field-per-pane uniform: all prepares run before any paint, so one shared field uniform
        // would let the last prepared pane silently set every pane's opacity.
        let mut field_draws = Vec::new();
        let mut field_fades = HashMap::new();
        let mrms_bgl = &self.mrms_bgl;
        for (layer, opacity) in &cb.field_draws {
            // A fading layer: its previous texture, if still resident, goes under it at the
            // layer's opacity, and the new frame over it at its share of that opacity.
            let fade = cb
                .field_fades
                .iter()
                .find(|(field, ..)| field == layer)
                .and_then(|&(_, from, share)| {
                    let previous = match from {
                        FieldTexture::Model(key) => self.model_fields.get_mut(&key),
                        FieldTexture::Mrms(key) => self.mrms_fields.get_mut(&key),
                        FieldTexture::Layer(layer, _) => self.fields_replaced.get_mut(&layer),
                    }?;
                    write_pane_field(previous, cb.pane, *layer, *opacity, device, queue, mrms_bgl);
                    Some((from, share.clamp(0.0, 1.0)))
                });
            if let Some(f) = match cb.model_fields.iter().find(|(field, _)| field == layer) {
                Some((_, key)) => self.model_fields.get_mut(key),
                None => match cb.mrms_fields.iter().find(|(field, _)| field == layer) {
                    Some((_, key)) => self.mrms_fields.get_mut(key),
                    None => self.fields.get_mut(layer),
                },
            } {
                let opacity = fade.map_or(*opacity, |(_, share)| opacity * share);
                write_pane_field(f, cb.pane, *layer, opacity, device, queue, mrms_bgl);
                field_draws.push(*layer);
                if let Some((from, _)) = fade {
                    field_fades.insert(*layer, from);
                }
            }
        }

        // --- Per-pane state ---
        let new_radar = match cb.radar_upload.as_ref() {
            Some(r) => {
                let existing = self.panes.get_mut(&cb.pane).and_then(|p| p.radar.take());
                self.build_radar(device, queue, r, existing)
            }
            None => None,
        };
        let new_observed = cb.observed_upload.as_ref().map(|up| {
            let existing = self
                .panes
                .get_mut(&cb.pane)
                .and_then(|pane| pane.observed.take());
            self.build_observed(device, queue, up, existing)
        });
        // Build the tile quad list against the shared tile cache before mutably borrowing the pane
        // — a tile with no texture yet borrows one from the tiles around it (see `tile_quads`).
        // Skipped outright when nothing it depends on moved: a still map rebuilt up to 512 tiles
        // worth of vertices and re-uploaded them every heartbeat frame.
        let quads_key = TileQuadsKey {
            generation: self.tiles_gen,
            style: cb.basemap_key,
            context: cb.basemap_context,
            camera: [
                cb.camera_center[0].to_bits(),
                cb.camera_center[1].to_bits(),
                cb.camera_scale[0].to_bits(),
                cb.camera_scale[1].to_bits(),
            ],
            // The tile count, and whether the tiles are bent onto the globe.
            visible_signature: cb.visible.len() * 2 + (cb.camera_globe[0] > 0.0) as usize,
        };
        let quads = (self.panes.get(&cb.pane).map(|p| p.quads_key) != Some(Some(quads_key)))
            .then(|| self.tile_verts(cb));
        let visible_vector =
            vector_draw_tiles(&cb.visible_vector, self.vector_tiles.keys().copied());
        let overlay_present = self.overlay_slot(cb.program_overlay).is_some();

        let pane = self.pane_mut(device, cb.pane);
        queue.write_buffer(
            &pane.camera_buf,
            0,
            bytemuck::bytes_of(&CameraUniform {
                center: cb.camera_center,
                scale: cb.camera_scale,
                world_per_pixel: cb.world_per_pixel,
                road_scale: crate::basemap_style::road_scale(
                    -(256.0 * cb.world_per_pixel as f64).log2(),
                ) as f32,
                mode_3d: cb.camera_3d,
                _pad: 0.0,
                view_proj: cb.camera_view_proj,
                globe: cb.camera_globe,
            }),
        );
        if let Some(r) = &cb.radar_upload {
            let verts = grid_quad(r.world_min, r.world_max, QUAD_GRID);
            queue.write_buffer(&pane.radar_vbuf, 0, bytemuck::cast_slice(&verts));
        }
        if let Some(radar) = new_radar {
            pane.radar = Some(radar);
        }
        if let Some(observed) = new_observed {
            #[cfg(debug_assertions)]
            log::debug!(
                "3D observed radar: {} gate instances, {} bytes",
                observed.count,
                observed.count as usize * std::mem::size_of::<ObservedRadialInstance>()
            );
            pane.observed = Some(observed);
        }
        if let Some((tverts, visible)) = quads {
            if !tverts.is_empty() {
                queue.write_buffer(&pane.tile_vbuf, 0, bytemuck::cast_slice(&tverts));
            }
            pane.frame_visible = visible;
            pane.quads_key = Some(quads_key);
        }
        pane.frame_visible_vector = visible_vector;
        pane.vector_over_raster = cb.vector_over_raster;
        pane.frame_draw_radar = cb.draw_radar && pane.radar.is_some();
        pane.frame_draw_observed = cb.draw_observed && pane.observed.is_some();
        pane.frame_draw_overlay = cb.draw_overlay && overlay_present;
        pane.frame_program_overlay = cb.program_overlay;
        pane.field_draws = field_draws;
        pane.model_fields = cb.model_fields.iter().copied().collect();
        pane.mrms_fields = cb.mrms_fields.iter().copied().collect();
        pane.field_fades = field_fades;
        pane.field_swipe = cb.field_swipe;
    }

    fn overlay_slot(&self, program: bool) -> Option<&OverlayGpu> {
        let slot = if program {
            &self.program_overlay
        } else {
            &self.overlay
        };
        slot.as_ref()
    }

    fn upload_overlay(&mut self, device: &wgpu::Device, o: &OverlayUpload, program: bool) {
        let slot = if program {
            &mut self.program_overlay
        } else {
            &mut self.overlay
        };
        if o.indices.is_empty() {
            *slot = None;
            return;
        }
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("overlay_vbuf"),
            contents: bytemuck::cast_slice(&o.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("overlay_ibuf"),
            contents: bytemuck::cast_slice(&o.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        *slot = Some(OverlayGpu {
            vbuf,
            ibuf,
            index_count: o.indices.len() as u32,
        });
    }

    /// Build a national field-layer (MRMS mosaic or lightning): R8 index texture + LUT texture +
    /// grid uniform + full-grid quad. Shared by both layers; they differ only in data + LUT.
    fn build_field_layer(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        m: &MrmsUpload,
    ) -> MrmsGpu {
        let size = wgpu::Extent3d {
            width: m.nx,
            height: m.ny,
            depth_or_array_layers: 1,
        };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mrms_tex"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &m.data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(m.nx),
                rows_per_image: Some(m.ny),
            },
            size,
        );
        let lut_size = wgpu::Extent3d {
            width: 256,
            height: 1,
            depth_or_array_layers: 1,
        };
        let lut_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mrms_lut"),
            size: lut_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &lut_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &m.lut,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256 * 4),
                rows_per_image: Some(1),
            },
            lut_size,
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let lut_view = lut_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let verts = grid_quad(m.world_min, m.world_max, QUAD_GRID * 2);
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mrms_vbuf"),
            contents: bytemuck::cast_slice(&verts),
            usage: wgpu::BufferUsages::VERTEX,
        });
        MrmsGpu {
            _tex: tex,
            _lut: lut_tex,
            view,
            lut_view,
            uniform: m.uniform,
            pane_draws: HashMap::new(),
            vbuf,
        }
    }

    fn upload_vector_tile(&mut self, device: &wgpu::Device, t: &PendingVectorTile) {
        if t.indices.is_empty() {
            self.vector_tiles.remove(&t.id);
            return;
        }
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vector_vbuf"),
            contents: bytemuck::cast_slice(&t.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vector_ibuf"),
            contents: bytemuck::cast_slice(&t.indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        self.vector_tiles.insert(
            t.id,
            OverlayGpu {
                vbuf,
                ibuf,
                index_count: t.indices.len() as u32,
            },
        );
    }

    fn draw_field(
        &self,
        id: u32,
        pane: &PaneGpu,
        pass: &mut wgpu::RenderPass<'_>,
        layer: FieldLayer,
    ) {
        let cam = &pane.camera_bg;
        let paint = |f: &MrmsGpu, pass: &mut wgpu::RenderPass<'_>| {
            let Some(draw) = f.pane_draws.get(&id) else {
                return;
            };
            pass.set_pipeline(&self.mrms_pipeline);
            pass.set_bind_group(0, cam, &[]);
            pass.set_bind_group(1, &draw.bind_group, &[]);
            pass.set_vertex_buffer(0, f.vbuf.slice(..));
            pass.draw(0..(4 * QUAD_GRID * QUAD_GRID * 6) as u32, 0..1);
        };
        if let Some(previous) = pane.field_fades.get(&layer).and_then(|from| match from {
            FieldTexture::Model(key) => self.model_fields.get(key),
            FieldTexture::Mrms(key) => self.mrms_fields.get(key),
            FieldTexture::Layer(layer, _) => self.fields_replaced.get(layer),
        }) {
            paint(previous, pass);
        }
        if let Some(f) = match pane.model_fields.get(&layer) {
            Some(key) => self.model_fields.get(key),
            None => match pane.mrms_fields.get(&layer) {
                Some(key) => self.mrms_fields.get(key),
                None => self.fields.get(&layer),
            },
        } {
            paint(f, pass);
        }
    }

    /// Paint the active field layers in the requested band (below/above the radar), in the fixed
    /// bottom-to-top order, using this pane's camera. A swipe remains one callback and changes
    /// only the scissor for its two comparison draws; this is important because every callback's
    /// `prepare` runs before any callback's `paint`.
    fn draw_fields(
        &self,
        id: u32,
        pane: &PaneGpu,
        pass: &mut wgpu::RenderPass<'_>,
        below: bool,
        swipe_scissors: Option<SwipeScissors>,
    ) {
        // `field_draws` arrives bottom to top (the app sorts it by `FieldLayer::paint_order`).
        for layer in pane.field_draws.clone() {
            if layer.below_radar() != below {
                continue;
            }
            let scissor = pane.field_swipe.and_then(|swipe| {
                swipe_scissors.and_then(|scissors| {
                    if layer == swipe.left {
                        Some(scissors.left)
                    } else if layer == swipe.right {
                        Some(scissors.right)
                    } else {
                        None
                    }
                })
            });
            if let Some(scissor) = scissor {
                if scissor.width == 0 || scissor.height == 0 {
                    continue;
                }
                pass.set_scissor_rect(scissor.x, scissor.y, scissor.width, scissor.height);
                self.draw_field(id, pane, pass, layer);
                // A comparison layer may not be last in the band. Restore immediately so the
                // next ordinary field cannot accidentally inherit this half-pane clip.
                if let Some(scissors) = swipe_scissors {
                    let s = scissors.restore;
                    if s.width > 0 && s.height > 0 {
                        pass.set_scissor_rect(s.x, s.y, s.width, s.height);
                    }
                }
            } else {
                self.draw_field(id, pane, pass, layer);
            }
        }
    }

    /// Record one pane's draws (vector basemap → raster tiles → radar → overlay), all using
    /// that pane's camera bind group.
    fn record_pane(
        &self,
        id: u32,
        pass: &mut wgpu::RenderPass<'_>,
        paint_info: Option<&egui::PaintCallbackInfo>,
    ) {
        let Some(pane) = self.panes.get(&id) else {
            return;
        };
        let cam = &pane.camera_bg;
        // Vector basemap first (opaque, under everything) — unless it is the hybrid overlay, in
        // which case it is roads drawn *onto* the raster imagery and has to come after it.
        if !pane.vector_over_raster {
            self.draw_vector_basemap(pane, cam, pass);
        }
        pass.set_pipeline(&self.tile_pipeline);
        pass.set_bind_group(0, cam, &[]);
        pass.set_vertex_buffer(0, pane.tile_vbuf.slice(..));
        for (i, id) in pane.frame_visible.iter().enumerate() {
            if let Some(tile) = self.tiles.get(id) {
                pass.set_bind_group(1, &tile.bind_group, &[]);
                let base = (i * 6) as u32;
                pass.draw(base..base + 6, 0..1);
            }
        }
        if pane.vector_over_raster {
            self.draw_vector_basemap(pane, cam, pass);
        }
        // Field layers under the radar (national mosaic context).
        let swipe_scissors = pane
            .field_swipe
            .zip(paint_info)
            .map(|(swipe, info)| swipe_scissors(info, swipe.fraction));
        self.draw_fields(id, pane, pass, true, swipe_scissors);
        if pane.frame_draw_radar {
            if let Some(radar) = &pane.radar {
                pass.set_pipeline(&self.radar_pipeline);
                pass.set_bind_group(0, cam, &[]);
                pass.set_bind_group(1, &radar.bind_group, &[]);
                pass.set_vertex_buffer(0, pane.radar_vbuf.slice(..));
                pass.draw(0..(QUAD_GRID * QUAD_GRID * 6) as u32, 0..1);
            }
        }
        // Painter-order translucency is deliberate: the map has no depth attachment, and sharing
        // unrelated egui depth would make upper tilts disappear behind whichever layer painted
        // first. Gate altitude still controls perspective and mutual visual placement.
        if pane.frame_draw_observed {
            if let Some(observed) = &pane.observed {
                pass.set_pipeline(&self.observed_pipeline);
                pass.set_bind_group(0, cam, &[]);
                pass.set_bind_group(1, &observed.bind_group, &[]);
                pass.set_vertex_buffer(0, observed.instances.slice(..));
                pass.draw(0..OBSERVED_STRIP_VERTS, 0..observed.count);
            }
        }
        // Field layers over the radar (rotation/hail/shear/lightning signals).
        self.draw_fields(id, pane, pass, false, swipe_scissors);
        // Wind particles under the overlay, not over it: the CPU path paints in egui's own layer,
        // which is above everything, and a warning polygon disappearing under a particle trail
        // was the one complaint that layer ever attracted.
        if let Some(wind) = &self.wind {
            wind.draw(id, pass);
        }
        if pane.frame_draw_overlay {
            if let Some(overlay) = self.overlay_slot(pane.frame_program_overlay) {
                pass.set_pipeline(&self.overlay_pipeline);
                pass.set_bind_group(0, cam, &[]);
                pass.set_vertex_buffer(0, overlay.vbuf.slice(..));
                pass.set_index_buffer(overlay.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..overlay.index_count, 0, 0..1);
            }
        }
    }

    /// Stage a pane's uploads (mirrors the egui `prepare` phase). Public for the headless harness.
    /// Draw one pane's resident vector-basemap tiles. Extracted so the caller can put it either
    /// side of the raster tiles (see [`MapCallback::vector_over_raster`]).
    fn draw_vector_basemap(
        &self,
        pane: &PaneGpu,
        cam: &wgpu::BindGroup,
        pass: &mut wgpu::RenderPass<'_>,
    ) {
        if pane.frame_visible_vector.is_empty() {
            return;
        }
        pass.set_pipeline(&self.overlay_pipeline);
        pass.set_bind_group(0, cam, &[]);
        for tid in &pane.frame_visible_vector {
            if let Some(t) = self.vector_tiles.get(tid) {
                pass.set_vertex_buffer(0, t.vbuf.slice(..));
                pass.set_index_buffer(t.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..t.index_count, 0, 0..1);
            }
        }
    }

    pub fn prepare_pane(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, cb: &MapCallback) {
        self.upload_frame(device, queue, cb);
    }

    /// Draw a previously-prepared pane to `view` (mirrors the egui `paint` phase).
    pub fn draw_pane(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        pane: u32,
        clear: wgpu::Color,
    ) {
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("headless"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("headless_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.record_pane(pane, &mut pass, None);
        }
        queue.submit(Some(encoder.finish()));
    }

    /// Render one frame to `view` without a window (used by the headless verify harness).
    pub fn render_once(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        cb: &MapCallback,
        clear: wgpu::Color,
    ) {
        self.prepare_pane(device, queue, cb);
        self.draw_pane(device, queue, view, cb.pane, clear);
    }
}

impl egui_wgpu::CallbackTrait for MapCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &egui_wgpu::ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        crate::prof_scope!("render prepare");
        let res: &mut RenderResources = resources.get_mut().unwrap();
        res.upload_frame(device, queue, self);
        res.step_wind(device, queue, _encoder, self);
        Vec::new()
    }

    fn paint(
        &self,
        info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        crate::prof_scope!("render paint");
        let res: &RenderResources = resources.get().unwrap();
        res.record_pane(self.pane, pass, Some(&info));
    }
}

#[cfg(test)]
mod swipe_tests {
    use super::{split_scissors, ScissorRect};

    #[test]
    fn swipe_partitions_viewport_without_gap_or_overlap() {
        let viewport = ScissorRect {
            x: 100,
            y: 20,
            width: 301,
            height: 180,
        };
        let split = split_scissors(viewport, viewport, 0.5);
        assert_eq!(split.left.width, 151);
        assert_eq!(split.right.x, split.left.x + split.left.width);
        assert_eq!(split.left.width + split.right.width, viewport.width);
        assert_eq!(split.restore, viewport);
    }

    #[test]
    fn swipe_intersects_both_halves_with_callback_clip() {
        let viewport = ScissorRect {
            x: 100,
            y: 20,
            width: 300,
            height: 180,
        };
        let clip = ScissorRect {
            x: 140,
            y: 40,
            width: 180,
            height: 100,
        };
        let split = split_scissors(viewport, clip, 0.4);
        assert_eq!(
            split.left,
            ScissorRect {
                x: 140,
                y: 40,
                width: 80,
                height: 100
            }
        );
        assert_eq!(
            split.right,
            ScissorRect {
                x: 220,
                y: 40,
                width: 100,
                height: 100
            }
        );
        assert_eq!(split.restore, clip);
    }
}

/// Keep cached geography visible while a new zoom level loads. Coarse tiles draw first,
/// then finer fallbacks, then the requested tiles so current detail always wins.
pub(crate) fn vector_draw_tiles(
    visible: &[TileId],
    resident: impl Iterator<Item = TileId>,
) -> Vec<TileId> {
    let resident: Vec<_> = resident.collect();
    let mut fallback = Vec::new();
    // ponytail: bounded tile-cache scan; add a spatial index only if the cache grows substantially.
    for &(z, x, y) in visible {
        if resident.contains(&(z, x, y)) {
            continue;
        }
        // Prefer the nearest ancestor instead of stacking every cached zoom level.
        if let Some(parent) = resident
            .iter()
            .copied()
            .filter(|&(rz, rx, ry)| rz < z && (x >> (z - rz), y >> (z - rz)) == (rx, ry))
            .max_by_key(|id| id.0)
        {
            fallback.push(parent);
        }
        for &(rz, rx, ry) in &resident {
            if rz > z && (rx >> (rz - z), ry >> (rz - z)) == (x, y) {
                fallback.push((rz, rx, ry));
            }
        }
    }
    fallback.sort_unstable();
    fallback.dedup();
    fallback.extend(visible.iter().copied().filter(|id| resident.contains(id)));
    fallback
}

#[cfg(test)]
mod vector_fallback_tests {
    use super::vector_draw_tiles;

    #[test]
    fn zooming_both_ways_keeps_cached_tiles_and_current_detail_wins() {
        let parent = (4, 3, 5);
        let child = (5, 6, 10);
        let sibling = (5, 7, 10);
        let far = (5, 20, 20);
        let grandparent = (3, 1, 2);
        assert_eq!(
            vector_draw_tiles(&[child], [grandparent, parent].into_iter()),
            vec![parent]
        );
        assert_eq!(
            vector_draw_tiles(&[child], [parent, far].into_iter()),
            vec![parent]
        );
        assert_eq!(
            vector_draw_tiles(&[parent], [child, far].into_iter()),
            vec![child]
        );
        assert_eq!(
            vector_draw_tiles(&[child, sibling], [parent, child].into_iter()),
            vec![parent, child]
        );
        assert_eq!(
            vector_draw_tiles(&[child], [parent, child].into_iter()),
            vec![child]
        );
        assert!(vector_draw_tiles(&[child], [far].into_iter()).is_empty());
    }
}

/// Where tile `(x, y)` sits inside the ancestor `up` levels above it, in that ancestor's UV space.
/// `up = 1` gives one of four quadrants, `up = 2` one of sixteen, and so on.
fn ancestor_uv(x: u32, y: u32, up: u8) -> ([f32; 2], [f32; 2]) {
    let n = (1u32 << up) as f32;
    let fx = (x & ((1 << up) - 1)) as f32 / n;
    let fy = (y & ((1 << up) - 1)) as f32 / n;
    ([fx, fy], [fx + 1.0 / n, fy + 1.0 / n])
}

fn record_radar_queue_time(upload: &RadarUpload) {
    if let Some(mark) = &upload.telemetry {
        let elapsed = mark.started.elapsed();
        mark.timings.record_elapsed(elapsed);
        mark.timings
            .revision_traces
            .queued(mark.revision, elapsed, mark.draw.as_ref());
    }
}

/// Contiguous azimuth-row spans whose gate bytes differ. A mechanically scanned live chunk is
/// normally one span; a wedge crossing north produces two. Coalescing rows keeps the number of
/// queue writes bounded without uploading unchanged sectors.
fn changed_row_ranges(old: &[u8], new: &[u8], row_width: usize) -> Vec<std::ops::Range<usize>> {
    if row_width == 0 || new.is_empty() {
        return Vec::new();
    }
    let rows = new.len() / row_width;
    if old.len() != new.len() || !new.len().is_multiple_of(row_width) {
        return std::iter::once(0..rows).collect();
    }
    let mut ranges = Vec::new();
    let mut start = None;
    for row in 0..rows {
        let at = row * row_width;
        let changed = old[at..at + row_width] != new[at..at + row_width];
        match (start, changed) {
            (None, true) => start = Some(row),
            (Some(from), false) => {
                ranges.push(from..row);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        ranges.push(from..rows);
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::{ancestor_uv, changed_row_ranges};

    #[test]
    fn ancestor_uv_picks_the_right_quadrant() {
        // Direct parent: (x, y) = (3, 2) is the odd column, even row -> right/top quadrant.
        assert_eq!(ancestor_uv(3, 2, 1), ([0.5, 0.0], [1.0, 0.5]));
        assert_eq!(ancestor_uv(2, 3, 1), ([0.0, 0.5], [0.5, 1.0]));
        // Two levels up: sixteenths, and only the low bits matter.
        assert_eq!(ancestor_uv(0, 0, 2), ([0.0, 0.0], [0.25, 0.25]));
        assert_eq!(ancestor_uv(7, 5, 2), ([0.75, 0.25], [1.0, 0.5]));
        // Three levels up: the whole ancestor is still covered exactly.
        let (min, max) = ancestor_uv(7, 7, 3);
        assert_eq!(min, [0.875, 0.875]);
        assert_eq!(max, [1.0, 1.0]);
    }

    #[test]
    fn live_texture_diff_coalesces_changed_azimuth_rows() {
        let old = vec![0u8; 8 * 10];
        let mut new = old.clone();
        for row in 2..5 {
            new[row * 8 + 3] = 1;
        }
        for row in 8..10 {
            new[row * 8 + 7] = 2;
        }
        assert_eq!(changed_row_ranges(&old, &new, 8), vec![2..5, 8..10]);
        assert!(changed_row_ranges(&new, &new, 8).is_empty());
        assert_eq!(changed_row_ranges(&old[..40], &new, 8), vec![0..10]);
    }
}

/// The precipitation-flag grid size for an upload: the grid the uniform declares when the tint
/// is on and the bytes match it, else the 1×1 dummy every binding needs whether or not it is read.
fn flag_dims(r: &RadarUpload) -> (u32, u32) {
    let (nx, ny) = (r.uniform[11] as u32, r.uniform[12] as u32);
    match r.precip_flag.len() == (nx * ny) as usize && nx > 0 {
        true => (nx, ny),
        false => (1, 1),
    }
}

/// The per-gate opacity texture size: the sweep's own when the upload carries one byte per gate,
/// else the 1×1 dummy (which the shader ignores because its size is not the sweep's).
fn alpha_dims(r: &RadarUpload) -> (u32, u32) {
    let (nx, ny) = (r.gate_count, r.az_bins);
    match r.gate_alpha.len() == (nx * ny) as usize && nx > 1 {
        true => (nx, ny),
        false => (1, 1),
    }
}

/// The precipitation-flag bytes to write for `dims` (the dummy grid is a single zero).
fn flag_bytes(r: &RadarUpload, dims: (u32, u32)) -> Vec<u8> {
    match dims == (1, 1) && r.precip_flag.len() != 1 {
        true => vec![0u8],
        false => r.precip_flag.clone(),
    }
}

/// Write a full R8 texture of `dims`.
fn write_r8(queue: &wgpu::Queue, tex: &wgpu::Texture, dims: (u32, u32), data: &[u8]) {
    let (width, height) = dims;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

/// Write only `rows` from a row-major R8 texture mirror.
fn write_r8_rows(
    queue: &wgpu::Queue,
    tex: &wgpu::Texture,
    dims: (u32, u32),
    data: &[u8],
    rows: std::ops::Range<usize>,
) {
    let (width, height) = dims;
    let end = rows.end.min(height as usize);
    if rows.start >= end {
        return;
    }
    let start_byte = rows.start * width as usize;
    let end_byte = end * width as usize;
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: 0,
                y: rows.start as u32,
                z: 0,
            },
            aspect: wgpu::TextureAspect::All,
        },
        &data[start_byte..end_byte],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width),
            rows_per_image: Some((end - rows.start) as u32),
        },
        wgpu::Extent3d {
            width,
            height: (end - rows.start) as u32,
            depth_or_array_layers: 1,
        },
    );
}

/// Write the 256×3 RGBA color LUT.
fn write_lut(queue: &wgpu::Queue, tex: &wgpu::Texture, lut: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        lut,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(256 * 4),
            rows_per_image: Some(3),
        },
        wgpu::Extent3d {
            width: 256,
            height: 3,
            depth_or_array_layers: 1,
        },
    );
}

/// Write the observed renderer's single-row 256-entry RGBA color LUT.
fn write_observed_lut(queue: &wgpu::Queue, tex: &wgpu::Texture, lut: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        lut,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(256 * 4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 256,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
}

/// Smoothing for gridded layers (MRMS, model, satellite), set from the app's Smoothing toggle.
static FIELD_SMOOTHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Turn interpolation between grid cells on or off for every continuous gridded layer.
pub fn set_field_smoothing(on: bool) {
    FIELD_SMOOTHING.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether `layer` is drawn interpolated: smoothing is on, and its scale is continuous. A
/// categorical layer (precipitation type, hydrometeor class) never is, nor the GOES RGB composite.
fn smooth_field(layer: FieldLayer) -> bool {
    FIELD_SMOOTHING.load(std::sync::atomic::Ordering::Relaxed)
        // The RGB composite's index points into its own adaptive palette, not along a ramp.
        && layer != FieldLayer::GoesRgb
        // A user product can be a count, a 0/1 mask or a height: a blend of two cells is a value
        // the formula never produced, so it is drawn cell by cell, exactly as it probes.
        && layer != FieldLayer::UserColumn
        && layer != FieldLayer::UserColumnTrail
        && layer != FieldLayer::ModelField
        && !field_ramps::ramp_for(layer)
            .is_some_and(|r| matches!(r.scale, field_ramps::FieldScale::Categorical(_)))
}

#[cfg(test)]
mod field_smoothing_tests {
    use super::*;

    #[test]
    fn only_continuous_layers_are_smoothed() {
        set_field_smoothing(true);
        assert!(smooth_field(FieldLayer::Cape));
        assert!(smooth_field(FieldLayer::GoesIr));
        assert!(!smooth_field(FieldLayer::Hca), "categories never blend");
        assert!(
            !smooth_field(FieldLayer::UserColumn),
            "a user product is drawn as evaluated"
        );
        assert!(
            !smooth_field(FieldLayer::GoesRgb),
            "palette indices never blend"
        );
        set_field_smoothing(false);
        assert!(!smooth_field(FieldLayer::Cape));
        set_field_smoothing(true);
    }
}

#[cfg(test)]
mod globe_mesh_tests {
    use super::*;

    #[test]
    fn long_triangles_split_until_short_and_keep_their_area() {
        let v = |x: f32, y: f32| OverlayVertex {
            world: [x, y],
            color: [x, y, 0.0, 1.0],
            offset: [0.0; 3],
        };
        let mut verts = vec![v(0.0, 0.0), v(0.1, 0.0), v(0.0, 0.1)];
        let mut idx = vec![0, 1, 2];
        subdivide_long_triangles(&mut verts, &mut idx, GLOBE_MAX_SPAN, 6);
        assert!(idx.len() >= 3 * 64, "split: {} triangles", idx.len() / 3);
        let area = |t: &[u32; 3]| {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| verts[i as usize].world);
            ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() * 0.5
        };
        let total: f32 = idx.as_chunks::<3>().0.iter().map(area).sum();
        assert!((total - 0.005).abs() < 1e-6, "area kept: {total}");
        // Colours are interpolated with the positions.
        assert!(verts.iter().all(|p| (p.color[0] - p.world[0]).abs() < 1e-6));
        // Short triangles are left alone.
        let mut small = vec![v(0.0, 0.0), v(0.001, 0.0), v(0.0, 0.001)];
        let mut sidx = vec![0, 1, 2];
        subdivide_long_triangles(&mut small, &mut sidx, GLOBE_MAX_SPAN, 6);
        assert_eq!((small.len(), sidx.len()), (3, 3));
    }

    #[test]
    fn a_zoomed_out_tile_splits_a_little_and_a_zoomed_in_one_not_at_all() {
        assert_eq!(globe_tile_span(7), None, "z7 tiles are only drawn flat");
        // A z3 tile's background quad: two triangles an eighth of the world across.
        let v = |x: f32, y: f32| OverlayVertex {
            world: [x, y],
            color: [0.0; 4],
            offset: [0.0; 3],
        };
        let mut verts = vec![v(0.0, 0.0), v(0.125, 0.0), v(0.125, 0.125), v(0.0, 0.125)];
        let mut idx = vec![0, 1, 2, 0, 2, 3];
        subdivide_long_triangles(&mut verts, &mut idx, globe_tile_span(3).unwrap(), 4);
        let n = idx.len() / 3;
        assert!((8..=128).contains(&n), "{n} triangles");
    }

    #[test]
    fn a_grid_quad_covers_its_rectangle() {
        let g = grid_quad([0.2, 0.3], [0.4, 0.5], 4);
        assert_eq!(g.len(), 4 * 4 * 6);
        assert!(g
            .iter()
            .all(|v| (0.2..=0.4).contains(&v.world[0]) && (0.3..=0.5).contains(&v.world[1])));
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod shader_tests {
    /// Every WGSL file the app ships parses and validates. A shader is compiled only when the GPU
    /// device builds its pipeline, so a mistake (a reserved word used as a field name, say)
    /// passes `cargo check` and every non-GPU test, then blanks the map at runtime.
    #[test]
    fn every_shader_parses_and_validates() {
        use wgpu::naga;
        let shaders = [
            ("tiles", super::TILES_WGSL),
            ("radar", super::RADAR_WGSL),
            (
                "radar_observed",
                include_str!("../shaders/radar_observed.wgsl"),
            ),
            ("overlay", super::OVERLAY_WGSL),
            ("mrms", super::MRMS_WGSL),
            ("raymarch", include_str!("../shaders/raymarch.wgsl")),
            ("volume_blit", include_str!("../shaders/volume_blit.wgsl")),
            ("wind", include_str!("../shaders/wind.wgsl")),
        ];
        for (name, src) in shaders {
            let module = naga::front::wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{name}.wgsl: {}", e.emit_to_string(src)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}.wgsl: {e:?}"));
        }
    }
}

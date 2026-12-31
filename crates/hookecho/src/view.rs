//! A single map pane's state: camera, selected radar product, and its loaded volume.
//!
//! `HookEchoApp` holds a `Vec<MapView>` (one for now; a grid when multi-pane lands in U9).
//! All per-pane UI state lives here so the app shell stays a thin orchestrator.

use chrono::{DateTime, Utc};
use lru::LruCache;
use std::num::NonZeroUsize;
use std::sync::Arc;
use wxdata::clock::Instant;
use wxdata::level2::{self, BinnedSweep, Moment, Scan};

/// Maximum simultaneous map panes. Desktop and web get ROADMAP_NEW J1's full 3x3 analyst grid;
/// Android keeps the six-pane ceiling because nine touch targets are not practical on a tablet.
#[cfg(not(target_os = "android"))]
pub const MAX_PANES: usize = 9;
#[cfg(target_os = "android")]
pub const MAX_PANES: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Map3dRepresentation {
    ObservedSweeps,
    SmoothVolume,
    /// A resampled correlation-coefficient volume with its index mapping inverted before it is
    /// raymarched, so the same max-intensity/threshold machinery that finds a reflectivity core
    /// instead finds the *lowest* CC along each ray — a lofted low-CC pocket embedded in high
    /// reflectivity is the tornado debris signature. See `pane_smooth_volume`'s doc comment.
    SmoothDebris,
    /// A resampled spectrum-width volume, plain (not inverted, unlike `SmoothDebris`) — high
    /// spectral width along a ray is the interesting case (shear, turbulence, a couplet's own
    /// broadening), the same sense a reflectivity core is "high is interesting".
    SmoothSpectrumWidth,
    /// A resampled differential-reflectivity volume (Phase H1): high ZDR lofted above the
    /// melting level is a ZDR column, the updraft's fingerprint, and a tall one is the best
    /// radar sign of a strengthening updraft.
    SmoothZdr,
    /// A resampled specific-differential-phase volume (Phase H1): high KDP marks heavy rain and
    /// melting hail, and its core's height and depth say where the heaviest precipitation is.
    SmoothKdp,
    /// A resampled, dealiased radial-velocity volume re-indexed by speed
    /// (`wxdata::volume3d::fold_by_speed`), so the raymarch finds the fastest wind along each ray
    /// in either direction and both halves of a couplet show, each in its own colour.
    SmoothVelocity,
    /// A user-defined product (`wxdata::udp`, named by `Map3dState::product`) evaluated at every
    /// gate and resampled like a moment (ROADMAP_NEW H1). Built from the whole scan, shown while
    /// the pane displays reflectivity.
    SmoothProduct,
}

impl Map3dRepresentation {
    pub const ALL: [Self; 8] = [
        Self::ObservedSweeps,
        Self::SmoothVolume,
        Self::SmoothDebris,
        Self::SmoothSpectrumWidth,
        Self::SmoothZdr,
        Self::SmoothKdp,
        Self::SmoothVelocity,
        Self::SmoothProduct,
    ];

    /// The mode a [`Self::label`] names, for what is saved by name (scenes, presets).
    pub fn from_label(label: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.label() == label)
    }

    /// The moment a resampled representation is built from, and whether its index is inverted
    /// before raymarching (low CC is the interesting debris case); `None` for observed sweeps.
    pub fn smooth_moment(self) -> Option<(wxdata::level2::Moment, bool)> {
        use wxdata::level2::Moment as M;
        match self {
            Self::ObservedSweeps => None,
            Self::SmoothVolume => Some((M::Reflectivity, false)),
            Self::SmoothDebris => Some((M::CorrelationCoefficient, true)),
            Self::SmoothSpectrumWidth => Some((M::SpectrumWidth, false)),
            Self::SmoothZdr => Some((M::DifferentialReflectivity, false)),
            Self::SmoothKdp => Some((M::SpecificDifferentialPhase, false)),
            Self::SmoothVelocity => Some((M::Velocity, false)),
            Self::SmoothProduct => Some((M::Reflectivity, false)),
        }
    }

    /// The name the Inspector's 3D block gives this mode.
    pub fn label(self) -> &'static str {
        match self {
            Self::ObservedSweeps => "Observed sweeps",
            Self::SmoothVolume => "Smooth reflectivity",
            Self::SmoothDebris => "Debris (low CC)",
            Self::SmoothSpectrumWidth => "Smooth spectrum width",
            Self::SmoothZdr => "Smooth ZDR",
            Self::SmoothKdp => "Smooth KDP",
            Self::SmoothVelocity => "Smooth velocity",
            Self::SmoothProduct => "User product",
        }
    }
}

/// The smooth volume's raymarch quality rungs, coarsest first: what the 3D controls offer and
/// the name the Inspector reads back.
pub const QUALITY_PRESETS: [(&str, u32); 3] = [("Low", 64), ("Medium", 96), ("High", 128)];

/// The preset name for a step count, or `None` for a count no preset uses.
pub fn quality_label(steps: u32) -> Option<&'static str> {
    QUALITY_PRESETS
        .iter()
        .find(|(_, s)| *s == steps)
        .map(|(l, _)| *l)
}

/// What the observed 3D view is drawing, for the Inspector: how many real tilts, their
/// elevation range, and the wall-clock span they were collected over (the tilts of one volume
/// share a label, not an instant). `None` before the first upload.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObservedSummary {
    pub tilts: usize,
    pub lowest_deg: f32,
    pub highest_deg: f32,
    pub span: Option<(DateTime<Utc>, DateTime<Utc>)>,
}

pub fn observed_summary(layers: &[level2::ObservedLayer]) -> Option<ObservedSummary> {
    let first = layers.first()?;
    let (lo, hi) = layers
        .iter()
        .fold((first.elevation_deg, first.elevation_deg), |(lo, hi), l| {
            (lo.min(l.elevation_deg), hi.max(l.elevation_deg))
        });
    let start = layers.iter().filter_map(|l| l.scan_start).min();
    let end = layers.iter().filter_map(|l| l.scan_end).max();
    Some(ObservedSummary {
        tilts: layers.len(),
        lowest_deg: lo,
        highest_deg: hi,
        span: start.zip(end),
    })
}

/// Accepted native observed upload context. Camera motion remains a uniform-only change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservedKey {
    site: Option<String>,
    volume: String,
    revision: u64,
    scan: crate::volume::ScanIdentity,
    acquisition: Option<crate::live_scan::AcquisitionSnapshot>,
    moment: Moment,
    policy: level2::temporal::TemporalPolicy,
    palette: u64,
    high_contrast: bool,
    controls: [u32; 12 + MAX_HIGHLIGHTED_LAYERS],
    /// The region of interest the gates were clipped to (`loop3d::Roi::key`), if any.
    roi: Option<[u32; 3]>,
}

impl ObservedKey {
    pub(crate) fn new(
        view: &MapView,
        moment: Moment,
        policy: level2::temporal::TemporalPolicy,
        palette: u64,
        high_contrast: bool,
        controls: [u32; 12 + MAX_HIGHLIGHTED_LAYERS],
    ) -> Option<Self> {
        let volume = view.volume.as_ref()?;
        Some(Self {
            site: view.site.clone(),
            volume: volume.name.clone(),
            revision: volume.revision(),
            scan: crate::volume::ScanIdentity::new(&volume.scan),
            acquisition: volume.acquisition_for(view.site.as_deref()).cloned(),
            moment,
            policy,
            palette,
            high_contrast,
            controls,
            roi: None,
        })
    }

    /// The same upload clipped to a region of interest (ROADMAP_PARITY M3.6): moving or clearing
    /// the region rebuilds it.
    pub(crate) fn with_roi(mut self, roi: Option<[u32; 3]>) -> Self {
        self.roi = roi;
        self
    }

    pub(crate) fn matches_source(
        &self,
        view: &MapView,
        moment: Moment,
        policy: level2::temporal::TemporalPolicy,
    ) -> bool {
        self.site == view.site
            && self.moment == moment
            && self.policy == policy
            && view.volume.as_ref().is_some_and(|volume| {
                self.volume == volume.name
                    && self.revision == volume.revision()
                    && self.scan.matches(&volume.scan)
                    && self.acquisition.as_ref() == volume.acquisition_for(view.site.as_deref())
            })
    }

    pub(crate) fn acquisition(&self) -> Option<&crate::live_scan::AcquisitionSnapshot> {
        self.acquisition.as_ref()
    }
}

/// Which entry of a volume's sorted, deduplicated tilt angles a sweep at `angle_deg` is. Not the
/// sweep's position in the VCP: SAILS and MRLE rescan low tilts mid-volume, so sweep 4 of VCP 12
/// is a second 0.5° cut, not the fourth-lowest angle. Matched to the nearest angle within 0.3°
/// (the recomputed angles wobble by a few hundredths); `None` for an angle the volume does not
/// hold yet.
pub fn tilt_index_for_angle(elevations: &[f32], angle_deg: f64) -> Option<usize> {
    let angle = angle_deg as f32;
    elevations
        .iter()
        .enumerate()
        .map(|(i, a)| (i, (a - angle).abs()))
        .filter(|(_, d)| *d < 0.3)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// How many tilts the "Layers" list can have pulled out and highlighted at once. The GPU uniform
/// carries this many scalar slots rather than a real array — `array<f32,N>` gets padded to a
/// 16-byte stride in WGSL's uniform address space, which would needlessly balloon the buffer —
/// so it has to be a fixed, known-in-advance count either way. Eight is comfortably more than
/// anyone compares by eye at once.
pub const MAX_HIGHLIGHTED_LAYERS: usize = 8;

/// How correlation coefficient maps to opacity when CC-anomaly rendering is on.
///
/// Every other radar moment is "high is interesting", and the 3D controls were built around that:
/// a floor, and everything below it hidden. CC is the one moment where that is exactly backwards.
/// Ordinary meteorological scatter — rain, snow, the whole storm — sits at CC ≈ 0.97–1.00, and
/// the *interesting* returns are the low ones: lofted debris, ground clutter, biological targets,
/// the mixed-phase edges of a hail core. A floor applied to CC hides precisely those and keeps
/// the uniform high-CC rain that is never what anyone opened a CC volume to look at.
///
/// So instead of hiding below a cut, this makes opacity a continuous function of how anomalous
/// the CC is: background CC fades almost to nothing, and the lower the CC the more solid the
/// voxel. Conceptually (with the defaults below, though the whole point is that the user moves
/// them — these are not meteorological constants):
///
/// | CC          | how it draws     |
/// |-------------|------------------|
/// | > 0.97      | nearly transparent |
/// | 0.95 – 0.97 | faint            |
/// | 0.90 – 0.95 | visible          |
/// | 0.80 – 0.90 | strong           |
/// | < 0.80      | very strong      |
///
/// The tiers are not coded as bands. Two user-set edges and a smoothstep between them reproduce
/// that progression continuously, which is both fewer knobs and free of the contouring artifacts
/// five hard bands would paint onto a volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CcAnomaly {
    pub enabled: bool,
    /// At and above this CC, a voxel draws at [`Self::faintest`] — the "background scatter"
    /// edge. Default 0.97.
    pub clear_cc: f32,
    /// At and below this CC, a voxel draws at full strength. Default 0.80.
    pub opaque_cc: f32,
    /// Opacity multiplier at and above `clear_cc`. Deliberately not zero by default: "nearly
    /// transparent" and "deleted" are different claims, and keeping a trace of the surrounding
    /// precipitation is what lets a debris ball read as *embedded in* a storm rather than
    /// floating in empty space. Set it to 0 to cut the background away entirely.
    pub faintest: f32,
}

impl Default for CcAnomaly {
    fn default() -> Self {
        Self {
            enabled: true,
            clear_cc: 0.97,
            opaque_cc: 0.80,
            faintest: 0.05,
        }
    }
}

/// Smallest CC span the ramp is allowed to collapse to. Dragging the two edges onto each other
/// would divide by zero in the shader; a narrow-but-finite span degrades to a hard step, which is
/// a legitimate thing to want and not a crash.
pub const MIN_CC_SPAN: f32 = 0.005;

/// A 3D region of interest (ROADMAP_PARITY M3.6): a box around a storm, its own finer grid.
#[derive(Clone, Debug, PartialEq)]
pub struct VolumeRoi {
    /// Centre, `[lon, lat]`.
    pub center: [f64; 2],
    /// Half-width, km.
    pub half_km: f32,
    /// The storm it was placed on, by SCIT ID at the time, for the label.
    pub storm: Option<String>,
    /// Move with that storm as new scans arrive.
    pub follow: bool,
    /// Following stopped because the storm left the table; the box stays where it was.
    pub lost: bool,
}

/// Half-widths offered for a region of interest, km.
pub const ROI_SIZES_KM: [f32; 4] = [15.0, 25.0, 40.0, 60.0];

/// Geographic 3D controls belong to a map pane so they stay synchronized with that pane's
/// product, timeline, site and camera rather than becoming another viewer.
#[derive(Clone, Debug)]
pub struct Map3dState {
    pub enabled: bool,
    pub representation: Map3dRepresentation,
    pub vertical_exaggeration: f32,
    /// How much of each tilt's real climb above the antenna to draw, 0..=1 — the fix for the
    /// Observed view's most-complained-about property: a beam genuinely rises with range
    /// (`r·sin(elevation)`, plus what earth curvature adds), so at long range every tilt flares
    /// steeply upward and a multi-tilt volume reads as a stack of cones rather than as storm
    /// structure. 1.0 is true geometry (unchanged behaviour); lower values pull the far end of
    /// every sweep back down toward the antenna's own altitude proportionally — most at long
    /// range, where the rise is largest and the flaring actually hurts — and 0.0 lays the sweeps
    /// flat, matching what the 2D view shows.
    ///
    /// Scales the *whole* rise rather than only the angle half, so this reads as one honest
    /// "how vertical is this" knob at both ends; [`Self::vertical_exaggeration`] keeps its own
    /// separate meaning (how much to exaggerate the curvature part) and the two compose.
    pub beam_rise: f32,
    pub opacity: f32,
    /// Whether the resampled "Smooth" volume gates out weak values before raymarching. Meaningful
    /// for [`Map3dRepresentation::SmoothVolume`] (reflectivity) and `SmoothSpectrumWidth` — the
    /// whole point is denoising a plain "high is interesting" field, and `SmoothDebris`'s
    /// inverted-CC volume isn't one. Defaults on: an ungated max-intensity raymarch over a full
    /// volume is mostly light rain and noise standing between the camera and the storm cores that
    /// are the actual reason to look in 3D.
    pub denoise_enabled: bool,
    /// Reflectivity floor (dBZ) used when `denoise_enabled` and the representation is
    /// `SmoothVolume`. 18 dBZ sits above the usual noise floor and light stratiform rain while
    /// leaving convective cores untouched.
    pub reflectivity_floor_dbz: f32,
    /// Spectrum-width floor (m/s) used when `denoise_enabled` and the representation is
    /// `SmoothSpectrumWidth`. Kept separate from the reflectivity floor rather than one shared
    /// value in whatever unit happens to be active — dBZ and m/s aren't interchangeable numbers,
    /// and switching representations must not silently carry one moment's floor into another's.
    /// 8 m/s clears ordinary spectral broadening and keeps genuine turbulence/shear signatures.
    pub sw_floor_ms: f32,
    /// ZDR floor (dB) for `SmoothZdr`: 1 dB clears the near-zero ZDR of dry snow and small
    /// drops and keeps the columns and big-drop cores.
    pub zdr_floor_db: f32,
    /// KDP floor (°/km) for `SmoothKdp`: 0.5 °/km clears noise and light rain.
    pub kdp_floor_deg_km: f32,
    /// Speed floor (m/s, either direction) for `SmoothVelocity`: 15 m/s clears the broad
    /// light winds and keeps couplets, jets and strong outflow.
    pub velocity_floor_ms: f32,
    /// An upper bound per representation (Phase H2's value window), in that representation's
    /// own units, indexed by `Map3dRepresentation as usize`; `None` = no ceiling. Kept per
    /// representation for the same reason the floors are: a dBZ number means nothing in dB.
    pub ceilings: [Option<f32>; 8],
    /// An opacity curve per representation (same indexing as `ceilings`), two to eight
    /// `[value, opacity]` stops in that representation's own units (Phase H2, M3.5); `None`
    /// keeps the ramp.
    pub tf_curves: [Option<crate::render3d::TfStops>; 8],
    /// Colour stops per representation (same indexing), in its own units, replacing the
    /// palette's colours (M3.5, 1008.md C2); `None` keeps the palette. Display only.
    pub color_stops: [Option<crate::render3d::ColorStops>; 8],
    /// MIP or translucent compositing for the Smooth volumes (ROADMAP_PARITY M3.5). Display only.
    pub volume_render: crate::render3d::VolumeRender,
    /// A region of interest the Smooth volumes are built over instead of the whole radar
    /// (ROADMAP_PARITY M3.6); `None` is the whole radar.
    pub roi: Option<VolumeRoi>,
    /// The name being typed for a new 3D preset.
    pub preset_name: String,
    /// The user-defined product `SmoothProduct` draws, by name.
    pub product: Option<String>,
    /// The Denoise floor for `SmoothProduct`, in the product's own units (clamped into the range
    /// its volume was drawn over).
    pub product_floor: f32,
    /// Phase H5: draw the radar's beam geometry over the 3D map — each tilt's cone as range
    /// rings, the lowest and highest beams' centrelines and beamwidth edges, and the mast.
    pub beam_guides: bool,
    /// A height ruler (km MSL) standing at the view's centre, so heights in the 3D map can be
    /// read off — GR2Analyst's altitude axis.
    pub height_ruler: bool,
    /// SCIT storm cells as columns in the 3D map: base to top at the cell, the height of its
    /// strongest echo marked, meso/TVS called out, and the past track on the ground.
    pub cell_columns: bool,
    /// Phase H3: draw an isosurface of the pane's moment at `iso_values[moment]`.
    pub iso_enabled: bool,
    /// The isosurface threshold per moment, in `Moment::ALL` order and each moment's own units:
    /// 50 dBZ, 20 m/s, 8 m/s, 3 dB ZDR, 90° ΦDP, 2 °/km KDP, and CC 0.8 (with low CC inside,
    /// the debris case).
    pub iso_values: [f32; 7],
    pub iso_opacity: f32,
    pub iso_lit: bool,
    /// Explicit display smoothing of the surface's vertices; the radar values are never smoothed.
    pub iso_smooth: bool,
    /// Nested shells: two more surfaces inside the first, `iso_steps[moment]` and twice that
    /// further in (higher, or lower for CC), outer ones fainter — the stacked 40/50/60 dBZ look.
    pub iso_nested: bool,
    /// The spacing between nested shells per moment, in `Moment::ALL` order.
    pub iso_steps: [f32; 7],
    /// Phase H6: draw a displayed MRMS echo-top layer as a height surface in the 3D map.
    pub mrms_surface: bool,
    /// Phase H6: draw GOES cloud top height (ABI ACHA) as a surface in the 3D map.
    pub cloud_top_surface: bool,
    /// Phase H5: draw the terrain under the 3D map as a shaded surface.
    pub terrain: bool,
    /// Phase H6: draw the HRRR's 0, -10 and -20 °C isotherm heights as surfaces in the 3D map.
    pub model_isotherms: bool,
    /// CC-anomaly opacity, used by `SmoothDebris` and by `ObservedSweeps` while the pane's moment
    /// is correlation coefficient. See [`CcAnomaly`]. Separate from `denoise_enabled` because it
    /// is not a floor at all — the two are alternative ways of deciding what a voxel is worth
    /// showing, and CC is the moment where the floor is the wrong one.
    pub cc_anomaly: CcAnomaly,
    /// Slab the resampled volume is cropped to, as fractions of its box: `[x0,x1,y0,y1,z0,z1]`.
    /// Lets the user cut into a storm instead of only ever viewing it from outside. Unused by
    /// `ObservedSweeps`, which has no box to slice.
    pub clip: [f32; 6],
    /// An additional vertical clip plane at any bearing (Phase H4) — the axis-aligned `clip`
    /// slab above can only cut along the box's own east-west/north-south faces. `None` disables
    /// it. Unused by `ObservedSweeps`, same as `clip`.
    pub plane: Option<crate::render3d::VerticalPlane>,
    /// The cut is being inspected (`app::volume_inspect`): its panel and handles are on the map.
    pub inspect: bool,
    /// Its panel is folded to the reading.
    pub inspect_small: bool,
    /// The point read on the cut.
    pub cut_point: Option<crate::app::CutPoint>,
    /// The solid volume holds only what a beam measured; otherwise it is filled between beams.
    pub measured: bool,
    /// What `measured` was before the inspection turned it on.
    pub before_measured: Option<bool>,
    /// A place in the air kept while the view, the cut and the scan change.
    pub pin: Option<crate::app::Pin>,
    /// What the pane drew before the inspection chose a volume.
    pub before_inspect: Option<Map3dRepresentation>,
    /// Pitch and bearing when 3D was last on, for when it is turned on again.
    pub last_camera: Option<(f32, f32)>,
    /// Whether to draw a horizontal reference plane at the app's shared CAPPI altitude
    /// (`HookEchoApp::cappi_alt_km`) — Phase H4's last open item. Off by default, same as
    /// `plane`. Unused by `ObservedSweeps`, same as `clip`/`plane`.
    pub cappi_marker: bool,
    /// Raymarch samples per pixel for the resampled volume. Higher = smoother gradients and
    /// fewer banding artifacts at the cost of GPU time; unused by `ObservedSweeps`, which draws
    /// real gate instances rather than raymarching.
    pub quality_steps: u32,
    /// Smooth volumes are cropped to the range holding 99% of the echo so their cells stay small
    /// (see `wxdata::volume3d::echo_extent_km`). True keeps the whole reported range instead, at
    /// coarser cells.
    pub smooth_full_range: bool,
    /// The tilts (by elevation angle) the user clicked in the Layers list, if any — each pulled
    /// toward the camera and desaturated everywhere else so the set stands out, and detailed
    /// below the list. Capped at `MAX_HIGHLIGHTED_LAYERS`.
    pub selected_layer_elevs: Vec<f32>,
    /// One summary per real tilt in the current `ObservedSweeps` upload, for the Layers list.
    /// Refreshed only when `pane_observed_radar` actually rebuilds (see `observed_key`), not
    /// every frame.
    pub observed_layers: Vec<level2::ObservedLayer>,
    /// Upload identity. Camera state is intentionally absent: moving the camera updates uniforms,
    /// never the millions-of-gates buffer. Actual scan identity and accepted revision track every
    /// merged chunk independently of the pane counter. Moment, policy and palette participate; a
    /// still-streaming volume re-uploads within a tilt and for repeated SAILS/MRLE cuts; `beam_rise`,
    /// the four CC-anomaly ramp slots and the `MAX_HIGHLIGHTED_LAYERS` selected-elevation slots
    /// (all as bits) follow, so any of those changing rebuilds too.
    pub observed_key: Option<ObservedKey>,
    pub observed_coverage: Option<level2::temporal::ObservedCoverage>,
}

impl Default for Map3dState {
    fn default() -> Self {
        Self {
            enabled: false,
            representation: Map3dRepresentation::ObservedSweeps,
            vertical_exaggeration: 1.0,
            beam_rise: 1.0,
            opacity: 0.72,
            denoise_enabled: true,
            reflectivity_floor_dbz: 18.0,
            sw_floor_ms: 8.0,
            zdr_floor_db: 1.0,
            kdp_floor_deg_km: 0.5,
            velocity_floor_ms: 15.0,
            ceilings: [None; 8],
            tf_curves: [None; 8],
            color_stops: Default::default(),
            volume_render: crate::render3d::VolumeRender::Mip,
            roi: None,
            preset_name: String::new(),
            product: None,
            product_floor: f32::MIN,
            beam_guides: false,
            height_ruler: true,
            cell_columns: true,
            iso_enabled: false,
            iso_values: [50.0, 20.0, 8.0, 3.0, 90.0, 2.0, 0.8],
            iso_opacity: 0.55,
            iso_lit: true,
            iso_smooth: false,
            iso_nested: false,
            iso_steps: [10.0, 10.0, 2.0, 1.0, 30.0, 1.0, 0.05],
            mrms_surface: false,
            cloud_top_surface: false,
            terrain: false,
            model_isotherms: false,
            cc_anomaly: CcAnomaly::default(),
            clip: [0.0, 1.0, 0.0, 1.0, 0.0, 1.0],
            plane: None,
            inspect: false,
            inspect_small: false,
            cut_point: None,
            measured: false,
            before_measured: None,
            pin: None,
            before_inspect: None,
            last_camera: None,
            cappi_marker: false,
            quality_steps: if cfg!(target_os = "android") { 64 } else { 128 },
            smooth_full_range: false,
            selected_layer_elevs: Vec::new(),
            observed_layers: Vec::new(),
            observed_key: None,
            observed_coverage: None,
        }
    }
}

/// How many live arrivals the Analyst log's graph keeps.
pub const LIVE_HISTORY: usize = 90;

/// How many binned sweeps one volume keeps. A sweep is ~1.3 MB.
///
/// Twelve was below the number of tilts in a volume, which is the one size it must not be: VCP
/// 212 has 14 unique elevations and VCP 215 has 15, and anything that walks the tilts in order —
/// the derived products, CAPPI, a cross-section, the three dual-pol passes — evicted each entry
/// just before coming back to it. A sequential scan through an LRU shorter than the scan is the
/// textbook miss-every-time case, and it ran on the UI thread once per volume.
///
/// 32 holds two moments' worth of a full volume, which is what flipping between reflectivity and
/// velocity actually asks for. The browser keeps half that: its heap is 32-bit and it is already
/// holding the volumes themselves.
const BINNED_CACHE: usize = if cfg!(target_arch = "wasm32") { 16 } else { 32 };

/// Whether `new` is `old` with tilts only added on the end, so every existing tilt index still
/// points at the same elevation.
///
/// This is the ordinary shape of a live volume: chunks arrive every ten or twenty seconds and each
/// one appends the next sweep. Treating that as "the tilt set changed" threw away every binned
/// sweep in the volume, and the UI thread re-binned all of them on the next frame — a visible hitch
/// once per chunk, for the whole life of the volume. A VCP restart or a re-ordered merge really
/// does shift the indices, and still clears.
///
/// Compared with the same 0.15 degree tolerance the caller uses to match a changed tilt: the angles
/// are recomputed from the merged scan each time and need not be bit-identical.
fn tilts_only_grew(old: &[f32], new: &[f32]) -> bool {
    new.len() >= old.len() && old.iter().zip(new).all(|(a, b)| (a - b).abs() < 0.15)
}

/// How many volumes a pane keeps after the playhead has moved off them.
///
/// `Volume::new` is called every time the playhead lands on a frame, and a fresh `Volume` starts
/// with an empty [`BINNED_CACHE`] — so a ten-frame loop re-binned every sweep it showed, every
/// lap, forever. Keeping the volumes themselves means each (moment, tilt) is binned once per
/// volume instead of four times a second.
///
/// Sized to the loop window, because that is the working set: what a lap comes back to. The scan
/// behind each one is an `Arc` shared with the app's decoded-volume cache, so what this actually
/// holds is the binned sweeps that were looked at — about 1.3 MB per sweep per volume.
const RECENT_VOLUMES: usize = if cfg!(target_os = "android") {
    8
} else if cfg!(target_arch = "wasm32") {
    // Two, not six. These overlap the app's own scan cache by design — both hold the same
    // `Arc<Scan>` — but the binned sweeps hanging off them are this pane's alone, and in a
    // 32-bit heap that never shrinks, six volumes' worth of them is the difference between a
    // tab that runs all day and one that has to be closed.
    2
} else {
    12
};

/// The binned-sweep cache's tilt slot for a column maximum ([`Volume::column_max`]); one below
/// it is the column maximum of the cleaned tilts.
const COLUMN_MAX_TILT: usize = usize::MAX;
/// Offset of a cleaned reflectivity tilt's cache slot ([`Volume::clean_reflectivity`]).
const CLEAN_TILT_BASE: usize = usize::MAX / 2;
/// Offset of one earlier visit's cache slot, by sweep index ([`Volume::binned_visit`]).
const VISIT_BASE: usize = usize::MAX / 4;

/// A decoded volume plus lazily-binned sweeps for the moments/tilts the user has viewed.
pub struct Volume {
    /// Shared with the app's decoded-volume LRU: the cache and every pane showing this volume
    /// point at one allocation, so a scrub or a live arrival costs a refcount, not a deep copy.
    pub scan: Arc<Scan>,
    /// AWS object name; used to detect when a newer volume has arrived.
    pub name: String,
    pub time: DateTime<Utc>,
    /// Human-readable VCP label for the toolbox, e.g. "VCP 212 (Precipitation, SZ-2)".
    pub vcp: String,
    /// Sorted, deduped tilt angles; the tilt index selects into this.
    pub elevations: Vec<f32>,
    /// Which moments *this* volume carries (the pane keeps the wider union for its UI rows).
    pub moments: [bool; Moment::ALL.len()],
    /// Acquisition times, refreshed with the scan rather than rescanning radials each UI frame.
    tilt_times: Vec<[Option<DateTime<Utc>>; Moment::ALL.len()]>,
    binned: LruCache<(Moment, usize, bool), BinnedSweep>,
    /// Set once a live chunk has been merged in. Such a volume is still being written — half its
    /// tilts may not have arrived — so it must never be kept and shown again later in place of
    /// the complete archived volume of the same name.
    live: bool,
    /// A loop frame kept light (`level2::trim_scan`): only the displayed tilt of the displayed
    /// moment has data. Shown while a long loop plays; the full volume replaces it on pause.
    pub light: bool,
    /// The first cuts of a volume whose rest is still on its way (`level2::arriving`): the tilt
    /// asked for is whole, the ones above it are not here. The full volume replaces it, and it is
    /// never kept.
    pub partial: bool,
    /// Live merges applied to this volume, so a build keyed by it goes stale when it grows and
    /// only then (the pane's own revision also moves when a *newer* volume grows).
    revision: u64,
    acquisition: Option<AcceptedAcquisition>,
    /// User-defined products evaluated on a tilt, keyed by the product's identity, the tilt and
    /// the revision they were worked out at (so a live merge makes them stale).
    products: LruCache<(u64, usize, u64), BinnedSweep>,
}

struct AcceptedAcquisition {
    scan: crate::volume::ScanIdentity,
    revision: u64,
    receipt: crate::live_scan::AcquisitionSnapshot,
}

impl Volume {
    pub(crate) fn acquisition_for(
        &self,
        site: Option<&str>,
    ) -> Option<&crate::live_scan::AcquisitionSnapshot> {
        self.acquisition
            .as_ref()
            .filter(|accepted| {
                accepted.revision == self.revision
                    && accepted.scan.matches(&self.scan)
                    && accepted.receipt.matches_site(site)
            })
            .map(|accepted| &accepted.receipt)
    }

    fn retain_acquisition(&mut self, receipt: Option<crate::live_scan::AcquisitionSnapshot>) {
        self.acquisition = receipt.map(|receipt| AcceptedAcquisition {
            scan: crate::volume::ScanIdentity::new(&self.scan),
            revision: self.revision,
            receipt,
        });
    }

    pub(crate) fn from_live_captured(
        scan: Arc<Scan>,
        name: String,
        time: DateTime<Utc>,
        receipt: Option<crate::live_scan::AcquisitionSnapshot>,
    ) -> Self {
        let mut volume = Self::from_live(scan, name, time);
        if !volume.elevations.is_empty() {
            volume.retain_acquisition(receipt);
        }
        volume
    }

    pub(crate) fn apply_live_captured(
        &mut self,
        scan: Arc<Scan>,
        name: String,
        time: DateTime<Utc>,
        changed: &[f32],
        receipt: Option<crate::live_scan::AcquisitionSnapshot>,
    ) {
        let before = self.revision;
        self.apply_live(scan, name, time, changed);
        if self.revision != before {
            self.retain_acquisition(receipt);
        }
    }
    /// Whether this volume has received a progressive chunk merge.
    pub(crate) fn is_live_partial(&self) -> bool {
        self.live
    }

    pub(crate) fn from_live(scan: Arc<Scan>, name: String, time: DateTime<Utc>) -> Self {
        let mut volume = Self::new(scan, name, time);
        volume.live = true;
        volume
    }

    pub fn new(scan: Arc<Scan>, name: String, time: DateTime<Utc>) -> Self {
        let vcp = scan.coverage_pattern_number().to_string();
        let elevations = level2::elevation_angles(&scan);
        let moments = level2::available_moments(&scan);
        let tilt_times = Self::acquisition_times(&scan, &elevations);
        Self {
            scan,
            name,
            time,
            vcp,
            elevations,
            moments,
            tilt_times,
            binned: LruCache::new(NonZeroUsize::new(BINNED_CACHE).unwrap()),
            live: false,
            light: false,
            partial: false,
            revision: 0,
            acquisition: None,
            products: LruCache::new(NonZeroUsize::new(6).unwrap()),
        }
    }

    fn acquisition_times(
        scan: &Scan,
        elevations: &[f32],
    ) -> Vec<[Option<DateTime<Utc>>; Moment::ALL.len()]> {
        elevations
            .iter()
            .map(|&e| {
                std::array::from_fn(|i| {
                    level2::sweep_time_range(scan, e, Moment::ALL[i]).map(|(_, end)| end)
                })
            })
            .collect()
    }

    /// The newest radial in the displayed moment and tilt, including mid-volume rescans.
    /// Legacy sources without collection metadata retain their volume timestamp.
    pub fn acquisition_time(&self, moment: Moment, tilt: usize) -> DateTime<Utc> {
        self.tilt_times
            .get(tilt)
            .and_then(|times| times[moment.index()])
            .unwrap_or(self.time)
    }

    /// A user-defined product worked out at every gate of tilt `tilt` (`wxdata::udp_volume`),
    /// quantized over `range` (or its own 2nd-98th percentile), cached. `key` identifies the
    /// product (formula, range and environment). A moment this tilt lacks is taken from another
    /// tilt within 0.25° of it: a split cut records reflectivity and velocity on separate
    /// rotations at the same elevation.
    pub fn product_sweep(
        &mut self,
        key: u64,
        expr: &wxdata::udp::Expr,
        range: Option<(f32, f32)>,
        env: wxdata::udp_volume::Env,
        tilt: usize,
    ) -> anyhow::Result<&BinnedSweep> {
        use wxdata::udp_volume::{moment_input, MOMENTS};
        let cache_key = (key, tilt, self.revision);
        if !self.products.contains(&cache_key) {
            let elev = *self
                .elevations
                .get(tilt)
                .ok_or_else(|| anyhow::anyhow!("tilt {tilt} out of range"))?;
            let reads = expr.inputs();
            let reads_any = MOMENTS.iter().any(|m| reads.contains(&moment_input(*m)));
            let near: Vec<usize> = std::iter::once(tilt)
                .chain(
                    (0..self.elevations.len())
                        .filter(|&t| t != tilt && (self.elevations[t] - elev).abs() < 0.25),
                )
                .collect();
            let mut owned: [Option<BinnedSweep>; 6] = Default::default();
            for (i, m) in MOMENTS.iter().enumerate() {
                if !reads.contains(&moment_input(*m)) && (reads_any || i != 0) {
                    continue;
                }
                owned[i] = near
                    .iter()
                    .find_map(|&t| self.binned(*m, t, *m == Moment::Velocity).ok().cloned());
            }
            let tilt_sweeps: [Option<&BinnedSweep>; 6] = std::array::from_fn(|i| owned[i].as_ref());
            let sweep = wxdata::udp_volume::evaluate_tilt(expr, &tilt_sweeps, env)
                .and_then(|t| wxdata::udp_volume::quantize(vec![t], range))
                .and_then(|(s, _)| s.into_iter().next())
                .ok_or_else(|| anyhow::anyhow!("the product has no value on this tilt"))?;
            self.products.put(cache_key, sweep);
        }
        Ok(self.products.get(&cache_key).expect("just inserted"))
    }

    /// How many live merges this volume has taken: 0 for a volume loaded whole.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Apply a live merged volume: swap in the new scan, recompute tilts, and evict only the
    /// binned sweeps whose tilts changed (a shifted tilt set clears the whole cache to be safe).
    pub fn apply_live(
        &mut self,
        scan: Arc<Scan>,
        name: String,
        time: DateTime<Utc>,
        changed: &[f32],
    ) {
        // The first chunks of a new volume carry the metadata and a sweep with no radials yet, so
        // the merged scan has no elevation angles at all. Applying it emptied the tilt list, blanked
        // the moment rows, and made the next frame's bin fail with "tilt 0 out of range". Keep
        // showing the volume we have until the new one has a tilt in it.
        let new_elev = level2::elevation_angles(&scan);
        if new_elev.is_empty() {
            return;
        }
        self.acquisition = None;
        self.scan = scan;
        // Any changed tilt changes the column maximum above it, and its cleaned copy.
        for m in Moment::ALL {
            self.binned.pop(&(m, COLUMN_MAX_TILT, false));
            self.binned.pop(&(m, COLUMN_MAX_TILT - 1, false));
        }
        let cleaned: Vec<_> = self
            .binned
            .iter()
            .map(|(k, _)| *k)
            .filter(|(_, t, _)| (CLEAN_TILT_BASE..COLUMN_MAX_TILT - 1).contains(t))
            .collect();
        for k in cleaned {
            self.binned.pop(&k);
        }
        let visits: Vec<_> = self
            .binned
            .iter()
            .map(|(k, _)| *k)
            .filter(|(_, t, _)| (VISIT_BASE..CLEAN_TILT_BASE).contains(t))
            .collect();
        for k in visits {
            self.binned.pop(&k);
        }
        if !tilts_only_grew(&self.elevations, &new_elev) {
            self.binned.clear(); // tilt indices may have shifted
        } else {
            for angle in changed {
                if let Some(idx) = new_elev.iter().position(|e| (e - angle).abs() < 0.15) {
                    let affected: Vec<_> = self
                        .binned
                        .iter()
                        .map(|(k, _)| *k)
                        .filter(|(_, t, _)| *t == idx)
                        .collect();
                    for key @ (moment, tilt, dealias) in affected {
                        let incremental = (!dealias && moment != Moment::SpecificDifferentialPhase)
                            .then(|| {
                                let target = new_elev[tilt];
                                level2::newest_moment_sweep(&self.scan, target, moment)
                            })
                            .flatten();
                        let updated = incremental.is_some_and(|sweep| {
                            self.binned.get_mut(&key).is_some_and(|binned| {
                                level2::update_binned_sweep_live(binned, sweep).is_ok()
                            })
                        });
                        if !updated {
                            self.binned.pop(&key);
                        }
                    }
                }
            }
        }
        self.elevations = new_elev;
        self.tilt_times = Self::acquisition_times(&self.scan, &self.elevations);
        self.moments = level2::available_moments(&self.scan);
        self.vcp = self.scan.coverage_pattern_number().to_string();
        self.name = name;
        self.time = time;
        self.live = true;
        self.revision += 1;
    }

    /// Whether `changed` — the elevation angles a live merge just updated, straight from
    /// [`apply_live`]'s own parameter — includes this volume's lowest tilt.
    ///
    /// The signal a "follow newest low-level cut" display mode acts on (Phase B5): under
    /// SAILS/MRLE the lowest tilt is rescanned mid-volume, well before the volume as a whole
    /// completes, so waiting for a full-volume boundary to show it throws away exactly the faster
    /// low-level update those scan strategies exist to provide.
    /// The tilt index (into the sorted, deduplicated `elevations`) of a sweep at `angle_deg`.
    pub fn tilt_for_angle(&self, angle_deg: f64) -> Option<usize> {
        tilt_index_for_angle(&self.elevations, angle_deg)
    }

    pub fn changed_includes_lowest_tilt(&self, changed: &[f32]) -> bool {
        self.elevations
            .first()
            .is_some_and(|&lowest| changed.iter().any(|a| (a - lowest).abs() < 0.15))
    }

    /// Bin (and cache) the sweep for `moment` at tilt index `tilt`.
    pub fn binned(
        &mut self,
        moment: Moment,
        tilt: usize,
        dealias: bool,
    ) -> anyhow::Result<&BinnedSweep> {
        let scan = Arc::clone(&self.scan);
        self.binned.try_get_or_insert((moment, tilt, dealias), || {
            level2::bin_scan_opts_recorded(&scan, moment, tilt, dealias)
        })
    }

    /// The visits to `tilt` for `moment` when there is more than one, oldest first, as
    /// `(sweep index, finished ms)`: SAILS and MRLE revisit the lowest tilt partway through a
    /// volume (`level2::moment_visits`). Empty for a tilt visited once.
    pub fn visits(&self, moment: Moment, tilt: usize) -> Vec<(usize, i64)> {
        let visits = level2::moment_visits(&self.scan, moment, tilt);
        if visits.len() > 1 {
            visits
        } else {
            Vec::new()
        }
    }

    /// [`Self::binned`], or an earlier visit to the tilt when `visit` names one (index into
    /// [`Self::visits`]; 1010.md V6). The newest visit is the tilt's own sweep.
    pub fn binned_visit(
        &mut self,
        moment: Moment,
        tilt: usize,
        dealias: bool,
        visit: Option<usize>,
    ) -> anyhow::Result<&BinnedSweep> {
        let visits = self.visits(moment, tilt);
        match visit
            .and_then(|i| visits.get(i))
            .filter(|_| visit != Some(visits.len() - 1))
        {
            Some(&(sweep, _)) => {
                let scan = Arc::clone(&self.scan);
                self.binned
                    .try_get_or_insert((moment, VISIT_BASE + sweep, dealias), || {
                        level2::bin_sweep_index(&scan, moment, sweep, dealias)
                    })
            }
            None => self.binned(moment, tilt, dealias),
        }
    }

    /// When visit `visit` to `tilt` was scanned, or [`Self::acquisition_time`] for the newest.
    pub fn visit_time(&self, moment: Moment, tilt: usize, visit: Option<usize>) -> DateTime<Utc> {
        visit
            .and_then(|i| self.visits(moment, tilt).get(i).copied())
            .filter(|&(_, ms)| ms > 0)
            .and_then(|(_, ms)| DateTime::from_timestamp_millis(ms))
            .unwrap_or_else(|| self.acquisition_time(moment, tilt))
    }

    /// Reflectivity at tilt `tilt` with its non-weather echo removed by the same tilt's CC
    /// (`level2::clean_reflectivity`, "Reflectivity X"), cached with the binned sweeps. Without
    /// CC at this tilt, the reflectivity as it is.
    pub fn clean_reflectivity(&mut self, tilt: usize) -> anyhow::Result<&BinnedSweep> {
        let key = (Moment::Reflectivity, CLEAN_TILT_BASE + tilt, false);
        if !self.binned.contains(&key) {
            let refl = self.binned(Moment::Reflectivity, tilt, false)?.clone();
            let clean = match self.binned(Moment::CorrelationCoefficient, tilt, false) {
                Ok(cc) => level2::clean_reflectivity(&refl, cc),
                Err(_) => refl,
            };
            self.binned.put(key, clean);
        }
        Ok(self.binned.get(&key).expect("just inserted"))
    }

    /// The column maximum of `moment` over every tilt (`level2::column_max`: for reflectivity,
    /// the radar's composite "max reflectivity"), cached with the binned sweeps. `clean` takes it
    /// over the cleaned reflectivity tilts instead.
    pub fn column_max(&mut self, moment: Moment, clean: bool) -> anyhow::Result<&BinnedSweep> {
        let clean = clean && moment == Moment::Reflectivity;
        let key = (moment, COLUMN_MAX_TILT - usize::from(clean), false);
        if !self.binned.contains(&key) {
            let tilts = if clean {
                (0..self.elevations.len())
                    .filter_map(|t| self.clean_reflectivity(t).ok().cloned())
                    .collect()
            } else {
                self.moment_tilts(moment)
            };
            let cm = level2::column_max(&tilts)
                .ok_or_else(|| anyhow::anyhow!("no {moment:?} tilts for a column maximum"))?;
            self.binned.put(key, cm);
        }
        Ok(self.binned.get(&key).expect("just inserted"))
    }

    /// All reflectivity tilts as owned sweeps (lowest→highest), for vertical cross-sections.
    pub fn reflectivity_tilts(&mut self) -> Vec<BinnedSweep> {
        self.moment_tilts(Moment::Reflectivity)
    }

    /// All tilts of `moment` as owned sweeps (lowest→highest). Cross-sections of velocity show
    /// how a couplet leans with height; CC slices show how deep a debris ball actually is.
    pub fn moment_tilts(&mut self, moment: Moment) -> Vec<BinnedSweep> {
        self.all_tilts(moment, false)
    }

    /// Every tilt of `moment` there is, lowest first, those not binned yet binned side by side.
    fn all_tilts(&mut self, moment: Moment, dealias: bool) -> Vec<BinnedSweep> {
        let key = |t: usize| (moment, t, dealias);
        let n = self.elevations.len();
        let missing: Vec<usize> = (0..n).filter(|&t| !self.binned.contains(&key(t))).collect();
        let made = level2::bin_tilts_recorded(&self.scan, moment, &missing, dealias);
        // Taken in order with the ones held, which a small cache may let go of on the way.
        let mut made = missing.into_iter().zip(made).peekable();
        let mut out = Vec::with_capacity(n);
        for t in 0..n {
            if made.peek().is_some_and(|(m, _)| *m == t) {
                if let Some((_, Ok(sweep))) = made.next() {
                    out.push(sweep.clone());
                    self.binned.put(key(t), sweep);
                }
            } else if let Ok(sweep) = self.binned(moment, t, dealias) {
                out.push(sweep.clone());
            }
        }
        out
    }

    /// All velocity tilts, dealiased (lowest→highest) — `moment_tilts`'s own `Moment::Velocity`
    /// call always asks for the folded sweep, which manufactures huge false gate-to-gate jumps if
    /// fed straight into rotation detection.
    pub fn velocity_tilts_dealiased(&mut self) -> Vec<BinnedSweep> {
        self.all_tilts(Moment::Velocity, true)
    }
}

/// A pane's CAPPI product: a constant-altitude slice of the pane's own volume.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneCappi {
    /// Altitude in `datum`, km.
    pub alt_km: f32,
    pub datum: wxdata::cappi::HeightDatum,
    /// Shade where no beam passes through this altitude (cone of silence, under the lowest
    /// beam, between far tilts) so a gap is never read as "no echo".
    pub show_gaps: bool,
}

impl Default for PaneCappi {
    fn default() -> Self {
        PaneCappi {
            alt_km: 3.0,
            datum: wxdata::cappi::HeightDatum::AboveSeaLevel,
            show_gaps: true,
        }
    }
}

/// A pane's attenuation-correction product (`app::attn_pane`): the band set by hand, if any.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaneAttn {
    pub band_by_hand: Option<wxdata::attenuation::Band>,
}

/// A pane's dual-PRF velocity correction product (`app::dprf_pane`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneDprf {
    /// Paint the gates the correction changed in one flat colour.
    pub mark_changes: bool,
}

impl Default for PaneDprf {
    fn default() -> Self {
        PaneDprf { mark_changes: true }
    }
}

/// One map pane.
pub struct MapView {
    pub camera: crate::render::mercator::Camera,
    pub map_3d: Map3dState,
    /// Selected radar site (`None` = Supercell's cleared "None" state).
    pub site: Option<String>,
    pub moment: Moment,
    pub tilt: usize,
    /// Phase B5: while following live, jump the display to tilt 0 the instant a sweep at the
    /// volume's lowest elevation lands — including a SAILS/MRLE mid-volume rescan — rather than
    /// waiting for the tilt the user happened to already have selected, or for the volume as a
    /// whole to complete. Off by default: it overrides the user's own tilt choice, so it should
    /// be something they turn on, not a standing behavior sprung on them.
    pub follow_lowest_cut: bool,
    /// Show the column maximum over every tilt ("max reflectivity") instead of one tilt.
    /// Reflectivity only; other moments ignore it.
    pub column_max: bool,
    /// Show reflectivity with its non-weather echo removed ("Reflectivity X", `level2::
    /// clean_reflectivity`). Reflectivity only; with `column_max`, the maximum of the cleaned
    /// tilts.
    pub clean_reflectivity: bool,
    /// A user-defined product (`Settings::udp_products`, by name) shown on the map in place of
    /// the moment, worked out at every gate of the shown tilt.
    pub user_product: Option<String>,
    /// A column user-defined product (by name) drawn as the `FieldLayer::UserColumn` 2D field
    /// over the moment (`app::column_product`). Separate from `user_product`: a column formula
    /// has one value per ground point, so it does not replace the tilt shown beneath it.
    pub column_product: Option<String>,
    /// The range the shown user product's colours span, for its legend.
    pub product_range: Option<(f32, f32)>,
    /// The moment the pane was on when the product was put on the map: picking another moment
    /// takes the product off.
    pub product_moment: Moment,
    /// Per product (indexed by [`Moment::index`]): a value band, internal units, that flashes on
    /// the map so every echo in it stands out ("flash a range"). Set by dragging across the
    /// colour scale; a click on the scale clears it.
    pub flash_ranges: [Option<(f32, f32)>; Moment::ALL.len()],
    /// While following live, show each sweep as the radar starts it: the tilt changes to the
    /// elevation being scanned when that sweep's first chunk lands. The broader sibling of
    /// `follow_lowest_cut` (which only ever jumps to the lowest tilt); the controls keep at most
    /// one of the two on. A tilt picked by hand holds until the next sweep begins.
    pub follow_live_sweep: bool,
    /// The sweep (`ScanProgress::elevation_number`) `follow_live_sweep` last moved the tilt to,
    /// so it moves once per sweep rather than on every chunk.
    pub followed_sweep: Option<usize>,
    /// Per-moment display threshold (physical units), indexed by [`Moment::index`].
    pub thresholds: [Option<f32>; Moment::ALL.len()],
    pub threshold_enabled: [bool; Moment::ALL.len()],
    pub volume: Option<Volume>,
    /// Volumes the playhead has moved off, with their binned sweeps intact. See
    /// [`RECENT_VOLUMES`]; use [`MapView::show_volume`] rather than touching this.
    recent: LruCache<String, Volume>,
    /// The site the current volume/fetch belongs to; drives site-change detection.
    pub loaded_site: Option<String>,
    /// Set when the camera was aimed deliberately (Event Library, a bookmark, `HOOKECHO_GOTO`)
    /// rather than by panning. Switching site normally recenters on the radar, which would throw
    /// away the framing the deep link just asked for; this survives exactly one such recenter.
    pub camera_placed: bool,
    /// The camera this pane last drew with, and a fly-to in progress (`app::camera_flight`).
    pub shown_camera: Option<crate::render::mercator::Camera>,
    pub(crate) flight: Option<crate::app::camera_flight::Flight>,
    /// Archive/live playback state; `timeline.following` is the live auto-update flag.
    pub timeline: crate::timeline::Timeline,
    /// The way from the scan shown into the forecast and back (`app::guidance`); session state.
    pub(crate) guidance: crate::app::guidance::Guidance,
    pub(crate) model_playback: crate::timeline::ModelPlayback,
    /// This pane's field crossfades in progress (`crate::field_fade`).
    pub(crate) field_fade: crate::field_fade::FadeState,
    pub(crate) models: crate::model_pane::ModelControls,
    pub(crate) model_group: Option<u8>,
    /// Two runs of the selected model at one time (`app::run_compare`); session state.
    pub(crate) run_compare: Option<crate::app::RunCompare>,
    /// The run kept to compare others with, and the controls as they were before it was.
    pub(crate) run_reference: Option<chrono::DateTime<chrono::Utc>>,
    pub(crate) run_before: Option<Box<crate::model_pane::ModelControls>>,
    /// The analysis-time group (1..=MAX_PANES) whose linked clock this pane follows while time
    /// linking is on (`app::pane_time`, M5.1). Every pane starts in group 1.
    pub(crate) time_group: u8,
    pub(crate) spatial_links: crate::pane_links::SpatialLinks,
    pub(crate) spatial_restore_raw: Option<serde_json::Value>,
    pub(crate) spatial_camera_snapshot: crate::render::mercator::Camera,
    pub(crate) spatial_site_snapshot: Option<String>,
    pub(crate) model_restore_raw: Option<serde_json::Value>,
    pub(crate) model_link_snapshot: crate::model_pane::ModelControls,
    pub(crate) last_model_fields:
        std::collections::HashMap<crate::render::FieldLayer, crate::app::ModelRequest>,
    pub smooth: bool,
    /// Storm-relative velocity (velocity moment only); session state, not persisted.
    pub srv: bool,
    /// Storm motion the SRV subtracts: direction toward (deg from north) and speed (knots).
    pub storm_dir_deg: f32,
    pub storm_speed_kt: f32,
    /// Basemap source under the radar (`None` = off).
    pub basemap: crate::tiles::BasemapStyle,
    pub show_radar: bool,
    /// This pane shows a CAPPI instead of the tilt (`app/cappi_pane.rs`): its own altitude and
    /// datum, independent of every other pane and of the CAPPI window.
    pub cappi: Option<PaneCappi>,
    /// The pane's per-tilt rain-rate product (`app::rain_pane`): the shown tilt's reflectivity
    /// through a stated relation, painted in place of the tilt. The tilt itself is untouched.
    pub rain: Option<wxdata::rainrate::Method>,
    /// The pane's attenuation-corrected reflectivity product (`app::attn_pane`).
    pub attn: Option<PaneAttn>,
    /// The pane's dual-PRF corrected velocity product (`app::dprf_pane`).
    pub dprf: Option<PaneDprf>,
    pub show_legend: bool,
    pub loading: bool,
    pub last_poll: Option<Instant>,
    pub error: Option<String>,
    /// Wall clock the last time a *live* volume actually landed here — a completed poll or a live
    /// stream sweep merge, never an archive/loop-replay redisplay of something already fetched.
    /// Paired with the clock of the newest radial in it (None when the feed left it unknown) this
    /// is the provider ingest lag: how far
    /// behind wall clock the data already was by the time this client got it, independent of
    /// whatever a rolling loop happens to be showing on screen right now.
    pub last_live_arrival: Option<(DateTime<Utc>, DateTime<Utc>)>,
    /// Explicit acquisition state for the feed associated with this pane.
    pub live_scan: crate::live_scan::LiveScan,
    /// How far the live chunk stream has scanned into the current sweep, right now — cleared
    /// whenever the stream isn't actively feeding this pane (stream end, site change) so a stale
    /// in-progress reading never lingers on screen.
    pub live_progress: Option<wxdata::live::ScanProgress>,
    /// Local receipt time of newly admitted progress metadata. The map marker instead owns
    /// the native radial geometry of an accepted decoded update (`live_sweep`).
    pub live_progress_at: Option<Instant>,
    /// Revision-owned, finite geometry of newly accepted native radials, never an antenna guess.
    pub(crate) live_sweep: Option<crate::app::live_sweep::LiveSweep>,
    /// Monotonic identity for the merged live scan. The volume object name stays constant while
    /// chunks fill a tilt, so 3D caches include this revision to expose each accepted update.
    pub live_scan_revision: u64,
    /// Chunk fetch retries on the current live stream connection so far — see
    /// `wxdata::live::Update::retries`. Reset to 0 whenever the stream itself restarts (a fresh
    /// connection has a clean slate), not merely on a display change, so it answers "has this
    /// connection been flaky" rather than "was some earlier connection ever flaky."
    pub live_retries: u32,
    /// Wall clock the last live-stream update spent assembling and merging — the local half of
    /// live latency, alongside `last_live_arrival`'s provider-side half. See
    /// `wxdata::live::Update::decode_time`. Only ever set from a live-stream sweep merge, so it
    /// stays meaningful (not zeroed by an unrelated redraw) between updates.
    pub last_decode_time: Option<std::time::Duration>,
    /// Recent live arrivals for the Analyst log's graph, oldest first: `(arrived, seconds since the
    /// radar scanned the last radial, measured decode milliseconds)`, each None when unknown.
    /// Capped at [`LIVE_HISTORY`].
    pub live_history: std::collections::VecDeque<(DateTime<Utc>, Option<f32>, Option<f32>)>,
    /// One-shot client transport receipt for the next 2D upload and bounded queue timings.
    pub live_render_started: Option<Instant>,
    pub live_queue_timings: Arc<crate::render::LiveQueueTimings>,
    /// Timings of the sources this pane followed before, newest last, for the diagnostics export:
    /// each distribution stays with its own source, and a change of source does not lose one.
    pub live_timings_before: std::collections::VecDeque<Arc<crate::render::LiveQueueTimings>>,
    pub live_tally: crate::render::live_trace::DeliveryTally,
    /// National field layers drawn in this pane. Per-pane rather than app-wide: two panes is how
    /// you compare two fields, and the model-difference layer would rather be a pair of panes
    /// than a subtraction. The grids themselves stay in one shared cache — only the choice of
    /// what to draw lives here.
    pub fields_on: std::collections::HashSet<crate::render::FieldLayer>,
    /// ROADMAP_NEW F6/J4 "blink A/B": while true, this pane alternates which of `CompareA`/
    /// `CompareB` is in `fields_on` on a timer, so the two models' own fields can be compared in
    /// one pane instead of needing "View side by side"'s two linked panes. Session state, not
    /// persisted — same as `srv`, nothing here belongs in a saved workspace.
    pub blink_compare: bool,
    /// ROADMAP_NEW F6/J4 transparent overlay: draw both comparison grids in this pane with B at
    /// half opacity. Session state, mutually exclusive with `blink_compare` and side-by-side.
    pub overlay_compare: bool,
    /// ROADMAP_NEW F6/J4 swipe: A occupies the left side and B the right side of one pane.
    /// Session-only and mutually exclusive with blink, overlay, and side-by-side comparison.
    pub swipe_compare: bool,
    /// Horizontal split position as a fraction of pane width.
    pub swipe_fraction: f32,
    /// Whether the current pane drag started on the model-comparison divider. The divider and
    /// map deliberately share one egui interaction target; keeping ownership here prevents the
    /// same pointer gesture from being claimed by both the swipe and camera pan paths.
    pub swipe_dragging: bool,
    /// Every moment seen in any volume from `loaded_site`, cleared when the site changes.
    ///
    /// A single live volume is only as complete as the tilts that have arrived: early in a scan
    /// the merged volume is reflectivity-only, so reading availability off it alone made the
    /// dual-pol rows blink out of the sidebar once a volume. What a radar sends doesn't change
    /// mid-session, so remember it.
    pub moments_seen: [bool; Moment::ALL.len()],
    /// ROADMAP_NEW B6.11 step 11: this pane's dual-feed health/failover decision for live NEXRAD
    /// radar. `None` off a NEXRAD site, or before the pane has started following one live —
    /// `crate::app::HookEchoApp` owns creating/replacing/dropping it (site changes, relay URL
    /// settings changes) since only it knows the current site and settings. Native only, like
    /// `crate::radar_provider_manager` itself.
    #[cfg(not(target_arch = "wasm32"))]
    pub radar_providers: Option<crate::radar_provider_manager::SiteProviders>,
}

impl MapView {
    /// Whether its scans stand on an archive's axis, which times link and strict sets go by: a
    /// NEXRAD's, or a saved case's stretch of one.
    pub(crate) fn on_archive_axis(&self) -> bool {
        let saved = |s: &str| wxdata::sites::is_local(s) && self.timeline.window().is_some();
        let site = self.site.as_deref();
        site.is_some_and(|s| wxdata::sites::is_nexrad(s) || saved(s))
    }

    /// Time of the radar data actually retained on screen, independent of a pending playhead move:
    /// an earlier SAILS visit's own time when one is shown ([`Self::shown_visit`]).
    pub(crate) fn displayed_radar_time(&self) -> Option<DateTime<Utc>> {
        let visit = self.shown_visit();
        self.volume
            .as_ref()
            .map(|v| v.visit_time(self.moment, self.tilt, visit))
    }

    /// The earlier visit to the shown tilt the timeline has stepped back into (1010.md V6), while
    /// the volume on screen is the frame at the playhead; `None` shows the newest. Column maximum
    /// and cleaned reflectivity read every visit's tilt, so they stay on the newest.
    pub(crate) fn shown_visit(&self) -> Option<usize> {
        let vol = self.volume.as_ref()?;
        let at_playhead = self.timeline.current().map(|id| id.name()) == Some(vol.name.as_str());
        let plain =
            !(self.moment == Moment::Reflectivity && (self.column_max || self.clean_reflectivity));
        self.timeline.visit().filter(|_| at_playhead && plain)
    }
    /// Volumes held off-screen for the playhead to come back to.
    pub fn recent_len(&self) -> usize {
        self.recent.len()
    }

    /// Turn the map-pitch 3D view on or off, moving the camera to the pose that mode rests at:
    /// pitched over for 3D, flat and north-up for 2D. One place on purpose — the 3D options panel
    /// and `PaletteAction::ToggleMap3d` both come through here, so a pane cannot end up in 3D
    /// with a flat camera (which renders as 2D with extra cost and reads as the toggle not
    /// working) depending on which control was used.
    ///
    /// A no-op when already in the requested mode, so re-selecting the current mode does not
    /// reset a camera angle the user set by hand.
    pub fn set_map_3d(&mut self, on: bool) {
        if self.map_3d.enabled == on {
            return;
        }
        self.map_3d.enabled = on;
        if on {
            // The view it was left in; flat was a choice in 3D, but not one to come back to.
            let (pitch, bearing) = self.map_3d.last_camera.unwrap_or((50.0, 0.0));
            self.camera.pitch = if pitch < 5.0 { 50.0 } else { pitch };
            self.camera.bearing = bearing;
        } else {
            self.map_3d.last_camera = Some((self.camera.pitch, self.camera.bearing));
            self.camera.pitch = 0.0;
            self.camera.bearing = 0.0;
        }
    }

    /// `follow_live_sweep`, applied after a live chunk has merged: move to the tilt the radar is
    /// sweeping, once per sweep. Waits until the sweep's angle is in the volume (its first chunk
    /// merged), and does nothing unless following live.
    pub fn follow_sweep(&mut self) {
        if !self.follow_live_sweep || !self.timeline.following {
            return;
        }
        let Some(p) = self.live_progress.filter(|p| p.elevation_number > 0) else {
            return;
        };
        if self.followed_sweep == Some(p.elevation_number) {
            return;
        }
        let at = self
            .volume
            .as_ref()
            .and_then(|vol| vol.tilt_for_angle(p.elevation_angle_deg));
        if let Some(i) = at {
            self.tilt = i;
            self.followed_sweep = Some(p.elevation_number);
        }
    }

    /// The animation and inventory share admission and monotonic cut selection. Late valid
    /// metadata still fills inventory; duplicate/rejected input cannot renew an old animation.
    pub(crate) fn observe_live_progress(
        &mut self,
        progress: wxdata::live::ScanProgress,
        received: DateTime<Utc>,
        receipt: Instant,
    ) {
        if !self.live_scan.progress(progress, received) {
            return;
        }
        let marker = self.live_scan.progress;
        if self.live_progress != marker {
            self.live_progress = marker;
            self.live_progress_at = marker.map(|_| receipt);
        }
    }

    pub fn new(site: Option<String>, camera: crate::render::mercator::Camera) -> Self {
        Self {
            camera,
            spatial_camera_snapshot: camera,
            spatial_site_snapshot: site.clone(),
            spatial_links: Default::default(),
            spatial_restore_raw: None,
            map_3d: Map3dState::default(),
            site,
            moment: Moment::Reflectivity,
            tilt: 0,
            follow_lowest_cut: false,
            column_max: false,
            clean_reflectivity: false,
            user_product: None,
            column_product: None,
            product_range: None,
            product_moment: Moment::Reflectivity,
            flash_ranges: [None; Moment::ALL.len()],
            follow_live_sweep: false,
            followed_sweep: None,
            thresholds: [None; Moment::ALL.len()],
            threshold_enabled: [false; Moment::ALL.len()],
            volume: None,
            recent: LruCache::new(NonZeroUsize::new(RECENT_VOLUMES).unwrap()),
            loaded_site: None,
            camera_placed: false,
            shown_camera: None,
            flight: None,
            timeline: crate::timeline::Timeline::default(),
            guidance: Default::default(),
            model_playback: crate::timeline::ModelPlayback::default(),
            field_fade: Default::default(),
            models: crate::model_pane::ModelControls::default(),
            model_group: Some(1),
            time_group: 1,
            model_restore_raw: None,
            model_link_snapshot: crate::model_pane::ModelControls::default(),
            run_compare: None,
            run_reference: None,
            run_before: None,
            last_model_fields: Default::default(),
            smooth: true,
            srv: false,
            storm_dir_deg: 240.0,
            storm_speed_kt: 25.0,
            basemap: crate::tiles::BasemapStyle::default(),
            show_radar: true,
            cappi: None,
            rain: None,
            attn: None,
            dprf: None,
            show_legend: true,
            loading: false,
            last_poll: None,
            error: None,
            last_live_arrival: None,
            live_scan: Default::default(),
            live_progress: None,
            live_progress_at: None,
            live_sweep: None,
            live_scan_revision: 0,
            live_retries: 0,
            live_history: Default::default(),
            last_decode_time: None,
            live_render_started: None,
            live_queue_timings: Arc::new(crate::render::LiveQueueTimings::default()),
            live_timings_before: Default::default(),
            live_tally: Default::default(),
            fields_on: Default::default(),
            blink_compare: false,
            overlay_compare: false,
            swipe_compare: false,
            swipe_fraction: 0.5,
            swipe_dragging: false,
            moments_seen: [false; Moment::ALL.len()],
            #[cfg(not(target_arch = "wasm32"))]
            radar_providers: None,
        }
    }

    /// The active threshold for the current moment, if enabled.
    pub fn active_threshold(&self) -> Option<f32> {
        let i = self.moment.index();
        if self.threshold_enabled[i] {
            self.thresholds[i]
        } else {
            None
        }
    }

    /// The SRV storm motion as set: toward degrees and knots, when SRV is on for velocity.
    pub fn storm_motion_set(&self) -> Option<(f32, f32)> {
        self.storm_motion_uv()
            .map(|_| (self.storm_dir_deg, self.storm_speed_kt))
    }

    /// Storm motion as (east, north) components in m/s, from the toolbox dir/speed (knots).
    /// `None` unless SRV is on and the velocity moment is active (SRV is velocity-only).
    pub fn storm_motion_uv(&self) -> Option<(f32, f32)> {
        if !self.srv || self.moment != Moment::Velocity {
            return None;
        }
        let speed_ms = self.storm_speed_kt / 1.943_844; // knots -> m/s
        let r = self.storm_dir_deg.to_radians();
        Some((speed_ms * r.sin(), speed_ms * r.cos())) // east = sin(bearing), north = cos
    }

    /// Clamp the tilt index to the loaded volume's elevation list.
    /// Show the volume named `name`, reusing the one this pane already binned if it has it.
    ///
    /// The playhead moving off a volume is not the same as being done with it — a loop comes back
    /// round. The displaced volume goes into [`Self::recent`] with its binned sweeps, and coming
    /// back to it is a hash lookup rather than a full az x gate rebin of every sweep on display.
    ///
    /// `scan` is only used when this pane has never binned that volume; it is an `Arc` from the
    /// app's decoded-volume cache either way, so the two paths hold the same allocation.
    pub fn show_volume(&mut self, scan: Arc<Scan>, name: String, time: DateTime<Utc>) {
        // A light copy of this frame kept from a loop is replaced by the full volume.
        let vol = self
            .recent
            .pop(&name)
            .filter(|v| !v.light)
            .unwrap_or_else(|| Volume::new(scan, name, time));
        if let Some(old) = self.volume.replace(vol) {
            // Not a volume still being written, and not a stale copy of the one just shown.
            if !old.live && !old.partial && old.name != self.volume.as_ref().expect("just set").name
            {
                self.recent.put(old.name.clone(), old);
            }
        }
    }

    /// Whether a live volume is one to show: never one older than the pane has had, unless its map
    /// is empty. A pane back from the archive has had the volume still being scanned, and with the
    /// last whole one refused for being older it stayed empty: the live stream, which would bring
    /// a newer one, waits for a first volume to build on.
    pub(crate) fn accept_live(&mut self, name: &str, time: DateTime<Utc>) -> bool {
        if self.volume.is_none() {
            self.live_scan.nothing_shown();
        }
        self.live_scan.accept_volume(name, time, Utc::now())
    }

    /// Start new timings: the radar or its source changed, and one distribution never spans two.
    /// Uploads in flight keep the old ones.
    pub(crate) fn restart_live_timings(&mut self) {
        const KEPT: usize = 4;
        self.live_render_started = None;
        let old = std::mem::take(&mut self.live_queue_timings);
        if !old.revision_traces().is_empty() {
            self.live_timings_before.push_back(old);
            if self.live_timings_before.len() > KEPT {
                self.live_timings_before.pop_front();
            }
        }
    }

    /// Every revision trace still held, earlier sources first.
    pub(crate) fn live_revision_traces(&self) -> Vec<crate::render::live_trace::RevisionTrace> {
        self.live_timings_before
            .iter()
            .chain([&self.live_queue_timings])
            .flat_map(|t| t.revision_traces())
            .collect()
    }

    /// Neither the volume shown nor any kept from before.
    #[cfg(test)]
    pub(crate) fn forget_volumes(&mut self) {
        self.volume = None;
        self.recent.clear();
    }

    /// The whole decoded scan of `name`, when this pane is showing it or still holds it from an
    /// earlier frame.
    pub(crate) fn held_scan(&self, name: &str) -> Option<Arc<Scan>> {
        let shown = self.volume.as_ref().filter(|v| v.name == name && !v.live);
        shown
            .or_else(|| self.recent.peek(name))
            .filter(|v| !v.light)
            .map(|v| Arc::clone(&v.scan))
    }

    /// [`Self::show_volume`] for a scan other views were already built from: exactly this
    /// decoded scan at revision 0, never an earlier copy of the same name.
    pub(crate) fn show_prepared(&mut self, scan: Arc<Scan>, name: String, time: DateTime<Utc>) {
        if self.recent.peek(&name).is_some_and(|v| {
            !Arc::ptr_eq(&v.scan, &scan) || v.revision != 0 || v.acquisition.is_some()
        }) {
            self.recent.pop(&name);
        }
        self.show_volume(scan, name, time);
    }

    /// Show a light loop frame (`level2::trim_scan`); a full copy already held is used instead.
    pub fn show_light_volume(&mut self, scan: Arc<Scan>, name: String, time: DateTime<Utc>) {
        let vol = self.recent.pop(&name).unwrap_or_else(|| {
            let mut v = Volume::new(scan, name, time);
            v.light = true;
            v
        });
        if let Some(old) = self.volume.replace(vol) {
            if !old.live && !old.partial && old.name != self.volume.as_ref().expect("just set").name
            {
                self.recent.put(old.name.clone(), old);
            }
        }
    }

    /// Show the first cuts of a volume still on its way; what the pane holds of it already, from
    /// an earlier visit, is more and is shown instead.
    pub fn show_partial_volume(&mut self, scan: Arc<Scan>, name: String, time: DateTime<Utc>) {
        self.show_light_volume(scan, name, time);
        if let Some(v) = self.volume.as_mut().filter(|v| v.light) {
            v.partial = true;
            // Nothing made from it is taken for the whole volume's, which starts at revision 0.
            v.revision = 1 << 32;
        }
    }

    /// `moment` at `(lon, lat)` in every volume this pane holds — the displayed one and the ones
    /// the playhead moved off (see [`Self::recent`]), which is the loop being played — oldest
    /// first. Read at each volume's tilt nearest `elevation_deg`, since a VCP change can renumber
    /// tilts; a volume with none within 0.3° of it is left out rather than read at another angle.
    /// The value is `None` where that volume has nothing at the point. Cheap for a loop that was
    /// played on this moment and tilt: those sweeps are already binned.
    pub fn point_series(
        &mut self,
        moment: Moment,
        elevation_deg: f32,
        lon: f64,
        lat: f64,
    ) -> Vec<(DateTime<Utc>, Option<f32>)> {
        let mut out: Vec<(DateTime<Utc>, Option<f32>)> = self
            .volume
            .iter_mut()
            .chain(self.recent.iter_mut().map(|(_, v)| v))
            .filter_map(|vol| {
                let (tilt, e) = vol
                    .elevations
                    .iter()
                    .enumerate()
                    .min_by(|a, b| {
                        (a.1 - elevation_deg)
                            .abs()
                            .total_cmp(&(b.1 - elevation_deg).abs())
                    })
                    .map(|(t, e)| (t, *e))?;
                if (e - elevation_deg).abs() > 0.3 {
                    return None;
                }
                let time = vol.time;
                let sweep = vol.binned(moment, tilt, false).ok()?;
                Some((time, sweep.sample_at(lon, lat).and_then(|g| g.value)))
            })
            .collect();
        out.sort_by_key(|(t, _)| *t);
        out
    }

    /// Forget every kept volume. The site changed, so none of them is of anywhere being looked at.
    pub fn forget_recent(&mut self) {
        self.recent.clear();
    }

    pub fn clamp_tilt(&mut self) {
        if let Some(v) = &self.volume {
            if !v.elevations.is_empty() && self.tilt >= v.elevations.len() {
                self.tilt = v.elevations.len() - 1;
            }
        }
    }

    /// What this site's radar sends: the union over every volume seen since the site was
    /// selected, or "everything" before the first one lands.
    pub fn moments(&self) -> [bool; Moment::ALL.len()] {
        if self.moments_seen.iter().any(|m| *m) {
            self.moments_seen
        } else {
            [true; Moment::ALL.len()]
        }
    }

    /// Snap the selected product to one this volume actually carries — a TDWR has no dual-pol
    /// moments, and neither does anything from before the 2011-13 upgrade.
    pub fn clamp_moment(&mut self) {
        let Some(v) = &self.volume else { return };
        for (seen, got) in self.moments_seen.iter_mut().zip(v.moments) {
            *seen |= got;
        }
        let have = self.moments();
        if !have[self.moment.index()] {
            if let Some(m) = Moment::ALL.into_iter().find(|m| have[m.index()]) {
                self.moment = m;
            }
        }
    }

    /// Number of tilts in this pane's own loaded volume (0 if none).
    pub fn elevation_count(&self) -> usize {
        self.volume.as_ref().map_or(0, |v| v.elevations.len())
    }

    /// Clamp the tilt index to `count` tilts (used when a pane binds another pane's volume).
    pub fn clamp_tilt_to(&mut self, count: &usize) {
        if *count > 0 && self.tilt >= *count {
            self.tilt = *count - 1;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    fn marker_progress(cut: usize, chunk: usize, start: i64) -> wxdata::live::ScanProgress {
        wxdata::live::ScanProgress {
            volume_start_ms: Some(start),
            vcp_number: Some(212),
            cut_kind: wxdata::live::CutKind::Standard,
            elevation_number: cut,
            total_elevations: 3,
            elevation_angle_deg: 0.5,
            azimuth_rate_dps: 18.0,
            azimuth_start_deg: ((chunk - 1) * 120) as f64,
            azimuth_end_deg: (chunk * 120) as f64,
            chunk_index: chunk,
            chunks_in_sweep: 3,
        }
    }

    /// Binning a volume's tilts together gives each tilt what binning it alone gives, in order,
    /// with one of them held already and with none.
    pub(crate) fn assert_tilts_agree(scan: &std::sync::Arc<super::Scan>, moment: super::Moment) {
        use super::*;
        let say = |s: &BinnedSweep| format!("{s:?}");
        let new = || Volume::new(Arc::clone(scan), String::new(), DateTime::UNIX_EPOCH);
        for dealias in [false, moment == Moment::Velocity] {
            let alone: Vec<_> = (0..new().elevations.len())
                .filter_map(|t| level2::bin_scan_opts_recorded(scan, moment, t, dealias).ok())
                .map(|s| say(&s))
                .collect();
            assert!(!alone.is_empty(), "{moment:?}");
            for held in [None, Some(0)] {
                let mut v = new();
                held.map(|t| v.binned(moment, t, dealias).is_ok());
                for _ in 0..2 {
                    let together = v.all_tilts(moment, dealias);
                    assert!(together.iter().map(say).eq(alone.iter().cloned()));
                }
            }
        }
    }

    #[test]
    fn a_change_of_source_starts_new_timings_and_keeps_the_old_ones_apart() {
        let mut view = MapView::new(
            Some("KTLX".into()),
            crate::render::mercator::Camera::at_lonlat(-97.0, 35.0, 6.0),
        );
        for (revision, provider) in (1..=7).zip(["a", "b", "c", "d", "e", "f", "g"]) {
            view.live_render_started = Some(Instant::now());
            view.restart_live_timings();
            view.restart_live_timings(); // nothing timed since: nothing to keep
            assert!(view.live_render_started.is_none());
            assert!(view.live_queue_timings.revision_traces().is_empty());
            view.live_queue_timings.accept_revision(
                crate::render::live_trace::RevisionIdentity {
                    receiver_pane: 0,
                    site: view.site.clone(),
                    provider: Some(provider.into()),
                    volume: provider.into(),
                    volume_start_unix_ms: None,
                    accepted_revision: revision,
                    raw_acquisition: None,
                },
                Some(Instant::now()),
                None,
                None,
            );
        }
        let traces = view.live_revision_traces();
        let held: Vec<_> = traces
            .iter()
            .map(|t| t.identity.provider.as_deref().unwrap())
            .collect();
        assert_eq!(
            held,
            ["c", "d", "e", "f", "g"],
            "the last four and this one"
        );
        let summary = crate::render::live_latency::summarise(&traces);
        assert!(summary
            .iter()
            .filter(|s| s.stage == "receipt_to_accept")
            .all(|s| s.samples == 1));
    }

    #[test]
    fn tilts_binned_together_are_the_tilts_binned_one_by_one() {
        let bytes =
            include_bytes!("../../wxdata/tests/data/corpus/denver-hail-2017-first-records.ar2");
        let scan = std::sync::Arc::new(super::level2::decode_volume(bytes.to_vec()).unwrap());
        assert_tilts_agree(&scan, super::Moment::Reflectivity);
    }

    #[test]
    fn live_marker_admission_preserves_late_inventory_fills_and_does_not_renew_old_animation() {
        use super::*;
        let mut view = MapView::new(
            Some("KTLX".into()),
            crate::render::mercator::Camera::at_lonlat(-97.0, 35.0, 8.0),
        );
        view.live_scan.reset(Some("KTLX".into()));
        let clock = Utc::now();
        let stamp = Instant::now();
        view.observe_live_progress(marker_progress(1, 1, 1000), clock, stamp);
        view.observe_live_progress(marker_progress(1, 3, 1000), clock, stamp);
        assert_eq!(view.live_scan.unobserved_chunks(), vec![2]);
        view.observe_live_progress(marker_progress(2, 1, 1000), clock, stamp);
        let marker = view.live_progress;
        let newer = stamp + std::time::Duration::from_secs(20);
        view.observe_live_progress(
            marker_progress(1, 2, 1000),
            clock + chrono::Duration::seconds(20),
            newer,
        );
        assert_eq!(
            view.live_scan.acquisition_inventory().unwrap().cuts[0].received_chunks,
            3
        );
        assert_eq!(
            view.live_progress, marker,
            "late cut fills inventory without rewinding marker"
        );
        assert_eq!(view.live_progress_at, Some(stamp));
        view.observe_live_progress(
            marker_progress(2, 1, 1000),
            clock + chrono::Duration::seconds(20),
            newer,
        );
        assert_eq!(
            view.live_progress_at,
            Some(stamp),
            "duplicate metadata is not new motion"
        );
        let inventory = view.live_scan.acquisition_inventory();
        let received = view.live_scan.last_received;
        for invalid in [
            marker_progress(3, 1, 0),
            wxdata::live::ScanProgress {
                total_elevations: 65,
                ..marker_progress(3, 1, 1000)
            },
            wxdata::live::ScanProgress {
                elevation_angle_deg: f64::NAN,
                ..marker_progress(3, 1, 1000)
            },
            wxdata::live::ScanProgress {
                azimuth_end_deg: f64::INFINITY,
                ..marker_progress(3, 1, 1000)
            },
        ] {
            view.observe_live_progress(invalid, clock + chrono::Duration::seconds(30), newer);
            assert_eq!(view.live_progress, marker);
            assert_eq!(view.live_progress_at, Some(stamp));
            assert_eq!(view.live_scan.acquisition_inventory(), inventory);
            assert_eq!(view.live_scan.last_received, received);
        }
        let next = marker_progress(1, 1, 2000);
        view.observe_live_progress(next, clock + chrono::Duration::seconds(40), newer);
        assert_eq!(view.live_progress, Some(next));
        assert_eq!(view.live_progress_at, Some(newer));
        assert_eq!(view.live_scan.progression(clock).unwrap().observed_cuts, 1);
    }

    #[test]
    fn live_marker_follows_admitted_vcp_changes_and_supplemental_cut_resets() {
        use super::*;
        let mut view = MapView::new(
            Some("KTLX".into()),
            crate::render::mercator::Camera::at_lonlat(-97.0, 35.0, 8.0),
        );
        view.live_scan.reset(Some("KTLX".into()));
        let clock = Utc::now();
        let stamp = Instant::now();
        let later = stamp + std::time::Duration::from_secs(10);
        view.observe_live_progress(marker_progress(1, 3, 1000), clock, stamp);
        let sails = wxdata::live::ScanProgress {
            cut_kind: wxdata::live::CutKind::Sails,
            ..marker_progress(1, 1, 1000)
        };
        view.observe_live_progress(sails, clock, later);
        assert_eq!(view.live_progress, Some(sails));
        assert_eq!(view.live_progress_at, Some(later));
        let changed_vcp = wxdata::live::ScanProgress {
            vcp_number: Some(35),
            ..marker_progress(1, 1, 1000)
        };
        view.observe_live_progress(changed_vcp, clock, stamp);
        assert_eq!(view.live_progress, Some(changed_vcp));
        assert_eq!(
            view.live_scan.progression(clock).unwrap().vcp_number,
            Some(35)
        );
        assert_eq!(view.live_scan.progression(clock).unwrap().observed_cuts, 1);
    }

    #[test]
    fn each_smooth_representation_resamples_its_own_moment() {
        use super::Map3dRepresentation as R;
        use wxdata::level2::Moment as M;
        assert_eq!(R::ObservedSweeps.smooth_moment(), None);
        assert_eq!(
            R::SmoothZdr.smooth_moment(),
            Some((M::DifferentialReflectivity, false))
        );
        assert_eq!(
            R::SmoothKdp.smooth_moment(),
            Some((M::SpecificDifferentialPhase, false))
        );
        assert_eq!(
            R::SmoothDebris.smooth_moment(),
            Some((M::CorrelationCoefficient, true))
        );
        assert_eq!(
            R::SmoothVelocity.smooth_moment(),
            Some((M::Velocity, false))
        );
        // Every representation has a ceiling slot.
        assert!((R::SmoothVelocity as usize) < super::Map3dState::default().ceilings.len());
        // The two new floors sit inside their moment's value range, so the slider can reach them.
        let s = super::Map3dState::default();
        let (lo, hi) = M::DifferentialReflectivity.value_range();
        assert!((lo..hi).contains(&s.zdr_floor_db));
        let (lo, hi) = M::SpecificDifferentialPhase.value_range();
        assert!((lo..hi).contains(&s.kdp_floor_deg_km));
    }

    #[test]
    fn a_sweep_maps_to_its_angle_not_its_position_in_the_vcp() {
        let elev = [0.5, 0.9, 1.3, 1.8, 2.4];
        assert_eq!(super::tilt_index_for_angle(&elev, 1.8), Some(3));
        // A SAILS cut is sweep 4 of VCP 12, but it is the 0.5° tilt again.
        assert_eq!(super::tilt_index_for_angle(&elev, 0.48), Some(0));
        assert_eq!(super::tilt_index_for_angle(&elev, 6.0), None);
        assert_eq!(super::tilt_index_for_angle(&[], 0.5), None);
    }

    #[test]
    fn the_observed_summary_spans_every_tilt_in_any_order() {
        use chrono::TimeZone;
        let at = |s| chrono::Utc.timestamp_opt(1_369_080_000 + s, 0).single();
        let layer = |elev: f32, start: i64, end: i64| wxdata::level2::ObservedLayer {
            elevation_deg: elev,
            radial_count: 720,
            gate_count: 1832,
            coverage_gates: 0,
            max_value: None,
            scan_start: at(start),
            scan_end: at(end),
        };
        assert_eq!(super::observed_summary(&[]), None);
        let sum = super::observed_summary(&[
            layer(1.3, 40, 60),
            layer(0.5, 0, 20),
            layer(19.5, 240, 250),
        ])
        .unwrap();
        assert_eq!(sum.tilts, 3);
        assert_eq!((sum.lowest_deg, sum.highest_deg), (0.5, 19.5));
        assert_eq!(sum.span, at(0).zip(at(250)));
    }

    #[test]
    fn both_platform_default_qualities_are_named_presets() {
        let steps = super::Map3dState::default().quality_steps;
        assert!(super::quality_label(steps).is_some(), "{steps}");
        assert_eq!(super::quality_label(64), Some("Low"));
        assert_eq!(super::quality_label(100), None);
    }

    /// Entering 3D has to pitch the camera, or the pane renders as an ordinary flat map with the
    /// extra cost of the 3D path and simply reads as the toggle not working; leaving it has to
    /// put the camera back flat and north-up. Both controls that reach this (the 3D options panel
    /// and `PaletteAction::ToggleMap3d`) go through it, which is the whole point of it existing.
    #[test]
    fn entering_3d_pitches_the_camera_and_leaving_it_flattens_and_faces_north() {
        let mut v = super::MapView::new(
            None,
            crate::render::mercator::Camera::at_lonlat(0.0, 0.0, 6.0),
        );
        assert!(!v.map_3d.enabled);

        v.set_map_3d(true);
        assert!(v.map_3d.enabled);
        assert!(v.camera.pitch > 0.0, "3D must pitch the camera over");

        v.camera.bearing = 42.0;
        v.set_map_3d(false);
        assert!(!v.map_3d.enabled);
        assert_eq!(v.camera.pitch, 0.0);
        assert_eq!(v.camera.bearing, 0.0, "2D is north-up");
    }

    /// Re-selecting the mode a pane is already in must not touch the camera — someone who pitched
    /// or rotated by hand and then clicked "3D map" again should keep the angle they set.
    #[test]
    fn re_selecting_the_current_3d_mode_leaves_a_hand_set_camera_alone() {
        let mut v = super::MapView::new(
            None,
            crate::render::mercator::Camera::at_lonlat(0.0, 0.0, 6.0),
        );
        v.set_map_3d(true);
        v.camera.pitch = 12.5;
        v.camera.bearing = 33.0;
        v.set_map_3d(true);
        assert_eq!(v.camera.pitch, 12.5);
        assert_eq!(v.camera.bearing, 33.0);
    }

    #[test]
    fn a_growing_live_volume_keeps_its_binned_tilts() {
        use super::tilts_only_grew;
        // The ordinary case: a chunk lands and appends the next sweep. Every index that already
        // has a binned sweep still means the same elevation, so the cache survives.
        assert!(tilts_only_grew(&[0.5, 0.5, 0.9], &[0.5, 0.5, 0.9, 1.3]));
        // Nothing new yet is still "only grew".
        assert!(tilts_only_grew(&[0.5, 0.9], &[0.5, 0.9]));
        // A fresh volume from an empty list.
        assert!(tilts_only_grew(&[], &[0.5]));
        // Recomputed angles wobble slightly; that is not a re-order.
        assert!(tilts_only_grew(&[0.5, 0.9], &[0.52, 0.88, 1.3]));
        // A VCP change re-orders the prefix — index 1 now means a different tilt, so every binned
        // sweep at an index is suspect and the cache has to go.
        assert!(!tilts_only_grew(&[0.5, 0.9, 1.3], &[0.5, 1.3, 0.9]));
        // Tilts disappearing is not growth either.
        assert!(!tilts_only_grew(&[0.5, 0.9, 1.3], &[0.5, 0.9]));
    }

    #[test]
    fn first_streamed_volume_is_partial_from_its_first_chunk() {
        let now = Utc::now();
        let scan = scan_at(&[0.5]);
        let live = Volume::from_live(scan.clone(), "live".into(), now);
        let archived = Volume::new(scan, "archive".into(), now);
        assert!(live.is_live_partial());
        assert!(!archived.is_live_partial());
    }

    #[test]
    fn accepted_receipt_changes_only_with_an_accepted_decoded_revision() {
        let (mut receiver, first) = crate::live_scan::acquisition_fixture("KTLX");
        let now = Utc::now();
        let mut volume =
            Volume::from_live_captured(scan_at(&[0.5]), "first".into(), now, Some(first.clone()));
        assert_eq!(volume.acquisition_for(Some("KTLX")), Some(&first));
        let revision = volume.revision();
        volume.apply_live_captured(scan_at(&[]), "metadata-only".into(), now, &[], None);
        assert_eq!(volume.revision(), revision);
        assert_eq!(volume.name, "first");
        assert_eq!(volume.acquisition_for(Some("KTLX")), Some(&first));
        let second = receiver
            .capture_acquisition(
                wxdata::live::RadialCoverage {
                    progress: receiver.progress.unwrap(),
                    source_passes: None,
                    source_sequences: None,
                    source_attribution: None,
                    source_scope: None,
                    radials: vec![(3, 0)],
                },
                now,
            )
            .unwrap();
        volume.apply_live_captured(
            scan_at(&[0.5]),
            "first".into(),
            now,
            &[0.5],
            Some(second.clone()),
        );
        assert_eq!(volume.revision(), revision + 1);
        assert_eq!(volume.acquisition_for(Some("KTLX")), Some(&second));
        assert!(first.inventory().cuts[0].internal_unobserved_spans.len() == 1);
        assert!(second.inventory().cuts[0]
            .internal_unobserved_spans
            .is_empty());
        assert_eq!(volume.acquisition_for(Some("KPAH")), None);
        // A public scan replacement cannot accidentally inherit an earlier receipt.
        volume.scan = scan_at(&[0.5]);
        assert_eq!(volume.acquisition_for(Some("KTLX")), None);
        volume.apply_live_captured(scan_at(&[0.5]), "first".into(), now, &[0.5], Some(second));
        volume.apply_live_captured(scan_at(&[0.5]), "complete".into(), now, &[0.5], None);
        assert_eq!(volume.acquisition_for(Some("KTLX")), None);
        assert_eq!(
            Volume::new(scan_at(&[0.5]), "archive".into(), now).acquisition_for(Some("KTLX")),
            None
        );
    }

    /// The region of interest is part of the observed upload's identity: setting, moving or
    /// clearing it rebuilds the clipped gates (ROADMAP_PARITY M3.6).
    #[test]
    fn a_region_is_part_of_the_observed_upload_identity() {
        use level2::temporal::TemporalPolicy as P;
        let mut view = MapView::new(Some("KTLX".into()), Camera::at_lonlat(-97.0, 35.0, 8.0));
        view.volume = Some(Volume::from_live_captured(
            scan_at(&[0.5]),
            "source".into(),
            Utc::now(),
            None,
        ));
        let key = || {
            ObservedKey::new(
                &view,
                Moment::Reflectivity,
                P::Continuous,
                0,
                false,
                [0; 12 + MAX_HIGHLIGHTED_LAYERS],
            )
            .unwrap()
        };
        let roi = crate::loop3d::Roi {
            center_km: [50.0, 0.0],
            half_km: 10.0,
        };
        let moved = crate::loop3d::Roi {
            center_km: [51.0, 0.0],
            ..roi
        };
        assert_eq!(key(), key().with_roi(None));
        assert_ne!(key(), key().with_roi(Some(roi.key())));
        assert_ne!(
            key().with_roi(Some(roi.key())),
            key().with_roi(Some(moved.key()))
        );
        assert_eq!(
            key().with_roi(Some(roi.key())),
            key().with_roi(Some(roi.key()))
        );
    }

    #[test]
    fn observed_key_owns_the_receipt_of_its_upload_without_pinning_scan_buffers() {
        use level2::temporal::TemporalPolicy as P;
        let (_, receipt) = crate::live_scan::acquisition_fixture("KTLX");
        let scan = scan_at(&[0.5]);
        let weak = Arc::downgrade(&scan);
        let mut view = MapView::new(Some("KTLX".into()), Camera::at_lonlat(-97.0, 35.0, 8.0));
        view.volume = Some(Volume::from_live_captured(
            scan.clone(),
            "source".into(),
            Utc::now(),
            Some(receipt.clone()),
        ));
        let key = ObservedKey::new(
            &view,
            Moment::Reflectivity,
            P::Continuous,
            0,
            false,
            [0; 12 + MAX_HIGHLIGHTED_LAYERS],
        )
        .unwrap();
        assert_eq!(key.acquisition(), Some(&receipt));
        assert!(key.matches_source(&view, Moment::Reflectivity, P::Continuous));
        // Same accepted numerical identity but unavailable evidence must not borrow the old receipt.
        view.volume.as_mut().unwrap().acquisition = None;
        assert!(!key.matches_source(&view, Moment::Reflectivity, P::Continuous));
        drop(view);
        drop(scan);
        assert!(weak.upgrade().is_none());
        assert_eq!(key.acquisition(), Some(&receipt));
    }

    use super::*;
    use crate::render::mercator::Camera;

    use nexrad_model::data::{
        MomentData, PulseWidth, Radial, RadialStatus, Sweep, VolumeCoveragePattern,
    };

    /// A scan with one radial per given elevation, carrying reflectivity only.
    fn scan_at(elevations: &[f32]) -> Arc<Scan> {
        scan_at_times(&elevations.iter().map(|&e| (e, 0)).collect::<Vec<_>>())
    }

    fn scan_at_times(elevations: &[(f32, i64)]) -> Arc<Scan> {
        let sweeps: Vec<Sweep> = elevations
            .iter()
            .map(|(e, timestamp)| {
                let data = MomentData::from_fixed_point(1, 2125, 250, 8, 2.0, 66.0, vec![106u8]);
                let radial = Radial::new(
                    *timestamp,
                    0,
                    0.0,
                    0.5,
                    RadialStatus::ScanStart,
                    1,
                    *e,
                    Some(data),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                );
                Sweep::new(1, vec![radial])
            })
            .collect();
        let vcp = VolumeCoveragePattern::new(
            212,
            0,
            0.5,
            PulseWidth::Short,
            false,
            0,
            false,
            0,
            false,
            false,
            0,
            false,
            false,
            Vec::new(),
        );
        let site = nexrad_model::meta::Site::new(*b"KTLX", 35.33, -97.28, 380, 0);
        Arc::new(Scan::with_site(site, vcp, sweeps))
    }

    #[test]
    fn observed_keys_follow_actual_sources_revisions_and_policy_without_camera_rebuilds() {
        use level2::temporal::TemporalPolicy as P;
        let clock = DateTime::from_timestamp_millis(1_700_000_000_000).unwrap();
        let mut view = MapView::new(Some("KTLX".into()), Camera::at_lonlat(-97.0, 35.0, 8.0));
        view.volume = Some(Volume::from_live(
            scan_at(&[0.5]),
            "same-name".into(),
            clock,
        ));
        let key_for = |v: &MapView, p| {
            ObservedKey::new(
                v,
                Moment::Reflectivity,
                p,
                0,
                false,
                [0; 12 + MAX_HIGHLIGHTED_LAYERS],
            )
            .unwrap()
        };
        let key = key_for(&view, P::Continuous);
        assert!(key.matches_source(&view, Moment::Reflectivity, P::Continuous));
        view.camera.pitch = 45.0;
        view.camera.bearing = 75.0;
        view.live_scan_revision = 999;
        assert_eq!(
            key,
            key_for(&view, P::Continuous),
            "pane counter and camera are not data identity"
        );
        assert_ne!(key, key_for(&view, P::StrictCurrent));
        assert!(!key.matches_source(&view, Moment::Reflectivity, P::StrictCurrent));
        assert!(!key.matches_source(&view, Moment::Velocity, P::Continuous));
        assert_ne!(
            Some(key.clone()),
            ObservedKey::new(
                &view,
                Moment::Reflectivity,
                P::Continuous,
                1,
                false,
                [0; 12 + MAX_HIGHLIGHTED_LAYERS]
            )
        );
        assert_ne!(
            Some(key.clone()),
            ObservedKey::new(
                &view,
                Moment::Reflectivity,
                P::Continuous,
                0,
                true,
                [0; 12 + MAX_HIGHLIGHTED_LAYERS]
            )
        );
        let mut controls = [0; 12 + MAX_HIGHLIGHTED_LAYERS];
        controls[7] = 0.5f32.to_bits();
        assert_ne!(
            Some(key.clone()),
            ObservedKey::new(
                &view,
                Moment::Reflectivity,
                P::Continuous,
                0,
                false,
                controls
            )
        );
        let scan = Arc::clone(&view.volume.as_ref().unwrap().scan);
        view.volume
            .as_mut()
            .unwrap()
            .apply_live(scan, "same-name".into(), clock, &[0.5]);
        assert_eq!(view.volume.as_ref().unwrap().elevations.len(), 1);
        assert!(
            !key.matches_source(&view, Moment::Reflectivity, P::Continuous),
            "revision changes even if scan allocation and tilt count agree"
        );
        let updated = key_for(&view, P::Continuous);
        view.volume = Some(Volume::from_live(
            scan_at(&[0.5]),
            "same-name".into(),
            clock,
        ));
        view.volume.as_mut().unwrap().apply_live(
            scan_at(&[0.5]),
            "same-name".into(),
            clock,
            &[0.5],
        );
        assert_eq!(updated.revision, view.volume.as_ref().unwrap().revision());
        assert!(
            !updated.matches_source(&view, Moment::Reflectivity, P::Continuous),
            "equal revision/name/tilts in an independent decoded scan"
        );
        let independent = key_for(&view, P::Continuous);
        view.site = Some("KPAH".into());
        assert!(!independent.matches_source(&view, Moment::Reflectivity, P::Continuous));
        view.volume = None;
        assert!(ObservedKey::new(
            &view,
            Moment::Reflectivity,
            P::Continuous,
            0,
            false,
            controls
        )
        .is_none());
    }

    /// A SAILS volume's earlier visit to the lowest tilt, stepped back into, is what the pane
    /// draws and the time it shows (1010.md V6). Column maximum stays on the newest.
    #[test]
    fn an_earlier_sails_visit_is_drawn_and_timed_when_stepped_into() {
        let _serial = BINNING.lock().unwrap_or_else(|e| e.into_inner());
        let start = DateTime::from_timestamp_millis(1_000).unwrap();
        let mut v = MapView::new(None, Camera::at_lonlat(-97.0, 35.0, 8.0));
        v.volume = Some(Volume::new(
            scan_at_times(&[(0.5, 2_000), (1.5, 30_000), (0.5, 150_000)]),
            "a".into(),
            start,
        ));
        v.timeline.frames = vec![wxdata::level2::Identifier::new("a".to_string())];
        v.timeline.playhead = 0;
        v.timeline.following = false;
        let vol = v.volume.as_ref().unwrap();
        assert_eq!(vol.visits(Moment::Reflectivity, 0).len(), 2);
        assert!(
            vol.visits(Moment::Reflectivity, 1).is_empty(),
            "one visit is no list"
        );
        let drawn_time = |v: &mut MapView, visit| {
            v.volume
                .as_mut()
                .unwrap()
                .binned_visit(Moment::Reflectivity, 0, false, visit)
                .unwrap()
                .bin_time_ms
                .iter()
                .copied()
                .max()
        };
        assert_eq!(
            v.displayed_radar_time().unwrap().timestamp_millis(),
            150_000
        );
        let shown = v.shown_visit();
        assert_eq!(drawn_time(&mut v, shown), Some(150_000));

        v.timeline.visits = 2;
        v.timeline.step(-1);
        assert_eq!(v.shown_visit(), Some(0));
        assert_eq!(v.displayed_radar_time().unwrap().timestamp_millis(), 2_000);
        let shown = v.shown_visit();
        assert_eq!(drawn_time(&mut v, shown), Some(2_000));

        v.column_max = true;
        assert_eq!(
            v.shown_visit(),
            None,
            "column maximum reads the newest visit"
        );
    }

    #[test]
    fn a_pane_back_from_the_archive_takes_the_last_whole_volume() {
        let now = Utc::now();
        let whole = now - chrono::Duration::minutes(9);
        let mut v = MapView::new(Some("KTLX".into()), Camera::at_lonlat(-97.0, 35.0, 8.0));
        let scan = scan_at_times(&[(0.5, 1_000)]);
        assert!(v.accept_live("20260520-190900-004-I", now));
        v.volume = Some(Volume::new(scan, "20260520-190900-004-I".into(), now));
        assert!(!v.accept_live("KTLX20260520_190000_V06", whole), "older");
        // Off to an archived scan and back: the map is empty.
        v.volume = None;
        assert!(v.accept_live("KTLX20260520_190000_V06", whole));
        assert!(v.accept_live("20260520-190900-004-I", now), "then on");
    }

    #[test]
    fn displayed_time_follows_tilt_and_live_rescans_instead_of_volume_start() {
        let _serial = BINNING.lock().unwrap_or_else(|e| e.into_inner());
        let start = DateTime::from_timestamp_millis(1_000).unwrap();
        let mut v = MapView::new(None, Camera::at_lonlat(-97.0, 35.0, 8.0));
        v.volume = Some(Volume::new(
            scan_at_times(&[(0.5, 2_000), (1.5, 3_000)]),
            "a".into(),
            start,
        ));
        assert_eq!(v.displayed_radar_time().unwrap().timestamp_millis(), 2_000);
        assert_eq!(
            v.volume
                .as_mut()
                .unwrap()
                .binned(Moment::Reflectivity, 0, false)
                .unwrap()
                .bin_time_ms
                .iter()
                .copied()
                .max(),
            Some(2_000)
        );
        v.tilt = 1;
        assert_eq!(v.displayed_radar_time().unwrap().timestamp_millis(), 3_000);
        v.volume.as_mut().unwrap().apply_live(
            scan_at_times(&[(0.5, 2_000), (0.5, 4_000), (1.5, 3_000)]),
            "a".into(),
            start,
            &[0.5],
        );
        assert_eq!(v.displayed_radar_time().unwrap().timestamp_millis(), 3_000);
        v.tilt = 0;
        assert_eq!(v.displayed_radar_time().unwrap().timestamp_millis(), 4_000);
        assert_eq!(
            v.volume
                .as_mut()
                .unwrap()
                .binned(Moment::Reflectivity, 0, false)
                .unwrap()
                .bin_time_ms
                .iter()
                .copied()
                .max(),
            Some(4_000)
        );
        v.moment = Moment::Velocity;
        assert_eq!(v.displayed_radar_time(), Some(start));
    }

    #[test]
    fn absent_radial_times_use_volume_time_without_claiming_epoch_data() {
        let now = Utc::now();
        let v = Volume::new(scan_at(&[0.5]), "a".into(), now);
        assert_eq!(v.acquisition_time(Moment::Reflectivity, 0), now);
    }

    /// A lap of a loop must not re-bin what it binned last lap. This is the whole wave: before it,
    /// `Volume::new` on every playhead move meant the binned cache started empty every frame.
    /// Held by tests that bin sweeps while one of them counts binning through the process-wide
    /// stats counter, which a test binning at the same time would throw off.
    static BINNING: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn coming_back_to_a_volume_reuses_its_binned_sweeps() {
        let _serial = BINNING.lock().unwrap_or_else(|e| e.into_inner());
        let now = chrono::Utc::now();
        let mut view = MapView::new(
            Some("KTLX".into()),
            crate::render::mercator::Camera::at_lonlat(-97.28, 35.33, 7.0),
        );
        let binned = || {
            wxdata::stats::snapshot()
                .into_iter()
                .find(|(l, _)| *l == "sweeps_binned")
                .unwrap()
                .1
        };

        view.show_volume(scan_at(&[0.5, 1.5]), "a".into(), now);
        let before = binned();
        view.volume
            .as_mut()
            .unwrap()
            .binned(Moment::Reflectivity, 0, false)
            .unwrap();
        assert_eq!(binned() - before, 1, "the first look has to do the work");

        // The playhead moves on, then comes back round.
        view.show_volume(scan_at(&[0.5, 1.5]), "b".into(), now);
        view.volume
            .as_mut()
            .unwrap()
            .binned(Moment::Reflectivity, 0, false)
            .unwrap();
        let after_b = binned();
        view.show_volume(scan_at(&[0.5, 1.5]), "a".into(), now);
        assert_eq!(view.volume.as_ref().unwrap().name, "a");
        view.volume
            .as_mut()
            .unwrap()
            .binned(Moment::Reflectivity, 0, false)
            .unwrap();
        assert_eq!(
            binned(),
            after_b,
            "the second lap re-binned a sweep it already had"
        );

        // A site change is a different piece of sky: nothing kept is worth keeping.
        view.forget_recent();
        view.show_volume(scan_at(&[0.5, 1.5]), "b".into(), now);
        let before = binned();
        view.volume
            .as_mut()
            .unwrap()
            .binned(Moment::Reflectivity, 0, false)
            .unwrap();
        assert_eq!(binned() - before, 1);

        // A volume still being written must never be kept: half its tilts may not have arrived,
        // and showing it again later in place of the complete archive volume loses them.
        view.forget_recent();
        view.show_volume(scan_at(&[0.5, 1.5]), "live".into(), now);
        view.volume
            .as_mut()
            .unwrap()
            .apply_live(scan_at(&[0.5]), "live".into(), now, &[]);
        view.show_volume(scan_at(&[0.5, 1.5]), "next".into(), now);
        view.show_volume(scan_at(&[0.5, 1.5]), "live".into(), now);
        assert_eq!(
            view.volume.as_ref().unwrap().elevations,
            vec![0.5, 1.5],
            "the half-written live volume was kept and shown again"
        );

        // The size of it, both paths measured against each other: ten frames, three laps. The old
        // path called `Volume::new` on every playhead move, so every frame of every lap re-ran
        // `bin_scan_opts`. One test, not two: the counter is process-wide and the test threads
        // share it, so a sibling reading it in parallel would see this one's work.
        let names: Vec<String> = (0..10).map(|i| format!("frame-{i}")).collect();
        let before = binned();
        for _ in 0..3 {
            for name in &names {
                let mut vol = Volume::new(scan_at(&[0.5, 1.5]), name.clone(), now);
                vol.binned(Moment::Reflectivity, 0, false).unwrap();
            }
        }
        assert_eq!(
            binned() - before,
            30,
            "the old path re-bins every frame, every lap"
        );

        let mut view = MapView::new(
            Some("KTLX".into()),
            crate::render::mercator::Camera::at_lonlat(-97.28, 35.33, 7.0),
        );
        let before = binned();
        for _ in 0..3 {
            for name in &names {
                view.show_volume(scan_at(&[0.5, 1.5]), name.clone(), now);
                view.volume
                    .as_mut()
                    .unwrap()
                    .binned(Moment::Reflectivity, 0, false)
                    .unwrap();
            }
        }
        assert_eq!(binned() - before, 10, "one per volume, then two free laps");
    }

    /// A live volume that has only just started has no tilts in it yet. Applying it emptied the
    /// tilt list and made the next bin fail with "tilt 0 out of range".
    #[test]
    fn a_user_product_is_worked_out_on_a_tilt_and_kept() {
        let _serial = BINNING.lock().unwrap_or_else(|e| e.into_inner());
        let mut vol = Volume::new(scan_at(&[0.5, 1.5]), "a".into(), chrono::Utc::now());
        let env = wxdata::udp_volume::Env::default();
        // The fixture's one gate reads 20 dBZ.
        let doubled = wxdata::udp::parse("REF * 2").unwrap();
        let s = vol
            .product_sweep(1, &doubled, Some((0.0, 100.0)), env, 0)
            .unwrap();
        let code = s.data.iter().copied().find(|&c| c >= 2).expect("a value");
        let v = s.value_min + (code - 2) as f32 / 253.0 * (s.value_max - s.value_min);
        assert!((v - 40.0).abs() < 0.5, "20 dBZ doubled is 40, got {v}");
        assert!(vol.products.contains(&(1, 0, 0)), "kept for the next frame");
        // The fixture carries no velocity: nothing to draw, and it says so.
        let vel = wxdata::udp::parse("VEL").unwrap();
        assert!(vol.product_sweep(2, &vel, None, env, 0).is_err());
    }

    #[test]
    fn a_tiltless_live_update_does_not_replace_the_volume_on_screen() {
        let now = chrono::Utc::now();
        let mut vol = Volume::new(scan_at(&[0.5, 1.5]), "a".into(), now);
        assert_eq!(vol.elevations, vec![0.5, 1.5]);
        vol.apply_live(scan_at(&[]), "b".into(), now, &[]);
        assert_eq!(vol.elevations, vec![0.5, 1.5], "kept the tilts it had");
        assert_eq!(vol.name, "a", "and the volume they came from");
        // A real volume still applies.
        vol.apply_live(scan_at(&[0.5]), "c".into(), now, &[]);
        assert_eq!(vol.elevations, vec![0.5]);
        assert_eq!(vol.name, "c");
    }

    /// Phase B5's "follow newest low-level cut" acts on exactly this signal: did the merge that
    /// just landed touch the volume's lowest tilt.
    #[test]
    fn changed_includes_lowest_tilt_matches_the_first_elevation() {
        let vol = Volume::new(scan_at(&[0.5, 1.5, 2.4]), "a".into(), chrono::Utc::now());
        assert!(vol.changed_includes_lowest_tilt(&[0.5]));
        // A SAILS insert reports the same angle every pass; a tiny recomputed wobble must still
        // count as the same tilt.
        assert!(vol.changed_includes_lowest_tilt(&[0.52]));
        assert!(!vol.changed_includes_lowest_tilt(&[1.5, 2.4]));
        assert!(!vol.changed_includes_lowest_tilt(&[]));
    }

    #[test]
    fn following_the_sweep_moves_once_per_sweep_and_by_angle() {
        let progress = |n: usize, angle: f64| wxdata::live::ScanProgress {
            volume_start_ms: None,
            vcp_number: None,
            cut_kind: wxdata::live::CutKind::Standard,
            elevation_number: n,
            total_elevations: 16,
            elevation_angle_deg: angle,
            azimuth_rate_dps: 20.0,
            azimuth_start_deg: 0.0,
            azimuth_end_deg: 60.0,
            chunk_index: 1,
            chunks_in_sweep: 6,
        };
        let mut v = MapView::new(Some("KTLX".into()), Camera::at_lonlat(-97.0, 35.0, 8.0));
        v.volume = Some(Volume::new(
            scan_at(&[0.5, 0.9, 1.3]),
            "a".into(),
            chrono::Utc::now(),
        ));
        v.timeline.following = true;
        v.live_progress = Some(progress(3, 1.3));
        v.follow_sweep();
        assert_eq!(v.tilt, 0, "off unless asked for");
        v.follow_live_sweep = true;
        v.follow_sweep();
        assert_eq!(v.tilt, 2);
        // A tilt picked by hand holds for the rest of that sweep...
        v.tilt = 0;
        v.follow_sweep();
        assert_eq!(v.tilt, 0);
        // ...and the next sweep, a SAILS 0.5° cut (sweep 4), is found by its angle.
        v.tilt = 2;
        v.live_progress = Some(progress(4, 0.48));
        v.follow_sweep();
        assert_eq!(v.tilt, 0);
        // A sweep whose angle has not landed in the volume yet waits rather than guessing.
        v.live_progress = Some(progress(5, 1.8));
        v.follow_sweep();
        assert_eq!((v.tilt, v.followed_sweep), (0, Some(4)));
        // Scrubbed back into the archive: the stream no longer drives the tilt.
        v.timeline.following = false;
        v.live_progress = Some(progress(6, 0.9));
        v.follow_sweep();
        assert_eq!(v.tilt, 0);
    }

    #[test]
    fn changed_includes_lowest_tilt_is_false_on_an_empty_volume() {
        let vol = Volume::new(scan_at(&[]), "a".into(), chrono::Utc::now());
        assert!(!vol.changed_includes_lowest_tilt(&[0.5]));
    }

    /// Early in a live volume only reflectivity has arrived; the dual-pol rows must not blink out
    /// of the sidebar and come back once a scan.
    #[test]
    fn moment_availability_is_remembered_across_volumes() {
        let mut v = MapView::new(Some("KTLX".into()), Camera::at_lonlat(-97.0, 35.0, 8.0));
        // Nothing loaded yet: assume the radar sends everything rather than hiding rows.
        assert_eq!(v.moments(), [true; Moment::ALL.len()]);
        v.volume = Some(Volume::new(scan_at(&[0.5]), "a".into(), chrono::Utc::now()));
        v.clamp_moment();
        let refl_only = v.moments();
        assert!(refl_only[Moment::Reflectivity.index()]);
        assert!(!refl_only[Moment::Velocity.index()], "REF-only volume");
        // A later volume carrying velocity adds to the union and never subtracts from it.
        v.moments_seen[Moment::Velocity.index()] = true;
        v.volume = Some(Volume::new(scan_at(&[0.5]), "b".into(), chrono::Utc::now()));
        v.clamp_moment();
        assert!(v.moments()[Moment::Velocity.index()], "still velocity");
        // The union is for the UI rows; the volume keeps its own list so the renderer can fall
        // back instead of drawing nothing for a frame that lacks the selected product.
        assert!(!v.volume.as_ref().unwrap().moments[Moment::Velocity.index()]);
    }

    #[test]
    fn storm_motion_uv_is_velocity_only_and_directional() {
        let mut v = MapView::new(None, Camera::at_lonlat(-97.0, 35.0, 8.0));
        v.moment = Moment::Velocity;
        // Off by default.
        assert_eq!(v.storm_motion_uv(), None);
        // Due east (090°) at ~19.4 kt = 10 m/s: east component ~10, north ~0.
        v.srv = true;
        v.storm_dir_deg = 90.0;
        v.storm_speed_kt = 19.438_44;
        let (e, n) = v.storm_motion_uv().unwrap();
        assert!((e - 10.0).abs() < 0.05, "east {e}");
        assert!(n.abs() < 0.05, "north {n}");
        // SRV never applies to non-velocity moments.
        v.moment = Moment::Reflectivity;
        assert_eq!(v.storm_motion_uv(), None);
    }
}

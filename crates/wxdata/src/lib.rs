//! Weather radar data acquisition and domain model for HookEcho.

pub mod afd;
pub mod airnow;
pub mod alert_latency;
pub mod alerts;
pub mod archive_inventory;
pub mod archive_mds;
pub mod archive_warnings;
pub mod atcf;
pub mod attenuation;
pub mod aviation;
pub mod azshear;
pub mod banding;
pub mod beam_geometry;
pub mod cappi;
pub mod cellscore;
pub mod celltrack;
pub mod census;
pub mod cfradial;
pub mod cfradial_read;
pub mod clock;
pub mod columns;
pub mod confirm;
pub mod continuation;
pub mod contour;
pub mod cvd;
pub mod dat;
pub mod dealias;
pub mod debris_class;
pub mod derived;
pub mod detbaseline;
pub mod detection_lineage;
pub mod detverify;
pub mod doppler_wind;
pub mod dorade;
pub mod dotcams;
pub mod dualpol;
pub mod dualprf;
pub mod dwd;
pub mod eccc;
pub mod efield;
pub mod ensemble;
pub mod ensemble_sounding;
pub mod ero;
pub mod evidence;
pub mod extrema;
pub mod footprint;
pub mod feature_track;
pub mod field;
pub mod firewx;
pub mod flood_fim;
pub mod forecast;
pub mod fronts;
pub mod gamic;
pub mod geocode;
pub mod geotiff;
pub mod gis;
pub mod glm;
pub mod global;
pub mod goes_abi;
pub mod goes_rgb;
pub mod grib_split;
pub mod gribcache;
pub mod grid;
pub mod grid_winds;
pub mod gridverify;
pub mod hrrr;
pub mod isosurface;
pub mod jtwc;
pub mod kdp;
pub mod kml;
pub mod level2;
pub mod level3;
pub mod level3_file;
pub mod live;
pub mod live_beam;
pub mod live_block;
pub mod live_pass;
pub mod live_sequence;
pub mod llsd_analyst;
pub mod low_passes;
pub mod low_scan;
pub mod lsr;
pub mod metar;
pub mod meteoalarm;
pub mod model;
pub mod model_inventory;
pub mod mosaic;
pub mod mping;
pub mod mrms;
/// One storm seen by several radars, as one volume (ROADMAP_NEW R1).
pub mod multiradar;
pub mod ncread;
pub mod ndbc;
pub mod ndfd;
pub mod near_flow;
pub mod near_storm;
pub mod net;
pub mod netcdf;
pub mod nohrsc;
pub mod nwws;
pub mod objcache;
pub mod obs;
pub mod odim;
pub mod openmeteo;
pub mod opera;
pub mod outages;
pub mod overlay;
pub mod placefile;
pub mod platform;
pub mod point_cut;
pub mod polar_build;
pub mod probsevere;
pub mod profiler;
pub mod projection;
pub mod provider_topology;
pub mod radar_file;
pub mod radar_status;
pub mod rainbow;
pub mod rainrate;
pub mod raob;
pub mod recon;
pub mod regions;
pub mod regionstats;
pub mod relay_wire;
pub mod rhi;
pub mod river;
pub mod rotation;
pub mod rotation_columns;
pub mod rotation_objects;
pub mod rotation_tracks;
pub mod route;
pub mod rtma;
pub mod run_inventory;
pub mod scan_age;
pub mod scoretrack;
pub mod severe;
pub mod shapefile;
pub mod sigmet;
pub mod size_sorting;
pub mod sounding;
pub mod source_lineage;
pub mod spc;
pub mod spoken;
pub mod spotters;
pub mod stations;
pub mod stats;
pub mod storm_evidence;
pub mod storm_history;
pub mod storm_mode;
pub mod suitability;
pub mod synoptic;
pub mod tar;
pub mod task;
pub mod tds;
pub mod tdwr;
pub mod terrain;
pub mod tfr;
pub mod time_align;
pub mod torclimo;
pub mod tornado_fusion;
pub mod tornado_id;
pub mod towers;
pub mod tropical;
pub mod tz;
pub mod udp;
pub mod udp_column;
pub mod udp_file;
pub mod udp_volume;
pub mod uf;
pub mod ugc;
pub mod verify;
pub mod volume3d;
pub mod vtec;
/// Off-main-thread Level 2 decode in the browser.
#[cfg(target_arch = "wasm32")]
pub mod wasm_worker;
pub mod webcams;
pub mod wfigs;
pub mod wind_turbines;
pub mod wssi;
pub mod xsection;
pub mod zip;

/// Radar site registry (id, city, state, lat/lon, elevation).
///
/// Wraps `nexrad-model`'s WSR-88D registry so the app has one dependency surface for site data,
/// and folds in the TDWR, DWD and OPERA tables — everything that resolves a site id gets terminal,
/// German and European radars for free, instead of each call site remembering how many networks
/// there are.
pub mod sites {
    pub use nexrad_model::meta::registry::{nearest_site, sites, SiteEntry};

    /// Which feed a site id belongs to.
    ///
    /// The fourth network is where a chain of `is_x` booleans stops paying: every call site that
    /// wanted "not this one, not that one either" had to be edited again, and one of them was
    /// always missed. One `match` per question instead, and adding a network makes the compiler
    /// list the questions.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Network {
        /// WSR-88D — the US network, and the only one with a Level 2 stream and a volume archive.
        Nexrad,
        /// Terminal Doppler Weather Radar, synthesized from Level 3 tilt products.
        Tdwr,
        /// Germany's network, assembled from `opendata.dwd.de` ODIM files.
        Dwd,
        /// Europe's, from EUMETNET's OpenRadarData bucket.
        Opera,
        /// A radar known only from files the user opened ([`register_local`]). Nothing to poll,
        /// list or stream: its timeline is exactly the files that were opened.
        Local,
    }

    /// The network `id` belongs to. An id no table knows reads as [`Network::Nexrad`], which is
    /// what every path assumed before there was more than one network.
    pub fn network(id: &str) -> Network {
        if is_local(id) {
            Network::Local
        } else if crate::tdwr::is_tdwr(id) {
            Network::Tdwr
        } else if crate::dwd::is_dwd(id) {
            Network::Dwd
        } else if crate::opera::is_opera(id) {
            Network::Opera
        } else {
            Network::Nexrad
        }
    }

    /// The site with this id, from any network (case-insensitive).
    pub fn site_by_id(id: &str) -> Option<&'static SiteEntry> {
        local_by_id(id)
            .or_else(|| nexrad_model::meta::registry::site_by_id(id))
            .or_else(|| crate::tdwr::site_by_id(id))
            .or_else(|| crate::dwd::site_by_id(id))
            .or_else(|| crate::opera::site_by_id(id))
    }

    /// Whether `id` is a WSR-88D — the only network with a Level 2 stream, a volume archive and
    /// Level 3 algorithm products. Every other network's volumes are assembled from ODIM files or
    /// synthesized from Level 3 tilts, so every archive/stream/algorithm path asks this instead of
    /// assuming the site it was handed is a NEXRAD.
    pub fn is_nexrad(id: &str) -> bool {
        network(id) == Network::Nexrad
    }

    /// Radars registered from opened files. Leaked on purpose: every lookup in the app hands out
    /// `&'static SiteEntry`, and one entry per distinct radar ever opened in a session is bytes.
    static LOCAL: std::sync::Mutex<Vec<&'static SiteEntry>> = std::sync::Mutex::new(Vec::new());

    fn local() -> std::sync::MutexGuard<'static, Vec<&'static SiteEntry>> {
        LOCAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn local_by_id(id: &str) -> Option<&'static SiteEntry> {
        local()
            .iter()
            .copied()
            .find(|s| s.id.eq_ignore_ascii_case(id))
    }

    /// Whether `id` names a radar registered from an opened file.
    pub fn is_local(id: &str) -> bool {
        local_by_id(id).is_some()
    }

    /// The suffix that marks a file-backed radar's id, so `KTLX` opened from a file is never
    /// mistaken for the live `KTLX` (whose archive and stream would then be fetched over it).
    pub const LOCAL_SUFFIX: &str = "-F";

    /// Register a radar seen in an opened file and return its id: `code` plus [`LOCAL_SUFFIX`],
    /// numbered when another radar already holds that code at a different position. The same
    /// code at the same position (to ~100 m) and height is the same radar and returns its id.
    pub fn register_local(
        code: &str,
        name: &str,
        lat: f64,
        lon: f64,
        height_m: f64,
    ) -> &'static str {
        let code: String = code
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect::<String>()
            .to_ascii_uppercase();
        let code = if code.is_empty() {
            "RADR".to_string()
        } else {
            code
        };
        let mut reg = local();
        let near = |s: &SiteEntry| {
            (s.latitude as f64 - lat).abs() < 1e-3
                && (s.longitude as f64 - lon).abs() < 1e-3
                && (s.elevation_meters as f64 - height_m).abs() < 1.0
        };
        let mut n = 1;
        loop {
            let id = if n == 1 {
                format!("{code}{LOCAL_SUFFIX}")
            } else {
                format!("{code}{LOCAL_SUFFIX}{n}")
            };
            match reg.iter().find(|s| s.id == id) {
                Some(s) if near(s) => return s.id,
                Some(_) => n += 1,
                None => {
                    let entry: &'static SiteEntry = Box::leak(Box::new(SiteEntry {
                        id: Box::leak(id.into_boxed_str()),
                        city: Box::leak(name.to_string().into_boxed_str()),
                        state: "file",
                        latitude: lat as f32,
                        longitude: lon as f32,
                        elevation_meters: height_m.round().clamp(-500.0, 9000.0) as i16,
                    }));
                    reg.push(entry);
                    return entry.id;
                }
            }
        }
    }

    /// Every site the app can fetch: WSR-88Ds first, then TDWRs, then DWD, then OPERA.
    pub fn all() -> impl Iterator<Item = &'static SiteEntry> {
        sites()
            .iter()
            .chain(crate::tdwr::SITES)
            .chain(crate::dwd::SITES)
            .chain(crate::opera::SITES)
            .chain(local().clone())
    }
}

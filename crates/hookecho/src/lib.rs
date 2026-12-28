//! HookEcho library crate: the app shell, render pipelines, and platform glue shared by the
//! desktop binary (`main.rs`) and the Android `cdylib` (`android_main`, below).
//!
//! The same `HookEchoApp` drives both; only the launch path differs — desktop builds a windowed
//! `eframe::NativeOptions`, Android hands eframe the `AndroidApp` from the activity glue and points
//! [`paths`] at the app-private data dir.

/// `--headless-alert-latency`: a live watch of how long new NWS alerts take to arrive.
#[cfg(not(target_arch = "wasm32"))]
pub mod alert_latency_watch;
pub mod alert_rollup;
pub mod alert_snapshot;
pub mod app;
pub mod astro;
pub mod audio;
pub mod backtest;
pub mod basemap_style;
pub mod broadcast;
/// Live camera video (desktop only — Android cannot spawn an ffmpeg child).
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub mod cam;
pub mod capture_manifest;
pub mod case;
/// Dead reckoning ahead of the car, for the next radar handoff.
pub mod briefing;
pub mod chase;
pub mod chaselog;
/// Caption, color bar and city labels blitted onto an off-screen render.
#[cfg(not(target_arch = "wasm32"))]
pub mod chrome;
pub mod cloud;
pub mod colormap;
/// Per-pixel beam-height comparison between two chosen radar sites.
pub mod coverage_compare;
#[cfg(not(target_arch = "wasm32"))]
pub mod crash;
pub mod daynight_draw;
/// Capture of every `log::` record into a small buffer, and its opt-in shipping to
/// [`devlog_admin`] — see that module's doc comment for the whole picture.
pub mod devlog;
/// `--devlog-serve`: the standalone admin panel [`devlog`] ships to.
#[cfg(not(target_arch = "wasm32"))]
pub mod devlog_admin;
pub mod dialog;
pub mod digest;
/// Terrain heights (DEM) and the beam-vs-terrain blockage raster.
pub mod elevation;
pub mod ensemble_layer;
pub mod archive_events;
#[cfg(not(target_arch = "wasm32"))]
pub mod offline_case;
pub mod map_pack;
pub mod map_terms;
pub mod events;
/// ROADMAP_NEW B6.11 step 8: the per-site failover decision state machine. Pure logic (no
/// network, no platform dependency), so unlike `relay_provider`/`provider_health` this one builds
/// everywhere, wasm32 included.
pub mod failover_arbiter;
pub mod fielddiff;
/// A short visual crossfade when a field layer's frame changes (M5.4, 1008.md E2).
pub mod field_fade;
pub mod fonts;
pub mod fronts_draw;
pub mod geo;
/// Writing what is on the map out as GeoJSON.
pub mod gis_export;
/// Converting a generic GIS import (`wxdata::gis`) into a renderable overlay feature.
pub mod gis_filter;
pub mod gis_import;
pub mod gps;
/// Off-screen rendering for the CLI verifiers and the server snapshot.
#[cfg(not(target_arch = "wasm32"))]
pub mod headless;
/// `--headless-fusion`: a section through a storm fused from several radars (ROADMAP_NEW R1).
#[cfg(not(target_arch = "wasm32"))]
pub mod headless_fusion;
pub mod hotkeys;
pub mod icon;
pub mod labelplace;
pub mod live_scan;
/// The running app's local HTTP API (ROADMAP_NEW M4); not in a browser, which has no sockets.
#[cfg(not(target_arch = "wasm32"))]
pub mod local_api;
pub mod loop3d;
pub mod loopexport;
pub mod model_browser;
mod model_pane;
pub mod model_presets;
/// MQTT publishing for home automation; native only (no TCP socket in a browser).
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub mod mqtt;
pub mod notify;
#[cfg(not(target_arch = "wasm32"))]
pub mod nwr;
#[cfg(not(target_arch = "wasm32"))]
pub mod object_store;
pub mod open_volume;
pub mod outage_draw;
pub mod overlay_build;
mod pane_links;
pub mod paths;
/// The perf counters' readout — native only, see the module docs.
#[cfg(not(target_arch = "wasm32"))]
pub mod perf;
pub mod platform;
/// External-process placefile plugins — a browser cannot spawn a process.
#[cfg(not(target_arch = "wasm32"))]
pub mod plugins;
pub mod products;
pub mod profiling;
pub mod quality;
/// ROADMAP_NEW B6.11 step 7: run more than one `Level2LiveProvider` for a site concurrently and
/// compare their health, without changing which one is rendered. Native only, like
/// `relay_provider` — see that module's doc comment for why.
#[cfg(not(target_arch = "wasm32"))]
pub mod provider_health;
/// ROADMAP_NEW B6.11 step 11: wires the failover arbiter, dual-feed health monitor, relay provider
/// and TGFTP degraded provider together into one per-site decision (`SiteProviders`). Native only,
/// for the same reason as `relay_provider`/`provider_health` — see this module's own doc comment.
#[cfg(not(target_arch = "wasm32"))]
pub mod radar_provider_manager;
pub mod rain_arrival;
/// ROADMAP_NEW B6.11 step 6: `Level2LiveProvider` for a self-hosted `radar-ingest` relay. Native
/// only — see the module's own doc comment for why.
#[cfg(not(target_arch = "wasm32"))]
pub mod relay_provider;
pub mod render;
pub mod render3d;
/// Where background work goes: a tokio runtime natively, the page's event loop on the web.
pub mod rt;
/// User alert rules: which detections, where, are worth telling the user about.
pub mod rules;
/// Constant-time secret comparison shared by `serve` (desktop only) and `devlog_admin` (also built
/// for Android), so it cannot live inside either.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod secret;
pub mod self_update;
/// The `--serve` HTTP endpoint (desktop only — Android has no headless mode to render from).
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub mod serve;
pub mod settings;
pub mod share;
/// The `--soak` runner (ROADMAP_2 §3.1); native only — it builds its own runtime.
#[cfg(not(target_arch = "wasm32"))]
pub mod soak;
/// Stable upstream-service families shown by ROADMAP_NEW N1 source health.
pub(crate) mod source_health;
/// Tropical model guidance (spaghetti), best tracks and invests on the map.
pub mod spaghetti;
pub mod speech;
pub mod spotlight;
/// Live station markers and their telemetry cards.
pub(crate) mod stage_clock;
pub mod stationlayer;
/// The `--status` report; native only — it builds its own runtime.
#[cfg(not(target_arch = "wasm32"))]
pub mod status;
/// Cache sizes and the buttons that clear them. Most of it needs a filesystem and is native-only;
/// `storage::human` (byte formatting) is plain and shared with the web build's own IndexedDB
/// storage stats in the Storage settings tab.
pub mod storage;
pub mod storm_brief;
mod storm_impact;
#[cfg(test)]
mod storm_impact_eval;
pub mod evidence;
pub mod library;
pub mod storm_scans;
pub mod textview;
/// ROADMAP_NEW B6.11 step 10: `Level2LiveProvider` for NOAA's TGFTP completed-volume mirror, the
/// last-resort degraded fallback when neither progressive path is usable. Cross-platform (needs
/// only `reqwest` and `wxdata::task::sleep_while`, both already cross-platform here) — unlike
/// `relay_provider`/`provider_health`, this one is not native-only.
pub mod tgftp_provider;
pub mod theme;
pub mod tiles;
pub mod timefmt;
pub mod tornado_history;
pub mod tornado_events;
pub mod marker_words;
pub mod tornado_log;
pub mod tornado_projection;
pub mod timeline;
pub mod tray;
pub mod tropical_draw;
/// User-defined products on the GPU (ROADMAP_NEW C1).
pub mod udp_gpu;
#[cfg(test)]
mod radar_precision_tests;
pub mod ui;
pub mod vector_tiles;
pub mod view;
pub mod volume;
/// `--watch`, automated radar output (ROADMAP_NEW M3); desktop only, like `--serve`.
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub mod watch;
pub mod webcache;
pub mod wind_draw;
pub mod wind_gpu;
pub mod wind_streamlines;
pub mod workspace;
pub mod yall;
pub mod zipwrite;

pub use app::HookEchoApp;

/// Ask the device for no more texture than the adapter admits to having.
///
/// egui-wgpu's default device descriptor requests `max_texture_dimension_2d: 8192` unconditionally
/// so a depth buffer can cover a 4k display. On an adapter that reports less — Firefox on Linux
/// hands out a WebGL2 context capped at 2048 — `request_device` refuses the whole descriptor and
/// the app never starts (issue #17). Nothing here needs 8192: the one place the cap matters
/// (`app.rs`, field-grid decimation) reads it back off the created device.
///
/// Applies everywhere rather than on web only, because a desktop GLES fallback fails the same way.
fn cap_texture_limit_to_adapter(options: &mut egui_wgpu::WgpuConfiguration) {
    let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_setup else {
        return;
    };
    let base = std::sync::Arc::clone(&setup.device_descriptor);
    setup.device_descriptor = std::sync::Arc::new(move |adapter| {
        let mut desc = base(adapter);
        let cap = adapter.limits().max_texture_dimension_2d;
        desc.required_limits.max_texture_dimension_2d =
            desc.required_limits.max_texture_dimension_2d.min(cap);
        desc
    });
}

/// The backends for a page the device-lost handler reloaded (`?relaunched`, see
/// `app/construct.rs`): WebGL2 only. A WebGPU device that was lost once is usually lost again on
/// the same browser and GPU. Headless Chromium on SwiftShader loses it at every launch, and the
/// retry then panicked on its first buffer. WebGL2 boots and streams there. The page drops the
/// flag after a minute of healthy running, so the next visit tries WebGPU again. `None` for a
/// normal launch.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn relaunch_backends(search: &str) -> Option<wgpu::Backends> {
    search
        .trim_start_matches('?')
        .split('&')
        .any(|kv| kv.split('=').next() == Some("relaunched"))
        .then_some(wgpu::Backends::GL)
}

/// Is the OS drawing the window frame?
///
/// Normally it isn't: the app is borderless and draws its own controls into the floating chrome
/// (`app::chrome::window_frame`). `--decorated` puts the OS frame back — a safety valve for a
/// window manager where the compositor-side drag or resize misbehaves, not a layout toggle. There
/// is no borderless anything on Android or the web, so there the answer is always yes.
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub fn os_decorated() -> bool {
    static DECORATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DECORATED.get_or_init(|| std::env::args().any(|a| a == "--decorated"))
}

#[cfg(any(target_os = "android", target_arch = "wasm32"))]
pub fn os_decorated() -> bool {
    true
}

/// Launch the windowed desktop app (Windows/Linux/macOS). Called from `main.rs` after it has
/// dispatched any `--headless-*` verifier.
#[cfg(not(any(target_os = "android", target_arch = "wasm32")))]
pub fn run_desktop() -> eframe::Result<()> {
    // Reopen at the size you left it. Read from the settings file this app already writes rather
    // than eframe's `persistence` feature, which would pull a whole key-value store in to remember
    // two floats and a bool.
    let saved = crate::settings::Settings::load().window;
    // `HOOKECHO_PHONE=1` (debug builds): a Galaxy S25+-shaped window drawing the phone chrome. It
    // keeps its own storage under the temp dir, so poking at it never rewrites the settings and
    // window size of the real install.
    let phone = platform::form_factor::emulating_phone();
    // `HOOKECHO_SANDBOX=1` (debug builds): the same isolation for a desktop-shaped window, for
    // looking at a layout without touching the real settings.
    let sandbox = cfg!(debug_assertions) && std::env::var_os("HOOKECHO_SANDBOX").is_some();
    if phone {
        paths::set_base(std::env::temp_dir().join("hookecho-phone-emulation"));
    } else if sandbox {
        paths::set_base(std::env::temp_dir().join("hookecho-sandbox"));
    }
    let size = if phone {
        [411.0, 780.0]
    } else if sandbox {
        [1180.0, 760.0]
    } else {
        saved.map_or([1280.0, 800.0], |w| [w.width, w.height])
    };
    let mut native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(size)
            .with_maximized(!phone && saved.is_some_and(|w| w.maximized))
            // The floating chrome has fixed-width cards; below this they stack on top of the map
            // and each other.
            .with_min_inner_size(if phone {
                [300.0, 400.0]
            } else {
                [800.0, 500.0]
            })
            .with_title("HookEcho")
            .with_decorations(os_decorated())
            // Matches the .desktop file, so Wayland taskbars find the icon.
            .with_app_id("hookecho")
            .with_icon(icon::icon_data()),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    cap_texture_limit_to_adapter(&mut native_options.wgpu_options);
    eframe::run_native(
        "HookEcho",
        native_options,
        Box::new(|cc| Ok(Box::new(HookEchoApp::new(cc)))),
    )
}

/// Decode one Level 2 volume, returning the `Scan` as postcard bytes.
///
/// This is the *worker's* entry point, not the page's: `web/decode-worker.js` instantiates a
/// second copy of this same module (the page hands it the already-compiled `WebAssembly.Module`)
/// purely to call this. `start` is never called there, so nothing else in the app wakes up —
/// the worker is a decode function with a private 150 MB heap.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn decode_archive2(bytes: Vec<u8>) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
    wxdata::level2::decode_and_encode(bytes).map_err(|e| e.to_string().into())
}

/// Assemble a live chunk window, returning the partial `Scan` as postcard bytes.
///
/// The live stream's version of [`decode_archive2`], and the reason it exists: assembling the
/// accumulated chunks is the same bzip2-and-decode work, it happens at every sweep boundary
/// rather than once a volume, and on the page's thread that is a hitch every twenty seconds for
/// as long as the tab is open. `framed` is `wxdata::live::frame_chunks`' output.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn assemble_live_chunks(framed: Vec<u8>) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
    wxdata::live::assemble_and_encode(&framed).map_err(|e| e.to_string().into())
}

/// Worker export: decode and triangulate a basemap tile without blocking map input.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn tessellate_vector_tile(payload: Vec<u8>) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
    vector_tiles::build_worker_tile(&payload).map_err(|e| e.to_string().into())
}

/// Web entry point, called from `web/index.html` with the id of a `<canvas>`.
///
/// Same `HookEchoApp` as every other platform — eframe's `WebRunner` takes the identical creation
/// closure `run_native` does. What differs is what isn't there: no filesystem (so settings are
/// defaults and caches live in memory), no live chunk stream, and any feed whose host refuses
/// cross-origin requests simply doesn't load. The radar buckets and the NWS API do allow it,
/// which is what makes this worth shipping.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn start(canvas_id: String) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast as _;
    console_error_panic_hook::set_once();
    // Browser console logging: the app logs through `log`, same as everywhere else. `devlog`
    // wraps `console_log` rather than replacing it, so this is unchanged apart from also
    // capturing into the buffer `?devlog=` (see the module doc) can opt into shipping out.
    devlog::install_wasm(log::Level::Info);
    devlog::maybe_spawn_wasm_shipper();

    // nexrad-data builds its S3 URLs itself and fetches them directly, which is the one feed path
    // that never saw `net::fetch_url`. Point it at the same same-origin proxy as everything else:
    // archive volumes then get edge-cached, so a site every visitor opens is fetched from S3 once
    // an hour rather than once per visitor. (Live chunks stay direct — see `CORS_OK`.)
    wxdata::net::install_s3_proxy_rewriter();

    let canvas = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id(&canvas_id))
        .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        .ok_or_else(|| wasm_bindgen::JsValue::from_str("no such canvas"))?;

    let mut web_options = eframe::WebOptions::default();
    cap_texture_limit_to_adapter(&mut web_options.wgpu_options);
    let search = web_sys::window()
        .and_then(|w| w.location().search().ok())
        .unwrap_or_default();
    if let (Some(backends), egui_wgpu::WgpuSetup::CreateNew(setup)) = (
        relaunch_backends(&search),
        &mut web_options.wgpu_options.wgpu_setup,
    ) {
        log::warn!("relaunched after a lost GPU device: using WebGL2 this time");
        setup.instance_descriptor.backends = backends;
    }

    eframe::WebRunner::new()
        .start(
            canvas,
            web_options,
            Box::new(|cc| Ok(Box::new(HookEchoApp::new(cc)))),
        )
        .await
}

/// Android entry point. The `android-native-activity` glue (via winit) calls this with the
/// `AndroidApp` handle; we route storage to the app-private dir, wire logs to logcat, and hand the
/// handle to eframe. `#[no_mangle]` so the generated NativeActivity glue can find it by symbol.
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    // Logcat, plus the capture the Analyst log reads (see `devlog::install_android`).
    devlog::install_android(log::LevelFilter::Info);
    // Settings, caches, and exports live under the activity's private internal data dir. This
    // comes before the panic hook, which writes its report in there.
    if let Some(path) = app.internal_data_path() {
        paths::set_base(path);
    }
    // Rust panics otherwise die silently on Android (stderr goes nowhere) — route them to logcat,
    // and leave a report the next start can show.
    crash::install_hook();
    // The UI queries this handle for system-bar insets each frame.
    platform::set_app(app.clone());

    let mut native_options = eframe::NativeOptions {
        android_app: Some(app),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    cap_texture_limit_to_adapter(&mut native_options.wgpu_options);
    if let Err(e) = android_trim::run(native_options) {
        log::error!("eframe exited: {e}");
    }
}

/// `eframe::run_native`, plus one thing it cannot do: hand Android's memory-trim requests to the
/// app (1010.md V4, expansion.md §6.3).
///
/// Android asks once the app is hidden, when nothing of it runs: no surface, so no `update()`.
/// eframe 0.35 also drops winit's `memory_warning`. So the event loop is built here, exactly as
/// `run_native` builds it, and eframe's handler is wrapped: every event goes on to it unchanged,
/// and a memory warning also trims the app, on this thread, through a shared handle to it.
#[cfg(target_os = "android")]
mod android_trim {
    use crate::app::memory_trim::Trim;
    use crate::app::HookEchoApp;
    use std::cell::RefCell;
    use std::rc::Rc;
    use winit::application::ApplicationHandler;
    use winit::event_loop::ActiveEventLoop;

    type Shared = Rc<RefCell<HookEchoApp>>;

    pub(super) fn run(
        mut native_options: eframe::NativeOptions,
    ) -> Result<(), Box<dyn std::error::Error>> {
        use winit::platform::android::EventLoopBuilderExtAndroid as _;
        use winit::platform::run_on_demand::EventLoopExtRunOnDemand as _;
        let android_app = native_options
            .android_app
            .take()
            .ok_or("NativeOptions is missing android_app")?;
        let mut event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event()
            .with_android_app(android_app)
            .build()?;
        let app: Rc<RefCell<Option<Shared>>> = Rc::default();
        let slot = Rc::clone(&app);
        let inner = eframe::create_native(
            "HookEcho",
            native_options,
            Box::new(move |cc| {
                let shared = Rc::new(RefCell::new(HookEchoApp::new(cc)));
                *slot.borrow_mut() = Some(Rc::clone(&shared));
                Ok(Box::new(SharedApp(shared)))
            }),
            &event_loop,
        );
        event_loop.run_app_on_demand(&mut TrimOnLowMemory { inner, app })?;
        Ok(())
    }

    /// The app, as eframe sees it: every method `HookEchoApp` overrides, passed through. A test
    /// (`memory_trim::tests`) keeps this list the same as that impl's.
    struct SharedApp(Shared);

    impl eframe::App for SharedApp {
        fn on_exit(&mut self) {
            eframe::App::on_exit(&mut *self.0.borrow_mut());
        }

        fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
            eframe::App::raw_input_hook(&mut *self.0.borrow_mut(), ctx, raw_input);
        }

        fn ui(&mut self, root: &mut egui::Ui, frame: &mut eframe::Frame) {
            eframe::App::ui(&mut *self.0.borrow_mut(), root, frame);
        }
    }

    /// eframe's own event handler, with a memory warning also trimming the app.
    struct TrimOnLowMemory<'a> {
        inner: eframe::EframeWinitApplication<'a>,
        /// Filled when eframe creates the app, on the first resume.
        app: Rc<RefCell<Option<Shared>>>,
    }

    impl ApplicationHandler<eframe::UserEvent> for TrimOnLowMemory<'_> {
        fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
            self.inner.new_events(event_loop, cause);
        }

        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            self.inner.resumed(event_loop);
        }

        fn user_event(&mut self, event_loop: &ActiveEventLoop, event: eframe::UserEvent) {
            self.inner.user_event(event_loop, event);
        }

        fn window_event(
            &mut self,
            event_loop: &ActiveEventLoop,
            window_id: winit::window::WindowId,
            event: winit::event::WindowEvent,
        ) {
            self.inner.window_event(event_loop, window_id, event);
        }

        fn device_event(
            &mut self,
            event_loop: &ActiveEventLoop,
            device_id: winit::event::DeviceId,
            event: winit::event::DeviceEvent,
        ) {
            self.inner.device_event(event_loop, device_id, event);
        }

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            self.inner.about_to_wait(event_loop);
        }

        fn suspended(&mut self, event_loop: &ActiveEventLoop) {
            // Off screen: a stop by the system from here on is an ordinary one, not a crash.
            crate::crash::note_off_screen();
            self.inner.suspended(event_loop);
        }

        fn exiting(&mut self, event_loop: &ActiveEventLoop) {
            self.inner.exiting(event_loop);
        }

        fn memory_warning(&mut self, event_loop: &ActiveEventLoop) {
            self.inner.memory_warning(event_loop);
            // Kotlin reports the level before the warning is sent; without one, trim as if the
            // app were still on screen.
            let level = crate::platform::android_memory::take_trim_level();
            let trim = level.map_or(Trim::Visible, Trim::from_level);
            crate::crash::note_memory_warning(&format!("{trim:?}"));
            let Some(app) = self.app.borrow().clone() else {
                return;
            };
            match app.try_borrow_mut() {
                Ok(mut app) => {
                    let done = app.trim_memory(trim);
                    log::info!("memory trim, level {level:?} ({trim:?}): {done}");
                }
                Err(_) => log::warn!("memory trim, level {level:?}: the app was busy"),
            };
        }
    }
}

#[cfg(test)]
mod relaunch_tests {
    use super::relaunch_backends;

    #[test]
    fn only_a_relaunch_falls_back_to_webgl() {
        assert_eq!(relaunch_backends(""), None);
        assert_eq!(relaunch_backends("?site=KTLX"), None);
        assert_eq!(relaunch_backends("?notrelaunched=1"), None);
        assert_eq!(relaunch_backends("?relaunched"), Some(wgpu::Backends::GL));
        assert_eq!(
            relaunch_backends("?site=KTLX&relaunched"),
            Some(wgpu::Backends::GL)
        );
    }
}

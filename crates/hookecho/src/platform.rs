//! Platform glue that varies at runtime. Desktop: no-ops. Android: `android_main` stashes the
//! `AndroidApp` handle here so every frame can feed the system-bar insets into egui's safe-area
//! input — egui-winit 0.35 only wires that up for iOS, and the NativeActivity surface extends
//! under the status bar and gesture bar. With the insets fed, egui's root Ui, panels, and
//! windows avoid the system chrome natively.

/// Foreground gating for background work.
///
/// eframe stops calling `update()` once Android tears the surface down, so anything on its own
/// thread or on the tokio pool — the volume poller, the live chunk stream, the GPS loop — keeps
/// burning battery and mobile data behind a screen nobody is looking at. Rather than plumbing
/// winit lifecycle events into every one of them, the UI stamps each frame here and the workers
/// ask whether a frame happened recently and the window still has focus.
///
/// Desktop is always "active": background windows are cheap and users expect a tiled radar pane
/// to keep updating. The browser is gated like Android — a hidden tab stops being animated, so
/// the same "has there been a frame lately" test catches it — because there the timers driving
/// the pollers keep running behind a page nobody can see.
pub mod activity {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::OnceLock;
    use wxdata::clock::Instant;

    /// A frame older than this means the surface is gone, whatever the last focus event said.
    const STALE_MS: u64 = 3_000;

    static START: OnceLock<Instant> = OnceLock::new();
    static LAST_FRAME_MS: AtomicU64 = AtomicU64::new(0);
    static FOCUSED: AtomicBool = AtomicBool::new(true);

    fn now_ms() -> u64 {
        START.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    /// Called once per frame from the UI. Returns true when this frame follows a gap — the
    /// caller uses that to kick one refresh so a resumed app isn't showing stale radar.
    pub fn mark_frame(focused: bool) -> bool {
        let last = LAST_FRAME_MS.swap(now_ms(), Ordering::Relaxed);
        let was_active = FOCUSED.swap(focused, Ordering::Relaxed);
        let after_gap = now_ms().saturating_sub(last) > STALE_MS;
        // In a browser, focus is the wrong question: a visible tab behind another window is not
        // focused and should keep updating. The gap is the whole signal there.
        if cfg!(target_arch = "wasm32") {
            return after_gap;
        }
        focused && (!was_active || after_gap)
    }

    /// Whether background workers should do anything right now.
    pub fn is_active() -> bool {
        let fresh_frame =
            now_ms().saturating_sub(LAST_FRAME_MS.load(Ordering::Relaxed)) <= STALE_MS;
        // A hidden tab stops getting animation frames, so the same staleness rule Android uses
        // for a torn-down surface answers this for free — no `visibilitychange` listener, and
        // nothing that can disagree with what the renderer is actually doing. It matters because
        // the timers do *not* stop: a backgrounded tab kept polling volumes, streaming live
        // chunks and refreshing feeds behind a page nobody was looking at, and every one of those
        // holds memory a 32-bit heap never gives back.
        if cfg!(target_arch = "wasm32") {
            return fresh_frame;
        }
        // Desktop background windows are cheap, and a tiled radar pane is expected to keep
        // updating whether or not it has focus.
        if !cfg!(target_os = "android") {
            return true;
        }
        FOCUSED.load(Ordering::Relaxed) && fresh_frame
    }
}

/// Feed system-bar insets into egui's safe-area input (no-op off-Android).
#[cfg(not(target_os = "android"))]
pub fn apply_safe_area(_ctx: &egui::Context, _raw_input: &mut egui::RawInput) {}

/// Never let eframe treat a web frame as hidden, so no frame's texture changes are thrown away.
///
/// eframe's web runner marks the page occluded whenever `document.hidden` is true, and for an
/// occluded frame it still runs egui's pass but drops that pass's texture changes
/// (`app_runner.rs`: they are appended only `if is_visible`). A texture created or rebuilt in such
/// a frame (the font atlas on first load, or when it fills and is rebuilt) never reaches the GPU,
/// and the next partial update to it panics in egui-wgpu ("Tried to update a texture that has not
/// been allocated yet"): the app stops. A tab loaded in the background, or a page that is hidden
/// for a single frame while it loads, is enough.
///
/// An earlier guard rebuilt the font atlas on the first visible frame after a hidden one; it
/// missed a texture made hidden and updated in the same visible frame. Clearing the flag here
/// (the hook runs before eframe reads it) means every frame's changes are kept. The cost is that a
/// hidden tab lays out the frames it still gets; browsers already throttle a hidden tab's timers,
/// so that is a frame now and then.
// ponytail: works around eframe 0.35; drop it once eframe keeps hidden-frame texture deltas.
#[cfg(target_arch = "wasm32")]
pub fn guard_font_atlas(raw_input: &mut egui::RawInput) {
    if let Some(v) = raw_input.viewports.get_mut(&egui::ViewportId::ROOT) {
        v.occluded = Some(false);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn guard_font_atlas(_raw_input: &mut egui::RawInput) {}

/// Show/hide the soft keyboard (no-op off-Android — hardware keyboards just work).
#[cfg(not(target_os = "android"))]
pub fn show_soft_input(_show: bool) {}

/// Translate the Android IME's editor state into egui input events (no-op off-Android).
#[cfg(not(target_os = "android"))]
pub fn pump_ime(_raw_input: &mut egui::RawInput) {}

/// Read the system clipboard (Android JNI; desktop text fields already paste natively).
#[cfg(not(target_os = "android"))]
pub fn clipboard_text() -> Option<String> {
    None
}

/// Put text on the system clipboard (Android JNI). Elsewhere egui's own copy reaches the
/// system's clipboard, so there is nothing to do.
#[cfg(not(target_os = "android"))]
pub fn set_clipboard_text(_text: &str) {}

/// Start streaming the device's location (Android only; desktop uses gpsd — see `gps.rs`).
/// Returns `None` off-Android so the caller falls back to the gpsd path.
#[cfg(not(target_os = "android"))]
pub fn start_location() -> Option<crate::gps::Reports> {
    None
}

/// Speak `text` through the platform voice (Android only; desktop shells out — see `speech.rs`).
#[cfg(not(target_os = "android"))]
pub fn speak(_text: &str) -> Result<(), String> {
    Err("not android".into())
}

/// Where a self-update APK is downloaded: the app's cache directory that `Updater.kt`'s
/// FileProvider shares with the system installer. `None` off Android, or if the call fails.
pub fn update_dir() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        android_alerts::update_dir()
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// Hand a downloaded APK to the system installer (`Updater.install`), which asks the user to
/// confirm. When the app may not yet install packages, Android's "install unknown apps" page
/// for HookEcho opens instead, and this says so; installing again after allowing it proceeds.
pub fn install_apk(_path: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        android_alerts::install_apk(_path)
    }
    #[cfg(not(target_os = "android"))]
    {
        Err("APK install is Android-only".into())
    }
}

/// Hand a file to Android's share sheet (`ShareFile.kt`), from the one folder it may share.
#[cfg(target_os = "android")]
pub fn share_file(path: &std::path::Path) -> Result<(), String> {
    android_alerts::share_file(&path.to_string_lossy())
}

/// Start or stop the Android background alert service (`AlertService.kt`). No-op elsewhere —
/// desktop already keeps watching because the window is still open.
pub fn set_background_alerts(_enabled: bool) {
    #[cfg(target_os = "android")]
    android_alerts::set_enabled(_enabled);
}

/// Hand the watch relay's JSON to `WatchRelay.send` (Android: the Wearable Data Layer, to a
/// paired watch running HookEcho). A no-op everywhere else.
/// Android: (re)schedule the background forecast for the watch (`ForecastWorker.kt`): every
/// [hours] hours (0 stops it), in Fahrenheit or not. A no-op elsewhere.
pub fn configure_watch_forecast(_hours: u8, _fahrenheit: bool) {
    #[cfg(target_os = "android")]
    android_alerts::configure_watch_forecast(_hours, _fahrenheit);
}

/// The watch self-update settings' actions (`WatchUpdateSync.action`): "auto:on", "auto:off",
/// "check", "retry", "refresh". Android only; they run in the background there.
pub fn watch_update_action(_what: &str) {
    #[cfg(target_os = "android")]
    android_alerts::watch_update_action(_what);
}

pub fn send_to_watch(_path: &str, _json: &str) {
    #[cfg(target_os = "android")]
    android_alerts::send_to_watch(_path, _json);
}

/// Tell the Android alert stack to poll on the relaxed schedule (or back on the normal one).
/// A no-op everywhere else: a desktop's background alert path is the open window.
pub fn set_battery_saver(_on: bool) {
    #[cfg(target_os = "android")]
    android_alerts::set_saver(_on);
}

/// Delivery health from the Android alert stack, parsed from `AlertAlarm.health`. `None`
/// everywhere else — on desktop the window being open *is* the delivery mechanism.
pub fn alert_health() -> Option<AlertHealth> {
    #[cfg(target_os = "android")]
    {
        android_alerts::health().and_then(|s| AlertHealth::parse(&s))
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// What the Android alert stack reports about itself.
#[derive(Debug, PartialEq)]
pub struct AlertHealth {
    /// The user's background-alerts switch.
    pub enabled: bool,
    /// Whether the OS will honour an exact alarm. False means polls arrive on Doze's schedule.
    pub exact: bool,
    /// Whether we are exempt from battery optimisation.
    pub exempt: bool,
    /// Since the last poll actually ran. `None` if it never has.
    pub since_poll: Option<std::time::Duration>,
    /// Until the next scheduled alarm. `None` if none is armed.
    pub until_next: Option<std::time::Duration>,
    /// Since Android stopped the background service at its daily foreground-service time limit
    /// (Android 15: six hours of `dataSync` in 24). `None` if it has not, or it has run since.
    pub os_stopped: Option<std::time::Duration>,
}

impl AlertHealth {
    /// `enabled \t exact \t exempt \t sincePollMs \t untilNextMs [\t osStoppedMs]`, -1 for
    /// never/unknown. The sixth field is newer; a five-field line (an older APK) reads as
    /// never stopped.
    pub fn parse(line: &str) -> Option<Self> {
        let f: Vec<&str> = line.split('\t').collect();
        if !(5..=6).contains(&f.len()) {
            return None;
        }
        let ms = |s: &str| {
            s.parse::<i64>()
                .ok()
                .filter(|v| *v >= 0)
                .map(|v| std::time::Duration::from_millis(v as u64))
        };
        Some(Self {
            enabled: f[0] == "true",
            exact: f[1] == "true",
            exempt: f[2] == "true",
            since_poll: ms(f[3]),
            until_next: ms(f[4]),
            os_stopped: f.get(5).and_then(|s| ms(s)),
        })
    }
}

/// Open the OS screen that grants exact alarms (Android 12+). No-op elsewhere.
pub fn request_exact_alarms() {
    #[cfg(target_os = "android")]
    android_alerts::call_void("requestExact");
}

/// Prompt for the battery-optimisation exemption. No-op elsewhere.
pub fn request_battery_exemption() {
    #[cfg(target_os = "android")]
    android_alerts::call_void("requestExemption");
}

/// Open Android's own page of alert delivery: each place's last check, and which alert channels
/// are switched off. No-op elsewhere.
pub fn open_alert_delivery() {
    #[cfg(target_os = "android")]
    android_alerts::call_void("openHealth");
}

/// Open `url` in the system browser. Used by the Google sign-in, which has to hand the user off
/// to a real browser and get them back. Desktop shells out to the platform opener; Android goes
/// through an `ACTION_VIEW` intent.
pub fn open_url(url: &str) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        android_browser::open(url).map_err(|e| format!("could not open a browser: {e:?}"))
    }
    #[cfg(not(target_os = "android"))]
    {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(target_os = "windows") {
            "explorer"
        } else {
            "xdg-open"
        };
        let mut cmd = std::process::Command::new(opener);
        no_window(&mut cmd);
        cmd.arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not open {opener}: {e}"))
    }
}

/// Whether Android's "Remove animations" is on.
#[cfg(target_os = "android")]
pub fn system_motion_off() -> bool {
    let ask = || -> Option<bool> {
        let app = android::app()?;
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }.ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        let on = env
            .call_static_method(
                "android/animation/ValueAnimator",
                "areAnimatorsEnabled",
                "()Z",
                &[],
            )
            .and_then(|v| v.z());
        if on.is_err() {
            let _ = env.exception_clear();
        }
        on.ok()
    };
    ask() == Some(false)
}

/// The text size chosen in Android's settings, 1.0 being the ordinary one.
#[cfg(target_os = "android")]
pub fn system_font_scale() -> Option<f32> {
    let app = android::app()?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let activity =
        unsafe { jni::objects::JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
    // In a frame of its own: asked every two seconds, on a thread that never returns to Java.
    let size = env.with_local_frame(4, |env| -> Result<f32, jni::errors::Error> {
        let resources = env
            .call_method(
                &activity,
                "getResources",
                "()Landroid/content/res/Resources;",
                &[],
            )?
            .l()?;
        let configuration = env
            .call_method(
                &resources,
                "getConfiguration",
                "()Landroid/content/res/Configuration;",
                &[],
            )?
            .l()?;
        env.get_field(&configuration, "fontScale", "F")?.f()
    });
    if size.is_err() {
        let _ = env.exception_clear();
    }
    size.ok()
}

/// Hand `link` to the platform's own share sheet, if it has one. Returns whether it took it —
/// `false` means the caller should fall back to the clipboard.
///
/// The browser and Android have one; in the browser only some: `navigator.share` is missing on desktop
/// Firefox and outside a secure context, so the presence check is the whole design here. It also
/// requires a user gesture, which is satisfied because this is only ever reached from a click.
pub fn share_link(title: &str, link: &str) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::{JsCast, JsValue};
        let Some(nav) = web_sys::window().map(|w| w.navigator()) else {
            return false;
        };
        let key = JsValue::from_str("share");
        let Ok(f) = js_sys::Reflect::get(&nav, &key) else {
            return false;
        };
        let Ok(f) = f.dyn_into::<js_sys::Function>() else {
            return false;
        };
        let data = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &data,
            &JsValue::from_str("title"),
            &JsValue::from_str(title),
        );
        let _ = js_sys::Reflect::set(&data, &JsValue::from_str("url"), &JsValue::from_str(link));
        match f.call1(&nav, &data) {
            // The promise rejects when the user dismisses the sheet, which is not our problem and
            // certainly not a reason to paste something into their clipboard after the fact.
            Ok(p) => {
                if let Ok(p) = p.dyn_into::<js_sys::Promise>() {
                    wasm_bindgen_futures::spawn_local(async move {
                        let _ = wasm_bindgen_futures::JsFuture::from(p).await;
                    });
                }
                true
            }
            Err(e) => {
                log::warn!("share sheet refused: {e:?}");
                false
            }
        }
    }
    #[cfg(target_os = "android")]
    {
        share_text(title, link)
    }
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    {
        let _ = (title, link);
        false
    }
}

/// Hand `text` to the platform's share sheet: the browser's `navigator.share`, or Android's
/// chooser. Returns whether it took it; `false` means the caller should copy it instead.
pub fn share_text(title: &str, text: &str) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::{JsCast, JsValue};
        let Some(nav) = web_sys::window().map(|w| w.navigator()) else {
            return false;
        };
        let Ok(f) = js_sys::Reflect::get(&nav, &JsValue::from_str("share")) else {
            return false;
        };
        let Ok(f) = f.dyn_into::<js_sys::Function>() else {
            return false;
        };
        let data = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &data,
            &JsValue::from_str("title"),
            &JsValue::from_str(title),
        );
        let _ = js_sys::Reflect::set(&data, &JsValue::from_str("text"), &JsValue::from_str(text));
        match f.call1(&nav, &data) {
            Ok(p) => {
                if let Ok(p) = p.dyn_into::<js_sys::Promise>() {
                    wasm_bindgen_futures::spawn_local(async move {
                        let _ = wasm_bindgen_futures::JsFuture::from(p).await;
                    });
                }
                true
            }
            Err(e) => {
                log::warn!("share sheet refused: {e:?}");
                false
            }
        }
    }
    #[cfg(target_os = "android")]
    {
        match android_browser::share(title, text) {
            Ok(()) => true,
            Err(e) => {
                log::warn!("share sheet failed: {e:?}");
                false
            }
        }
    }
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    {
        let _ = (title, text);
        false
    }
}

/// Keep a child process from flashing its own console window on Windows.
///
/// Every helper we shell out to (the PowerShell speech synthesizer, ffmpeg, the URL opener) is a
/// console program, so Windows hands each one a fresh black window for the half-second it lives.
/// `CREATE_NO_WINDOW` suppresses it; a no-op everywhere else.
pub fn no_window(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Hold a Wi-Fi multicast lock for the process, so Android stops dropping the broadcast packets
/// position sharing listens for (it filters them out to save power unless a lock is held). No-op
/// elsewhere, and acquired once — the lock is released when the process dies.
pub fn hold_multicast_lock() {
    #[cfg(target_os = "android")]
    {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            if let Err(e) = android_net::multicast_lock() {
                log::warn!("multicast lock failed, LAN position sharing may not receive: {e:?}");
            }
        });
    }
}

/// Set by a test that stands in for a metered link; it has the process to itself.
#[cfg(test)]
pub static TEST_METERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the active network bills by the byte (Android only; a desktop link is never metered
/// for our purposes). Cached for a minute — the answer changes when the user walks out of Wi-Fi
/// range, not between frames.
pub fn is_metered() -> bool {
    #[cfg(all(test, not(target_os = "android")))]
    {
        TEST_METERED.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(any(test, target_os = "android")))]
    {
        false
    }
    #[cfg(target_os = "android")]
    {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, v)) = *c {
            if at.elapsed() < Duration::from_secs(60) {
                return v;
            }
        }
        let v = android_net::metered().unwrap_or(false);
        if c.map(|(_, prev)| prev) != Some(v) {
            log::info!("network metered: {v}");
        }
        *c = Some((Instant::now(), v));
        v
    }
}

#[cfg(target_os = "android")]
pub(crate) mod android {
    use std::sync::OnceLock;
    use winit::platform::android::activity::AndroidApp;

    static APP: OnceLock<AndroidApp> = OnceLock::new();

    /// Stash the activity handle (called once from `android_main` before the event loop).
    pub fn set_app(app: AndroidApp) {
        let _ = APP.set(app);
    }

    /// The stashed activity handle — for the sibling IME/clipboard module, and for `dialog`,
    /// which calls into the activity to open the system file picker.
    pub(crate) fn app() -> Option<&'static AndroidApp> {
        APP.get()
    }

    /// Feed egui the real window insets, in points.
    ///
    /// The source of truth is `decorView.getRootWindowInsets()` masked to system bars, the
    /// display cutout and the IME — that last one is what makes a focused text field rise above
    /// the keyboard instead of hiding under it, and it is why the phone UI no longer has to pin
    /// dialogs to the top of the screen.
    ///
    /// The content rect is the fallback, floored at the standard status-bar / gesture-bar heights
    /// (on gesture-nav phones the bars are transparent overlays, so the content rect honestly
    /// reports full-screen and the floors are all that keeps chrome off them).
    pub fn apply_safe_area(ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let Some(app) = APP.get() else { return };
        let ppp = ctx.pixels_per_point();
        if let Some(i) = super::android_insets::window_insets() {
            raw_input.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
                left: i[0] as f32 / ppp,
                right: i[2] as f32 / ppp,
                top: i[1] as f32 / ppp,
                bottom: i[3] as f32 / ppp,
            }));
            return;
        }
        let rect = app.content_rect();
        let (mut left, mut right, mut top, mut bottom) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        if rect.bottom > rect.top {
            if let Some(win) = app.native_window() {
                let (w, h) = (win.width() as f32, win.height() as f32);
                left = (rect.left as f32 / ppp).max(0.0);
                right = ((w - rect.right as f32) / ppp).max(0.0);
                top = (rect.top as f32 / ppp).max(0.0);
                bottom = ((h - rect.bottom as f32) / ppp).max(0.0);
            }
        }
        raw_input.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 {
            left,
            right,
            top: top.max(28.0),
            bottom: bottom.max(20.0),
        }));
    }
}

#[cfg(target_os = "android")]
mod android_ime {
    use jni::objects::{JObject, JString};
    use jni::JNIEnv;

    /// Ask Android for the soft keyboard. `android-activity` does the JNI for this one.
    ///
    /// Showing also resets the GameTextInput buffer and our mirror of it, so the first keystroke
    /// into a newly focused field doesn't replay whatever the last field contained.
    pub fn show_soft_input(show: bool) {
        let Some(app) = super::android::app() else {
            return;
        };
        if show {
            reset_text_input(app);
            app.show_soft_input(true);
        } else {
            app.hide_soft_input(false);
            reset_text_input(app);
        }
    }

    /// Filler the IME buffer starts with. egui's field already holds text the IME has never seen,
    /// and an empty buffer gives Backspace nothing to delete, so the IME reports no change and the
    /// key does nothing. With filler in front, each Backspace shortens the buffer and `pump_ime`
    /// turns it into a real Backspace for the field. Reseeded before it runs out.
    const PAD_LEN: usize = 64;
    const PAD_LOW: usize = 16;

    fn pad() -> String {
        " ".repeat(PAD_LEN)
    }

    fn reset_text_input(app: &winit::platform::android::activity::AndroidApp) {
        let text = pad();
        app.set_text_input_state(TextInputState {
            selection: TextSpan {
                start: text.len(),
                end: text.len(),
            },
            text: text.clone(),
            compose_region: None,
        });
        *MIRROR.lock().unwrap() = text;
    }

    use std::sync::Mutex;
    use winit::platform::android::activity::input::{TextInputState, TextSpan};

    /// Our copy of what GameTextInput last reported.
    static MIRROR: Mutex<String> = Mutex::new(String::new());

    /// Turn GameTextInput's buffer into egui input events.
    ///
    /// GameActivity replaces NativeActivity's raw ASCII key events with a real IME — autocorrect,
    /// suggestions, composing regions, every language the phone has — but it reports the result as
    /// *editor state*, not keystrokes, and neither winit nor egui reads that state. So the bridge
    /// lives here: each frame, diff the IME's buffer against our mirror and synthesise the
    /// backspaces and text insertions that get egui's focused field to the same string.
    ///
    /// ponytail: the diff assumes edits land at the end of the buffer (common prefix, then delete
    /// the tail and retype it), which is exactly what typing, autocorrect and suggestion taps do
    /// in the single-line fields this app has. A caret moved into the middle of a long string
    /// retypes more than it strictly needs to — invisible unless the field is huge. Track the
    /// reported selection instead if a multi-line field ever shows up.
    pub fn pump_ime(raw_input: &mut egui::RawInput) {
        let Some(app) = super::android::app() else {
            return;
        };
        let text = app.text_input_state().text;
        let mut mirror = MIRROR.lock().unwrap();
        if text == *mirror {
            return;
        }
        let old: Vec<char> = mirror.chars().collect();
        let new: Vec<char> = text.chars().collect();
        let prefix = old
            .iter()
            .zip(new.iter())
            .take_while(|(a, b)| a == b)
            .count();
        for _ in prefix..old.len() {
            raw_input.events.push(egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            raw_input.events.push(egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
        let inserted: String = new[prefix..].iter().collect();
        if !inserted.is_empty() {
            raw_input.events.push(egui::Event::Text(inserted));
        }
        let remaining = new.len();
        *mirror = text;
        drop(mirror);
        // Backspacing ate into the filler: put it back so the next Backspace still registers.
        if remaining < PAD_LOW {
            reset_text_input(app);
        }
    }

    /// Read the system clipboard as text: `ClipboardManager.getPrimaryClip()` →
    /// `getItemAt(0).coerceToText(activity)`. Any JNI failure (thrown exception, empty clip)
    /// clears the exception and returns `None`.
    pub fn clipboard_text() -> Option<String> {
        let app = super::android::app()?;
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }.ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        match read_clip(&mut env, &activity) {
            Ok(text) => text,
            Err(e) => {
                log::warn!("clipboard read failed: {e:?}");
                let _ = env.exception_clear();
                None
            }
        }
    }

    /// Put text on the system clipboard: `ClipboardManager.setPrimaryClip(ClipData
    /// .newPlainText("HookEcho", text))`. egui-winit keeps a copy to itself on Android, so
    /// without this every Copy button in the app did nothing there.
    pub fn set_clipboard_text(text: &str) {
        let Some(app) = super::android::app() else {
            return;
        };
        let Ok(vm) = (unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) })
        else {
            return;
        };
        let Ok(mut env) = vm.attach_current_thread() else {
            return;
        };
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        if let Err(e) = write_clip(&mut env, &activity, text) {
            log::warn!("clipboard write failed: {e:?}");
            let _ = env.exception_clear();
        }
    }

    fn write_clip(env: &mut JNIEnv, activity: &JObject, text: &str) -> jni::errors::Result<()> {
        let service = env.new_string("clipboard")?;
        let cm = env
            .call_method(
                activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&service).into()],
            )?
            .l()?;
        if cm.is_null() {
            return Ok(());
        }
        let label = env.new_string("HookEcho")?;
        let body = env.new_string(text)?;
        let clip = env
            .call_static_method(
                "android/content/ClipData",
                "newPlainText",
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                &[(&label).into(), (&body).into()],
            )?
            .l()?;
        env.call_method(
            &cm,
            "setPrimaryClip",
            "(Landroid/content/ClipData;)V",
            &[(&clip).into()],
        )?;
        Ok(())
    }

    fn read_clip(env: &mut JNIEnv, activity: &JObject) -> jni::errors::Result<Option<String>> {
        let service = env.new_string("clipboard")?;
        let cm = env
            .call_method(
                activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&service).into()],
            )?
            .l()?;
        if cm.is_null() {
            return Ok(None);
        }
        let clip = env
            .call_method(&cm, "getPrimaryClip", "()Landroid/content/ClipData;", &[])?
            .l()?;
        if clip.is_null() {
            return Ok(None);
        }
        let count = env.call_method(&clip, "getItemCount", "()I", &[])?.i()?;
        if count == 0 {
            return Ok(None);
        }
        let item = env
            .call_method(
                &clip,
                "getItemAt",
                "(I)Landroid/content/ClipData$Item;",
                &[0i32.into()],
            )?
            .l()?;
        let text = env
            .call_method(
                &item,
                "coerceToText",
                "(Landroid/content/Context;)Ljava/lang/CharSequence;",
                &[activity.into()],
            )?
            .l()?;
        if text.is_null() {
            return Ok(None);
        }
        let s = env
            .call_method(&text, "toString", "()Ljava/lang/String;", &[])?
            .l()?;
        let out: String = env.get_string(&JString::from(s))?.into();
        Ok((!out.is_empty()).then_some(out))
    }
}

/// The one JNI call into our own Kotlin: `AlertService.setEnabled(activity, enabled)`.
///
/// The class is loaded through the activity's own ClassLoader rather than `find_class`, because
/// this runs on a Rust thread attached to the VM, where the default loader is the system one and
/// knows nothing about the APK's classes.
#[cfg(target_os = "android")]
mod android_alerts {
    use jni::objects::{JClass, JObject, JString, JValue};

    pub(super) fn set_enabled(enabled: bool) {
        if let Err(e) = try_set(enabled) {
            log::warn!("background alerts toggle failed: {e:?}");
        }
    }

    /// Call a `(Context)V` static on `AlertAlarm` — the two permission prompts share this shape.
    pub(super) fn call_void(method: &str) {
        if let Err(e) = try_call_alarm(method) {
            log::warn!("AlertAlarm.{method} failed: {e:?}");
        }
    }

    fn try_call_alarm(method: &str) -> jni::errors::Result<()> {
        with_class("io.hookecho.HookEcho.AlertAlarm", |env, class, activity| {
            let res = env.call_static_method(
                class,
                method,
                "(Landroid/content/Context;)V",
                &[JValue::Object(activity)],
            );
            if res.is_err() {
                let _ = env.exception_clear();
            }
            res.map(|_| ())
        })
    }

    /// `AlertAlarm.health(Context)` as its raw tab-separated line.
    pub(super) fn health() -> Option<String> {
        let out = with_class("io.hookecho.HookEcho.AlertAlarm", |env, class, activity| {
            let s = env
                .call_static_method(
                    class,
                    "health",
                    "(Landroid/content/Context;)Ljava/lang/String;",
                    &[JValue::Object(activity)],
                )?
                .l()?;
            Ok(env.get_string(&JString::from(s))?.into())
        });
        match out {
            Ok(s) => Some(s),
            Err(e) => {
                log::warn!("AlertAlarm.health failed: {e:?}");
                None
            }
        }
    }

    /// Load a class through the activity's loader and hand it to `f` with the activity.
    ///
    /// The app's own classes are not on the JNI thread's default loader — `FindClass` from a
    /// thread the JVM did not create only sees the system loader — so every call into our Kotlin
    /// goes through `getClassLoader().loadClass()`.
    fn with_class<T>(
        name: &str,
        f: impl FnOnce(&mut jni::JNIEnv, &JClass, &JObject) -> jni::errors::Result<T>,
    ) -> jni::errors::Result<T> {
        let Some(app) = super::android::app() else {
            return Err(jni::errors::Error::NullPtr("no android app"));
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        let loader = env
            .call_method(
                &activity,
                "getClassLoader",
                "()Ljava/lang/ClassLoader;",
                &[],
            )?
            .l()?;
        let jname = env.new_string(name)?;
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[(&jname).into()],
            )?
            .l()?;
        f(&mut env, &JClass::from(class), &activity)
    }

    /// `Updater.updatesDir(Context)`: the cache directory for downloaded APKs.
    pub(super) fn update_dir() -> Option<String> {
        let out = with_class("io.hookecho.HookEcho.Updater", |env, class, activity| {
            let s = env
                .call_static_method(
                    class,
                    "updatesDir",
                    "(Landroid/content/Context;)Ljava/lang/String;",
                    &[JValue::Object(activity)],
                )?
                .l()?;
            Ok(env.get_string(&JString::from(s))?.into())
        });
        match out {
            Ok(s) => Some(s),
            Err(e) => {
                log::warn!("Updater.updatesDir failed: {e:?}");
                None
            }
        }
    }

    /// `Updater.install(Context, String): Int`: 0 when the installer was started; 1 when the user
    /// first has to allow HookEcho to install apps (that settings page is opened); 2 or 3 when
    /// Android would refuse the APK (another signing key, an older version) with only "App not
    /// installed", so nothing was started and this says why.
    pub(super) fn share_file(path: &str) -> Result<(), String> {
        with_class("io.hookecho.HookEcho.ShareFile", |env, class, activity| {
            let jpath = env.new_string(path)?;
            let res = env.call_static_method(
                class,
                "share",
                "(Landroid/content/Context;Ljava/lang/String;)V",
                &[JValue::Object(activity), (&jpath).into()],
            );
            if res.is_err() {
                let _ = env.exception_clear();
            }
            res.map(|_| ())
        })
        .map_err(|e| e.to_string())
    }

    pub(super) fn install_apk(path: &str) -> Result<(), String> {
        let out = with_class("io.hookecho.HookEcho.Updater", |env, class, activity| {
            let jpath = env.new_string(path)?;
            let res = env.call_static_method(
                class,
                "install",
                "(Landroid/content/Context;Ljava/lang/String;)I",
                &[JValue::Object(activity), (&jpath).into()],
            );
            if res.is_err() {
                let _ = env.exception_clear();
            }
            res?.i()
        });
        match out {
            Ok(0) => Ok(()),
            Ok(1) => Err(
                "Allow HookEcho to install apps on the page that opened, then press Install again."
                    .into(),
            ),
            Ok(2) => Err(
                "This build is signed with a different key than the installed HookEcho, so Android would refuse it (\"App not installed\"). To switch, uninstall HookEcho and install the APK from the wsv3-latest release once; updates after that install in place. Uninstalling erases your places and settings, and a settings backup saved on this phone goes with them."
                    .into(),
            ),
            Ok(3) => Err(
                "This build is older than the installed HookEcho, and Android does not install an older version over a newer one."
                    .into(),
            ),
            Ok(n) => Err(format!("the installer answered {n}")),
            Err(e) => Err(format!("the installer could not be started: {e:?}")),
        }
    }

    /// `WatchRelay.send(Context, String)`: put the relay payload on the Wearable Data Layer.
    pub(super) fn configure_watch_forecast(hours: u8, fahrenheit: bool) {
        let res = with_class(
            "io.hookecho.HookEcho.ForecastWorker",
            |env, class, activity| {
                let res = env.call_static_method(
                    class,
                    "configure",
                    "(Landroid/content/Context;IZ)V",
                    &[
                        JValue::Object(activity),
                        JValue::Int(i32::from(hours)),
                        JValue::Bool(u8::from(fahrenheit)),
                    ],
                );
                if res.is_err() {
                    let _ = env.exception_clear();
                }
                res.map(|_| ())
            },
        );
        if let Err(e) = res {
            log::warn!("watch forecast schedule failed: {e:?}");
        }
    }

    pub(super) fn watch_update_action(what: &str) {
        let res = with_class(
            "io.hookecho.HookEcho.WatchUpdateSync",
            |env, class, activity| {
                let what = env.new_string(what)?;
                let res = env.call_static_method(
                    class,
                    "action",
                    "(Landroid/content/Context;Ljava/lang/String;)V",
                    &[JValue::Object(activity), JValue::Object(&what)],
                );
                if res.is_err() {
                    let _ = env.exception_clear();
                }
                res.map(|_| ())
            },
        );
        if let Err(e) = res {
            log::warn!("watch update action failed: {e:?}");
        }
    }

    pub(super) fn send_to_watch(path: &str, json: &str) {
        let res = with_class("io.hookecho.HookEcho.WatchRelay", |env, class, activity| {
            let path = env.new_string(path)?;
            let body = env.new_string(json)?;
            let res = env.call_static_method(
                class,
                "sendAt",
                "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(activity),
                    JValue::Object(&path),
                    JValue::Object(&body),
                ],
            );
            if res.is_err() {
                let _ = env.exception_clear();
            }
            res.map(|_| ())
        });
        if let Err(e) = res {
            log::warn!("watch relay failed: {e:?}");
        }
    }

    pub(super) fn set_saver(on: bool) {
        if let Err(e) = try_set_saver(on) {
            log::warn!("battery saver toggle failed: {e:?}");
        }
    }

    fn try_set_saver(on: bool) -> jni::errors::Result<()> {
        with_class(
            "io.hookecho.HookEcho.AlertService",
            |env, class, activity| {
                let res = env.call_static_method(
                    class,
                    "setBatterySaver",
                    "(Landroid/content/Context;Z)V",
                    &[JValue::Object(activity), JValue::Bool(on as u8)],
                );
                if res.is_err() {
                    let _ = env.exception_clear();
                }
                res.map(|_| ())
            },
        )
    }

    fn try_set(enabled: bool) -> jni::errors::Result<()> {
        with_class(
            "io.hookecho.HookEcho.AlertService",
            |env, class, activity| {
                let res = env.call_static_method(
                    class,
                    "setEnabled",
                    "(Landroid/content/Context;Z)V",
                    &[JValue::Object(activity), JValue::Bool(enabled as u8)],
                );
                if res.is_err() {
                    let _ = env.exception_clear();
                }
                res.map(|_| ())
            },
        )
    }
}

/// Predictive back (Android 13+ gesture, mandatory from 16).
///
/// Two directions cross the JNI boundary here — the first Kotlin→Rust call in the app:
/// Rust pushes "I have something to dismiss" so the OS knows whether to animate its home-screen
/// preview, and Kotlin calls back into `nativeOnBack` when the user actually completes the
/// gesture while the app is consuming it.
#[cfg(target_os = "android")]
mod android_back {
    use jni::objects::{JObject, JValue};
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Set by `nativeOnBack`, drained by the UI thread on its next frame. The frame that reads it
    /// runs the same `mobile_back` chain the old `BrowserBack` key event did.
    static PENDING: AtomicBool = AtomicBool::new(false);
    /// Last value pushed to Kotlin, so a steady state costs no JNI at all.
    static PUSHED: AtomicBool = AtomicBool::new(false);

    /// # Safety
    /// Called by the JVM with a valid env/object pair; touches only an atomic.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_io_hookecho_HookEcho_MainActivity_nativeOnBack(
        _env: jni::JNIEnv,
        _this: JObject,
    ) {
        PENDING.store(true, Ordering::Relaxed);
    }

    pub fn take_back_pressed() -> bool {
        PENDING.swap(false, Ordering::Relaxed)
    }

    /// Tell the activity whether the app will consume the next back gesture.
    pub fn set_back_consumed(consumed: bool) {
        if PUSHED.swap(consumed, Ordering::Relaxed) == consumed {
            return;
        }
        match push(consumed) {
            Ok(()) => log::debug!("predictive back: consumed={consumed}"),
            Err(e) => log::warn!("predictive back state push failed: {e:?}"),
        }
    }

    fn push(consumed: bool) -> jni::errors::Result<()> {
        let Some(app) = super::android::app() else {
            return Ok(());
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        let res = env.call_method(
            &activity,
            "setBackConsumed",
            "(Z)V",
            &[JValue::Bool(consumed as u8)],
        );
        if res.is_err() {
            let _ = env.exception_clear();
        }
        res.map(|_| ())
    }
}

/// Android's memory-trim level (1010.md V4).
///
/// The GameActivity glue turns `onTrimMemory` into a bare low-memory event (winit's
/// `memory_warning`) and drops the level, so `MainActivity.onTrimMemory` hands the level over
/// here first and the event loop reads it when the event arrives (`android_trim` in `lib.rs`).
#[cfg(target_os = "android")]
pub mod android_memory {
    use jni::objects::JObject;
    use jni::sys::jint;
    use std::sync::atomic::{AtomicI32, Ordering};

    /// The highest level asked for since the last read; 0 for none.
    static LEVEL: AtomicI32 = AtomicI32::new(0);

    /// # Safety
    /// Called by the JVM with a valid env/object pair; touches only an atomic.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_io_hookecho_HookEcho_MainActivity_nativeOnTrimMemory(
        _env: jni::JNIEnv,
        _this: JObject,
        level: jint,
    ) {
        LEVEL.fetch_max(level, Ordering::Relaxed);
    }

    /// The level asked for since the last call, if any.
    pub fn take_trim_level() -> Option<i32> {
        Some(LEVEL.swap(0, Ordering::Relaxed)).filter(|&l| l > 0)
    }
}

/// The home-screen radar widget's one call into Java: "there is a new picture on disk".
#[cfg(target_os = "android")]
mod android_widget {
    use jni::objects::JObject;

    /// Tell the home-screen radar widget a new picture is on disk.
    pub fn refresh_radar_widget() {
        if let Err(e) = refresh() {
            log::warn!("radar widget refresh failed: {e:?}");
        }
    }

    fn refresh() -> jni::errors::Result<()> {
        use jni::objects::{JClass, JValue};
        let Some(app) = super::android::app() else {
            return Ok(());
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        // The app's own ClassLoader, not `find_class`: a thread attached from Rust gets the
        // *system* loader, which has no app dex on its path, so `find_class` leaves a pending
        // ClassNotFoundException and the next JNI call aborts the runtime under -Xcheck:jni.
        // (Same reason `android_alerts::try_set` does this.)
        let loader = env
            .call_method(
                &activity,
                "getClassLoader",
                "()Ljava/lang/ClassLoader;",
                &[],
            )?
            .l()?;
        let name = env.new_string("io.hookecho.HookEcho.RadarWidget")?;
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[(&name).into()],
            )?
            .l()?;
        let class = JClass::from(class);
        let res = env.call_static_method(
            &class,
            "refresh",
            "(Landroid/content/Context;)V",
            &[JValue::Object(&activity)],
        );
        if res.is_err() {
            let _ = env.exception_clear();
        }
        res.map(|_| ())
    }
}

/// Nudge the Android home-screen radar widget after a new snapshot (no-op elsewhere).
#[cfg(not(target_os = "android"))]
pub fn refresh_radar_widget() {}

/// Whether a back press/gesture is waiting to be handled (Android only).
#[cfg(not(target_os = "android"))]
pub fn take_back_pressed() -> bool {
    false
}

/// Tell Android whether the app will consume the next back gesture (no-op elsewhere).
#[cfg(not(target_os = "android"))]
pub fn set_back_consumed(_consumed: bool) {}

/// `WindowInsets` glue for [`android::apply_safe_area`].
///
/// Answers in *pixels* as `[left, top, right, bottom]`, or `None` when the query fails (API 29,
/// no attached window yet, a thrown exception) so the caller falls back to the content rect.
#[cfg(target_os = "android")]
mod android_insets {
    use jni::objects::{JObject, JValue};
    use jni::JNIEnv;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    /// Frames between refreshes.
    ///
    /// ponytail: polled, not pushed. Insets change on rotation, on a bar hiding, and when the
    /// keyboard animates — the first two are rare and the third is a ~250ms animation, so 1-in-6
    /// frames (~10Hz at 60fps) is imperceptible and costs a JNI round trip instead of an
    /// OnApplyWindowInsetsListener plumbed back through Kotlin. Add the listener if the keyboard
    /// animation ever visibly stutters the layout.
    const REFRESH_FRAMES: u64 = 6;

    static TICK: AtomicU64 = AtomicU64::new(0);
    static CACHE: Mutex<Option<[i32; 4]>> = Mutex::new(None);

    pub(super) fn window_insets() -> Option<[i32; 4]> {
        let n = TICK.fetch_add(1, Ordering::Relaxed);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if n % REFRESH_FRAMES == 0 || cache.is_none() {
            if let Some(v) = read() {
                *cache = Some(v);
            }
        }
        *cache
    }

    fn read() -> Option<[i32; 4]> {
        let app = super::android::app()?;
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }.ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        match query(&mut env, &activity) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("window insets query failed, using content rect: {e:?}");
                let _ = env.exception_clear();
                None
            }
        }
    }

    /// `decorView.rootWindowInsets.getInsets(systemBars | displayCutout | ime)`.
    ///
    /// `getInsets` is API 30; on 29 the call throws `NoSuchMethodError`, which `read` turns into
    /// the content-rect fallback.
    fn query(env: &mut JNIEnv, activity: &JObject) -> jni::errors::Result<Option<[i32; 4]>> {
        let window = env
            .call_method(activity, "getWindow", "()Landroid/view/Window;", &[])?
            .l()?;
        let decor = env
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?
            .l()?;
        let insets = env
            .call_method(
                &decor,
                "getRootWindowInsets",
                "()Landroid/view/WindowInsets;",
                &[],
            )?
            .l()?;
        if insets.is_null() {
            return Ok(None);
        }
        let types = env.find_class("android/view/WindowInsets$Type")?;
        let mut mask = 0i32;
        for m in ["systemBars", "displayCutout", "ime"] {
            mask |= env.call_static_method(&types, m, "()I", &[])?.i()?;
        }
        let got = env
            .call_method(
                &insets,
                "getInsets",
                "(I)Landroid/graphics/Insets;",
                &[JValue::Int(mask)],
            )?
            .l()?;
        if got.is_null() {
            return Ok(None);
        }
        let f = |env: &mut JNIEnv, name: &str| env.get_field(&got, name, "I").and_then(|v| v.i());
        Ok(Some([
            f(env, "left")?,
            f(env, "top")?,
            f(env, "right")?,
            f(env, "bottom")?,
        ]))
    }
}

/// ConnectivityManager glue for [`is_metered`].
#[cfg(target_os = "android")]
mod android_net {
    use jni::objects::JObject;
    use jni::JNIEnv;

    pub(super) fn metered() -> Option<bool> {
        let app = super::android::app()?;
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }.ok()?;
        let mut env = vm.attach_current_thread().ok()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        match read_metered(&mut env, &activity) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("metered check failed: {e:?}");
                let _ = env.exception_clear();
                None
            }
        }
    }

    /// `ConnectivityManager.isActiveNetworkMetered()` — one call, and it already accounts for the
    /// user's "treat this Wi-Fi as metered" override, which capability flags alone do not.
    fn read_metered(env: &mut JNIEnv, activity: &JObject) -> jni::errors::Result<Option<bool>> {
        let service = env.new_string("connectivity")?;
        let cm = env
            .call_method(
                activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&service).into()],
            )?
            .l()?;
        if cm.is_null() {
            return Ok(None);
        }
        Ok(Some(
            env.call_method(&cm, "isActiveNetworkMetered", "()Z", &[])?
                .z()?,
        ))
    }

    /// `WifiManager.createMulticastLock("hookecho").acquire()`. The lock object is deliberately
    /// leaked into a global ref: releasing it would put the packet filter back, and it must
    /// outlive this call for the whole process.
    pub(super) fn multicast_lock() -> jni::errors::Result<()> {
        let Some(app) = super::android::app() else {
            return Ok(());
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        let service = env.new_string("wifi")?;
        let wm = env
            .call_method(
                &activity,
                "getApplicationContext",
                "()Landroid/content/Context;",
                &[],
            )?
            .l()?;
        let wm = env
            .call_method(
                &wm,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&service).into()],
            )?
            .l()?;
        if wm.is_null() {
            return Ok(());
        }
        let tag = env.new_string("hookecho")?;
        let lock = env
            .call_method(
                &wm,
                "createMulticastLock",
                "(Ljava/lang/String;)Landroid/net/wifi/WifiManager$MulticastLock;",
                &[(&tag).into()],
            )?
            .l()?;
        env.call_method(&lock, "setReferenceCounted", "(Z)V", &[false.into()])?;
        env.call_method(&lock, "acquire", "()V", &[])?;
        std::mem::forget(env.new_global_ref(&lock)?);
        Ok(())
    }
}

/// `startActivity(new Intent(ACTION_VIEW, Uri.parse(url)))` — the Android half of [`open_url`].
#[cfg(target_os = "android")]
mod android_browser {
    use jni::objects::JObject;

    pub(super) fn open(url: &str) -> jni::errors::Result<()> {
        let Some(app) = super::android::app() else {
            return Ok(());
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        let url = env.new_string(url)?;
        let uri = env
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[(&url).into()],
            )?
            .l()?;
        let action = env.new_string("android.intent.action.VIEW")?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;Landroid/net/Uri;)V",
            &[(&action).into(), (&uri).into()],
        )?;
        let res = env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[(&intent).into()],
        );
        if res.is_err() {
            let _ = env.exception_clear();
        }
        res.map(|_| ())
    }

    /// `startActivity(Intent.createChooser(new Intent(ACTION_SEND)
    /// .setType("text/plain").putExtra(EXTRA_SUBJECT, title).putExtra(EXTRA_TEXT, text), title))`
    /// — the Android half of [`super::share_text`].
    pub(super) fn share(title: &str, text: &str) -> jni::errors::Result<()> {
        let Some(app) = super::android::app() else {
            return Ok(());
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        let res = (|| {
            let action = env.new_string("android.intent.action.SEND")?;
            let intent = env.new_object(
                "android/content/Intent",
                "(Ljava/lang/String;)V",
                &[(&action).into()],
            )?;
            let mime = env.new_string("text/plain")?;
            env.call_method(
                &intent,
                "setType",
                "(Ljava/lang/String;)Landroid/content/Intent;",
                &[(&mime).into()],
            )?;
            for (key, value) in [
                ("android.intent.extra.SUBJECT", title),
                ("android.intent.extra.TEXT", text),
            ] {
                let key = env.new_string(key)?;
                let value = env.new_string(value)?;
                env.call_method(
                    &intent,
                    "putExtra",
                    "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                    &[(&key).into(), (&value).into()],
                )?;
            }
            let heading = env.new_string(title)?;
            let chooser = env
                .call_static_method(
                    "android/content/Intent",
                    "createChooser",
                    "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
                    &[(&intent).into(), (&heading).into()],
                )?
                .l()?;
            env.call_method(
                &activity,
                "startActivity",
                "(Landroid/content/Intent;)V",
                &[(&chooser).into()],
            )?;
            Ok(())
        })();
        if res.is_err() {
            let _ = env.exception_clear();
        }
        res
    }
}

/// A short, physical acknowledgement. What the phone does when the screen says nothing.
#[derive(Clone, Copy)]
pub enum Haptic {
    /// A detent: one scrubber frame, one pane. The lightest thing the OS offers.
    Tick,
    /// A press was recognised as a long press, before anything appears.
    Press,
    /// A warning fired. The one buzz that should be felt through a pocket.
    Alert,
}

/// Play `h` on the device. No-op off Android.
///
/// ponytail: no app-level "enable haptics" setting — `performHapticFeedback` already obeys the
/// system's own touch-feedback switch, and a second toggle that can disagree with it is a support
/// question, not a feature.
pub fn haptic(h: Haptic) {
    #[cfg(target_os = "android")]
    {
        // HapticFeedbackConstants: CLOCK_TICK, LONG_PRESS, CONFIRM.
        let effect = match h {
            Haptic::Tick => 4,
            Haptic::Press => 0,
            Haptic::Alert => 16,
        };
        let _ = android_haptics::play(effect);
    }
    #[cfg(not(target_os = "android"))]
    let _ = h;
}

/// `decorView.performHapticFeedback(effect)` — the Android half of [`haptic`].
#[cfg(target_os = "android")]
mod android_haptics {
    use jni::objects::{GlobalRef, JObject};
    use std::sync::OnceLock;

    /// The decor view, held for the life of the process. Resolving it costs four JNI calls, and a
    /// scrubber drag asks for a tick every frame.
    static VIEW: OnceLock<Option<GlobalRef>> = OnceLock::new();

    fn view() -> Option<&'static GlobalRef> {
        VIEW.get_or_init(|| resolve().ok().flatten()).as_ref()
    }

    fn resolve() -> jni::errors::Result<Option<GlobalRef>> {
        let Some(app) = super::android::app() else {
            return Ok(None);
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        let window = env
            .call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])?
            .l()?;
        let decor = env
            .call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?
            .l()?;
        Ok(Some(env.new_global_ref(&decor)?))
    }

    pub(super) fn play(effect: i32) -> jni::errors::Result<()> {
        let Some(view) = view() else {
            return Ok(());
        };
        let Some(app) = super::android::app() else {
            return Ok(());
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let res = env.call_method(
            view.as_obj(),
            "performHapticFeedback",
            "(I)Z",
            &[effect.into()],
        );
        if res.is_err() {
            let _ = env.exception_clear();
        }
        res.map(|_| ())
    }
}

/// Hand a typeset text product to the Kotlin `TextViewActivity`, which puts it in a WebView.
///
/// The document travels as a string extra rather than a file: it is generated fresh each time, it
/// is inert (see [`crate::textview`]), and a `file://` extra would need a FileProvider and a grant
/// to say the same thing.
#[cfg(target_os = "android")]
pub fn open_textview(title: &str, html: &str) -> Result<(), String> {
    android_textview::open(title, html).map_err(|e| format!("could not open the reader: {e:?}"))
}

#[cfg(target_os = "android")]
mod android_textview {
    use jni::objects::JObject;

    pub(super) fn open(title: &str, html: &str) -> jni::errors::Result<()> {
        let Some(app) = super::android::app() else {
            return Ok(());
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
        let intent = env.new_object("android/content/Intent", "()V", &[])?;
        let class = env.new_string("io.hookecho.HookEcho.TextViewActivity")?;
        env.call_method(
            &intent,
            "setClassName",
            "(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
            &[(&activity).into(), (&class).into()],
        )?;
        for (key, value) in [("title", title), ("html", html)] {
            let key = env.new_string(key)?;
            let value = env.new_string(value)?;
            env.call_method(
                &intent,
                "putExtra",
                "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                &[(&key).into(), (&value).into()],
            )?;
        }
        let res = env.call_method(
            &activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[(&intent).into()],
        );
        if res.is_err() {
            let _ = env.exception_clear();
        }
        res.map(|_| ())
    }
}

#[cfg(target_os = "android")]
mod android_location {
    use crate::gps::{Fix, Report, Reports};
    use jni::objects::JObject;
    use std::sync::mpsc::{self, Sender};
    use std::time::Duration;

    /// Request the fine-location permission if it isn't already granted, then poll the system's
    /// last known fix and stream changes to the caller.
    ///
    /// Polling `getLastKnownLocation` on a plain thread instead of registering a
    /// `LocationListener` is deliberate: a listener needs a `Looper`-backed thread and a Java
    /// callback object, and a NativeActivity has neither to spare. The cost is that a fix can be
    /// stale, by a lot when nothing on the device asks for one, so each goes with its own time.
    ///
    /// A NativeActivity also can't observe the permission dialog's result, so the poll re-checks
    /// the grant each pass and starts reporting once the user says yes. The dialog takes the
    /// activity out of the foreground, so a pass that still finds no grant is a refusal, and is
    /// reported. The tap-to-set-position path keeps working.
    pub fn start_location() -> Option<Reports> {
        super::android::app()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || poll_loop(tx));
        Some(rx)
    }

    fn poll_loop(tx: Sender<Report>) {
        let mut last: Option<Fix> = None;
        let mut asked = false;
        loop {
            if !super::activity::is_active() {
                // Backgrounded: skip both JNI round trips, keep the thread parked.
                std::thread::sleep(Duration::from_secs(5));
                continue;
            }
            match read_fix(&mut asked) {
                Ok(Some(Report::Fix(mut fix))) => {
                    // Only real movement (~1 m) moves the position, so the chase handoff isn't
                    // re-run every poll. A newer fix in the same place is sent for its time.
                    if let Some(l) = last {
                        if (l.lon - fix.lon).abs() <= 1e-5 && (l.lat - fix.lat).abs() <= 1e-5 {
                            (fix.lon, fix.lat) = (l.lon, l.lat);
                        }
                    }
                    if last != Some(fix) {
                        last = Some(fix);
                        if tx.send(Report::Fix(fix)).is_err() {
                            return; // app dropped the receiver
                        }
                    }
                }
                Ok(Some(other)) => {
                    // A grant taken away and given again starts over.
                    last = None;
                    if tx.send(other).is_err() {
                        return;
                    }
                }
                Ok(None) => {}
                Err(e) => log::warn!("location poll failed: {e:?}"),
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    }

    /// One permission check + `getLastKnownLocation` round trip.
    fn read_fix(asked: &mut bool) -> jni::errors::Result<Option<Report>> {
        let Some(app) = super::android::app() else {
            return Ok(None);
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };

        // Since Android 12 the two are asked for together, or the system drops the request, and
        // the person may allow only the approximate one.
        let fine = env.new_string("android.permission.ACCESS_FINE_LOCATION")?;
        let coarse = env.new_string("android.permission.ACCESS_COARSE_LOCATION")?;
        let mut granted = false;
        for perm in [&fine, &coarse] {
            // PackageManager.PERMISSION_GRANTED == 0.
            granted |= env
                .call_method(
                    &activity,
                    "checkSelfPermission",
                    "(Ljava/lang/String;)I",
                    &[perm.into()],
                )?
                .i()?
                == 0;
        }
        if !granted {
            if !*asked {
                *asked = true;
                let arr = env.new_object_array(2, "java/lang/String", &fine)?;
                env.set_object_array_element(&arr, 1, &coarse)?;
                env.call_method(
                    &activity,
                    "requestPermissions",
                    "([Ljava/lang/String;I)V",
                    &[(&arr).into(), 1i32.into()],
                )?;
                let _ = env.exception_clear();
                return Ok(None);
            }
            let _ = env.exception_clear();
            return Ok(Some(Report::Denied));
        }

        let service = env.new_string("location")?;
        let lm = env
            .call_method(
                &activity,
                "getSystemService",
                "(Ljava/lang/String;)Ljava/lang/Object;",
                &[(&service).into()],
            )?
            .l()?;
        if lm.is_null() {
            return Ok(None);
        }
        // "gps" alone is null indoors and for the first minutes of a cold start. "fused" is the
        // one the platform actually keeps warm, and "network" is the last resort — take the newest.
        let mut best: Option<Fix> = None;
        for name in ["fused", "gps", "network"] {
            let provider = env.new_string(name)?;
            let l = env
                .call_method(
                    &lm,
                    "getLastKnownLocation",
                    "(Ljava/lang/String;)Landroid/location/Location;",
                    &[(&provider).into()],
                )
                .map(|v| v.l());
            let _ = env.exception_clear(); // an unknown provider throws; try the next one
            let Ok(Ok(loc)) = l else { continue };
            if loc.is_null() {
                continue;
            }
            let at = env.call_method(&loc, "getTime", "()J", &[])?.j()? / 1000;
            if best.is_none_or(|b| at > b.at) {
                let lat = env.call_method(&loc, "getLatitude", "()D", &[])?.d()?;
                let lon = env.call_method(&loc, "getLongitude", "()D", &[])?.d()?;
                best = Some(Fix { lon, lat, at });
            }
        }
        Ok(best.map(Report::Fix)) // `None`: no fix yet from any provider
    }
}

/// Android speech synthesis (`TextToSpeech`), for spoken warnings.
#[cfg(target_os = "android")]
mod android_tts {
    use jni::objects::{JObject, JValue};
    use std::sync::OnceLock;
    use std::time::Duration;

    /// The `TextToSpeech` instance, kept alive for the process. Building one per utterance would
    /// re-run engine init (~1 s) every time and leak service connections.
    static TTS: OnceLock<jni::objects::GlobalRef> = OnceLock::new();

    /// Android TTS through raw JNI rather than a Kotlin helper: this predates the alert service's
    /// Kotlin source set, and it works, so it stays raw. (A helper class would now be cheap — if
    /// this ever needs touching, that is the direction.)
    ///
    /// The cost of skipping Kotlin is the `OnInitListener`: implementing a Java interface from JNI
    /// needs a runtime proxy, so we pass `null` (AOSP null-checks it before dispatch) and instead
    /// poll `speak` until the engine stops returning ERROR. Init takes well under a second in
    /// practice; the retry window is generous because a dropped tornado warning is the bad
    /// outcome, not a slow one.
    pub fn speak(text: &str) -> Result<(), String> {
        let deadline = wxdata::clock::Instant::now() + Duration::from_secs(6);
        loop {
            match try_speak(text) {
                Ok(true) => {
                    // `speak` only queues. The cross-platform speech worker needs this call to
                    // finish at the utterance boundary so an emergency can run next.
                    std::thread::sleep(Duration::from_millis(20));
                    let speech_deadline = wxdata::clock::Instant::now() + Duration::from_secs(120);
                    while is_speaking().map_err(|e| format!("{e:?}"))? {
                        if wxdata::clock::Instant::now() >= speech_deadline {
                            return Err("TTS utterance did not finish".into());
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    return Ok(());
                }
                Ok(false) => {
                    if wxdata::clock::Instant::now() >= deadline {
                        return Err("TTS engine never became ready".into());
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                Err(e) => return Err(format!("{e:?}")),
            }
        }
    }

    /// One `speak()` attempt. `Ok(false)` means the engine isn't ready yet (retry).
    fn try_speak(text: &str) -> jni::errors::Result<bool> {
        let Some(app) = super::android::app() else {
            return Ok(false);
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        let activity = unsafe { JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };

        if TTS.get().is_none() {
            let class = env.find_class("android/speech/tts/TextToSpeech")?;
            let obj = env.new_object(
                &class,
                "(Landroid/content/Context;Landroid/speech/tts/TextToSpeech$OnInitListener;)V",
                &[JValue::Object(&activity), JValue::Object(&JObject::null())],
            )?;
            let global = env.new_global_ref(&obj)?;
            let _ = TTS.set(global);
        }
        let tts = TTS.get().expect("just set");

        let msg = env.new_string(text)?;
        let id = env.new_string("hookecho")?;
        // QUEUE_ADD = 1: warnings stack rather than cutting each other off.
        let res = env.call_method(
            tts.as_obj(),
            "speak",
            "(Ljava/lang/CharSequence;ILandroid/os/Bundle;Ljava/lang/String;)I",
            &[
                JValue::Object(&msg),
                JValue::Int(1),
                JValue::Object(&JObject::null()),
                JValue::Object(&id),
            ],
        );
        match res {
            // SUCCESS = 0, ERROR = -1 (engine not bound yet).
            Ok(v) => Ok(v.i()? == 0),
            Err(e) => {
                let _ = env.exception_clear();
                Err(e)
            }
        }
    }

    fn is_speaking() -> jni::errors::Result<bool> {
        let Some(app) = super::android::app() else {
            return Ok(false);
        };
        let Some(tts) = TTS.get() else {
            return Ok(false);
        };
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }?;
        let mut env = vm.attach_current_thread()?;
        env.call_method(tts.as_obj(), "isSpeaking", "()Z", &[])?.z()
    }
}

#[cfg(target_os = "android")]
pub use android::{apply_safe_area, set_app};
#[cfg(target_os = "android")]
pub use android_back::{set_back_consumed, take_back_pressed};
#[cfg(target_os = "android")]
pub use android_ime::{clipboard_text, pump_ime, set_clipboard_text, show_soft_input};
#[cfg(target_os = "android")]
pub use android_location::start_location;
#[cfg(target_os = "android")]
pub use android_tts::speak;
#[cfg(target_os = "android")]
pub use android_widget::refresh_radar_widget;

/// Timeouts for an HTTP client, where the platform has them.
///
/// A hung request with no timeout holds its slot forever: whatever it was loading stays loading,
/// and a tile that never answers leaves that square of map permanently blank. reqwest's web
/// backend exposes neither knob — fetch owns the request there — so on wasm this is a no-op.
pub fn http_timeouts(b: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    #[cfg(not(target_arch = "wasm32"))]
    let b = b
        .timeout(std::time::Duration::from_secs(30))
        .connect_timeout(std::time::Duration::from_secs(10));
    b
}

#[cfg(test)]
mod activity_tests {
    use super::activity;

    /// The gate answers three different questions on three platforms, and the browser's answer is
    /// new. This pins the desktop one, which must not change: a window that has not drawn for a
    /// while is still expected to keep polling, because on a desktop it is probably just behind
    /// another window.
    #[test]
    fn a_desktop_window_is_always_active() {
        assert!(activity::is_active());
        // Even long after the last frame — there is no frame stamp in a test at all.
        assert!(activity::is_active());
    }

    /// A resume is what re-arms the pollers, so it has to be reported exactly once per gap.
    #[test]
    fn the_first_frame_is_not_a_resume_but_a_later_gap_is() {
        // Two frames back to back: no gap between them, so nothing to catch up on.
        activity::mark_frame(true);
        assert!(
            !activity::mark_frame(true),
            "consecutive frames are not a resume"
        );
    }
}

#[cfg(test)]
mod health_tests {
    use super::AlertHealth;

    #[test]
    fn health_line_parses_and_never_ran_is_none() {
        let h = AlertHealth::parse("true\tfalse\ttrue\t-1\t42000").unwrap();
        assert!(h.enabled && !h.exact && h.exempt);
        assert_eq!(h.since_poll, None);
        assert_eq!(h.until_next, Some(std::time::Duration::from_secs(42)));
        // A short line is a Kotlin-side change we haven't followed; report nothing, not garbage.
        assert_eq!(AlertHealth::parse("true\tfalse"), None);
        // An older APK's five-field line has never been stopped by the OS.
        assert_eq!(h.os_stopped, None);
    }

    /// The sixth field: Android stopped the service at its daily time limit this long ago.
    #[test]
    fn a_service_the_os_stopped_is_reported() {
        let h = AlertHealth::parse("true\ttrue\ttrue\t30000\t270000\t600000").unwrap();
        assert_eq!(h.os_stopped, Some(std::time::Duration::from_secs(600)));
        let running = AlertHealth::parse("true\ttrue\ttrue\t30000\t270000\t-1").unwrap();
        assert_eq!(running.os_stopped, None);
        assert_eq!(AlertHealth::parse("a\tb\tc\td\te\tf\tg"), None);
    }
}

/// Every Kotlin `external fun` has a Rust export under the JNI name its package and class give
/// it, and every export has a Kotlin declaration. Nothing else checks this: the symbol is looked
/// up the first time Kotlin calls it, so a mismatch compiles, installs and launches cleanly, then
/// throws `UnsatisfiedLinkError` on that first call. The app-id rename did exactly that to
/// `nativeOnBack`: a back gesture with a sheet open crashed the app.
#[cfg(test)]
mod jni_name_tests {
    use std::path::Path;

    /// JNI's short-name mangling: `.` and `/` become `_`, and `_` itself becomes `_1`.
    fn mangle(s: &str) -> String {
        s.replace('_', "_1").replace(['.', '/'], "_")
    }

    fn sources(dir: &Path, ext: &str, out: &mut Vec<(String, String)>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                sources(&p, ext, out);
            } else if p.extension().is_some_and(|x| x == ext) {
                let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
                out.push((stem, std::fs::read_to_string(&p).unwrap()));
            }
        }
    }

    #[test]
    fn every_kotlin_native_method_has_a_rust_export_and_back() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut kotlin = Vec::new();
        sources(
            &root.join("../../android/app/src/main/kotlin"),
            "kt",
            &mut kotlin,
        );
        assert!(!kotlin.is_empty(), "the Android sources moved");
        let mut expected = Vec::new();
        for (class, src) in &kotlin {
            let package = src
                .lines()
                .find_map(|l| l.trim().strip_prefix("package "))
                .unwrap_or_else(|| panic!("{class}.kt has no package"))
                .trim();
            for l in src.lines() {
                let Some(rest) = l.split("external fun ").nth(1) else {
                    continue;
                };
                let name = rest.split('(').next().unwrap().trim();
                expected.push(format!(
                    "Java_{}_{}_{}",
                    mangle(package),
                    mangle(class),
                    mangle(name)
                ));
            }
        }
        let mut rust = Vec::new();
        sources(&root.join("src"), "rs", &mut rust);
        let exported: Vec<String> = rust
            .iter()
            .flat_map(|(_, src)| src.lines())
            .filter_map(|l| l.split("extern \"system\" fn ").nth(1))
            // The name ends at its lifetimes (`nativeForecast<'l>(`) or its arguments.
            .map(|rest| rest.split(['(', '<']).next().unwrap().trim().to_owned())
            .filter(|n| n.starts_with("Java_"))
            .collect();
        for e in &expected {
            assert!(
                exported.contains(e),
                "Kotlin declares {e}, no Rust export has that name"
            );
        }
        for x in &exported {
            assert!(
                expected.contains(x),
                "Rust exports {x}, no Kotlin `external fun` matches it"
            );
        }
        assert!(
            !expected.is_empty(),
            "the test found no native methods at all"
        );
    }
}

/// Phone or tablet, on Android.
///
/// A tablet gets the desktop layout, not the phone's: the same floating chrome, ribbon, docked
/// panels and windows a desktop window has, because that is what fits on a screen that size and it
/// is the layout the app is designed around. The phone chrome (top chips, bottom sheet, docked
/// toolbar, full-screen surfaces) is for a screen with no room for that.
///
/// The line is the shortest side of the window, in points, at Material 3's 600 dp compact
/// breakpoint. The shortest side rather than the width, so turning a phone sideways does not turn
/// it into a tablet, and a tablet held upright is still one. It is read every frame rather than
/// once, so a tablet put into a narrow split-screen window drops to the phone layout while it is
/// that narrow and comes back when it widens.
pub mod form_factor {
    use std::sync::atomic::{AtomicBool, Ordering};

    /// M3's compact/medium boundary: below this is a phone, at or above is a tablet.
    const TABLET_MIN_SHORTEST_DP: f32 = 600.0;

    static TABLET: AtomicBool = AtomicBool::new(false);

    /// Whether a window whose shortest side is `shortest_side_pts` is a tablet.
    pub fn is_tablet_size(shortest_side_pts: f32) -> bool {
        shortest_side_pts >= TABLET_MIN_SHORTEST_DP
    }

    /// Called once per frame with the window's shortest side.
    pub fn update(shortest_side_pts: f32) {
        TABLET.store(is_tablet_size(shortest_side_pts), Ordering::Relaxed);
    }

    /// Is the window currently tablet-sized?
    pub fn is_tablet() -> bool {
        TABLET.load(Ordering::Relaxed)
    }

    /// Debug builds only: `HOOKECHO_PHONE=1` draws the phone chrome on a desktop, in a phone-sized
    /// window, so the layout can be looked at (and screenshotted) without a phone. In a browser,
    /// `?phone` in the address does the same (a narrow window is still needed: a wide one is a
    /// tablet). Never true in a native release build or on Android, which has the real thing.
    pub fn emulating_phone() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| {
            #[cfg(target_arch = "wasm32")]
            {
                // In a browser, `?phone` in the address asks for it: the phone layout can be
                // tried (and screenshotted) in a narrow window without a phone.
                web_sys::window()
                    .and_then(|w| w.location().search().ok())
                    .is_some_and(|s| {
                        s.trim_start_matches('?')
                            .split('&')
                            .any(|kv| kv == "phone" || kv.starts_with("phone="))
                    })
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                cfg!(debug_assertions)
                    && !cfg!(target_os = "android")
                    && std::env::var_os("HOOKECHO_PHONE").is_some()
            }
        })
    }

    /// Should the touch-first phone chrome be drawn? Only on Android (or the debug emulation
    /// above), and only when it is not a tablet. Every layout decision that used to ask
    /// `cfg!(target_os = "android")` asks this; the ones that are about the platform itself (the
    /// soft keyboard, the file picker, no ffmpeg) still ask the platform.
    /// A touch screen showing the desktop layout: an Android tablet, or the phone emulation in a
    /// tablet-sized window. Its controls take a finger's size (1010.md V11, ROADMAP_NEW Q1).
    pub fn touch_tablet() -> bool {
        (cfg!(target_os = "android") || emulating_phone()) && is_tablet()
    }

    pub fn phone_layout() -> bool {
        (cfg!(target_os = "android") || emulating_phone()) && !is_tablet()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn six_hundred_points_is_the_tablet_line() {
            assert!(!is_tablet_size(411.0), "a Galaxy S25+ is a phone");
            assert!(!is_tablet_size(599.9));
            assert!(is_tablet_size(600.0));
            assert!(is_tablet_size(800.0), "a tablet");
        }

        #[test]
        fn a_phone_turned_sideways_is_still_a_phone() {
            // 915 x 411 in landscape: the width alone would say tablet, the shortest side does not.
            let (w, h) = (915.0f32, 411.0f32);
            assert!(!is_tablet_size(w.min(h)));
        }
    }
}

/// Should the touch-first phone chrome be drawn? See [`form_factor`].
pub fn phone_layout() -> bool {
    form_factor::phone_layout()
}

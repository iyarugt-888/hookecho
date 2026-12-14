# Wear OS app: evidence

The app and how to use it: [`android/wear/README.md`](../../../android/wear/README.md).

| Check | Platform | Commit | Result |
| --- | --- | --- | --- |
| Rust lite raster (host) | Linux container | `85e4844e` | **passed**: `cargo test -p hookecho-lite`, 5 tests, including a real N0G product (values in ±64 m/s, folds and gaps read as such, junk refused) and an off-centre view whose radar pixel and centre distance check out |
| Rust lite raster (Android) | cross-compiled, NDK r26d | `85e4844e` | **built**: `libhookecho_lite.so` for arm64-v8a (436 KB) and armeabi-v7a (316 KB), 10 JNI exports each; clippy clean for `aarch64-linux-android` |
| Watch logic | JVM (Gradle, AGP 8.5.2) | `85e4844e` | **passed**: `WearLogicTest`, 8 tests |
| Watch screens | Paparazzi / layoutlib, 456 px round at 2× | `85e4844e` | **rendered**: map, settings and site picker (below). The map is a real KATX N0B scan (2026-12-09 17:27:21Z, strongest 42.5 dBZ in view) over real USGS topo tiles |
| Release APK | Gradle `:wear:assembleRelease` | `85e4844e` | **built**: 3.6 MB after R8, both ABIs' `.so`, the site registry in assets; JNI class and method names kept |
| Bucket site codes | live Unidata bucket | `85e4844e` | **checked**: every four-letter site drops its first letter (TLX, HMO, GUA, JUA have keys; PHKI, TJUA as written have none). This fixed the lite web page too, which showed nothing for Alaska, Hawaii, Guam or Puerto Rico |
| Reported on a watch (2026-12-10): blank after zooming, no radar until a site change, settings ignore the crown | user's watch, CI build before `d174a303` | — | **fixed in code, not yet re-run on the watch**. Causes: (1) the map's "new data" counter lived in the map screen, so coming back from the settings found the scans already held, `load()` said "nothing changed" and nothing was drawn; a first load that found the link still waking waited two minutes. Now the screen renders whatever is held on entry and retries every 15 s until the first scans arrive. (2) Every re-render after a zoom decoded every scan again (seconds on a watch); decoding now happens once per new scan and a zoom only re-rasterises. A new zoom level's tiles were black until fetched; the nearest held coarser tile now stands in. (3) The scaling list had no rotary handler; it now takes the crown and focus |
| Watch logic | JVM | `d174a303` | **passed**: `WearLogicTest`, 13 tests: location modes, real WA NWS alerts with polygon, direction text, tile fallback, snapshot with alert |
| Watch screens | Paparazzi | `d174a303` | **rendered**: location rows, warning polygon (real Mason County Flood Warning, 2026-12-10), alerts list (below) |
| Watch, car and lite page: correlation coefficient (N0C) | Linux container (JVM, host Rust) | `0dea5c68` | **passed**: `cargo test -p hookecho-lite -p nexrad-level3` (the N0C scale and offset decoded from the product's threshold halfwords; the CC table baked from RHO.pal), `WearLogicTest` (product stepping, the old velocity switch migrating, `CC 0.97` readings, an N0C listing URL), `CarLogicTest`; `:wear:assembleRelease` and `:app:assembleRelease` built. A real KTLX N0C scan (2026-12-10 07:30:23Z, now `crates/nexrad-level3/tests/data/n0c_tlx.l3`) decodes to CC 0.21–1.05 over 26,206 pixels of a 456 px view. Not yet seen on a watch |
| Watch: precipitation type (N0H), tilts, colour legend, range rings, frame stepping, warning notifications | Linux container (JVM, host Rust) | this commit | **passed**: `cargo test -p hookecho-lite` (a real KTLX N0H scan, 2026-12-10 19:16:50Z, now `crates/nexrad-level3/tests/data/n0h_tlx.l3`, reads class codes and paints each class; legends span each product's range), `WearLogicTest` (tilt codes N0–N3 clamped per product, class names in readings, tilt in the caption, each new warning notified once and ended ones forgotten), `CarLogicTest`; `:wear:assembleRelease` and `:auto:assembleRelease` built. Not yet seen on a watch: the notification buzz, the POST_NOTIFICATIONS prompt and the legend's legibility need the Pixel Watch run |
| Watch: crown on every screen, storms list, Go to, alert on map | Linux container (JVM) | this commit | **passed**: `WearLogicTest` (crown detents: one step a detent, slow turns kept, a reversal answers at once; storms list puts TVS then mesocyclones first, then cells nearest, and names the one whose track reaches you, from the real KTLX NST text; a warning centres on its polygon, a zone alert has no place), `CarLogicTest`; `:wear:assembleRelease` built. Map: crown zooms while playing (tick each half level) and steps frames when paused (ends stop, tick each frame), caption tap swaps; settings, sites, alerts, alert text and storms lists all crown-scroll with a tick an item. Not yet felt on a watch: the tick strength and the 70 px a frame detent need the Pixel Watch run |
| Watch and car: storm tops, VIL, rain last hour and storm total; elevation angle; product picker | Linux container (JVM, host Rust) | this commit | **passed**: `cargo test -p hookecho-lite` (real KTLX EET, DVL, DAA and DTA of 2026-12-13 23:08:11Z, now `crates/nexrad-level3/tests/data/{eet,dvl,daa,dta}_tlx.l3`: each paints and reads inside its range; the 1 km tops and VIL reach past 150 km while the 0.25 km rain products stay inside 230 km; volume products carry no elevation, N0G reads its 0.5° tilt), clippy host and aarch64-linux-android clean; `WearLogicTest` (volume codes ignore tilts, readings and tile numbers in kft, kg/m², inches; the picker holds every product once and opens centred on the current one; the caption names the angle); `CarLogicTest`; `:wear:assembleRelease` and `:app:assembleRelease` (carrying the car library) built. Not yet seen on a watch |
| Phone → watch companion relay: tornado ID, debris signatures, couplets | Linux container (host Rust, JVM) | this commit | **passed**: `relay_tests` (payload carries site, volume time, angle and the full app's detections; a change goes at once, an unchanged payload only every 5 min), `cargo check -p hookecho --target aarch64-linux-android`; `WearLogicTest` (a payload in the phone's format parses into marks, most serious first; stale after 15 min; the buzz comes once an episode, again only for worse or after 30 quiet minutes, never for a couplet or far away); `:wear:assembleRelease`, `:app:assembleRelease` built. **Not yet run on a paired phone and watch**: the Data Layer link itself needs the Pixel Watch and the phone, both installed from the same CI signing key |
| Watch: newest scan first, parallel downloads off the lock; bezel loop arc; Same as phone site | Linux container (JVM) | this commit | **passed**: `WearLogicTest` (Same as phone picks the phone's site and falls back to the nearest when the phone is quiet); `:wear:assembleRelease` built. The load path itself (network outside the radar lock, newest scan first, the rest three at a time, an overtaken load discarded) runs only on the device: not yet timed on the watch |
| Watch and car: storm cell tracks (NST) | Linux container (JVM, host Rust) | `3fae5889` | **passed**: the SCIT `STORM POSITION/FORECAST` parser now lives in `nexrad-level3::scit` (shared with the desktop); on a real KTLX NST (2020-03-31 00:02:54Z) it gives all nine moving cells over two table pages their tracks and skips the new one. `hookecho-lite::storms` places cells and tracks in latitude/longitude (G9 within 0.02° of its table position) and its text reaches the watch's `StormCells.parse` unchanged (`WearLogicTest`); the cell whose track reaches a point and when, the tap readout, the tile line and the car's pane row are unit-tested. `:wear:assembleRelease` and `:app:assembleRelease` built. Live check, 2026-12-10 ~07:45Z: the newest NST from TBW, JAX, MLB, AMX and TLX all decode (TLX, a clear night, has no cells); one storm west of Gainesville, FL is tracked by two radars, JAX's Q0 at 29.217, −82.490 heading 063° at 32 kt and MLB's K2 at 29.199, −82.431 heading 068° at 46 kt, positions about 6 km apart. Not yet seen on a watch or in a car |
| Watch and car: rotation detections (NMD) | Linux container (JVM, host Rust) | `ce426cde` | **passed**: `hookecho-lite::storms::detections` reads the real KTLX NMD fixture's one MDA at (117.5, 31.0) km as 35.605, −95.978; the watch parses it (`WearLogicTest`), names a TVS within 40 km ahead of a cell's track on the tile (`TVS 11 km N`) and leaves a mesocyclone off it; the car's pane does the same (`CarLogicTest`). The map draws a TVS as a red triangle and a mesocyclone as a yellow ring, and a tap names it. Not yet seen on a watch or in a car, and no live TVS was available to check |
| Pixel Watch 4 (45 mm), physical | — | — | **not run**: no watch available to this session |
| Wear OS emulator | — | — | **not run**: no KVM in this container |
| Tile and complication on a watch face | — | — | **not run**: they need a watch or an emulator |

Map: drag pans, the crown zooms, a tap reads the gate:

![map](map.png)

Radar settings and site picker. On the watch these are scaling, crown-scrollable lists; the
renders use the same rows in a plain column, because a single layoutlib frame never runs the
scaling list's first scroll:

![settings](settings.png) ![sites](sites.png)

Location (Automatic / Set by hand / Off, map centre, fresh fix), a warning polygon with the
alert button filled in its colour because it covers "you", and the alerts list:

![location](location.jpg) ![warning polygon](warning-polygon.jpg) ![alerts](alerts.jpg)

The tile picker's preview, made from the same scan and tiles. Its number is illustrative:

![tile preview](tile-preview.png)


## Phone companion relay

HookEcho on the phone runs the full detectors (debris signatures, rotation couplets, tornado ID). While it is open, it sends what they found on the active pane to the watch:

1. Rust (`crates/hookecho/src/app/local_api.rs`, `tick_watch_relay`) builds the same detections JSON the local API serves, checks every 2 s, and on a change (or every 5 min) calls `platform::send_to_watch`. Settings › *Send detections to my watch* (Android, on by default).
2. `android/app/.../WatchRelay.kt` puts it on the Wearable Data Layer as the data item `/hookecho/detections` (Bluetooth or Wi-Fi via Google Play services; the latest item reaches a watch that reconnects).
3. `android/wear/.../RelayListener.kt` receives it even with the watch app closed: stores it (`Relay`), buzzes for a tornado verdict of *likely* or worse or a debris signature within 40 km (`RelayAlarm`), and refreshes the tile.
4. The watch map draws the marks (diamond by tier, white triangle for debris, ring for a couplet); a tap reads them; the storms list shows them first; the tile names the nearest serious one; Settings › *Phone companion* shows the link state.

Requirements and limits: the Data Layer links only apps with the same package name and signing key, so the watch app's `applicationId` is now `io.hookecho.HookEcho` (a watch with the old `io.hookecho.HookEcho.wear` build installed keeps it as a separate app; uninstall it). Both APKs must come from the same CI keystore. Detections flow only while HookEcho runs on the phone and only for what its active pane shows; the watch drops them after 15 minutes without a new relay.

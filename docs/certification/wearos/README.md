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
| Watch: crown through the activity, faster phone link, more phone features | Linux container (host Rust, JVM) | this commit | **passed**: `relay_tests` (the payload now carries the phone's view: product, centre, live), `WearLogicTest` (the view parses and an older payload without it still does; *Phone shows* text; detection counts; the goto link back to the phone), `:wear:assembleRelease`, `:app:assembleRelease` built. Changes: the crown reaches every list from the activity's rotary events, so it no longer depends on a list holding focus (the cause of settings not scrolling); the phone repaints every 2 s while the relay is on, so a new detection goes within seconds instead of at the next touch; the watch reads the latest relay from the Data Layer when it opens and on *Phone link* tap. New in Settings › Phone: what the phone shows, detection counts (tap for the storms list), *Follow phone's map*, *Show phone's view*, *Open this map on phone* (the phone opens HookEcho at the watch's site and centre). Not yet run on a paired phone and watch |
| Phone graphs on the watch: HRRR and model forecasts, storm cell trends | Linux container (host Rust, JVM, Paparazzi) | this commit | **passed**: `watch_link` tests (a request reads each product for each model, the phone's models included, at most 8 lines; the forecast payload carries each line in the phone's display units with gaps kept; the cell payload ranks by severity and carries every attribute and trend sample), `cargo check -p hookecho --target aarch64-linux-android`, wasm unchanged; `WearLogicTest` (both payloads parse; chart arithmetic; the same ask gets the same id), `forecastChartFromThePhone` and `phoneCellConsole` rendered; and a contract test across both apps: the payloads the phone's Rust code writes are the fixture files the watch's parser reads (`android/wear/src/test/resources/phone_*.json`, checked byte for byte on the Rust side), and the request the watch's code sends is a file the Rust parser reads; `:wear:assembleRelease`, `:app:assembleRelease` built. **Not yet run on a paired phone and watch**, and the forecast needs HookEcho open on the phone |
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

### The phone's graphs

The watch shows the phone's forecast and storm-cell graphs, drawn from the numbers the phone read, with the crown reading them:

- **HRRR forecast** (Settings › Go to › *HRRR forecast*): the watch asks the phone (`/hookecho/forecast-request` message → `WatchRequests.kt` → `watch_forecast.txt`) for the HRRR at my location (or the map's centre) over 24 h, 48 h or 5 days: temperature, dew point, wind, gust, CAPE, composite reflectivity, precipitation and pressure. The phone reads each with the forecast window's own code (`point_models::fetch_line`, `crates/hookecho/src/app/local_api/watch_link.rs`) and sends the lines back as `/hookecho/forecast` while they arrive. Each product is a graph row; tap one for the full chart, where the crown steps the cursor hour by hour and the readout gives the time and each model's value. *Phone's models* asks for that product in every model ticked in the phone's forecast window (HRRR, NAM Nest, GFS, ECMWF by default): the same lines as the phone's "Models at this point" graph. Temperatures come in the phone's unit.
- **Cell trends** (Settings › Go to, or the top of the storms list): the phone sends its storm cells (`/hookecho/cells`), most severe first, each with every attribute the cell console shows and its trend samples (reflectivity, top, VIL, severity, peak height). A cell opens its console: a graph per trend (tap for the crown-read chart, a scan a step), *Show on map*, then every attribute.

![forecast chart](forecast-chart.png) ![cell console](cell-console.png)

The forecast values in the chart image are illustrative (a rendering test); the cell console's are too.

Requirements and limits: the Data Layer links only apps with the same package name and signing key, so the watch app's `applicationId` is now `io.hookecho.HookEcho` (a watch with the old `io.hookecho.HookEcho.wear` build installed keeps it as a separate app; uninstall it). Both APKs must come from the same CI keystore. Detections flow only while HookEcho runs on the phone and only for what its active pane shows; the watch drops them after 15 minutes without a new relay.

## Archive, the long-press menu and crown exits

- **Archive** (Settings › Go to › *Archive*, or the map's long-press menu): tap the day, month, year, hour or minute and turn the crown to change it (minutes in 5-minute steps), then *Load this time*. The map then loads the NEXRAD loop and storm cells from the two hours before that time (any date back to 2000, as far as the archive holds it). The caption shows the date and local time instead of the age. *Earlier* and *Later* in the long-press menu step it, and *Back to live* returns to the live map.
- **Long press on the map** puts a pin where you pressed and opens a menu on the right: *Reading here*, *Centre here*, *HRRR forecast* (for the pressed point), *Set as my location*, *Nearest radar*, *Open on phone*, the archive items and *Close*. Tap an item, or turn the crown to move the amber choice and tap it. Turning back past the first item closes the menu.
- **Crown exits**: in any list (settings, sites, alerts, cells, forecast rows), keep turning the crown up past the top and the screen closes, with a buzz. In a chart, turning back past the first data point closes the chart. The crown is then ignored for a moment so the screen underneath doesn't scroll as well.
- **Time zone on the charts**: the forecast chart's readout gives the day, local time and zone ("Mon 15:00 CST"). A dashed line with the day's name marks each local midnight, and the zone is printed in the corner.

![archive](archive.png) ![map menu](map-menu.png)

## Background HRRR forecast and the forecast tile

The phone can read the latest HRRR at your location in the background, even with HookEcho closed, and send it to the watch:

1. Set the interval on the phone (Settings › *Watch forecast in the background*) or on the watch (Settings › Forecast tile › *Phone reads the HRRR*): off, or every 1, 2, 4, 6, 8 or 12 hours. The watch sends its choice to the phone (`/hookecho/forecast-bg-config` message), and the two stay in step through `watch_forecast_cfg.json` on the phone.
2. `android/app/.../ForecastWorker.kt` is a WorkManager periodic job, run only on a network. It loads the app's Rust library and calls `nativeForecast` (JNI, `crates/hookecho/src/app/local_api/watch_link.rs`, `background_forecast`). This reads each product from the latest HRRR run with the same code as the forecast window (`point_models::fetch_line`), over 24 hours. The position is the watch's last position when it sent one, otherwise the phone's last known location.
3. The result is put on the Data Layer as `/hookecho/forecast-bg`. The watch stores it, and Settings › Go to › *HRRR forecast* shows it under *Background* with the run, its age and the interval. Tap a row for the full crown chart.
4. The **HRRR forecast tile** draws it compactly: up to 4 products, each with its name, value now, a line over the day with a dashed "now" mark, and its range. The header gives the run, its age and the interval. Choose the products in Settings › Forecast tile (*Graph: Temp*, *CAPE*, *Refl*, …); *Read one now* asks the phone for a fresh read. A tap on the tile opens the forecast screen.

![forecast tile](forecast-tile.png)

The tile image is a rendering test drawn from a real run of the background reader (HRRR 12Z on 14 Dec 2026 at Oklahoma City, `android/wear/src/test/resources/phone_forecast_bg_okc.json`). It was fetched by the ignored live test `the_background_forecast_reads_the_live_hrrr`. The forecast-chart image above now carries the zone stamp and midnight lines.

Limits: Android decides when a periodic job runs, so a read can come up to about 15 minutes late, and later in battery saver. One read of 4 products takes 1–2 minutes on a phone network. It runs only when the phone has a network and the watch is paired.

## Watch self-update (experimental)

When the phone app is updated to a new CI build, the watch can download, verify and install its matching build itself, through Android's public PackageInstaller API. It is opt-in on both sides, and Android decides whether a tap is needed. See [self-update.md](self-update.md) for how it works, the settings, and the physical-device test steps for Pixel Watch 4 and Galaxy Watch 8 Classic.

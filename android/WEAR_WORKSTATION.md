# HookEcho on a round watch

## Operating the watch

Turn to move. To select, pause for a little over half a second, then make three short turns **clockwise, counterclockwise, clockwise** (↻ ↺ ↻). The middle stroke ticks. Finish each reversal within 360 ms. Stop after the first or second stroke to cancel. Pending movement resumes as ordinary rotation. Nothing activates on dwell. A long turn scrolls normally. Short clockwise turns after rest can feel delayed by up to 360 ms.

Android documents [rotary input](https://developer.android.com/training/wearables/user-input/rotary-input) and [multifunction buttons](https://developer.android.com/training/wearables/user-input/physical-buttons). The latter exclude the primary power button. HookEcho uses generic rotary motion and makes no assumption that a Pixel Watch exposes the crown press to apps. The gesture was evaluated with synthetic motion sequences. The 12–112 px first and second strokes and timing need calibration on actual devices.

In a list, centre the action in the amber outline. A heading, note or paragraph has no action. Continue turning counterclockwise past the start to go back. One spin should leave one screen. A confirmation or exit suppresses input for 450 ms and continuing events extend the guard. Touch remains available.

| Screen | Rotation | Select and return |
| --- | --- | --- |
| Radar map | Zoom, scrub scans, move the crosshair east/west or north/south, or step supported tilts. The badge names the mode. | Open the wheel at centre. A long press opens it at the touched point. |
| Command wheel | Move through commands. Vertical drag also works. | Choose mode, play/pause, read the radar gate, centre, set home, pick nearest radar, forecast, METAR, send view to phone or open a screen. Close or turn past the start to cancel. |
| Dashboard | Browse radar, NWS alerts, cells, observations, forecasts, environment, cached graphs, archive and settings. | Open a row. Radar returns to the map. Settings can choose dashboard launch. |
| Radar sites and products | Browse the site list or grouped products. | Pick to return to radar. Back cancels to the caller. |
| Elevation and layers | Step elevation on map or scroll to tilt, basemap, opacity, markers and overlays in settings. | Select to cycle a value or toggle a layer. Whole-volume products have no tilt mode. |
| Location | Browse location controls in settings or position the map crosshair. | Choose automatic, off, manual or set to centre. Allow the OS location prompt when needed. |
| Saved places | Open from the wheel at the cursor or from the dashboard at your point. | Save the point, site and zoom or choose a stored view. Open radar, forecast or METAR. To remove, select Remove place then Confirm removal. |
| Storm tracks and phone detections | Scroll local tracks, rotations and separate phone signatures. | Open their map location or phone cells. |
| Phone cells and cell details | Browse the table or metrics. | Switch ranking, open a cell, map it or open a trend. Back returns to parent. |
| Trend chart | Step scans, reverse beyond first to return. | Read-only. |
| NWS alerts and details | Scroll alerts or paragraphs. | Open an alert or its available map action. |
| Forecasts and environment | Browse graphs, span, location, retry and model groups. | Open a graph, cycle span or location, request a group or retry. |
| Forecast chart | Step valid times. Reverse beyond first to return. | Select Compare to choose models. Page through additional values in groups of three before switching back. Hourly precipitation charts are read-only. |
| Compare models | Browse model sets for the chart field. | Choose a background comparison or the foreground phone selection. Reverse past the start to cancel. |
| METAR reports | Scroll nearby stations. | Expand raw report, collapse or refresh. |
| Archive | Browse day, month, year, hour, minute, Load, Live when archived, Cancel. | Start or finish adjusting a field, then select a command. The wheel also offers ±1 hour in archive. |
| Phone, tile, notification and update settings | Scroll settings rows. | Check relay, request an update, set interval, choose graphs or toggle notifications. |

The route stack preserves the actual caller. Compose saves list state while navigating nested routes within the activity. Recreating the activity may restart navigation. The OS controls app launch, permission dialogs, package installation, notification taps, tiles and complication placement. Plan to use touch for those. Direct finger gestures such as arbitrary long press and two-dimensional drag remain optional shortcuts.

## Audit and scope

Base d16caaf0 includes the native updater. b23dd560 added historical scans, edge exits, time zones, periodic HRRR and a tile. 2d275103 and 9d36888e added the shared contract and phone graphs. The watch already had a Rust lite Level III raster, interrogation, independent downloads, warning polygons, tracks, radar tile and complications. These continue without a phone. The largest interaction gaps were activation, the touch-only map menu and return paths hardcoded to a particular parent.

The full phone point engine already resolves runs, grid coverage, product labels, units and hours. It can operate off the rendering thread. Surface observations are also small structured data. The phone's detector and cell histories depend on its active radar view. Their snapshots remain labelled with the sending site. They are not on-demand analyses of the watch site.

New watch access includes the following.

* Interactive background HRRR overview (2 m temperature and dewpoint, 10 m wind, gust, CAPE, simulated composite reflectivity, precipitation and MSLP). Simulated reflectivity is a point series.
* HRRR environment (CAPE, dewpoint, 2 m RH, precipitable water, 850 hPa temperature and 500 hPa height), HRRR surface (visibility, total cloud cover, snow depth, wind, gust and precipitation) and GFS (temperature, dewpoint, wind, MSLP, precipitation and 500 hPa height). The engine determines actual availability. A requested horizon does not extend a model run.
* RAP (temperature, dewpoint, wind, surface CAPE, precipitable water and 500 hPa height) and NAM 3 km nest (temperature, dewpoint, wind, surface CAPE, simulated composite reflectivity and precipitation). The user chooses each request. Fixed comparisons request just the chart field from HRRR with RAP, NAM Nest or NAM Nest and GFS. Available model runs can differ. The label beside each line gives the UTC cycle hour.
* Hourly precipitation differences use adjacent, nondecreasing millimetre totals exactly one hour apart from one run. The displayed time is the interval end. The next interval at or above 0.1 mm can already be underway. Missing periods remain gaps. This is liquid equivalent and does not determine precipitation type or exact onset.
* Up to 12 saved radar views stay in local watch preferences. Opening a saved radar view selects that site and stops following the phone centre. Viewing its forecast or METAR leaves the map alone. None of these actions changes the alert point.
* The NWS warning complication reuses successful point queries. It displays the highest ranked current warning for a matching watch location for at most 15 minutes, capped at official expiry. Blank means no usable warning data. It does not guarantee an all-clear. Tap to open the alerts list. The point check and notifications run even if the radar volume fails to load. The app labels missing state or point coverage and drops expired alerts.
* NOAA aviation METAR reports from the existing wxdata feed. Up to eight nearest returned stations inside 100 km and the query box, with observation time, distance, temperature and dewpoint in °C, wind and gust in the chosen speed unit, flight category and raw report when available. The box clips at the date line and can omit high-latitude stations.
* Distance sorting and approximate closest approach on the phone's existing SCIT subset. The approximation uses the remaining supplied track in a local tangent plane for scans up to 15 minutes old. It never extends the track. This is not a warning or a guaranteed arrival time. Experimental notifications are separate from official NWS alerts.

Level II, mosaics, forecast grids, derived rasters and cross sections need spatial bounds, run/scan pinning and georeferenced rendering independent of the active workspace. No new raster transport ships here. The existing model context, surface feeds and sounding tools do not give this protocol a validated point payload for every index, SPC validity period or vertical profile. No added SPC, sounding, shear or composite-index screens, pinned runs, synced saved locations or palettes, shortcut editor or new tiles. Large 3D and multi-pane displays remain on the phone.

## Data Layer and background execution

Install both apps with matching signing certificates. For the live detector stream, storm cells and foreground comparison, enable the phone's watch relay and keep its workspace open. The following path works independently for explicit point and station requests.

1. Query reachable capability `hookecho_point_v2` (or `hookecho_regional_v2` for RAP, NAM Nest and fixed comparisons), prefer a nearby node, then sort by ID. MessageClient uses `/hookecho/v2/request`, `/hookecho/v2/response` and `/hookecho/v2/cancel`. UTF-8 JSON requests are limited to 4 KiB and replies to 80 KiB. No raster, Asset or Channel transfer is required.
2. Each envelope carries version 2, a unique attempt token, service (`point`, `environment` or `metar`) and `at` in Unix milliseconds. The body has a separate deterministic cache ID and coordinates rounded to 0.001°. Forecasts also carry product slugs, model IDs and hours. Requests allow up to eight fields for one model or one field for up to three distinct models. The sender node comes from the Data Layer. Reject stale envelopes, wrong peers, tokens, services and regressing stages. Response stages are queued, processing and one of done, partial, busy or failed. Progress is stage-based. The Rust v1 forecast payload carries per-line status, model, run, units and valid seconds. METAR time is observation time in Unix seconds.
3. WatchRequests enqueues unique network-constrained PointWorker work per node/token. Android 12+ requests expedited processing with ordinary work fallback. Queueing is best effort and can be delayed by quota, Doze or connectivity. One interactive JNI operation runs at a time, with bounded contention retries and one extra delivery attempt. Periodic ForecastWorker work is separate and can overlap. Neither needs an activity. Rust runs a private Tokio runtime, with an eight-minute model budget. The watch stops waiting after nine minutes or one minute for METAR. Leaving or replacing the request sends a best-effort cancellation. Worker stop signals the matching Rust operation. Already-running blocking work can take longer to stop. Lost terminal messages require retry.
4. The phone workspace comparison and legacy single-model requests retain the foreground path. A six-entry private inbox uses atomic rename, duplicate suppression and 15-minute expiry. The old single file is still read. The existing relay setting gates these requests. The old protocol has no per-peer attempt token. DataClient continues to distribute existing persistent detections, cells and forecast snapshots. Legacy background settings are shared across paired watches. A watch-configured point takes precedence over phone location. For new tile settings the watch sends its current location or the map centre if unknown. It is a fixed sample until reconfigured.
5. Six forecast entries are kept in memory and on disk, plus individual relay, cell, background and station snapshots. Forecast reuse requires recent generation, usable samples, future coverage and recent run times. The station cache is reused for five minutes at the same point. Detectors do not gate official warnings. The new short/long HRRR temperature complication reads only the tile cache. Enable temperature among tile graphs. The sample expires within 45 minutes of valid time or six hours from model initialization, whichever comes first. Tapping opens that chart.

## Pixel Watch 4 45 mm and paired phone acceptance checks

- [ ] Install matching builds, grant chosen permissions, pair, start with radar and repeat with dashboard launch. Check the round edges, large text, outdoors contrast and both wrist orientations.
- [ ] Without touching the display after launch, open the wheel, cancel a two-stroke prefix, scroll quickly, then select. Measure reversal distances, latency and haptics. Confirm a long reverse spin leaves one screen with no movement underneath. Repeat inside site, product, settings and alert lists. Verify scroll restoration.
- [ ] Pan on both axes, read a known gate, change site/product/tilt, toggle layers, pause, scrub, play, select a historical calendar time and return live. Compare gate and timestamp against touch. Check local radar with phone disconnected and watch internet available.
- [ ] Request a point far from the phone. Check run, valid time, units and coordinates against the same phone model. Change location and group rapidly. Confirm stale replies cannot replace the new point. Compare METAR with raw report. Confirm a missing field stays absent.
- [ ] With the phone unlocked once since boot, dismiss its activity, lock it and turn its display off. Repeat after normal background process eviction. Confirm queued, processing, terminal result and no phone activity launch. Repeat under battery saver, no network, quota exhaustion and reconnection. Cancel during fetch and retry. Force-stop is a separate OS restriction.
- [ ] Enable the relay. Compare cell IDs, motion, hail and trends with the source radar. Check projected time decreases and expires. Verify archived detections never notify. Confirm official warning attribution, independent notification controls and duplicate suppression.
- [ ] Save views at two radar sites, relaunch, open forecasts for each and verify home is unchanged. Cancel removal, then confirm removal. Compare one field with the phone locked and one via foreground model selection. Check initialization times and gaps against phone output.
- [ ] Check the NWS complication when switching manual points, with an expired warning and with a failed state or point request. Confirm only a point warning is shown and tapping opens alerts.
- [ ] Configure tile graphs, one-off and periodic jobs. Verify the complication expires, tap opens the right chart, and repeated watch-face views cause no model downloads. Check the updater, phone-open notification, battery use, transfer volume and memory over a long session.

## Off-device validation notes

Use the repository Android toolchain and matching debug keys. Build the lite JNI library for arm64-v8a and armeabi-v7a as in build-wear.sh and the phone JNI library with build.sh debug. The phone dev profile is unoptimized. Use a release-profile native build for performance measurements. From android, run the following after the native builds.

```sh
./gradlew :app:assembleDebug :wear:assembleDebug :app:testDebugUnitTest :lite:testDebugUnitTest :wear:recordPaparazziDebug
./gradlew :wear:verifyPaparazziDebug
```

Paparazzi renders 456 px and 384 px round displays at 2× density. The comparison chart uses test curves. The radar uses the KATX fixture, the tile uses the Oklahoma City HRRR response and the station row uses KRQO parser test fields. The static list previews exercise row content and emphasis without emulating native scaling or scrolling. Compare the images by eye before accepting new references. A successful verification against freshly recorded images checks repeatability only.

Run `cargo test -p hookecho-lite` for the standalone engine. The foreground inbox unit test can also be run independently using `rustc --edition 2021 --test` on a harness importing watch_link/inbox.rs as a module. The full application's native unit tests and live paired-device trials remain separate checks.

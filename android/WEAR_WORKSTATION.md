# HookEcho on a round watch

See [Paired radar and weather](PAIRED_RADAR.md) for quick controls, handoff, the Today widget and station and river complications.

## Operating the watch

Turn to move, and it moves at once. Tap to select: a row in a list, or a command in the map's menu, which opens when you press and hold the map. Every list ends with **Back**, and a list, chart or archive picker can also be left by swiping, by the watch's back button or by turning past the start.

Selecting with the crown alone is a choice, off unless you ask for it: **Settings › App › Crown › Rock to select**. After a rest of a little over half a second, make three short turns **clockwise, counterclockwise, clockwise** (↻ ↺ ↻). The middle stroke ticks. Finish each reversal within 360 ms, or within the time you set. Stop after the first or second stroke to cancel. Pending movement resumes as ordinary rotation. Nothing activates on dwell. A long turn scrolls normally. While it is on, short clockwise turns after a rest can feel delayed by up to that time. A crown you had already fitted to your hand (any sensitivity or reversal time but Normal) keeps the gesture on after the update. Where the table below says select, a tap does it.

Android documents [rotary input](https://developer.android.com/training/wearables/user-input/rotary-input) and [multifunction buttons](https://developer.android.com/training/wearables/user-input/physical-buttons). The latter exclude the primary power button. HookEcho uses generic rotary motion and makes no assumption that a Pixel Watch exposes the crown press to apps. The gesture was evaluated with synthetic motion sequences. The 12–112 px first and second strokes and timing need calibration on actual devices.

In a list, centre the action in the amber outline. A heading, note or paragraph has no action. Continue turning counterclockwise past the start to go back. One spin should leave one screen. A confirmation or exit suppresses input for 450 ms and continuing events extend the guard. Touch remains available.

| Screen | Rotation | Select and return |
| --- | --- | --- |
| Radar map | A tap reads the gate with its radar, scan time and distance. A loop that is cached, delayed or partial says so with its age and is asked for again within 15 s, then less often. Zoom, scrub scans, move the crosshair east/west or north/south, or step supported tilts. The badge names the mode. | Open the wheel at centre. A long press opens it at the touched point. |
| Map layers | Choose a model or MRMS and step its timeline. | Open controls for valid times, products, playback, radar overlay when eligible and return to radar. |
| Command wheel | Move through commands. Vertical drag also works. | Choose mode, play/pause, read the radar gate, centre, set home, pick nearest radar, forecast, METAR, send view to phone or open a screen. Close or turn past the start to cancel. |
| Today | Scroll conditions, point alerts, precipitation, radar, hours, days, station, maps and settings. | Choose a row with ↻ ↺ ↻. Turn past the start for Back. |
| Precip windows | Turn through consecutive hourly groups above or below the threshold. | Select the first hour with the highest chance in a group. Back returns to the list. |
| Hourly and rain | Step through available hours. | Select the window to cycle 12, 24 and 48 hours. Select a period for wind, HRRR amount and map shortcuts. Request a 24-hour model download with a separate confirmation. |
| Rain maps and gauge rainfall | Browse rain rate, flood outlook and five accumulation windows. | Choose a map at the current point or gauge. Return through the same menu. |
| MRMS precipitation | Scrub rate in two-minute steps or totals in one-hour steps. Switch to zoom or pan in controls. | Select to inspect the sample, switch product or jump to an accumulation ending time. |
| WPC | Browse day, nearby risk areas and details. | Select Show area, then choose zoom or a pan direction. Back returns to details. |
| HRRR hourly and hourly wind | Move the chart cursor through local hours. | Return using the existing chart controls. |
| Daily and periods | Browse up to seven watch-local dates. | Open the day for NWS periods or available forecast hours. |
| Station and charts | Browse reports and step sample times. | Select temperature, wind or pressure for history. Reverse past the first sample to return. |
| Today settings | Choose a saved place and interval or cycle units and threshold. | Select an interval to replace the subscription. Stop updates requires confirmation. |
| Now, Radar, Alerts, Tools | The bar at the top of the dashboard, the alerts, the tools, Today and Settings. From the map, the settings button opens it. | Tap a place. Alerts takes the warning's colour while one covers you. |
| Now (dashboard) | What is in force at your location, conditions, rain timing and when it was read, the nearest storm, pins and cached graphs. | Open a row. A warning here is always first, even if its card is hidden; your card order is otherwise kept. |
| Tools | Today, settings, map layers, cells, forecasts, models, environment, phone analysis, observations, gauges, places and archive. | Open a row. |
| Radar sites and products | Browse the site list or grouped products. | Pick to return to radar. Back cancels to the caller. |
| Elevation and layers | Step elevation on map or scroll to tilt, basemap, opacity, markers and overlays in settings. | Select to cycle a value or toggle a layer. Whole-volume products have no tilt mode. |
| Location | Browse location controls in settings or position the map crosshair. | Choose automatic, off, manual or set to centre. Allow the OS location prompt when needed. |
| Saved places | Open from the wheel at the cursor or from the dashboard at your point. | Save the point, site and zoom or choose a stored view. Open radar, forecast or METAR. To remove, select Remove place then Confirm removal. |
| Storm tracks and phone detections | Scroll local tracks, rotations and separate phone signatures. | Open their map location or phone cells. |
| Phone cells and cell details | Browse the table or metrics. | Switch ranking, open a cell, map it or open a trend. Back returns to parent. |
| Trend chart | Step scans, reverse beyond first to return. | Select Jump to inspect the highest and lowest sampled values. |
| NWS alerts and details | Scroll alerts or paragraphs. | Open an alert or its available map action. |
| Forecasts and environment | Browse graphs, span, location, retry and model groups. | Open a graph, cycle span or location, request a group or retry. |
| Forecast chart | Step valid times. Reverse beyond first to return. | Select Jump / Models, then Compare to choose models. Page through additional values in groups of three before switching back. Hourly precipitation charts support jumps to sampled values. |
| Compare models | Browse model sets for the chart field. | Choose a background comparison or the foreground phone selection. Reverse past the start to cancel. |
| Flood gauges | Scroll by distance from the dashboard point or radar cursor. | Inspect a gauge, refresh the list or go back. |
| Gauge detail, crests and impacts | Scroll observation and forecast times, historical records and impact statements. | Open a hydrograph, mapped stages, records, impacts or radar at the gauge. |
| Hydrograph | Step through observations and forecasts. Tap also places the cursor. | Cycle the observed lookback before opening the stage or flow chart. Turn past the first sample to close. |
| CatFIM | Scroll published stages. In the map, rotation changes stage, zoom or cursor position. | Select a stage. Select again to change control, fit the extent, recenter, read impacts or return to stages. Touch pan and zoom work too. |
| Pinch test | Scroll instructions and the counter. | Change sensitivity and assign double and triple actions independently. The test itself never navigates on motion. |
| METAR reports | Scroll nearby stations by distance. | Open the plot, inspect one station or refresh the query point. |
| Station plot | Step through the stations. Turn past the first to return. | Inspect the gold selection. Tap a dot to select it and tap again to inspect. |
| Station details | Scroll observations, available charts, map and forecast actions and the raw report. | Open a chart, centre radar on the station or request a forecast for its coordinates. |
| Station charts | Step through saved observations in watch local time. | Turn back past the oldest sample to return to details. |
| Archive | Browse day, month, year, hour, minute, am/pm, Load, Live when archived, Cancel. | Start or finish adjusting a field, then select a command. The wheel also offers ±1 hour in archive. |
| Phone, tile, notification and update settings | Scroll settings rows. | Check relay, request an update, set interval, choose graphs or toggle notifications. |
| Phone analysis, model, product, motion, cycle and lead pickers | Scroll, including saved positions within the analysis session. | Select a product, numeric component, run or sounding hour. Use Back or turn past the start. |
| Recent maps | Browse locally stored series by product, local time and coordinates. Use Frames to step through saved times or Level II tilts. | Select a series. Select again to play, pan, zoom, recenter, read the cursor position or return to the list. |
| Forecast maps and MRMS | Step model hours, quarter hours or two-minute mosaic offsets. Zoom or pan in either axis. | Select opens controls. Pick Product, Probe, Run, Play loop, Playback, Speed, Resolution, Pin shortcut, Latest or Back as available. A turn stops playback. Tap opens controls. Pinch and drag also work. |
| Level II and gate probe | Scroll available moments. Step the available elevation cuts or move the map under the cursor. | Open controls, choose Probe and read value, range and azimuth. For storm-relative velocity enter signed east and north motion components first. |
| Measure on phone maps and Recent maps | Pan the endpoint east/west or north/south, or zoom around it. | Select to switch axis or zoom, move the origin, cycle distance units, reset or finish. Done restores the original map. |
| Saved profiles | Scroll by model, forecast hour, local valid time and location. | Open the cached profile with the same tools as a live profile. |
| Storm motion | Browse right, left, mean or custom motion. Scroll a custom bearing in 5° steps and speed in 1 kt steps. | Select a motion, confirm each edit or inspect its hodograph. Back out to cancel a pending edit. |
| Layer shear and Thermal levels | Scroll readings. | Back returns to the sounding. |
| Sounding, hodograph and section | Scroll indices, then step levels or move west to east across the section. | Select a plot. Select again to leave it. Drag also steps samples. |
| SPC reports and area map | Browse Day 1–3, discussions, watches or hazard probabilities and scroll the returned areas and text. | Select an area and Show area where available. Select on the outline to change zoom or axis or return. The yellow point marks the original query. |

The route stack preserves the actual caller. Compose saves list state while navigating nested routes within the activity. Recreating the activity may restart navigation. The OS controls app launch, permission dialogs, package installation, notification taps, tiles and complication placement. Plan to use touch for those. Direct finger gestures such as arbitrary long press and two-dimensional drag remain optional shortcuts.

## Today and the phone weather service

Radar remains the default. Settings → Start screen cycles through Radar, Now and Today. Open **Today here** at the radar cursor or open Today from a saved place. The dashboard, Today tile and daily complications prefer the subscribed point, then the last Today point. Without either, opening Today uses the watch location when available or the displayed map centre. Check the coordinates next to Live radar. Opening live radar leaves archive mode, sets the nearest radar site and stops following the phone map. The alert home stays unchanged.

The optional pinch actions Today, Radar and Radar ↔ layer work with double or triple pinch. The toggle uses the last layer in this radar session or HRRR composite. Existing select and back gestures remain available. System tile and watch-face placement, system permissions and tapping a tile or complication are handled by Wear OS. All new in-app commands are reachable by crown.

**Sources and timing**

- The phone reuses the Rust point forecast and station clients. NWS provides periods, hourly probability of measurable precipitation and station observations when available. Open-Meteo supplies fallback forecast hours where the NWS point lookup fails. The watch groups them by its local calendar date and shows the range of available hours. A partial day may miss the actual high or low. Daily ranges and issuance times can differ from the local time at a distant saved point.
- The tile bars span the current and following eleven hourly bins. The threshold summary finds the first qualifying forecast interval. It does not predict an exact onset. Hourly forecast age uses the source generation time when supplied, otherwise the phone fetch time. The watch flags hourly data at three hours and daily data after twelve hours. Only station reports up to 90 minutes old supply the header. The station page shows the original report time and an approximate three-hour station pressure change when a sample is within 30 minutes of the comparison time.
- HRRR amounts use a single matching point and run less than six hours old. Adjacent accumulated precipitation samples must be exactly one hour apart and nondecreasing. Each amount ends at the next hour. Full-window totals require every interval, including the entire current hour. Snow can contribute liquid equivalent. Use **Get HRRR amounts** to request just the precipitation field. Forecast radar at a selected hour requires an exactly matching model time in the available cycle list. A listed frame can still be unavailable.
- The Today tile and the precipitation chance and wind forecast complications use the watch cache. Complication validity ends at the hour boundary or the forecast freshness limit. Wear OS schedules updates and can leave gaps. Point alerts in Today come from the watch's NWS client. They do not alter the alert home or create new notifications.

**Reading the rain outlook**

Select **Precip windows** on the rain page for the chosen 12, 24 or 48 hours. Each row gives the local start, duration in whole forecast bins, threshold comparison and peak hourly chance. The current bin includes the elapsed portion of this hour. Missing probabilities and gaps split windows. Equal values count toward the threshold. These intervals describe forecast probabilities, including frozen precipitation. They cannot establish exact wet or dry times.

The six-hour peak complication requires all six consecutive bins starting at the current hour. Both precipitation readings open the rain page. The static Rain shortcut continues to open map analysis. The Today tile labels incomplete coverage and stale forecasts. The HRRR tile retains historical curves but hides current values from runs six hours old or older.

**Opt-in updates**

Save the point from the radar menu, then choose Settings → Today → Phone updates → place → interval. One point per watch, off by default. The choices are 30, 60, 120, 240 and 360 minutes. Turn updates off before deleting the subscribed place. This works independently of periodic HRRR downloads. WorkManager requires a network connection and Android may postpone work. A saved setting records a local Data Layer submission, without confirmation of remote execution. Reapply it if the paired phone changes. The last successful data remains available while offline.

The interactive service uses the existing v2 token, cancellation and status envelopes, service `daily-weather`, capability `hookecho_daily_v1`, and v1 body. Coordinates are rounded to 0.001 degrees. The phone runs the two independent lookups concurrently under the interactive worker permit. A missing section can be filled from the same point's older cache with original timestamps. Up to eight atomic JSON entries are kept, each capped at 80 KiB. The phone keeps one periodic WorkManager job per requesting node, independent of the activity. Its v1 DataItems are `/hookecho/daily/config` and `/hookecho/daily/snapshot/<watch-node>`. Config carries coordinates, point ID, phone node ID, interval and monotonic revision. The watch checks both nodes, revision, schema and location. Disabling retains a revision to reject old configurations. Snapshot age never uses Data Layer receipt time.

## Local times and chart shortcuts

Watch labels use the watch time zone, including daylight saving rules for each instant, and the 12-hour clock (for example **4:30 pm**). Travelling changes the display zone. Selecting a distant map point does not. Model cycle identities, requests, archive keys and cached timestamps remain unchanged. The tile checks its render zone on each request. NWS and SPC source text and raw METAR codes retain the issuing agency’s wording. Warning details show the local end time and remaining duration. During a repeated autumn hour, two distinct instants can have the same clock label. Use the lead or position in the sequence to distinguish them.

On a chart with multiple timestamps, choose **Jump to** or **Jump / Models**. The list offers first and last samples, highs and lows per visible line, and the nearest sample to now when it falls inside the sampled interval. The earliest matching point wins a tie. Missing samples are skipped. These are extremes of the available samples over the chart span. They may differ from an official daily high, low or crest. Returning without a choice preserves the cursor.

## Forecasts on the main map

Open **Map layers** from the radar wheel or dashboard. Choose HRRR simulated radar directly, HRRR 15 min, HRRR, RAP, NAM 3 km or MRMS observed mosaic. The field list uses the phone’s existing model inventory. Select a layer to request the current map centre and scale. The first request may download large grids on the phone. A pinned shortcut and the last layer in the current map session provide quick access. Model fields use the shared phone map renderer and the existing validated frame cache. No phone protocol change is needed.

Turn the crown to step through the pinned run once the first frame arrives. Select or tap to open controls. **Valid times** lets you jump directly to a local date and time without loading intervening frames. The list gives possible leads for the selected cycle. A particular frame may still be unavailable. **Return to radar** keeps the map position and resumes the standalone radar loop. Forecasts and MRMS use their own timestamps even when opened from archived radar.

For a visual comparison, let live reflectivity finish loading, choose HRRR temperature or CAPE at the same view, then select **Overlay radar** in map controls. The overlay freezes the newest loaded reflectivity scan and shows its observation time separately. It is available only for the matching site and camera, within 15 minutes of the scan, and clears on a camera or product change. Return to radar for a new scan. Simulated reflectivity, observed mosaics and archived scans cannot be combined this way. The scale and probe describe the model field. The standalone radar view retains its warning polygons, tracks and station labels.

## Audit and scope

Base d16caaf0 includes the native updater. b23dd560 added historical scans, edge exits, time zones, periodic HRRR and a tile. 2d275103 and 9d36888e added the shared contract and phone graphs. The watch already had a Rust lite Level III raster, interrogation, independent downloads, warning polygons, tracks, radar tile and complications. These continue without a phone. The largest interaction gaps were activation, the touch-only map menu and return paths hardcoded to a particular parent.

The full phone point engine already resolves runs, grid coverage, product labels, units and hours. It can operate off the rendering thread. Surface observations are also small structured data. The phone's detector and cell histories depend on its active radar view. Their snapshots remain labelled with the sending site. They are not on-demand analyses of the watch site.

New watch access includes the following.

* Interactive background HRRR overview (2 m temperature and dewpoint, 10 m wind, gust, CAPE, simulated composite reflectivity, precipitation and MSLP). The overview includes a point series for simulated reflectivity.
* HRRR environment (CAPE, dewpoint, 2 m RH, precipitable water, 850 hPa temperature and 500 hPa height), HRRR surface (visibility, total cloud cover, snow depth, wind, gust and precipitation) and GFS (temperature, dewpoint, wind, MSLP, precipitation and 500 hPa height). The engine determines actual availability. A requested horizon does not extend a model run.
* RAP (temperature, dewpoint, wind, surface CAPE, precipitable water and 500 hPa height) and NAM 3 km nest (temperature, dewpoint, wind, surface CAPE, simulated composite reflectivity and precipitation). The user chooses each request. Fixed comparisons request just the chart field from HRRR with RAP, NAM Nest or NAM Nest and GFS. Available model runs can differ. The label beside each line gives the local run time.
* Hourly precipitation differences use adjacent, nondecreasing millimetre totals exactly one hour apart from one run. The displayed time is the interval end. The next interval at or above 0.1 mm can already be underway. Missing periods remain gaps. This is liquid equivalent and does not determine precipitation type or exact onset.
* Up to 12 saved radar views stay in local watch preferences. Opening a saved radar view selects that site and stops following the phone centre. Viewing its forecast or METAR leaves the map alone. None of these actions changes the alert point.
* The NWS warning complication reuses successful point queries. It displays the highest ranked current warning for a matching watch location for at most 15 minutes, capped at official expiry. **None** means the NWS was asked about this place in the last 15 minutes and had no warning for it. After that the slot reads **Stale** with the time of the last check. It reads **No data** when the place moved, was never checked or has no recent position. In Automatic the position must be under 15 minutes old. Blank means no usable data, not an all-clear. Tap to open the alerts list. The point check and notifications run even if the radar volume fails to load. The app labels missing state or point coverage and drops expired alerts.
* NOAA aviation METAR reports from the existing wxdata feed. Up to eight nearest returned stations inside 100 km and the query box, with observation time, distance, temperature and dewpoint in °C, wind and gust in the chosen speed unit, flight category and raw report when available. The box clips at the date line and can omit high-latitude stations.
* Distance sorting and approximate closest approach on the phone's existing SCIT subset. The approximation uses the remaining supplied track in a local tangent plane for scans up to 15 minutes old. It never extends the track. This is not a warning or a guaranteed arrival time. Experimental notifications are separate from official NWS alerts.

## Flood gauges and inundation

Choose **Flood gauges** on the dashboard or the command wheel. The watch queries [NOAA NWPS](https://api.water.noaa.gov/nwps/v1/docs/) directly over the watch network, including paired-phone network access when provided by Wear OS. This sends the search bounds to NOAA. The dashboard uses the configured location or map centre. The wheel uses the cursor. Results are the nearest 80 gauges inside a half-degree in each direction, clipped at the date line. Stage uses feet above a local gauge datum. Readings older than two hours or with unverified timestamps are marked. Check the gauge’s service status, valid times and the forecast issue time.

**Hydrograph** offers 24 hours, 7 days and 30 days of observations ending at the last available reading, plus available river forecasts. Actual coverage varies. Flow is converted from kcfs or cfs to cubic feet per second. Gaps longer than six hours break the line. Chart cursors use watch local time. Gauge details also use local time. Past crests combines NWPS historic and recent records, ranked by height. Preliminary dates are marked. Impact statements are tied to specific gauge levels.

**Flood map** lists only scenarios in the [NOAA stage-based CatFIM library](https://maps.water.noaa.gov/server/rest/services/fim_libs/static_stage_based_catfim/FeatureServer). Coverage varies by gauge. Blue shading approximates flood extent at the displayed gauge height. The yellow dot is the gauge. The white cursor is the map centre. Stage is distinct from local water depth. Shading cannot establish actual flooding, road passability or safety. Consult official warnings. The map does not interpolate missing levels or substitute another gauge. It uses the watch basemap preference. A disabled basemap leaves the outline and shading on a dark background.

The watch uses the same NWPS and CatFIM schemas as wxdata river and flood_fim. No new Data Layer service or phone installation is needed. One request runs at a time. Stage changes wait 450 ms before requesting one simplified WGS84 polygon. The geometry tolerance is 0.0002 degrees. Oversized, partial, mismatched or invalid polygons are rejected. Responses are limited to 1 MiB each and 24 cached documents. Lookup and gauge metadata reuse is five minutes, hydrographs ten minutes, and stage libraries and polygons one day. A failed refresh can show a saved reply with its original fetch time. Caches can be evicted. No background gauge polling or flood notifications are added.

## Experimental pinch navigation

Open **Settings → Pinch gesture**. Hold the watch wrist still and touch thumb to index finger twice or three times on that hand about a quarter of a second apart. Wait two seconds between trials. The test counts both gestures without navigating. Changing sensitivity resets the counters. High retains the original threshold. Lower sensitivity if normal movement registers. Both actions default to Off. An existing Back assignment carries over to double pinch.

Try **Double → Select** and **Triple → Back** with crown rotation, or **Double → Next** and **Triple → Select** for one-handed browsing. Previous steps in the opposite direction.

| Context | Next or Previous | Select |
|---|---|---|
| Radar | Adjust zoom by half a level, pan by 45 px, or step scans or tilts | Open the wheel at the centre |
| Radar wheel | Move the highlight | Choose the command. Use crown or touch for changing home, switching to nearest radar or sending to phone |
| Lists and pickers | Move one row when stationary | Repeat on the same actionable row within five seconds. A turn, touch, focus change or changed action cancels confirmation |
| Forecast maps, replay, CatFIM, station and area plots, ruler | Step the active control, including flood stage and forecast time | Open available controls |
| Charts, profile and archive editor | Step the active axis or value | Use the screen’s crown selection action where available |

Back dismisses one screen and leaves the root radar open. With a non-Back gesture enabled on radar, Back also closes the wheel. The test screen requires crown or touch to leave. Back alone keeps the sensor off on root radar.

The public [Android sensor list](https://developer.android.com/reference/android/hardware/Sensor) and [input keys](https://developer.android.com/reference/android/view/KeyEvent) expose no dedicated finger-contact event here. HookEcho estimates impulses 160–550 ms apart. Enabling triples extends the double recognition delay from 185 to 560 ms to avoid firing both actions. Gyroscope motion, stale samples, input cooldown and a quiet period reject some unintended motions. Strap fit, walking and system gesture conflicts can still cause misses or false activations.

Only focused, resumed screens with enabled actions and the test sample motion. Requested rates are 100 Hz acceleration and 50 Hz rotation. This costs battery. No sensor data is stored or sent.

## Close zoom and radar readings

Zoom spans levels 5–17. Level 17 magnifies USGS level 16 by 2×. Zooming does not increase radar, model or flood data resolution. The radar badge gives approximate ground width at centre latitude. In either Pan mode the crosshair shows coordinates and the centre gate from the matching rendered scan when available.

In live Zoom mode, **Recent map reports** shows up to four labels from the last nearby gauge and station lists opened during this session. Tap a label for source and local time. These readings have their own observation times independent of loop time. METAR temperatures expire at 90 minutes and NWPS observed stages at two hours. Amber indicates action or flood stage. Stage is relative to gauge datum. Archive mode excludes these reports. The overlay requests no additional data.

Visible USGS tiles share a 12 MiB memory cache and an app-private compressed cache capped at 8 MiB, 128 entries and seven days on disk reads. Changing views drops queued work. Two downloads can run at once. Cached parents and child quadrants fill gaps during zoom changes. A grid marks missing coverage. Failed requests retry after 1.2, 5 and 20 seconds and again on window refocus. Existing network reads may finish after a pan. Cold offline areas can still lack coverage.

## Nearby stations

From the command wheel or a saved place, open METAR and select **Station plot**. North is up and the centre is the requested point. The inner ring is half the labelled range. Colour shows the reported flight category. Green means VFR, blue MVFR, red IFR, magenta LIFR and grey unknown. The selected category also appears as text. Overlapping stations remain individually selectable with the crown.

Wind shafts point toward the source. A pennant represents 50 kt, a full barb 10 kt and a half barb 5 kt. A hollow dot represents speeds below 2.5 kt. Missing speed or direction produces no shaft. Numeric speeds follow watch preferences. Future reports and those over 90 minutes old are dimmed. Flight categories come from the feed. Check the original report and official aviation sources before making decisions.

The detail screen gives range and initial true bearing from the query, relative humidity calculated with HookEcho’s Magnus formula over water and temperature minus dewpoint. Charts appear after two usable observations for a field. They use up to 24 hours of reports received at this query point, with matching station ID and coordinates. No additional periodic work is scheduled. Open the screen again or refresh to collect new observations. Report and chart labels use the same local clock. A chart breaks between observations more than 90 minutes apart.

The watch keeps at most eight locations with 48 snapshots and 384 KiB per location in private files. New writes replace older corrections at matching timestamps in the chart. Older snapshots can still be read offline with their original observation times. This change reuses the phone’s existing METAR response and checks the previous single-file cache for compatibility.

## Phone analysis

Open **Phone analysis** from the dashboard at your current point (map centre if unknown) or from the radar command wheel at the cursor. This uses independent current products even when launched from a historical map. It does not change the phone workspace, watch home or standalone radar. Local timestamps include the month and day. The phone may use significant mobile data for an explicit request.

* Model maps cover simulated composite reflectivity, 2 m temperature and dewpoint, surface CAPE, 0–1 km storm-relative helicity and mean sea level pressure from HRRR, RAP and NAM Nest. HRRR also provides 10 m wind speed, gust, snow **depth** and a separate 15-minute simulated composite. FCST identifies model output. The first frame uses a recent available cycle near the current valid time. Rotation then pins that run. The Run picker lists six candidate initializations. Unposted files can fail. Latest clears the pin.
* MRMS provides observed composite, low-level composite and lowest-altitude reflectivity. Each historical step targets a specific valid time up to three hours back, within 90 seconds. The caption shows the returned time. Level II and MRMS frames over 15 minutes old are marked Old. Prior indicates a previous frame while the requested frame is pending or failed.
* Level II uses the latest complete volume at the selected radar. The manifest filters REF, VEL, SW, ZDR, PHI, CC and KDP by moment presence. A probe uses a binned sweep sample. Storm-relative velocity subtracts a user-supplied motion in m/s from the measured radial velocity. Aliasing can remain. Experimental VIL and echo tops use the existing multi-sweep derivation. The 120 km west–east section shows available beam centres from 0 to 60 kft above radar at 1.25 km intervals. The cursor reads the strongest displayed sample and its height. Blank gaps have no sample. Colours change at 20, 40, 50 and 60 dBZ.
* HRRR, RAP and NAM Nest model soundings offer F+0 through F+18 from the latest successful run. Plots show temperature and dewpoint against AGL height, wind speed and direction, and the east/north wind hodograph. The profile calculation supplies surface, mixed-layer and most-unstable CAPE, surface CIN and LCL, 0–6 km bulk shear, 0–1 and 0–3 km SRH, fixed-layer STP and SCP, precipitable water, DCAPE and 0–3 km lapse rate. Missing values show a dash. These are model diagnostics. The composite indices use the existing fixed-layer formulas, distinct from effective-layer SPC indices.
* SPC categorical outlooks for Days 1–3, Day 1 tornado, hail and wind probabilities, watches and mesoscale discussions use polygons within 500 km. Classification uses original rings and holes. Display outlines are simplified and may be omitted to fit the transfer budget. The list is capped at 20 areas, text at 1,200 characters each. Outlook timestamps appear when supplied. Bulletin timing may only be present in the text. Check fetch time and validity, especially for cached products. These reports never change NWS warning notifications.

### Sounding analysis

Open **Phone analysis → Soundings** and choose a model and hour or **Saved profiles**. Replay uses the existing 40-reply rolling cache, including only profiles with recorded zoom and matching request identity. A new response for the same request can replace an older run. Check the coordinates, run and valid time before interpreting the plots. These tools use the existing v1 sounding reply, with no extra phone work or new permission.

* **Storm motion** follows HookEcho’s Bunkers calculation with 500 m samples through 6 km AGL and a perpendicular 7.5 m/s deviation. The orange filled and open circles mark the right and left estimates. Cyan marks the selected scenario. Directions are **toward** a true bearing. Custom speed ranges from 0 to 120 kt. The watch integrates storm-relative helicity in 250 m steps and uses the phone’s surface parcel for EHI and fixed-layer SCP and STP. Changing the scenario leaves the main indices, radar velocity correction and phone workspace untouched. These estimates cannot confirm storm motion or predict a tornado.
* **Layer shear** gives the magnitude of the vector difference between endpoint winds. Colours match the hodograph segments from 0–1, 1–3, 3–6 and 6–9 km. Rings are 10 kt apart.
* **Thermal levels** interpolates the highest cooling crossing at 0, −10, −20 and −30 °C, lists additional freezing crossings and shows lapse rates in °C/km. Heights are above ground. A dash means insufficient data or no crossing. Surface means all sampled levels were at or below the threshold.

### Frame ruler

Choose **Measure** on a loaded phone map or saved frame. The yellow origin starts at the cursor. Move the white crosshair and select **Start here** to move the origin. Distance cycles through km, mi and nmi. The readout uses great-circle distance and initial true bearing on a 6,371 km sphere. The straight line on the projected map is a visual guide. The ruler holds one weather frame, even when you pan beyond its bounds. Live basemaps can still load tiles. Offline replay uses no basemap.

### Offline replay

**Phone analysis → Recent maps** reads the watch’s existing private cache. No phone, basemap downloads, GPS updates or new model requests are needed by the replay screen. This is a rolling cache. The system can evict files, and the app retains at most 40 replies across services. Replay includes pinned raster frames, including the exact-time copy created when a latest request succeeds. Older frames without recorded zoom appear only if the projection span reproduces the original key exactly. No age limit is applied to replay. Always check the displayed local valid time and model run.

The list shows the last valid time and original coordinates. Each series has the same source, product, radar site, pinned time or cycle, viewport, resolution and storm motion. Within a series, the crown steps through distinct returned times, or through available cuts for a single radar volume. There is no interpolation across missing times. Playback uses only saved frames and stops when focus is lost. Panning beyond the image shows an empty background. Recenter returns to the saved view. The map menu shows the cursor coordinates and the frame date. A damaged or evicted frame stops playback and never triggers a substitute download.

### Map controls and shortcuts

* **Product** changes fields without leaving the map. It keeps the viewport, source, resolution, pinned run and lead. Level II uses the closest available elevation in the same volume and shows the target angle before selection. Use the volume list to enter a new storm motion or open a section.
* **Pan E/W** and **Pan N/S** show the approximate indexed pixel value at the crosshair immediately, including on cached frames. The ≈ symbol indicates a value from the displayed grid. Palette endpoints can clip extreme values. A missing sample is distinct from zero. Outside frame means the cursor has left the available image. Use Probe for the underlying field or radar gate where available.
* **Play loop** begins when two distinct frames are ready. The counter shows loaded and target frames. Playback offers Repeat or Bounce. Turn to stop and step through the buffered frames. For an automatically selected run, the first step pins the displayed cycle. Resolution, playback style and speed are watch-local preferences.
* **Pin shortcut** adds one model or mosaic field above Future radar in Phone analysis. Replacing it requires confirmation. Unpin from the same field’s map controls. The shortcut stores only the source and field. Opening it uses the current point and asks for the latest cycle. The map marks model initializations older than six hours (12 hours for NAM Nest) as Old run. These are age indicators, independent of the selected forecast valid time.
* Time mode shows F+hours or F+hours:minutes for model fields and a negative offset from the selected MRMS anchor for historical frames. During loading, Prior identifies the last image while the bottom label indicates the requested step.

Watch places remain local. Palette and preference sync, additional tiles, full 3D, arbitrary cross-section bearings and multi-pane displays are outside this implementation.

## Data Layer and background execution

Install both apps with matching signing certificates. For the live detector stream, storm cells and foreground comparison, enable the phone's watch relay and keep its workspace open. The following path works independently for explicit point and station requests.

1. Query reachable capability `hookecho_point_v2` (or `hookecho_regional_v2` for RAP, NAM Nest and fixed comparisons), prefer a nearby node, then sort by ID. MessageClient uses `/hookecho/v2/request`, `/hookecho/v2/response` and `/hookecho/v2/cancel`. UTF-8 JSON requests are limited to 4 KiB and replies to 80 KiB. Larger analysis replies use the asset path below.
2. Each envelope carries version 2, a unique attempt token, service (including `point`, `environment` and `metar`) and `at` in Unix milliseconds. The body has a separate deterministic cache ID and coordinates (rounded to 0.001° for point forecasts). Forecasts also carry product slugs, model IDs and hours. Requests allow up to eight fields for one model or one field for up to three distinct models. The sender node comes from the Data Layer. Reject stale envelopes, wrong peers, tokens, services and regressing stages. Response stages are queued, processing and one of done, partial, busy or failed. Progress is stage-based. The Rust v1 forecast payload carries per-line status, model, run, units and valid seconds. METAR time is observation time in Unix seconds.
3. WatchRequests enqueues unique network-constrained PointWorker work per node/token. Android 12+ requests expedited processing with ordinary work fallback. Queueing is best effort and can be delayed by quota, Doze or connectivity. One interactive JNI operation runs at a time, with bounded contention retries and one extra delivery attempt. Periodic ForecastWorker work is separate and can overlap. Neither needs an activity. Rust runs a private Tokio runtime, with an eight-minute model budget. The watch stops waiting after nine minutes or one minute for METAR. Leaving or replacing the request sends a best-effort cancellation. Worker stop signals the matching Rust operation. Already-running blocking work can take longer to stop. Lost terminal messages require retry.
4. The phone workspace comparison and legacy single-model requests retain the foreground path. A six-entry private inbox uses atomic rename, duplicate suppression and 15-minute expiry. The old single file is still read. The existing relay setting gates these requests. The old protocol has no per-peer attempt token. DataClient continues to distribute existing persistent detections, cells and forecast snapshots. Legacy background settings are shared across paired watches. A watch-configured point takes precedence over phone location. For new tile settings the watch sends its current location or the map centre if unknown. It is a fixed sample until reconfigured.
5. Six forecast entries are kept in memory and on disk, plus individual relay, cell and background snapshots and bounded station history. Forecast reuse requires recent generation, usable samples, future coverage and recent run times. The station cache is reused for five minutes at the same point. Detectors do not gate official warnings. The new short/long HRRR temperature complication reads only the tile cache. Enable temperature among tile graphs. The sample expires within 45 minutes of valid time or six hours from model initialization, whichever comes first. Tapping opens that chart.

### Connection recovery

For an active v2 request, a missing acknowledgement triggers a capability check after six seconds. Once acknowledged, the watch checks after 15 seconds without a message. If the selected phone disappears, the watch reports reconnecting and rechecks at six-second intervals. Four consecutive offline checks end the attempt with a retry prompt. Play services lookup time and Android scheduling can extend those intervals. No background polling occurs when no request is outstanding.

The watch can resend the same bytes to the same node once per attempt after a missing acknowledgement or after reconnecting during a cacheable analysis job. The original token lets WorkManager keep an existing job. If it finished while disconnected, the worker may return the cached result or rerun after expiry. Already acknowledged point and METAR jobs continue waiting without a replay. An undetected brief disconnect or lost final message can still require manual retry. The existing overall deadlines and best-effort cancellation apply. The watch checks the source node before opening a frame asset and reports transfer progress or a failed read separately.

### Analysis protocol

The new capability is `hookecho_maps_v1`. It is required for `map-manifest`, `map-frame`, `map-probe`, `sounding` and `spc`. There is no legacy or foreground substitution. The same WorkManager queue calls the Android Rust engine with a 150-second async query budget. CPU work can outlast cancellation. Native errors currently map to a generic failure. A metered status stops automatic loop downloads on a metered phone connection. Network changes during a transfer can still incur charges.

Analysis bodies use schema v1 inside the v2 envelope. Coordinates, site, source, field, east and north motion, day, lead and requested run must match. Run, valid and generation times use UTC epoch seconds. Lead means minutes for maps, a cut index for Level II or hours for profiles. Generation time is distinct from observation or model time. The phone keeps up to 32 disk replies keyed by the complete request except the attempt token and network preference. It reuses a pinned frame for up to six hours and other replies for 45 seconds, preserving the original generation time. It retains at most one decoded volume and one grid in this path. An evicted pinned scan can become unavailable. Refresh the volume list to recover.

Raster replies specify EPSG:3857, centre, width as a fraction of world circumference, 192, 256 or 384 square pixels, units and range. The base64 zlib stream has a SHA-256 digest, 256 RGBA entries and one byte per pixel. Zero marks missing data. Values 2–255 span the range linearly. Probes query the phone data directly. Up to 80 KiB travels by MessageClient. Larger replies through 384 KiB use one replaceable DataClient Asset per peer at `/hookecho/v2/frame/<peer hash>`. The receiver checks active tokens and matches the source node before accepting. A live channel is unnecessary for bounded single replies. If a synchronized item is overwritten before delivery, retry.

The watch keeps up to 40 validated replies in its cache directory and up to 12, 6 or 3 frames for an explicitly requested loop at increasing resolutions. It waits 400 ms after viewport changes before sending work. Loops use discrete returned frames and skip duplicate valid times. Moving away cancels outstanding requests on a best-effort basis. A cached response can remain available when disconnected. No automatic weather requests originate in a tile or complication from this feature.

## Pixel Watch 4 45 mm and paired phone acceptance checks

- [ ] Install matching phone and watch builds. Verify radar starts by default. Using only the crown, save two places, browse Today at each, select an hour, open future radar, check the valid time and return to live radar.
- [ ] Set Today as the start screen. Add the tile and two complications. Verify their point, local 12-hour times, temperature, wind, percentage, expiry at the next hour and behavior after changing time zones.
- [ ] Subscribe to one saved place. Lock the phone, dismiss its activity and allow a scheduled run. Check source timestamps after process recreation and reconnect. Switch points during a request and verify that an old response cannot replace the new point. Disable and check cancellation on the phone.
- [ ] Compare the station timestamp, wind, dewpoint, pressure and hourly chances with the same NWS grid and station. Verify gaps, partial fallback days and stale labels offline. Confirm the 24-hour HRRR download and compare two adjacent accumulation samples. Check that browsing tiles causes no model requests or new notifications.
- [ ] Try both pinch assignments for Today and radar/layer switching. Check independent radar with the phone disconnected, and verify unchanged warning settings.

- [ ] Set the watch to a 24-hour system clock. Verify that the app still shows 4:30 pm for 16:30 local time. Check noon, midnight, archive am/pm adjustments, forecast tile, first refresh after changing zones and a daylight saving transition.
- [ ] From both the wheel and dashboard open Map layers. Test HRRR composite and a temperature overlay with a recent reflectivity scan. Check the distinct times, correct placement, expiry, tap and pinch controls, return to radar, and no overlay on an archive or shifted view.
- [ ] Pick a local time on HRRR 15 min, change the run, try MRMS, disconnect the phone and verify stale labels, retry and independent radar. Confirm normal chart scrubbing, jump to high and low, model paging and Back with the crown alone.

- [ ] Install matching builds, grant chosen permissions, pair, start with radar and repeat with dashboard launch. Check the round edges, large text, outdoors contrast and both wrist orientations.
- [ ] Without touching the display after launch, open the wheel, cancel a two-stroke prefix, scroll quickly, then select. Measure reversal distances, latency and haptics. Confirm a long reverse spin leaves one screen with no movement underneath. Repeat inside site, product, settings and alert lists. Verify scroll restoration.
- [ ] Pan on both axes, read a known gate, change site/product/tilt, toggle layers, pause, scrub, play, select a historical calendar time and return live. Compare gate and timestamp against touch. Check local radar with phone disconnected and watch internet available.
- [ ] Request a point far from the phone. Check run, valid time, units and coordinates against the same phone model. Change location and group rapidly. Confirm stale replies cannot replace the new point. Compare METAR with raw report. Confirm a missing field stays absent.
- [ ] With the phone unlocked once since boot, dismiss its activity, lock it and turn its display off. Repeat after normal background process eviction. Confirm queued, processing, terminal result and no phone activity launch. Repeat under battery saver, no network, quota exhaustion and reconnection. Cancel during fetch and retry. Force-stop is a separate OS restriction.
- [ ] Enable the relay. Compare cell IDs, motion, hail and trends with the source radar. Check projected time decreases and expires. Verify archived detections never notify. Confirm official warning attribution, independent notification controls and duplicate suppression.
- [ ] Save views at two radar sites, relaunch, open forecasts for each and verify home is unchanged. Cancel removal, then confirm removal. Compare one field with the phone locked and one via foreground model selection. Check initialization times and gaps against phone output.
- [ ] Check the NWS complication when switching manual points, with an expired warning and with a failed state or point request. Confirm only a point warning is shown and tapping opens alerts.
- [ ] Assign Next rain time and Nearest storm distance as short and long text. Compare the hour with Today → Precip and the storm with the Storms list. Leave the face alone past an hour boundary, a 15-minute-old scan and a three-hour-old forecast, and confirm each changes without opening the app. Tap both from a cold start and with another screen open. Check icon tinting, truncation, TalkBack, a time zone change and a moved home point.
- [ ] Configure tile graphs, one-off and periodic jobs. Verify the complication expires, tap opens the right chart, and repeated watch-face views cause no model downloads. Check the updater, phone-open notification, battery use, transfer volume and memory over a long session.

- [ ] Disconnect during a map request. Check the offline indicator, reconnect to the same phone and verify that the frame and metadata still match. Test a second paired device, permanent loss, a missing acknowledgement and leaving while reconnecting.
- [ ] After loading loops at two locations and several Level II cuts, restart the watch app in airplane mode. Open Recent maps, check that runs and locations are separate, scrub, play, zoom, move the cursor, recenter and return. Verify saved labels and no outbound requests from replay. Repeat after cache eviction.
- [ ] Near Austin, Texas, open ACRT2 from Flood gauges. Compare stage and timestamp with NWPS, inspect the last 7 and 30 days, then compare a historic crest and its date. Check the forecast colour and flow units.
- [ ] Try ACRT2 at 30 ft if published. Change stages rapidly. Check the old extent disappears, the camera stays fixed, and reload, pan, zoom and fit work. Check a gauge with no maps. Disconnect and reopen a cached stage. Verify shading never appears under the wrong gauge or level.
- [ ] Count ten double and ten triple pinches per sensitivity. Try walking, adjusting the strap, tapping and turning the crown. Verify triples never execute a double first. Check legacy Back, cancellation on focus loss, list confirmation, wheel protection, chart steps and background sensor shutdown.
- [ ] Spin across integer zoom boundaries up to 17 and back on both USGS styles. Pan quickly during playback and compare the same landmark and gate across zooms. Disconnect and restore connectivity, refocus and check retries without turning the crown. Check memory and battery on a long session.
- [ ] Open nearby gauges and METAR, return to radar and check labels against source time, tap details, expiry, archive exclusion and the settings toggle. Verify flood scenarios remain distinct from observations.
- [ ] With the phone locked, open METAR at two saved places. Check direction and distance against the raw reports and map. Select overlapping stations by crown, open details, return and confirm selection. Try metric and imperial wind units.
- [ ] Refresh after the next observation, then disconnect the phone. Reopen both places, verify the timestamps and chart gaps and check the radar and forecast links use the station coordinates. Confirm the alert point is unchanged.
- [ ] With the crown alone, compare a right mover with a custom 090° at 20 kt. Check the cyan marker, layer colours, thermal heights and unchanged main indices. Restart offline and reopen the same location and hour under Saved profiles. Check local times and absence of new requests.
- [ ] Measure between landmarks on live and saved frames. Switch axes and units, move the origin, zoom, reset and finish. Verify the original frame and zoom return, with no extra weather fetch. Check legibility on a small round display.
- [ ] With the phone locked, try an uncached sounding, Level II manifest, gate probe and large frame. Compare site, tilt, coordinates, time, palette and units against the same native source. Evict the phone process and repeat. Check asset delivery over Bluetooth and Wi-Fi.
- [ ] Scrub through model hour and quarter-hour boundaries, switch runs, pan quickly and disconnect during playback. Confirm the previous image keeps its own timestamp, no silent cycle substitution occurs and reversing never navigates two screens. Test metered loop refusal and confirm playback stops when the watch sleeps.
- [ ] Pin HRRR temperature, change the map centre, then reopen the shortcut. Check the location and cycle, cancel a replacement, and test an intentional replacement. Change fields at a pinned time and compare the approximate crosshair reading to Probe. Verify a sparse Level II cut list, repeat and bounce playback, and turning to stop while frames are loading.
- [ ] Check an SPC area with a hole, a distant point and expired cached data. Compare sounding indices and storm-relative velocity against identical inputs. Confirm the NWS alert path still works independently. Measure memory after MRMS and a dense Level II scan.

## Off-device validation notes

Use the repository Android toolchain and matching debug keys. Build the lite JNI library for arm64-v8a and armeabi-v7a as in build-wear.sh and the phone JNI library with build.sh debug. The phone dev profile is unoptimized. Use a release-profile native build for performance measurements. From android, run the following after the native builds.

```sh
./gradlew :app:assembleDebug :wear:assembleDebug :app:testDebugUnitTest :lite:testDebugUnitTest :wear:recordPaparazziDebug
./gradlew :wear:verifyPaparazziDebug
```

The sounding parity test uses the synthetic Great Plains profile generated by the Rust supercell_profile test and its hypsometric heights. It checks motion, helicity, freezing height and lapse rate against Rust reference values.

The river tests and previews use NOAA ACRT2 gauge metadata, the associated stageflow history and the CatFIM 30 ft extent. The map preview leaves out network basemap tiles. Pinch tests inject motion samples and cannot establish physical recognition accuracy.

Today previews use synthetic hourly and station values for layout tests. Paparazzi renders 456 px and 384 px round displays at 2× density. Comparison, sounding, section and forecast-map instrument previews use synthetic test curves or a colour ramp. They are layout checks only. The radar uses the KATX fixture, the tile uses the Oklahoma City HRRR response and the station row uses KRQO parser test fields with synthetic neighbours and history for plot and chart layout. The static list previews exercise row content and emphasis without emulating native scaling or scrolling. Compare the images by eye before accepting new references. A successful verification against freshly recorded images checks repeatability only.

Run `cargo test -p hookecho-lite` for the standalone engine. The foreground inbox unit test can also be run independently using `rustc --edition 2021 --test` on a harness importing watch_link/inbox.rs as a module. The full application's native unit tests and live paired-device trials remain separate checks.

Street zoom uses a real USGS Topo tile. The zoom-out preview supplies only the four cached child tiles. Report positions, labels and the cursor value in preview images are layout fixtures. Verify motion response, download timing and GPU behaviour on hardware.

The layered radar preview uses the KATX scan over a synthetic temperature colour ramp to test compositing and timestamp layout. It is a layout fixture only.

## Rainfall and excessive rainfall outlooks

Open Rain maps from Today’s precipitation screen, Rain at gauge from a river detail, or Rain & flood risk from phone analysis. The gauge shortcut centres on the reporting station and leaves the saved Today point alone. MRMS layers also work in the radar layer picker.

* MRMS rain rate is an estimated liquid-equivalent rate in mm/hr. Its timeline covers up to three hours. The 1, 3, 6, 12 and 24 hour totals in mm use delayed, gauge-corrected MultiSensor Pass 2 estimates. Each timestamp marks the **end** of the accumulation window. The timeline reaches back 24 hours from the latest available end. Publication delays and missing files can limit availability. Overlapping windows must not be summed.
* The WPC Excessive Rainfall Outlook covers days 1–5. Use the detail view to check the local validity interval. A nearby area may exclude the selected point. The outline is simplified. An empty list gives no assurance of safety. These outlooks describe the risk of exceeding flash flood guidance. Continue to check official warnings and river observations separately.
* Today’s HRRR hourly chart uses the matching point forecast, shows 1-hour amounts in mm or inches and leaves unavailable hours blank. The peak only considers available hours. The probability chart remains separate. Hourly wind and station wind history follow the watch speed setting.

### Phone contract

Update both apps. The phone advertises `hookecho_rain_v1` for new v2 requests. Existing MRMS frame and probe calls accept `preciprate` and `qpe{1,3,6,12,24}h`. Rain frames specify a log scale. Index 0 is missing, 1 is below 0.25 and 2–255 cover the logarithmic range. Probe values come from the underlying grid. The `wpc` service takes field `ero`, day 1–5 and the requested coordinates. It returns up to 20 nearby areas within 500 km under the existing vector response budget. Coverage is CONUS. New fetches need a reachable, compatible phone with internet access. Use Recent maps for saved frames. No new periodic downloads or notification categories are enabled.

### Paired-device checks

1. On a Pixel Watch 4, use only rotation to open Rain maps, select rate, scrub and inspect a point. Switch to 24 h and verify hourly ending times against NOAA. Pan and probe the same frame. Compare with touch controls.
2. Open a distant gauge, check the coordinates, view a WPC area and back out. Verify the saved Today location and warning preferences are unchanged.
3. Lock the phone and request another map. Check progress, failure and retry with the phone disconnected and then reconnected. Check that a saved frame retains its timestamp and independent radar still works.
4. Compare a dry and a partial HRRR forecast. Change precipitation and speed units, then check chart values, missing hours and local times on both sides of midnight.

The rainScale previews use a crop of [NOAA MRMS 24 h Pass 2](https://noaa-mrms-pds.s3.amazonaws.com/CONUS/MultiSensor_QPE_24H_Pass2_00.00/20261214/MRMS_MultiSensor_QPE_24H_Pass2_00.00_20261214-000000.grib2.gz). The test fixture uses GDAL pixel window 600 600 350 250, Float32 values with negative samples masked, bilinear Mercator sampling at 47.75 N, 122.25 W and zoom 8.5 over a 600-pixel span. The gzip stream holds a 1024-byte RGBA palette followed by 256 × 256 indices. The basemap is omitted. The rainAmounts previews use the dry Oklahoma City HRRR fixture.


### Device checks for forecast and map updates

- Assign hourly chance, six-hour peak and NWS warning together. Alternate taps on live readings after cold launch and with HookEcho running. Confirm each destination and the saved point.
- Turn through precipitation windows with the crown. Change the threshold, switch spans, open a peak hour and return. Check local times across midnight.
- With a fresh saved forecast, disconnect the phone. Confirm the tile remains readable and the complications expire at the hour or freshness boundary. Reconnect and refresh. Verify the chosen point and source times.
- Load a basemap, close the process, disconnect networking and reopen a nearby view one to three zoom levels closer. Check the lower-resolution cached backdrop. Reconnect and verify sharper tiles replace it without changing the radar overlay.

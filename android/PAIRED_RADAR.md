# Paired radar and weather

Install the matching Android and Wear builds. Keep any installed faces. No new account, notification category for weather hazards, or continuous background task is required.

## On Android

Long-press HookEcho's launcher icon and choose **Connected watch**. The existing **Settings → Share → Watch faces** entry also opens this panel. Scroll past the controls for the seven face installers.

- Refresh to query a paired device. The watch reports its configured radar, HRRR schedule and Today update interval. Only the phone selected for automatic Today updates can retrieve that point's cached forecast and station summary. Open the watch app for location management.
- To share a map, enable the phone's watch relay and load a radar volume. Open Connected watch within ten minutes. Check the site, coordinates and mode before sending. The recipient reviews the offer in **Phone view**. Delivery means an offer was stored. It does not report that someone opened a view.
- **Quick products** offers up to six choices. The toolbar uses the incoming watch point when present, otherwise the last relayed phone centre. Dismiss an incoming offer to use the phone point. Review each action before applying it. A recent captured phone view can be reopened from this panel. A pane's full layout and styling are outside the capture.
- **Custom complications** edits the watch's Custom A to D. See [Custom complications from the phone](COMPLICATION_STUDIO.md).
- Add **HookEcho Today** from Android's widget picker. This reuses the existing scheduled forecast after a successful refresh. Turn on **Today → Phone updates** for one saved point on the watch. Multiple active subscriptions show an ambiguity notice. The widget reads its cache without making network requests. It shows the current forecast temperature, six consecutive hourly precipitation chances and source time. Missing chances show a dash. After three hours the next widget refresh marks the forecast stale. Android may defer refreshes. Tap to review the companion panel.

## On the watch

| Screen | Crown interaction |
| --- | --- |
| Radar | Press and hold to open the wheel, turn along it and tap to select. With **Rock to select** on (Settings › App › Crown), pausing and turning clockwise, back, clockwise does both. |
| Quick menu | Turn through favorites, then Navigate & places, Radar controls or Weather & tools. A submenu ends with Quick menu. Close or turn past the first item to dismiss. |
| Edit quick menu | Keep one to eight commands. Remove then add to move one to the end. Unsupported tilt and archive commands hide automatically. |
| Radar controls | Switch REF ↔ VEL, return to the previous product, or select Radar status for source time, scan count and map width. |
| Phone view | Review the latest incoming offer, check again, send a point, or restore the previous watch view during the same app session. |
| Storm tracks | Select an official home alert or an estimated pass to inspect its radar location. Read phone trends separately. |
| Storm detail | Choose a cell marked **track**. Select Radar to center the scan position, an NWS item for its bulletin, or a forecast time to center the map there. The radar time stays unchanged. Send to phone shares the pinned track for review. |
| Forecast comparison | Select Jump / Models. Spread shows the difference between the highest and lowest model readings at the cursor. Widest ahead jumps to the first upcoming maximum difference. |
| Flood gauges | Open a gauge to pin it. Up to eight IDs persist independently of the map centre. Move a gauge to first with Use on face. Send gauge offers its location and ID to the phone. |
| Recent maps | Review disk usage, then clear cached phone maps with explicit confirmation. Radar basemaps and saved locations are separate. |

The optional pinch settings include map-only shortcuts for the wheel, previous product, playback, timeline and phone review. The pinch test reports interrupted candidates and the last rejection reason. It measures wrist motion, so verify sensitivity on your wrist.

## GOES infrared satellite

Open **Map layers → GOES infrared** or **Phone analysis → GOES infrared** on the watch. A paired Android phone with the matching native library is required for new scans. The watch can reopen saved frames through Recent maps. A single scan costs the phone about 4 MB on a cache miss. Playback requests unmetered data. Resolution determines the loop limit of 3, 6 or 12 frames at 384, 256 or 192 pixels.

- The crown steps through a three-hour lookback in five-minute increments. **Valid times** jumps directly to a target. **Latest** resolves a new anchor. The GOES timeline is independent of the radar archive. Times use the watch's local clock. Old marks a scan older than 15 minutes.
- Pan with the crown to sample the crosshair, or select Probe for the phone's interpolated brightness temperature. Warm areas are translucent to keep geography visible. This is thermal radiation from clouds or the surface, not an air temperature or precipitation measurement.
- In Map layers, enable Overlay radar with a recent matching reflectivity scan. Check both timestamps. High cloud tops can appear displaced from radar echoes due to parallax. The radar image stays fixed during satellite playback.
- Coverage uses the ABI CONUS sectors. West of 114° W the phone selects GOES-18, including Hawaii. Elsewhere it selects GOES-19, including Puerto Rico. Alaska and Guam are outside the supported sectors. A missing center sample returns a no-data message.

**Source** · Derived from [NOAA GOES ABI L2 CMIPC band 13](https://registry.opendata.aws/noaa-goes/) with HookEcho color enhancement and resampling. NOAA does not endorse this application.

**Transport** · The phone advertises `hookecho_goes_v1`. Existing map-frame and map-probe RPCs use source `goes`, field `ir`, and offsets −180 through 0 minutes. An unpinned request requires zero offset. The response identifies `goes18` or `goes19`, supplies the original midpoint as valid time, and has no model run. A pinned scan must be within 150 seconds of its target. The 2400 × 1400 intermediate grid stays on the phone. The watch receives the usual compressed EPSG:3857 indexed frame, with a linear −93.15 to 46.85 °C scale. Background workers initialize the phone's existing object store from its own private files directory. Android sweeps its 96 MiB GOES cache after each write.

## Outing planner

On the watch choose **Today → Precip → Outing planner**. Select the first row with the crown to cycle through one to four hours. The default is two hours during 7 am–9 pm in the device's local zone. Change **Time filter** to include overnight hours. **Search span** cycles through 12, 24 and 48 hours of available forecasts.

Select a start time for the hourly breakdown, forecast peak wind when complete, and current NWS alerts for the point. Select an hour to inspect it or open simulated HRRR reflectivity. Live radar always opens the current map. The watch sums HRRR hourly precipitation only for a matching point and complete set of hour-ending increments from one recent run. When eligible, Get HRRR amounts offers a separate phone download with confirmation.

On Android, enable Today phone updates for one point from the watch. Open **Connected watch → Plan an outing** after the first forecast arrives. The phone uses that cached location and a 24-hour search. Match the point, forecast issue time, device zone, duration and search settings before comparing results. The planner adds no background jobs, notifications or new Data Layer messages.

The planner lists up to three non-overlapping options. It skips hours that have already started, gaps and forecasts at least three hours old. It ranks by the lowest maximum hourly precipitation chance, then the lowest sum of hourly chances, then earliest start. The percentage describes the peak hour. It does not give the chance for the whole outing. Wind, heat, lightning, HRRR amounts and active warnings do not affect the ranking. Check official warnings before heading out.

## Reading the data

- A radar loop keeps at most one previous compressed product up to 4 MiB for the same site and archive time. A failed refresh can retain a matching loop. Cached and partial states are identified separately. Delayed means the newest scan exceeds 15 minutes. Archive timestamps are historical.
- The storm list ranks up to three remaining NST tracks by projected closest distance to the watch home point. Linear interpolation uses a local tangent plane and ends at the final forecast position, up to 60 minutes from the scan. No estimates appear in archive mode, with insufficient motion, or after 15 minutes. An estimated pass is neither a warning nor a predicted impact. NWS home alerts are independent of track ranking.
- Station gust and dew point use the selected Today point's reporting station. Pressure change compares station pressure to a report within 30 minutes of three hours earlier. These complications expire after 90 minutes. Pinned river stage uses the first pinned gauge's last verified reading, refreshed when viewing gauges, and expires after two hours. No complication initiates a weather download.
- **Next rain time** uses the Today point and rain threshold. **Nearest storm distance** uses the watch home point and the last radar or phone cell scan. These can be different places. Both show `Stale` and `No data` in words. See [the state table](wear/README.md#rain-and-storm-complications).
- Hydrograph trends require recent stage observations about three hours apart. Forecast highs use future bins. A forecast high may occur at the end of the data window and need not be a crest.

## Transfer contract

MessageClient request/reply paths are `/hookecho/view/v1/status` and `/hookecho/view/v1/offer`. Offers are bounded to 1 KiB and carry a version, site, coordinates, product, optional zoom and tilt index, optional NWPS ID, archive epoch seconds (zero for live intent) and send epoch milliseconds. One pending offer is kept with its source node. Offers expire after ten minutes and reject out-of-order replacements. The legacy open path remains available for older builds.

The phone relay contains the last reported radar centre and product, without camera zoom or tilt index. Watch imports keep watch zoom and use lowest tilt for supported Level III equivalents. Other products offer location-only navigation. Watch exports request the corresponding Level II moment when possible. An equal tilt index can represent a different beam elevation. Check the receiving scan time and actual elevation. Radar and gauge offers retain schema 1. For NST cells the same path accepts schema 2 on matching builds. Older receivers decline it. The archive field pins the scan time. The cell ID, optional motion toward true degrees and speed in knots, and up to four ordered [lead minutes, latitude, longitude] positions travel with it. Home coordinates and alert IDs are omitted.

In **Connected watch**, refresh and review the scan date and motion. Request the source time for Level II or choose live radar at the scan point or an estimated position. Each option asks before changing the phone map. The phone opens the coordinates and requests the radar time, without selecting an ID in a different cell tracker. Scan availability and the nearest Level II volume depend on the radar archive. Forecast positions are historical estimates from the stated scan. Only the watch filters live projections to remaining leads from scans up to 15 minutes old. A listed NWS polygon contains the observed scan point. Absence of a match gives no assurance of safety.

Spread uses every model in the comparison, including models on later chart pages. Only exact shared valid times with finite values in the same unit qualify. Accumulated precipitation is excluded because run start times may differ. Gaps hide the corresponding spread. The calculation uses the chart data already on the watch and makes no additional phone requests. Spread describes disagreement among the selected models and does not measure forecast confidence.

## Paired-device checks

1. Verify the same signing certificate and application ID, then test cold and warm launches on a Pixel Watch 4 and phone. Confirm no remote view applies until accepted.
2. Send live velocity, an archive view and a gauge. Try a missing product, an expired offer, airplane mode and a second paired device. Confirm the original location and selected model remain unchanged on rejection.
3. Exercise each wheel group with no taps. Change favorites, restart, scrub frames and spin past an edge. Check double and triple pinch diagnostics while still and walking.
4. Switch REF and VEL rapidly, change tilt, zoom and interrupt the network. Verify source labels and no old product appears under a new heading.
5. Compare pass estimates with the track timestamps. Verify historic data never produces a live pass. Keep official warning access independent.
6. Schedule one point, lock the phone and let Android run the next worker. Compare widget, watch and station timestamps. Disable updates and verify the phone widget clears. Check cache expiry and pressure and stage units.
7. Compare frame latency, memory and overnight drain against the previous build on the same hardware. No physical performance figures are implied by unit or screenshot tests.

8. Disable storm overlays and enter Storms. Enable tracks from the list, open a cell, then leave it open across a scan refresh. Verify the original site, timestamp and ID stay together. Check that stale live projections disappear and archive tracks show no live alerts.
9. Send the track, refresh Connected watch and compare times in each device's local zone. Cancel one request, then try both scan-time and live location actions. Test an old receiver and the ten-minute expiry.
10. Compare HRRR, Nest and GFS temperature. Check the spread against hand subtraction at a shared lead. Turn to a lead missing one model and confirm the cursor spread disappears. Check Widest ahead and verify precipitation totals omit both controls.
11. Enable scheduled Today for one point. Compare the planner on both devices with the same settings, including the 7 am and 9 pm boundaries. Turn the crown through durations and time filters, inspect one hour and return. Check missing HRRR increments and decline a download. Confirm expired forecasts stop producing suggestions.
12. With the phone app closed and screen locked, request GOES IR over Oklahoma City and Seattle. Verify NOAA attribution, satellite, local scan time, and crosshair temperature against the same NOAA scan. Pan across 114° W and confirm the satellite changes. Try Anchorage and an older phone build.
13. On unmetered data play six frames across sunset. Disconnect during asset transfer, reopen Recent maps offline, and reconnect. Verify stale labels, scan gaps, memory use, time to first frame, and that metered connections block new loop downloads. Compare a radar overlay with displaced high clouds.

## MRMS storm analysis

Open Storm analysis under Map layers or Phone analysis. The phone advertises
`hookecho_storm_maps_v1` and handles map-frame and map-probe with source
`storm`. The crown steps through three hours in two-minute increments. The
nearest NOAA scan within 90 seconds supplies the displayed local valid time.
Choose from five-minute NLDN cloud-to-ground activity, MESH estimated hail
size, its 60-minute maximum, POSH severe hail probability, severe hail index,
vertically integrated liquid, and 18 or 50 dBZ echo tops above sea level.

Map pixels retain peaks when zoomed out. Probe reads one native grid cell.
Frame peak and Nearest CG jump to a pixel centre in the downloaded square,
including margins outside the round display. Range and true bearing are
relative to the map centre. A yellow pixel indicates activity somewhere in
the pixel, not an individual strike location. Blank areas may be missing,
below the colour threshold or outside coverage. Never use them to infer
lightning safety. These estimates do not change NWS warnings.

On paired devices, try a locked phone, compare probes with NOAA at matching
times, switch fields while pinned, and check an empty scan, cached replay,
loss of connection and a phone without the capability.

## Watch tiles and quick panels

Add Today, HRRR or Radar from the Wear OS tile carousel or the Pixel Watch
app. Wear OS controls placement. In HookEcho on the watch, open **Settings
→ Watch tiles** to configure them. Settings persist locally.

| Surface | Tap | Customization |
| --- | --- | --- |
| Today | Top opens Today. Lower graph opens the matching cached hourly chart. | Choose precipitation chance, temperature or wind and 6, 12 or 24 hours. Units follow watch settings. |
| HRRR | Header opens Forecast. Each plotted row opens that product. | Choose one to four products, rotate the first to the end, request a reading or change the phone schedule. |
| Radar | Opens the map. With Quick panel enabled, the lower caption opens the cached scan summary. | Enable the panel, set the refresh interval or request a scan. |

Disable **Tap graphs** for whole-tile Today and Forecast shortcuts.
The system owns tile swipes and rotary input. The transparent ProtoLayout
targets launch a separate Wear activity. In a chart, turn the crown, drag
horizontally or tap a point. Use Jump / Tiles for extremes and the tile
menu. Swipe back or rotate past the first point to reach the panel. Choose
another graph, open the main app, adjust tiles or close. Pinch gestures
follow the watch's existing mappings. Charts and summaries read local
snapshots, retain stale labels and preserve missing hours. Opening a
panel does not start a model request. The selected Today location and
the phone's HRRR background location can differ. Check each panel's
coordinates before comparing. Cache updates can arrive between a tap
and opening the panel.

On Pixel Watch 4, try every tap region with one and four graphs, including
a missing product. Change the graph order and confirm the labels and hit
regions move together after refresh. Try airplane mode, old data, both
temperature units, a gap in the hourly series and a time zone change.
Confirm rapid crown input stops on dismissal and side swipes outside the
chart still dismiss it. Check the radar panel and whole-tile shortcuts
with Today set as the launch screen.

## HRRR publication-aware map playback

For hourly HRRR maps the paired phone checks NOAA's public CONUS object
listing for the latest two 00/06/12/18 UTC extended cycles first. A complete
48-hour cycle takes precedence over a newer incomplete extended cycle.
Manual run selection remains available. HRRR 15 min uses its own hourly
cycles and four substeps per published file through hour 18.

A lead requires both GRIB2 and its range index. The phone caches up to
24 listings for one minute. The additive `published` array and third entry
of each HRRR `cycles` row contain minutes from initialization. On the
watch the valid-time list, playback and crown use these leads, even with
internal gaps. Open Run again to check for newly posted hours. Older
phones and older cached images can lack this metadata. A listing outage
can limit a new frame to the verified time alone. Publication does not
guarantee every field can be decoded or the network will stay available.

On a paired phone and watch, check an extended cycle while files are
arriving. Compare the last available time against NOAA, spin past the end,
play a loop, then select a short run and return. Reopen Run after a new
file appears and check that a cached earlier frame does not trim the list.

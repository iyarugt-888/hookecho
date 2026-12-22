# Paired radar and weather

Install the matching Android and Wear builds. Keep any installed faces. No new account, notification category for weather hazards, or continuous background task is required.

## On Android

Long-press HookEcho's launcher icon and choose **Connected watch**. The existing **Settings → Share → Watch faces** entry also opens this panel. Scroll past the controls for the seven face installers.

- Refresh to query a paired device. The watch reports its configured radar, HRRR schedule and Today update interval. Only the phone selected for automatic Today updates can retrieve that point's cached forecast and station summary. Open the watch app for location management.
- To share a map, enable the phone's watch relay and load a radar volume. Open Connected watch within ten minutes. Check the site, coordinates and mode before sending. The recipient reviews the offer in **Phone view**. Delivery means an offer was stored. It does not report that someone opened a view.
- **Quick products** offers up to six choices. The toolbar uses the incoming watch point when present, otherwise the last relayed phone centre. Dismiss an incoming offer to use the phone point. Review each action before applying it. A recent captured phone view can be reopened from this panel. A pane's full layout and styling are outside the capture.
- Add **HookEcho Today** from Android's widget picker. This reuses the existing scheduled forecast after a successful refresh. Turn on **Today → Phone updates** for one saved point on the watch. Multiple active subscriptions show an ambiguity notice. The widget reads its cache without making network requests. It shows the current forecast temperature, six consecutive hourly precipitation chances and source time. Missing chances show a dash. After three hours the next widget refresh marks the forecast stale. Android may defer refreshes. Tap to review the companion panel.

## On the watch

| Screen | Crown interaction |
| --- | --- |
| Radar | Pause, turn clockwise, reverse, then clockwise again to open the wheel. Use the same gesture to select. Long press remains available. |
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

## Outing planner

On the watch choose **Today → Precip → Outing planner**. Select the first row with the crown to cycle through one to four hours. The default is two hours during 7 am–9 pm in the device's local zone. Change **Time filter** to include overnight hours. **Search span** cycles through 12, 24 and 48 hours of available forecasts.

Select a start time for the hourly breakdown, forecast peak wind when complete, and current NWS alerts for the point. Select an hour to inspect it or open simulated HRRR reflectivity. Live radar always opens the current map. The watch sums HRRR hourly precipitation only for a matching point and complete set of hour-ending increments from one recent run. When eligible, Get HRRR amounts offers a separate phone download with confirmation.

On Android, enable Today phone updates for one point from the watch. Open **Connected watch → Plan an outing** after the first forecast arrives. The phone uses that cached location and a 24-hour search. Match the point, forecast issue time, device zone, duration and search settings before comparing results. The planner adds no background jobs, notifications or new Data Layer messages.

The planner lists up to three non-overlapping options. It skips hours that have already started, gaps and forecasts at least three hours old. It ranks by the lowest maximum hourly precipitation chance, then the lowest sum of hourly chances, then earliest start. The percentage describes the peak hour. It does not give the chance for the whole outing. Wind, heat, lightning, HRRR amounts and active warnings do not affect the ranking. Check official warnings before heading out.

## Reading the data

- A radar loop keeps at most one previous compressed product up to 4 MiB for the same site and archive time. A failed refresh can retain a matching loop. Cached and partial states are identified separately. Delayed means the newest scan exceeds 15 minutes. Archive timestamps are historical.
- The storm list ranks up to three remaining NST tracks by projected closest distance to the watch home point. Linear interpolation uses a local tangent plane and ends at the final forecast position, up to 60 minutes from the scan. No estimates appear in archive mode, with insufficient motion, or after 15 minutes. An estimated pass is neither a warning nor a predicted impact. NWS home alerts are independent of track ranking.
- Station gust and dew point use the selected Today point's reporting station. Pressure change compares station pressure to a report within 30 minutes of three hours earlier. These complications expire after 90 minutes. Pinned river stage uses the first pinned gauge's last verified reading, refreshed when viewing gauges, and expires after two hours. No complication initiates a weather download.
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

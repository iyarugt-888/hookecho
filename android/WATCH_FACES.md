# HookEcho watch faces

Tabico and Scope are independent Watch Face Format 2 packages for Wear OS 5 and later. They can coexist on Pixel Watch 4. Both show watch-local 12-hour time and reduce to dim digits in ambient mode. They use no network, location, sensor or background service permissions. Wear OS controls the editor, touch targets and ambient transitions. Crown and pinch navigation are available inside HookEcho.

## Install

Install the updated HookEcho Wear APK on the watch first. Open Today and select a location. Optionally enable phone updates in Today settings for that one location. The existing phone companion supplies the forecast. Install either or both face APKs on the watch. Sideloaded APKs must use the same signing certificate as any existing installation of the same application ID.

With wireless debugging connected to the watch, run the following for the supplied builds.

```sh
adb install -r wear-debug.apk
adb install -r tabico-debug.apk
adb install -r scope-debug.apk
```

Long-press the current face, choose Add, select HookEcho Tabico or HookEcho Scope and open Customize. These packages appear in the face picker. If Wear OS asks for permission or leaves a default slot unassigned, choose the HookEcho provider under Complications. Slot assignments persist separately for each face instance.

## Tabico

The peach palette, handwritten clock, folded calendar, food tin and fishbone follow the supplied reference. The illustrated cat uses the supplied cat photos and sticker reference. The original photos are not packaged. Choose peach, pink, seafoam, lilac or cream. Toggle doodle bubbles and battery separately.

- Tap the cat to open HookEcho at its configured launch screen.
- Tap a date sign or the day number to open Calendar. The hand-lettered calendar uses English abbreviations. Tap the battery value for power settings.
- The raindrop defaults to Today precipitation probability. The footprints default to system steps. Both accept short-text providers, including the HookEcho shortcuts below. Change or hide the bubbles if you repurpose these slots. A missing reading does not mean a zero chance of rain.

## Scope

Choose six palettes, dial markings, shortcut backgrounds, battery, seconds and digit weight. Tap the HookEcho name to launch the app. The six editable slots default to Today temperature, precipitation chance, wind, Radar, Today and Alerts. The top three are forecasts from the same selected Today point. They expire at the end of the hour or when the forecast exceeds its freshness window. Tap for Today.

On either face you can assign shortcuts for Radar, Today, Alerts, Rain, Gauges and Forecast (shown as Models). Rain and Gauges start at the watch map centre. These actions work without cached readings. Other choices include the HRRR tile temperature, nearby radar value and an active NWS warning. These can have different locations. The warning provider uses the watch home point, and a blank slot cannot establish safety. Radar readings expire 30 minutes after the scan. No new notifications or background jobs are scheduled.

## Development and checks

From android, run `bash gradlew :face:assembleDebug :tabico:assembleDebug :wear:assembleDebug :wear:verifyPaparazziDebug`, then `python3 check_faces.py`. The Python checks read packaged face resources and the Wear manifest. Use Google's [validator and memory tool](https://github.com/google/watchface/releases) with format version 2. Rebuild the Tabico bitmap glyphs with `python3 tabico/art/lettering.py` and Inkscape. Export each source SVG at 456 px to the matching drawable-nodpi PNG. The picker previews illustrate sample data.

### Pixel Watch 4 test pass

1. Confirm both faces appear and all options persist when switching faces and restarting.
2. Check noon, midnight, AM/PM, all month signs, single-digit hours and date rollover. Check that ambient hides all decoration and complications.
3. Open each shortcut from a cold start, then repeat with Today configured as the launch screen. Confirm Radar opens the map directly. Alternate precipitation and NWS alerts to check tap routing.
4. Disconnect the phone and let the forecast expire. Reconnect and verify the selected point and units after a refresh. Check radar expiry with refresh off.
5. Test large font settings, empty slots, notification dots, app launch, step permissions and always-on battery usage. Compare the previews with on-device rendering and check that normal crown navigation resumes inside HookEcho.

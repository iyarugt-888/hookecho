# HookEcho watch faces

Tabico and Scope are independent Watch Face Format 2 packages for Wear OS 5 and later. They can coexist on Pixel Watch 4. Both show watch-local 12-hour time and reduce to dim digits in ambient mode. They use no network, location, sensor or background service permissions. Wear OS controls the editor, touch targets and ambient transitions. Crown and pinch navigation are available inside HookEcho.

## Install

Install the updated HookEcho Wear APK on the watch first. Open Today and select a location. Optionally enable phone updates in Today settings for that one location. The existing phone companion supplies the forecast. Install either or both face APKs on the watch. Sideloaded APKs must use the same signing certificate as any existing installation of the same application ID.

With wireless debugging connected to the watch, run the following for the supplied builds.

```sh
adb install -r wear-debug.apk
adb install -r tabico-1.1.1-debug.apk
adb install -r scope-debug.apk
```

Long-press the current face, choose Add, select HookEcho Tabico or HookEcho Scope and open Customize. These packages appear in the face picker. If Wear OS asks for permission or leaves a default slot unassigned, choose the HookEcho provider under Complications. Slot assignments persist separately for each face instance.

## Tabico 1.1.1

Install the new Tabico APK over the previous debug build. The HookEcho Wear and phone apps from the first watch face release still work. The cat is an illustration based on the supplied photo. No original photos are packaged.

Long-press the face and choose **Customize**. Pick **Acrylic portrait** for the new open-eyed tabby or **Sleeping loaf** for the original illustration. **Sleep at night** switches to the loaf at 9 pm and back to the portrait at 7 am watch-local time. Tap either cat to open HookEcho, the AM/PM corner for alarms or a date sign for Calendar. The lettering uses English calendar abbreviations.

Choose from seven palettes, including Berry and high-contrast Paper. **Date in ambient mode** adds a dim date above the clock and is off by default. The cat, decorations and complications stay off in ambient mode.

### Four editable complications

| Slot | Initial choice | Suggested alternative |
| --- | --- | --- |
| Raindrop | Today precipitation probability | Today temperature |
| Paw prints | System steps | Radar near you |
| Lightning | System watch battery | Today wind |
| Above the cat | Empty, shown as a sparkle | Open Radar or a radar thumbnail |

The first two slot IDs are unchanged. Battery is now a complication. Choose Empty in Lightning to remove the reading. If a provider is unavailable, assign it from the editor. Each slot supports short text, a monochrome icon or a small image. Actual types and tap actions depend on the provider. A missing reading does not mean a zero chance of rain.

**Complication text** offers handwriting, system text, or a title and value. The first two use smaller system text for long readings. Choose system text for non-Latin scripts. Use **Show titles and units** for radar intensity and other numbers whose units come from the provider title. Some providers omit titles. Turn off **Doodle bubbles** when changing the original slot meanings. The bubbles are decorative. Tap the reading itself to open its provider.

## Scope

Choose six palettes, dial markings, shortcut backgrounds, battery, seconds and digit weight. Tap the HookEcho name to launch the app. The six editable slots default to Today temperature, precipitation chance, wind, Radar, Today and Alerts. The top three are forecasts from the same selected Today point. They expire at the end of the hour or when the forecast exceeds its freshness window. Tap for Today.

On either face you can assign shortcuts for Radar, Today, Alerts, Rain, Gauges and Forecast (shown as Models). Rain and Gauges start at the watch map centre. These actions work without cached readings. Other choices include the HRRR tile temperature, nearby radar value and an active NWS warning. These can have different locations. The warning provider uses the watch home point, and a blank slot cannot establish safety. Radar readings expire 30 minutes after the scan. No new notifications or background jobs are scheduled.

## Development and checks

From android, run `bash gradlew :face:assembleDebug :tabico:assembleDebug :wear:assembleDebug :wear:verifyPaparazziDebug`, then `python3 check_faces.py`. The Python checks read packaged face resources and the Wear manifest. Use Google's [validator and memory tool](https://github.com/google/watchface/releases) with format version 2. The packaged lettering is checked in. To redraw it, install Inkscape, fonttools and skia-pathops and run `python3 tabico/art/lettering.py`. Export dial.svg and bubbles.svg at 456 px and sparkle.svg at 20 px to their matching drawable-nodpi PNGs. The picker previews illustrate sample data.

### Pixel Watch 4 test pass

1. Confirm both faces appear and all options persist when switching faces and restarting.
2. Check noon, midnight, AM/PM, all month signs, single-digit hours and date rollover. Check that ambient hides all decoration and complications.
3. Open each shortcut from a cold start, then repeat with Today configured as the launch screen. Confirm Radar opens the map directly. Alternate precipitation and NWS alerts to check tap routing.
4. Disconnect the phone and let the forecast expire. Reconnect and verify the selected point and units after a refresh. Check radar expiry with refresh off.
5. Test large font settings, empty slots, notification dots, app launch, step permissions and always-on battery usage. Compare the previews with on-device rendering and check that normal crown navigation resumes inside HookEcho.
6. Update Tabico over 1.0. Check the two original slot assignments and choose a new battery or shortcut provider. Test four simultaneous readings including 100%, five-digit steps, a negative temperature and an image. Change all three readout styles and check the sleeping cat transitions at 7 am and 9 pm.

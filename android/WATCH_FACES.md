# HookEcho watch faces

See [Paired radar and weather](PAIRED_RADAR.md) for quick controls, handoff, the Today widget and station and river complications.

The seven HookEcho faces are independent Watch Face Format 2 packages for Wear OS 5 and later. They can coexist on Pixel Watch 4. All show watch-local 12-hour time and reduce to dim digits in ambient mode. They use no network, location, sensor or background service permissions. Wear OS controls the editor, touch targets and ambient transitions. Crown and pinch navigation are available inside HookEcho.

## Install from HookEcho

Update HookEcho on the watch first. All seven signed face packages travel inside the watch app. The gallery works offline, including when the phone is disconnected. The previews show example readings. Each face keeps its own complication assignments.

- **Watch** — In HookEcho open **Settings → Watch faces**. Scroll with the crown to your preferred design.
- **Phone** — In HookEcho open **Settings → Share → Watch faces · Tabico and Scope**. You can also hold the HookEcho launcher icon and select **Connected watch**. Choose the design, select the connected watch if prompted, then tap the setup notification on that watch. This requires matching HookEcho package IDs and signing certificates on both devices. If notifications are blocked, use the watch gallery directly.

On the watch, grant HookEcho permission to install apps if requested. Return to the gallery, choose **Install**, then **Confirm** and approve the Wear OS prompt. To cancel, use **Cancel setup** or decline the system prompt. If a face is already installed, you can go straight to choosing it.

**To wear the face**, hold your current dial, choose **Add**, select the matching **HookEcho** face and open **Customize**. The OS controls the active face. If your watch blocks third-party installs, use the direct APK route below where permitted. A signing conflict requires a build signed by the original key. HookEcho never uninstalls a face to resolve it.

### Direct APK installation

Install the updated HookEcho Wear APK on the watch first. Open Today and select a location. Optionally enable phone updates in Today settings for that one location. The existing phone companion supplies the forecast. Install your chosen face APKs on the watch. Sideloaded APKs must use the same signing certificate as any existing installation of the same application ID.

With wireless debugging connected to the watch, run the following for the supplied builds.

```sh
adb install -r wear-debug.apk
adb install -r tabico-1.4-debug.apk
adb install -r scope-debug.apk
```

Long-press the current face, choose Add, select your HookEcho face and open Customize. These packages appear in the face picker. If Wear OS asks for permission or leaves a default slot unassigned, choose the HookEcho provider under Complications. Slot assignments persist separately for each face instance.

## Compare precipitation chances

After updating the Wear app, choose **Customize → Complications** on any of the seven faces. Assign **Hourly precipitation chance** and **Peak hourly precipitation chance · 6 h** to separate short-text slots. Existing face installations work as they are. On Tabico, enable titles to distinguish the two percentages.

The peak is the highest hourly chance in the current clock hour and the following five. It says nothing about the cumulative chance over that period. All six hours must be available and the forecast must be fresh. Tap either reading to open the selected Today point’s rain outlook. Choose **Precip windows** to see periods grouped by your threshold, then select one for the peak hour. Back returns to the outlook and then Today.

## Motion and local weather

After updating the Wear app, open **Settings → Watch faces**. Choose **Update** for each older face. The gallery shows the installed and bundled versions. **Reinstall** is available for matching versions. The gallery leaves newer versions alone. No phone update is required.

In the Wear OS face editor, open **Customize**.

- **Favorite animation** lets you pin any one of the six looping effects or switch effects every minute. The default ten-second cycle follows the table below. A slower cycle changes how long each effect stays selected. The animation frame rate stays the same.
- For a quieter layout, turn off **Cat moments** (or **Radar motion** on Scope) and **Animate weather**. Leave **Wear OS weather** enabled to keep a still icon that changes with the reported conditions. This also removes the animated rim.
- Turn off **Wear OS weather** to hide all weather effects. Ambient mode hides all animations automatically.

| Seconds | Tabico and Stories | Scope |
| --- | --- | --- |
| 00–09 | Purr waves | Radar sweep |
| 10–19 | Heartbeat | Expanding rings |
| 20–29 | Sleepy Zs | Moving track |
| 30–39 | Curious question | Sector scan |
| 40–49 | Musical note | Target acquisition |
| 50–59 | Butterfly | Spiral |

These are illustrated effects layered over the existing dial. Stories also add whisker movement lines, cheek blush and eye highlights. The Scope animations are decorative and do not indicate a real detection. Turning off the seconds readout does not turn off animation.

Weather uses the [Wear OS weather data source](https://developer.android.com/reference/wear-os/wff/common/attributes/source-type#weather-condition). Its provider and location can differ from HookEcho Today. The face issues no network or GPS requests. The provider controls freshness. Missing data, an error, code 0 or an unrecognized condition leaves the sky and rim blank. A sunny sky and clear daylight share a sun. Clear and partly cloudy conditions use a moon at night. Rain and snow each have three intensities. Other effects cover clouds, mist, fog, wind, thunderstorms and sleet. No decorative effect constitutes a warning.

The shipped WebP loops run at a nominal 8 frames per second. Wear OS controls actual cadence. From android, regenerate art with `python3 -B -m motion.art` (Inkscape and ffmpeg with libwebp), and refresh checked-in scene definitions with `python3 -B -m motion.layers`. After assembling the debug faces run `python3 -B check_motion.py`. Generate an offline interactive preview using `python3 -B -m motion.preview /tmp/HookEcho.html`. The preview overlays the exported assets on fixed sample dials.

## Tabico Stories

The five illustrated designs install independently. Each has two configurable complications. The defaults follow the artwork.

| Face | Scene | First reading | Second reading |
| --- | --- | --- | --- |
| Window | A star in the window | Today temperature | Watch battery |
| Loaf | Resting on a rug | Watch battery | Steps |
| Moon | Looking up at a crescent | Today temperature | Watch battery |
| Play | Reaching for a fish | Watch battery | Steps |
| Gaze | Front portrait | Watch battery | Today temperature |

Tap the cat or the HookEcho tag to open the app, the date to open Calendar, or AM/PM for alarms. The temperature is the selected Today point's hourly forecast. A dash means no reading is available. The artwork and moon are decorative. The crescent does not track the lunar phase.

Use **Customize** to switch between Honey, Rose, Sage, Ice and Paper lettering or hide seconds. If you change providers, turn off **Default slot icons** to hide the battery, thermometer and step symbols. Both slots also support monochrome icons and small images. The original Tabico keychain remains a separate choice with four slots.

## Tabico 1.4

Wake the face and tap **the cat** or **HookEcho ›** on the lower shelf to launch HookEcho. Both shortcuts target the exported MapActivity on the watch and leave all four complications free. Install the HookEcho Wear app on the same watch. The face alone only supplies the dial. To go straight to radar regardless of the app's start screen, assign **HookEcho · Open Radar** to **Above the cat** in the complication editor and tap its icon.

Install Tabico over the previous debug build. Existing HookEcho Wear and phone apps from the first face release still work. Saved face settings may carry over, so long-press the face and choose **Customize → Cat style → Tabby keychain** to use the new amber-eyed cat. New instances use this style by default. **Smiling keychain** uses closed eyes. **Keychain • day and night** switches to the smile at 9 pm and back to open eyes at 7 am watch-local time. Acrylic portrait, Sleeping loaf and their Sleep at night schedule remain available. No original cat photos are packaged.

**Show seconds** is on by default. The two digits below the month use the system clock and disappear in ambient mode. Tap the AM/PM corner for alarms or a date sign for Calendar. Calendar abbreviations use English lettering.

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

Choose six palettes, dial markings, shortcut backgrounds, battery, seconds and digit weight. Tap the HookEcho name to launch the app. The six editable slots default to Today temperature, precipitation chance, wind, Radar, Today and Alerts. The top three are forecasts from the same selected Today point. They expire at the end of the hour or when the forecast exceeds its freshness window. Temperature and wind open Today. Precipitation opens the rain outlook.

On either face you can assign shortcuts for Radar, Today, Alerts, Rain, Gauges and Forecast (shown as Models). Rain and Gauges start at the watch map centre. These actions work without cached readings. Other choices include the next rain time, nearest storm distance, HRRR tile temperature, nearby radar value and an active NWS warning. These can have different locations. The warning provider uses the watch home point. It says None only for 15 minutes after a check that found no warning, then Stale. A blank slot cannot establish safety. Radar and storm readings turn to Stale 15 minutes after the scan, or to No data when the position they were measured from is over 15 minutes old. The radar picture gives way to the same words. A radar reading names its product, which is reflectivity when the one chosen has no strength. No new notifications or background jobs are scheduled.

## Development and checks

The phone sends a single key from `FaceCatalog` over MessageClient request/response at `/hookecho/faces/v1/offer`. The returned status describes the offer only. It never confirms an installation. Requests expire on the phone UI after 15 seconds, and the local watch notification expires after ten minutes. The private gallery uses the embedded APK for its own build variant. It requires user approval even when unattended watch app updates are enabled. After process death, reopen the gallery and restart any interrupted setup. The next attempt cleans up stale sessions for that face only.

The `:stories` Android application builds five product flavors. Run `bash gradlew :stories:assembleDebug` for the standalone APKs. The watch build includes them automatically. The generated XML and art are checked in. From android, use `python3 stories/illustrations.py` for lettering and symbols (requires Inkscape), then `python3 stories/dials.py` for the scene XML. Refresh the corresponding sample previews after layout changes.

Build the phone native library via `bash build.sh debug` to include the Rust settings entry. Run `bash gradlew :wear:assembleDebug :app:assembleDebug :lite:testDebugUnitTest` and `python3 check_gallery.py` to compare the packaged APKs and previews against their sources.

From android, run `bash gradlew :face:assembleDebug :tabico:assembleDebug :wear:assembleDebug :wear:verifyPaparazziDebug`, then `python3 check_faces.py`. The Python checks read packaged face resources and the Wear manifest. Use Google's [validator and memory tool](https://github.com/google/watchface/releases) with format version 2. The packaged lettering is checked in. To redraw it, install Inkscape, fonttools and skia-pathops and run `python3 tabico/art/lettering.py`. Export dial.svg and bubbles.svg at 456 px, badge.svg at 216 px and sparkle.svg at 20 px to their matching drawable-nodpi PNGs. The picker previews illustrate sample data.

### Pixel Watch 4 test pass

1. Confirm all installed faces appear and all options persist when switching faces and restarting.
2. Check noon, midnight, AM/PM, all month signs, single-digit hours and date rollover. Check that ambient hides all decoration and complications.
3. Open each shortcut from a cold start, then repeat with Today configured as the launch screen. Confirm Radar opens the map directly. Alternate precipitation and NWS alerts to check tap routing.
4. Disconnect the phone and let the forecast expire. Reconnect and verify the selected point and units after a refresh. Check radar expiry with refresh off.
5. Test large font settings, empty slots, notification dots, app launch, step permissions and always-on battery usage. Compare the previews with on-device rendering and check that normal crown navigation resumes inside HookEcho.
6. Update Tabico over 1.0. Check the two original slot assignments and choose a new battery or shortcut provider. Test four simultaneous readings including 100%, five-digit steps, a negative temperature and an image. Change all three readout styles and check the sleeping cat transitions at 7 am and 9 pm.
7. Update over 1.1.1 and test both the cat and the HookEcho button with every pose, including both sides of the day/night switch. Check the button with Doodle bubbles off and a full five-digit step reading above it. Verify TalkBack announces Open HookEcho.
8. Check seconds at 09 → 10 and 59 → 00, turn Show seconds off and back on, and verify ambient mode never shows seconds. Confirm the first reading on wake is current.

9. Try the watch gallery offline. Test grant denial, system cancellation, interrupted setup, successful install and reinstall. Check that the self-updater leaves face sessions intact.
10. Try the phone Share button and launcher shortcut with zero, one and two watches. Confirm that only the selected watch shows the offer. Disable notifications, test the fallback, then check both designs with the phone locked after the prompt.
11. Check each Stories design at noon, midnight and on date rollover. Try 100% battery, five-digit steps, a negative temperature and an empty provider. Verify that turning off seconds and icons persists across ambient mode and that the gallery picks the correct package for every scene.
12. On each face, observe a full minute, the 59 → 00 transition and repeated wrist wakes. Pin each favorite, check the minute cycle for six minutes and verify the selection survives a restart. Test still weather and hidden weather separately with the seconds readout off. Check that ambient mode is still, taps reach the app and slots, and the notification dot stays visible. Compare battery drain with motion enabled and disabled.
13. Check the weather layer with system weather disabled and enabled. Compare the icon with the system provider during the day and at night. Set Today to another location and confirm its complication stays independent.

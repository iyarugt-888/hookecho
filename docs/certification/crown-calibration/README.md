# Watch crown calibration, and coming back to the same place

Base: `19c9f48f70a0bd40e0ac4aa4e16d5a172206f17b`, plus `454edd1` (warning delivery) and `abfade0`
(live sources). The base is `integration/station-watch`, which holds the watch freshness fixes.

**Everything here is synthetic**: JVM tests with made-up turns, and the real activity under
Robolectric. No watch was used. See [Physical watch](#physical-watch-not-done).

> Later change: the three-stroke gesture is now **Rock to select**, off by default so that a turn
> moves at once. A crown already calibrated away from Normal keeps it on. The rest of this page
> describes the gesture as it was measured, always on.

## What changed

**Settings › App › Crown** opens a calibration list.

| Setting | Choices | Default |
| --- | --- | --- |
| Sensitivity | Low ×0.65, Normal ×1, High ×1.5 | Normal |
| Reversal time | Quick 260 ms, Normal 360 ms, Slow 500 ms | Normal |
| Vibration | Off, Normal, Strong | Normal |
| Turn by touch | Off, On | Off |

- **The defaults are the old behaviour.** The gesture is still rest, clockwise, back, clockwise,
  with the same rest (550 ms), wait (360 ms) and stroke limits (12 to 112 px).
- **It is reversible.** A change is tried at once but kept only by **Keep**. **Undo** or leaving the
  screen restores the saved setting, and **Defaults** restores the original.
- **Practise** takes the whole crown, so nothing moves or closes. After three well-shaped tries it
  offers settings that would have recognised all three, or nothing if none would.
- **Turn by touch** makes the screen's rim a crown: a finger drawn round it feeds the same stream,
  so scrolling, stepping, closing a list and the three-stroke gesture all work by touch.

![The calibration list](list.png) ![Keep and Undo](keep.png)

**After the activity is rebuilt** (process death, a configuration change), the watch returns to the
same screen, with the same way back. Before, it went to its start screen, or followed the tile or
notification that had first opened it again.

Selections are saved as ids, never as observations:

| Selection | Comes back when |
| --- | --- |
| NWS alert | It is still in force in a fresh NWS reply |
| Tracked storm | The same radar still lists the id, in a scan at most 15 minutes after the saved one and at most 15 minutes old. Archive: the same scan only |
| Phone storm cell | The phone's table is still fresh |
| Phone view to send | It is under ten minutes old |
| Forecast, station or place | Always: they are places, and their data is fetched again |

Otherwise the watch says so and goes up to the list. While the source has not answered, it says it
is checking.

## Before and after

The same two activity tests, on the base code and on this commit:

| Test | Base | Now |
| --- | --- | --- |
| Dashboard → Alerts, rebuild | **Fails**: back on the dashboard | Still on Alerts; back leads to Dashboard, then the map |
| Opened by a tile, went back to the map, rebuild | **Fails**: the tile's screen opens again | The map stays |

## Synthetic input

| Case | Result |
| --- | --- |
| Fast reversals (90 ms) | Recognised at the default |
| Slow reversals (420 ms) | Not at the default; recognised with Slow |
| Small strokes (9 px) | Not at the default; recognised with High |
| Large strokes (150 px) | Not at the default; recognised with Low |
| Cancelled part-way | Every pixel held back is given back |
| 36,000 random turns with backlash, over all 9 settings | No false activation |
| Back and forth without a rest first | No activation |
| Rim: once round | 597 px of crown travel, either way |
| Rim: the three strokes, 8 frame steps, closing a list | Same as the crown |
| Rim: tap, swipe in from the edge, pan crossing the rim | Not taken as a turn |
| 500 random hands | Every suggestion offered was recognised by the real gesture |

The known accidental case is unchanged: from rest, rocking clockwise, back, clockwise within the
stroke limits *is* the gesture.

Slow has a cost, and the screen says so: after a rest, the first clockwise turn is held for the
reversal time (500 ms instead of 360 ms) before it moves anything.

Advanced model and run controls are untouched.

## Physical watch: not done

No watch was available, so none of these is known:

- how a real Pixel or Galaxy Watch crown maps to pixels, and whether Low, Normal and High suit it;
- whether the haptics feel different, since Strong depends on the watch's own effects;
- how the rim works under a real finger, and with the system's back swipe;
- **energy use**. The change adds no timers, sensors or background work, but nothing was measured.

To measure: practise 20 gestures at each reversal time with two people; scroll normally for ten
minutes and count false activations; then compare `adb shell dumpsys batterystats` over an hour of
use with vibration Off and Strong.

## Checks

```sh
cd android
./gradlew :wear:testDebugUnitTest          # 348 pass (21 new)
./gradlew :wear:testDebugUnitTest --tests '*CrownTuneTest' --tests '*RecreationTest'
```

`./gradlew :wear:lintDebug` fails with one error that is also on the base: the tile preview image in
`AndroidManifest.xml:123` is under 384 px. This change does not touch it.

## Not verified

- Anything on a physical watch, as above.
- An alert or storm coming back through the whole activity. The rules for them are unit-tested; the
  activity test had no network.
- Pages inside Weather Studio are not restored: it reopens on its first page.

## Files

- `CrownTune.kt`, `CrownLab.kt`, `RouteRestore.kt` (new)
- `Crown.kt`, `CrownGesture.kt`, `Dashboard.kt`, `MapActivity.kt`, `SettingsScreen.kt`,
  `WatchSettings.kt`
- `CrownTuneTest.kt`, `RecreationTest.kt` (new), `ScreenshotTest.kt`
- `android/wear/build.gradle.kts`: Robolectric and Compose UI test, for tests only

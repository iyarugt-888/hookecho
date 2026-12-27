# Watch: model runs read, saved and compared without the phone

Base: `e7d2f499`. Checked with Robolectric and Paparazzi on 228 dp and 192 dp round screens. **No watch was used.**

## Where

- Dashboard → **Models on watch**; the map's quick menu → Weather & tools → Models on watch.
- The phone forecast screen → **Models on this watch**; its chart → Jump → **Compare runs**, at the same place and field.

Choose place, model (HRRR, RAP, GFS), field and the hour to open at; **More → Save as favorite** names it. The chart
says the cycle (00Z), when it was read, the hour in local time and in Z, and the forecast hour. The crown, ‹ › or a
tap on the chart moves the cursor. **More** has: compare with a run, biggest change, runs, refresh, settings, Radar.

![Favorites; one run; the change; the same on a small watch; hours missing; totals that cannot be compared](watch.jpg)

## How it behaves

- NOAA's NOMADS cuts each hour down to the few grid points around the place: about 200 bytes. A place rounded to
  0.01° is sent to NOAA. Requests are spaced to stay under its limit, and stop when the screen goes dark.
- Only listed runs and hours are offered. "Latest" is the newest run that reaches the chosen hour. A newer one is
  announced, not swapped in; a pinned run stays that run.
- Changes are at the same valid hour. A missing hour is a gap in the line and "No value". Different places,
  quantities (GFS reduces pressure its own way) and accumulation spans are refused, with the reason.
- What was read is kept (24 lines at most, pinned ones spared): offline the last complete chart opens with its age.
  An interrupted reading goes on from where it stopped.

## Tests

`PointRunsTest` and `ModelWorkspaceTest` run over 143 recorded NOMADS answers of 2026-12-27: the latest run moving,
the pin staying, crown and buttons, missing hours, a lost connection, cancelling, offline, a rebuilt activity.
Whole watch suite: 397 passed, 0 failed, 0 skipped.

Against the live service once, from this machine: all fields of the three models read at Seattle; the HRRR
temperature line then published (43 h) took 24 s.

## Limits

- 48 hours at most. GFS has no hourly rain. RAP's list of runs took 15 s.
- A pinned run the server has dropped (about two days) works only if it was read before.
- Radar, the phone's own forecasts and the complication editor are untouched.

New: `PointRuns.kt`, `ModelWorkspace.kt`, two test files, `nomads_hrrr_20261227.zip`. Small edits: `Chart.kt`,
`MapActivity.kt`, `MapMenu.kt`, `QuickRadar.kt`, `Dashboard.kt`, `PhoneScreens.kt`, `ScreenshotTest.kt`.

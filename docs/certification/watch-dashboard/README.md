# Watch dashboard: pinned models, radar and the change tile

Assignment 32. Base `3d58c5f6` (on `feat/wsv3-redesign` `0a84fb83`).

![Large and small round dashboards with a warning, a change and a missing hour; a pinned radar scan; the tile alone, with a warning, with a missing hour and dated](watch.jpg)

Layout renders of the watch's own screens and tile. The model lines are HRRR runs recorded from
NOMADS (00Z 27 Dec against 18Z 26 Dec 2026, Oklahoma City) with one hour taken out; the scan is one
recorded KATX scan; the warning is from a recorded NWS answer and put beside them for the picture.

## On the watch

- **Pin a model line**: Dashboard, **Models on watch**, open a chart, move the crown to the hour,
  **More**, **Pin to dashboard**. It keeps place, model, field, hour and the run it is compared
  with, or "the run before" when none is pinned.
- **Pin a radar product**: Products, last row, **Pin to dashboard**: radar, product, tilt and place.
- The model card shows the signed change at that hour, both runs, both lines, the next hour whose
  change is worth naming, and when it was read. The radar card shows the last scan, its strongest
  gate within 15 km of the pin and its age. A tap opens that same view, on the runs shown.
- **Edit dashboard**: tap a card to move, hide or remove it. An order saved earlier is kept; a new
  pin goes first. Six pins at most.
- **Model change** tile: value, hour, runs and a small chart; a warning in force at your location is
  named above it and opens the alerts. **Refresh** reads the pin again. **On the tile and face** in a
  pin's menu chooses which one.
- **Model change at a pinned hour** is a new option for watch faces. Custom A to D are unchanged.

## What it does not do

- A missing hour is written as missing ("No f09 in 00Z", "—" on a face), never as zero, and no other
  hour, run or field takes its place. A change that rounds to nothing says "No change".
- The tile and face never read the network. The tile's pictures are drawn beforehand, one for each
  state it will go through: with the warning, after it, and out of date. The watch steps through
  them by the clock, also without a connection.
- A comparison of one certain run stays under its full dates and is not called current.
- Pins are read every 3 hours by default (off, 1, 3 or 6 h), never on a low battery unless you ask,
  about 13 hours of each run at 200 bytes an hour. Radar pins are read only while the dashboard is
  open or when asked.

## Tests

- `PinTest` 5 and `PinJourneyTest` 3: recorded runs, hidden hours, late publication, a run gone from
  the server, expiry and dating, old card orders; in the real activity on a 192 dp round screen:
  pin, open, rebuild, move, remove, launch from the tile, the host timeline.
- All watch tests: 424 passed, 0 failed. The debug app builds.

## Limits

- Not run on a watch: tile timelines and the face picker were checked through their data, not on a
  device. Each watch keeps its own pins; they are not copied between watches.
- The first reading of a pin takes about 15 seconds, because requests to NOMADS are spaced out.
- "Worth naming" is fixed: 3 °F, 5 kt, 250 J/kg, 2 hPa, 1 mm an hour, 2.5 mm in all.

## Files

New: `Pins.kt`, `PinWorker.kt`, `PinCards.kt`, `PinTile.kt`, `PinTest.kt`, `ic_model_change.xml`,
`model_tile_preview.png`. Changed: `Dashboard.kt`, `MapActivity.kt`, `ModelWorkspace.kt`,
`PointRuns.kt`, `ProductsScreen.kt`, `TileControls.kt`, `WarningComplication.kt`,
`WatchSettings.kt`, `AndroidManifest.xml`, `strings.xml` and three tests.

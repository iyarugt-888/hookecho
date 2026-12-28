# Watch pins: the pinned hour first, and a refresh queue

Assignment 40. Base `e13afd19` (on `feat/wsv3-redesign` `e332b2fc`).

![A newer run on its way under the last comparison, and the queue on small and large round screens](pins.jpg)

Layout renders of the watch's own screens over HRRR runs recorded from NOMADS.

## Before and after

Two pins on one place and run (hours 3 and 6), over the recorded runs, with the app's own 0.55 s
between requests and 0.3 s given to each answer. Same machine, same test server.

| | before | after |
|---|---|---|
| first pin's value | 15.7 s | **0.85 s** |
| first pin's comparison | 15.7 s | **2.5 s** |
| second pin's value / comparison | 15.8 s | 1.4 s / 3.1 s |
| both curves complete | 15.8 s | 15.2 s |
| requests / asked twice | 29 / 1 | 28 / **0** |
| bytes | 158,945 | 137,625 |
| opened again, all kept | | 1 to 2 ms, no request |

The answer time is made up; a watch's own radio will be slower. The spacing NOMADS asks for is kept,
so the whole curve takes as long as before.

## On the watch

- A pin opens on what it last read, with its run and age. Its card says so too, and stays up while
  a newer run is read: "New 03Z: 37°F · comparison next".
- All pins get their own hour first, then that hour in the other run, then the curves. An open chart
  reads in the same order. A value with nothing to compare it with yet is not shown as a change:
  the tile and face say "—".
- The dashboard, workers and charts share one reader. An hour two of them want is asked for once.
- An older run, or a reading begun earlier, never replaces a newer one, and a comparison stays until
  there is another.
- **Refresh queue** (dashboard, under Refresh pins): each pin with where it stands, why it waits and
  when it is next. A tap cancels, retries or reads it; **Cancel all** and **Read all now** on top.
  What was asked for with no signal is read when there is one, also after a restart.
- **Name changes from ...** (Edit dashboard, a pin): the pin's own threshold in the units shown.
  Card, tile and face go by it; a smaller change is drawn quietly and says "under your 5.0°F".
- By itself nothing is read on a low battery, and now not with the battery saver on either. Asking
  by hand still works. Tile and face never use the network, and name a warning first, as before.

## Tests

- `PinReadingTest` 6 and `PinQueueTest` 5: order of reading, three pins and a chart at once with no
  request made twice, old results, thresholds in every unit, a missing comparison, cancel in the
  middle, no connection, restart, battery saver.
- `PinJourneyTest` 4, in the app itself on a 192 dp round screen with no phone and no network: the
  queue, cancel, a rebuilt activity, the threshold.
- All watch tests: 441 passed, 0 failed.
- Recorded listings show partial publication: a run whose hour is not out is passed over by name.

## Also mended

Drawing the tile twice within a second could delete the picture just drawn.

## Limits

- Not run on a watch, and not timed against the real NOMADS.
- The queue uses the same list as every other menu; the crown was not tried on it separately.
- The battery saver was set in a simulator.

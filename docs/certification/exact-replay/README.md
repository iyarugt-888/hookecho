# Exact replay of a snapshot

Base: `2b3aaeb6`. Checked on the desktop build in the phone layout (390×844) and one desktop layout, software Vulkan.
Data: KTLX, GOES-16 infrared and GLM of 2024-05-07 00 UTC from the public archives, KTLX and KINX of 2013-05-20, and
three small HRRR files made for the test. **No phone was used.**

Before, a reopened snapshot asked for one run per pane, let another time stand in and only said so, brought back
overlays without their times, and left you in the past with no way back to your own screen.

## Where

Menu behind the logo → **Saved views and briefings** → **Open** on a snapshot. It first lists every layer and where it
will come from.

- **Open exactly**: what is not there as saved, radar included, is left off the map. **Fill in the nearest** shows the
  nearest instead and says so.
- The strip over the map counts what is as saved. **Its layers** opens the table: saved and found, why not, and
  **Exact**, **Nearest**, **Off** or **Try again** for each layer alone.
- **Exit**, or any Live control, puts back the screen, clock, drawings and picked storm from before. If the app closes
  during a replay it starts on that screen.
- Moving the clock lets go of the snapshot and says so, with **Back to its moment**.
- The briefing has a table of sources under each picture and a list, **Not on this map**, of what was on and is missing.

![Before opening; back as saved; the table; late satellite; missing scan; expired run; the nearest run](phone.jpg)
![Table of sources and missing data in the exported file](briefing.jpg)

## What is kept

Per layer: pane, source, product, tilt, run, lead, valid or observed time, lightning's window, when it was fetched,
source file or product, units, legend, a sum of the grid's values, the model settings that ask for it, and why it was
not on the map. Warnings, storm reports, stations and outlined areas in view are copied into a file beside the picture.
Not copied, only named: spotters, cameras, placefiles, your own shape files. No address, key or token is stored.
Scans in a case saved offline stay a link.

Of a past moment, layers whose source has only the current one are taken off the map, off the picture and listed as
left out. Snapshots from older versions open as before; layers without a time are listed as unknown and left off.

## Shown by the tests

| Case | Result |
|---|---|
| HRRR smoke of 22Z and reflectivity of 21Z in one pane | Both back; source, file, tilt, run, lead, time and grid sum equal before and after for all 5 layers |
| Today's station and a made-up fire turned on over 2024 | Picture byte for byte the same without them; neither name is in the briefing |
| 21Z run gone (404) | That layer alone off; **Nearest** finds the 20Z run for the same hour |
| Only a satellite scan 25 minutes later | Off, its time named; shown when asked for |
| Scan missing from the radar's list | Radar off, nearest time named; the other four layers as saved |
| No connection | Case saved offline: all back. No case: only the satellite, from the device's cache; the rest blank |

## Two faults found on the way

- **Low sweeps were lost.** Passes of one tilt under 60 s apart counted as one. KTLX's 00:07 file repeats 0.5° four
  times, some 59 s apart, and two could never be shown again, in playback either. The limit is now 45 s (a split cut's two
  passes end 17 to 25 s apart). Loops over such files have more frames than before.
- A snapshot saved on an earlier sweep opened on the last one, 4.6 minutes off here.

## Limits

- The HRRR files are made up and their expiry is a 404 from the test's server.
- The difference of two runs is not kept as one; it is listed as left off.
- Wind animation, contours and lines of fronts are recorded, not copied: left off when reopened.
- A grid's sum tells that values changed, not where. It is not compared across resolutions.
- Copies are not in a settings export or on synced devices, as pictures are not.
- **Nearest** looks four runs either way, and only at the same valid time.

New: `evidence.rs`, `app/exact_replay.rs`, `app/exact_replay_ui.rs`, `app/exact_replay_tests.rs`.

## Checks

Workspace: 3188 passed, 0 failed, 369 ignored. Clippy, the web check and the Android library check exit 0. On screen,
each alone and passing: both `gpu_exact_…`, the three `gpu_views_…`, both `gpu_observe_…`,
`gpu_runs_compare_in_a_few_taps`, `gpu_archive_event_from_the_browser_and_back`, `gpu_archive_replays_opened_files` and
`gpu_strict_playback_moves_every_view_together`. The exported file, in Chromium offline with scripts off: no request but itself,
nothing wider than the window at 390 and 1000 pixels.

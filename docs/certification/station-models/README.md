# From the radar scan into the HRRR and back

Assignment 30. Base `c2926f12` (on `feat/wsv3-redesign` `0a84fb83`).

![The 9:18 PM scan, the HRRR's 10 PM, midnight, and the 23Z run's 9 PM beside the 9:04 scan](scan-to-forecast.jpg)

KTLX and the HRRR as they were on the night of 6 May 2024 (public NOAA files, run through the app
on a software GPU).

## In the app

- **Models** in the bottom row: the first HRRR hour after the scan on the map, where the map is.
  The observed radar is not drawn under simulated reflectivity. **Radar** goes back to that scan.
- Tap the clock for the line: observed scans in green, a mark, then the run's hours in orange. An
  hour that is not published is a thin dash; the time between the last scan and the first hour
  has no frame. The words over it give source, run, lead and time of the frame shown, with the
  date when the line spans two local days. The arrows cross from scans to hours and back.
- Top of the Models list: presets, one tap each, with those used last under them. The star saves
  the model, product or field with its level. The pencil opens the list: name, order, delete with
  Undo, the hour to open at (next after the scan, the present one, or a fixed lead) and whether to
  go to a place. A clean install has "HRRR radar". Models pinned before become presets.
- A forecast for a time already past offers **Radar at 9:00 PM beside it**: a second pane with its
  own clock and product, on the nearest scan within 15 minutes.
- Logo menu, **Recent service errors**: a failed hour has **Try HRRR … again**, which returns to
  that run and hour. The pinned reference run is not changed.

With "Latest", the newest run may be late. The lead then moves so that the time asked for stays.

## Tests

- Unit: `guidance` 5 (gap, unique labels over midnight and the November clock change, missing
  hours, older scans) and `model_presets` 3.
- `gpu_guidance_from_a_real_scan_across_midnight_and_back`: the pictures above.
- `gpu_guidance_live_with_a_late_run_and_a_failing_hour`: late run, a quick pass over many hours
  (at most 8 hours read), failing server, retry, back to live.
- `gpu_guidance_presets_are_kept_ordered_and_reached`: 390 × 844, 320 × 568 and 844 × 390.
- Beside them, passing: `gpu_runs_compared…`, `gpu_forecast_fits_three_screens`,
  `gpu_phone_station_at_every_shape`, `gpu_a11y_every_stop…`. `gpu_runs_compared…` failed once in
  development and passed the four times since; the cause was not found.
- Workspace: clippy with warnings denied and the web build check clean; 3117 passed, 337 ignored (GPU,
  files or network), and 1 failed on a label written wrongly in the test itself, which passes corrected.

## Changed

New: `model_presets.rs`, `app/guidance.rs`, `app/model_retry.rs`, `app/chrome/dock/presets.rs`,
`app/chrome/dock/guidance_bar.rs`, `app/guidance_phone_tests.rs`. Small edits: the phone transport
row, `layers.rs`, `chips.rs` (retry), `models.rs`, `model_context.rs`, `run_browser.rs`,
`pane_gpu.rs`, `overlay_poll.rs`, `model_panel.rs`, `settings.rs`, `view.rs`.

## Limits

- Not run on a phone.
- The line is on the Station phone; the desktop keeps its own timeline. Presets are on both.
- On a live day the line shows about the last two hours of scans; draw to its left end for more.
- In the half-open sheet of a very small phone, search and the filter are left out of Models until
  the sheet is drawn up.
- A preset of an inventory field also has its model's product on, as picking a field does.
- The line gives a scan's start, the row its end, so they can differ by a few minutes.
- The line needs a provider listing to know which hours are missing; the row's playback skips them.

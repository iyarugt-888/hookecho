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
- A preset of an inventory field also has its model's product on, as picking a field does.
- The line needs a provider listing to know which hours are missing; the row's playback skips them.

# Compact controls over the map

Assignment 37. Base `e332b2fc`.

![320 × 568: before; then the compact sheet, hours, a missing hour, runs, search with the keyboard, the editor](compact.jpg)

## In the app

- **Models** under the map opens a low sheet: product, run and hour, with the presets under them (last used first) and
  a line on what is on the map. One control is open at a time. A choice shuts it; the hour's arrows do not.
- **Product** searches every model's products and filters by what is on the map or starred. Enter takes the first.
- An hour that is not out is marked and cannot be pressed. If "Latest" takes the hour from an older run, the line says
  "23Z has no F+5h: this is the forecast of 22Z". With a run pinned it says the hour is not published and shows nothing.
- The sliders button opens the full editor. A choice or Back returns to the low sheet, unless the pin beside the
  presets keeps it open, which is remembered. Then Models opens the editor. Unpinning goes back at once. On its side the phone keeps the panel beside the map.
- Two times of a scan: it begins, and later the tilt on the map ends. The row shows the end of the tilt. The line now
  shows both ("began 9:18, tilt 9:23 PM"), a screen reader hears both from the row, and the scan beside a forecast
  gives both and its distance from the hour.

## Before and after

Share of the screen inside the system bars, HRRR hour on the map, software GPU:

| | Map before | Map now | One control open | Sheet before | Sheet now, at most |
|---|---|---|---|---|---|
| 320 × 568 | 53% | 63% | 61% | 38% | 35% |
| 390 × 844 | 54% | 76% | 72% | 39% | 35% |
| 844 × 390 | 52% | 52% | | 35% wide | same |

Presses from the radar, upright:

| | Before | Now |
|---|---|---|
| Next hour after the scan | 1 | 1 |
| Last preset | 2 | 2 |
| Another run | 2 and a drag | 3 |
| Another hour | 2 and a drag | 3, or 3 with the arrows |
| Search | 2, and a drag at 320 × 568 | 3 |

So a run or an hour takes no drag now, and at 390 × 844 search takes one press more.

## Tests

- `gpu_guidance_low_sheet_and_its_editor`: the three sizes; sheet height; a missing hour; runs; search with a keyboard;
  Back; preset; editor; the same scan, place and zoom after Radar.
- The three guidance tests above, `gpu_runs_*`, `gpu_forecast_fits_three_screens`, the tray tests and
  `gpu_a11y_every_stop…`.
- Unit: the sheet's height with large type, and the search.

Whole workspace: 3154 passed, 0 failed, 353 ignored (GPU, live and measuring tests, run by name). Clippy with warnings
as errors, the wasm check and the Android check are clean. All eleven GPU tests named here passed.

Found on the way: a search field lost the keyboard as it opened, because its identity depended on the room left. Both
search fields now have their own.

## Limits

- Not run on a phone. The keyboard in the test is a smaller screen.
- The forecast files in the size test are made up; the scan test above uses real ones.
- With large type the sheet may pass 35% so that one control still fits.
- Storms and other windows are one press further from the low sheet: the button at the end of the row, twice.

New: `app/chrome/dock/phone_models.rs`. Small edits: `phone.rs`, `phone_transport.rs`, `layers.rs`, `presets.rs`,
`guidance_bar.rs`, `dock/mod.rs`, `app/guidance.rs`, `app/run_browser.rs`, `app/models.rs`, `app/mobile/mod.rs`,
`ui/run_strip.rs`, `ui/model_panel.rs`, `settings.rs`.

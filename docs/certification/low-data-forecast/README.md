# Point forecasts from a few grid points, and how they changed

Base: `0a84fb83`. Run on this machine with software Vulkan at phone size and against the live services. **No phone was
used.**

## Where

Tap the map → **Forecast** → **Numerical model guidance**. **Low data / Whole fields** is under the model list; it is on
by itself on phones and metered links until you choose. **How the forecast changed** is under the comparison.

![Before: whole fields. Low data, a missing hour, the run before, and the service down](low-data.jpg)

## Measured

2 m temperature near Norman, OK, six hours of the same run, one run each way on 2026-12-27:

| Model | Low data | First value | Whole fields | First value |
|---|---|---|---|---|
| HRRR 15Z | 1.2 kB | 0.8 s | 7.3 MB | 3.8 s |
| RAP 15Z | 1.1 kB | 0.5 s | 0.56 MB | 0.6 s |
| GFS 00Z | 1.1 kB | 0.7 s | 5.5 MB | 1.6 s |

Values differ by up to 0.8 °C: low data gives the nearest grid point, whole fields a value drawn between redrawn cells.
Both agree at the grid points themselves within that drawing.

## How it behaves

- Low data reads the HRRR, RAP and GFS from NOAA's NOMADS service, all 15 common products. An answer is used only if its
  own headers give the run, hour, level and kind of value asked for, and its nearest point is within one grid cell.
- A model that only comes as whole fields says so, with a button and its size. A failed small read says why and offers
  the whole field the same way. Neither happens by itself, on any connection.
- Requests share one pace, under a hundred a minute; NOMADS blocks addresses above 120.
- Going further reads only the hours not held. Values read the two ways are never mixed in one line.
- The history compares the newest run held with an older one over the next six hours. If the run before is not held, a
  button reads it and says what it takes. Totals since the start of a run are compared as hourly amounts, since two runs
  start at different times. An hour without a value says why: not read, not published, before or after the run.
- Runs are kept 3 days, or 10 at a place you saved; 16 a line and 8,000 values in all. **Remove this history** forgets a
  place.

## Tests

`gpu_forecast_low_data_and_history` and `gpu_forecast_compares_models_on_request`, each in its own process; 19 unit tests
of the comparison and 4 of the reader, on recorded NOMADS answers. `small_and_whole_agree_live` compared the two ways at
nine places. Whole workspace: 3110 passed, 0 failed, 334 ignored (GPU, live and measuring tests, run by name). Clippy with warnings as errors, the wasm check and the Android check are clean.

## Limits

- The web version cannot reach NOMADS and reads whole fields as before.
- Low data finds the newest run with hour 12 out, trying at most four; it does not list what a run has published.
- A place counts as saved when it is one of your markers; saving one here makes a marker, with a marker's alerts.

New: `wxdata/point_cut.rs`, `point_models/history.rs`, six recorded answers. Edits: `point_models.rs`,
`point_models/{cache,section}.rs` and its tests, `settings.rs`, `construct.rs`, `wxdata/{lib,hrrr}.rs`,
`forecast_phone_tests.rs`.

# Which runs are out, and how forecasts did

Assignment 38. Base `ce6154ee`, on `e332b2fc`.

![The runs of the HRRR over the night the clocks go back; a run picked that lacks the hours; forecasts against a station](runs.jpg)

## In the app

Tap the map → **Forecast** → **Numerical model guidance** → **Model runs**, and **Forecasts against a station** at the end.

- **Latest with the hours shown** reads the newest run that has every hour asked for, or the most of them. Before, it was
  the newest with hour 12, whether or not the hours wanted were there.
- Each run says when it begins, what is out, which hours before that are missing, and how much of it is on this device.
  A run is *not out yet*, *not published* (later hours are there, or it is long over), *not checked*, or *could not
  check*, with the reason.
- A run you pick is read whatever it lacks; its missing hours are gaps with a reason. **Same hours from …Z** reads the
  run before at the same times.
- On mobile data, listings wait for a tap that names their size. Whole fields are still never read without being asked for.
- **Keep this place's forecasts longer** keeps them 10 days. It makes no marker and so no alert; up to 24 places, which
  can be opened from there. Your markers count as before.
- **Forecasts against a station** takes the temperature and wind forecasts held for hours now past and sets each beside
  the airport report nearest in time, at most 15 minutes off and 50 km away. By hours ahead: pairs, mean error with its
  sign, mean absolute error ("mean miss"). Under 10 pairs is marked "few", hours without a report are counted, and models
  are not ranked.

## Measured

2 m temperature near Norman, OK, the next six hours from nothing, live on 2026-12-28 at 01:35Z, one run each way. "Before"
repeats the old search inside the new test. Both ways chose the same runs that time.

| Model | First value before | Now | Bytes before | Now |
|---|---|---|---|---|
| HRRR | 1.8 s | 1.0 s | 1.6 kB | 5.4 kB |
| RAP | 1.0 s | 0.6 s | 1.5 kB | 3.5 kB |
| GFS | 1.3 s | 0.7 s | 1.5 kB | 6.4 kB |

The listing is the added 2 to 5 kB. Asking the bucket for file names only once made one HRRR run 2 kB, from 13 kB.

## Tests

- `gpu_forecast_runs_and_a_station`: a run with hour 12 and not the hours wanted, picking it, the run before, two o'clocks
  on the night the clocks go back, a kept place without a marker, and reopening with the models' services down.
- `gpu_forecast_low_data_and_history` and `gpu_forecast_compares_models_on_request`, updated for the listings.
- Unit: the states of an hour, choosing a run, how long a listing holds, pairing, errors in °C and °F.
- Live: `short_listings_say_what_long_ones_do`, `finding_the_run_live`.

Workspace: 3162 passed and 1 failed, 356 ignored (GPU, network and data tests, run by name). The failure was
`low_data_costs_kilobytes…`, whose limit of 5 kB predates the listings: the estimate now counts them. The limit was
corrected to the two listings plus 5 kB, and the forecast unit tests pass. The wasm check, clippy with warnings as errors
and the Android check pass.

## Limits

- Only the HRRR, RAP and GFS have the picker. The others are found by hour 12 as before.
- Of a GFS run only the hours wanted are listed; over 26 of them, the first 12 and the last. The rest show when read.
- The listing is Amazon's copy and low data reads NOAA's own server. If they differ for a while, an hour is a gap with a reason.
- If the listing fails, the point service is asked for the last hour wanted of up to four runs.
- Station reports are kept only while the place is open, and go back as far as the service has them.
- In the browser the picker works on whole fields, as low data cannot be read there. This was compiled, not run.

New: `point_models/{runs,verify}.rs`. Edits: `point_models.rs`, `point_models/{cache,history,section}.rs`, `settings.rs`,
`wxdata/{run_inventory,metar}.rs`, `forecast_phone_tests.rs`.

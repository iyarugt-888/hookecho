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

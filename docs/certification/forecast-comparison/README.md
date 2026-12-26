# Comparing models at a point

Base: `a803e428ffe7da6be1a4477d29ecf98114492e84`.

Everything here ran on the desktop build with the phone layout forced (`HOOKECHO_PHONE=1`) and software
Vulkan. **No phone was used**, and the metered link was a flag set by the test.

## Where

Station → Forecast (the cloud in the bottom row) → scroll to "Numerical model guidance" → pick a variable
and models → **Show next 6 hours**. Then "Extend to 24 hours", 48 hours, 5 days or Full range; Graph or
Table; ‹ › or a tap on the graph moves one cursor over every model; Retry and Stop are per model; Cancel
stops everything and keeps what came.

![Before asking, quick view with a gap and a failed model, table, kept values with no signal](drawer.jpg)

## What it reads

| Step (temperature; HRRR, NAM nest, GFS, ECMWF) | Said before | Requests | Read |
|---|---:|---:|---:|
| Ordinary open | – | 5 | **0 model files** |
| Next 6 hours | – | 41 | 15.9 MB |
| Then 24 hours | 36 MB | 84 | 36.3 MB |
| Then 48 hours | 86 MB | 166 | 84.3 MB |
| Then full range (10 days) | 41 MB | 136 | 39.7 MB |

One run on 2026-12-26 against the public files, relayed and counted outside the app; the app's own count
is the same. The old comparison began at two days: 242 requests, 123.9 MB. The NAM nest answered 404 for
every run on both days, so it is in no sum: NOAA's public bucket has had no NAM files since 2026-11-03.
The RAP (about 0.1 MB an hour) has therefore taken its place among the models ticked at first; the nest
can still be ticked. Past 24 hours the HRRR has
to change to its newest 48-hour run, which is read from its start: that is why 48 hours costs so much.

With files made by the test (HRRR and RAP complete but for one RAP hour, GFS failing):

| Step | Requests |
|---|---:|
| Quick view | 33 |
| 24 hours: no hour already held is asked for | 67 |
| "Retry RAP", for its one missing hour | 2, both RAP |
| Cancel | 0 after it |
| Another place, Back, open again | 0 |

## How it behaves

- Values are kept by point, model, run, product and hour: at most 4,000, for three days, on disk (the
  browser's own storage on the web). Reopened, they are shown with their age, and nothing is asked for.
- The hours from now on are read before those already over.
- A size is what this device last read, or else one measured for the app. Neither: "size not known".
- On a metered link changing the variable stops at the choice, and a newly ticked model has its own
  "Load … on mobile data". Runs are looked for again by themselves only on an unmetered desktop.
- GEFS guidance is now also read only when asked for on the desktop.

## Tests

Workspace: 3,058 passed, 0 failed, 312 ignored (they need a GPU, a network or files). Clippy with
`-D warnings` and the browser check are clean. One failure already on the base, the reader's startup clock
in a browser (`tests/wasm_clock.rs`), is fixed here.

```sh
cargo test -p hookecho --lib point_models
HOOKECHO_PHONE=1 cargo test -p hookecho --lib gpu_forecast_compares_models -- --ignored --nocapture
HOOKECHO_PHONE=1 HOOKECHO_UPSTREAM=$HTTPS_PROXY \
  cargo test -p hookecho --lib gpu_forecast_requests_with_real_models -- --ignored --nocapture
```

## Limits

- A whole national field is still read for one point; no public source used here serves one point of a run.
- A field picked with "Any field…" is kept for the session only.
- The GDPS has no index, so its size is unknown until it has been read once.

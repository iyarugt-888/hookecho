# Integration of assignments 21–28

The eight commits from `a803e42..2620a14` are one continuous series on the WSV3 redesign baseline.

| Workflow | Entry point and evidence |
| --- | --- |
| Point forecast | [Compare models](../forecast-comparison/README.md) starts with six hours and lets the user extend, cancel or retry. |
| HRRR maps | [Models](../model-run-browser/README.md) lists published runs and pins a reference at the same valid time. |
| Volume | [Cut and read](../volume-cut/README.md) clips a volume, shows a section and reads native gate data. |
| Station tools | [All map tools](../phone-tools/README.md) supports reordering and pinning. The logo menu remains available when the map is too small. |
| Radar archive | [Archive events](../archive-browser/README.md) browses listings and opens one or two sites. |
| Storm analysis | [Storm inspector](../storm-inspector/README.md) follows a selection through the available scans. An ambiguous association is distinct from a measured change. |
| Wear OS | [Models on watch](../watch-models/README.md) opens HRRR, RAP and GFS from the watch without requiring the phone. |
| Offline replay | [Save offline](../offline-cases/README.md) downloads event data and supports resume, export, import and storage management. The basemap is still cache-dependent. |

## Integration findings

- The watch used the last listed forecast hour to decide whether a run contained the preferred lead. An internal gap could cause Latest to open the wrong cycle. Selection now checks the requested hour itself.
- A newly listed cycle containing only hour zero has no accumulation interval. The reader now returns an unavailable result before constructing an empty time span.
- Model rain curves used temperature preference for amount units. They now follow the separate rain preference used by the watch's Today screen, including decimal places and signed differences.

The desktop phone harness uses simulated input, mock responses and software Vulkan. The archived KTLX and KINX data are recorded observations. The green frame-time display and old timestamps in tool-layout captures are test artifacts. The forecast quick-view transfer figures in the linked report are from the contributed public-data run. Local replay byte counts are fixture sizes. No physical device or Nuxrad speed comparison was performed here.

## Radar calculations

Region selection now projects a gate distance once per tilt and skips ranges that cannot hit the requested rectangle. The final coordinate comparison, order and sampling rules stay in place. Six region tests passed in an isolated Rust harness including full-sweep comparisons at two elevations, a box containing the radar, an exact gate boundary and a box beyond the sweep.

A local optimized Rust comparison used one synthetic reflectivity sweep of 720 radials and 1,840 gates at 250 m spacing. The selected 0.1° square yielded identical CSV for 1,065 gates. Across three batches of ten calls each, the original took 779–1,175 ms per batch and the revision took 1.7–5.9 ms. This isolates region selection. End-to-end storm analysis also spends time decoding volumes, tracking and rendering.

## Follow-up from the phone captures

On Station, tap the service status under the scan age or open **Recent service errors** behind the logo. The status appears for up to six seconds when there is room. The logo menu retains up to 12 distinct recent failures for a minute, with expiry paused while reading. The retained messages are local to this session. Copy details explicitly or clear the list. Back closes the reader. On a short map or during a warning banner the menu remains available without a floating service button.

In **Compare models**, the extension buttons show requested sampling frequency and the estimate of remaining model samples and bytes. The 48-hour option requests hourly values, five days requests three-hour spacing and Full range requests six-hour spacing. Individual runs can publish fewer values. Downloaded samples are reused. Sample counts differ from HTTP requests because inventories, retries and field reads also consume requests.

## Integration runs

- The incoming app library passed 1,712 Rust tests with 190 ignored by default. Twelve selected software Vulkan scenarios passed in the default test profile, covering Station tools and keyboard access, forecasts, run comparisons, cuts with and without 3D textures, archive browsing and local files, and offline cases on phone and desktop.
- The thirteenth scenario, an archived storm selection through loss of track, timed out twice waiting for its first measurement in the unoptimized build. With only the wxdata package at optimization level 1 it passed unchanged, including motion and uncertainty checks. This run predates the range optimization above. To reproduce, set HOOKECHO_PHONE=1 and HOOKECHO_MOORE_DIR to the recorded scans, then run `cargo test --config 'profile.test.package.wxdata.opt-level=1' --locked -p hookecho --lib gpu_storm_inspected_through_an_archived_event -- --ignored --nocapture`.
- The release unit test suites passed 76 Android app tests and 400 Wear OS tests including all three new regressions. The verification, certification and web Python suites passed 42, 13 and 3 tests respectively. Four web Node test files passed.

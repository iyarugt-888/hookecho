# HookEcho implementation prompts for Opus 5.6

Use the common instructions and one numbered assignment per session. Start 5, 6, 7 and 8 independently. Start 9 after 5, 10 after 6, 11 after 7 and 12 after 8. Assignments 13–15 can run independently on the forecast integration. Start 16 after 10. Assignments 17–20 build on 5–12. Coordinate changes to shared files before merging.

## Common instructions

Work on iyarugt-888/hookecho in a separate branch based on integration/station-watch (or its merged successor). Record the base SHA. Inspect roadmaps and current implementations first. Preserve existing scientific products, saved data, public account-free operation, legacy themes and platform fallbacks. Implement the requested changes, add focused tests and return a commit with a short list of files, before/after evidence, exact test commands and unverified claims. Keep evidence in a dedicated report under docs/certification. Leave shared indexes, release workflows and unrelated interfaces alone. Do not publish releases, purchase data or claim hardware or competitor results you could not measure. Nuxrad cannot be benchmarked here.

## 5. Android warning delivery and diagnostics

Own the phone alert service, alarm, worker, notification channels and their tests. Trace how a saved point or radius becomes a notification. Implement a local delivery-health record with last successful verification per location, current scheduler, last failure, timeout, missing permissions, and next eligible retry. Expose it from the existing Android notification or settings surface without editing Rust dock or watch code. Preserve official updates and cancellations and prevent duplicates across service/worker overlap and restarts. Test Android 15 timeouts, denied permissions, old responses after location changes, zone and polygon alerts, network loss and reboot. Record which checks need a physical Samsung or Pixel.

## 6. Independent live radar failover and visible latency

Own live source adapters, arbiter, diagnostics and their tests. Complete L2–L4 from the live radar roadmap. Trace independent upstream failure domains. Exercise dropped, late and duplicated sweeps, stalls, a cut transition, failover to an older backup, recovery and archive selection during reconnect. Correlate first byte, decode, accepted revision, GPU completion and presentation where measurable. Keep unknown timestamps unknown. Report p50/p95/p99 and sample counts with clock assumptions. Do not edit archive loaders, strict playback or model scheduling. Provide a repeatable procedure for 1,000 observations if hardware evidence cannot be collected.

## 7. Web startup and resource budget

Own web bootstrap, service worker and scripts/web. Measure the pinned optimized build with existing budget checks intact. Reduce initial gzip payload toward 4,500,000 bytes by deferring optional resources and profiling heavy dependencies. Keep essential radar and warning flows working offline after a successful load. Test cache upgrades, interrupted downloads, corrupted resources, WebGPU loss and WebGL2 fallback. Report cold/warm bytes and times, browser versions, GPU type and retained feature coverage. Avoid changing default native dependencies or hiding resources from the measurements.

## 8. GIS and portable research cases

Own GIS bundles, coordinate transforms, layer restoration and geographic interchange tests. Round-trip a projected multi-layer dataset with GeoJSON, shapefile sidecars and supported KML/KMZ through an independent reader. Verify coordinate order, CRS, geometry, stable IDs, fields and styling. Fix demonstrated losses. Handle malformed, oversized or missing dependencies explicitly. Provide deterministic fixture generation and coordinate tolerances. Avoid changing the shared case schema without a backward-compatible migration. Keep archive transport and shared dock files untouched.

## 9. Wear OS controls and performance

Start from an integrated build containing the watch freshness fixes. Own crown handling and navigation tests. Retain the three-stroke crown gesture and current defaults. Add a reversible calibration flow with adjustable sensitivity, reversal timing, haptic feedback and a touch alternative. Restore nested route and selection after activity recreation without restoring expired observations. Test synthetic slow and fast input, cancellations, jitter, edge exits, accidental activation and touch parity. Preserve advanced model/run controls. Report physical rotary calibration and energy use separately from synthetic results.

## 10. Strict playback and archive performance follow-up

Start from an integrated build containing both archive-demand-prefetch and strict linked playback. Test the combined path for a missing selected scan, cached neighbors, rapid reversal, an active strict worker and return to live. Use the existing Moore fixture harness. Reproduce cold-jump and repeated-step timings on constrained and open links, include transfer volume, and address open-link regressions without sacrificing demand priority. Keep strict presentation atomic and bounded. Record when an external GPU or source is missing.

## 11. Broadcast stability and export

Own the program output, scene readiness and export modules. Exercise independent operator and program cameras, pinned observations, Cue/Take, missing GIS or weather dependencies, loss and recovery of a display, and deterministic playback. Pause or refuse misleading output instead of mixing revisions. Validate timestamps, resolution, attribution and actual encoded frames. Run a 30-minute interactive capture where possible. Separate headless output checks from physical OBS and multi-monitor evidence.

## 12. Detector holdout and evidence quality

Inspect docs/verification/detector-evidence.md and the current detector configuration. Build a new event-disjoint evaluation protocol for the shipped tornado marker. Freeze the configuration, record provenance, exclude all previously consulted events and label independent storm types. Include quiet, weak, distant, non-tornadic and QLCS cases. Report denominators, missing truth, duplicate reports, false alarms per radar-hour, confidence intervals and lead-time censoring. Keep evaluation data out of tuning and leave thresholds unchanged. When no independent observations are available, implement the protocol and report the exact coverage gap.

## 13. Forecast mobile interaction and provider fault testing

Start after the point forecast changes on integration/station-watch. Own forecast_window.rs, app/point_forecast.rs, app/point_models.rs and their fixtures. Capture portrait, narrow split screen and landscape forecasts with deterministic data. Simulate tapping A, B and cached A with late B delivery, a slow hourly grid, an expired observation, severe provider outages, midnight, DST transitions, and locations outside the compiled time zone list. Verify refresh, back navigation, units and TalkBack. Measure requests on an ordinary forecast open, then with model comparison and ensemble guidance selected. Ensure opening the ordinary forecast starts zero model downloads on Station phones. Fix clipping, stale information or unnecessary requests found. Document any device-only gaps.

## 14. Model run and product workflow

Own the Station model selector and run comparison UI in ui/model_panel.rs and app/chrome/dock/layers.rs. Add a compact comparison of two published runs at one valid time. Make an unavailable comparison explicit, with a way back to the selected run. Preserve short/long HRRR cycles, sub-hour cadence, user pins and the original product. Do not show a difference if field, height, units, accumulation interval or valid time disagree. Use local fixtures with missing files, delayed responses and simultaneous panes. Report the taps from resting radar to each task and verify no additional bottom row at rest. Coordinate any required shared model context changes before editing.

## 15. Weather radar accessibility

Own accessibility labels and interaction semantics for Station phone playback, warnings, location and map controls. Preserve the resting 48-point row and distinct map-tools and windows controls. Audit TalkBack focus order, switch input, large fonts, reduced motion, color independence, keyboard navigation and getting out of modal surfaces. Provide accessible alternatives to dragging and long presses. Exercise 320–480 point screens, rotation and inset changes in the existing harness. Preserve alert priority and avoid announcing repeated stale data every frame. Keep Models panel internals and forecast drawer unchanged.

## 16. Experimental volume throughput

Begin after assignment 10. Profile a release build of linked radar, section and smooth-volume playback. Use scripts/certification/playback.py and the Moore test rig. Compare repeated forward, reverse and scrub paths with cold and warm caches. Identify the slowest measured stage and optimize that stage. Keep strict atomic presentation and cancellation. Include bytes retained, peak memory, p95, scan changes per second, missing scans and every blank or mixed pass. Compare identical hardware and inputs. Do not reduce resolution, disable scientific fields or count unchanged passes as new scans. Re-run smooth mode and the gaps/changes test separately.

## 17. Detection reliability and communication

Use docs/verification/marker-holdout/results.md and the frozen protocol. Audit every place the experimental tornado marker reaches the map, storm inspector, saved case, watch, notification and broadcast. Identify any place a user could mistake a marker for a confirmed tornado, an official warning or an all-clear. Improve the wording, timestamp, source and uncertainty disclosure on the surfaces that actually use it. Keep official alerts prominent. Do not tune or change thresholds, reuse the holdout for model selection or edit frozen source files. Test with no marker under an active warning, an experimental marker without a warning, a stale scan, and an archived event. Verify holdout.check_frozen() still passes. Avoid Station playback controls and model panels.

## 18. Repeated archive stepping on a constrained link

Use docs/certification/strict-archive/README.md. Reproduce the regression in time to a complete linked set during five repeated steps at 2500 kB/s. Instrument time waiting for partner volumes, decode, build and presentation with per-scan identities. Optimize only after isolating the cause. Preserve jump and rapid reversal priority, metered phone behavior, disk and memory bounds, no mixed scans and return to live. Report medians, range, transferred bytes, cache state and test machine. Run the three gpu_strict_archive tests separately. Coordinate with 16 and use separate branches. Work on archive demand scheduling only, leaving rendering to 16.

## 19. What actually reaches the display

Read docs/certification/live-fault-matrix/README.md. Extend live latency evidence beyond GPU completion where supported. Match accepted revision, pane, surface generation and presented frame. Never treat GPU submission, GPU completion, redraw request, or a hidden window as observed presentation. Exercise minimize, swapchain recreation, archive transition, one stalled pane and two linked sites. Test clock discontinuities and missing data. Keep unsupported platforms explicitly unmeasured. Document sample counts, missingness and p50/p95/p99 per platform with raw reproducible records. Avoid archive scheduling, model picker, marker and phone UI changes.

## 20. Web regression proof after lazy loading

Use docs/certification/web-payload and scripts/web. Keep all three size budgets intact. Verify the pinned production build after the integration changes, with a throttled network and a service worker upgrading from the previous build. Cover a missing, corrupted, interrupted, stale or mismatched second wasm file and a first click on an unloaded feature. Confirm initially available radar and official warnings survive and retry restores tools without losing the open case. Record every resource, cold and warm time to first useful radar, time to interactive, and feature readiness separately. Keep any fixes isolated to web bootstrap, bundling and tests.

## 21. Reduce mobile point forecast downloads

Start with docs/certification/forecast-phone/README.md and the measured 123.9 MB partial comparison. Trace every request for the selected point, run, variable and valid time. Separate user-visible hours from later hours. Implement demand loading, reuse and cancellation so a user can compare the next six hours without fetching two days. Retain an explicit full-range action and show what remains unloaded. Preserve zero model downloads on ordinary open and no new requests after Back. Test partial provider failure, metered mode, rapid location changes, stale results and crossing midnight. Report request counts, transferred bytes and time to first usable comparison under identical conditions. Own point forecast and point model files only.

## 22. Prove HRRR run comparison with public data

Follow docs/certification/model-runs/README.md. Exercise two public HRRR cycles at one shared valid time. Test native 15-minute and hourly leads, midnight, unavailable leads, unavailable products, swapped arrival order and a run publishing during comparison. Cross-check coordinates, units and signed differences at several points against an independent GRIB reader. Include one accumulation that must be refused. Record source URL, byte ranges and hashes, plus a small reproducible offline fixture where permitted. Fix defects in run_compare and its tests. Keep point forecast, Android bridge and shared model picker unchanged. If public files are inaccessible, provide the replay command and mark real-file results unverified.

## 23. Cold smooth-volume performance

Use docs/certification/volume-throughput/README.md. Isolate the cold smooth-volume bottleneck, including grid creation, upload, first use and allocations. Target lower median and p95 at the same resolution. Preserve the scan, elevation policy, missing data, palette, memory caps and strict linkage. Compare cold forward, reverse and jump paths, then warm playback, on the same machine and twelve Moore volumes. Verify field values before and after. Report regressions and variation with raw measurements. Own smooth-volume preparation and its dedicated tests only. Leave archive scheduling and live presentation untouched.

## 24. Station accessibility on Android

Read docs/certification/phone-a11y/README.md and inspect the latest retry handling in ui/reader.rs. Verify Android startup, delayed view attachment, background and resume, activity recreation and a missing or disabled accessibility service. Keep the app usable on adapter failure. Address modal focus escaping into the map and return focus to the opening control when dismissed. Test keyboard and switch traversal, compact 320-point layout, large text, one-tap Models and the 48-point resting dock. Separate desktop tree tests, Android compilation and actual TalkBack results. Do not claim device verification without a device. Own reader, focus and accessibility tests only.

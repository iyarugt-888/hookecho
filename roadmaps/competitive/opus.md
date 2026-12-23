# HookEcho implementation prompts for Opus 5.6

Use the common instructions and one numbered assignment per session. Start 5, 6, 7 and 8 independently. Start 9 after 5, 10 after 6, 11 after 7 and 12 after 8. Coordinate changes to shared files before merging.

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

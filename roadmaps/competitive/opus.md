# HookEcho implementation prompts for Opus 5.6

Run one assignment per branch. Assignments 5–28 are historical. Start 29–32 together. Start 33–36 after integrating the first group. Use the common instructions with each brief.

## Common instructions

Work in iyarugt-888/hookecho on a new branch from feat/wsv3-redesign. Record the base SHA. Read the current implementation and extend existing tools instead of building duplicate screens. If an earlier part already exists, complete the remaining user journey and improve it. Deliver production code in a commit on your branch. Do not publish a release or push directly to the redesign branch.

Build the user-facing controls, real data path, state transitions, cancellation, loading, unavailable and recovery behavior. Persist user choices locally where relevant. Keep normal use free, public and account-free. No paid dependency, new central service or analytics. Preserve existing saved files, explicit runs, scientific units, source times, independent official warnings and legacy layouts. Station is the priority. Its resting Android playback row stays 48 logical points tall with one-tap Models. Preserve desktop, web and watch fallbacks. Never put synthetic data into a production path.

A successful handoff includes a working feature reachable in the app. A report, benchmark, prototype, test harness or unconnected library alone is incomplete. Run focused regression tests and include a short path through the UI, the commit SHA, changed files, exact test results and remaining limitations. Show before and after when possible. Keep tests and documentation proportional to the code. Do not claim device or competitor results you did not obtain. Avoid unrelated refactors and shared roadmap edits. If another assignment owns a shared file, keep necessary integration edits small and list them in your handoff.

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

## 21. Android point forecasts with on-demand model guidance

Build a usable forecast comparison drawer from Station's forecast button. Work in ui/forecast_window.rs, app/point_forecast.rs, app/point_models.rs and the point provider modules. Keep the official forecast, observation age, local hours and next useful weather change visible without starting any model downloads. The old optional comparison transferred 123.9 MB with one missing provider.

Implement a model picker with a six-hour quick view, extend-to-24-hour and full-range actions. Let users choose models and a variable, remember those choices, see a transfer estimate or an honest unknown and start or cancel loading. Draw model curves with a shared time cursor, readable values and source run times. Add a compact table alternative. Mark gaps, stale data and unavailable models individually. Keep official guidance separate. Let the user retry just one provider.

Implement prioritized requests for visible hours, a bounded cache keyed by point, model, cycle, variable and lead, and reuse completed work when extending. Cancel outstanding work on point change, close or Back. Ignore old responses after reopening. Show cached data offline with its age. Keep metered operation opt-in. The quick view must actually transfer less data than a full comparison. Report counts and bytes for ordinary open, quick view, extension, retry and cancellation. Leave map run comparison to 22.

## 22. HRRR run history, change maps and saved comparisons

Turn the existing two-run comparison into a complete run browser in Station Models. Own model_browser.rs, ui/model_panel.rs, app/run_compare.rs, model pane state and narrowly scoped workspace serialization. Preserve the one-tap HRRR entry. Give the user a chronological run strip with UTC cycle, local valid time, publication state and available forecast horizon for the selected product. Show partial cycles and missing leads without pretending a scheduled cycle has published.

Add a valid-time lock, previous and next available run buttons, swipe and accessible button equivalents. Implement a pinned reference cycle, a fast A/B toggle and a signed change view with an unobtrusive legend outside the sampled point. Tapping a point shows both values, signed change, units and both source times. Support saving and reopening the exact comparison in a workspace, including an unavailable reference after restart. End comparison restores the original pane. Keep other panes independent.

Use actual inventory and data requests, deduplicate and bound adjacent prefetch, cancel stale selections and handle midnight, sub-hourly leads and different cycle lengths. Refuse incompatible grids, accumulation windows and mismatched valid times. Exercise a public HRRR pair and a deterministic offline fixture. If the network fails, still ship the complete working feature and document the untested source path. Do not change point-forecast comparison.

## 23. Interactive 3D volume exploration and faster first render

Build a working volume inspection mode in the existing 3D view. Start in app/view3d_state.rs, loop3d.rs, render3d.rs and the volume builders. Add a draggable altitude range, an adjustable clipping plane and a linked cross-section cursor that reads height, units, scan time and sampled value. Provide numeric controls, reset, quick camera presets and touch-friendly controls that collapse while the map is in use. Persist the chosen camera and clipping settings per pane. Distinguish missing radar coverage from a measured zero.

Make the first smooth volume useful sooner. Reuse prepared tilt data, prioritize the visible selection, cancel superseded builds and bound CPU and GPU memory. If using a progressive preview, label it clearly, preserve scan identity and replace it with the full-resolution volume atomically. Never let another scan appear under the selected timestamp. Keep the existing low-capability fallback usable.

Deliver the renderer, data sampling, controls and cache integration together. Recheck the Moore forward, reverse and scrub paths with clipping on and off, including full-resolution value parity, first usable render, warm playback and memory. Leave archive download scheduling unchanged.

## 24. Station controls that adapt to the map and the user's input

Implement an adaptive Station control layout in the ImGui dock. Work in app/chrome/dock/phone.rs, phone_transport.rs, ui/reader.rs and relevant mobile navigation code. Preserve the 48-point resting playback row, always-visible Play and one-tap Models. Add a user-editable quick tools tray with reorder, pin, reset and overflow. Allow common operations such as changing tilt, changing site, stepping scans, switching products and returning to live without opening a full window. Keep expanded controls transient unless explicitly pinned. Never cover an active warning, radar picker, forecast handle, system inset or keyboard.

Use measured available space. When the map becomes too short for floating buttons, move their actions to a reachable overflow surface. Retain selection and playback through rotation. Implement modal focus containment, Back behavior, focus restoration, large text reflow, keyboard actions and discrete equivalents to gestures. Integrate the existing Android reader startup retries, announcement deduplication and reduced motion. Keep the tools and windows controls distinct.

Ship working customization and accessible navigation with local persistence. Exercise 320×480 split screen, regular portrait, landscape, keyboard and alert arrival during a drag. Keep changes to the forecast and Models panels limited to their existing open and close hooks.

## 25. Archive event browser and synchronized replay

Build an archive event browser reachable directly from Station and desktop. Extend the existing archive controls and strict playback code. Let the user search by site, place and local or UTC date, inspect a timeline of actual available volumes, select an interval and add a second radar. Show scan density, unavailable spans and the nearest synchronized set before downloading the full window. Add recent events, named local bookmarks and one-tap resume at the selected scan.

Implement real inventory fetching and caching, a cancellable queue, bounded lookahead in the current direction and jump priority over stale work. Preserve the requested time when one site is missing. Distinguish exact, nearest and unavailable frames. Include configurable synchronization tolerance, frame stepping, looping, speed and a single action that restores the pre-replay live view. Handle midnight, daylight saving changes, local files, network loss and reentry. Keep archives unmistakably separate from live warnings.

Use the Moore linked fixture to show an actual event opening, a reversal, a gap, bookmark restore and return to live. Report first usable frame and bytes on a constrained link. Keep portable case packaging in 28.

## 26. Storm inspection with scan history and a linked evidence panel

Implement a storm inspector opened by selecting a cell or dropping a point on radar. Extend the existing storm card, history and track tools. Show a selected storm across successive scans with actual source timestamps, reflectivity, available velocity and dual-polarization measurements, motion and trend sparklines. Selecting a sample should move the linked radar view to the corresponding scan and location. Add a local watchlist with multiple storms, a compact comparison view and a direct path back to live.

Keep official alert polygons, measured radar values and experimental detector output visually and semantically separate. Display age, uncertainty, missing products and beam-height limitations. Handle cell splits, merges and temporary disappearance without silently assigning a different storm. Do not infer safety from missing signatures or describe a radar marker as confirmed ground truth. Use existing scientific algorithms. Do not change frozen detection thresholds.

Ship interactive map selection, the history store, the inspector, comparison and navigation. Demonstrate an archived multi-scan event, a missing partner product and track loss. Use existing archive navigation APIs without editing the scheduler or packaging code.

## 27. Standalone Wear OS model workspace and run-change chart

Build a watch-native model workspace reachable from the existing model and chart screens. Keep Level III radar and current manual run selection available without the phone. Let the user save named combinations of location, model, product and preferred lead, reopen one from a compact favorites screen and browse actually available runs. Show cycle time, valid time, local time and source age clearly on a round display.

Add a pinned comparison run with aligned hourly samples, signed change and a crown-controlled cursor. Give users a touch equivalent, a jump to the biggest supported change and one action to return to radar. Skip or mark missing times rather than interpolating across gaps. Reject incompatible units, different accumulation windows and unavailable cycles. Keep pinned runs fixed across background refresh. Preserve state across recreation and bound storage, downloads and battery use. Make the last complete chart available offline with explicit age and a refresh control.

Implement actual data acquisition and reuse, persistence, circular layout, rotary input and navigation in the watch code. Preserve the paired complication editor and its revision protocol. Exercise a moving latest run, a disconnected phone, both input methods, missing samples and a small display. Keep phone model code independent.

## 28. Downloadable offline radar cases with a local library

Extend the current case file and library so users can take an event offline. Implement a Save offline flow that selects actual scans, companion sites and products in a time range, estimates size, shows progress and supports pause, resume, cancel and retry. Add a storage manager listing saved cases, coverage gaps, age and bytes. Allow explicit removal of one case without invalidating a second case that shares its data.

Build a versioned manifest referencing immutable payloads, include source times and provenance, verify file integrity and commit completed downloads atomically. Use a bounded local store and recover after interruption. Add portable export and import with size limits, safe relative paths and clear handling of unsupported or damaged entries. Continue opening old metadata-only case files. Keep credentials, private locations outside the selected case and unrelated preferences out of exports.

Wire the library to real offline playback and linked panes via the existing local-file path. Never substitute live data for a missing archive frame. Demonstrate download, restart in airplane mode, playback, export, import, a corrupted file and safe removal. Leave event browsing and live archive scheduling to 25.

## 29. Low-data point forecasts and local forecast history

Ship a low-data mode in the existing Android Station point forecast comparison. Use the watch PointRuns.kt NOMADS subset workflow as a reference for the Rust providers. Implement actual point or tiny-grid reads for supported variables in HRRR, RAP and GFS, with coordinate-aware nearest-cell selection, run and valid time verification, projection checks and unit conversion. Keep the current whole-field route available as an explicit fallback. Never silently trigger a national grid download after a subset fails on a metered connection. Respect provider pacing, cancellation and partial publication. Reuse samples across lead extensions and remember the user's choice locally.

Add a forecast history panel for a saved point. Keep a bounded local history of fetched cycles. Show how the next six hours changed since the previous run, a cursor with old and new values, and the age of any offline values. Explain missing hours and incompatible accumulations. Allow removal of saved history. Keep the ordinary forecast free of speculative model requests. Own point forecast UI, point model modules and their provider clients. Deliver the production data path and screen together. Compare bytes and time to first value for the same field, place, leads and cycles against the current implementation.

Make the transfer estimate intelligible. The current comparison screen can show a five-day download smaller than 48 hours. Show the number of samples, forecast step, missing fields and bytes still to fetch for each choice. If a longer range uses a coarser interval, label the change before the user commits to downloading.

## 30. One-tap HRRR presets and a radar-to-forecast timeline

Build a Station Models workflow that takes the user from the latest observed radar scan into HRRR simulated reflectivity at the same map position. Let them star presets containing model, product, level, region and time policy. Add named presets, reorder, delete, a recently used row and a one-tap return to the previous observed scan. Keep the existing run browser and pinned reference usable. Provide a default preset on clean installs and persist custom choices across restarts without changing old workspace meanings.

Implement an observation-to-guidance timeline with a visible boundary, unique labels and actual source timestamps for every frame. Show a real gap where no valid sample exists. Never interpolate across the boundary or label simulated reflectivity as an observation. Offer a split view for the valid time of an older forecast beside the corresponding observation. Keep each pane's product, probe and time independent. Prioritize the selected frame, cancel superseded requests, cap adjacent prefetch and keep the normal 48-point row. Own the map model UI and timeline. Leave point guidance to 29. Demonstrate actual model and radar layers, including a late run, unavailable lead, midnight and returning to live.

Fix a visible phone regression while integrating this flow. In the 390 × 844 Station model browser a network failure toast can cover the radar product selector. Anchor service errors clear of the selector, system insets and playback controls. Group repeats into an expandable status entry. Keep official warnings separate and reachable. Exercise the same case with Forecast open, at 320 × 568 and in landscape.

## 31. Storm-relative 3D sections and vertical history

Extend the existing volume cut and section controls into an interactive storm-relative analysis tool. Let a user place a transect across a selected storm or draw one manually. Support motion-aligned and perpendicular sections, distance and altitude scales, linked crosshairs, numeric endpoints, units, terrain or radar elevation reference and reset. Dragging the section cursor must move the map marker and update the sampled product, elevation, beam height and scan time. Do not draw through unobserved space.

Add a time-height view for a fixed point or a followed cell. Build columns from actual decoded tilts, flag stale or missing samples, break tracks on ambiguous association, and let selecting a column restore that scan. Keep selected radar, section and volume synchronized during reverse, scrub and export. Save transect geometry and camera in the local workspace. Implement bounded reuse and cancellation on site or product changes. Own the volume and section rendering path. Integrate with the existing storm inspector via narrow hooks. Provide a usable 2D fallback and an archived Moore demonstration with value checks.

## 32. Standalone watch weather dashboard and glanceable model changes

Ship a configurable Wear OS dashboard that combines the new standalone model workspace with actual radar and official warnings. Let users pin a favorite model line, chosen lead, reference cycle and radar product from their respective screens. Add reorderable cards and a compact round-screen layout showing source, age, units and next meaningful change. Tapping a card must reopen that exact selection. Add a model-change Tile with a small chart and a complication option for a signed difference at the chosen valid hour. Use existing tile and complication mechanisms and supply correctly sized preview assets. Preserve the custom A–D editor and independent watch operation.

Keep calculations and network reads off the tile render path. Reuse published watch snapshots, support refresh on demand, enforce battery-aware limits and expire readings on the host even offline. Keep saved historical comparisons clearly dated. Do not substitute another run, location, level or field. Keep unresolved data distinct from zero. Support crown, touch, large text, recreation, delayed publication and multiple watches. Deliver real watch UI, settings migration, provider wiring and host timelines. Include small and large round-screen renders with a missing hour and a simultaneous official warning.

## 33. Offline map packs and field-ready case playback

Extend Save offline and the local library with selectable basemap coverage, radar sites, boundaries, place labels and the user's chosen overlays. Offer an area picker with a map preview, zoom range, estimated bytes and remaining storage. Use only public sources whose terms permit offline storage. For sources that prohibit bulk caching, implement a downloadable open vector fallback with visible attribution. Do not scrape tile services. Keep the existing scan-only mode.

Store a versioned coverage manifest, share content across cases, resume interrupted downloads, verify complete files and reclaim only unreferenced content. Support upgrading an existing case, removing just its map, and portable export where redistribution is allowed. Preserve old case files. Render from the pack without a network connection and show a precise coverage boundary and missing areas. Never substitute current weather for historical data. Own offline_case, the library, pack renderer and map fallback. Demonstrate cold start without service, two cases sharing map content, a partial download and import on another installation.

## 34. Linked satellite, radar and lightning playback

Implement a combined observation workspace with radar, GOES visible and infrared imagery, and public lightning observations where available. Offer split panes, a movable comparison divider and an opacity control. Include a daylight-aware visible or infrared choice with an explicit manual override. Expose the native timestamp, age and coverage of each layer under a shared cursor. Display lightning counts with their actual time window and source. Add a preset the user can save and reopen.

Implement native-cadence inventories and a shared playback clock with configurable tolerance. A layer lacking a frame inside tolerance must be labeled or blank. Retain independent pane time when unlinked. Keep the first radar usable while companion layers load and bound decoded textures and retries on phones. Wire source-aware probes and export captions to actual displayed revisions. Own satellite and lightning data paths and pane synchronization. Avoid the case library and storm inspector internals. Exercise a sector change, night transition, stale feed, delayed frame and return to live.

## 35. Storm impacts at saved locations with live and archived timelines

Build a location-impact view inside the storm inspector. Let a user select multiple saved points or drop temporary ones and see observed distance, direction, recent motion, closest approach, estimated arrival range and source scan time for each tracked storm. Add a map corridor and an impact timeline. Selecting a time must reopen the underlying scan and evidence. Allow a user to adjust a manual motion vector and reset to observed motion. Persist only intentional choices locally.

Derive uncertainty from track quality and measurement history, and label assumptions explicitly. Withhold estimates for ambiguous associations, implausible speeds, short tracks, old scans and gaps. Do not claim an all-clear or convert predictions into official warnings. Show current official polygon coverage separately, including issue and expiry, and treat recorded warnings as historical. Add a shareable local summary with opt-in location detail and accurate attribution. Own the inspector, saved-point selection and motion geometry. Demonstrate split, merge, lost track, changed direction, an expired warning and replay with no live notifications.

## 36. Saved workspaces and shareable incident briefings

Build an end-to-end workspace library for Station and desktop. Let users save a named view, thumbnail, pane layout, layers, product settings, model reference, selected storm, bookmarks and annotations. Add duplicate, rename, reorder, restore, undo delete and a startup choice. Distinguish a live template from an archived snapshot. Reopening a snapshot must preserve source times or state which data is unavailable. Link existing offline case IDs instead of duplicating their payloads.

Implement a briefing builder that selects saved views and notes, arranges them into a short sequence and exports a self-contained local HTML briefing with embedded images and an accessible text summary. Each scene must carry actual source times, units, stale states, legends and an observation versus model label. Add location redaction, preview and explicit system sharing. Avoid external scripts and untrusted markup. Support cancellation and interrupted writes. Keep credentials, unselected saved places and private history out of the output. Own workspace persistence, library UI and briefing export. Demonstrate round-trip migration, offline viewing and a missing model reference.

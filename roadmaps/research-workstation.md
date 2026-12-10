# Research radar workstation — audit and plan (2026-12-09)

Goal: HookEcho opens outside radar data, interrogates it beside live radar, and produces
reproducible output — account-free, local-first, in HookEcho's own interface.

**Audit baseline `dc3bf1da`** (radar width estimate and survey expansion), reconciled with this
index's [README](README.md) and with every commit after it on `feat/wsv3-redesign`:

| Commit | What it changed | Bearing on this plan |
| --- | --- | --- |
| `3d4839b1` | Tool pages tile: one workstation window hosts every page and card | The Open radar volume page uses it; no plan item depends on more |
| `178d2bfc` | Open Radar Volume, first slice | Item 1 below |
| `e7d4d5c0` | CF/Radial, SIGMET/IRIS and UF import; NetCDF classic reader; support matrix | Item 2 below |
| `8a6a5827` | Zip and URL import; position set by hand beside the file's | Item 2 below |
| `da9d1114` | Pane move/swap | Item 3 below |
| 0ddfb97d | Publication figure presets | Item 3 below |
| f71df254 | Radar swipe between panes | Item 3 below |
| 85e4844e | Wear OS app (map, settings, tile, complication); lite raster made platform-neutral | Platform extensions below |
| 8ffbcc4f | CAPPI as a pane product: own altitude, datum and hatched gaps | Item 3 below |
| 67977924 | Linked map/section/3D replay proven | Item 3 below |
| 978cd1c9 | Per-tilt rain rate as a pane product | Item 4 below |
| 90adedd7 | Attenuation correction as a pane product | Item 4 below |
| ebf44014 | Dual-PRF velocity correction as a pane product; pane products share one module | Item 4 below |
| e13471b5 | JTWC warnings in the tropical tools; MRMS precipitation type on all five domains; Nadocast audit | Item 4 below |
| 2131a78f | Running-app failover, recovery, archive hold and receipt→GPU record | Item 5 below |
| 20281a5e | Native RHI data and view type | Item 2 below |
| 334b1007 | Level II real-time chunk files join into volumes on import | Item 2 below |
| d465b3a2 | 3D view of a file volume orbited by a real drag | Item 1 below |
| `664790f7` | 3D turntable presentation effect | Item 3 below |
| `03a6e000` | DORADE sweep-file reader from the specification; sweep files join into a volume | Item 2 below |
| `b41582e0` | Vertically pointing sweeps: profile data type and time × height view | Item 2 below |
| `10dd40fb` | Projected grids: grid data type and level view | Item 2 below |
| `58882c54` | 3D depth cue presentation effect | Item 3 below |
| `1d97d887` | Rainbow 5 reader from the format descriptions | Item 2 below |
| `76528eef` | GAMIC HDF5 reader from the format descriptions | Item 2 below |
| `5acd155d` | tar and tar.gz archives of volumes | Item 2 below |
| `db3dafb7` | Moving platforms: per-ray positions per sweep and a per-sweep track | Item 2 below |
| `0dea5c68` | Correlation coefficient (N0C) on the watch, the car and the lite page | Platform extensions below |
| `3fae5889` | Storm cell tracks (NST) on the watch map and tile and in the car | Platform extensions below |
| `16e0bca2` | Storm cell tracks on the lite page; lite page checked in headless Chromium | Platform extensions below |
| `ce426cde` | Rotation detections (NMD: TVS, mesocyclone) on the watch, the car and the lite page | Platform extensions below |
| `f95faa28` | Receipt → next frame prepared (present-returned bound), kept apart from GPU completion and scan-out | Item 5 below |
| `4a306b12`, `20dc496f` | Local NEXRAD Level III radial products in Open Radar Volume (real KTLX N0G/N0C and TDWR TOKC TZ0; storm and multi-tilt products refused with a reason) | Item 2 below |
| `e6f09802` | Native RHI panel export with its source stamp; Level III in the picker filters | Item 2 below |
| `374d90bf` | Native RHI sweep drawn on the map | Item 2 below |
| `c7d3dea4` | RHI Show on map, with the line seen in the GPU app test | Item 2 below |
| `b488bad8`, `77ab3edd` | Running-app failover with the real NWS TGFTP mirror as the independent fallback | Item 5 below |
| `17c22802`, `7c051ac6` | Failover and recovery with both upstreams real on the real clock | Item 5 below |
| `02a3b302`, `98d732ac` | Live stream retries a fresh loss streak at 5 s/15 s/60 s; real-feed failover 114.7 s → 16.1 s; two suite failures fixed | Item 5 below |
| this change | Run sheet for the owed Windows, real-GPU browser and physical Android records ([operator-runs](../docs/certification/operator-runs/README.md)) | Items 1 and 5, platform extensions |

Each item is classed by what it still needs: **implementation** (code does not exist),
**integration** (pieces exist but are not joined into the workflow), or **runtime proof** (the
workflow exists; evidence on a named platform does not). Platform evidence is recorded per
platform and never inferred from another: *Linux container* (headless, Mesa llvmpipe), *Windows
desktop*, *browser/WASM*, *Android device*.

## 1. Open Radar Volume

| Part | Before | Now | Still needs |
| --- | --- | --- | --- |
| Level II / ODIM_H5 decoders | existed (`level2`, `odim`, live feeds only) | `wxdata::radar_file`: content sniffing, decode, source record | — |
| Picker, folder, drag-and-drop | absent | multi-file picker and folder (desktop), multi-file picker (browser), single file (Android SAF), window drop | runtime proof: Windows, browser, Android |
| Offline multi-file play in observation order, per-file errors | absent | file radar `<code>-F` per radar; frames ordered by the file's own time; failures, duplicates and cancelled files listed with reasons | runtime proof off Linux |
| Reuse of timeline, inspector, section, 3D, export | — | integration done: frames are archive-shaped names decoded from the files (`volume::fetch` → `open_volume::load`). **Runtime (Linux):** the 3D window shows the file scan, and a real pointer drag orbits it; [evidence](../docs/certification/open-volume/README.md#3d-view-of-a-file-volume-orbited-by-hand) | runtime proof off Linux |
| Geometry, times, units, missing values, processing history | — | source record per file; ODIM `undetect`/`nodata` counts kept though drawn alike; conversion notes; provenance in exports | a distinct `nodata` gate state in the model (implementation, if an analysis needs it drawn) |
| Corrupt files, cancellation, bounded memory | — | tests; 13-volume import peaks with one decode (150 vs 141 MB) | browser memory on a real tab |
| Acceptance demo | — | **passed** on the Linux container, [evidence](../docs/certification/open-volume/README.md). Browser/WASM, headless Chromium on a software GPU: dropping two Level II files opens both in archive order with the source record shown, scrubbing reads the same gate on both scans (28.2 then 23.7 dBZ), the section window opens on the file radar, and the CF/Radial export names its source files; [evidence](../docs/certification/web-wasm-2026-12-09/README.md) | Windows walkthrough; browser: a section gate value through the storm, then a real-GPU run with tab memory; Android device run |

Status: **first import-to-export slice complete on the Linux container**; platform proofs open.

## 2. Format coverage and research workflows

| Part | Class | Notes |
| --- | --- | --- |
| CF/Radial 1.x import | **done (Linux)** | `ncread` (classic + NetCDF-4) and `cfradial_read`; Py-ART XSAPR fixture and the app's own export round-trip |
| CF/Radial 2.0 import | runtime proof | group-per-sweep layout read; no CF/Radial 2 file from another tool available offline (installing a writer was not permitted here) |
| SIGMET/IRIS RAW, UF | **done (Linux)** | `wxdata::sigmet`, `wxdata::uf`; Py-ART XSAPR fixtures, values checked against Py-ART's own tests |
| DORADE | runtime proof | **Implemented from the specification** (`03a6e000`, `wxdata::dorade`): SSWB/VOLD/RADD/PARM/CELV/CSFD/SWIB/RYIB/ASIB/RDAT/QDAT, either byte order, 8/16/24-bit, f32 and f16 fields, HRD run-length coding, RHI and airborne scan modes, per-ray platform position; sweep files of one volume join in time order on import. Covered by synthetic round-trip tests only. Still needs one real `swp.*` file (EOL data support or a user) to prove values, times and geometry against another reader; public DORADE sets are order/FTP only (searched 2026-12-10) |
| Folder import | done (desktop) | `open_volume::folder`, not recursive, 2,000-file cap |
| URL import | **done (Linux)** | page field → `open_volume::fetch`, size-capped; loopback-server test. Browser builds are subject to the server's CORS headers (runtime proof open) |
| Sweep grouping | **done (Linux)** for ODIM single-sweep `SCAN` files and NEXRAD Level II real-time chunks | Chunk files (`YYYYMMDD-HHMMSS-NNN-S/I/E`) from one folder, drop or zip join into one volume in sequence order, read part by part on demand; gaps and a missing end chunk are named in the notes, no start chunk is refused once with the reason. A real 55-chunk KTLX volume joins byte-identical to NOAA's archive file of it. [evidence](../docs/certification/open-volume/README.md#real-time-chunks) |
| Bounded archive handling (zip, tar, tar.gz of volumes) | **done (Linux)** | members read on demand with per-file caps; held bytes counted once per archive; tar and `.tar.gz` (`5acd155d`) told apart by content, a `.tar.gz` inflated again per member under the 512 MB cap |
| Support matrix of the guide's remaining formats | done | [`docs/radar-formats.md`](../docs/radar-formats.md) |
| Native RHI as a data and view type | **done (Linux)**: `wxdata::rhi`, `radar_file::open_rhi`, `ui::rhi_window` | An RHI-only CF/Radial, SIGMET/IRIS or UF file opens as native RHI sweeps (rays as measured, values unpacked) in its own range–height view: nearest measured ray within half the ray spacing, no interpolation, far side of a horizon-to-horizon sweep to the left, hover names the native gate, source page beside it. Two real Py-ART files; GPU app test drops both. [evidence](../docs/certification/workstation/README.md#native-rhi). **Save panel…** writes a 1200 × 500 PNG with the source stamp in a PNG text chunk ([evidence](../docs/certification/workstation/README.md#saving-an-rhi-panel)). While the view is open, every map pane draws the sweep's azimuth line, and **Show on map** frames it in the active pane. Both are seen in the GPU app test ([evidence](../docs/certification/workstation/README.md#the-rhi-on-the-map)) |
| Moving radars, projected grids, profilers as data/view types | runtime proof | a moving platform is read with per-ray positions kept on each sweep and drawn from the first; its track is a data type of its own (`wxdata::platform`, `db3dafb7`): each sweep's start → end, heading, speed and its distance from the drawn position on the source page; vertically pointing sweeps now have their own data and view type (`wxdata::profiler::Profile`, the time × height window, `b41582e0`), tested on synthetic stares only; projected grids have their own data and view type too (`wxdata::grid::Grid`, the projected grid window, `10dd40fb`), tested on a synthetic Py-ART-layout grid only. **Blocked on real fixtures.** The Py-ART 2.3.0 wheel was checked on 2026-12-10 and has none that fit. `example_cfradial_cr_raster.nc` is a corner-reflector calibration raster, not a profiler. `example_mdv_grid.mdv` is a projected grid cut at 8,134 bytes, and its own script says data past that point is random, so it cannot check values. There is no moving-platform file. Needed: a CF/Radial or DORADE airborne or ship volume, a CF gridded radar file (Py-ART, LROSE or another tool), and a vertically pointing profiler file (for example ARM KAZR or a wind profiler) |
| Original metadata beside manual position override / processing | **done (Linux)** | Position on the page; the file's position stays on the page, stamp and provenance; conversion notes list every applied change |

## 3. Analyst workflow gaps

| Part | Class | Notes |
| --- | --- | --- |
| CAPPI as an independently configurable map-pane product, explicit height datum and coverage gaps | **done (Linux)**: `app::cappi_pane`, `wxdata::cappi`. Each pane has its own altitude and datum (MSL or above radar), with the antenna-height source shown and gaps hatched and counted; [evidence](../docs/certification/workstation/README.md#cappi-as-a-pane-product). Windows/WASM/Android runtime not run | `ui::cappi_window` is window-only, one shared altitude |
| Radar swipe comparison | **done (Linux)** | was missing: the old swipe was model-field only. Now palette › Swipe with the next pane draws two panes in one place with a draggable split, one camera, and each half keeping its own input. [evidence](../docs/certification/workstation/README.md) |
| Pane move or swap | **done (Linux)** | palette: Move pane to the main place / Swap pane with the next; places swap, panes and their GPU state do not. [evidence](../docs/certification/workstation/README.md) |
| Linked map/section/3D replay | **done (Linux)** | scrub and play keep the map, the section and the 3D grid on one scan, each labelled with its own scan. At 4 fps on a CPU renderer the 3D trails by one labelled frame and lines up on pause; [evidence](../docs/certification/workstation/README.md#linked-map-section-and-3d-replay) |
| Stamped export | done for file panes | source stamp painted on the pane; live panes carry the network credit only |
| Publication figure presets on the capture path | **done (Linux, desktop)** | single/double column and slide; clean frame, crop to pane, size down only, `pHYs` + source/provenance in the PNG. [evidence](../docs/certification/workstation/README.md) |
| Optional 3D presentation effects | **turntable and depth cue done (Linux)**; the rest unscoped | Started now that the rows above are closed on Linux. The 3D window already had MIP, Translucent and Lit rendering; it gains a **Turntable** (8°/s orbit with no input, a drag takes over, stalls never jump), unit-tested and seen turning in the acceptance run, and a **Depth cue** (far side darker, colour only), seen darkening the GPU capture in the acceptance run. Further effects need a scope from the maintainer. [evidence](../docs/certification/open-volume/README.md#3d-view-of-a-file-volume-orbited-by-hand) |

## 4. Science and weather layers

| Part | Class | Notes |
| --- | --- | --- |
| Per-tilt rain rate | **done (Linux)**: `wxdata::rainrate`, `app::rain_pane` | stated Z–R (three relations), hail cap at 53 dBZ, optional R(KDP) with thresholds and clipped KDP refused. The original value is read beside the rate; reflectivity bytes are unchanged. [evidence](../docs/certification/workstation/README.md#per-tilt-rain-rate). Not validated against gauges |
| Attenuation correction | **done (Linux)**: `wxdata::attenuation`, `app::attn_pane` | linear ΔZ = α(ΦDP − Φ₀) at a stated band (from Level II, file attributes, network, or set by hand; refused when unknown). Per-ray QC (ρhv, 10 dBZ, circular Φ₀, unwrapping, texture, running max). Original read beside it; negative controls in tests. [evidence](../docs/certification/workstation/README.md#attenuation-correction). Not validated against a reference |
| Dual-PRF velocity correction | **done (Linux)**: `wxdata::dualprf`, `app::dprf_pane` | PRF pair from the file (refused when single-PRF or not stated). Median-reference unfolding by 2k·Vh or 2k·Vl, re-decided each pass from the original; changed gates marked; original read beside it. Real DWD Isen 800/600 Hz fixture plus negative controls. [evidence](../docs/certification/workstation/README.md#dual-prf-velocity-correction). Not validated against a reference |
| Precipitation-type source coverage | **done (Linux)**: `mrms::PRECIP_TYPE_DOMAINS` | MRMS PrecipFlag now follows the pane's centre across all five MRMS domains: CONUS, Alaska, Hawaii, Caribbean and Guam (grid edges from the files, 2026-12-09). Domain choice and catalog mapping are regression-tested; a live test decodes all five. [audit](../docs/certification/workstation/README.md#item-4-source-audits). No source outside the US domains |
| Nadocast | **audited: blocked** | No code. nadocast.com and data.nadocast.com could not be reached from the build container (2026-12-09; retried 2026-12-10 on an unrestricted network: the upstream connection closes during the TLS handshake, so this is the route to the site, not a policy), so the product format is unverified. Needs runtime proof from a machine that reaches the site before any implementation. [audit](../docs/certification/workstation/README.md#item-4-source-audits) |
| JTWC | **done (Linux)**: `wxdata::jtwc` | Active warnings from the JTWC RSS feed (`.tcw`, JMV 3.0) become an official forecast track ("JTWC official", on by default) beside the ATCF aids; past track as best track. NHC's ATCF directory does not cover these basins. Either feed failing keeps the other's storms. Two real warnings as fixtures; live feed checked 2026-12-09 (06B KAANI, 05S BERTRAND). [audit](../docs/certification/workstation/README.md#item-4-source-audits). Wind radii parsed but not drawn |
| Rotation/debris detection changes | gated | only with independent reference cases and negative controls (detector owner lane) |

## 5. Live reliability as a release gate

Carried from [live radar](live-radar/README.md) L2–L4. Running-app record: [live-failover-app](../docs/certification/live-failover-app/README.md).

| Part | Class | Notes |
| --- | --- | --- |
| Configurable Level II polling | backlog | only where it fills a verified provider gap |
| Primary-feed interruption mid-volume, independent fallback and recovery | **proven in the running app (Linux), scripted primary** | Real app loop, monitor, arbiter and TGFTP adapter over loopback HTTP with real KTLX volumes: cut after sweep 4 → three lost subscriptions → completed-volume fallback; an older fallback volume is refused; N+1 delivered complete; primary returns with N+2 ("preferred source recovered"). The primary chunk feed and source clock are scripted. **Live independent upstream observed** (2026-12-10, `b488bad8`): with the real NWS TGFTP mirror as the fallback over the network and real current KTLX volumes, the cut primary is replaced by the mirror's complete volume N in 3.1 s. With the clock seam off, the next real volume follows through the mirror alone 333 s later ([evidence](../docs/certification/live-failover-app/README.md#against-the-real-nws-mirror-live-independent-upstream)). **Both upstreams real, real clock** (`17c22802`): the real chunk feed cut mid-volume at the provider boundary → real mirror in 114.7 s (3 lost subscriptions 60 s apart, hidden by the virtual-clock test). Fixed in `02a3b302` (a loss streak retries at 5 s, then 15 s, then 60 s): rerun with both real upstreams, **16.1 s** to the mirror and "preferred source recovered" 40.5 s after the cut is lifted ([evidence](../docs/certification/live-failover-app/README.md#both-upstreams-real-real-clock)) |
| Late data cannot overwrite an archive selection | **proven in the running app (Linux)** | After recovery the analyst selects archive N; two more primary sweeps arrive and the pane keeps N with an identical frame hash; the sibling pane is unchanged throughout. The delivery-fault control (intake-before-retirement race) also passes on Linux |
| Receipt→GPU and visible-presentation latency, separately | **receipt→GPU observed (Linux, CPU renderer); present-returned bound added; scan-out open** | Five revisions with receipt→accept, →queue writes and →GPU completion callback (98–284 ms, debug build, llvmpipe). A separate next-frame stage (this change) bounds the swap-chain present returning in a window; in the windowless harness it read 99–208 ms. Scan-out (visible presentation) has no observer here and stays null with its reason (L4); it needs a run on a real display |

## Platform extensions (asked for alongside the goal)

| Part | Class | Notes |
| --- | --- | --- |
| Wear OS app for large round watches (Pixel Watch 4, 45 mm class): interactive radar map with settings, tile and complication | **implemented; runtime proof open** | `android/wear`: a pannable, crown-zoomed map with gate readings, radar settings, a site picker, a radar tile and a "Radar near you" complication, over the Rust lite raster through JNI. Since the first watch report: the blank-after-settings, slow or blank zoom, and crown-scrolling faults are fixed in code; location is Automatic (fresh fix), set by hand (long-press or map centre) or Off; NWS warning polygons, an alerts list and detail, the alert at "you" on the tile, and distance and direction in readings come from the full edition, and the correlation coefficient (N0C) joins reflectivity and velocity (`0dea5c68`, also in the car and on the lite page); the radar's tracked storm cells with their forecast tracks are drawn on the map, a tapped cell says where it is heading and whether it reaches you, and the tile names a cell heading home (`3fae5889`, also on the car map and pane). Unit tests, layoutlib renders and the release APK are done. Not yet run on a physical watch or an emulator (no KVM here). [evidence](../docs/certification/wearos/README.md) |
| Android Auto: radar map, nearby echo, NWS alerts and site picker on the car screen | **implemented; runtime proof open** | `android/auto` is a weather-category Car App Library app packaged in the phone APK. It uses a `MapWithContentTemplate` surface with a radar map from the shared `android/lite` core (the Rust raster), a readings pane, ranked NWS alerts and a site picker, with a pane-only fallback for older hosts. JVM tests, layoutlib template and surface tests with a real scan and real alerts, and the merged manifest are done. Not yet run in the Desktop Head Unit or a car. [evidence](../docs/certification/android-auto/README.md) |

## Order

Item 1's platform proofs (Windows walkthrough, browser/WASM on a real GPU, physical Android)
remain open. In item 2, CF/Radial 1, SIGMET/IRIS and UF landed with real fixtures, and native
RHI, Level II chunk joining, folder, URL, zip and tar import are done. CF/Radial 2, DORADE,
Rainbow 5 and GAMIC are read from their specifications. Moving platforms, vertically pointing
profiles and projected grids now have their own data and view types. All of these wait on real
files to prove them, and the rows above name the files needed. Items 3–5 proceed as their rows
say. The watch and the car follow the full edition feature by feature; both still need a run on
real hardware. Each item is closed only with a reproducible workflow, regression coverage and
evidence tied to a commit and platform.

# Architecture

How HookEcho is put together, for someone about to change it.
[CONTRIBUTING.md](CONTRIBUTING.md) covers the workflow — the gate, the tests,
the commit style. This file covers the shape of the code.

The one-sentence version: **a frame of UI mutates state, one sync step turns that
state into GPU uploads and background fetches, and results come back over
channels and repaint.** Everything below is a detail of that loop.

## The crates

| Crate | What it is |
| --- | --- |
| `crates/hookecho` | The app. egui UI, wgpu pipelines, settings, desktop binary, Android `cdylib`, wasm entry. |
| `crates/wxdata` | Fetch and decode. One module per feed (see [docs/DATA.md](docs/DATA.md)). Draws nothing, holds no UI state. |
| `crates/nexrad-level3` | From-scratch NEXRAD Level 3 (RPG) product decoder. |
| `crates/hdf5lite` | Minimal read-only HDF5, enough for NOAA's netCDF-4 granules. |
| `crates/hookecho-lite` | CPU radar raster with no GPU, network or UI. The lite web page calls it through wasm-bindgen, the watch and the car through JNI. |
| `crates/hookecho-ffi` | C ABI over the Level 3 decoder, for embedding elsewhere. |
| `crates/radar-ingest` | Self-hosted Level II ingest server. Not part of the app. |
| `vendor/gribberish` | Vendored GRIB2 decoder with local fixes; grep `hookecho patch:`. |

The `wxdata`/`hookecho` split is the load-bearing boundary. A new feed is a
module in `wxdata` that returns plain data, plus a layer in `hookecho` that
draws it. If a decoder needs to know about the camera, the split is being
violated.

## Entry points

Desktop, phone and browser build the same `HookEchoApp`; only the launch differs
(`crates/hookecho/src/lib.rs`):

- **Desktop** — `main.rs` dispatches any `--headless-*` verifier or `--serve`, then `run_desktop()`.
- **Android** — `android_main()` takes the `AndroidApp` handle, points `paths` at the app-private dir, stashes the handle in `platform` for insets.
- **Web** — `start(canvas_id)` from `web/index.html`. No filesystem, no live chunk stream, only feeds that allow cross-origin.
- **Headless** — `headless.rs` drives the real pipelines to a PNG with no window. These are the smoke tests.

The watch, the car screen and the watch faces are separate Kotlin apps over `hookecho-lite`
([android/README.md](android/README.md)). [docs/platforms.md](docs/platforms.md) says what is tested
on which system, and what an iPhone or Apple Watch port would take.

## One list, several readers

Some facts are needed in two languages. Each has one owner and a check that fails when a copy drifts:

| Fact | Owner | Copies | Check |
| --- | --- | --- | --- |
| Which models a browser cannot read, and why | `model_browser.rs`, `*_unreadable_in_browser` | none: every picker asks `unreadable_here()` | its tests |
| Hosts the browser may reach through `/proxy/` | `serve.rs`, `ALLOWED_HOSTS` | `web/_worker.js/proxy-core.js` | `proxy-core.test.mjs` |
| Settings names the alert service reads | `settings.rs` | `AlertService.kt` | `kotlin_alert_service_field_names_survive` |
| Radar sites | `wxdata` | `site/src/data/nexrad-sites.json` | CI, "Site table up to date" |
| File names offered for download | the workflows | docs, site, updaters | `scripts/release/test_download_names.py` |

## The frame loop

`app.rs` is the shell (it is large; the mobile chrome is split into
`app/mobile/`, per-pane state into `view.rs`):

1. **UI runs.** Buttons, hotkeys, the command palette and the mobile sheet all mutate the *active* `MapView` and nothing else. One action, one path — this is why a hotkey and a button never drift apart.
2. **Sync step.** Once per frame, the app diffs that state against what the GPU and the fetchers already have: uploads a changed sweep, requests a missing tilt, kicks off a feed refresh.
3. **Results arrive.** Every fetch returns over an `std::sync::mpsc` channel and asks egui to repaint. `rt.rs` is the whole platform difference: a tokio runtime natively, `spawn_local` on the web.

`platform.rs` gates background work on foreground state — eframe stops calling
`update()` when Android tears down the surface, so workers check that stamp
instead of burning battery behind a dark screen.

## State

- `view.rs` — one map pane: camera, product, tilt, loaded `Volume`, LRU of recent scans.
- `app/acquisition.rs` — overlay acquisition owns the HTTP/runtime/channel handles and request book. The shell supplies a selected source and display cap; the controller starts work, bounds it by the existing timeout, prepares large grids off-frame, and delivers generation-tagged results. Source health, derived work, and texture eviction use its narrow methods.
- `app/field_state.rs` — each field's request selection, cadence, display readiness, and staged grid/provenance/upload. MRMS request identity and archive tolerance live here; changing a selection invalidates the old queued upload and stamp, while a refresh of the same selection retains last-good data. This state can be tested without constructing the app or a GPU.
- `app/radar_products.rs` — local radar build identity, contributor metadata and acceptance. The key includes the actual decoded scan, accepted revision, sweep policy, enabled layers, echo-top threshold and both hail temperature levels. A batch carries its source coverage alongside its grids; a late worker cannot replace a different selected revision. Shared local field textures draw only in panes matching that source context. Runtime scan identity uses a weak reference, preserving identity without retaining evicted gate buffers.
- `workspace.rs` — a saved arrangement of panes, restored in one command.
- `settings.rs` — JSON at the platform config dir, `#[serde(default)]` so old files stay loadable. Writes are coalesced into a one-second dirty-diff save, because the Android alert service reads the same file while the app runs.
- `paths.rs` — every persistent path in the app. The desktop config/data/cache split and Android's single private dir differ here and nowhere else.

Acquisition/field seams preserve the existing action → synchronization → delivery flow and
the browser-safe `wxdata::clock::Instant`. `RequestBook`'s generation/status maps and MRMS's
selected request are private to their owners. Delivery still rejects superseded generations
before dispatch, and the selected MRMS product/time is checked again at acceptance. Field
uploads, probes, and readiness read the same staged record. Field textures and non-MRMS source
contexts remain shared by layer today; independent pane/time groups are the later M5.1 change,
not a claim made by this extraction. Settings/workspace formats are unchanged.

`wxdata::level2::temporal` prepares owned binned inputs for local integration and records their
source acquisition spans, retained older rows, excluded rows, unobserved sectors and unknown
clocks. Strict mode uses the same pass-boundary inference and mask as the 2D display; archive
and playback keep continuous behavior. The Inspector reads the metadata retained with the
displayed local grid. This is angular acquisition coverage, not proof of complete columns.
`app/standalone_volume.rs` uses the same weak scan identity and coverage preparation for the
standalone reflectivity viewer. Its single worker owns a scan revision, policy, beam selection
and palette; a superseded answer cannot publish grids, clocks or layers. Acceptance stages them
together. Both floating and docked paint paths hide unmatched GPU content. Empty/failed builds
remain idle until inputs change or the user retries, avoiding a full resample on every frame.
The Layers list retains all source tilts for selection, with policy-adjusted summaries; grid
coverage lists only the selected contributors.

Native observed map sweeps retain each radial's source clock and decoded sweep index/elevation
number. `observed_volume_with_policy` preserves continuous gates and masks strict exclusions
before gate normalization or GPU-limit pooling. It reuses 2D's newest moment-carrying cut selection
and source-time gap rule on recorded radial clocks; it never reconstructs native geometry from
bins. The accepted `ObservedKey` includes weak scan identity, actual volume revision, moment,
policy, palette and render controls. Inspector and Layers summaries reject a different selected
source before painting. Native coverage counts recorded radials separately from binned azimuth
rows; absent radials have no inventory estimate. Decoded sweep indices are local to a scan, not
persisted pass IDs. Full raw pass/transport inventory and finer contributor invalidation remain
M1.1 work.

`app/map_volume.rs` captures the selected smooth/isosurface source, accepted revision and policy.
`loop3d::SourceKey` adds weak scan identity and site to complete-frame labels; smooth keys also
include palette generation, contrast and grid quality. Current-frame workers bin owned inputs
from a captured scan off the native UI thread. Product moments and reflectivity quality-mask
inputs use shared temporal preparation before evaluation, range fitting, interpolation or meshing.
Coverage is cached together with uploads/shells and accepted as one frame. Smooth GPU callbacks,
isosurface painting and Inspector/control summaries require the entire selected key to match.

Current builds and prefetch share per-pane admission (two native desktop jobs; one on Android
or WASM). There is no pending request queue: a newer selection is retried for admission on the
next UI frame, while already-running older work lands only under its original cache key. Complete
prefetch frames use continuous policy and actual downloaded scan identity. Empty/failed answers
are remembered by full key and have an explicit retry; valid empty meshes retain coverage.
Playback progress counts cached payloads rather than failed or unavailable frames. Byte budgets
include allocated sample/mesh capacity and coverage; they are not process-memory measurements.
Browser scheduling still uses its event loop and does not imply a native worker or runtime proof.

## Rendering

`render/` draws through `egui_wgpu::CallbackTrait`, inside egui's own render
pass:

- `render/mercator.rs` — projection and camera. World coordinates are normalized mercator in `[0,1]`, matching the XYZ tile scheme.
- `render/mod.rs` — the slippy-map raster tile layer and the polar radar layer. Radar is drawn in polar space on the GPU; it is never resampled to a grid first.
- `render/field_ramps.rs` — one table mapping every gridded field's values to colors *and* to its legend. Single source, so a scale cannot drift from its own key.
- `render3d.rs` + `shaders/raymarch.wgsl` — maximum-intensity raymarch of the volume. Cost is the step count in `dims.w`; `ui/volume3d_window.rs` exposes it as the quality preset.
- `colormap.rs` — color tables, including GRLevelX `.pal` import/export.
- `tiles.rs`, `vector_tiles.rs` — basemap fetch, LRU cache, visible-tile computation.
- `wind_gpu.rs`, `stationlayer.rs`, `fronts_draw.rs`, … — the individual overlay layers.

## Extension points, in order of how much they cost you

1. **A `.pal` color table** — no code.
2. **A placefile** — no code; the GRLevelX text format, rendered natively.
3. **A plugin** (`plugins.rs`) — any command that prints a placefile on stdout. Language independent, OS-isolated, no new dependencies. It runs with your privileges: the caps are hygiene, not a sandbox.
4. **A feed** — a `wxdata` module plus a layer, plus a `--headless-*` verifier for it.

## Where the sharp edges are

- **`app.rs` is a god file.** Splitting it is welcome, but state that is genuinely per-pane belongs in `view.rs`, not a new module beside `app.rs`.
- **The Android field-name contract.** `AlertService.kt` parses `settings.json` by hand in another language. The test `kotlin_alert_service_field_names_survive` is the only compiler that sees both sides.
- **`cfg` fences are load-bearing.** Web has no filesystem or process spawning; Android has neither `serve` nor ffmpeg. Check `lib.rs` — the module list documents which is which.
- **`// ponytail:` comments** are the ledger of deliberate ceilings. `grep -rn "ponytail:" crates/` is where [ROADMAP.md](ROADMAP.md) gets restocked.
- **No telemetry, no accounts, no server of ours** behind the installed apps: they talk to the public services directly. The browser build needs the `/proxy/` relay. A change that adds a hosted dependency is a change to the product, not just the code.

# Operator runs still owed: Windows, real-GPU browser, physical Android

The research-workstation goal asks for these three records separately, each tied to a commit
and a platform. None can be produced in the Linux build container: it has no Windows, no GPU,
no display and no devices. This page is the run sheet. Each section lists the steps, what to
look for, and a table to fill in. Copy a filled table into its own dated folder beside this one,
as `windows-YYYY-MM-DD/`, `browser-gpu-YYYY-MM-DD/` or `android-YYYY-MM-DD/`, with the
screenshots. Then link it from `roadmaps/research-workstation.md`.

Use one commit for all three if you can, and write it down: `git rev-parse --short HEAD`.

Files used below, all in the repository:

- Level II: any two KTLX volumes from the NOAA archive (`noaa-nexrad-level2` bucket), plus one
  truncated copy (`head -c 100000 good.ar2v > corrupt.ar2v`).
- ODIM_H5: `crates/wxdata/tests/data/dwd-boo-tilt00.h5`, `dwd-boo-tilt05.h5`.
- Level III: `crates/nexrad-level3/tests/data/n0g_tlx.l3`, `n0c_tlx.l3`, `nst_tlx.l3` (the last
  must be refused).
- RHI: `crates/wxdata/tests/data/pyart/example_cfradial_rhi.nc`.

## 1. Windows walkthrough

Build with `cargo build --release -p hookecho`, or use the CI artifact for the commit. Start the
app and set two panes, both on live KTLX.

| # | Step | Expect | Result | Screenshot |
|---|---|---|---|---|
| 1 | Make the right pane active. Drag the two Level II files and `corrupt.ar2v` onto the window, newest first | Progress bar with **Cancel**; the corrupt file is listed with its reason; the pane becomes `KTLX-F` with 2 frames, oldest first | | |
| 2 | Scrub between the two frames | The corner stamp names each file and its time | | |
| 3 | Hover the strongest low-level echo with the gate inspector | A value with units; note it | | |
| 4 | Cut a cross-section through that gate | The section shows the same gate's value at its height | | |
| 5 | *Export analysis…* | `provenance.json` has `source_files` with times, geometry and missing-value conventions | | |
| 6 | Look at the left pane | Still live KTLX, still updating | | |
| 7 | Start a 10-file import and press **Cancel** | It stops; the unread files are listed as not read | | |
| 8 | Drop the three Level III files | Two frames in time order; `nst_tlx.l3` refused as "storm-attribute" | | |
| 9 | Drop the RHI file, then **Show on map** and **Save panel…** | RHI view opens; an orange line on the map; the PNG has a `HookEcho source` text chunk | | |
| 10 | Task Manager during step 1 | Peak memory; note it | | |

Record: Windows version, GPU and driver, commit, date, pass/fail per row.

## 2. Browser on a real GPU, with on-screen latency

Build with `scripts/web/build.sh` (binaryen from `scripts/web/install-binaryen.sh`), then serve with
`hookecho --serve 8080 --web-root web`. Open `http://localhost:8080` in desktop Chrome and
desktop Firefox, on a machine with a real GPU.

| # | Step | Expect | Chrome | Firefox |
|---|---|---|---|---|
| 1 | `about:gpu` / `about:support` | WebGPU or WebGL2 on hardware, not SwiftShader | | |
| 2 | Rows 1–6 of the Windows table, by drag-and-drop | Same as on Windows | | |
| 3 | Tab memory (Shift+Esc in Chrome) during the import | Peak; note it | | |
| 4 | Let live KTLX run 10 minutes, then Settings › **Export diagnostics…** | `live_revision_traces` holds receipt→accept, →queue writes, →GPU callback and →next frame per revision | | |
| 5 | Record the screen at 120 fps or more while a new sweep arrives, with a clock visible | Time from the trace's receipt to the first visible change in the recording: the on-screen latency the container cannot observe. There is no on-screen receipt marker yet, so line the clocks up by hand | | |

Record: OS, browser versions, GPU, commit, date.

## 3. Physical Android: watch, phone, car

Build the APKs: from `android/`, run
`./gradlew :wear:assembleRelease :app:assembleRelease`. Install them with
`adb install -r <apk>`.

Watch (Pixel Watch 4, 46 mm):

| # | Step | Expect | Result |
|---|---|---|---|
| 1 | Open the app; pinch or crown-zoom in and out several times | The radar stays drawn; no blank map | |
| 2 | Settings: scroll with the crown | The list scrolls | |
| 3 | Change product (REF → VEL → CC) and site | The map redraws without pausing | |
| 4 | Location: Automatic, then set by hand, then Off | "You" moves, or disappears when Off | |
| 5 | Add the tile and the complication | Both show the nearest echo, or an alert or storm line | |
| 6 | Turn storms on; tap a cell | Heading and whether it reaches you | |

Phone and car: run the Desktop Head Unit (`desktop-head-unit`) with the phone over USB, or use
a car.

| # | Step | Expect | Result |
|---|---|---|---|
| 1 | Open HookEcho in the car launcher | Map surface with radar; the readings pane | |
| 2 | Product button, site picker | The map changes | |
| 3 | Alerts list | Ranked NWS alerts near you | |
| 4 | An older host (pane-only fallback) | The pane-only screen, no crash | |

Record: device models, Android and Wear OS versions, DHU or car head unit, commit, date.

# Research workstation — analyst workflow evidence

Evidence for [roadmaps/research-workstation.md](../../../roadmaps/research-workstation.md)
item 3, per platform. A platform with no row has not been run.

## Pane move and swap

**Workflow:** with two or more panes, the command palette's *Move pane to the main place* puts
the active pane in the first (in a Focus layout, the large) place; *Swap pane with the next*
moves it one place on. Panes keep their radar, time, volume, 3D and GPU resources: only the
screen places are exchanged (`app::pane_layout::swap_panes`), so nothing is re-fetched or
re-uploaded and no pane can show another's textures.

| Platform | Commit | Result |
| --- | --- | --- |
| Linux container, Mesa llvmpipe | `da9d1114` | **passed** — `app::open_volume::acceptance::gpu_pane_swap_moves_each_pane_with_its_content`: a file pane (KTLX-F, Moore 20:03:56) beside live KTLX moved to the main place and back; places swapped, each pane's site, volume and live state unchanged, and the rendered pixels of each pane moved with its rect |
| Windows desktop | — | not run |
| Browser/WASM | — | not run |
| Android device | — | not run |

![before](pane-swap-before.jpg)
![after](pane-swap-after.jpg)

Regression: `app::pane_layout::pane_rects_tests::swapping_panes_moves_their_places_not_the_panes`.

Run: `HOOKECHO_MOORE_DIR=<13 KTLX gz files of 2013-05-20> cargo test -p hookecho --lib --
--include-ignored gpu_pane_swap`.

## Publication figure presets

**Workflow:** command palette › *Save figure: single column (3.5 in, 300 dpi)…*, *double column
(7 in, 300 dpi)…* or *slide (13.3 in, 150 dpi)…* (desktop). The capture path takes one frame with
every window, menu, toast, tooltip and pane outline removed (`app::figure`), crops it to the
active pane, sizes it down to the preset (never up: a narrower pane keeps its pixels and the
effective dpi is stated), and writes a PNG whose `pHYs` chunk carries the physical size and whose
`iTXt` Description carries the pane's source stamp, the preset and, for a file pane, the files'
provenance JSON.

| Platform | Commit | Result |
| --- | --- | --- |
| Linux container, Mesa llvmpipe | 0ddfb97d | **passed** — the same GPU test renders a figure frame of the file pane and saves a single-column figure through `save_figure`: 580 px (the pane, below 1050 px, so not upscaled), `pHYs` present, source file name and `position_as_recorded` in the PNG |
| Windows desktop | — | not run (the save dialog is the desktop one) |
| Browser/WASM | — | not offered (no save dialog); not run |
| Android device | — | not offered; not run |

![single-column figure](figure-single-column.png)

Regression: `app::figure::tests::a_figure_is_the_pane_sized_down_never_up_with_its_size_and_source_in_the_png`.

## Radar swipe comparison

**Workflow:** with two or more panes, command palette › *Swipe with the next pane*. The active
pane and the pane in the next place are drawn into the active pane's place: the active pane left
of a split, the other right of it, each through its own GPU state, so two radars, two times, two
products, or a file against live line up at one spot. Drag the ↔ handle to move the split. Each
half keeps its own input (a gate read on the right reads the right pane). The two cameras stay
in step, and whichever half you pan leads. The second pane's own place shows where it went. Run
the command again to end the swipe (`app::pane_swipe`). Before this change, the only swipe was
between the two fields of one model comparison (`View::swipe_compare`). It could not compare two
radar panes.

| Platform | Commit | Result |
| --- | --- | --- |
| Linux container, Mesa llvmpipe | this change | **passed** — `gpu_pane_swap_moves_each_pane_with_its_content` swipes the Moore file pane (KTLX-F, left) against the live pane (right; empty, because this container has no network). The mean colour left of the split equals the file pane alone on the same spot, to all digits. Right of the split is the live pane's colour. The cameras are equal, the live pane's own place is empty, dragging the split to 0.2 uncovers more of the live pane, and ending the swipe puts the live pane back in its place |
| Windows desktop | — | not run |
| Browser/WASM | — | builds (`cargo check --target wasm32-unknown-unknown`); not run in a browser |
| Android device | — | not offered on a phone, which shows one pane at a time (`solo` drops the swipe); not run |

![radar swipe](radar-swipe.jpg)

Regression: `app::pane_swipe::tests` (clip per side, overlay rects, toggle and split bounds).

## CAPPI as a pane product

**Workflow:** in a pane that holds a volume (a file or a live scan), command palette › *CAPPI in
this pane*. The pane draws a constant-altitude slice in place of its tilt. Each pane has its own
altitude, from 0.5 to 15 km, and its own height datum: **MSL** (above sea level) or **above
radar**. The label always gives both, e.g. "CAPPI 2.0 km MSL = 1.61 km above the antenna (388 m
MSL, from the file)", and names where the antenna height came from: set by hand, from the file,
or the site elevation from the registry, which leaves out the tower. If the CAPPI asks for MSL and
no antenna height is known, the pane refuses and says why. It never treats an unknown height as
zero.

Cells are classed three ways (`wxdata::cappi::cell`):
- **echo:** taken from the beam whose half-power thickness holds the height, or interpolated
  between two wet beams that bracket it;
- **no echo:** two dry beams bracket the height;
- **gap:** no beam reaches the height. That is the cone of silence above the top tilt, or the
  space under the lowest beam or between beams too far apart.

Gaps are hatched (the hatching can be turned off) and counted in the label, so an empty area is
never read as "no echo". Range-folded gates are skipped and never treated as echo. Turn it off
with *Back to tilts*. The 3D view's CAPPI uses the same `cappi::cell`.

| Platform | Commit | Result |
| --- | --- | --- |
| Linux container, Mesa llvmpipe | this change | **passed**. `gpu_pane_swap_moves_each_pane_with_its_content` sets the Moore file pane (KTLX-F) to 2 km MSL and checks that the height above the antenna equals 2 km less the file's antenna height. Cells (echo, no echo, gap) are 3062, 17377 and 81961. The pane differs from its tilt render, and the sibling pane is unchanged. Then 10 km above radar: 8462, 65386 and 28552, with gaps still there. Then back to tilts |
| Windows desktop | — | not run |
| Browser/WASM | — | builds (`cargo check --target wasm32-unknown-unknown`); not run in a browser |
| Android device | — | not run |

![CAPPI pane](cappi-pane.jpg)

Regression: `wxdata::cappi::tests` covers the in-beam, bracketed, dry-pair, mixed-pair and gap
cases, the MSL datum without an antenna height, and skipping folded gates. Also
`app::cappi_pane::tests`.

## Linked map, section and 3D replay

**Workflow:** open a volume (or a run of them), draw a cross-section, and open the 3D volume.
Then scrub or play the timeline. The pane, the section and the 3D grid all follow the playhead.
The section is rebuilt when its pane moves to another volume or revision
(`refresh_xsection`), and the 3D grid is keyed on the active pane's volume, revision, scan
identity and policy (`VolumeKey`). Each one labels the scan it shows: the section gives its scan
span, and the 3D gives its frame and revision. A view that is still building is therefore never
shown under another scan's time. Replay never moves the timeline to live, and a sibling live pane
is not touched.

On a CPU renderer at 4 fps, the 3D grid takes longer to build than a frame stays up. While
playing, it trails the map by one frame, under its own frame label, and it lines up as soon as
playback stops. At one frame per 10 s it lines up on every frame.

| Platform | Commit | Result |
| --- | --- | --- |
| Linux container, Mesa llvmpipe | this change | **passed**. `gpu_open_radar_volume_import_to_export` opens two Moore volumes and keeps a section across the core. With the 3D grid on, it scrubs 0 → 1 → 0, and each time the map volume, the section's source volume and the 3D frame label name the same scan. It then plays at 0.1 fps until all three have lined up on both scans, plays at 4 fps, pauses, and sees all three line up again. The file timeline never follows live, and the live sibling pane is unchanged |
| Windows desktop | — | not run |
| Browser/WASM | — | builds; not run in a browser (3D needs WebGPU there) |
| Android device | — | not run |

![linked replay](linked-replay.jpg)

## Per-tilt rain rate

**Workflow:** in a pane that holds a volume, command palette › *Rain rate in this pane*. The pane
shows the rain rate of the tilt it is on, in place of the tilt. Pick the Z–R relation:
- WSR-88D convective, Z = 300 R^1.4 (the default);
- Marshall–Palmer, Z = 200 R^1.6;
- Tropical, Z = 250 R^1.2.

Reflectivity at or above 53 dBZ is held at 53 dBZ, the NWS precipitation default for hail.
*R(KDP) in heavy rain* uses R = 44 |KDP|^0.822 where Z ≥ 40 dBZ and KDP ≥ 0.3 °/km. KDP comes
from HookEcho's own ΦDP binning, and the label says so. A KDP clipped at the top of its encoding
is not used.

The label names the relation, the tilt, the volume, and the share of rain gates made by each
rule. Under the pointer it gives the original dBZ (and KDP) beside the rate and the rule that
made it. Dry gates are clear, range-folded gates are hatched, and the tilt's dBZ legend is
hidden so it cannot be read against rates. The binned reflectivity is not modified.

| Platform | Commit | Result |
| --- | --- | --- |
| Linux container, Mesa llvmpipe | this change | **passed**. In `gpu_pane_swap_moves_each_pane_with_its_content`, the Moore file pane's 0.5° tilt gives gates by rule (R(Z), capped, R(KDP), dry, folded, beyond): Z–R 6398 / 158 / 0 / 117316 / 1448 / 34680, with a maximum of 103.8 mm/h (the cap). With R(KDP): 5920 / 68 / 568, maximum 236 mm/h. At the strongest gate the pointer reads "67.4 dBZ → 103.8 mm/h by R(Z) held at the hail cap" (that gate's KDP is clipped, so R(KDP) is not used there). The reflectivity bytes are identical before and after, and the live sibling pane is unchanged |
| Windows desktop | — | not run |
| Browser/WASM | — | builds; not run in a browser |
| Android device | — | not run |

![rain rate pane](rain-rate-pane.jpg)

Regression: `wxdata::rainrate::tests` (published values, hail cap, KDP thresholds, the clipped KDP,
dry, folded and beyond-range kept apart, originals untouched).

**Not yet validated against gauges.** The relations are the published ones. No comparison with
rain gauges or Stage IV has been made, and the rates are for analysis, not hydrology.

## Attenuation correction

**Workflow:** in a pane that holds a volume, command palette › *Attenuation-corrected reflectivity
in this pane*. The shown tilt's reflectivity is corrected from its own differential phase:
ΔZ = α (ΦDP − Φ₀), with α = 0.04, 0.08 or 0.28 dB/° at S, C or X band. The band is stated, and
the label says where it came from:
- Level II, which is always S band;
- the file's own wavelength or frequency attribute;
- the network: WSR-88D is S band; TDWR and DWD are C band;
- set by hand.

With none of those, the pane refuses, because a band is never assumed.

Per-ray quality control (`wxdata::attenuation`):
- Only gates of at least 10 dBZ with ρhv ≥ 0.90 count as rain phase.
- Φ₀ is the circular mean of the ray's first ten such gates.
- Phase is unwrapped about Φ₀, because ΦDP is stored modulo 360°.
- A nine-gate median filter is applied, and a window whose phase varies by more than 12° is
  dropped.
- The running maximum is taken, so the correction never shrinks outward.

The label gives the maximum correction, the median Φ₀, the rays corrected and skipped, and the
gates clipped. Under the pointer it reads "original dBZ + correction (phase, coefficient) =
corrected". The binned reflectivity is not modified, and *Back to tilts* returns to it.

| Platform | Commit | Result |
| --- | --- | --- |
| Linux container, Mesa llvmpipe | this change | **passed**. In `gpu_pane_swap_moves_each_pane_with_its_content`, the Moore file pane is S band "NEXRAD Level II: WSR-88D, 10 cm". 618 of 720 rays are corrected, the maximum is +6.1 dB, the median Φ₀ is 35°, and nothing is clipped. With the band set by hand to X, the same phase gives exactly 7× the correction. The pointer at the strongest gate reads "67.4 dBZ + 0.4 dB (ΦDP 10° over Φ₀ × 0.04) = 67.8 dBZ". The reflectivity bytes are unchanged, and the live sibling pane carries no product |
| Windows desktop | — | not run |
| Browser/WASM | — | builds; not run in a browser |
| Android device | — | not run |

![attenuation pane](attenuation-pane.jpg)

Regression: `wxdata::attenuation::tests` covers phase-proportional correction and the band ratio,
a backscatter spike and low ρhv (no correction), wrapped noise around a 15° system phase (no
correction), the **negative control** of flat ΦDP with no rain path (no correction), and band
from ODIM, SIGMET and CF attributes.

Before this QC was added, the same volume gave a 12.8 dB maximum from phase wrap (Φ₀ ≈ 21° with
noise reading 357°). The wrap test covers that case. **Not yet validated** against a reference
(for example disdrometer Z or a second radar). The linear α is the textbook approximation. ZPHI
and self-consistent methods are not implemented.

## Dual-PRF velocity correction

**Workflow:** open a dual-PRF file (for example DWD ODIM), then command palette › *Dual-PRF
corrected velocity in this pane*. The PRF pair and wavelength come from the file's own `how`
attributes. The label shows both Nyquists and the extended Nyquist, for example 10.7 / 8.0 /
32.0 m/s for DWD's 800/600 Hz at 5.33 cm. A file that states no PRF pair, such as Level II or a
single-PRF scan, gets "nothing to correct", and nothing is drawn.

How it works (`wxdata::dualprf`, median reference after Joe and May 2003 and Holleman and
Beekhuis 2003):
- An outlier is a gate further than the low-PRF Nyquist from the median of its neighbours
  (±2 rays, ±2 gates).
- It takes the unfolding v + 2k·Vh or v + 2k·Vl (k = ±1, ±2), inside the extended Nyquist,
  that brings it within half the low-PRF Nyquist of that median.
- Passes repeat until stable, each deciding every gate afresh from its original value.

Changed gates are marked (magenta; the marking can be turned off). The pointer reads "original →
corrected (+2 × k × Nyquist, which PRF)". The binned velocity is not modified.

| Platform | Commit | Result |
| --- | --- | --- |
| Linux container, Mesa llvmpipe | this change | **passed**. In `gpu_pane_swap_moves_each_pane_with_its_content`, the Moore Level II pane states no PRF pair, so nothing is built. The real Isen sweep (`dwd-isn-vradh-dualprf.h5`, 2026-12-09 18:55 UTC) dropped onto the same pane moves it to the radar and states 800/600 Hz. 545 gates change and outliers fall from 1129 to 746 (the remainder are not dual-PRF shaped). The first change reads "1.5 m/s → −14.5 m/s (+2 × −1 × 8.0 m/s, low-PRF Nyquist)". The velocity bytes are unchanged, and the live sibling pane carries no product |
| Windows desktop | — | not run |
| Browser/WASM | — | builds; not run in a browser |
| Android device | — | not run |

![dual-PRF pane](dual-prf-pane.jpg)

Regression: `wxdata::dualprf::tests`:
- Nyquists for DWD's PRFs, and PRFs read from attributes (single PRF refused).
- Injected ±2Vh and ±2Vl errors are undone exactly, and the input is untouched.
- **Negative controls:** smooth wind, and a real 7 m/s shear line, are left unchanged.
- The real Isen sweep: every change is an exact even multiple of one Nyquist, fewer than 2%
  of changes still read as correctable afterwards, and under 5% of echo is changed.

The test's pane runs with reduce-motion on. The harness restarts input time at every shot, so an
animated camera flight to a radar half a world away would never leave its start.

**Not yet validated** against a reference such as a single-PRF scan or a wind profiler. The
per-ray PRF is not in these files, so both candidates are tried. Altube et al. (2017) use the
per-ray PRF and would be more exact.

## Item 4 source audits

Checked 2026-12-09 on Linux, at the commit that adds this section.

**Precipitation type.** HookEcho read one source: MRMS `CONUS/PrecipFlag_00.00`.
The MRMS bucket also publishes `ALASKA`, `HAWAII`, `CARIB` and `GUAM` PrecipFlag.
All five now decode with the existing reader. The pane picks the domain under its
centre (`wxdata::mrms::precip_type_at`; CONUS wins where the boxes overlap), and so
do the precipitation tint and the headless renderer. Outside the US domains there
is still no source.

- Regression: `mrms::tests::precip_type_follows_the_mrms_domain` (Oklahoma City,
  Anchorage, Honolulu, San Juan, Hagatna, Miami, London).
- Live: `mrms::tests::precip_type_domains_live` decoded all five grids
  (Alaska 5000×2200, −176…−126° E, 50…72° N; Guam 2000×1800, 140…150° E).
- Render: `HOOKECHO_CAM=-150,61,4.5 hookecho --headless-field preciptype ak.png`
  read `ALASKA/PrecipFlag_00.00` (139 447 non-zero cells, 20:10 UTC).
  The basemap tiles were not reachable from the build container.

![Precipitation type over Alaska](precip-type-alaska.jpg)

**Nadocast.** There is no Nadocast code. `nadocast.com` and `data.nadocast.com`
could not be reached from the build container, so the file format and update
times are unverified. Status: blocked on a runtime check from a network that
reaches the site; nothing is implemented against a guessed format.

**JTWC.** NHC's ATCF directory, which `wxdata::atcf` already reads, has no
West Pacific, Indian Ocean or Southern Hemisphere storms. JTWC publishes an
RSS feed (`metoc.navy.mil/jtwc/rss/jtwc.rss`) that links each active warning
as a `.tcw` text file (JMV 3.0). `wxdata::jtwc` parses those warnings into the
same guidance model: the forecast becomes a "JTWC official" track, the past
positions become the best track, and wind radii are kept. The site answers 403
to requests without a User-Agent, so the app's own User-Agent is sent.

- Regression: `jtwc::tests::{north_indian_warning, southern_warning_with_past_track, rss_links_and_rejects}`
  on two real warnings (`crates/wxdata/tests/data/jtwc/`).
- Live: `cargo test -p wxdata --lib jtwc -- --include-ignored` returned
  06B KAANI (7 forecast points) and 05S BERTRAND (9 forecast, 50 past).
- The tropical tools fetch ATCF and JTWC together. If either fails, the other's
  storms still show.
- Not done: wind radii are not drawn, and there is no GPU render of a JTWC
  track yet.

## Native RHI

Linux, llvmpipe, at the commit that adds this section. Windows, browser/WASM and Android
not run.

An RHI has no plan view, and a section rebuilt from PPI tilts is something else. A file
whose sweeps are all RHI used to be refused. It now opens as native RHI sweeps
(`radar_file::open_rhi` → `wxdata::rhi::RhiSweep`). Rays stay as measured (elevation,
azimuth, time) and values as physical numbers with `NaN` where the file has none. The
"Native RHI" page draws one sweep as a range–height panel:

- Each cell reads the nearest measured ray within half the ray spacing (0.05–1°) and the
  gate under it, using 4/3-earth geometry. Nothing is interpolated, so the gaps between rays
  stay empty.
- A sweep that tilts past the zenith (both Py-ART examples run horizon to horizon) draws its
  far side (azimuth + 180°) to the left of the antenna.
- Hovering names the native gate: ray, elevation, azimuth, time, gate, slant, ground and
  height, and the value or "no value in the file".
- The source page lists the file's notes, missing-value conventions and attributes.

Workflow: drop or open the file. With no plan-position sweep, the import reports "Native RHI:
file — N sweep(s)" and opens the view; another file's view opens from its Show button. Live
panes are not touched.

- Regression: `rhi::tests` (beam-model inversion, nearest ray and gate only, the missing gate
  stays missing, nothing above the top ray or past the last gate, far side signed),
  `radar_file::tests::{a_cfradial_rhi_opens_as_native_rhi_sweeps, a_sigmet_rhi_opens_as_native_rhi_sweeps}`.
  Both files report the same radar azimuth (37.3°).
- App: `app::open_volume::acceptance::gpu_native_rhi_drop_opens_its_view` drops both files
  on the running app and checks that both open as RHI and that each view draws a panel.
- Py-ART's SIGMET example carries 0 dBZ in every gate, which the reflectivity scale leaves
  clear. The test asserts those values, so the empty panel is the file's content, not a gap.

![CF/Radial and SIGMET RHI](native-rhi.jpg)

### Saving an RHI panel

**Save panel…** in the view writes the panel as a 1200 × 500 PNG. The same nearest-measured-ray
sampling builds it at the export size, not a screen capture. It carries the source stamp as a
PNG `tEXt` chunk named `HookEcho source`. The stamp is JSON holding:

- the file, its format, source id, site position and time;
- the sweep number, measured azimuth, file fixed angle, elevation span, rays and gates;
- the field and its units;
- the panel extent and beam model;
- the file's notes, missing-value states and attributes.

Characters outside Latin-1 are written as JSON `\uXXXX` escapes, so the stamp reads back
unchanged. Any PNG reader that lists text chunks shows it, for example `exiftool` or
`pngcheck -t`. The PNG has no visible caption: the stamp is metadata.

- Regression: `ui::rhi_window::tests::a_saved_panel_is_a_png_that_carries_its_source`, using
  Py-ART's CF/Radial RHI. It checks the size, the stamp read back as JSON against the file's
  record, that the panel has data, and the chunk CRC against the standard check value. Set
  `HOOKECHO_RHI_EXPORT_DIR` to keep the PNG.
### The RHI on the map

While the RHI view is open, every map pane draws the shown sweep as an orange line labelled
"RHI". It starts at the radar, or for a horizon-to-horizon sweep at its far end, and runs along
the measured azimuth to the last gate. Changing the sweep in the view moves the line.

- Regression: `ui::rhi_window::tests::the_map_line_runs_from_the_radar_along_the_measured_azimuth`
  checks the line's length against the sweep's reach and its bearing against the measured
  azimuth, and checks the far-side start.
- **Show on map** in the view moves the active pane to the sweep. The camera is framed so the
  whole line sits in the middle half of the pane, and it arrives by the usual camera flight
  (at once with reduced motion).
- `map_camera` is unit-tested in
  `ui::rhi_window::tests::show_on_map_frames_the_whole_line`.
- App, Linux container, llvmpipe:
  `app::open_volume::acceptance::gpu_native_rhi_drop_opens_its_view` now presses Show on map.
  It checks that the active pane lands on the middle of the sweep (xsapr-sgp, 36.49 N
  97.59 W) and renders `native-rhi-map.png`. The basemap is empty there because the container
  has no tile network.

![The RHI sweep on the map](native-rhi-map.jpg)

![Saved RHI panel](rhi-export.png)
